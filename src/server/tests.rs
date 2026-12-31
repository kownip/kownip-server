//! The Go tests of `internal/server/openapi_test.go`,
//! `internal/server/openapi_serve_test.go` and the HTTP half of the sign-in
//! tests, ported.

use std::sync::Arc;

use axum::body::Body;
use http::{header, Method, Request};
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use super::*;
use moss_accounts::access;
use moss_accounts::{auth, preferences};
use moss_platform::config;
use moss_platform::db::dbtest;
use moss_platform::metrics::Registry;

mod spec_gate;

/// The hand-written OpenAPI contract, relative to the crate's own directory.
pub const SPEC_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/api/openapi.yaml");

/// The metrics token of the test servers.
pub(crate) const TEST_METRICS_TOKEN: &str = "test-metrics-token";

const HTTP_METHODS: &[&str] = &[
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

struct Spec {
    doc: serde_yaml::Value,
    /// `METHOD /path` to its operation object.
    ops: std::collections::HashMap<String, serde_yaml::Value>,
}

fn load_spec() -> Spec {
    let raw = std::fs::read_to_string(SPEC_PATH).expect("read spec");
    let doc: serde_yaml::Value = serde_yaml::from_str(&raw).expect("parse spec");
    let mut ops = std::collections::HashMap::new();
    if let Some(paths) = lookup(&doc, &["paths"]).and_then(|v| v.as_mapping()) {
        for (path, item) in paths {
            let Some(path) = path.as_str() else { continue };
            let Some(item) = item.as_mapping() else {
                continue;
            };
            for (method, op) in item {
                let Some(method) = method.as_str() else {
                    continue;
                };
                if !HTTP_METHODS.contains(&method) {
                    continue;
                }
                ops.insert(format!("{} {path}", method.to_uppercase()), op.clone());
            }
        }
    }
    Spec { doc, ops }
}

fn lookup<'a>(value: &'a serde_yaml::Value, path: &[&str]) -> Option<&'a serde_yaml::Value> {
    let mut current = value;
    for part in path {
        current = current
            .as_mapping()?
            .get(serde_yaml::Value::String((*part).to_string()))?;
    }
    Some(current)
}

fn string_field<'a>(value: &'a serde_yaml::Value, name: &str) -> Option<&'a str> {
    value
        .as_mapping()?
        .get(serde_yaml::Value::String(name.to_string()))?
        .as_str()
}

// --- spec tests --------------------------------------------------------

#[test]
fn spec_version_matches_const() {
    let spec = load_spec();
    let info = lookup(&spec.doc, &["info"]).expect("info object");
    let version = string_field(info, "version").expect("info.version");
    assert_eq!(version, SPEC_VERSION, "api/openapi.yaml info.version");
}

/// `patchConfig` accepts the writable settings of the registry, no others.
#[test]
fn spec_config_patch_matches_the_registry() {
    let spec: serde_json::Value =
        serde_json::from_slice(openapi::json().expect("json")).expect("spec");
    let listed = &spec["components"]["schemas"]["ConfigPatch"]["properties"];
    let mut listed = listed.as_object().expect("properties").clone();
    for setting in moss_config::settings() {
        if !setting.writable {
            continue;
        }
        let key = &setting.key;
        let mut entry = listed
            .remove(key)
            .unwrap_or_else(|| panic!("ConfigPatch lacks {key}"));
        entry.as_object_mut().expect("entry").remove("description");
        let mut want = match setting.setting_type {
            config::SettingType::Integer => {
                serde_json::json!({"type": ["integer", "null"], "minimum": setting.min})
            }
            _ => serde_json::json!({"type": ["string", "null"]}),
        };
        if setting.setting_type == config::SettingType::Secret {
            want["maxLength"] = 512.into();
        }
        if setting.max > 0 {
            want["maximum"] = setting.max.into();
        }
        if !setting.options.is_empty() {
            let mut options: Vec<_> = setting.options.iter().map(|o| Some(o.as_str())).collect();
            options.push(None);
            want["enum"] = serde_json::json!(options);
        }
        assert_eq!(entry, want, "{key}");
    }
    let extra: Vec<&String> = listed.keys().collect();
    assert!(extra.is_empty(), "not writable settings: {extra:?}");
}

/// In `{ type: string, description: One, two }` the comma ends the
/// description and "two" becomes a key without a value.
#[test]
fn spec_has_no_cut_off_descriptions() {
    fn walk(at: &str, value: &serde_yaml::Value, found: &mut Vec<String>) {
        match value {
            serde_yaml::Value::Mapping(map) => {
                for (key, value) in map {
                    let at = format!("{at}/{}", key.as_str().unwrap_or("?"));
                    if value.is_null() {
                        found.push(at);
                    } else {
                        walk(&at, value, found);
                    }
                }
            }
            serde_yaml::Value::Sequence(items) => {
                for item in items {
                    walk(at, item, found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk("", &load_spec().doc, &mut found);
    found.retain(|at| !at.contains("/example"));
    assert!(found.is_empty(), "keys without a value: {found:#?}");
}

/// People read the spec, so its texts name the product, not its codenames.
/// Code in backticks and the name of the log file are the exception.
#[test]
fn spec_texts_have_no_codenames() {
    fn walk(path: &str, value: &serde_yaml::Value, found: &mut Vec<String>) {
        match value {
            serde_yaml::Value::Mapping(map) => {
                for (key, child) in map {
                    let key = key.as_str().unwrap_or_default();
                    let path = format!("{path}/{key}");
                    if let ("title" | "summary" | "description", Some(text)) = (key, child.as_str())
                    {
                        let plain: String = text.split('`').step_by(2).collect();
                        let plain = plain.replace("moss.log", "");
                        let named = plain
                            .split(|c: char| !c.is_ascii_alphanumeric())
                            .any(|w| ["moss", "vod", "kow"].contains(&w.to_lowercase().as_str()));
                        if named {
                            found.push(path.clone());
                        }
                    }
                    walk(&path, child, found);
                }
            }
            serde_yaml::Value::Sequence(items) => {
                for item in items {
                    walk(path, item, found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk("", &load_spec().doc, &mut found);
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn spec_operations_are_tagged_and_secured() {
    let spec = load_spec();
    let mut keys: Vec<&String> = spec.ops.keys().collect();
    keys.sort();
    for key in keys {
        let op = &spec.ops[key];
        let tags: Vec<&str> = op
            .as_mapping()
            .and_then(|m| m.get(serde_yaml::Value::String("tags".to_string())))
            .and_then(|t| t.as_sequence())
            .map(|tags| tags.iter().filter_map(|t| t.as_str()).collect())
            .unwrap_or_default();
        let admin = tags.contains(&"admin");
        let user = tags.contains(&"user");
        let provider = tags.contains(&"oidc-provider");
        assert!(
            admin || user || provider,
            "{key}: needs the tag admin, user, oidc-provider or both of the first two"
        );
        let security = op
            .as_mapping()
            .and_then(|m| m.get(serde_yaml::Value::String("security".to_string())));
        let security = match security {
            Some(serde_yaml::Value::Null) | None => {
                panic!("{key}: needs an explicit security entry")
            }
            Some(value) => value,
        };
        if let Some(requirements) = security.as_sequence() {
            for requirement in requirements {
                if let Some(schemes) = requirement.as_mapping() {
                    for scheme in schemes.keys().filter_map(|k| k.as_str()) {
                        if scheme == "userToken" {
                            assert!(user, "{key}: admin-only operation accepts userToken");
                        }
                        if scheme == "metricsToken" {
                            assert!(admin, "{key}: user-only operation lists metricsToken");
                        }
                    }
                }
            }
        }
    }
}

// --- HTTP harness ------------------------------------------------------

pub(crate) struct TestServer {
    pub(crate) router: axum::routing::Router,
    pub(crate) users: Arc<users::Service>,
    pub(crate) _db: dbtest::TestDb,
}

/// A server over `deps`, with the user service its tests sign in through.
pub(crate) fn from_deps(deps: Deps, users: Arc<users::Service>, db: dbtest::TestDb) -> TestServer {
    TestServer {
        router: Server::new(deps).into_router(),
        users,
        _db: db,
    }
}

/// A scheduler over `db`, with no kinds: enough for the routes to exist.
fn test_scheduler(db: moss_platform::db::Db) -> Arc<moss_jobs::tasks::Scheduler> {
    let store = Arc::new(moss_jobs::tasks::Store::new(db));
    Arc::new(moss_jobs::tasks::Scheduler::new(
        store,
        moss_jobs::tasks::Options::default(),
    ))
}

pub(super) async fn test_server(secure_cookie: bool) -> TestServer {
    test_server_with(secure_cookie, None).await
}

pub(super) async fn test_server_with(
    secure_cookie: bool,
    public_url: Option<config::publicurl::PublicUrl>,
) -> TestServer {
    test_server_with_oidc(secure_cookie, public_url, None).await
}

/// Like `test_server_with`, with an OpenID Connect provider when `oidc` is set.
pub(super) async fn test_server_with_oidc(
    secure_cookie: bool,
    public_url: Option<config::publicurl::PublicUrl>,
    oidc: Option<Arc<moss_accounts::oidc::Provider>>,
) -> TestServer {
    let db = dbtest::open_test_db().await;
    test_server_on(db, secure_cookie, public_url, oidc).await
}

/// Like `test_server_with_oidc`, over a test database the caller opened, so
/// a provider built on it shares the server's data.
pub(super) async fn test_server_on(
    db: dbtest::TestDb,
    secure_cookie: bool,
    public_url: Option<config::publicurl::PublicUrl>,
    oidc: Option<Arc<moss_accounts::oidc::Provider>>,
) -> TestServer {
    test_server_logging_to(
        db,
        secure_cookie,
        public_url,
        oidc,
        Arc::new(TracingRequestLog),
        Arc::new(Timestamp::now),
    )
}

/// A server whose sign-in clock is `now`, for tests of session ages.
pub(super) async fn test_server_at(
    public_url: Option<config::publicurl::PublicUrl>,
    now: users::Clock,
) -> TestServer {
    let db = dbtest::open_test_db().await;
    test_server_logging_to(
        db,
        false,
        public_url,
        None,
        Arc::new(TracingRequestLog),
        now,
    )
}

/// Like `test_server_on`, with `log` as the request log.
fn test_server_logging_to(
    db: dbtest::TestDb,
    secure_cookie: bool,
    public_url: Option<config::publicurl::PublicUrl>,
    oidc: Option<Arc<moss_accounts::oidc::Provider>>,
    log: Arc<dyn RequestLog>,
    now: users::Clock,
) -> TestServer {
    let users = Arc::new(users::Service::with_clock(
        users::Store::new(db.db().clone()),
        Arc::clone(&now),
    ));
    let access_service = Arc::new(access::Service::new(
        access::Store::new(db.db().clone()),
        Arc::clone(&users),
    ));
    let cfg = auth::Config {
        now: Arc::clone(&now),
        ..auth::Config::new(
            config::DEFAULT_AUTH_SESSION_TTL,
            config::DEFAULT_AUTH_SESSION_MAX_AGE,
            secure_cookie,
        )
    };
    let auth_service = Arc::new(auth::Service::new(Arc::clone(&users), cfg));
    let prefs = Arc::new(preferences::Handler::new(preferences::Store::new(
        db.db().clone(),
        None,
    )));
    let signin = Arc::new(moss_accounts::signin::SignIn::fixed(
        &users, public_url, oidc,
    ));
    let passkeys_service = Arc::new(moss_accounts::passkeys::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::clone(&signin),
        Arc::clone(&now),
    ));
    let login_codes_service = Arc::new(moss_accounts::logincodes::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::new(Timestamp::now),
    ));
    let device_signin = Arc::new(moss_accounts::devicesignin::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::clone(&auth_service),
        Arc::new(Timestamp::now),
    ));
    let deps = Deps {
        passkeys: passkeys_service,
        login_codes: login_codes_service,
        device_signin,
        signin: Arc::clone(&signin),
        oidc_clients: Arc::new(moss_accounts::oidc::clients::Clients::new(
            db.db().clone(),
            Arc::new(Timestamp::now),
        )),
        external: Arc::new(moss_accounts::external::Service::new(
            db.db().clone(),
            Arc::clone(&signin),
            Arc::clone(&users),
            Arc::new(moss_platform::timestamp::Timestamp::now),
        )),
        db: db.db().clone(),
        users: Arc::clone(&users),
        auth: auth_service,
        preferences: prefs,
        catalog: Some(Arc::new(moss_catalog::Store::new(db.db().clone()))),
        still_fetcher: None,
        scheduler: Some(test_scheduler(db.db().clone())),
        metadata: None,
        search: None,
        admin_search: None,
        reindex: None,
        strm: None,
        playback: None,
        playback_sessions: None,
        progress: None,
        activity: None,
        video: None,
        downloads: None,
        saves: None,
        exports: None,
        sabnzbd: None,
        access: Some(Arc::clone(&access_service)),
        data_dir: String::new(),
        web_dir: String::new(),
        server_name: Arc::new(String::new) as Arc<dyn Fn() -> String + Send + Sync>,
        server_id: "0123456789abcdef0123456789abcdef".to_string(),
        server_key: Arc::new(
            moss_platform::server_key::ServerKey::from_seed(&moss_platform::secrets::Secret::new(
                "00".repeat(32),
            ))
            .expect("server key"),
        ),
        local_urls: Arc::new(|| vec!["http://192.168.1.10:23976".to_string()]),
        started_at: Timestamp::now(),
        metadata_providers: Arc::new(Vec::new),
        memory: None,
        settings: None,
        restart: None,
        metrics_history: None,
        fs: false,
        schedules: None,
        hardware_source: None,
        streams_source: None,
        streams_positions: None,
        watching_source: None,
        insights_live: None,
        useradmin: false,
        watch_party: None,
        accessadmin: false,
        libraries_busy: None,
        libraries_invalidator: None,
        library_scan_schedule: None,
        diagnostics: None,
        segments: None,
        attributions: Vec::new(),
        acquisition: Some(AcquisitionDeps::default()),
        background: moss_platform::background::Background::new(),
        issues: None,
        version: "test".to_string(),
        metrics: Arc::new(Registry::new()),
        tls: Arc::default(),
        trusted_proxies: Arc::new(moss_platform::http::client_addr::TrustedProxies::from_text(
            moss_platform::http::client_addr::DEFAULT_TRUSTED_PROXIES,
        )),
        scrape_access: Arc::new(moss_platform::metrics::scrape::ScrapeAccess::new(
            moss_platform::secrets::Secret::new(TEST_METRICS_TOKEN),
        )),
    };
    let _ = access_service;
    TestServer {
        router: Server::new(deps).into_router_with(log),
        users,
        _db: db,
    }
}

pub(crate) struct TestResponse {
    pub(crate) status: u16,
    pub(crate) headers: http::HeaderMap,
    pub(crate) body: Vec<u8>,
}

impl TestResponse {
    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }

    pub(super) fn header(&self, name: header::HeaderName) -> String {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    }

    pub(crate) fn error_code(&self) -> String {
        self.json()
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string()
    }
}

impl TestServer {
    pub(crate) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&str>,
        bearer: Option<&str>,
        cookie: Option<&str>,
    ) -> TestResponse {
        let mut builder = Request::builder().method(method).uri(path);
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        if let Some(token) = bearer {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(token) = cookie {
            builder = builder.header(header::COOKIE, format!("moss_session={token}"));
        }
        let request = builder
            .body(Body::from(body.unwrap_or_default().to_string()))
            .expect("request");
        self.send(request).await
    }

    /// Sends `request` as a connection from `peer` would, with
    /// `X-Forwarded-For: forwarded_for` when it is set.
    pub(crate) async fn send_from(
        &self,
        peer: &str,
        forwarded_for: Option<&str>,
        mut request: Request<Body>,
    ) -> TestResponse {
        request
            .extensions_mut()
            .insert(axum::extract::connect_info::ConnectInfo(
                peer.parse::<std::net::SocketAddr>().expect("peer"),
            ));
        if let Some(chain) = forwarded_for {
            request.headers_mut().insert(
                "x-forwarded-for",
                http::HeaderValue::from_str(chain).expect("header"),
            );
        }
        self.send(request).await
    }

    pub(crate) async fn send(&self, request: Request<Body>) -> TestResponse {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes()
            .to_vec();
        TestResponse {
            status,
            headers,
            body,
        }
    }

    pub(crate) async fn get(&self, path: &str, bearer: Option<&str>) -> TestResponse {
        self.call(Method::GET, path, None, bearer, None).await
    }

    pub(super) async fn login(&self, username: &str, password: &str) -> TestResponse {
        let body = format!(r#"{{"username":"{username}","password":"{password}"}}"#);
        self.call(Method::POST, "/api/v1/auth/login", Some(&body), None, None)
            .await
    }

    pub(crate) async fn create_user(&self, username: &str, admin: bool) -> users::User {
        self.users
            .create(username, "", "correct horse battery", admin)
            .await
            .expect("create user")
    }

    pub(crate) async fn token(&self, username: &str) -> String {
        let response = self.login(username, "correct horse battery").await;
        assert_eq!(response.status, 200, "login {username}");
        response.json()["token"]
            .as_str()
            .expect("token")
            .to_string()
    }
}

pub(super) fn session_cookie(response: &TestResponse) -> Option<String> {
    response
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("moss_session="))
        .map(|v| v.to_string())
}

// --- HTTP tests --------------------------------------------------------

#[tokio::test]
async fn login_failures_are_identical_and_limited() {
    // A fixed clock: the lock's time left is then exactly its length,
    // however long the password checks take.
    let server = test_server_at(None, Arc::new(|| Timestamp(1_772_600_767_000))).await;
    server.create_user("alice", false).await;
    let bob = server.create_user("bob", false).await;
    server
        .users
        .set_disabled(&bob.id, true)
        .await
        .expect("disable");

    let mut bodies = Vec::new();
    for (username, password) in [
        ("alice", "wrong password"),
        ("ghost", "correct horse battery"),
        ("bob", "correct horse battery"),
    ] {
        let response = server.login(username, password).await;
        assert_eq!(response.status, 401);
        assert_eq!(response.error_code(), "invalid_credentials");
        assert!(session_cookie(&response).is_none());
        // Each request has its own id; the rest of the body must match.
        let mut body = response.json();
        body["error"]
            .as_object_mut()
            .expect("error object")
            .remove("request_id");
        bodies.push(body);
    }
    assert_eq!(bodies[0], bodies[1]);
    assert_eq!(bodies[0], bodies[2]);

    // Ten failures lock the username: 429 with Go's Retry-After.
    for _ in 0..10 {
        let _ = server.login("alice", "wrong password").await;
    }
    let limited = server.login("alice", "correct horse battery").await;
    assert_eq!(limited.status, 429);
    assert_eq!(limited.error_code(), "too_many_attempts");
    assert_eq!(limited.header(header::RETRY_AFTER), "60");
}

fn login_request(username: &str, password: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(
            r#"{{"username":"{username}","password":"{password}"}}"#
        )))
        .expect("request")
}

#[tokio::test]
async fn clients_behind_one_trusted_proxy_have_their_own_address_limit() {
    let server = test_server(false).await;
    server.create_user("alice", false).await;
    for n in 0..30 {
        let response = server
            .send_from(
                "127.0.0.1:40000",
                Some("203.0.113.9"),
                login_request(&format!("guess{n}"), "wrong password"),
            )
            .await;
        assert_eq!(response.status, 401, "guess {n}");
    }
    let limited = server
        .send_from(
            "127.0.0.1:40000",
            Some("203.0.113.9"),
            login_request("alice", "correct horse battery"),
        )
        .await;
    assert_eq!(limited.status, 429);
    assert_eq!(limited.error_code(), "too_many_attempts");
    let other = server
        .send_from(
            "127.0.0.1:40000",
            Some("198.51.100.4"),
            login_request("alice", "correct horse battery"),
        )
        .await;
    assert_eq!(
        other.status,
        200,
        "{}",
        String::from_utf8_lossy(&other.body)
    );
    let spoofed = server
        .send_from(
            "203.0.113.9:5555",
            Some("192.0.2.1"),
            login_request("alice", "correct horse battery"),
        )
        .await;
    assert_eq!(
        spoofed.status, 429,
        "a direct client cannot pick its address"
    );
}

// --- the rest of internal/server, ported ---------------------------------

impl TestServer {
    /// A bearer token for a fresh administrator.
    async fn admin(&self) -> String {
        self.create_user("admin", true).await;
        self.token("admin").await
    }
}

#[tokio::test]
async fn metrics_endpoint() {
    let server = test_server(false).await;
    let token = server.admin().await;
    server.get("/healthz", None).await;
    server.get("/healthz", None).await;
    server.get("/api/v1/libraries", Some(&token)).await;
    server.get("/api/v1/libraries/nope", Some(&token)).await;

    let metrics = server.get("/metrics", Some(&token)).await;
    assert_eq!(metrics.status, 200);
    assert_eq!(
        metrics.header(header::CONTENT_TYPE),
        "text/plain; version=0.0.4; charset=utf-8"
    );
    let out = String::from_utf8_lossy(&metrics.body).to_string();
    for want in [
        r#"kownip_http_requests_total{method="GET",route="GET /healthz",code="200"} 2"#,
        r#"kownip_http_requests_total{method="GET",route="GET /api/v1/libraries",code="200"} 1"#,
        r#"kownip_http_requests_total{method="GET",route="GET /api/v1/libraries/{id}",code="404"} 1"#,
        r#"kownip_http_request_duration_seconds_count{route="GET /healthz"} 2"#,
        r#"# TYPE kownip_http_request_duration_seconds histogram"#,
        // The scrape itself is in flight, so the gauge reads 1 here.
        r#"kownip_http_requests_in_flight 1"#,
    ] {
        assert!(
            out.contains(&format!("{want}\n")),
            "missing {want:?} in:\n{out}"
        );
    }
    // Ids are never label values: the pattern is recorded, not the path.
    assert!(
        !out.contains("libraries/nope"),
        "a raw path leaked into the exposition:\n{out}"
    );
}

fn metrics_request(bearer: Option<&str>) -> Request<Body> {
    let mut request = Request::builder().uri("/metrics");
    if let Some(token) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn metrics_are_for_admins_the_token_and_this_computer() {
    let server = test_server(false).await;
    let admin = server.admin().await;
    server.create_user("viewer", false).await;
    let user = server.token("viewer").await;
    let public = "203.0.113.9:5555";

    let anonymous = server.send_from(public, None, metrics_request(None)).await;
    assert_eq!(anonymous.status, 404);
    assert_eq!(anonymous.error_code(), "not_found");
    let wrong = server
        .send_from(public, None, metrics_request(Some("not-the-token")))
        .await;
    assert_eq!(wrong.status, 404);
    let signed_in = server
        .send_from(public, None, metrics_request(Some(&user)))
        .await;
    assert_eq!(signed_in.status, 404, "a user who is not an admin");

    let right = server
        .send_from(public, None, metrics_request(Some(TEST_METRICS_TOKEN)))
        .await;
    assert_eq!(right.status, 200);
    let local = server
        .send_from("127.0.0.1:40000", None, metrics_request(None))
        .await;
    assert_eq!(local.status, 200);
    let as_admin = server
        .send_from(public, None, metrics_request(Some(&admin)))
        .await;
    assert_eq!(as_admin.status, 200);

    let proxied = server
        .send_from(
            "127.0.0.1:40000",
            Some("203.0.113.9"),
            metrics_request(None),
        )
        .await;
    assert_eq!(
        proxied.status, 404,
        "a public client behind the trusted proxy"
    );
}

// --- step 7: playback, progress, activity and /video/ -------------------

/// A start's client name must reach the registry; a blank name leaves the
/// session without one.
#[tokio::test]
async fn client_name_flows_to_stream_item() {
    use moss_playback::start::{OpenedSession, Sessions as _};

    let registry = Arc::new(moss_playback::sessions::Registry::new(
        moss_config::DEFAULT_SESSION_IDLE,
        moss_config::DEFAULT_SESSION_DROP,
    ));
    let now = moss_platform::timestamp::Timestamp(100_000);
    let sessions = crate::server::playback::StartSessions::new(Arc::clone(&registry));
    for name in ["Living room TV", ""] {
        sessions
            .open(
                OpenedSession {
                    user_id: "local".to_string(),
                    kind: "movie".to_string(),
                    item_id: "m1".to_string(),
                    mode: "remux".to_string(),
                    expires_at: now.add(moss_platform::timestamp::HOUR),
                    client_name: name.to_string(),
                    ..OpenedSession::default()
                },
                now,
            )
            .await
            .expect("open");
    }
    let views = registry.snapshot(now);
    assert_eq!(views.len(), 2);
    let mut named = 0;
    let mut bare = 0;
    for view in &views {
        if view.session.client_name.is_empty() {
            bare += 1;
            continue;
        }
        named += 1;
        assert_eq!(view.session.client_name, "Living room TV");
    }
    assert_eq!((named, bare), (1, 1));
}

#[tokio::test]
async fn a_renewed_cookie_keeps_the_user() {
    let server = test_server(false).await;
    server.create_user("alice", false).await;
    let token = server.token("alice").await;
    // Move the expiry to a quarter of the TTL from the login, so the next request renews it.
    let db = server._db.db();
    db.query("UPDATE auth_sessions SET expires_at = created_at + (expires_at - created_at) / 4")
        .execute(db)
        .await
        .expect("move expiry");
    let response = server
        .call(Method::GET, "/api/v1/auth/me", None, None, Some(&token))
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["username"], "alice");
    assert!(
        session_cookie(&response).is_some(),
        "the cookie was not renewed"
    );
}

/// The enums of the spec that name why a start was refused or transcoded are
/// the codes moss gives. kow has words for every one of them.
#[test]
fn the_reason_enums_of_the_spec_are_the_codes_of_moss() {
    use moss_playback::selection::*;

    let spec: serde_json::Value =
        serde_json::from_slice(openapi::json().expect("json")).expect("spec");
    let codes = |path: &str| -> Vec<String> {
        serde_json::from_value(spec.pointer(path).expect("an enum").clone()).expect("strings")
    };
    let schemas = "/components/schemas";
    assert_eq!(
        codes(&format!(
            "{schemas}/InsightsProblems/properties/refusals/properties/recent/items/properties/reason/enum"
        )),
        moss_playback::start::REFUSAL_CODES.map(|c| c.as_str().to_string())
    );
    assert_eq!(
        codes(&format!(
            "{schemas}/PlaybackResponse/properties/transcode_reason/enum"
        )),
        [
            TRANSCODE_REASON_CODEC_UNSUPPORTED,
            TRANSCODE_REASON_RESOLUTION,
            TRANSCODE_REASON_QUALITY,
            TRANSCODE_REASON_BURN_SUBTITLE,
            TRANSCODE_REASON_CODEC_PROFILE,
            TRANSCODE_REASON_CODEC_LEVEL,
            TRANSCODE_REASON_BIT_DEPTH,
            TRANSCODE_REASON_HDR,
            TRANSCODE_REASON_BITRATE,
            TRANSCODE_REASON_AUDIO_CHANNELS,
        ]
    );
}
