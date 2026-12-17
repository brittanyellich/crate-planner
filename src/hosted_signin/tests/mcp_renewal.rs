use super::*;

use crate::mcp_account::tests::MemoryPds;
use space_templates::{TemplatePackage, personal::PersonalSpace};

const CLIENT: &str = "connector-a";

use super::weekly_preview::{ProcessIssuer, process_issuer_router};

const ORIGIN: &str = "https://planner.crate.social";

fn package() -> TemplatePackage {
    TemplatePackage::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/planner")).unwrap()
}

#[tokio::test]
async fn durable_mcp_app_process() {
    let Ok(address_path) = env::var("PLANNER_MCP_FIXTURE_ADDRESS") else {
        return;
    };
    let setting = |name| env::var(name).unwrap();
    if let Ok(skew) = env::var("PLANNER_DCR_FIXTURE_SKEW") {
        dcr::TEST_CLOCK_SKEW.with(|clock| clock.set(skew.parse().unwrap()));
    }
    let storage = Url::parse(&setting("PLANNER_MCP_FIXTURE_STORE")).unwrap();
    let key = setting("PLANNER_MCP_FIXTURE_KEY");
    let upstream = pds::PdsLogin::new(ORIGIN, DID, PDS, &setting("PLANNER_MCP_FIXTURE_SIGNING"))
        .unwrap()
        .with_transport(ProcessIssuer(setting("PLANNER_MCP_FIXTURE_ISSUER")))
        .with_weekly_release(package(), "weekly")
        .unwrap()
        .with_weekly_accounts(DID)
        .unwrap()
        .with_rhythm_agent()
        .unwrap()
        .with_mcp_store(mcp_store::GrantStore::at(Path::new(&key), storage.clone()).unwrap())
        .with_workspace_store(
            mcp_store::GrantStore::at_workspace(Path::new(&key), storage).unwrap(),
        );
    let broker = Arc::new(Broker {
        resource: Url::parse(&format!("{ORIGIN}/mcp")).unwrap(),
        issuer: ORIGIN.into(),
        operator: DID.into(),
        scope: rhythm_agent::SCOPE,
        goal_editing: false,
        goal_space_key: None,
        clients: [CLIENT, "connector-b"]
            .into_iter()
            .map(|client| {
                (
                    client.into(),
                    Client {
                        secret: fingerprint(&fixture_secret(client)),
                    },
                )
            })
            .collect(),
        upstream: Box::new(upstream),
        store: Default::default(),
        starts: tokio::sync::Semaphore::new(4),
    });
    let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    std::fs::write(
        address_path,
        format!("http://{}", socket.local_addr().unwrap()),
    )
    .unwrap();
    axum::serve(socket, router(Catalog::default(), broker))
        .await
        .unwrap();
}

struct FixtureProcess(std::process::Child);

impl Drop for FixtureProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn start_process(
    storage: &str,
    issuer: &str,
    key: &Path,
    signing: &Path,
    skew: i64,
) -> (String, FixtureProcess) {
    let directory = tempfile::tempdir().unwrap();
    let address = directory.path().join("ready");
    let mut child = FixtureProcess(
        std::process::Command::new(env::current_exe().unwrap())
            .arg("--exact")
            .arg("hosted_signin::tests::mcp_renewal::durable_mcp_app_process")
            .env("PLANNER_MCP_FIXTURE_ADDRESS", &address)
            .env("PLANNER_MCP_FIXTURE_STORE", storage)
            .env("PLANNER_MCP_FIXTURE_ISSUER", issuer)
            .env("PLANNER_MCP_FIXTURE_KEY", key)
            .env("PLANNER_MCP_FIXTURE_SIGNING", signing)
            .env("PLANNER_DCR_FIXTURE_SKEW", skew.to_string())
            .spawn()
            .unwrap(),
    );
    let address = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "fixture broker exited at startup"
            );
            if let Ok(value) = std::fs::read_to_string(&address)
                && Url::parse(&value).is_ok()
            {
                break value;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    (address, child)
}

#[tokio::test]
async fn public_claude_connector_renews_after_expiry_and_restart_and_stays_revoked() {
    public_connector_renewal(CLAUDE_PUBLIC_CLIENT, false, None).await;
}

#[tokio::test]
async fn public_muse_connector_renews_after_expiry_and_restart_and_stays_revoked() {
    public_connector_renewal(&format!("{ORIGIN}{MUSE_METADATA}"), false, None).await;
}

#[tokio::test]
async fn workspace_reopens_after_upstream_expiry_and_restart_and_signs_out() {
    public_connector_renewal(&format!("{ORIGIN}{MUSE_METADATA}"), true, None).await;
}

#[tokio::test]
async fn registered_connectors_renew_after_restart_and_stay_revoked() {
    for (registered, callback) in [
        (MUSE_REDIRECT, MUSE_REDIRECT),
        (CLAUDE_REDIRECT, CLAUDE_REDIRECT),
        (
            "https://chatgpt.com/connector_platform_oauth_redirect",
            "https://chatgpt.com/connector_platform_oauth_redirect",
        ),
        (
            "http://127.0.0.1:1234/callback",
            "http://127.0.0.1:61000/callback",
        ),
    ] {
        public_connector_renewal("", false, Some((registered, callback))).await;
    }
}

async fn public_connector_renewal(
    client_id: &str,
    exercise_workspace: bool,
    dcr_redirects: Option<(&str, &str)>,
) {
    use axum::extract::Path as AxumPath;
    use axum::http::Method;
    use axum::routing::any;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FixtureStore {
        records: Mutex<HashMap<String, (String, Bytes)>>,
    }
    async fn storage_request(
        State(storage): State<Arc<FixtureStore>>,
        AxumPath(id): AxumPath<String>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let mut records = storage.records.lock().unwrap();
        if method == Method::GET {
            return match records.get(&id) {
                Some((version, body)) => {
                    ([(header::ETAG, version.clone())], body.clone()).into_response()
                }
                None => StatusCode::NOT_FOUND.into_response(),
            };
        }
        let marker = || {
            let id = headers.get("x-dcr-marker-id")?.to_str().unwrap().to_owned();
            let data = headers.get("x-dcr-marker").unwrap().to_str().unwrap();
            let data = URL_SAFE_NO_PAD.decode(data).unwrap();
            Some((id, (nonce(), Bytes::from(data))))
        };
        match (
            records.get(&id),
            headers.get(header::IF_MATCH),
            headers.get(header::IF_NONE_MATCH),
        ) {
            (None, None, Some(star)) if star == "*" && method == Method::PUT => {
                records.insert(id, (nonce(), body));
                records.extend(marker());
                StatusCode::CREATED.into_response()
            }
            (Some((version, _)), Some(found), None) if found == version.as_str() => {
                if method == Method::DELETE {
                    records.remove(&id);
                } else {
                    assert_eq!(method, Method::PUT);
                    records.insert(id, (nonce(), body));
                }
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::PRECONDITION_FAILED.into_response(),
        }
    }

    async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        (
            base,
            tokio::spawn(async move { axum::serve(socket, app).await.unwrap() }),
        )
    }

    async fn response_json(response: reqwest::Response) -> Value {
        serde_json::from_slice(&response.error_for_status().unwrap().bytes().await.unwrap())
            .unwrap()
    }

    let storage = Arc::new(FixtureStore::default());
    let (storage_url, storage_task) = serve(
        Router::new()
            .route("/v1/grant/{id}", any(storage_request))
            .route("/v1/dcr-client/{id}", any(storage_request))
            .with_state(storage.clone()),
    )
    .await;
    let key = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(key.path(), [42; 32]).unwrap();
    let storage_url = format!("{storage_url}/v1/grant/");
    let grant_store =
        mcp_store::GrantStore::at(key.path(), Url::parse(&storage_url).unwrap()).unwrap();
    let signing = fixture_key();
    let origin = ORIGIN;
    let resource = format!("{origin}/mcp");
    let scope = rhythm_agent::SCOPE;
    let (profile, _, _) = weekly::WeeklyConfig::release(package(), DID, "weekly").unwrap();
    let pds = SyntheticPds::default();
    let records = Arc::new(MemoryPds::for_owner(DID, "weekly"));
    PersonalSpace::with_key(&package(), DID, "weekly")
        .unwrap()
        .install(records.as_ref())
        .await
        .unwrap();
    {
        let mut fixture = pds.0.lock().unwrap();
        fixture.renewable_agent = true;
        fixture.browser_access_ttl = Some(300);
        fixture.owners.insert(DID.into(), records);
        fixture.approved_apps.insert(
            format!("{origin}{AT_CLIENT}"),
            format!(
                "atproto {}",
                profile.rhythm_agent_scopes().unwrap().join(" ")
            ),
        );
    }
    let (issuer, issuer_task) = serve(process_issuer_router(pds.clone())).await;
    let restart = |skew| start_process(&storage_url, &issuer, key.path(), signing.path(), skew);
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let skew = if dcr_redirects.is_some() {
        -(dcr::UNUSED_WINDOW as i64) - 60
    } else {
        0
    };
    let (first, first_task) = restart(skew).await;
    let metadata = response_json(
        http.get(format!("{first}/.well-known/oauth-authorization-server"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        metadata["grant_types_supported"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(metadata["scopes_supported"], json!([scope]));
    let muse_metadata = response_json(
        http.get(format!("{first}{MUSE_METADATA}"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        muse_metadata["client_id"],
        format!("{origin}{MUSE_METADATA}")
    );
    assert_eq!(
        muse_metadata["grant_types"],
        metadata["grant_types_supported"]
    );
    assert_eq!(muse_metadata["redirect_uris"], json!([MUSE_REDIRECT]));
    assert_eq!(muse_metadata["scope"], scope);
    let browser_metadata = response_json(
        http.get(format!("{first}{}", weekly::BROWSER_METADATA))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        browser_metadata["grant_types"],
        json!(["authorization_code"])
    );
    assert_eq!(
        metadata["registration_endpoint"],
        format!("{origin}/oauth/register")
    );
    let root = response_json(
        http.get(format!("{first}{}", agent_discovery::ROOT_METADATA))
            .send()
            .await
            .unwrap(),
    )
    .await;
    let path = response_json(
        http.get(format!("{first}{METADATA_PATH}"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(root, path);
    assert_eq!(root["resource"], resource);
    let unauthorized = http
        .get(format!("{first}/mcp?codemode=false"))
        .header(header::HOST, "planner.crate.social")
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert!(
        unauthorized.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .unwrap()
            .contains(&format!("{origin}{METADATA_PATH}"))
    );
    let body: Value = serde_json::from_slice(&unauthorized.bytes().await.unwrap()).unwrap();
    assert_eq!(
        body["resource_metadata"],
        format!("{origin}{METADATA_PATH}")
    );
    let llms = http
        .get(format!("{first}/llms.txt"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(llms.contains(&resource));
    assert!(llms.contains("planner_daily_context"));

    let registration;
    let mut unused_registration = None;
    let (client_id, callback) = if let Some((registered, callback)) = dcr_redirects {
        let register = |data: Value| {
            http.post(format!("{first}/oauth/register"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(data.to_string())
        };
        for bad in [
            json!({"redirect_uris":["https://localhost/callback"]}),
            json!({"redirect_uris":[registered],"grant_types":[]}),
            json!({"redirect_uris":[registered],"response_types":[]}),
            json!({"redirect_uris":[registered],"token_endpoint_auth_method":"client_secret_basic"}),
        ] {
            assert_eq!(
                register(bad).send().await.unwrap().status(),
                StatusCode::BAD_REQUEST
            );
        }
        for _ in 0..10 {
            let malformed = register(json!({"redirect_uris":[]})).send().await.unwrap();
            assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
        }
        let unused = response_json(
            register(json!({"redirect_uris":[registered]}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        unused_registration = Some(unused["client_id"].as_str().unwrap().to_owned());
        let result =
            register(json!({"redirect_uris":[registered],"client_name":"Open test connector"}))
                .send()
                .await
                .unwrap();
        assert_eq!(result.status(), StatusCode::CREATED);
        assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
        registration = response_json(result).await;
        assert_eq!(registration["redirect_uris"], json!([registered]));
        assert_eq!(registration["token_endpoint_auth_method"], "none");
        let client_id = registration["client_id"].as_str().unwrap();
        assert!(client_id.starts_with("dcr1."));
        (client_id, callback)
    } else {
        let unrenewed = authorize_selected_grant(
            &http,
            &first,
            &pds,
            (client_id, false, Some(DID)),
            (&resource, scope),
            false,
        )
        .await;
        assert!(unrenewed.get("refresh_token").is_none());
        assert!(storage.records.lock().unwrap().is_empty());
        let callback = if client_id.ends_with(MUSE_METADATA) {
            MUSE_REDIRECT
        } else {
            CLAUDE_REDIRECT
        };
        (client_id, callback)
    };
    let issued = authorize_to(
        &http,
        &first,
        &pds,
        (client_id, false, Some(DID), callback),
        (&resource, scope),
        dcr_redirects.is_none(),
    )
    .await;
    let access = issued["access_token"].as_str().unwrap();
    let refresh = issued["refresh_token"].as_str().unwrap();
    let family = grant_store.refresh_family(refresh).unwrap();

    let mcp = |base: &str, token: &str, body: Value| {
        http.post(format!("{base}/mcp"))
            .header(header::HOST, "planner.crate.social")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18")
            .bearer_auth(token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
    };
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}
    }});
    let initialized = response_json(mcp(&first, access, init).send().await.unwrap()).await;
    let instructions = initialized["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains(&resource));
    assert!(instructions.contains("planner_daily_context"));
    let unknown_query = http
        .post(format!("{first}/mcp?codemode=false"))
        .header(header::HOST, "planner.crate.social")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .bearer_auth(access)
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}).to_string());
    assert_eq!(unknown_query.send().await.unwrap().status(), StatusCode::OK);
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    assert_eq!(
        mcp(&first, access, list.clone())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let (version, mut stored) = grant_store.load(family).await.unwrap().unwrap();
    assert_eq!(stored.did.as_str(), DID);
    {
        let entries = storage.records.lock().unwrap();
        let ciphertext = &entries[family].1;
        for needle in [
            DID,
            refresh,
            stored.upstream.token_set.refresh_token.as_deref().unwrap(),
        ] {
            assert!(
                !ciphertext
                    .windows(needle.len())
                    .any(|chunk| chunk == needle.as_bytes())
            );
        }
    }
    // Age the idle expiry while keeping the sealed absolute deadline.
    let shortened_idle = mcp_store::now_ms() + 60_000;
    stored.expires = shortened_idle;
    stored.access_expires = 1;
    stored.upstream.token_set.expires_at = Some(atrium_api::types::string::Datetime::now());
    pds.0
        .lock()
        .unwrap()
        .grants
        .remove(&stored.upstream.token_set.access_token);
    assert!(
        grant_store
            .put(family, Some(&version), &stored)
            .await
            .unwrap()
    );
    assert_eq!(
        mcp(&first, access, list.clone())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let renew = |base: &str, token: &str, target: &str| {
        http.post(format!("{base}/oauth/token")).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", token),
            ("resource", target),
        ])
    };
    let renewed = response_json(renew(&first, refresh, &resource).send().await.unwrap()).await;
    assert_eq!(renewed["scope"], scope);
    assert!(renewed["refresh_token"] != issued["refresh_token"]);
    let (_, refreshed) = grant_store.load(family).await.unwrap().unwrap();
    assert!(refreshed.expires > shortened_idle);
    let encoded = serde_json::to_value(&refreshed).unwrap();
    let absolute = encoded["absolute_expires"].as_u64().unwrap();
    let mut capped: mcp_store::Record = serde_json::from_value(encoded.clone()).unwrap();
    capped.renew_connector_lifetime(absolute - 1);
    assert_eq!(capped.expires, absolute);
    let mut legacy = encoded;
    legacy.as_object_mut().unwrap().remove("absolute_expires");
    let mut legacy: mcp_store::Record = serde_json::from_value(legacy).unwrap();
    let prior_expiry = legacy.expires;
    legacy.renew_connector_lifetime(prior_expiry - 1);
    assert_eq!(legacy.expires, prior_expiry);

    drop(first_task);

    let (second, second_task) = restart(0).await;
    if let Some(unused) = unused_registration.as_deref() {
        let authorize = |client: &str| {
            http.get(format!("{second}/oauth/authorize")).query(&[
                ("response_type", "code"),
                ("client_id", client),
                ("redirect_uri", callback),
                ("resource", &resource),
                ("scope", scope),
                ("state", "state"),
                ("code_challenge_method", "S256"),
                ("code_challenge", &nonce()),
            ])
        };
        let response = authorize(unused).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(response.text().await.unwrap().contains("expired unused"));
        assert_eq!(
            authorize(client_id).send().await.unwrap().status(),
            StatusCode::OK
        );
    }
    let prior_refresh = renewed["refresh_token"].as_str().unwrap();
    let wrong_client = http
        .post(format!("{second}/oauth/token"))
        .basic_auth("connector-b", Some(fixture_secret("connector-b")))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", prior_refresh),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_client.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        renew(&second, prior_refresh, "https://other.example/mcp")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let after_restart = response_json(
        renew(&second, prior_refresh, &resource)
            .send()
            .await
            .unwrap(),
    )
    .await;
    let access = after_restart["access_token"].as_str().unwrap();
    let refresh = after_restart["refresh_token"].as_str().unwrap();
    let write = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
        "name":"planner_calendar_set","arguments":{"date":"2027-01-05","events":[{
            "id":"renewal","title":"Renewed after restart","start":"2027-01-05T10:00:00-08:00","end":"2027-01-05T10:30:00-08:00"
        }]}
    }});
    let saved = response_json(mcp(&second, access, write).send().await.unwrap()).await;
    assert_eq!(
        saved["result"]["structuredContent"]["eventCount"], 1,
        "{saved}"
    );
    let read = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
        "name":"planner_daily_context","arguments":{"period":"2027-01-05"}
    }});
    let result = response_json(mcp(&second, access, read).send().await.unwrap()).await;
    assert!(result.to_string().contains("Renewed after restart"));
    assert_eq!(pds.0.lock().unwrap().browser_rotations, 1);
    assert_eq!(
        http.post(format!("{second}/oauth/revoke"))
            .form(&[("client_id", client_id), ("token", refresh)])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(grant_store.load(family).await.unwrap().is_none());
    drop(second_task);

    let (third, third_task) = restart(0).await;
    assert_eq!(
        mcp(&third, access, list).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        renew(&third, refresh, &resource)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let issued_again = authorize_to(
        &http,
        &third,
        &pds,
        (client_id, false, Some(DID), callback),
        (&resource, scope),
        dcr_redirects.is_none(),
    )
    .await;
    let old = issued_again["refresh_token"].as_str().unwrap();
    let rotated = response_json(renew(&third, old, &resource).send().await.unwrap()).await;
    assert_eq!(
        renew(&third, old, &resource).send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let current = rotated["refresh_token"].as_str().unwrap();
    assert_eq!(
        renew(&third, current, &resource)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    if exercise_workspace {
        let workspace_store =
            mcp_store::GrantStore::at_workspace(key.path(), Url::parse(&storage_url).unwrap())
                .unwrap();
        pds.0.lock().unwrap().approved_apps.insert(
            format!("{origin}{}", rhythms::METADATA),
            format!("atproto {}", profile.rhythms_scopes().unwrap().join(" ")),
        );
        let meta = response_json(
            http.get(format!("{third}{}", rhythms::METADATA))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            meta["grant_types"],
            json!(["authorization_code", "refresh_token"])
        );
        let started = http
            .post(format!("{third}/planner/sign-in"))
            .header(header::ORIGIN, origin)
            .form(&[("account", DID)])
            .send()
            .await
            .unwrap();
        assert_eq!(started.status(), StatusCode::OK);
        let pending = started.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let state = pds.0.lock().unwrap().state.clone();
        let callback = http
            .get(format!("{third}{CALLBACK}"))
            .header(header::COOKIE, pending)
            .query(&[
                ("state", state.as_str()),
                ("iss", PDS),
                ("code", "synthetic-pds-code"),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(callback.status(), StatusCode::SEE_OTHER);
        assert_eq!(callback.headers()[header::LOCATION], "/home");
        let cookie = callback
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap())
            .find(|value| value.starts_with("__Host-planner-workspace="))
            .unwrap();
        assert!(cookie.contains("Max-Age=604800"));
        let cookie = cookie.split(';').next().unwrap();
        let slot = rhythms::workspace_slot(cookie.split_once('=').unwrap().1);
        assert!(grant_store.load(&slot).await.is_err());
        let (version, mut record) = workspace_store.load(&slot).await.unwrap().unwrap();
        record.upstream.token_set.expires_at = Some(atrium_api::types::string::Datetime::now());
        pds.0
            .lock()
            .unwrap()
            .grants
            .remove(&record.upstream.token_set.access_token);
        assert!(
            workspace_store
                .put(&slot, Some(&version), &record)
                .await
                .unwrap()
        );
        let (fresh, fresh_task) = restart(0).await;
        let landing = |base: &str| {
            http.get(format!("{base}/planner"))
                .header(header::COOKIE, cookie)
        };
        let response = landing(&fresh).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/home");
        assert_eq!(
            http.get(format!("{fresh}/home"))
                .header(header::COOKIE, cookie)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(pds.0.lock().unwrap().browser_rotations, 2);
        let signed_out = http
            .post(format!("{fresh}/planner/sign-out"))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, origin)
            .send()
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::SEE_OTHER);
        drop(fresh_task);
        let (after, after_task) = restart(0).await;
        assert_eq!(
            landing(&after).send().await.unwrap().status(),
            StatusCode::OK
        );
        assert!(workspace_store.load(&slot).await.unwrap().is_none());
        drop(after_task);
    }
    drop(third_task);
    issuer_task.abort();
    storage_task.abort();
}
