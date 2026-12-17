use std::{
    io,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use atrium_api::types::string::Did;
use atrium_common::store::Store;
use atrium_oauth::store::session::{Session, SessionStore};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{StatusCode, Url, header};
use ring::{
    aead::{AES_256_GCM, LessSafeKey, UnboundKey},
    hmac,
};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use super::{fingerprint, nonce, opaque};
use crate::backup_job::storage;

const HOST: &str = "http://planner-grants.internal/v1/grant/";
const MAX_CIPHERTEXT: usize = 64 * 1024;
const IDLE_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000;

const ABSOLUTE_TTL_MS: u64 = 3 * IDLE_TTL_MS;

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn unavailable() -> io::Error {
    io::Error::other("Planner grant store unavailable")
}

#[derive(Clone)]
pub(super) struct GrantStore {
    client: reqwest::Client,
    base: Url,
    key: Arc<LessSafeKey>,
    refresh_key: Arc<hmac::Key>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    pub(super) did: Did,
    pub(super) client: String,
    pub(super) resource: String,
    pub(super) scope: String,
    pub(super) expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    absolute_expires: Option<u64>,
    pub(super) access_expires: u64,
    access: [u8; 32],
    refresh: [u8; 32],
    pub(super) upstream: Session,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) account_label: Option<String>,
}

pub(super) struct Pair {
    pub(super) access: String,
    pub(super) refresh: String,
}

impl Record {
    pub(super) fn new(
        did: Did,
        client: String,
        resource: String,
        scope: String,
        upstream: Session,
    ) -> Self {
        Self {
            did,
            client,
            resource,
            scope,
            expires: now_ms() + IDLE_TTL_MS,
            absolute_expires: None,
            access_expires: 0,
            access: [0; 32],
            refresh: [0; 32],
            upstream,
            account_label: None,
        }
    }

    pub(super) fn begin_connector_lifetime(&mut self) {
        self.absolute_expires = Some(self.expires + ABSOLUTE_TTL_MS - IDLE_TTL_MS);
    }

    pub(super) fn renew_connector_lifetime(&mut self, now: u64) {
        if let Some(absolute) = self.absolute_expires {
            self.expires = (now + IDLE_TTL_MS).min(absolute);
        }
    }

    pub(super) fn rotate(&mut self, id: &str, store: &GrantStore) -> Pair {
        let access = format!("{id}.{}", nonce());
        let refresh = store.issue_refresh(id);
        self.access = fingerprint(&access);
        self.refresh = fingerprint(&refresh);
        self.access_expires = (now_ms() + super::TOKEN_TTL.as_millis() as u64).min(self.expires);
        Pair { access, refresh }
    }

    pub(super) fn has_access(&self, token: &str) -> bool {
        now_ms() < self.access_expires && self.matches_access(token)
    }

    pub(super) fn access_seconds(&self) -> u64 {
        self.access_expires.saturating_sub(now_ms()).div_ceil(1000)
    }

    pub(super) fn matches_access(&self, token: &str) -> bool {
        bool::from(self.access.ct_eq(&fingerprint(token)))
    }

    pub(super) fn matches_refresh(&self, token: &str) -> bool {
        bool::from(self.refresh.ct_eq(&fingerprint(token)))
    }
}

pub(super) fn family_id(token: &str) -> Option<&str> {
    let (id, secret) = token.split_once('.')?;
    (opaque(id) && opaque(secret)).then_some(id)
}

impl GrantStore {
    pub(super) fn open(key_path: &Path) -> io::Result<Self> {
        Self::at(key_path, Url::parse(HOST).expect("fixed grant store URL"))
    }

    pub(super) fn at(key_path: &Path, base: Url) -> io::Result<Self> {
        Self::with_key_context(key_path, base, b"crate-planner/mcp-grants/encryption/v1")
    }

    pub(super) fn open_workspace(key_path: &Path) -> io::Result<Self> {
        Self::at_workspace(key_path, Url::parse(HOST).expect("fixed grant store URL"))
    }

    pub(super) fn at_workspace(key_path: &Path, base: Url) -> io::Result<Self> {
        Self::with_key_context(
            key_path,
            base,
            b"crate-planner/workspace-sessions/encryption/v1",
        )
    }

    fn with_key_context(key_path: &Path, base: Url, context: &[u8]) -> io::Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| unavailable())?;
        let raw = storage::read_private(key_path, 32)?;
        if raw.len() != 32 {
            return Err(unavailable());
        }
        let master = hmac::Key::new(hmac::HMAC_SHA256, &raw);
        let encryption = hmac::sign(&master, context);
        let refresh = hmac::sign(&master, b"crate-planner/mcp-grants/refresh/v1");
        Ok(Self {
            client,
            base,
            key: Arc::new(LessSafeKey::new(
                UnboundKey::new(&AES_256_GCM, encryption.as_ref()).map_err(|_| unavailable())?,
            )),
            refresh_key: Arc::new(hmac::Key::new(hmac::HMAC_SHA256, refresh.as_ref())),
        })
    }

    fn issue_refresh(&self, id: &str) -> String {
        let unsigned = format!("{id}.{}", nonce());
        let tag = hmac::sign(&self.refresh_key, unsigned.as_bytes());
        format!("{unsigned}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()))
    }

    pub(super) fn seal_registration(&self, aad: &[u8], plain: Vec<u8>) -> io::Result<Vec<u8>> {
        storage::seal(&self.key, aad, plain)
    }

    pub(super) fn open_registration<'a>(
        &self,
        aad: &[u8],
        bytes: &'a mut [u8],
    ) -> io::Result<&'a [u8]> {
        storage::unseal(&self.key, aad, bytes)
    }

    fn marker_url(&self, id: &str) -> io::Result<Url> {
        self.url(id)?
            .join(&format!("../dcr-client/{id}"))
            .map_err(|_| unavailable())
    }

    pub(super) async fn registration_marker(&self, id: &str) -> io::Result<Option<u64>> {
        let response = self
            .client
            .get(self.marker_url(id)?)
            .send()
            .await
            .map_err(|_| unavailable())?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if response.status() != StatusCode::OK {
            return Err(unavailable());
        }
        let mut bytes = response.bytes().await.map_err(|_| unavailable())?.to_vec();
        let aad = format!("crate-planner:dcr-active:v1:{id}");
        let plain = self.open_registration(aad.as_bytes(), &mut bytes)?;
        serde_json::from_slice(plain)
            .map(Some)
            .map_err(|_| unavailable())
    }

    pub(super) fn refresh_family<'a>(&self, token: &'a str) -> Option<&'a str> {
        let (unsigned, signature) = token.rsplit_once('.')?;
        let id = family_id(unsigned)?;
        if !opaque(signature) {
            return None;
        }
        let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
        hmac::verify(&self.refresh_key, unsigned.as_bytes(), &signature).ok()?;
        Some(id)
    }

    fn url(&self, id: &str) -> io::Result<Url> {
        if !opaque(id) {
            return Err(unavailable());
        }
        self.base.join(id).map_err(|_| unavailable())
    }

    fn aad(id: &str) -> Vec<u8> {
        format!("crate-planner:mcp-grant:v1:{id}").into_bytes()
    }

    pub(super) async fn load(&self, id: &str) -> io::Result<Option<(String, Record)>> {
        let response = self
            .client
            .get(self.url(id)?)
            .send()
            .await
            .map_err(|_| unavailable())?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if response.status() != StatusCode::OK {
            return Err(unavailable());
        }
        let version = response
            .headers()
            .get(header::ETAG)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(unavailable)?
            .to_owned();
        let body = response.bytes().await.map_err(|_| unavailable())?;
        if body.len() > MAX_CIPHERTEXT {
            return Err(unavailable());
        }
        let mut body = body.to_vec();
        let plain = storage::unseal(&self.key, &Self::aad(id), &mut body)?;
        let record: Record = serde_json::from_slice(plain).map_err(|_| unavailable())?;
        Ok((record.expires > now_ms()).then_some((version, record)))
    }

    pub(super) async fn put(
        &self,
        id: &str,
        version: Option<&str>,
        record: &Record,
    ) -> io::Result<bool> {
        let plain = serde_json::to_vec(record).map_err(|_| unavailable())?;
        let body = storage::seal(&self.key, &Self::aad(id), plain)?;
        if body.len() > MAX_CIPHERTEXT {
            return Err(unavailable());
        }
        let request = self
            .client
            .put(self.url(id)?)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header("x-grant-expires", record.expires)
            .body(body);
        let request = if let Some(absolute) = record.absolute_expires {
            request.header("x-grant-absolute-expires", absolute)
        } else {
            request
        };
        // The Worker commits the active-registration marker with the grant.
        // Otherwise a grant could succeed and its already-registered client expire.
        let request = if let Some(marker) = super::dcr::marker_id(&record.client) {
            let aad = format!("crate-planner:dcr-active:v1:{marker}");
            let plain = serde_json::to_vec(&record.expires).map_err(|_| unavailable())?;
            let sealed = self.seal_registration(aad.as_bytes(), plain)?;
            request
                .header("x-dcr-marker-id", marker)
                .header("x-dcr-marker", URL_SAFE_NO_PAD.encode(sealed))
        } else {
            request
        };
        let request = match version {
            Some(version) => request.header(header::IF_MATCH, version),
            None => request.header(header::IF_NONE_MATCH, "*"),
        };
        match request.send().await.map_err(|_| unavailable())?.status() {
            StatusCode::CREATED | StatusCode::NO_CONTENT => Ok(true),
            StatusCode::PRECONDITION_FAILED => Ok(false),
            _ => Err(unavailable()),
        }
    }

    pub(super) async fn remove(&self, id: &str, version: &str) -> io::Result<bool> {
        match self
            .client
            .delete(self.url(id)?)
            .header(header::IF_MATCH, version)
            .send()
            .await
            .map_err(|_| unavailable())?
            .status()
        {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::PRECONDITION_FAILED => Ok(false),
            _ => Err(unavailable()),
        }
    }
}

#[derive(Clone)]
pub(super) struct BoundSession {
    pub(super) grants: GrantStore,
    pub(super) family: String,
    pub(super) did: Did,
    pub(super) pds: Url,
    pub(super) scopes: Vec<String>,
}

impl BoundSession {
    pub(super) fn valid(&self, session: &Session) -> bool {
        let set = &session.token_set;
        set.sub == self.did
            && Url::parse(&set.iss).ok().as_ref() == Some(&self.pds)
            && Url::parse(&set.aud).ok().as_ref() == Some(&self.pds)
            && crate::oauth_scopes::same_scopes(
                self.scopes.iter().map(String::as_str),
                set.scope.as_deref().unwrap_or_default(),
                self.did.as_str(),
            )
            && serde_json::to_value(&set.token_type).ok() == Some(serde_json::json!("DPoP"))
            && !set.access_token.is_empty()
            && set
                .refresh_token
                .as_ref()
                .is_some_and(|token| !token.is_empty())
    }
}

impl Store<Did, Session> for BoundSession {
    type Error = io::Error;

    async fn get(&self, did: &Did) -> io::Result<Option<Session>> {
        if did != &self.did {
            return Err(unavailable());
        }
        let Some((_, record)) = self.grants.load(&self.family).await? else {
            return Ok(None);
        };
        if record.did != self.did || !self.valid(&record.upstream) {
            return Err(unavailable());
        }
        Ok(Some(record.upstream))
    }

    async fn set(&self, did: Did, value: Session) -> io::Result<()> {
        if did != self.did || !self.valid(&value) {
            return Err(unavailable());
        }
        for _ in 0..4 {
            let (version, mut record) = self
                .grants
                .load(&self.family)
                .await?
                .ok_or_else(unavailable)?;
            if record.did != self.did {
                return Err(unavailable());
            }
            record.upstream = value.clone();
            if self
                .grants
                .put(&self.family, Some(&version), &record)
                .await?
            {
                return Ok(());
            }
        }
        Err(unavailable())
    }

    async fn del(&self, did: &Did) -> io::Result<()> {
        if did != &self.did {
            return Err(unavailable());
        }
        self.clear().await
    }

    async fn clear(&self) -> io::Result<()> {
        for _ in 0..4 {
            let Some((version, _)) = self.grants.load(&self.family).await? else {
                return Ok(());
            };
            if self.grants.remove(&self.family, &version).await? {
                return Ok(());
            }
        }
        Err(unavailable())
    }
}

impl SessionStore for BoundSession {}
