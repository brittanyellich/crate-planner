use super::*;

type ScopeParameters<'a> = [(std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)];
use atrium_xrpc::{
    HttpClient,
    http::{Request as PdsRequest, Response as PdsResponse},
};
use std::sync::Mutex;

mod mcp_renewal;
mod private_goals;
mod recovery;
mod weekly_preview;

use crate::mcp_account::tests::MemoryPds;

const RESOURCE: &str = "https://planner-preview.crate.social/mcp";
const ISSUER: &str = "https://planner-preview.crate.social";
const PDS: &str = "https://fixture-pds.example";
const DID: &str = "did:plc:abcdefghijklmnopqrstuvwx";
const OTHER_DID: &str = "did:plc:zyxwvutsrqponmlkjihgfedc";
fn fixture_secret(client: &str) -> String {
    format!("synthetic-secret-for-{client}-never-used-externally")
}

#[derive(Default)]
struct Consent {
    state: String,
    handle_aliases: Vec<String>,
    refreshes: usize,
    reject_refresh: bool,
    browser_tokens: HashMap<String, (String, String, String)>,
    wrong_subject: bool,
    scope_override: Option<String>,
    normalize_space_scope: bool,
    pending_apps: HashMap<String, (String, String, String)>,
    approved_apps: HashMap<String, String>,
    grants: HashMap<String, (String, String, String)>,
    browser_refresh: HashMap<String, (String, String, String)>,
    browser_access_ttl: Option<u64>,
    renewable_agent: bool,
    browser_rotations: usize,
    owners: HashMap<String, Arc<MemoryPds>>,
    repo: Arc<MemoryPds>,
}

#[derive(Clone, Default)]
struct SyntheticPds(Arc<Mutex<Consent>>);

impl HttpClient for SyntheticPds {
    async fn send_http(
        &self,
        request: PdsRequest<Vec<u8>>,
    ) -> Result<PdsResponse<Vec<u8>>, Box<dyn std::error::Error + Send + Sync>> {
        let url = Url::parse(&request.uri().to_string())?;
        let value = match url.path() {
            path if url.host_str() == Some("plc.directory") => {
                let did = path.trim_start_matches('/');
                assert!(did == DID || did == OTHER_DID);
                json!({"id":did, "alsoKnownAs":self.0.lock().unwrap().handle_aliases, "service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":PDS}]})
            }
            "/xrpc/com.atproto.identity.resolveHandle" => {
                assert_eq!(url.host_str(), Some("fixture-pds.example"));
                let (_, handle) = url.query_pairs().find(|(key, _)| key == "handle").unwrap();
                let did = match handle.as_ref() {
                    "first.fixture.example" => DID,
                    "second.fixture.example" => OTHER_DID,
                    _ => panic!("unexpected fixture handle"),
                };
                json!({"did":did})
            }
            "/.well-known/oauth-protected-resource" => json!({
                "resource":PDS,"authorization_servers":[PDS],"scopes_supported":["atproto"]
            }),
            "/.well-known/oauth-authorization-server" => json!({
                "issuer":PDS,"authorization_endpoint":format!("{PDS}/authorize"),
                "token_endpoint":format!("{PDS}/token"),"pushed_authorization_request_endpoint":format!("{PDS}/par"),
                "require_pushed_authorization_requests":true,"authorization_response_iss_parameter_supported":true,
                "dpop_signing_alg_values_supported":["ES256"],"scopes_supported":["atproto"],
                "response_types_supported":["code"],"token_endpoint_auth_methods_supported":["private_key_jwt"],
                "token_endpoint_auth_signing_alg_values_supported":["ES256"]
            }),
            route @ ("/par" | "/token") => {
                let form: std::collections::BTreeMap<_, _> =
                    url::form_urlencoded::parse(request.body()).collect();
                let client = form["client_id"].as_ref();
                let issuer = client
                    .strip_suffix(AT_CLIENT)
                    .or_else(|| client.strip_suffix(weekly::SETUP_METADATA))
                    .or_else(|| client.strip_suffix(weekly::BROWSER_METADATA))
                    .or_else(|| client.strip_suffix(rhythms::METADATA))
                    .expect("fixture client metadata path");
                if form
                    .get("grant_type")
                    .is_some_and(|value| value == "refresh_token")
                    && (client.ends_with(weekly::BROWSER_METADATA)
                        || ((client.ends_with(AT_CLIENT) || client.ends_with(rhythms::METADATA))
                            && self.0.lock().unwrap().renewable_agent))
                {
                    assert!(request.headers().contains_key("dpop"));
                    let mut fixture = self.0.lock().unwrap();
                    let Some((approved_client, scope, owner)) = fixture
                        .browser_refresh
                        .remove(form["refresh_token"].as_ref())
                    else {
                        return Ok(PdsResponse::builder()
                            .status(400)
                            .header("content-type", "application/json")
                            .body(serde_json::to_vec(&json!({"error":"invalid_grant"}))?)?);
                    };
                    assert_eq!(client, approved_client);
                    let token = nonce();
                    let refresh = nonce();
                    let binding = (approved_client, scope.clone(), owner.clone());
                    fixture.grants.insert(token.clone(), binding.clone());
                    fixture.browser_refresh.insert(refresh.clone(), binding);
                    fixture.browser_rotations += 1;
                    return Ok(PdsResponse::builder()
                        .status(200)
                        .header("content-type", "application/json")
                        .body(serde_json::to_vec(&json!({"sub":owner,"scope":scope,
                            "access_token":token,"refresh_token":refresh,
                            "expires_in":300,"token_type":"DPoP"}))?)?);
                }
                if form
                    .get("grant_type")
                    .is_none_or(|grant| grant != "refresh_token")
                {
                    assert_eq!(form["redirect_uri"], format!("{issuer}{CALLBACK}"));
                }
                assert!(request.headers().contains_key("dpop"));
                assert_eq!(
                    form["client_assertion_type"],
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer"
                );
                assert_eq!(form["client_assertion"].split('.').count(), 3);
                let mut consent = self.0.lock().unwrap();
                if route == "/par" {
                    let scope = consent.approved_apps.get(client).map_or_else(
                        || {
                            assert_eq!(client, format!("{ISSUER}{AT_CLIENT}"));
                            "atproto"
                        },
                        String::as_str,
                    );
                    assert_eq!(form["scope"], scope);
                    assert_eq!(form["code_challenge_method"], "S256");
                    consent.state = form["state"].to_string();
                    consent.pending_apps.insert(
                        client.to_owned(),
                        (
                            form["scope"].to_string(),
                            form["code_challenge"].to_string(),
                            form.get("login_hint")
                                .map_or(DID, |value| value.as_ref())
                                .to_owned(),
                        ),
                    );
                    json!({"request_uri":"urn:ietf:params:oauth:request_uri:fixture","expires_in":120})
                } else {
                    if form["grant_type"] == "refresh_token" {
                        let response = if !consent.reject_refresh
                            && let Some((client, subject, scope)) = consent
                                .browser_tokens
                                .remove(form["refresh_token"].as_ref())
                        {
                            assert_eq!(form["client_id"], client);
                            consent.refreshes += 1;
                            let token = nonce();
                            let refresh = nonce();
                            consent.browser_tokens.insert(
                                refresh.clone(),
                                (client.clone(), subject.clone(), scope.clone()),
                            );
                            consent
                                .grants
                                .insert(token.clone(), (client, scope.clone(), subject.clone()));
                            (
                                200,
                                json!({"sub":subject,"scope":scope,"access_token":token,
                                "refresh_token":refresh,"expires_in":300,"token_type":"DPoP"}),
                            )
                        } else {
                            (400, json!({"error":"invalid_grant"}))
                        };
                        return Ok(PdsResponse::builder()
                            .status(response.0)
                            .header("content-type", "application/json")
                            .body(serde_json::to_vec(&response.1)?)?);
                    }
                    assert_eq!(form["grant_type"], "authorization_code");
                    assert_eq!(form["code"], "synthetic-pds-code");
                    let (scope, challenge, owner) = consent
                        .pending_apps
                        .remove(client)
                        .expect("fixture consent");
                    assert_eq!(
                        challenge,
                        URL_SAFE_NO_PAD.encode(fingerprint(&form["code_verifier"]))
                    );
                    let token = if scope == "atproto" {
                        "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx".to_owned()
                    } else {
                        nonce()
                    };
                    let subject = if consent.wrong_subject {
                        OTHER_DID.to_owned()
                    } else {
                        owner
                    };
                    consent.grants.insert(
                        token.clone(),
                        (client.to_owned(), scope.clone(), subject.clone()),
                    );
                    let scope = if consent.normalize_space_scope {
                        scope
                            .split_ascii_whitespace()
                            .map(|entry| {
                                let Some((kind, params)) = entry.split_once('?') else {
                                    return entry.to_owned();
                                };
                                let params: Vec<_> =
                                    url::form_urlencoded::parse(params.as_bytes()).collect();
                                let mut issued = format!("{kind}?authority={subject}");
                                for key in ["skey", "collection", "action", "manage"] {
                                    for (name, value) in &params {
                                        if name == key {
                                            issued.push_str(&format!("&{name}={value}"));
                                        }
                                    }
                                }
                                issued
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        scope
                    };
                    let scope = consent.scope_override.clone().unwrap_or(scope);
                    let mut tokens = json!({"sub":subject,"scope":scope,
                        "access_token":token,"expires_in":300,"token_type":"DPoP"});
                    if client.ends_with(weekly::BROWSER_METADATA)
                        || ((client.ends_with(AT_CLIENT) || client.ends_with(rhythms::METADATA))
                            && consent.renewable_agent)
                    {
                        let refresh = nonce();
                        consent.browser_refresh.insert(
                            refresh.clone(),
                            (client.to_owned(), scope.to_owned(), subject.clone()),
                        );
                        tokens["refresh_token"] = json!(refresh);
                        if let Some(ttl) = consent.browser_access_ttl {
                            tokens["expires_in"] = json!(ttl);
                        }
                    }
                    tokens
                }
            }
            path if path.starts_with("/xrpc/com.atproto.space.")
                || path == "/xrpc/com.atproto.memberspace.putMembers" =>
            {
                assert_eq!(url.host_str(), Some("fixture-pds.example"));
                assert!(request.headers().contains_key("dpop"));
                let method = path.rsplit('.').next().unwrap();
                let (allowed, repo) = {
                    let consent = self.0.lock().unwrap();
                    let grant = request
                        .headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|header| header.to_str().ok())
                        .and_then(|header| header.strip_prefix("DPoP "))
                        .and_then(|token| consent.grants.get(token));
                    if grant.is_none() && consent.browser_access_ttl.is_some() {
                        return Ok(PdsResponse::builder()
                            .status(401)
                            .header("WWW-Authenticate", "DPoP error=\"invalid_token\"")
                            .header("content-type", "application/json")
                            .body(serde_json::to_vec(&json!({"error":"ExpiredToken"}))?)?);
                    }
                    let allowed = grant.is_some_and(|(_, scope, _)| {
                        let permission = |check: &dyn Fn(&ScopeParameters<'_>) -> bool| {
                            scope.split_ascii_whitespace().any(|entry| {
                                entry.split_once('?').is_some_and(|(_, query)| {
                                    check(&url::form_urlencoded::parse(query.as_bytes()).collect::<Vec<_>>())
                                })
                            })
                        };
                        let write_allowed = |collection: &str, action: &str| {
                            permission(&|params| params.iter().any(|(key,value)| key == "action" && value == action)
                                && params.iter().any(|(key,value)| key == "collection" && value == collection))
                        };
                        match method {
                            "getSpace" | "listRecords" | "getRecord" => scope.contains("action=read_self"),
                            "createSpace" => {
                                let body: Value = serde_json::from_slice(request.body()).unwrap();
                                permission(&|params| params.iter().any(|(key,value)| key == "manage" && value == "create")
                                    && params.iter().any(|(key,value)| key == "skey" && body["skey"].as_str() == Some(value)))
                            }
                            "createRecord" | "deleteRecord" => {
                                let body: Value = serde_json::from_slice(request.body()).unwrap();
                                let action = if method == "createRecord" { "create" } else { "delete" };
                                body["collection"].as_str().is_some_and(|collection| write_allowed(collection, action))
                            }
                            "applyWrites" => serde_json::from_slice::<Value>(request.body()).unwrap()["writes"]
                                .as_array()
                                .is_some_and(|writes| !writes.is_empty() && writes.iter().all(|write| {
                                    let action = write["$type"].as_str().and_then(|kind| kind.strip_prefix("com.atproto.space.applyWrites#"));
                                    let collection = write["collection"].as_str();
                                    matches!((collection,action), (Some(collection),Some(action)) if write_allowed(collection,action))
                                })),
                            _ => false,
                        }
                    });
                    let repo = grant
                        .and_then(|(_, _, subject)| consent.owners.get(subject))
                        .unwrap_or(&consent.repo);
                    (allowed, repo.clone())
                };
                if !allowed {
                    return Ok(PdsResponse::builder()
                        .status(403)
                        .header("content-type", "application/json")
                        .body(serde_json::to_vec(&json!({"error":"ScopeMissingError"}))?)?);
                }
                return repo.send_http(request).await;
            }
            _ => panic!("unexpected synthetic PDS endpoint {url}"),
        };
        Ok(PdsResponse::builder()
            .status(if url.path() == "/par" { 201 } else { 200 })
            .header("content-type", "application/json")
            .body(serde_json::to_vec(&value)?)?)
    }
}

async fn authorize_client(
    http: &reqwest::Client,
    base: &str,
    pds: &SyntheticPds,
    client: &str,
    cancel: bool,
    (resource, scope): (&str, &str),
) -> String {
    authorize_selected_client(http, base, pds, (client, cancel, None), (resource, scope)).await
}

async fn authorize_selected_client(
    http: &reqwest::Client,
    base: &str,
    pds: &SyntheticPds,
    (client, cancel, account): (&str, bool, Option<&str>),
    (resource, scope): (&str, &str),
) -> String {
    let grant = authorize_selected_grant(
        http,
        base,
        pds,
        (client, cancel, account),
        (resource, scope),
        false,
    )
    .await;
    grant["access_token"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn authorize_selected_grant(
    http: &reqwest::Client,
    base: &str,
    pds: &SyntheticPds,
    (client, cancel, account): (&str, bool, Option<&str>),
    (resource, scope): (&str, &str),
    renewable: bool,
) -> Value {
    let redirect = if client.ends_with(MUSE_METADATA) {
        MUSE_REDIRECT
    } else {
        CLAUDE_REDIRECT
    };
    authorize_to(
        http,
        base,
        pds,
        (client, cancel, account, redirect),
        (resource, scope),
        renewable,
    )
    .await
}

async fn authorize_to(
    http: &reqwest::Client,
    base: &str,
    pds: &SyntheticPds,
    (client, cancel, account, redirect): (&str, bool, Option<&str>, &str),
    (resource, scope): (&str, &str),
    renewable: bool,
) -> Value {
    let verifier = nonce();
    let params = [
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", redirect),
        ("resource", resource),
        ("scope", scope),
        ("state", "connector-state"),
        ("code_challenge_method", "S256"),
    ];
    let start = || {
        http.get(format!("{base}/oauth/authorize"))
            .query(&params)
            .query(&[(
                "code_challenge",
                URL_SAFE_NO_PAD.encode(fingerprint(&verifier)),
            )])
    };
    let response = if let Some(account) = account {
        let chooser = start().send().await.unwrap();
        assert_eq!(chooser.status(), StatusCode::OK);
        assert!(chooser.text().await.unwrap().contains("Atmosphere handle"));
        start().query(&[("account", account)]).send().await.unwrap()
    } else {
        start().send().await.unwrap()
    };
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(
        response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with(PDS)
    );
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("Secure; HttpOnly; SameSite=Lax"));
    let binding = cookie.split(';').next().unwrap();
    let state = pds.0.lock().unwrap().state.clone();
    let callback = || {
        http.get(format!("{base}{CALLBACK}")).query(&[
            ("code", "synthetic-pds-code"),
            ("state", &state),
            ("iss", PDS),
        ])
    };
    assert_eq!(
        callback().send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let denial = |state: &str, issuer: &str| {
        http.get(format!("{base}{CALLBACK}"))
            .query(&[
                ("error", "access_denied"),
                ("state", state),
                ("iss", issuer),
                ("error_description", "synthetic detail stays upstream"),
            ])
            .header(header::COOKIE, binding)
    };
    for (wrong_state, wrong_issuer) in [
        ("wrong-upstream-state", PDS),
        (state.as_str(), "https://wrong-issuer.example"),
    ] {
        let reject = denial(wrong_state, wrong_issuer).send().await.unwrap();
        assert_eq!(reject.status(), StatusCode::BAD_REQUEST);
        assert!(!reject.headers().contains_key(header::LOCATION));
    }
    if cancel {
        let response = denial(&state, PDS).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert!(
            response.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        let target = Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        assert_eq!(target.origin(), Url::parse(redirect).unwrap().origin());
        assert_eq!(target.path(), Url::parse(redirect).unwrap().path());
        let query: HashMap<_, _> = target.query_pairs().collect();
        assert_eq!(query.len(), 2);
        assert_eq!(query["state"], "connector-state");
        assert_eq!(query["error"], "access_denied");
        assert_eq!(
            denial(&state, PDS).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            callback()
                .header(header::COOKIE, binding)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        return Value::Null;
    }
    let answer = callback()
        .header(header::COOKIE, binding)
        .send()
        .await
        .unwrap();
    if pds.0.lock().unwrap().wrong_subject {
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        return Value::Null;
    }
    let status = answer.status();
    if client.starts_with("dcr1.") {
        let origin = Url::parse(redirect).unwrap().origin().ascii_serialization();
        let policy = answer.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(
            policy
                .split(';')
                .any(|directive| directive.trim() == format!("form-action 'self' {origin}"))
        );
    }
    let html = answer.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{html}");
    let host = Url::parse(redirect).unwrap();
    let host = host.host_str().unwrap();
    assert!(
        html.contains(&format!("class=\"redirect-host\">{host}")),
        "{html}"
    );

    if let Some(account) = account {
        assert!(!html.contains("AT Protocol account:"));
        if account.starts_with("did:") {
            assert!(!html.contains("Atmosphere handle:"));
            assert!(!html.contains(account));
        } else {
            let handle = account.trim_start_matches('@').to_ascii_lowercase();
            assert!(html.contains(&format!("Atmosphere handle: <code>@{handle}</code>")));
        }
    }
    let csrf = html
        .split_once("name=\"csrf\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    if client.starts_with("dcr1.") {
        assert!(html.contains("Unverified app"));
        assert!(html.contains("up to 90 days"));
        assert!(!html.contains("name=\"stay_connected\""));
    } else if renewable {
        assert!(html.contains("Keep this connector signed in"));
    }
    let approve = |csrf| {
        http.post(format!("{base}/oauth/consent"))
            .header(header::COOKIE, binding)
            .form(&[
                ("csrf", csrf),
                ("decision", "allow"),
                ("stay_connected", if renewable { "yes" } else { "no" }),
            ])
    };
    let invalid_csrf = nonce();
    assert_eq!(
        approve(&invalid_csrf).send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let answer = approve(csrf).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        approve(csrf).send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let target = Url::parse(answer.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    assert_eq!(
        &target[..url::Position::BeforeQuery].trim_end_matches('?'),
        &redirect
    );
    let pairs: HashMap<_, _> = target.query_pairs().collect();
    assert_eq!(pairs["state"], "connector-state");
    assert_eq!(
        callback()
            .header(header::COOKIE, binding)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let exchange = |app: &str, resource, verifier| {
        let request = http.post(format!("{base}/oauth/token"));
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect),
            ("code", pairs["code"].as_ref()),
            ("resource", resource),
            ("code_verifier", verifier),
        ];
        if app == CLAUDE_PUBLIC_CLIENT || app.ends_with(MUSE_METADATA) || app.starts_with("dcr1.") {
            fields.push(("client_id", app));
            request.form(&fields)
        } else {
            request
                .basic_auth(app, Some(fixture_secret(app)))
                .form(&fields)
        }
    };
    assert_eq!(
        exchange(client, "https://mcp-preview.crate.social/mcp", &verifier)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let wrong_verifier = nonce();
    assert_eq!(
        exchange(client, resource, &wrong_verifier)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let sibling = if client == "connector-a" {
        "connector-b"
    } else {
        "connector-a"
    };
    assert_eq!(
        exchange(sibling, resource, &verifier)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response = exchange(client, resource, &verifier).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let grant: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(grant["scope"], scope);
    assert_eq!(
        grant.get("refresh_token").is_some(),
        renewable || client.starts_with("dcr1.")
    );
    assert_eq!(
        exchange(client, resource, &verifier)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    grant
}

fn fixture_key() -> tempfile::NamedTempFile {
    // Fixed fixture public fields and private scalar are used only by the synthetic provider.
    let mut key = tempfile::NamedTempFile::new().unwrap();
    use std::io::Write;
    write!(
        key,
        "{}",
        json!({
            "kty":"EC","crv":"P-256","kid":"fixture-p256",
            "x":"axfR8uEsQkf4vOblY6RA8ncDfYEt6zOg9KE5RdiYwpY",
            "y":"T-NC4v4af5uO5-tKfA-eFivOM1drMV7Oy7ZAaDe_UfU",
            "d":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE"
        })
    )
    .unwrap();
    key
}

#[tokio::test]
async fn atproto_login_issues_only_catalog_access_and_revokes_per_client() {
    let key = fixture_key();
    let pds = SyntheticPds::default();
    let upstream = pds::PdsLogin::new(ISSUER, DID, PDS, key.path().to_str().unwrap())
        .unwrap()
        .with_transport(pds.clone());
    let broker = Arc::new(Broker {
        resource: Url::parse(RESOURCE).unwrap(),
        issuer: ISSUER.into(),
        operator: DID.into(),
        scope: SCOPE,
        goal_editing: false,
        goal_space_key: None,
        clients: ["connector-a", "connector-b"]
            .into_iter()
            .map(|id| {
                (
                    id.into(),
                    Client {
                        secret: fingerprint(&fixture_secret(id)),
                    },
                )
            })
            .collect(),
        upstream: Box::new(upstream),
        store: Default::default(),
        starts: tokio::sync::Semaphore::new(4),
    });
    let catalog =
        Catalog::load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/planner")]).unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, router(catalog, broker))
            .await
            .unwrap()
    });
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for (path, field, expected) in [
        (METADATA_PATH, "resource", RESOURCE),
        ("/.well-known/oauth-authorization-server", "issuer", ISSUER),
        (AT_CLIENT, "scope", "atproto"),
    ] {
        let response = http.get(format!("{base}{path}")).send().await.unwrap();
        let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
        assert_eq!(body[field], expected);
        if path == AT_CLIENT {
            assert!(body["jwks"]["keys"][0].get("d").is_none());
        }
    }
    assert!(
        authorize_client(&http, &base, &pds, "connector-a", true, (RESOURCE, SCOPE))
            .await
            .is_empty()
    );
    let first = authorize_client(&http, &base, &pds, "connector-a", false, (RESOURCE, SCOPE)).await;
    let second =
        authorize_client(&http, &base, &pds, "connector-b", false, (RESOURCE, SCOPE)).await;
    let ask = |token: &str, request: Value| {
        http.post(format!("{base}{MCP_PATH}"))
            .header(header::HOST, "planner-preview.crate.social")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .header("MCP-Protocol-Version", "2025-06-18")
            .bearer_auth(token)
            .body(request.to_string())
    };
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    assert_eq!(
        ask("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", list.clone())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = ask(&first, list.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(
        body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["list_templates", "describe_template"]
    );
    let describe = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe_template","arguments":{"id":"planner"}}});
    let response = ask(&first, describe).send().await.unwrap();
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(
        body["result"]["structuredContent"]["manifest"]["id"],
        "planner"
    );

    let wrong_secret = http
        .post(format!("{base}/oauth/revoke"))
        .basic_auth("connector-a", Some(fixture_secret("connector-b")))
        .form(&[("token", &first)])
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_secret.status(), StatusCode::UNAUTHORIZED);
    for app in ["connector-b", "connector-a"] {
        let response = http
            .post(format!("{base}/oauth/revoke"))
            .basic_auth(app, Some(fixture_secret(app)))
            .form(&[("token", &first)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let expected = if app == "connector-b" {
            StatusCode::OK
        } else {
            StatusCode::UNAUTHORIZED
        };
        assert_eq!(
            ask(&first, list.clone()).send().await.unwrap().status(),
            expected
        );
    }
    assert_eq!(
        ask(&second, list).send().await.unwrap().status(),
        StatusCode::OK
    );
    pds.0.lock().unwrap().wrong_subject = true;
    assert!(
        authorize_client(&http, &base, &pds, "connector-a", false, (RESOURCE, SCOPE))
            .await
            .is_empty()
    );
    server.abort();
}

#[test]
fn edge_address_uses_only_a_single_valid_cloudflare_ip() {
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-for", "192.0.2.1".parse().unwrap());
    assert_eq!(edge_ip(&headers), None);
    headers.insert("cf-connecting-ip", "192.0.2.1, 192.0.2.2".parse().unwrap());
    assert_eq!(edge_ip(&headers), None);
    headers.insert("cf-connecting-ip", "::ffff:192.0.2.1".parse().unwrap());
    assert_eq!(edge_ip(&headers), Some("192.0.2.1".parse().unwrap()));
    headers.append("cf-connecting-ip", "192.0.2.2".parse().unwrap());
    assert_eq!(edge_ip(&headers), None);
}

#[test]
fn start_budget_recovers_after_window_and_expired_pending_entries() {
    let now = Instant::now();
    let mut store = FlowStore::default();
    for _ in 0..STARTS_PER_WINDOW {
        assert!(store.admit_start(None, now));
    }
    assert!(!store.admit_start(None, now + START_WINDOW - Duration::from_secs(1)));
    assert!(store.admit_start(None, now + START_WINDOW));
    assert_eq!(store.sign_in_starts.len(), 1);
    let first = Some("192.0.2.1".parse().unwrap());
    for _ in 0..STARTS_PER_WINDOW {
        assert!(store.admit_start(first, now + START_WINDOW));
    }
    assert!(!store.admit_start(first, now + START_WINDOW));
    assert!(store.admit_start(Some("192.0.2.2".parse().unwrap()), now + START_WINDOW));
    let mut store = FlowStore::default();
    for i in 0..MAX_START_BUCKETS {
        let ip = std::net::Ipv6Addr::from(i as u128);
        assert!(store.admit_start(Some(ip.into()), now));
    }
    assert!(!store.admit_start(None, now));
    assert!(store.admit_start(None, now + START_WINDOW));
    assert_eq!(store.sign_in_starts.len(), 1);

    let mut store = FlowStore::default();
    for index in 0..LIMIT {
        store.pending.insert(
            index.to_string(),
            Pending {
                expires: now,
                request: Authorize {
                    response_type: "code".into(),
                    client_id: "fixture".into(),
                    redirect_uri: CLAUDE_REDIRECT.into(),
                    resource: RESOURCE.into(),
                    scope: Some(SCOPE.into()),
                    state: "connector-state".into(),
                    code_challenge: nonce(),
                    code_challenge_method: "S256".into(),
                    account: None,
                    browser_goal: None,
                },
                upstream_did: DID.into(),
                upstream_state: "synthetic".into(),
                upstream_issuer: PDS.into(),
                finish: Box::new(|_| Box::pin(async { Err(()) })),
            },
        );
    }
    assert!(!store.admit_start(None, now));
    assert!(store.sign_in_starts.is_empty());
    store.prune();
    assert!(store.pending.is_empty());
    assert!(store.admit_start(None, now));
}

#[test]
fn private_preview_keys_cannot_name_the_existing_self_space() {
    for key in ["", "self", "*", "pilot-short", "pilot-0123456789abcde/"] {
        assert!(validate_pilot_key(key).is_err(), "{key}");
    }
    assert!(validate_pilot_key("pilot-0123456789abcdef").is_ok());
}
