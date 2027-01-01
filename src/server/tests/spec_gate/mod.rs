//! The contract gate: requests through the real router, each answer checked
//! against `api/openapi.yaml` by [`crate::server::spec_check`].
//!
//! One file per part of the API, with one or more areas. An area builds an app
//! with made-up data ([`world::World`] for most), sends its requests with
//! [`Gate::send`] and returns the [`Report`] of what it sent. An area runs once
//! per test process: its own test fails with every problem it found, and
//! [`every_operation_is_covered`] adds the reports of all areas up and fails
//! when an operation of the spec got no checked success answer, a documented
//! error was never seen, or a list was empty in every answer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use axum::body::Body;
use http::{header, HeaderMap, Method, Request};
use http_body_util::BodyExt as _;
use serde_json::Value;
use tower::ServiceExt as _;

use crate::app::Deps;
use crate::server::app_tests::{new_env_from, Env};
use crate::server::spec_check::Spec;

mod access;
mod accounts;
mod acquisition;
mod device_signin;
mod discover;
mod events;
mod exports;
mod external;
mod images;
mod insights;
mod jobs;
mod libraries;
mod logs;
mod market;
mod me;
mod oidc;
mod playback;
mod quality;
mod requests;
mod segments;
mod service;
mod settings;
mod title_admin;
mod titles;
mod watch_party;
mod world;

/// What an area sent.
pub(super) struct Report {
    /// The statuses that were checked, per operation.
    seen: BTreeMap<String, BTreeSet<u16>>,
    /// The lists of the spec in the answers: whether one had an item.
    lists: BTreeMap<String, bool>,
    problems: Vec<String>,
}

struct Area {
    name: &'static str,
    run: fn() -> Report,
    report: OnceLock<Report>,
}

impl Area {
    fn report(&self) -> &Report {
        self.report.get_or_init(self.run)
    }
}

macro_rules! areas {
    ($($name:ident: $run:path,)*) => {
        static AREAS: [Area; [$(stringify!($name)),*].len()] = [$(Area {
            name: stringify!($name),
            run: || block_on($run()),
            report: OnceLock::new(),
        },)*];

        $(#[test]
        fn $name() {
            let area = AREAS.iter().find(|a| a.name == stringify!($name)).expect("area");
            let problems = &area.report().problems;
            assert!(
                problems.is_empty(),
                "{} problem(s) against the spec:\n  {}",
                problems.len(),
                problems.join("\n  ")
            );
        })*
    };
}

areas! {
    access: access::every_route,
    catalog: titles::run,
    detection_off: segments::detection_off,
    device_sign_in: device_signin::run,
    device_sign_in_address: device_signin::verification_url,
    download_clients: acquisition::download_clients,
    discover: discover::run,
    event_stream: events::run,
    exports: exports::run,
    first_setup: accounts::first_setup,
    outside_sign_in: external::run,
    grabs: acquisition::grabs,
    images: images::run,
    insights: insights::run,
    indexers: acquisition::indexers,
    jobs_and_queue: jobs::run,
    library_administration: libraries::run,
    logs_and_issues: logs::run,
    own_settings: me::run,
    passkeys: accounts::passkeys,
    passkeys_off: accounts::passkeys_off,
    playback_and_progress: playback::run,
    quality_profiles: quality::run,
    requests: requests::run,
    segments: segments::run,
    server_administration: settings::run,
    server_restart: settings::restart,
    service_routes: service::run,
    real_engine: playback::real_engine,
    sign_in: accounts::sign_in,
    sign_in_to_apps: oidc::run,
    sign_in_to_apps_off: oidc::provider_off,
    title_monitoring_and_files: title_admin::monitoring_and_files,
    title_moves_and_removal: title_admin::moves_and_removal,
    title_searches: title_admin::searches,
    usenet_for_other_apps: exports::usenet,
    users_and_roles: accounts::users_and_roles,
    watch_party: watch_party::run,
}

fn block_on(area: impl std::future::Future<Output = Report>) -> Report {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(area)
}

/// Lists that are empty in every answer, with the reason.
const EMPTY: &[(&str, &str)] = &[
    (
        "/components/schemas/TorrentSnapshot/properties/torrents",
        "a torrent in the gate would start the engine with DHT on; engine_torrent_tests checks the engine",
    ),
    (
        "/components/schemas/UsenetSnapshot/properties/streams",
        "a stream needs a stored post list and a provider; engine_usenet_tests checks one",
    ),
    (
        "/components/schemas/MetadataResult/properties/errors",
        "a refresh that fails waits for the provider for minutes; job_result_spec_tests checks one",
    ),
    (
        "/components/schemas/RequestOptions/properties/defaults/properties/tags",
        "a request adds no tags by default",
    ),
    (
        "/components/schemas/DelayProfile/properties/tags",
        "the one delay profile is for every title, so it has no tags",
    ),
    (
        "/components/schemas/ServerInfo/properties/attributions",
        "only IntroDB has one, and an app with IntroDB on asks its public server",
    ),
];

#[test]
fn every_operation_is_covered() {
    std::thread::scope(|scope| {
        for area in &AREAS {
            scope.spawn(|| area.report());
        }
    });
    let mut seen: BTreeMap<&str, BTreeSet<u16>> = BTreeMap::new();
    for (op, statuses) in AREAS.iter().flat_map(|area| &area.report().seen) {
        seen.entry(op).or_default().extend(statuses);
    }
    let mut gaps = Vec::new();
    for (method, template) in Spec::embedded().operations() {
        let op = format!("{method} {template}");
        let got = seen.get(op.as_str()).cloned().unwrap_or_default();
        if !got.iter().any(|status| *status < 400) {
            gaps.push(format!("{op}: no request got a success answer"));
        }
        for status in Spec::embedded().statuses(&method, template) {
            if matches!(status, 400 | 401 | 403 | 404 | 409) && !got.contains(&status) {
                gaps.push(format!("{op}: the documented {status} was never seen"));
            }
        }
    }
    let mut lists: BTreeMap<&str, bool> = BTreeMap::new();
    for (list, filled) in AREAS.iter().flat_map(|area| &area.report().lists) {
        *lists.entry(list).or_default() |= filled;
    }
    for (list, filled) in lists {
        match EMPTY.iter().any(|(empty, _)| *empty == list) {
            false if !filled => gaps.push(format!("{list}: the list was empty in every answer")),
            true if filled => gaps.push(format!("{list}: remove it from EMPTY")),
            _ => {}
        }
    }
    assert!(
        gaps.is_empty(),
        "{} gap(s):\n  {}",
        gaps.len(),
        gaps.join("\n  ")
    );
}

/// What a client encodes in a path: all but the unreserved characters.
const ENCODED: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// An id that no row has.
const UNKNOWN: &str = "00000000000000000000000000000000";

#[derive(Clone)]
pub(super) enum Payload {
    None,
    Json(Value),
    Form(String),
    /// A file, with no media type.
    File(Vec<u8>),
    /// Text that is not JSON.
    Broken,
}

#[derive(Clone)]
pub(super) enum Who {
    Admin,
    Viewer,
    Anon,
    Token(String),
}

/// One request: the spec's path template with its parameters filled in.
#[derive(Clone)]
pub(super) struct Req {
    method: Method,
    template: &'static str,
    params: Vec<(&'static str, String)>,
    query: String,
    payload: Payload,
    who: Who,
    headers: Vec<(String, String)>,
    /// The client address.
    from: std::net::IpAddr,
    /// The method on the wire, where the spec has one operation for several.
    wire: Method,
}

fn req(method: Method, template: &'static str) -> Req {
    Req {
        wire: method.clone(),
        method,
        template,
        params: Vec::new(),
        query: String::new(),
        payload: Payload::None,
        who: Who::Admin,
        headers: Vec::new(),
        from: [127, 0, 0, 1].into(),
    }
}

pub(super) fn get(template: &'static str) -> Req {
    req(Method::GET, template)
}
pub(super) fn post(template: &'static str) -> Req {
    req(Method::POST, template)
}
pub(super) fn put(template: &'static str) -> Req {
    req(Method::PUT, template)
}
pub(super) fn patch(template: &'static str) -> Req {
    req(Method::PATCH, template)
}
pub(super) fn delete(template: &'static str) -> Req {
    req(Method::DELETE, template)
}

impl Req {
    /// The value of the path parameter `name`.
    pub(super) fn p(mut self, name: &'static str, value: impl AsRef<str>) -> Req {
        self.params.push((name, value.as_ref().to_string()));
        self
    }
    /// The query string, without the `?`.
    pub(super) fn q(mut self, query: &str) -> Req {
        self.query = query.to_string();
        self
    }
    pub(super) fn json(mut self, body: Value) -> Req {
        self.payload = Payload::Json(body);
        self
    }
    pub(super) fn form(mut self, pairs: &[(&str, &str)]) -> Req {
        let mut encoded = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in pairs {
            encoded.append_pair(key, value);
        }
        self.payload = Payload::Form(encoded.finish());
        self
    }
    pub(super) fn file(mut self, bytes: &[u8]) -> Req {
        self.payload = Payload::File(bytes.to_vec());
        self
    }
    pub(super) fn token(mut self, token: &str) -> Req {
        self.who = Who::Token(token.to_string());
        self
    }
    /// The plain user (not an administrator).
    pub(super) fn viewer(mut self) -> Req {
        self.who = Who::Viewer;
        self
    }
    /// A client on another computer.
    pub(super) fn remote(mut self) -> Req {
        self.from = [203, 0, 113, 7].into();
        self
    }
    pub(super) fn anon(mut self) -> Req {
        self.who = Who::Anon;
        self
    }
    pub(super) fn header(mut self, name: &str, value: &str) -> Req {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Sends a method that OpenAPI has no operation for.
    pub(super) fn wire(mut self, method: &str) -> Req {
        self.wire = Method::from_bytes(method.as_bytes()).expect("method");
        self
    }

    fn op(&self) -> String {
        format!("{} {}", self.method, self.template)
    }

    fn path(&self) -> String {
        let mut path = self.template.to_string();
        for (name, value) in &self.params {
            let encoded = if *name == "path" {
                value
                    .split('/')
                    .map(|part| percent_encoding::utf8_percent_encode(part, ENCODED).to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            } else {
                percent_encoding::utf8_percent_encode(value, ENCODED).to_string()
            };
            path = path.replace(&format!("{{{name}}}"), &encoded);
        }
        assert!(!path.contains('{'), "unfilled parameter in {path}");
        if self.query.is_empty() {
            path
        } else {
            format!("{path}?{}", self.query)
        }
    }
}

/// An answer.
pub(super) struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
    pub json: Value,
}

impl Answer {
    /// A string field of the JSON body, which must be there.
    pub(super) fn s(&self, field: &str) -> String {
        let value = self.json[field].as_str();
        value
            .unwrap_or_else(|| panic!("no {field} in a {} answer: {}", self.status, self.json))
            .to_string()
    }
    pub(super) fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string()
    }
}

/// The app, its router, and what was sent.
pub(super) struct Gate {
    pub env: Env,
    viewer: String,
    spec: &'static Spec,
    seen: Mutex<BTreeMap<String, BTreeSet<u16>>>,
    lists: Mutex<BTreeMap<String, bool>>,
    problems: Mutex<Vec<String>>,
}

impl Gate {
    pub(super) async fn new() -> Gate {
        Gate::with(Deps::default(), |_| {}).await
    }

    pub(super) async fn with(deps: Deps, mutate: impl FnOnce(&mut moss_config::Config)) -> Gate {
        let engine = deps.engine.unwrap_or_else(crate::app::tests::fake_engine);
        let deps = Deps {
            engine: Some(engine),
            ..deps
        };
        Gate::over(new_env_from(deps, mutate).await).await
    }

    pub(super) async fn over(mut env: Env) -> Gate {
        let viewer = env.sign_in("viewer", false).await;
        Gate {
            env,
            viewer,
            spec: Spec::embedded(),
            seen: Mutex::default(),
            lists: Mutex::default(),
            problems: Mutex::default(),
        }
    }

    /// A token of a new admin whose sign-in is long past: the actions that
    /// need a recent sign-in answer it 403 `recent_sign_in_required`.
    pub(super) async fn stale_admin(&self, username: &str) -> String {
        let token = crate::server::app_tests::sign_in(&self.env, username, true).await;
        let id = self.env.user_id(username).await;
        let db = &self.env.app.db;
        db.query("UPDATE auth_sessions SET signed_in_at = 0 WHERE user_id = ?")
            .bind(id)
            .execute(db)
            .await
            .expect("old sign-in");
        token
    }

    pub(super) fn report(self) -> Report {
        Report {
            seen: self.seen.into_inner().expect("seen"),
            lists: self.lists.into_inner().expect("lists"),
            problems: self.problems.into_inner().expect("problems"),
        }
    }

    fn request(&self, req: &Req) -> Request<Body> {
        let mut builder = Request::builder().method(req.wire.clone()).uri(req.path());
        let token = match &req.who {
            Who::Admin => Some(&self.env.token),
            Who::Viewer => Some(&self.viewer),
            Who::Anon => None,
            Who::Token(token) => Some(token),
        };
        if let Some(token) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (name, value) in &req.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let body = match &req.payload {
            Payload::None => Body::empty(),
            Payload::Json(value) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(value.to_string())
            }
            Payload::Broken => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from("{")
            }
            Payload::File(bytes) => Body::from(bytes.clone()),
            Payload::Form(text) => {
                builder = builder.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
                Body::from(text.clone())
            }
        };
        let mut request = builder.body(body).expect("request");
        request
            .extensions_mut()
            .insert(axum::extract::connect_info::ConnectInfo(
                std::net::SocketAddr::from((req.from, 34567)),
            ));
        request
    }

    /// Sends `req`, expects `status`, and checks the answer against the spec.
    /// Before the first request of an operation that has to succeed, each of
    /// its ids is replaced by an unknown one, which must be a 404 (`status`
    /// when the spec documents no 404, as for an idempotent delete), and its
    /// JSON body by text that is no JSON, which must be a 400.
    pub(super) async fn send(&self, req: Req, status: u16) -> Answer {
        let answered = self
            .seen
            .lock()
            .expect("seen")
            .get(&req.op())
            .is_some_and(|seen| seen.iter().any(|status| *status < 400));
        if status < 400 && !answered {
            let documented = self.spec.statuses(req.method.as_str(), req.template);
            let want = if documented.contains(&404) {
                404
            } else {
                status
            };
            for i in 0..req.params.len() {
                if req.params[i].0.ends_with("id") {
                    let mut unknown = req.clone();
                    unknown.params[i].1 = UNKNOWN.to_string();
                    self.exec(&unknown, want).await;
                }
            }
            if matches!(req.payload, Payload::Json(_)) {
                let mut broken = req.clone();
                broken.payload = Payload::Broken;
                self.exec(&broken, 400).await;
            }
        }
        if let (true, Payload::Json(body)) = (status < 400, &req.payload) {
            let found = self
                .spec
                .check_request(req.method.as_str(), req.template, body);
            self.note(&format!("the body of {}", req.op()), found);
        }
        self.exec(&req, status).await
    }

    async fn exec(&self, req: &Req, status: u16) -> Answer {
        let response = self
            .env
            .router()
            .oneshot(self.request(req))
            .await
            .expect("response");
        let (head, body) = response.into_parts();
        let bytes = body.collect().await.expect("body").to_bytes().to_vec();
        let answer = Answer {
            status: head.status.as_u16(),
            headers: head.headers,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            bytes,
        };
        self.record(req, &answer, status);
        answer
    }

    /// [`send`](Self::send) for an answer that does not end (an event stream):
    /// reads the first chunk of the body and drops the rest.
    pub(super) async fn send_stream(&self, req: Req, status: u16) -> Answer {
        let response = self
            .env
            .router()
            .oneshot(self.request(&req))
            .await
            .expect("response");
        let (head, mut body) = response.into_parts();
        let first = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame())
            .await
            .expect("no event in 5 s")
            .and_then(Result::ok)
            .and_then(|frame| frame.into_data().ok())
            .unwrap_or_default();
        let answer = Answer {
            status: head.status.as_u16(),
            headers: head.headers,
            bytes: first.to_vec(),
            json: Value::Null,
        };
        self.record(&req, &answer, status);
        answer
    }

    /// Checks and counts an answer. [`send`](Self::send) calls it; a WebSocket
    /// handshake needs a real listener and calls it itself.
    pub(super) fn record(&self, req: &Req, answer: &Answer, want: u16) {
        let what = format!("{} {} -> {}", req.wire, req.path(), answer.status);
        if answer.status == 500 {
            let id = answer.json["error"]["request_id"].as_str().unwrap_or("?");
            let log = self.env.logs.captured();
            let lines: Vec<&str> = log.lines().filter(|line| line.contains(id)).collect();
            panic!("{what}: {}", lines.join("\n"));
        }
        if answer.status != want {
            let body = String::from_utf8_lossy(&answer.bytes);
            self.problem(format!("{what}: expected status {want}: {body}"));
        }
        let found = self.spec.check(
            req.method.as_str(),
            req.template,
            answer.status,
            &answer.headers,
            &answer.bytes,
        );
        self.note(&what, found);
        let (method, status) = (req.method.as_str(), answer.status);
        let found = self.spec.lists(method, req.template, status, &answer.json);
        let mut lists = self.lists.lock().expect("lists");
        for (list, filled) in found {
            *lists.entry(list).or_default() |= filled;
        }
        let mut seen = self.seen.lock().expect("seen");
        seen.entry(req.op()).or_default().insert(answer.status);
    }

    /// Checks a JSON message against a schema of the spec.
    pub(super) fn check_schema(&self, what: &str, schema: &str, value: &Value) {
        self.note(
            &format!("{what} ({schema})"),
            self.spec.check_schema(schema, value),
        );
    }

    fn note(&self, what: &str, found: Vec<crate::server::spec_check::Problem>) {
        for problem in found {
            self.problem(format!("{what}: {problem}"));
        }
    }

    fn problem(&self, text: String) {
        self.problems.lock().expect("problems").push(text);
    }
}
