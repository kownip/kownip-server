//! The HTTP side: routes, the behaviour knobs, the key check.

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use super::catalogue::{imdb_number, words, Function, Search};
use super::{feed, MockIndexer, Protocol, TIMEOUT_HOLD};

/// The routes of `indexer`: `/newznab/api`, `/torznab/api`,
/// `/newznab/getnzb/{guid}.nzb` and `/torznab/download/{guid}.torrent`. The
/// `kownip-mocks` binary mounts them beside the other mocks.
pub fn router(indexer: MockIndexer) -> Router {
    Router::new()
        .route("/newznab/api", get(newznab_api))
        .route("/torznab/api", get(torznab_api))
        .route("/newznab/getnzb/{file}", get(nzb_file))
        .route("/torznab/download/{file}", get(torrent_file))
        .with_state(indexer)
}

/// A mock indexer served on a loopback port. Dropping it stops the server.
#[derive(Debug)]
pub struct RunningIndexer {
    indexer: MockIndexer,
    url: String,
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl RunningIndexer {
    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The port on 127.0.0.1.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The base URL moss takes for the Newznab feed (API path `/api`).
    pub fn newznab_url(&self) -> String {
        format!("{}/newznab", self.url)
    }

    /// The base URL moss takes for the Torznab feed (API path `/api`).
    pub fn torznab_url(&self) -> String {
        format!("{}/torznab", self.url)
    }
}

impl std::ops::Deref for RunningIndexer {
    type Target = MockIndexer;

    fn deref(&self) -> &MockIndexer {
        &self.indexer
    }
}

impl Drop for RunningIndexer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) async fn start(indexer: MockIndexer) -> RunningIndexer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind a local port for the mock indexer");
    let port = listener.local_addr().expect("local address").port();
    // Tests reach it only at 127.0.0.1:<port>. A request for another host
    // comes from outside the test (a tool that probes new local ports): it
    // would count and move the random source, so it gets a 404.
    let host = format!("127.0.0.1:{port}");
    let app = router(indexer.clone()).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let ours = request
                .headers()
                .get(header::HOST)
                .is_none_or(|h| h.as_bytes() == host.as_bytes());
            async move {
                if ours {
                    next.run(request).await
                } else {
                    StatusCode::NOT_FOUND.into_response()
                }
            }
        },
    ));
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    RunningIndexer {
        indexer,
        url: format!("http://127.0.0.1:{port}"),
        port,
        task,
    }
}

/// What the knobs decided for one request, rolled before it is answered.
struct Plan {
    wait: Duration,
    timeout: bool,
    server_error: Option<StatusCode>,
    malformed: Option<u64>,
}

impl MockIndexer {
    /// Rolls the knobs for one request and counts it. `function` is the
    /// API's `t` (`None` for a file).
    fn plan(&self, function: Option<&str>) -> Plan {
        let mut state = self.state();
        match function {
            Some(t) => *state.counters.requests.entry(t.to_string()).or_default() += 1,
            None => state.counters.downloads += 1,
        }
        let b = state.behaviour.clone();
        let rng = &mut state.rng;
        let jitter = if b.jitter_ms > 0 {
            rng.range(0, b.jitter_ms)
        } else {
            0
        };
        let timeout = b.timeout_share > 0.0 && rng.chance(b.timeout_share);
        let server_error =
            (b.server_error_share > 0.0 && rng.chance(b.server_error_share)).then(|| {
                *rng.pick(&[
                    StatusCode::INTERNAL_SERVER_ERROR,
                    StatusCode::BAD_GATEWAY,
                    StatusCode::SERVICE_UNAVAILABLE,
                ])
                .expect("three codes")
            });
        let malformed =
            (function.is_some() && b.malformed_share > 0.0 && rng.chance(b.malformed_share))
                .then(|| rng.range(0, 2));
        if timeout {
            state.counters.timeouts += 1;
        }
        Plan {
            wait: Duration::from_millis(b.latency_ms + jitter),
            timeout,
            server_error,
            malformed,
        }
    }

    /// Waits as planned; the 5xx answer when the plan has one.
    async fn delay(&self, plan: &Plan) -> Option<Response> {
        if !plan.wait.is_zero() {
            tokio::time::sleep(plan.wait).await;
        }
        if plan.timeout {
            tokio::time::sleep(TIMEOUT_HOLD).await;
        }
        let status = plan.server_error?;
        self.state().counters.server_errors += 1;
        Some(
            (
                status,
                [(header::CONTENT_TYPE, "text/html")],
                format!("<html><body><h1>{status}</h1></body></html>\n"),
            )
                .into_response(),
        )
    }

    /// The key check: `None` when `params` carry the right key.
    fn refuse_key(&self, params: &HashMap<String, String>) -> Option<Response> {
        let refusal = match params.get("apikey").map(String::as_str) {
            None | Some("") => feed::error(200, "Missing parameter (apikey)"),
            Some(key) if key == self.api_key() => return None,
            Some(_) => feed::error(100, "Incorrect user credentials"),
        };
        self.state().counters.auth_errors += 1;
        Some(xml(refusal))
    }

    /// The limit answer when this API request passes a limit.
    fn limited(&self) -> Option<Response> {
        let now = tokio::time::Instant::now();
        let mut state = self.state();
        let b = state.behaviour.clone();
        if let Some(limit) = b.rate_limit {
            if let Some(left) = state.rate_window.hit(limit, now) {
                state.counters.rate_limited += 1;
                // Whole seconds, rounded up, at least one.
                let seconds = left.as_millis().div_ceil(1000).max(1);
                return Some(
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        [(header::RETRY_AFTER, seconds.to_string())],
                        "Too many requests\n",
                    )
                        .into_response(),
                );
            }
        }
        if let Some(limit) = b.request_limit {
            if state.request_window.hit(limit, now).is_some() {
                state.counters.request_limited += 1;
                return Some(xml(feed::error(500, "Request limit reached")));
            }
        }
        None
    }

    async fn api(
        &self,
        protocol: Protocol,
        params: HashMap<String, String>,
        headers: &HeaderMap,
    ) -> Response {
        let function = params.get("t").map(|t| t.trim().to_ascii_lowercase());
        let plan = self.plan(Some(function.as_deref().unwrap_or("")));
        if let Some(response) = self.delay(&plan).await {
            return response;
        }
        let Some(function) = function.filter(|t| !t.is_empty()) else {
            return xml(feed::error(200, "Missing parameter (t)"));
        };
        let search = match function.as_str() {
            // Caps need no key (Newznab spec, Torznab usually).
            "caps" => None,
            "search" => Some(Function::Search),
            "movie" => Some(Function::Movie),
            "tvsearch" => Some(Function::TvSearch),
            _ => return xml(feed::error(202, "No such function")),
        };
        if search.is_some() {
            if let Some(refusal) = self.refuse_key(&params) {
                return refusal;
            }
        }
        if let Some(limited) = self.limited() {
            return limited;
        }
        let base = base_url(headers, protocol);
        let behaviour = self.behaviour();
        let page = behaviour.page();
        let good = match search {
            None => feed::caps(protocol, &base, page),
            Some(function) => match self.results(protocol, function, &params, &base, page) {
                Ok(text) => text,
                Err(refusal) => return xml(refusal),
            },
        };
        match plan.malformed {
            Some(kind) => {
                self.state().counters.malformed += 1;
                xml(feed::malformed(&good, kind))
            }
            None => xml(good),
        }
    }

    /// One page of a search, or the error for a bad parameter.
    fn results(
        &self,
        protocol: Protocol,
        function: Function,
        params: &HashMap<String, String>,
        base: &str,
        page: u32,
    ) -> Result<String, String> {
        let number = |name: &str| -> Result<Option<u64>, String> {
            match params.get(name).map(|v| v.trim()).filter(|v| !v.is_empty()) {
                None => Ok(None),
                Some(v) => v
                    .parse()
                    .map(Some)
                    .map_err(|_| feed::error(201, &format!("Incorrect parameter ({name})"))),
            }
        };
        let id = |name: &str| -> Result<Option<u32>, String> {
            Ok(number(name)?.and_then(|n| u32::try_from(n).ok()))
        };
        // `S01` and `E02` are read as 1 and 2, as Sonarr may send them.
        let numbered = |name: &str| -> Result<Option<u32>, String> {
            match params.get(name).map(|v| v.trim()).filter(|v| !v.is_empty()) {
                None => Ok(None),
                Some(v) => v
                    .trim_start_matches(['S', 's', 'E', 'e'])
                    .parse()
                    .map(Some)
                    .map_err(|_| feed::error(201, &format!("Incorrect parameter ({name})"))),
            }
        };
        let mut categories = Vec::new();
        for c in params
            .get("cat")
            .map(String::as_str)
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            let c = c
                .parse()
                .map_err(|_| feed::error(201, "Incorrect parameter (cat)"))?;
            categories.push(c);
        }
        let search = Search {
            function: Some(function),
            words: params.get("q").map(|q| words(q)).unwrap_or_default(),
            imdb: params
                .get("imdbid")
                .filter(|v| !v.trim().is_empty())
                .map(|v| {
                    imdb_number(v).ok_or_else(|| feed::error(201, "Incorrect parameter (imdbid)"))
                })
                .transpose()?,
            tmdb: id("tmdbid")?,
            tvdb: id("tvdbid")?,
            season: numbered("season")?,
            episode: numbered("ep")?,
            categories,
        };
        let offset = number("offset")?.unwrap_or(0) as usize;
        let limit = match number("limit")? {
            Some(0) | None => page,
            Some(n) => u32::try_from(n).unwrap_or(u32::MAX).min(page),
        } as usize;
        let found = if self.behaviour().empty {
            Vec::new()
        } else {
            self.inner.catalogue.search(&search)
        };
        let items: Vec<_> = found.iter().skip(offset).take(limit).copied().collect();
        let extended = protocol == Protocol::Torznab
            || params.get("extended").is_some_and(|v| v.trim() == "1");
        let page = feed::Page {
            protocol,
            base,
            api_key: self.api_key(),
            offset,
            total: found.len(),
            extended,
        };
        Ok(feed::results(&page, &items, self.titles()))
    }

    async fn file(
        &self,
        protocol: Protocol,
        file: &str,
        params: HashMap<String, String>,
        headers: &HeaderMap,
    ) -> Response {
        let plan = self.plan(None);
        if let Some(response) = self.delay(&plan).await {
            return response;
        }
        if let Some(refusal) = self.refuse_key(&params) {
            return refusal;
        }
        let suffix = match protocol {
            Protocol::Newznab => ".nzb",
            Protocol::Torznab => ".torrent",
        };
        let Some(release) = file
            .strip_suffix(suffix)
            .and_then(|guid| self.release(guid))
        else {
            return xml(feed::error(300, "No such item"));
        };
        let disposition = |ext: &str| {
            HeaderValue::from_str(&format!("attachment; filename=\"{}.{ext}\"", release.name))
                .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
        };
        match protocol {
            Protocol::Newznab => (
                [
                    (
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-nzb"),
                    ),
                    (header::CONTENT_DISPOSITION, disposition("nzb")),
                ],
                feed::nzb(release),
            )
                .into_response(),
            Protocol::Torznab => (
                [
                    (
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-bittorrent"),
                    ),
                    (header::CONTENT_DISPOSITION, disposition("torrent")),
                ],
                feed::torrent(&base_url(headers, protocol), release),
            )
                .into_response(),
        }
    }
}

/// `http://<host>/<protocol>`: the links point back where the client
/// reached the mock.
fn base_url(headers: &HeaderMap, protocol: Protocol) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("127.0.0.1");
    format!("http://{host}/{}", protocol.path())
}

fn xml(text: String) -> Response {
    (
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        text,
    )
        .into_response()
}

async fn newznab_api(
    State(indexer): State<MockIndexer>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    indexer.api(Protocol::Newznab, params, &headers).await
}

async fn torznab_api(
    State(indexer): State<MockIndexer>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    indexer.api(Protocol::Torznab, params, &headers).await
}

async fn nzb_file(
    State(indexer): State<MockIndexer>,
    Path(file): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    indexer
        .file(Protocol::Newznab, &file, params, &headers)
        .await
}

async fn torrent_file(
    State(indexer): State<MockIndexer>,
    Path(file): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    indexer
        .file(Protocol::Torznab, &file, params, &headers)
        .await
}
