use std::{
    collections::{HashMap, VecDeque},
    env,
    future::Future,
    path::Path,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, RawQuery, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;

use crate::{
    hosted::{MCP_PATH, METADATA_PATH, SCOPE, catalog_router, endpoint, json_response},
    mcp::Catalog,
};

mod agent_discovery;
mod dcr;
mod goal_page;
mod mcp_store;
pub(crate) mod pds;
mod private;
mod rhythm_agent;
mod rhythms;
mod weekly;

const CLAUDE_PUBLIC_CLIENT: &str = "https://claude.ai/oauth/mcp-oauth-client-metadata";
const CLAUDE_REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";
const MUSE_METADATA: &str = "/.well-known/muse-client.json";
const MUSE_PUBLIC_CLIENT: &str = "https://planner.crate.social/.well-known/muse-client.json";
const MUSE_REDIRECT: &str = "https://agent.meta.ai/api/hatch/oauth/callback";
const CALLBACK: &str = "/oauth/atproto/callback";
const AT_CLIENT: &str = "/oauth/atproto/client-metadata.json";
const BROWSER_COOKIE: &str = "__Host-planner-oauth";
const LOGIN_TTL: Duration = Duration::from_secs(300);
const CODE_TTL: Duration = Duration::from_secs(60);
const TOKEN_TTL: Duration = Duration::from_secs(300);
const LIMIT: usize = 64;
const STARTS_PER_WINDOW: usize = 8;
const MAX_START_BUCKETS: usize = 512;
const START_WINDOW: Duration = Duration::from_secs(60);

type LoginResult<T> = Pin<Box<dyn Future<Output = Result<T, ()>> + Send>>;
type FinishLogin =
    Box<dyn FnOnce(atrium_oauth::CallbackParams) -> LoginResult<VerifiedLogin> + Send>;

struct VerifiedLogin {
    did: String,
    goals: Option<private::GoalGrant>,
    weekly: Option<weekly::WeeklyGrant>,
    weekly_setup: Option<weekly::SetupGrant>,
    rhythms: Option<rhythms::BrowserGrant>,
    weekly_session: Option<atrium_oauth::store::session::Session>,
    rhythm_agent: Option<rhythm_agent::AgentGrant>,
}

struct UpstreamFlow {
    did: String,
    authorize: String,
    state: String,
    issuer: String,
    finish: FinishLogin,
}

trait Upstream: Send + Sync {
    fn start(&self) -> LoginResult<UpstreamFlow>;
    fn metadata(&self) -> Value;
    fn browser_pds_origin(&self) -> Option<String> {
        None
    }
    fn mcp_store(&self) -> Option<&mcp_store::GrantStore> {
        None
    }
    fn accepts_mcp_session(
        &self,
        _: &atrium_api::types::string::Did,
        _: &atrium_oauth::store::session::Session,
    ) -> bool {
        false
    }
    fn restore_mcp(
        &self,
        _: String,
        _: atrium_api::types::string::Did,
    ) -> LoginResult<Arc<rhythm_agent::AgentGrant>> {
        Box::pin(async { Err(()) })
    }
    fn workspace_store(&self) -> Option<&mcp_store::GrantStore> {
        None
    }
    fn valid_workspace_session(&self, _: &mcp_store::Record) -> bool {
        false
    }
    fn restore_workspace(
        &self,
        _: String,
        _: mcp_store::Record,
    ) -> LoginResult<Arc<rhythms::BrowserGrant>> {
        Box::pin(async { Err(()) })
    }
    fn selects_account(&self) -> bool {
        false
    }
    fn permits_account(&self, _: &str) -> bool {
        false
    }
    fn start_for(&self, _: String, _: bool) -> LoginResult<UpstreamFlow> {
        Box::pin(async { Err(()) })
    }
    fn start_browser_for(&self, account: String, setup: bool) -> LoginResult<UpstreamFlow> {
        self.start_for(account, setup)
    }
    fn weekly_browser_metadata(&self) -> Option<Value> {
        None
    }
    fn start_weekly_browser(&self, account: Option<String>) -> LoginResult<UpstreamFlow> {
        match account {
            Some(account) => self.start_for(account, false),
            None => self.start(),
        }
    }
    fn durable_weekly(&self) -> bool {
        false
    }
    fn persist_weekly(&self, _: &str, _: VerifiedLogin) -> LoginResult<()> {
        Box::pin(async { Err(()) })
    }
    fn restore_weekly(&self, _: &str) -> LoginResult<(VerifiedLogin, u64)> {
        Box::pin(async { Err(()) })
    }
    fn remove_weekly(&self, _: &str) -> Result<(), ()> {
        Ok(())
    }
    fn setup_metadata(&self) -> Option<Value> {
        None
    }
    fn rhythms_metadata(&self) -> Option<Value> {
        None
    }
    fn start_rhythms(&self, _: String) -> LoginResult<UpstreamFlow> {
        Box::pin(async { Err(()) })
    }
    fn start_setup(&self) -> LoginResult<UpstreamFlow> {
        Box::pin(async { Err(()) })
    }
}

struct Client {
    secret: [u8; 32],
}

struct Pending {
    expires: Instant,
    request: Authorize,
    upstream_did: String,
    upstream_state: String,
    upstream_issuer: String,
    finish: FinishLogin,
}

struct Approval {
    expires: Instant,
    request: Authorize,
    login: VerifiedLogin,
    csrf: [u8; 32],
}

struct Code {
    renewable: bool,
    expires: Instant,
    request: Authorize,
    login: VerifiedLogin,
}

struct Grant {
    expires: Instant,
    client: String,
    browser_goal: Option<String>,
    login: VerifiedLogin,
}

#[derive(Default)]
struct FlowStore {
    sign_in_starts: HashMap<Option<std::net::IpAddr>, VecDeque<Instant>>,
    registrations: dcr::Limits,
    pending: HashMap<String, Pending>,
    approvals: HashMap<String, Approval>,
    codes: HashMap<[u8; 32], Code>,
    grants: HashMap<[u8; 32], Grant>,
}

impl FlowStore {
    fn prune(&mut self) {
        let now = Instant::now();
        self.pending.retain(|_, record| record.expires > now);
        self.approvals.retain(|_, record| record.expires > now);
        self.codes.retain(|_, record| record.expires > now);
        self.grants.retain(|_, record| record.expires > now);
    }

    fn admit_start(&mut self, ip: Option<std::net::IpAddr>, now: Instant) -> bool {
        if self.pending.len() >= LIMIT {
            return false;
        }
        self.sign_in_starts.retain(|_, starts| {
            while starts
                .front()
                .is_some_and(|time| now.duration_since(*time) >= START_WINDOW)
            {
                starts.pop_front();
            }
            !starts.is_empty()
        });
        if self.sign_in_starts.len() >= MAX_START_BUCKETS && !self.sign_in_starts.contains_key(&ip)
        {
            return false;
        }
        let starts = self.sign_in_starts.entry(ip).or_default();
        if starts.len() >= STARTS_PER_WINDOW {
            return false;
        }
        starts.push_back(now);
        true
    }
}

struct Broker {
    resource: Url,
    issuer: String,
    operator: String,
    scope: &'static str,
    goal_editing: bool,
    goal_space_key: Option<String>,
    clients: HashMap<String, Client>,
    upstream: Box<dyn Upstream>,
    store: tokio::sync::Mutex<FlowStore>,
    starts: tokio::sync::Semaphore,
}

impl Broker {
    fn supports_claude_published_identity(&self) -> bool {
        matches!(self.scope, weekly::SCOPE | rhythm_agent::SCOPE) && self.upstream.selects_account()
    }

    fn muse_client_id(&self) -> Option<String> {
        if !self.upstream.selects_account() {
            return None;
        }
        match self.scope {
            weekly::SCOPE => Some(MUSE_PUBLIC_CLIENT.into()),
            rhythm_agent::SCOPE => Some(format!("{}{}", self.issuer, MUSE_METADATA)),
            _ => None,
        }
    }

    fn is_muse_client(&self, id: &str) -> bool {
        self.muse_client_id().as_deref() == Some(id)
    }

    fn is_public_client(&self, id: &str) -> bool {
        if id == CLAUDE_PUBLIC_CLIENT {
            return self.supports_claude_published_identity();
        }
        self.is_muse_client(id) || dcr::Registration::decode(self, id).is_some()
    }

    fn allows_redirect(&self, id: &str, redirect: &str) -> bool {
        if self.is_muse_client(id) {
            return redirect == MUSE_REDIRECT;
        }
        if let Some(registration) = dcr::Registration::decode(self, id) {
            return registration.allows(redirect);
        }
        self.knows_client(id) && redirect == CLAUDE_REDIRECT
    }

    fn client_redirect(&self, request: &Authorize) -> Url {
        Url::parse(&request.redirect_uri).expect("validated OAuth callback")
    }

    fn knows_client(&self, id: &str) -> bool {
        self.is_public_client(id) || self.clients.contains_key(id)
    }
}

#[derive(Deserialize)]
struct Authorize {
    response_type: String,
    client_id: String,
    redirect_uri: String,
    resource: String,
    scope: Option<String>,
    state: String,
    code_challenge: String,
    code_challenge_method: String,
    account: Option<String>,
    #[serde(skip)]
    browser_goal: Option<String>,
}

#[derive(Deserialize)]
struct Exchange {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    resource: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
}

#[derive(Deserialize)]
struct Revoke {
    token: String,
    client_id: Option<String>,
    client_secret: Option<String>,
}

fn nonce() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn fingerprint(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn opaque(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}

fn verifier(value: &str) -> bool {
    (43..=128).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~".contains(&c))
}

fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}

fn error(status: StatusCode, code: &str) -> Response {
    let mut response = json_response(json!({"error":code}));
    *response.status_mut() = status;
    no_store(response)
}

fn invalid_client() -> Response {
    let mut response = error(StatusCode::UNAUTHORIZED, "invalid_client");
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static("Basic realm=\"planner\""),
    );
    response
}

fn redirect(location: &str, cookie: String) -> Response {
    no_store(
        (
            StatusCode::SEE_OTHER,
            [
                (header::LOCATION, location.to_owned()),
                (header::SET_COOKIE, cookie),
            ],
        )
            .into_response(),
    )
}

fn cookie(value: &str, seconds: u64) -> String {
    format!("{BROWSER_COOKIE}={value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={seconds}")
}

fn browser_binding(headers: &HeaderMap) -> Option<&str> {
    cookie_value(headers, BROWSER_COOKIE)
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(key, value)| (key == name).then_some(value));
    let value = values.next().filter(|value| opaque(value))?;
    values.next().is_none().then_some(value)
}

fn sign_in_busy() -> Response {
    let mut response = error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable");
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
    response
}

impl Broker {
    fn permits_account(&self, did: &str) -> bool {
        if self.upstream.selects_account() {
            self.upstream.permits_account(did)
        } else {
            self.operator == did
        }
    }
}

// The container is reached through the Worker, which forwards Cloudflare's edge address.
fn edge_ip(headers: &HeaderMap) -> Option<std::net::IpAddr> {
    let mut values = headers.get_all("cf-connecting-ip").iter();
    let ip = values
        .next()?
        .to_str()
        .ok()?
        .parse::<std::net::IpAddr>()
        .ok()?;
    values.next().is_none().then(|| ip.to_canonical())
}

async fn authorize(
    State(broker): State<Arc<Broker>>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    let Some(request) = raw
        .filter(|q| q.len() <= 4096)
        .and_then(|q| serde_html_form::from_str::<Authorize>(&q).ok())
    else {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    if request.response_type != "code"
        || !broker.allows_redirect(&request.client_id, &request.redirect_uri)
        || request.resource != broker.resource.as_str()
        || request
            .scope
            .as_deref()
            .is_some_and(|scope| scope != broker.scope)
        || request.state.is_empty()
        || request.state.len() > 512
        || request.code_challenge_method != "S256"
        || !opaque(&request.code_challenge)
    {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    match dcr::stale(&broker, &request.client_id).await {
        None => {}
        Some(dcr::Stale::Expired) => {
            let mut response = json_response(json!({
                "error": "invalid_client",
                "error_description": "This client registration expired unused. Register again at /oauth/register.",
            }));
            *response.status_mut() = StatusCode::BAD_REQUEST;
            return no_store(response);
        }
        Some(dcr::Stale::Unavailable) => return durable_unavailable(),
    }
    if broker.upstream.selects_account() && request.account.is_none() {
        return weekly::agent_account_page(&request, broker.scope);
    }
    start_authorization(&broker, &headers, request).await
}

fn planner_scope(scope: &str) -> bool {
    matches!(scope, weekly::SCOPE | rhythm_agent::SCOPE)
}

fn is_setup(scope: &str, target: Option<&str>) -> bool {
    planner_scope(scope) && target == Some(weekly::SETUP_TARGET)
}

async fn start_authorization(broker: &Broker, headers: &HeaderMap, request: Authorize) -> Response {
    let Ok(_permit) = broker.starts.try_acquire() else {
        return sign_in_busy();
    };
    {
        let mut store = broker.store.lock().await;
        store.prune();
        if !store.admit_start(edge_ip(headers), Instant::now()) {
            return sign_in_busy();
        }
    }
    let setup = is_setup(broker.scope, request.browser_goal.as_deref());
    let workspace = request.browser_goal.as_deref() == Some(rhythms::TARGET);
    let flow = match (broker.upstream.selects_account(), &request.account) {
        (true, Some(account)) if workspace && account.len() <= 253 => {
            broker.upstream.start_rhythms(account.clone()).await
        }
        (true, Some(account))
            if request.browser_goal.as_deref() == Some(weekly::TARGET) && account.len() <= 253 =>
        {
            broker
                .upstream
                .start_weekly_browser(Some(account.clone()))
                .await
        }
        (false, None) if request.browser_goal.as_deref() == Some(weekly::TARGET) => {
            broker.upstream.start_weekly_browser(None).await
        }
        (true, Some(account)) if account.len() <= 253 => {
            if request.browser_goal.is_some() {
                broker
                    .upstream
                    .start_browser_for(account.clone(), setup)
                    .await
            } else {
                broker.upstream.start_for(account.clone(), setup).await
            }
        }
        (false, None) if setup => broker.upstream.start_setup().await,
        (false, None) => broker.upstream.start().await,
        _ => return error(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    let Ok(flow) = flow else {
        return error(StatusCode::BAD_GATEWAY, "temporarily_unavailable");
    };
    let browser_goal = request.browser_goal.is_some();
    let direct_weekly = matches!(
        request.browser_goal.as_deref(),
        Some(weekly::TARGET | weekly::SETUP_TARGET)
    ) && broker.upstream.browser_pds_origin().is_some_and(|origin| {
        Url::parse(&flow.authorize).is_ok_and(|url| url.origin().ascii_serialization() == origin)
    });
    let weekly = planner_scope(broker.scope);
    let binding = nonce();
    let mut store = broker.store.lock().await;
    store.prune();
    if store.pending.len() >= LIMIT {
        return sign_in_busy();
    }
    store.pending.insert(
        binding.clone(),
        Pending {
            expires: Instant::now() + LOGIN_TTL,
            request,
            upstream_did: flow.did,
            upstream_state: flow.state,
            upstream_issuer: flow.issuer,
            finish: flow.finish,
        },
    );
    let cookie = cookie(&binding, LOGIN_TTL.as_secs());
    if browser_goal && !direct_weekly {
        goal_page::continue_to_pds(&flow.authorize, cookie, weekly)
    } else {
        redirect(&flow.authorize, cookie)
    }
}

#[derive(Deserialize)]
struct UpstreamCallback {
    state: String,
    iss: String,
    code: Option<String>,
    error: Option<String>,
}

fn deny_client(broker: &Broker, request: &Authorize) -> Response {
    let mut target = broker.client_redirect(request);
    target
        .query_pairs_mut()
        .append_pair("state", &request.state)
        .append_pair("error", "access_denied");
    redirect(target.as_str(), cookie("", 0))
}

async fn callback(
    State(broker): State<Arc<Broker>>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Response {
    let Some(binding) = browser_binding(&headers) else {
        return if planner_scope(broker.scope) && broker.upstream.setup_metadata().is_some() {
            weekly::expired_setup()
        } else {
            error(StatusCode::BAD_REQUEST, "invalid_request")
        };
    };
    let Some(incoming) = raw
        .filter(|q| q.len() <= 4096)
        .and_then(|q| serde_html_form::from_str::<UpstreamCallback>(&q).ok())
    else {
        return expired_browser_consent(&broker);
    };
    let cancelled = match (incoming.code.as_deref(), incoming.error.as_deref()) {
        (Some(code), None) if !code.is_empty() => false,
        (None, Some("access_denied")) => true,
        _ => return expired_browser_consent(&broker),
    };
    let pending = {
        let mut store = broker.store.lock().await;
        store.prune();
        let matches = store.pending.get(binding).is_some_and(|pending| {
            pending.upstream_issuer == incoming.iss
                && bool::from(
                    pending
                        .upstream_state
                        .as_bytes()
                        .ct_eq(incoming.state.as_bytes()),
                )
        });
        if !matches {
            return expired_browser_consent(&broker);
        }
        store
            .pending
            .remove(binding)
            .expect("verified pending flow remains under lock")
    };
    if cancelled {
        if let Some(goal) = &pending.request.browser_goal {
            return if goal == rhythms::TARGET {
                rhythms::cancel(&broker)
            } else if planner_scope(broker.scope) {
                weekly::cancel(&broker)
            } else {
                goal_page::cancel(&broker, goal)
            };
        }
        return deny_client(&broker, &pending.request);
    }
    let params = atrium_oauth::CallbackParams {
        code: incoming.code.expect("success callback includes a code"),
        state: Some(incoming.state),
        iss: Some(incoming.iss),
    };
    let setup = is_setup(broker.scope, pending.request.browser_goal.as_deref());
    let Ok(login) = (pending.finish)(params).await else {
        if planner_scope(broker.scope)
            && pending.request.browser_goal.is_some()
            && broker.upstream.setup_metadata().is_some()
        {
            return weekly::setup_error(
                "We couldn’t verify your Planner Space. Try signing in again.",
            );
        }
        return error(StatusCode::BAD_REQUEST, "invalid_grant");
    };
    let workspace = pending.request.browser_goal.as_deref() == Some(rhythms::TARGET);
    if login.did != pending.upstream_did
        || !broker.permits_account(&login.did)
        || login.goals.is_some() != (broker.scope == private::SCOPE)
        || login.weekly_setup.is_some() != (setup && planner_scope(broker.scope))
        || pending.expires <= Instant::now()
    {
        return error(StatusCode::FORBIDDEN, "access_denied");
    }
    let missing_space = if workspace {
        login.rhythms.is_none()
    } else if pending.request.browser_goal.is_some() || broker.scope == weekly::SCOPE {
        login.weekly.is_none()
    } else {
        login.rhythm_agent.is_none()
    };
    if planner_scope(broker.scope) && !setup && missing_space {
        if pending.request.browser_goal.is_some() && broker.upstream.setup_metadata().is_some() {
            let mut request = pending.request;
            request.browser_goal = Some(weekly::SETUP_TARGET.into());
            request.account = broker.upstream.selects_account().then_some(login.did);
            return start_authorization(&broker, &headers, request).await;
        }
        if pending.request.browser_goal.is_none() {
            return deny_client(&broker, &pending.request);
        }
        return weekly::setup_error("This account doesn’t have a Planner Space.");
    }
    if workspace {
        return rhythms::complete(&broker, login).await;
    }
    // The callback above verifies the DID selected when the handle was resolved.
    let account = pending
        .request
        .account
        .as_deref()
        .and_then(|value| {
            atrium_api::types::string::Handle::new(
                value.trim_start_matches('@').to_ascii_lowercase(),
            )
            .ok()
        })
        .map(|handle| {
            format!(
                "<p>Atmosphere handle: <code>@{}</code></p>",
                goal_page::escape(handle.as_str())
            )
        })
        .unwrap_or_default();
    let client = &pending.request.client_id;
    let redirect = &pending.request.redirect_uri;
    let registered = dcr::Registration::decode(&broker, client).is_some();
    let redirect_origin = dcr::redirect_origin(&broker, client, redirect);
    let notice = if registered {
        dcr::consent_notice(&broker, client, redirect)
    } else if pending.request.browser_goal.is_none() {
        // Use the redirect stored in the validated authorization, not callback input.
        let target = broker.client_redirect(&pending.request);
        let host = target
            .host_str()
            .expect("configured client redirect has a host");
        format!(
            "<p>After you choose, you return to <strong class=\"redirect-host\">{}</strong>.</p>",
            goal_page::escape(host)
        )
    } else {
        String::new()
    };
    let account = format!("{notice}{account}");
    if registered && login.weekly_session.is_none() {
        return deny_client(&broker, &pending.request);
    }
    let mut store = broker.store.lock().await;
    store.prune();
    if store.approvals.len() >= LIMIT {
        return error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable");
    }
    let csrf = nonce();
    store.approvals.insert(
        binding.to_owned(),
        Approval {
            expires: pending.expires,
            request: pending.request,
            login,
            csrf: fingerprint(&csrf),
        },
    );
    let is_browser = store
        .approvals
        .get(binding)
        .is_some_and(|approval| approval.request.browser_goal.is_some());
    let (description, button) = if setup {
        (
            "Create a private Space on your Atmosphere account to store your weekly reflections. You’ll sign in separately to read and save reflections.",
            "Create Planner Space",
        )
    } else if broker.scope == rhythm_agent::SCOPE && !is_browser {
        (
            "Your agent can read your private Planner Space and change daily plans, tasks, calendar events, routines, meeting notes, goals, reviews, Compass scores and annual Realign drafts. It can also finalize an annual plan. Data it reads is shared with the connected agent.",
            "Allow Planner access",
        )
    } else if planner_scope(broker.scope) {
        if is_browser {
            (
                "Read and save weekly reflections in your private Planner Space.",
                "Open weekly review",
            )
        } else {
            (
                "Your agent can read and save weekly reflections in your private Planner Space. Reflections it reads are shared with the connected agent.",
                "Allow weekly reflection access",
            )
        }
    } else if is_browser {
        (
            "Open this goal in your private planner Space.",
            "Open planner goal",
        )
    } else if broker.scope == private::SCOPE {
        (
            "Claude can create goals and read goals by exact key in your private planner Space. Goal content returned by these tools is shared with Claude.",
            "Allow private goal access",
        )
    } else {
        (
            "Claude can list templates and read the planner package description. Your private planner records stay in your Space.",
            "Allow catalog access",
        )
    };
    let title = if setup {
        "Set up Planner Space"
    } else if is_browser && planner_scope(broker.scope) {
        "Open weekly review"
    } else if planner_scope(broker.scope) {
        "Connect your agent"
    } else {
        "Connect Claude to Planner"
    };
    if matches!(broker.scope, weekly::SCOPE | rhythm_agent::SCOPE) {
        let renewable = !is_browser
            && broker.scope == rhythm_agent::SCOPE
            && broker.upstream.mcp_store().is_some()
            && store
                .approvals
                .get(binding)
                .is_some_and(|approval| approval.login.weekly_session.is_some());
        let mut response = weekly::consent_page(
            title,
            description,
            &account,
            &csrf,
            button,
            renewable && !registered,
        );
        if let Some(origin) = redirect_origin {
            let name = header::CONTENT_SECURITY_POLICY;
            let policy = response.headers()[&name]
                .to_str()
                .expect("static policy")
                .replace(
                    "form-action 'self';",
                    &format!("form-action 'self' {origin};"),
                );
            response.headers_mut().insert(
                name,
                header::HeaderValue::from_str(&policy).expect("canonical redirect origin"),
            );
        }
        return response;
    }
    no_store((
        [(header::CONTENT_SECURITY_POLICY, "default-src 'none'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'")],
        Html(format!(r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>{title}</title><main><h1>{title}</h1><p>{description}</p>{account}<form action="/oauth/consent" method="post"><input type="hidden" name="csrf" value="{csrf}"><button name="decision" value="allow">{button}</button> <button name="decision" value="deny">Cancel</button></form></main></html>"#)),
    ).into_response())
}

#[derive(Deserialize)]
struct Decision {
    csrf: String,
    decision: String,
    stay_connected: Option<String>,
}

fn expired_browser_consent(broker: &Broker) -> Response {
    if planner_scope(broker.scope) && broker.upstream.setup_metadata().is_some() {
        return weekly::expired_setup();
    }
    error(StatusCode::BAD_REQUEST, "invalid_grant")
}

async fn consent(State(broker): State<Arc<Broker>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(choice) = form::<Decision>(&headers, &body) else {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    if !opaque(&choice.csrf) || !matches!(choice.decision.as_str(), "allow" | "deny") {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    let Some(binding) = browser_binding(&headers) else {
        return expired_browser_consent(&broker);
    };
    let mut store = broker.store.lock().await;
    store.prune();
    let Some(approval) = store.approvals.get(binding) else {
        return expired_browser_consent(&broker);
    };
    if !bool::from(approval.csrf.ct_eq(&fingerprint(&choice.csrf))) {
        return expired_browser_consent(&broker);
    }
    let approval = store
        .approvals
        .remove(binding)
        .expect("approval is present under lock");
    if let Some(goal) = approval.request.browser_goal {
        if planner_scope(broker.scope) && goal == weekly::SETUP_TARGET {
            drop(store);
            return weekly::finish_setup(&broker, approval.login, choice.decision == "allow").await;
        }
        if planner_scope(broker.scope) {
            drop(store);
            return weekly::complete(&broker, approval.login, choice.decision == "allow").await;
        }
        return goal_page::complete(
            &broker,
            &mut store,
            approval.login,
            &goal,
            choice.decision == "allow",
        );
    }
    if choice.decision == "deny" {
        return deny_client(&broker, &approval.request);
    }
    let mut target = broker.client_redirect(&approval.request);
    target
        .query_pairs_mut()
        .append_pair("state", &approval.request.state);
    if store.codes.len() >= LIMIT {
        return error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable");
    }
    let code = nonce();
    target.query_pairs_mut().append_pair("code", &code);
    let registered = dcr::Registration::decode(&broker, &approval.request.client_id).is_some();
    store.codes.insert(
        fingerprint(&code),
        Code {
            renewable: (registered || choice.stay_connected.as_deref() == Some("yes"))
                && broker.scope == rhythm_agent::SCOPE
                && broker.upstream.mcp_store().is_some()
                && approval.login.weekly_session.is_some(),
            expires: Instant::now() + CODE_TTL,
            request: approval.request,
            login: approval.login,
        },
    );
    redirect(target.as_str(), cookie("", 0))
}

fn credentials(
    headers: &HeaderMap,
    id: Option<String>,
    secret: Option<String>,
) -> Option<(String, String)> {
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let Some(value) = auth.next() else {
        return Some((id?, secret?));
    };
    if auth.next().is_some() || id.is_some() || secret.is_some() {
        return None;
    }
    let (scheme, encoded) = value.to_str().ok()?.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Basic") || encoded.len() > 1024 {
        return None;
    }
    let decoded = STANDARD.decode(encoded).ok()?;
    let (id, secret) = std::str::from_utf8(&decoded).ok()?.split_once(':')?;
    let decode = |part: &str| {
        let form = format!("value={part}");
        let mut pairs = url::form_urlencoded::parse(form.as_bytes());
        let (_, value) = pairs.next()?;
        pairs.next().is_none().then(|| value.into_owned())
    };
    Some((decode(id)?, decode(secret)?))
}

fn client_id(
    broker: &Broker,
    headers: &HeaderMap,
    id: Option<String>,
    secret: Option<String>,
) -> Option<String> {
    if id.as_deref().is_some_and(|id| broker.is_public_client(id)) {
        return if !headers.contains_key(header::AUTHORIZATION) && secret.is_none() {
            id
        } else {
            None
        };
    }
    let (id, secret) = credentials(headers, id, secret)?;
    let client = broker.clients.get(&id)?;
    if broker.is_public_client(&id) {
        return None;
    }
    bool::from(client.secret.ct_eq(&fingerprint(&secret))).then_some(id)
}

fn form<T: serde::de::DeserializeOwned>(headers: &HeaderMap, body: &Bytes) -> Option<T> {
    let kind = headers
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?;
    (kind.trim() == "application/x-www-form-urlencoded").then_some(())?;
    serde_html_form::from_str(std::str::from_utf8(body).ok()?).ok()
}

async fn exchange(State(broker): State<Arc<Broker>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(request) = form::<Exchange>(&headers, &body) else {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    let Some(client) = client_id(&broker, &headers, request.client_id, request.client_secret)
    else {
        return invalid_client();
    };
    if request.grant_type == "refresh_token" {
        return refresh_mcp(
            &broker,
            &client,
            request.refresh_token.as_deref(),
            request.resource.as_deref(),
            request.scope.as_deref(),
        )
        .await;
    }
    if request.grant_type != "authorization_code" {
        return error(StatusCode::BAD_REQUEST, "unsupported_grant_type");
    }
    let (Some(code_token), Some(redirect_uri), Some(resource), Some(code_verifier)) = (
        request.code,
        request.redirect_uri,
        request.resource,
        request.code_verifier,
    ) else {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    if !opaque(&code_token) || resource != broker.resource.as_str() || !verifier(&code_verifier) {
        return error(StatusCode::BAD_REQUEST, "invalid_grant");
    }
    let mut store = broker.store.lock().await;
    store.prune();
    let key = fingerprint(&code_token);
    let Some(code) = store.codes.get(&key) else {
        return error(StatusCode::BAD_REQUEST, "invalid_grant");
    };
    let challenge = URL_SAFE_NO_PAD.encode(fingerprint(&code_verifier));
    if code.request.client_id != client
        || code.request.redirect_uri != redirect_uri
        || code.request.resource != resource
        || !bool::from(
            challenge
                .as_bytes()
                .ct_eq(code.request.code_challenge.as_bytes()),
        )
    {
        return error(StatusCode::BAD_REQUEST, "invalid_grant");
    }
    if store.grants.len() >= LIMIT {
        return error(StatusCode::TOO_MANY_REQUESTS, "temporarily_unavailable");
    }
    let code = store
        .codes
        .remove(&key)
        .expect("code is present under lock");
    if code.renewable || dcr::Registration::decode(&broker, &client).is_some() {
        drop(store);
        return create_mcp(&broker, client, code.login).await;
    }
    let token = nonce();
    store.grants.insert(
        fingerprint(&token),
        Grant {
            expires: Instant::now() + TOKEN_TTL,
            client,
            browser_goal: None,
            login: code.login,
        },
    );
    no_store(json_response(
        json!({"access_token":token,"token_type":"Bearer","scope":broker.scope,"expires_in":TOKEN_TTL.as_secs()}),
    ))
}

fn durable_unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable")
}

fn invalid_grant() -> Response {
    error(StatusCode::BAD_REQUEST, "invalid_grant")
}

fn renewable_tokens(scope: &str, pair: mcp_store::Pair, expires: u64) -> Response {
    no_store(json_response(json!({
        "access_token": pair.access, "refresh_token": pair.refresh, "token_type": "Bearer",
        "scope": scope, "expires_in": expires
    })))
}

async fn create_mcp(broker: &Broker, client: String, login: VerifiedLogin) -> Response {
    let (Some(store), Some(session), Ok(did)) = (
        broker.upstream.mcp_store(),
        login.weekly_session,
        pds::plc_did(&login.did),
    ) else {
        return invalid_grant();
    };
    if !broker.permits_account(did.as_str()) || !broker.upstream.accepts_mcp_session(&did, &session)
    {
        return invalid_grant();
    }
    let id = nonce();
    let mut record = mcp_store::Record::new(
        did,
        client,
        broker.resource.to_string(),
        broker.scope.into(),
        session,
    );
    record.begin_connector_lifetime();
    let pair = record.rotate(&id, store);
    if !matches!(store.put(&id, None, &record).await, Ok(true)) {
        return durable_unavailable();
    }
    renewable_tokens(broker.scope, pair, record.access_seconds())
}

fn matches_mcp_profile(broker: &Broker, record: &mcp_store::Record) -> bool {
    record.resource == broker.resource.as_str()
        && record.scope == broker.scope
        && broker.permits_account(record.did.as_str())
        && broker.knows_client(&record.client)
        && record.client != goal_page::BROWSER_CLIENT
}

async fn refresh_mcp(
    broker: &Broker,
    client: &str,
    token: Option<&str>,
    resource: Option<&str>,
    scope: Option<&str>,
) -> Response {
    let Some(store) = broker.upstream.mcp_store() else {
        return error(StatusCode::BAD_REQUEST, "unsupported_grant_type");
    };
    let Some((token, id)) =
        token.and_then(|token| store.refresh_family(token).map(|id| (token, id)))
    else {
        return invalid_grant();
    };
    if resource.is_some_and(|resource| resource != broker.resource.as_str()) {
        return error(StatusCode::BAD_REQUEST, "invalid_target");
    }
    if scope.is_some_and(|scope| scope != broker.scope) {
        return error(StatusCode::BAD_REQUEST, "invalid_scope");
    }
    for _ in 0..4 {
        let (version, mut record) = match store.load(id).await {
            Ok(Some(record)) => record,
            Ok(None) => return invalid_grant(),
            Err(_) => return durable_unavailable(),
        };
        if record.client != client || !matches_mcp_profile(broker, &record) {
            return invalid_grant();
        }
        if !record.matches_refresh(token) {
            // An authenticated old refresh token proves reuse in this family.
            match store.remove(id, &version).await {
                Ok(true) => return invalid_grant(),
                Ok(false) => continue,
                Err(_) => return durable_unavailable(),
            }
        }
        let now = mcp_store::now_ms();
        if record.expires <= now {
            return invalid_grant();
        }
        record.renew_connector_lifetime(now);
        let pair = record.rotate(id, store);
        match store.put(id, Some(&version), &record).await {
            Ok(true) => return renewable_tokens(broker.scope, pair, record.access_seconds()),
            Ok(false) => continue,
            Err(_) => return durable_unavailable(),
        }
    }
    durable_unavailable()
}

async fn revoke_mcp(
    store: &mcp_store::GrantStore,
    id: &str,
    client: &str,
    token: &str,
) -> Response {
    for _ in 0..4 {
        let (version, record) = match store.load(id).await {
            Ok(Some(record)) => record,
            Ok(None) => return no_store(StatusCode::OK.into_response()),
            Err(_) => return durable_unavailable(),
        };
        if record.client != client
            || !(record.matches_access(token) || record.matches_refresh(token))
        {
            return no_store(StatusCode::OK.into_response());
        }
        match store.remove(id, &version).await {
            Ok(true) => return no_store(StatusCode::OK.into_response()),
            Ok(false) => continue,
            Err(_) => return durable_unavailable(),
        }
    }
    durable_unavailable()
}

async fn revoke(State(broker): State<Arc<Broker>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(request) = form::<Revoke>(&headers, &body) else {
        return error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    let Some(client) = client_id(&broker, &headers, request.client_id, request.client_secret)
    else {
        return invalid_client();
    };
    if let Some(store) = broker.upstream.mcp_store()
        && let Some(id) =
            mcp_store::family_id(&request.token).or_else(|| store.refresh_family(&request.token))
    {
        return revoke_mcp(store, id, &client, &request.token).await;
    }
    let mut store = broker.store.lock().await;
    store.prune();
    let key = fingerprint(&request.token);
    if store
        .grants
        .get(&key)
        .is_some_and(|grant| grant.client == client)
    {
        store.grants.remove(&key);
    }
    no_store(StatusCode::OK.into_response())
}

fn bearer_challenge(broker: &Broker, invalid_token: bool) -> Response {
    let error = if invalid_token {
        r#", error="invalid_token""#
    } else {
        ""
    };
    let metadata_url = agent_discovery::Discovery::new(broker).metadata_url();
    let challenge = format!(
        "Bearer resource_metadata=\"{metadata_url}\", scope=\"{}\"{error}",
        broker.scope
    );
    let mut body = json!({
        "message": "Sign in through OAuth using the protected-resource metadata.",
        "resource_metadata": metadata_url,
    });
    if invalid_token {
        body["error"] = json!("invalid_token");
    }
    let mut response = json_response(body);
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_str(&challenge).expect("validated issuer and scope"),
    );
    no_store(response)
}

fn log_mcp_denial(reason: &'static str) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = mcp_store::now_ms();
    let _ = LAST
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            (now.saturating_sub(last) >= 5_000).then_some(now)
        })
        .map(|_| eprintln!("planner_mcp_auth_denied reason={reason}"));
}

async fn bearer(State(broker): State<Arc<Broker>>, mut request: Request, next: Next) -> Response {
    let mut auth = request.headers().get_all(header::AUTHORIZATION).iter();
    let Some(token) = auth
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer") && auth.next().is_none())
        .map(|(_, token)| token)
    else {
        return bearer_challenge(&broker, false);
    };
    if let (Some(durable), Some(id)) = (broker.upstream.mcp_store(), mcp_store::family_id(token)) {
        let record = match durable.load(id).await {
            Ok(Some((_, record))) => record,
            Ok(None) => {
                log_mcp_denial("family_missing_or_expired");
                return bearer_challenge(&broker, true);
            }
            Err(_) => {
                log_mcp_denial("grant_store_unavailable");
                return durable_unavailable();
            }
        };
        if !record.has_access(token) || !matches_mcp_profile(&broker, &record) {
            log_mcp_denial(
                if record.matches_access(token) && mcp_store::now_ms() >= record.access_expires {
                    "access_expired"
                } else {
                    "access_binding_rejected"
                },
            );
            return bearer_challenge(&broker, true);
        }
        let Ok(agent) = broker.upstream.restore_mcp(id.to_owned(), record.did).await else {
            log_mcp_denial("upstream_session_unavailable");
            return match durable.load(id).await {
                Ok(None) => bearer_challenge(&broker, true),
                _ => durable_unavailable(),
            };
        };
        request.extensions_mut().insert(agent);
        request.headers_mut().remove(header::AUTHORIZATION);
        return no_store(next.run(request).await);
    }
    if !opaque(token) {
        return bearer_challenge(&broker, true);
    }
    let key = fingerprint(token);
    let mut store = broker.store.lock().await;
    let grant = store
        .grants
        .get(&key)
        .filter(|grant| {
            grant.expires > Instant::now()
                && broker.permits_account(&grant.login.did)
                && grant.client != goal_page::BROWSER_CLIENT
                && broker.knows_client(&grant.client)
        })
        .map(|grant| {
            (
                grant.login.goals.clone(),
                grant.login.weekly.clone(),
                grant.login.rhythm_agent.clone().map(Arc::new),
            )
        });
    store.prune();
    drop(store);
    let Some((goals, weekly, rhythm_agent)) = grant else {
        log_mcp_denial("transient_grant_expired_or_missing");
        return bearer_challenge(&broker, true);
    };
    if let Some(goals) = goals {
        request.extensions_mut().insert(goals);
    }
    if let Some(weekly) = weekly {
        request.extensions_mut().insert(weekly);
    }
    if let Some(rhythm_agent) = rhythm_agent {
        request.extensions_mut().insert(rhythm_agent);
    }
    request.headers_mut().remove(header::AUTHORIZATION);
    no_store(next.run(request).await)
}

async fn security_txt() -> &'static str {
    concat!(
        "Contact: https://github.com/brittanyellich/crate-planner/security/advisories/new\n",
        "Expires: 2027-12-18T00:00:00.000Z\n",
        "Preferred-Languages: en\n",
        "Canonical: https://planner.crate.social/.well-known/security.txt\n",
    )
}

fn router(catalog: Catalog, broker: Arc<Broker>) -> Router {
    let issuer = &broker.issuer;
    let scope = broker.scope;
    let grant_types = if broker.upstream.mcp_store().is_some() {
        &["authorization_code", "refresh_token"][..]
    } else {
        &["authorization_code"][..]
    };
    let mut metadata = json!({"issuer":issuer,"authorization_endpoint":format!("{issuer}/oauth/authorize"),
        "token_endpoint":format!("{issuer}/oauth/token"),"revocation_endpoint":format!("{issuer}/oauth/revoke"),
        "response_types_supported":["code"],"grant_types_supported":grant_types,
        "code_challenge_methods_supported":["S256"],"scopes_supported":[scope],
        "token_endpoint_auth_methods_supported":["client_secret_basic","client_secret_post"],
        "revocation_endpoint_auth_methods_supported":["client_secret_basic","client_secret_post"]});
    if broker.supports_claude_published_identity() {
        // Only pinned client metadata documents are recognized. Request parameters
        // never control an outbound metadata fetch or expand the redirect allowlist.
        metadata["client_id_metadata_document_supported"] = json!(true);
        let methods = json!(["none", "client_secret_basic", "client_secret_post"]);
        metadata["token_endpoint_auth_methods_supported"] = methods.clone();
        metadata["revocation_endpoint_auth_methods_supported"] = methods;
    }
    if dcr::enabled(&broker) {
        metadata["registration_endpoint"] = json!(format!("{issuer}{}", dcr::PATH));
    }
    let discovery = agent_discovery::Discovery::new(&broker);
    let resource = discovery.metadata(planner_scope(scope));
    let root_resource = resource.clone();
    let llms = discovery.llms();
    let at_metadata = broker.upstream.metadata();
    let mcp = if scope == private::SCOPE {
        private::router(&broker.resource, broker.goal_editing)
    } else if scope == rhythm_agent::SCOPE {
        rhythm_agent::router(&broker.resource, discovery.instructions())
    } else if scope == weekly::SCOPE {
        weekly::mcp_router(&broker.resource, discovery.instructions())
    } else {
        catalog_router(catalog, &broker.resource)
    };
    let mcp = mcp
        .route_layer(middleware::from_fn_with_state(broker.clone(), bearer))
        .route("/healthz", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            agent_discovery::ROOT_METADATA,
            get(move || async move { json_response(root_resource) }),
        )
        .route(
            METADATA_PATH,
            get(move || async move { json_response(resource) }),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(move || async move { json_response(metadata) }),
        )
        .route(
            AT_CLIENT,
            get(move || async move { json_response(at_metadata) }),
        )
        .merge(
            Router::new()
                .route("/oauth/authorize", get(authorize))
                .route(CALLBACK, get(callback))
                .route("/oauth/consent", post(consent))
                .route("/oauth/token", post(exchange))
                .route("/oauth/revoke", post(revoke))
                .route(dcr::PATH, post(dcr::register))
                .layer(DefaultBodyLimit::max(4096))
                .with_state(broker.clone()),
        );
    let mcp = if planner_scope(scope) {
        mcp.route("/llms.txt", get(move || async move { llms }))
            .route("/.well-known/security.txt", get(security_txt))
            .route("/security.txt", get(security_txt))
    } else {
        mcp
    };
    let mcp = if let Some(client_id) = broker.muse_client_id() {
        mcp.route(
            MUSE_METADATA,
            get(move || async move {
                json_response(json!({
                    "client_id": client_id,
                    "client_name": "Muse for Planner",
                    "redirect_uris": [MUSE_REDIRECT],
                    "grant_types": grant_types,
                    "response_types": ["code"],
                    "token_endpoint_auth_method": "none",
                    "scope": scope,
                }))
            }),
        )
    } else {
        mcp
    };
    if scope == private::SCOPE {
        mcp.merge(goal_page::router(broker))
    } else if planner_scope(scope) {
        let mcp = if let Some(metadata) = broker.upstream.rhythms_metadata() {
            mcp.merge(rhythms::router(broker.clone(), metadata))
        } else {
            mcp
        };
        mcp.merge(weekly::browser_router(broker))
    } else {
        mcp
    }
}

pub(crate) fn weekly_preview_scope(
    package_path: &std::path::Path,
    did: &str,
    space_key: &str,
) -> Result<Value, String> {
    let package = space_templates::TemplatePackage::load(package_path)?;
    let (config, reflection_create) = weekly::WeeklyConfig::new(package, did, space_key)?;
    let uri = config.space_uri()?;
    Ok(json!({
        "space": uri,
        "browserPdsScope": format!("atproto {reflection_create}"),
        "agentPdsScope": format!("atproto {reflection_create}"),
    }))
}

pub(crate) fn validate_pilot_key(key: &str) -> Result<(), String> {
    let valid = key.strip_prefix("pilot-").is_some_and(|suffix| {
        (16..=64).contains(&suffix.len())
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    });
    if !valid {
        return Err(
            "expected a disposable Space key with pilot- and 16 to 64 lowercase letters or digits"
                .into(),
        );
    }
    Ok(())
}

pub(crate) async fn run(
    roots: &[impl AsRef<Path>],
    command: &std::ffi::OsStr,
) -> Result<(), String> {
    let weekly_release = command == "mcp-hosted-weekly-release";
    let weekly_preview = command == "mcp-hosted-weekly";
    let rhythm_release = command == "mcp-hosted-rhythms-release";
    let weekly = weekly_preview || weekly_release || rhythm_release;
    let full_mcp = rhythm_release
        || (weekly_release
            && env::var("SPACE_MCP_WEEKLY_RELEASE_ENABLE_FULL_MCP").as_deref() == Ok("true"));

    let private_goals = command == "mcp-hosted-private";
    let private = private_goals || weekly;
    let prefix = if rhythm_release {
        "SPACE_MCP_RHYTHMS_RELEASE_"
    } else if weekly_release {
        "SPACE_MCP_WEEKLY_RELEASE_"
    } else if weekly_preview {
        "SPACE_MCP_WEEKLY_"
    } else if private_goals {
        "SPACE_MCP_PRIVATE_"
    } else {
        "SPACE_MCP_"
    };
    let setting = |name| {
        let name = format!("{prefix}{name}");
        env::var(&name)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| format!("set {name}"))
    };
    let resource = endpoint(&setting("RESOURCE")?)?;
    if resource.path() != MCP_PATH {
        return Err("planner resource must end in /mcp".into());
    }
    let issuer = resource.origin().ascii_serialization();
    let operator = setting("OPERATOR_DID")?;
    let pilot_space_key = if private {
        let key = setting("SPACE_KEY")?;
        if weekly_release || rhythm_release {
            weekly::validate_release_key(&key)?;
        } else {
            validate_pilot_key(&key)?;
        }
        Some(key)
    } else {
        None
    };
    let key_loader = if private {
        pds::PdsLogin::new_private
    } else {
        pds::PdsLogin::new
    };
    let mut upstream = key_loader(
        &issuer,
        &operator,
        &setting("LOGIN_PDS")?,
        &setting("AT_JWK_PATH")?,
    )?;
    let client = setting("CLIENT_ID")?;
    let secret = setting("CLIENT_SECRET")?;
    if !(32..=256).contains(&secret.len())
        || client.len() > 128
        || client == goal_page::BROWSER_CLIENT
    {
        return Err(
            "use a distinct 32–256 character connector secret and a client ID up to 128 characters"
                .into(),
        );
    }
    let (catalog, scope) = if let Some(space_key) = &pilot_space_key {
        let [root] = roots else {
            return Err("a private planner profile requires exactly one planner package".into());
        };
        let package = space_templates::TemplatePackage::load(root.as_ref())?;
        if weekly {
            upstream = if weekly_release || rhythm_release {
                upstream.with_weekly_release(package, space_key)?
            } else {
                upstream.with_weekly_access(package, space_key)?
            };
            let scope = if full_mcp {
                rhythm_agent::SCOPE
            } else {
                weekly::SCOPE
            };
            (Catalog::default(), scope)
        } else {
            upstream = upstream.with_goal_access(package, space_key, false)?;
            (Catalog::default(), private::SCOPE)
        }
    } else {
        (Catalog::load(roots)?, SCOPE)
    };
    if weekly_release && let Ok(directory) = env::var(format!("{prefix}BROWSER_STORE_DIR")) {
        upstream = upstream.with_browser_store(
            Path::new(&directory),
            Path::new(&setting("BROWSER_STORE_KEY_FILE")?),
        )?;
    }
    if weekly_release || rhythm_release {
        if env::var(format!("{prefix}OPEN_SIGNUP")).as_deref() == Ok("true") {
            upstream = upstream.with_open_signup()?;
        } else if let Ok(accounts) = env::var(format!("{prefix}ALLOWED_DIDS")) {
            upstream = upstream.with_weekly_accounts(&accounts)?;
        }
    }
    if weekly_release && env::var(format!("{prefix}ENABLE_RHYTHMS")).as_deref() == Ok("true") {
        upstream = upstream.with_hosted_rhythms()?;
    }
    if full_mcp {
        if !upstream.selects_account() {
            return Err(
                "set ALLOWED_DIDS or OPEN_SIGNUP to enable rhythm account selection".into(),
            );
        }
        upstream = upstream.with_rhythm_agent()?;
        if let Ok(path) = env::var("PLANNER_MCP_GRANT_KEY_PATH") {
            let store = mcp_store::GrantStore::open(Path::new(&path))
                .map_err(|_| "could not open Planner MCP grant encryption key")?;
            if !matches!(store.load(&nonce()).await, Ok(None)) {
                return Err("Planner MCP grant storage bridge is unavailable".into());
            }
            upstream = upstream.with_mcp_store(store);
        }
    }
    if let Ok(path) = env::var("PLANNER_WORKSPACE_SESSION_KEY_PATH") {
        let store = mcp_store::GrantStore::open_workspace(Path::new(&path))
            .map_err(|_| "could not open Planner workspace session encryption key")?;
        if !matches!(store.load(&nonce()).await, Ok(None)) {
            return Err("Planner workspace session storage bridge is unavailable".into());
        }
        upstream = upstream.with_workspace_store(store);
    }
    let broker = Arc::new(Broker {
        resource,
        issuer,
        operator,
        scope,
        goal_editing: false,
        goal_space_key: pilot_space_key.filter(|_| private_goals),
        clients: HashMap::from([(
            client,
            Client {
                secret: fingerprint(&secret),
            },
        )]),
        upstream: Box::new(upstream),
        store: Default::default(),
        starts: tokio::sync::Semaphore::new(4),
    });
    let bind = env::var(format!("{prefix}BIND")).unwrap_or_else(|_| {
        if rhythm_release {
            "127.0.0.1:8084"
        } else if weekly {
            "127.0.0.1:8082"
        } else if private_goals {
            "127.0.0.1:8081"
        } else {
            "127.0.0.1:8080"
        }
        .to_owned()
    });
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| error.to_string())?;
    axum::serve(listener, router(catalog, broker))
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
