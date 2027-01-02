//! The Go tests of `internal/server` that run over a real [`crate::app::App`]
//! and the full route table, as Go's `newEnv` built them.

use std::sync::Arc;

use axum::body::Body;
use http::{header, HeaderMap, Method, Request};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use crate::app::tests::{test_config, TestLog};
use crate::app::Log as _;
use crate::app::{App, Deps};
use crate::server::{
    api_request_attrs, from_app as server_from_app, handler_panic_attrs, internal_error_attrs,
    RequestLog,
};
use moss_platform::api::{self, requestid::RequestId};

/// A running app, its router and an admin token, as Go's `env` held them.
pub(crate) struct Env {
    pub app: Arc<App>,
    router: axum::routing::Router,
    /// The admin's bearer token.
    pub token: String,
    /// Counts the libraries this environment created.
    libraries: std::sync::atomic::AtomicUsize,
    pub logs: Arc<TestLog>,
    pub(crate) _base: tempfile::TempDir,
}

/// Writes the request log into the app's captured log.
struct TestRequestLog {
    log: Arc<TestLog>,
}

impl RequestLog for TestRequestLog {
    fn api_request(
        &self,
        ids: &RequestId,
        method: &str,
        path: &str,
        status: u16,
        code: Option<api::ErrorCode>,
        duration_ms: i64,
    ) {
        self.log.info(
            "api request",
            &api_request_attrs(ids, method, path, status, code, duration_ms),
        );
    }

    fn internal_error(&self, ids: &RequestId, method: &str, path: &str, cause: &str) {
        self.log.error(
            "api: internal error",
            &internal_error_attrs(ids, method, path, cause),
        );
    }

    fn handler_panic(&self, ids: &RequestId, method: &str, path: &str, panic: &str) {
        self.log.error(
            "handler panic",
            &handler_panic_attrs(ids, method, path, panic),
        );
    }
}

/// Builds an app over a fresh directory and signs in an administrator.
pub(crate) async fn new_env() -> Env {
    new_env_with(|_| {}).await
}

/// [`new_env`] with the configuration adjusted first.
pub(crate) async fn new_env_with(mutate: impl FnOnce(&mut moss_config::Config)) -> Env {
    let deps = Deps {
        engine: Some(crate::app::tests::fake_engine()),
        ..Deps::default()
    };
    new_env_from(deps, mutate).await
}

/// [`new_env_with`] with other dependencies. Without an engine it is the real
/// one.
pub(crate) async fn new_env_from(deps: Deps, mutate: impl FnOnce(&mut moss_config::Config)) -> Env {
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let mut cfg = test_config(&data_dir);
    cfg.db_dsn = data_dir.join("moss.db").to_string_lossy().into_owned();
    mutate(&mut cfg);
    let logs = Arc::new(TestLog::default());
    let app = App::new(
        cfg,
        Deps {
            log: Some(Arc::clone(&logs) as Arc<dyn crate::app::Log>),
            ..deps
        },
    )
    .await
    .unwrap_or_else(|e| panic!("app: {e}"));
    let server = super::from_app(&app).await;
    let router = server.into_router_with(Arc::new(TestRequestLog {
        log: Arc::clone(&logs),
    }));
    let mut env = Env {
        app,
        router,
        token: String::new(),
        libraries: std::sync::atomic::AtomicUsize::new(0),
        logs,
        _base: base,
    };
    env.token = env.sign_in("admin", true).await;
    env
}

/// Creates a user and returns a bearer token for it.
pub(crate) async fn sign_in(env: &Env, username: &str, admin: bool) -> String {
    let user = env
        .app
        .users
        .create(username, "", "correct horse battery", admin)
        .await
        .expect("create user");
    let session = env
        .app
        .users
        .create_session(&user.id, moss_platform::timestamp::HOUR)
        .await
        .expect("session");
    session.token
}

impl Env {
    /// The app's router, to serve on a real listener.
    pub(crate) fn router(&self) -> axum::routing::Router {
        self.router.clone()
    }

    pub(crate) async fn sign_in(&mut self, username: &str, admin: bool) -> String {
        sign_in(self, username, admin).await
    }

    pub(crate) async fn user_id(&self, username: &str) -> String {
        self.app.users.by_username(username).await.expect("user").id
    }

    /// Serves through the production request log, which writes `tracing`
    /// events, instead of the captured app log.
    pub(crate) async fn use_tracing_request_log(&mut self) {
        self.router = server_from_app(&self.app).await.into_router();
    }

    /// Sends a request as the admin.
    pub(crate) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value, HeaderMap) {
        self.call_with(Some(&self.token), method, path, body).await
    }

    /// Sends a request with the given bearer token; `None` sends none.
    pub(crate) async fn call_with(
        &self,
        token: Option<&str>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value, HeaderMap) {
        let has_body = body.is_some();
        let payload = body.map(|value| value.to_string()).unwrap_or_default();
        let mut builder = Request::builder().method(method).uri(path);
        if has_body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        if let Some(token) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let mut request = builder.body(Body::from(payload)).expect("request");
        // The ported tests run in process; a real connection would carry this.
        request
            .extensions_mut()
            .insert(axum::extract::connect_info::ConnectInfo(
                "127.0.0.1:34567"
                    .parse::<std::net::SocketAddr>()
                    .expect("addr"),
            ));
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let body = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, body, headers)
    }

    /// Creates a library over a fresh directory with `files` in it.
    pub(crate) async fn new_library(&self, files: &[&str]) -> (String, String) {
        let index = self
            .libraries
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = self._base.path().join(format!("library-{index}"));
        std::fs::create_dir_all(&path).expect("library root");
        for file in files {
            let file_path = path.join(file);
            std::fs::create_dir_all(file_path.parent().expect("parent")).expect("mkdir");
            std::fs::write(file_path, format!("video-{file}")).expect("write");
        }
        let (status, body, _) = self
            .call(
                Method::POST,
                "/api/v1/libraries",
                Some(json!({"name": "Films", "kind": "movies", "root_path": path})),
            )
            .await;
        assert_eq!(status, 201, "create library: {body}");
        (
            str_at(&body, &["id"]).to_string(),
            path.to_string_lossy().into_owned(),
        )
    }

    /// A directory under the environment's temp tree, kept until the test
    /// ends.
    pub(crate) fn scratch_dir(&self, name: &str) -> std::path::PathBuf {
        let path = self._base.path().join(name);
        std::fs::create_dir_all(&path).expect("scratch dir");
        path
    }

    pub(crate) async fn create_library(&self, name: &str, kind: &str) -> String {
        let root = self.scratch_dir(&format!(
            "library-{}",
            self.libraries
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let mut library = moss_catalog::Library {
            name: name.to_string(),
            kind: kind.to_string(),
            root_path: root.to_string_lossy().into_owned(),
            ..moss_catalog::Library::default()
        };
        self.app
            .store
            .create_library(&mut library)
            .await
            .expect("create library");
        library.id
    }
}

/// `body["a"]["b"]` as a string.
pub(crate) fn str_at<'a>(body: &'a Value, path: &[&str]) -> &'a str {
    let mut current = body;
    for part in path {
        current = &current[*part];
    }
    current.as_str().unwrap_or_default()
}

/// `body["a"]["b"]` as a number.
pub(crate) fn num_at(body: &Value, path: &[&str]) -> f64 {
    let mut current = body;
    for part in path {
        current = &current[*part];
    }
    current.as_f64().unwrap_or(-1.0)
}

/// A string array field.
pub(crate) fn strs(body: &Value, key: &str) -> Vec<String> {
    body[key]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn error_code(body: &Value) -> &str {
    str_at(body, &["error", "code"])
}

// --- server_test.go ----------------------------------------------------

/// `TestRoutes`.
#[tokio::test]
async fn routes() {
    let env = new_env().await;
    let mut want: Vec<String> = [
        "/api/",
        "/video/",
        "/x/",
        "/dav",
        "/dav/",
        "/sabnzbd/api",
        "GET /healthz",
        "GET /metrics",
        "GET /api/v1/server",
        "GET /api/v1/server/addresses",
        "POST /api/v1/server/proof",
        "GET /openapi.json",
        "GET /openapi.yaml",
        "GET /api/v1/libraries",
        "POST /api/v1/libraries",
        "POST /api/v1/libraries/import",
        "GET /api/v1/libraries/import/preview",
        "GET /api/v1/libraries/{id}",
        "GET /api/v1/titles",
        "GET /api/v1/rows",
        "GET /api/v1/rows/{id}",
        "GET /api/v1/me/shortcuts",
        "POST /api/v1/me/shortcuts",
        "PATCH /api/v1/me/shortcuts/{id}",
        "DELETE /api/v1/me/shortcuts/{id}",
        "GET /api/v1/me/calendar",
        "GET /api/v1/me/calendar/series",
        "PUT /api/v1/me/calendar/series/{id}",
        "DELETE /api/v1/me/calendar/series/{id}",
        "GET /api/v1/me/calendar/suggestions",
        "GET /api/v1/libraries/{id}/genres",
        "GET /api/v1/libraries/{id}/years",
        "GET /api/v1/libraries/{id}/titles",
        "GET /api/v1/libraries/{id}/collections",
        "GET /api/v1/collections",
        "GET /api/v1/collections/{id}",
        "GET /api/v1/items/{id}",
        "GET /api/v1/movies/{id}",
        "GET /api/v1/series/{id}",
        "GET /api/v1/series/{id}/languages",
        "GET /api/v1/series/{id}/seasons/{number}",
        "GET /api/v1/series/{id}/progress",
        "GET /api/v1/series/{id}/episodes",
        "GET /api/v1/episodes/{id}",
        "GET /api/v1/discover",
        "GET /api/v1/search",
        "GET /api/v1/search/areas",
        "GET /api/v1/search/online",
        "GET /api/v1/metadata/{id}",
        "GET /api/v1/metadata/{id}/details",
        "GET /api/v1/metadata/{id}/seasons/{number}",
        "GET /api/v1/metadata/{id}/similar",
        "GET /api/v1/admin/search",
        "GET /api/v1/me/settings",
        "POST /api/v1/items/{id}/playback",
        "DELETE /api/v1/playback/sessions/{id}",
        "POST /api/v1/playback/sessions/{id}/report",
        "POST /api/v1/files/{id}/download",
        "POST /api/v1/saves",
        "POST /api/v1/saves/check",
        "DELETE /api/v1/saves/{id}",
        "PUT /api/v1/items/{id}/progress",
        "GET /api/v1/items/{id}/progress",
        "DELETE /api/v1/items/{id}/progress",
        "GET /api/v1/continue-watching",
        "DELETE /api/v1/continue-watching/{id}",
        "PUT /api/v1/continue-watching/{id}",
        "GET /api/v1/me/preferences/{key}",
        "PUT /api/v1/me/preferences/{key}",
        "DELETE /api/v1/me/preferences/{key}",
        "POST /api/v1/auth/login",
        "POST /api/v1/auth/logout",
        "GET /api/v1/auth/me",
        "GET /api/v1/auth/setup",
        "POST /api/v1/auth/setup",
        "POST /api/v1/auth/passkeys/register/start",
        "POST /api/v1/auth/passkeys/register/finish",
        "POST /api/v1/auth/passkey/start",
        "POST /api/v1/auth/passkey/finish",
        "GET /api/v1/me/passkeys",
        "PATCH /api/v1/me/passkeys/{id}",
        "DELETE /api/v1/me/passkeys/{id}",
        "DELETE /api/v1/auth/password",
        "GET /api/v1/admin/users/{id}/passkeys",
        "DELETE /api/v1/admin/users/{id}/passkeys/{passkey_id}",
        "POST /api/v1/admin/users/{id}/login-codes",
        "POST /api/v1/auth/login-code",
        "POST /api/v1/auth/device-sign-in",
        "POST /api/v1/auth/device-sign-in/poll",
        "POST /api/v1/auth/device-sign-in/redeem",
        "GET /api/v1/me/device-sign-in/{code}",
        "POST /api/v1/me/device-sign-in/{code}/approve",
        "POST /api/v1/me/device-sign-in/{code}/deny",
        "GET /.well-known/openid-configuration",
        "GET /.well-known/oauth-authorization-server",
        "GET /.well-known/jwks.json",
        "POST /api/v1/admin/oidc/keys/rotate",
        "GET /api/v1/admin/oidc/clients",
        "POST /api/v1/admin/oidc/clients",
        "GET /api/v1/admin/oidc/clients/{id}",
        "PUT /api/v1/admin/oidc/clients/{id}",
        "DELETE /api/v1/admin/oidc/clients/{id}",
        "GET /api/v1/admin/oidc/clients/{id}/secrets",
        "POST /api/v1/admin/oidc/clients/{id}/secrets",
        "DELETE /api/v1/admin/oidc/clients/{id}/secrets/{secret_id}",
        "GET /api/v1/admin/oidc/clients/{id}/preview/{user_id}",
        "GET /oidc/authorize",
        "POST /oidc/authorize",
        "GET /api/v1/oidc/interactions/{id}",
        "POST /api/v1/oidc/interactions/{id}/complete",
        "POST /oidc/token",
        "POST /oidc/revoke",
        "POST /oidc/introspect",
        "GET /oidc/end-session",
        "POST /oidc/end-session",
        "GET /api/v1/oidc/logouts/{id}",
        "POST /api/v1/oidc/logouts/{id}/complete",
        "GET /api/v1/me/oidc/apps",
        "DELETE /api/v1/me/oidc/apps/{client_id}",
        "GET /oidc/userinfo",
        "POST /oidc/userinfo",
        "POST /api/v1/auth/password",
        "POST /api/v1/auth/reauthenticate",
        "GET /api/v1/admin/users",
        "POST /api/v1/admin/users",
        "GET /api/v1/admin/libraries/{id}/access",
        "PUT /api/v1/admin/libraries/{id}/access",
        "GET /api/v1/admin/users/{id}/libraries",
        "PUT /api/v1/admin/users/{id}/libraries",
        "GET /api/v1/admin/users/{id}",
        "PATCH /api/v1/admin/users/{id}",
        "GET /api/v1/admin/users/{id}/addresses",
        "GET /api/v1/admin/users/{id}/preferences",
        "GET /api/v1/activity",
        "GET /api/v1/admin/dashboard",
        "GET /api/v1/admin/insights/playback",
        "GET /api/v1/admin/insights/titles",
        "GET /api/v1/admin/insights/library",
        "GET /api/v1/admin/insights/people",
        "GET /api/v1/admin/insights/people/{user_id}",
        "GET /api/v1/admin/insights/titles/{kind}/{id}",
        "GET /api/v1/admin/insights/history",
        "GET /api/v1/admin/insights/devices",
        "GET /api/v1/admin/insights/bandwidth",
        "GET /api/v1/admin/insights/problems",
        "GET /api/v1/admin/config",
        "PATCH /api/v1/admin/config",
        "GET /api/v1/admin/metrics",
        "GET /api/v1/admin/streams",
        "GET /api/v1/admin/fs",
        "GET /api/v1/admin/schedules",
        "GET /api/v1/admin/services",
        "POST /api/v1/admin/schedules/check",
        "POST /api/v1/admin/schedules/{id}/run",
        "GET /api/v1/admin/server/tls",
        "GET /api/v1/admin/transcode/hardware",
        "GET /api/v1/admin/images/usage",
        "DELETE /api/v1/libraries/{id}",
        "PATCH /api/v1/libraries/{id}",
        "GET /images/movies/{id}/poster",
        "GET /images/movies/{id}/backdrop",
        "GET /images/movies/{id}/logo",
        "GET /images/series/{id}/poster",
        "GET /images/signin/{slot}",
        "GET /images/series/{id}/backdrop",
        "GET /images/series/{id}/logo",
        "GET /images/seasons/{id}/poster",
        "GET /images/series/{id}/episodes/{season}/{number}/thumb",
        "GET /images/series/{id}/episodes/{season}/{number}/still",
        "GET /images/episodes/{id}/thumb",
        "GET /images/episodes/{id}/still",
        "GET /images/people/{id}/profile",
        "GET /images/requests/{id}/poster",
        "GET /images/requests/{id}/backdrop",
        "GET /images/requests/{id}/logo",
        "GET /api/v1/jobs",
        "GET /api/v1/jobs/{id}",
        "GET /api/v1/jobs/{id}/logs",
        "GET /api/v1/jobs/{id}/tasks",
        "POST /api/v1/jobs/{id}/cancel",
        "POST /api/v1/jobs/{id}/pause",
        "POST /api/v1/jobs/{id}/resume",
        "POST /api/v1/jobs/{id}/promote",
        "GET /api/v1/tasks/{id}",
        "POST /api/v1/tasks/{id}/retry",
        "GET /api/v1/admin/queue",
        "GET /api/v1/admin/queue/logs/stream",
        "POST /api/v1/admin/search/reindex",
        "POST /api/v1/admin/exports/strm/rebuild",
        "POST /api/v1/libraries/{id}/scan",
        "GET /api/v1/libraries/{id}/scan",
        "POST /api/v1/libraries/{id}/metadata/refresh",
        "GET /api/v1/libraries/{id}/metadata/refresh",
        "POST /api/v1/metadata/{id}/refresh",
        "GET /api/v1/libraries/{id}/files",
        "GET /api/v1/admin/qualities",
        "PUT /api/v1/admin/qualities/{key}",
        "DELETE /api/v1/admin/qualities/{key}",
        "PUT /api/v1/admin/qualities/{key}/title",
        "GET /api/v1/admin/quality-profiles",
        "POST /api/v1/admin/quality-profiles",
        "GET /api/v1/admin/quality-profiles/{id}",
        "PUT /api/v1/admin/quality-profiles/{id}",
        "DELETE /api/v1/admin/quality-profiles/{id}",
        "GET /api/v1/admin/quality-profiles/{id}/usage",
        "GET /api/v1/admin/acquisition-defaults",
        "PUT /api/v1/admin/acquisition-defaults",
        "GET /api/v1/admin/custom-formats",
        "POST /api/v1/admin/custom-formats",
        "GET /api/v1/admin/custom-formats/{id}",
        "PUT /api/v1/admin/custom-formats/{id}",
        "DELETE /api/v1/admin/custom-formats/{id}",
        "GET /api/v1/admin/indexers",
        "POST /api/v1/admin/indexers",
        "GET /api/v1/admin/indexers/{id}",
        "PUT /api/v1/admin/indexers/{id}",
        "DELETE /api/v1/admin/indexers/{id}",
        "POST /api/v1/admin/indexers/{id}/resume",
        "POST /api/v1/admin/indexer-tests",
        "GET /api/v1/admin/download-clients",
        "POST /api/v1/admin/download-clients",
        "GET /api/v1/admin/download-clients/{id}",
        "PUT /api/v1/admin/download-clients/{id}",
        "DELETE /api/v1/admin/download-clients/{id}",
        "GET /api/v1/admin/download-clients/{id}/dependents",
        "GET /api/v1/admin/download-clients/{id}/items",
        "PUT /api/v1/admin/download-clients/{id}/pause",
        "DELETE /api/v1/admin/download-clients/{id}/pause",
        "GET /api/v1/admin/download-clients/{id}/live",
        "DELETE /api/v1/admin/download-clients/{id}/jobs/{job}",
        "POST /api/v1/admin/download-client-tests",
        "POST /api/v1/admin/release-searches",
        "GET /api/v1/admin/grabs",
        "POST /api/v1/admin/grabs",
        "GET /api/v1/admin/grabs/{id}",
        "DELETE /api/v1/admin/grabs/{id}",
        "POST /api/v1/admin/grabs/{id}/import",
        "POST /api/v1/admin/grabs/{id}/pause",
        "POST /api/v1/admin/grabs/{id}/resume",
        "GET /api/v1/admin/download-queue",
        "POST /api/v1/admin/held-releases/{id}/grab",
        "DELETE /api/v1/admin/held-releases/{id}",
        "GET /api/v1/admin/delay-profiles",
        "PUT /api/v1/admin/delay-profiles/{id}",
        "GET /api/v1/admin/downloaders",
        "GET /api/v1/admin/library-profiles",
        "GET /api/v1/admin/libraries/{id}/quality-profile",
        "PUT /api/v1/admin/libraries/{id}/quality-profile",
        "DELETE /api/v1/admin/libraries/{id}/quality-profile",
        "GET /api/v1/admin/blocklist",
        "DELETE /api/v1/admin/blocklist/{id}",
        "POST /api/v1/admin/blocklist/delete",
        "POST /api/v1/requests",
        "GET /api/v1/requests/options",
        "GET /api/v1/requests",
        "GET /api/v1/requests/{id}",
        "DELETE /api/v1/requests/{id}",
        "GET /api/v1/titles/{id}/acquisition",
        "POST /api/v1/admin/requests/{id}/approve",
        "POST /api/v1/admin/requests/{id}/decline",
        "POST /api/v1/admin/requests/{id}/search",
        "POST /api/v1/admin/custom-format-tests",
        "GET /api/v1/admin/rule-files/{kind}",
        "GET /api/v1/admin/rule-presets",
        "GET /api/v1/admin/rule-presets/{id}",
        "POST /api/v1/admin/rule-file-readings",
        "POST /api/v1/admin/rule-file-imports",
        "GET /api/v1/admin/logs",
        "GET /api/v1/admin/logs/status",
        "GET /api/v1/admin/logs/files",
        "GET /api/v1/admin/logs/files/{name}",
        "GET /api/v1/admin/diagnostics/report",
        "POST /api/v1/issues",
        "GET /api/v1/admin/issues",
        "GET /api/v1/admin/issues/summary",
        "GET /api/v1/admin/issues/{id}",
        "PATCH /api/v1/admin/issues/{id}",
        "DELETE /api/v1/admin/issues/{id}",
        "GET /api/v1/items/{id}/segments",
        "GET /api/v1/admin/segments/files/{id}",
        "GET /api/v1/admin/segments/files/{id}/frames",
        "PUT /api/v1/admin/segments/files/{id}/{kind}",
        "POST /api/v1/admin/segments/files/{id}/{kind}/lock",
        "DELETE /api/v1/admin/segments/files/{id}/{kind}",
        "POST /api/v1/admin/segments/files/{id}/resolve",
        "GET /api/v1/admin/segments/series/{id}",
        "GET /api/v1/admin/segments/scope",
        "PUT /api/v1/admin/segments/scope/libraries/{id}",
        "PUT /api/v1/admin/segments/scope/series/{id}",
        "POST /api/v1/admin/segments/detect",
        "GET /api/v1/admin/access-keys",
        "POST /api/v1/admin/access-keys",
        "DELETE /api/v1/admin/access-keys/{id}",
        "DELETE /api/v1/admin/series/{id}",
        "DELETE /api/v1/admin/movies/{id}",
        "GET /api/v1/admin/libraries/{id}/disabled-titles",
        "POST /api/v1/admin/libraries/{id}/disabled-titles/enable",
        "GET /api/v1/admin/series/{id}/settings",
        "PATCH /api/v1/admin/series/{id}/settings",
        "GET /api/v1/admin/movies/{id}/settings",
        "PATCH /api/v1/admin/movies/{id}/settings",
        "GET /api/v1/admin/series/{id}/monitoring",
        "POST /api/v1/admin/series/{id}/monitoring",
        "PATCH /api/v1/admin/seasons/{id}",
        "PATCH /api/v1/admin/episodes/{id}",
        "PUT /api/v1/admin/episodes/monitored",
        "GET /api/v1/admin/tags",
        "GET /api/v1/admin/series/{id}/files",
        "GET /api/v1/admin/movies/{id}/files",
        "PATCH /api/v1/admin/files/{id}",
        "POST /api/v1/admin/files/delete",
        "POST /api/v1/admin/files/{id}/health-check",
        "GET /api/v1/admin/series/{id}/history",
        "GET /api/v1/admin/movies/{id}/history",
        "POST /api/v1/admin/history/{id}/failed",
        "POST /api/v1/admin/series/{id}/search",
        "POST /api/v1/admin/movies/{id}/search",
        "POST /api/v1/admin/episodes/{id}/search",
        "POST /api/v1/admin/episodes/{id}/release-search",
        "POST /api/v1/admin/movies/{id}/release-search",
        "GET /api/v1/admin/naming",
        "PUT /api/v1/admin/naming",
        "POST /api/v1/admin/naming/test",
        "POST /api/v1/admin/libraries/{id}/rename-preview",
        "POST /api/v1/admin/libraries/{id}/rename",
        "POST /api/v1/watch-party/rooms",
        "GET /api/v1/watch-party/rooms",
        "GET /api/v1/watch-party/rooms/current",
        "GET /api/v1/watch-party/rooms/by-code/{code}",
        "GET /api/v1/watch-party/rooms/{id}/invitable",
        "GET /api/v1/watch-party/rooms/{id}/ws",
        "GET /api/v1/admin/watch-party/rooms",
        "GET /api/v1/events",
        "GET /api/v1/me/sign-in-links",
        "POST /api/v1/me/sign-in-links/{provider_id}/start",
        "DELETE /api/v1/me/sign-in-links/{id}",
        "GET /api/v1/admin/users/{id}/sign-in-links",
        "DELETE /api/v1/admin/users/{id}/sign-in-links/{link_id}",
        "GET /api/v1/admin/sign-in-providers",
        "POST /api/v1/admin/sign-in-providers",
        "GET /api/v1/admin/sign-in-providers/{id}",
        "PUT /api/v1/admin/sign-in-providers/{id}",
        "DELETE /api/v1/admin/sign-in-providers/{id}",
        "POST /api/v1/admin/sign-in-providers/{id}/test",
        "GET /api/v1/admin/sign-in-approvals",
        "POST /api/v1/admin/sign-in-approvals/{user_id}/approve",
        "DELETE /api/v1/admin/sign-in-approvals/{user_id}",
        "POST /api/v1/auth/external/{id}/start",
        "GET /auth/external/{provider}/callback",
    ]
    .iter()
    .map(|route| (*route).to_string())
    .collect();
    // Outside the spec: a release is built without them.
    #[cfg(feature = "bug-reports")]
    want.extend(
        [
            "GET /api/v1/admin/bug-reports",
            "POST /api/v1/admin/bug-reports",
            "GET /api/v1/admin/bug-reports/{id}",
            "PATCH /api/v1/admin/bug-reports/{id}",
            "DELETE /api/v1/admin/bug-reports/{id}",
            "POST /api/v1/admin/bug-reports/{id}/messages",
            "GET /api/v1/admin/bug-reports/{id}/images/{name}",
            "GET /api/v1/admin/bug-reports/drafts/{slot}",
            "PUT /api/v1/admin/bug-reports/drafts/{slot}",
            "DELETE /api/v1/admin/bug-reports/drafts/{slot}",
            "POST /api/v1/admin/bug-reports/drafts/{slot}/images",
            "GET /api/v1/admin/bug-reports/drafts/{slot}/images/{name}",
            "DELETE /api/v1/admin/bug-reports/drafts/{slot}/images/{name}",
        ]
        .map(String::from),
    );
    want.sort();
    let got = server_from_app(&env.app).await.routes();
    assert_eq!(
        got,
        want,
        "route list changed.\n got:\n{}\nwant:\n{}",
        got.join("\n  "),
        want.join("\n  ")
    );
}

/// Two routers built from one app (two listeners) count failed sign-ins
/// together: failures on one block the sign-in on the other.
#[tokio::test]
async fn routers_of_one_app_share_the_sign_in_limit() {
    let env = new_env().await;
    env.app
        .users
        .create("carol", "", "correct horse battery", false)
        .await
        .expect("create user");
    let second = server_from_app(&env.app).await.into_router();
    let login = |password: &str| {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"username": "carol", "password": password}).to_string(),
            ))
            .expect("request");
        request
            .extensions_mut()
            .insert(axum::extract::connect_info::ConnectInfo(
                "127.0.0.1:34567"
                    .parse::<std::net::SocketAddr>()
                    .expect("addr"),
            ));
        request
    };
    let mut first_status = 0;
    for _ in 0..10 {
        first_status = send_raw(&env, login("wrong password")).await.0;
    }
    assert_eq!(first_status, 401, "the first router still checks passwords");
    let response = second
        .oneshot(login("correct horse battery"))
        .await
        .expect("response");
    assert_eq!(
        response.status().as_u16(),
        429,
        "the second router must see the failures of the first"
    );
}

/// Sends `request` through the env's router and returns the status, the
/// `X-Request-Id` header and the JSON body.
async fn send_raw(env: &Env, request: Request<Body>) -> (u16, String, Value) {
    let response = env.router.clone().oneshot(request).await.expect("response");
    let status = response.status().as_u16();
    let id = response
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        id,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
    )
}

fn is_request_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The server makes its own id, sends it in the header and the error body,
/// and logs it. The client's id is logged as `client_request_id` only.
#[tokio::test]
async fn request_ids_reach_header_body_and_log() {
    let env = new_env().await;
    let request = Request::builder()
        .uri("/api/v1/libraries/nope")
        .header(header::AUTHORIZATION, format!("Bearer {}", env.token))
        .header("x-request-id", "client-abc-123")
        .body(Body::empty())
        .expect("request");
    let (status, id, body) = send_raw(&env, request).await;
    assert_eq!(status, 404, "{body}");
    assert!(is_request_id(&id), "header {id:?}");
    assert_eq!(str_at(&body, &["error", "request_id"]), id);
    assert_eq!(
        body["error"]["details"],
        json!({"resource": "library", "id": "nope"})
    );
    let logs = env.logs.captured();
    assert!(
        logs.contains(&format!("request_id={id}"))
            && logs.contains("client_request_id=client-abc-123"),
        "ids not logged:\n{logs}"
    );

    // A client id that could forge log lines is dropped.
    let request = Request::builder()
        .uri("/api/v1/libraries")
        .header(header::AUTHORIZATION, format!("Bearer {}", env.token))
        .header("x-request-id", "a b\tc")
        .body(Body::empty())
        .expect("request");
    let (status, id, _) = send_raw(&env, request).await;
    assert_eq!(status, 200);
    assert!(is_request_id(&id), "header {id:?}");
    assert!(
        !env.logs.captured().contains("a b"),
        "a raw client id was logged"
    );

    // A 401 and a 500 carry the id too, and the 500's log line names it.
    let request = Request::builder()
        .uri("/api/v1/libraries")
        .body(Body::empty())
        .expect("request");
    let (status, id, body) = send_raw(&env, request).await;
    assert_eq!(status, 401, "{body}");
    assert_eq!(str_at(&body, &["error", "request_id"]), id);

    env.app.db.close().await;
    let request = Request::builder()
        .uri("/api/v1/libraries")
        .header(header::AUTHORIZATION, format!("Bearer {}", env.token))
        .body(Body::empty())
        .expect("request");
    let (status, id, body) = send_raw(&env, request).await;
    assert_eq!(status, 500, "{body}");
    assert!(is_request_id(&id), "header {id:?}");
    assert_eq!(str_at(&body, &["error", "request_id"]), id);
    let logs = env.logs.captured();
    assert!(
        logs.lines()
            .any(|l| l.contains("api: internal error") && l.contains(&format!("request_id={id}"))),
        "the internal error does not name the request:\n{logs}"
    );
}

// --- jobs and the dashboard -------------------------------------------

impl Env {
    /// Polls `path` until its `state` is `want`.
    pub(crate) async fn wait_state(&self, path: &str, want: &str) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let (status, job, _) = self.call(Method::GET, path, None).await;
            if status == 200 && str_at(&job, &["state"]) == want {
                return job;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "GET {path}: state {:?} after 5s, want {want:?} (status {status})",
                str_at(&job, &["state"])
            );
            tokio::time::sleep(std::time::Duration::from_millis(3)).await;
        }
    }
}

// --- the job route contract -------------------------------------------

/// The documented responses of one operation, from `api/openapi.yaml`.
fn documented_statuses(spec: &serde_yaml::Value, operation: &str) -> Vec<String> {
    let (method, path) = operation.split_once(' ').expect("METHOD /path");
    let method = method.to_lowercase();
    let responses = spec["paths"][path][method.as_str()]["responses"]
        .as_mapping()
        .cloned()
        .unwrap_or_default();
    responses
        .keys()
        .filter_map(|key| key.as_str().map(str::to_string))
        .collect()
}

impl Env {
    /// One request that must answer a status the spec documents for its
    /// operation, as Go's `contractCall` checked.
    pub(crate) async fn contract_call(
        &self,
        spec: &serde_yaml::Value,
        operation: &str,
        path: &str,
        body: Option<Value>,
        want: u16,
    ) -> Value {
        // The operation's method comes from the spec key.
        let (method, _) = operation.split_once(' ').expect("METHOD /path");
        let method = match method {
            "POST" => Method::POST,
            "PATCH" => Method::PATCH,
            _ => Method::GET,
        };
        let (status, response, _) = self.call(method, path, body).await;
        let documented = documented_statuses(spec, operation);
        assert!(
            documented.iter().any(|code| code == &status.to_string()),
            "{operation}: status {status} is not documented ({documented:?}): {response}"
        );
        assert_eq!(status, want, "{operation} {path}: {response}");
        response
    }
}

// --- request options (T8) ---------------------------------------------------

/// A film guide row for requests.
pub(crate) async fn film_title(env: &Env, provider_id: &str) -> String {
    let mut title = moss_catalog::TitleMetadata {
        kind: "movie".into(),
        provider: "tmdb".into(),
        provider_id: provider_id.into(),
        title: "Asked Film".into(),
        ..moss_catalog::TitleMetadata::default()
    };
    env.app
        .store
        .upsert_title_metadata(&mut title)
        .await
        .expect("title");
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .expect("profile");
    // One profile, for requests to take by default.
    let _ = moss_acquisition::quality::Store::new(env.app.db.clone())
        .create_profile("p1", &profile, moss_platform::timestamp::Timestamp::now())
        .await;
    title.id
}

/// One test per refused folder shape, then a taken one.
#[tokio::test]
async fn bad_request_folders_are_refused() {
    let env = new_env().await;
    let (library, _) = env.new_library(&["Taken/old.mkv"]).await;
    let meta = film_title(&env, "78").await;
    let long = "x".repeat(256);
    for (case, folder) in [
        ("empty", ""),
        ("a slash", "/"),
        ("a slash inside", "a/b"),
        ("a backslash", "a\\b"),
        ("dot dot", ".."),
        ("dot", "."),
        ("a control character", "a\u{7}b"),
        ("a newline", "a\nb"),
        ("too long", long.as_str()),
    ] {
        let (status, body, _) = env
            .call(
                Method::POST,
                "/api/v1/requests",
                Some(json!({
                    "metadata_id": meta, "library_id": library,
                    "folder": folder, "search": false,
                })),
            )
            .await;
        assert_eq!(
            (status, error_code(&body)),
            (400, "invalid_request"),
            "{case}: {body}"
        );
        assert_eq!(
            str_at(&body, &["error", "details", "field"]),
            "folder",
            "{case}"
        );
    }
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/requests",
            Some(json!({
                "metadata_id": meta, "library_id": library,
                "folder": "Taken", "search": false,
            })),
        )
        .await;
    assert_eq!((status, error_code(&body)), (409, "folder_taken"), "{body}");
    assert_eq!(str_at(&body, &["error", "details", "path"]), "Taken");
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/requests",
            Some(json!({
                "metadata_id": meta, "library_id": library,
                "folder": "Asked Film (2020)", "search": false,
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["options"]["folder"], json!("Asked Film (2020)"));
}

#[tokio::test]
async fn refreshing_the_metadata_of_an_unknown_library_is_a_404() {
    let env = new_env().await;
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/libraries/no-such-library/metadata/refresh",
            None,
        )
        .await;
    assert_eq!((status, error_code(&body)), (404, "not_found"), "{body}");
}

/// Each app opens on-demand files on its own runtime, also after an earlier
/// app in the process and its runtime are gone.
#[test]
fn an_app_opens_on_demand_files_on_its_own_runtime() {
    use moss_vodengine::storage::stream::{OnDemand, OpenError, Unavailable};
    for _ in 0..2 {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        let opened = runtime.block_on(async {
            let env = new_env().await;
            let opener = Arc::clone(&env.app.opener);
            let stream = OnDemand::Usenet {
                file_id: "file-1".into(),
                layout_key: "0123456789abcdef01234567".into(),
                size: 1,
                name: "a.mkv".into(),
                job: None,
                client: None,
            };
            let opened = tokio::task::spawn_blocking(move || opener.open(&stream).map(|_| ()));
            opened.await.expect("open task")
        });
        assert_eq!(
            opened,
            Err(OpenError::Unavailable(Unavailable::ProviderRemoved))
        );
    }
}

/// "Nothing is stored" and "you are in no room" answer 404 and are normal: the
/// server's log keeps its warnings for requests that failed.
#[tokio::test]
async fn the_log_warns_of_a_failed_request_and_not_of_a_normal_404() {
    #[derive(Clone, Default)]
    struct Lines(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut env = new_env().await;
    env.use_tracing_request_log().await;
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    let guard = moss_platform::testlog::capture(subscriber);
    let viewer = env.sign_in("viewer", false).await;
    let token = Some(env.token.as_str());
    let asked = [
        (token, "/api/v1/me/preferences/appearance", 404, "DEBUG"),
        (token, "/api/v1/watch-party/rooms/current", 404, "DEBUG"),
        (token, "/api/v1/me/preferences/no-such-key", 404, "WARN"),
        (token, "/api/v1/libraries/no-such-library", 404, "WARN"),
        (Some(viewer.as_str()), "/api/v1/admin/streams", 403, "WARN"),
        (None, "/api/v1/libraries", 401, "WARN"),
    ];
    for (token, path, status, _) in asked {
        let (got, body, _) = env.call_with(token, Method::GET, path, None).await;
        assert_eq!(got, status, "{path}: {body}");
    }
    drop(guard);
    let text = String::from_utf8(lines.0.lock().expect("log").clone()).expect("utf-8");
    for (_, path, _, level) in asked {
        let line = text
            .lines()
            .find(|l| l.contains("api request") && l.contains(path))
            .unwrap_or_else(|| panic!("no line for {path} in {text}"));
        assert!(line.contains(level), "{path} is not {level}: {line}");
    }
}
