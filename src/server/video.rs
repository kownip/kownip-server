//! The `/video/` mount: vod's media handler behind the signed-link check.
//! Port of the `/video/` wiring in `internal/server/server.go` and the session
//! tracker in `internal/server/sessions.go`.
//!
//! Go mounted `http.StripPrefix("/video", signer.Middleware(trackSessions(reg,
//! counter.Wrap(engine.Handler()))))`. The Rust port does the same in one
//! handler: verify the token, credit the session, count the media bytes, then
//! hand the request to vod through [`moss_vodengine::Engine::serve`], which
//! runs off the async runtime (handoff O4).
//!
//! A signed path whose protocol segment is `download` is an original-file
//! download ([`moss_files::download`]), and one whose segment is `file` is a
//! direct play: the same token check, then the file's bytes instead of vod
//! (an attachment for a download, inline for a player). Only a link made for
//! a download fetches the original as a download; a link made to play the
//! file does not.
//!
//! A signed link is valid for hours, and the user's rights can end sooner.
//! So the mount asks its [`Gate`] whether the user of the link may still
//! have the file: the user is enabled and sees the file's library (or
//! watches it through a Watch Party room pass). The answer is kept for
//! [`GATE_TTL_MS`], so a disabled user and a removed library stop within
//! that time.
//!
//! A player can also end the link of its session itself, when somebody else
//! may have read it ([`Registry::end_link`]).

mod saves;

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::response::Response;
use futures_util::future::BoxFuture;
use futures_util::StreamExt as _;
use http::{header, HeaderName, HeaderValue, StatusCode};
use tokio::sync::mpsc;

use moss_accounts::users;
use moss_files::download::{self, Downloads};
use moss_files::saves::turns::Turns;
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;
use moss_playback::mediabytes::{self, Counter};
use moss_playback::sessions::Registry;
use moss_playback::signedlink::{Reject, Signer};
use moss_vodengine::{Headers, VodRequest, VodResponse};

pub use saves::SaveLinks;

/// How long the [`Gate`] keeps an answer, in milliseconds. A player asks for
/// a segment every few seconds; this bounds the database reads to one check
/// per link in this time.
pub const GATE_TTL_MS: i64 = 15_000;
/// Past this many kept answers, the old ones are dropped first.
const GATE_PRUNE_AT: usize = 4096;

/// Decides whether the user of a signed link may still have its file.
pub struct Gate {
    users: Arc<users::Service>,
    store: Arc<moss_catalog::Store>,
    access: Arc<dyn identity::Access>,
    /// Per link (session id, or download claim and file): when it was
    /// checked and the answer.
    answers: Mutex<HashMap<String, (Timestamp, bool)>>,
}

impl Gate {
    /// A gate over the accounts, the catalog and the library grants.
    pub fn new(
        users: Arc<users::Service>,
        store: Arc<moss_catalog::Store>,
        access: Arc<dyn identity::Access>,
    ) -> Gate {
        Gate {
            users,
            store,
            access,
            answers: Mutex::new(HashMap::new()),
        }
    }

    fn answers(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Timestamp, bool)>> {
        self.answers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `user_id` may have `file_id` at `now`. `via_pass` is a
    /// Watch Party room pass: it covers the file without the library. `key` names
    /// the link, for the kept answer.
    ///
    /// When the check itself fails (the database is busy), the last answer
    /// stands, and a link never checked is let through: the start that made
    /// it has just checked the same thing. The failure is logged.
    pub(super) async fn allows(
        &self,
        key: &str,
        user_id: &str,
        file_id: &str,
        via_pass: bool,
        now: Timestamp,
    ) -> bool {
        let last = self.answers().get(key).copied();
        if let Some((at, answer)) = last {
            if now.since_ms(at) < GATE_TTL_MS {
                return answer;
            }
        }
        let answer = match self.check(user_id, file_id, via_pass).await {
            Ok(answer) => answer,
            Err(error) => {
                tracing::warn!(%error, user_id, file_id, "video: access check failed");
                return last.is_none_or(|(_, answer)| answer);
            }
        };
        let mut answers = self.answers();
        if answers.len() > GATE_PRUNE_AT {
            answers.retain(|_, (at, _)| now.since_ms(*at) < GATE_TTL_MS);
        }
        answers.insert(key.to_string(), (now, answer));
        answer
    }

    async fn check(&self, user_id: &str, file_id: &str, via_pass: bool) -> Result<bool, String> {
        let user = match self.users.by_id(user_id).await {
            Ok(user) => user,
            Err(users::Error::NotFound) => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        if user.disabled {
            return Ok(false);
        }
        if user.is_admin || via_pass {
            return Ok(true);
        }
        let file = match self.store.get_video_file(file_id).await {
            Ok(file) => file,
            Err(moss_catalog::Error::NotFound) => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        let viewer = identity::User {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            is_admin: false,
        };
        identity::can_see(Some(&viewer), Some(self.access.as_ref()), &file.library_id)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Serve `/video/` requests: verify, track, then let vod answer.
pub struct VideoMount {
    signer: Arc<Signer>,
    engine: Arc<dyn moss_vodengine::Engine>,
    counter: Arc<Counter>,
    sessions: Option<Arc<Registry>>,
    /// Serves `/video/<token>/download/...` and `/video/<token>/file/...`;
    /// `None` leaves those paths to vod.
    downloads: Option<Arc<Downloads>>,
    /// Checks the link's user on every request; `None` checks nothing.
    gate: Option<Arc<Gate>>,
    /// Serves the links of saved titles; `None` knows none.
    saves: Option<SaveLinks>,
    /// Notes a player's requests, so that saves make room.
    turns: Arc<Turns>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl VideoMount {
    /// Builds the mount. `sessions` may be `None`, which credits nothing.
    pub fn new(
        signer: Arc<Signer>,
        engine: Arc<dyn moss_vodengine::Engine>,
        counter: Arc<Counter>,
        sessions: Option<Arc<Registry>>,
    ) -> VideoMount {
        VideoMount {
            signer,
            engine,
            counter,
            sessions,
            downloads: None,
            gate: None,
            saves: None,
            turns: Arc::default(),
            now: Arc::new(Timestamp::now),
        }
    }

    /// Serves original-file downloads: a signed path whose protocol segment
    /// is `download` goes to `downloads` instead of vod.
    pub fn with_downloads(mut self, downloads: Arc<Downloads>) -> VideoMount {
        self.downloads = Some(downloads);
        self
    }

    /// Checks with `gate` that the user of each link may still have its
    /// file.
    pub fn with_gate(mut self, gate: Arc<Gate>) -> VideoMount {
        self.gate = Some(gate);
        self
    }

    /// Serves the links of saved titles.
    pub fn with_saves(mut self, saves: SaveLinks) -> VideoMount {
        self.turns = Arc::clone(saves.saves.turns());
        self.saves = Some(saves);
        self
    }

    /// Overrides the time source, so a test can pin a link's validity.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> VideoMount {
        self.now = now;
        self
    }

    /// Registers the mount on `mux`. Go registers it without the session gate:
    /// the signed link is `/video/`'s authority.
    pub fn routes(self: &Arc<Self>, mux: &mut moss_platform::api::Mux) {
        let mount = Arc::clone(self);
        mux.handle("/video/", move |request: Request| {
            let mount = Arc::clone(&mount);
            async move { mount.handle(request).await }
        });
    }

    /// Serves one `/video/` request.
    async fn handle(&self, request: Request) -> Response {
        let now = (self.now)();
        let escaped = request.uri().path().to_string();
        // Go strips "/video" before the signer sees the path.
        let rest = escaped
            .strip_prefix("/video")
            .unwrap_or(&escaped)
            .to_string();
        let authorized = match self.signer.authorize(&rest, now) {
            Ok(authorized) => authorized,
            // The links of saves have a key of their own.
            Err(reject) => match self.save_link(&rest, now) {
                None => return reject_page(reject, request.method()),
                Some(Err(reject)) => return reject_page(reject, request.method()),
                Some(Ok(link)) => return self.save_request(link, request).await,
            },
        };

        // Its player said that somebody else may have it.
        if let Some(sessions) = &self.sessions {
            if sessions.is_link_ended(&authorized.session_id) {
                return reject_page(Reject::Unauthorized, request.method());
            }
        }

        // A download is served only to a link made for one, and a link
        // made for a download serves nothing else.
        let download_file = self.downloads.as_ref().and_then(|_| {
            let rest = authorized
                .path
                .strip_prefix(&format!("/{}/", download::PROTOCOL))?;
            Some(rest.split('/').next().unwrap_or_default().to_string())
        });
        let download_user = download::claim_user(&authorized.session_id);
        if download_file.is_some() != download_user.is_some() {
            return reject_page(Reject::Forbidden, request.method());
        }
        let viewer = self
            .sessions
            .as_ref()
            .and_then(|sessions| sessions.viewer(&authorized.session_id));
        // The user of the link may have lost the file since it was made.
        if let Some(gate) = &self.gate {
            let allowed = match (&download_file, download_user) {
                (Some(file_id), Some(user_id)) => {
                    let key = format!("{}/{file_id}", authorized.session_id);
                    gate.allows(&key, user_id, file_id, false, now).await
                }
                _ => match &viewer {
                    Some(viewer) => {
                        gate.allows(
                            &authorized.session_id,
                            &viewer.user_id,
                            &viewer.file_id,
                            viewer.via_pass,
                            now,
                        )
                        .await
                    }
                    // A link with no session, or one the registry does
                    // not know, names no user to check.
                    None => true,
                },
            };
            if !allowed {
                return reject_page(Reject::Forbidden, request.method());
            }
        }

        // The session tracker needs the verified claim and sets the
        // per-session byte sink. A request without a session claim, or for a
        // session the registry does not know, is served unchanged.
        let mut sink = None;
        if let Some(sessions) = &self.sessions {
            if !authorized.session_id.is_empty() {
                sessions.touch(&authorized.session_id, now);
                let sessions = Arc::clone(sessions);
                let id = authorized.session_id.clone();
                let clock = Arc::clone(&self.now);
                sink = Some(mediabytes::Sink(Arc::new(move |n| {
                    sessions.add_bytes(&id, n, (clock)());
                })));
            }
        }

        // An original-file download: the token names the file, and the
        // signer checked that the path's file id is that file.
        if let (Some(downloads), Some(file_id)) = (&self.downloads, &download_file) {
            let response = downloads.serve(file_id, request).await;
            return self.counter.wrap(sink, response);
        }
        // A direct play: the same check, with the file served inline. Its
        // link carries a play session, so the gate above checked its user.
        if let Some(downloads) = &self.downloads {
            if let Some(rest) = authorized
                .path
                .strip_prefix(&format!("/{}/", moss_playback::selection::PROTOCOL_FILE))
            {
                let file_id = rest.split('/').next().unwrap_or_default();
                let response = downloads.play(file_id, request).await;
                return self.counter.wrap(sink, response);
            }
        }

        let start_ms = viewer.map_or(0, |viewer| viewer.start_ms);
        let vod = vod_request(
            &request,
            authorized.path.clone(),
            authorized.escaped_path,
            authorized.session_id,
            start_ms.try_into().unwrap_or_default(),
        );
        let engine = Arc::clone(&self.engine);
        let playing = self.turns.playing();
        let serve = |vod| async move {
            let response = engine.serve(vod).await;
            drop(playing);
            response
        };
        let response = if can_begin_early(&request) {
            serve_early(vod, serve).await
        } else {
            vod_response(serve(vod).await, request.method())
        };
        self.counter.wrap(sink, response)
    }
}

/// Builds the vod request: method, still-escaped path, raw query, the
/// lower-case header map, the session as the viewer and where it begins.
fn vod_request(
    request: &Request,
    path: String,
    escaped_path: String,
    session_id: String,
    start_ms: u64,
) -> VodRequest {
    let _ = path;
    let mut headers = Headers::new();
    for (name, value) in request.headers() {
        headers.add(name.as_str(), value.as_bytes().to_vec());
    }
    VodRequest {
        method: request.method().as_str().to_string(),
        path: escaped_path,
        query: request
            .uri()
            .query()
            .unwrap_or_default()
            .as_bytes()
            .to_vec(),
        headers,
        viewer: session_id,
        start_ms,
        ..VodRequest::default()
    }
}

/// Whether the answer to `request` can begin before its segment is converted.
/// HTTP/1.0 cannot show that an answer was cut off. vod decides about a range.
fn can_begin_early(request: &Request) -> bool {
    request.method() == http::Method::GET && request.version() >= http::Version::HTTP_11
}

/// One GET whose answer begins while the segment is still being converted
/// ([`moss_vodengine::VodRequest::on_wait`]). An answer that is ready before
/// the first piece goes out whole, with its length and its real status.
async fn serve_early<F>(request: VodRequest, serve: impl FnOnce(VodRequest) -> F) -> Response
where
    F: Future<Output = VodResponse> + Send + 'static,
{
    let mut answer = Answer::new(request, serve);
    let first = match answer.next().await {
        Part::Piece(first) => first,
        Part::Last(response) => return vod_response(response, &http::Method::GET),
    };
    let mut out = vod_response(first, &http::Method::GET);
    out.headers_mut().remove(header::CONTENT_LENGTH);
    let first = std::mem::take(out.body_mut()).into_data_stream();
    let rest = futures_util::stream::unfold(Some(answer), |answer| async {
        let mut answer = answer?;
        match answer.next().await {
            Part::Piece(piece) => Some((Ok(Bytes::from(piece.body)), Some(answer))),
            Part::Last(last) if last.status == 200 => Some((Ok(Bytes::from(last.body)), None)),
            Part::Last(last) => {
                let error = format!("the segment ended with status {}", last.status);
                Some((Err(axum::Error::new(std::io::Error::other(error))), None))
            }
        }
    });
    // Dropped when the client goes away, and vod's request with it.
    *out.body_mut() = Body::from_stream(first.chain(rest));
    out
}

enum Part {
    Piece(VodResponse),
    Last(VodResponse),
}

/// vod's answer to one request, in parts.
struct Answer {
    serving: BoxFuture<'static, VodResponse>,
    pieces: mpsc::UnboundedReceiver<VodResponse>,
    last: Option<VodResponse>,
}

impl Answer {
    fn new<F>(mut request: VodRequest, serve: impl FnOnce(VodRequest) -> F) -> Answer
    where
        F: Future<Output = VodResponse> + Send + 'static,
    {
        let (send, pieces) = mpsc::unbounded_channel();
        request.on_wait = Some(Arc::new(move |piece| {
            let _ = send.send(piece);
        }));
        Answer {
            serving: Box::pin(serve(request)),
            pieces,
            last: None,
        }
    }

    /// The pieces in order, then the last part. Not to be called after that.
    async fn next(&mut self) -> Part {
        while self.last.is_none() {
            tokio::select! {
                biased;
                Some(piece) = self.pieces.recv() => return Part::Piece(piece),
                last = &mut self.serving => self.last = Some(last),
            }
        }
        // The request is over and its sender gone, but not every piece may be out.
        match self.pieces.recv().await {
            Some(piece) => Part::Piece(piece),
            None => Part::Last(self.last.take().unwrap_or_default()),
        }
    }
}

/// The reason that tells a film that can never be converted from a failure that
/// can pass. Both are a 502, so a client that does not know it goes on as before.
const CONVERSION_REFUSED: &str = "conversion_refused";

/// Copies vod's answer onto an axum response without changing a byte or a
/// header value, and applies net/http's implicit framing for the pages vod
/// leaves without a `Content-Length`.
fn vod_response(response: VodResponse, method: &http::Method) -> Response {
    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body_allowed = body_allowed_for_status(response.status);
    let has_content_length = response.headers.contains_key("content-length");
    let length = response.body.len();
    let refused = response
        .status_error
        .as_ref()
        .is_some_and(|err| err.is(&moss_vodengine::ERR_CONVERSION_REFUSED));

    let mut out = Response::new(if body_allowed && method != http::Method::HEAD {
        Body::from(response.body)
    } else {
        Body::empty()
    });
    *out.status_mut() = status;
    let headers = out.headers_mut();
    for (name, value) in &response.headers {
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) else {
            continue;
        };
        headers.append(name, value);
    }
    if refused {
        headers.insert(
            moss_files::bytes::REASON_HEADER,
            HeaderValue::from_static(CONVERSION_REFUSED),
        );
    }
    // net/http's chunkWriter computes a Content-Length for a page that fits its
    // 2048-byte pre-chunk buffer and chunks a larger one. A HEAD over the
    // buffer carries neither.
    if !has_content_length && body_allowed && length <= 2048 && method != http::Method::HEAD {
        if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
            headers.insert(header::CONTENT_LENGTH, value);
        }
    }
    out
}

/// Whether a status carries a response body at all.
fn body_allowed_for_status(status: u16) -> bool {
    !(status == 204 || status == 304 || (100..200).contains(&status))
}

/// Go's `http.Error` page for a refused link: the status text with a newline,
/// `text/plain`, and `nosniff`. Like the streams it is open to other origins, so
/// that a player on another page (a Cast receiver) can tell a dead link from a
/// server that is away.
fn reject_page(reject: Reject, method: &http::Method) -> Response {
    let (status, text) = match reject {
        Reject::NotFound => (StatusCode::NOT_FOUND, "404 page not found"),
        Reject::Unauthorized => (StatusCode::UNAUTHORIZED, "Unauthorized"),
        Reject::Forbidden => (StatusCode::FORBIDDEN, "Forbidden"),
    };
    let body = format!("{text}\n");
    let mut response = Response::new(if method == http::Method::HEAD {
        Body::empty()
    } else {
        Body::from(body.clone())
    });
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    if method != http::Method::HEAD {
        if let Ok(value) = HeaderValue::from_str(&body.len().to_string()) {
            headers.insert(header::CONTENT_LENGTH, value);
        }
    }
    response
}

#[cfg(test)]
mod early_tests;
#[cfg(test)]
mod engine_tests;
