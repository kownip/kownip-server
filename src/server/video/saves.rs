//! The links of saved titles ([`moss_files::saves`]) on the `/video/` mount.
//!
//! A save opens no playback session, so nothing here counts as a play. Each
//! request asks for the right again and waits for its turn to read.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::response::Response;
use http::{header, HeaderValue, Method, StatusCode};

use super::{reject_page, vod_request, vod_response, VideoMount};
use moss_files::bytes::{self, text_page, Disposition};
use moss_files::saves::turns::Underway;
use moss_files::saves::{claim_id, Allowed, OnDisk, Right, Saves, PROTOCOL};
use moss_platform::timestamp::Timestamp;
use moss_playback::signedlink::{Authorized, Reject};
use moss_vodengine::storage::local::SAVE_PREFIX;
use moss_vodengine::storage::stream::{ForSaves, Opener};
use moss_vodengine::{Engine, VodRequest, VodResponse};

/// The `Retry-After` of a 503, in seconds.
const RETRY_AFTER: HeaderValue = HeaderValue::from_static("30");

/// What the mount serves saves with.
pub struct SaveLinks {
    /// The copies and their rights.
    pub saves: Arc<Saves>,
    /// The catalog's database.
    pub db: moss_platform::db::Db,
    /// Opens on-demand files.
    pub opener: Arc<dyn Opener>,
}

/// A link of a save that carries the right signature.
pub(super) struct SaveLink<'a> {
    links: &'a SaveLinks,
    id: String,
    authorized: Authorized,
}

impl VideoMount {
    /// The save that `rest` is a link of; `None` when it is no link of a save.
    pub(super) fn save_link(
        &self,
        rest: &str,
        now: Timestamp,
    ) -> Option<Result<SaveLink<'_>, Reject>> {
        let links = self.saves.as_ref()?;
        match links.saves.signer().authorize(rest, now) {
            Ok(authorized) => {
                let id = claim_id(&authorized.session_id)?.to_string();
                Some(Ok(SaveLink {
                    links,
                    id,
                    authorized,
                }))
            }
            Err(Reject::Forbidden) => Some(Err(Reject::Forbidden)),
            Err(_) => None,
        }
    }

    /// Serves a request to the link of a save.
    pub(super) async fn save_request(&self, link: SaveLink<'_>, request: Request) -> Response {
        let SaveLink {
            links,
            id,
            authorized,
        } = link;
        let method = request.method().clone();
        let right = match links.saves.right(&id).await {
            Ok(right) => right,
            Err(error) => {
                tracing::warn!(%error, save = %id, "saves: read the right");
                Right::Missing
            }
        };
        let response = match right {
            Right::Allowed(allowed) => self.serve_save(links, allowed, authorized, request).await,
            Right::Denied | Right::Stopped => reject_page(Reject::Forbidden, &method),
            Right::Changed => text_page(StatusCode::GONE, &method),
            Right::Missing => try_later(&method),
        };
        self.counter.wrap(None, response)
    }

    async fn serve_save(
        &self,
        links: &SaveLinks,
        allowed: Arc<Allowed>,
        authorized: Authorized,
        request: Request,
    ) -> Response {
        let method = request.method().clone();
        let not_found = || text_page(StatusCode::NOT_FOUND, &method);
        // The signer checked that the second segment is the save's file.
        let mut parts = authorized.path.trim_start_matches('/').splitn(3, '/');
        let (protocol, _file, artifact) = (parts.next(), parts.next(), parts.next());
        let (Some(protocol), Some(artifact)) = (protocol, artifact) else {
            return not_found();
        };
        let whole_file = allowed.save.location.is_empty();
        // An app begins a stream with its master playlist.
        let starts = whole_file || artifact.starts_with("master");
        let underway = match allowed.on_demand {
            true => match links.saves.enter(&allowed, starts) {
                None => return try_later(&method),
                underway => underway,
            },
            false => None,
        };
        if protocol == PROTOCOL && whole_file && artifact.starts_with("file/") {
            // The right can be some seconds old, and the first bytes go out now.
            if allowed.on_disk().await == OnDisk::Other {
                return text_page(StatusCode::GONE, &method);
            }
            return bytes::serve_paced(
                &links.db,
                &allowed.file,
                &allowed.root,
                Disposition::Attachment,
                Some(Arc::new(ForSaves(Arc::clone(&links.opener)))),
                Some(links.saves.pace(&allowed, underway)),
                request,
            )
            .await;
        }
        let source = SaveSource {
            engine: Arc::clone(&self.engine),
            saves: Arc::clone(&links.saves),
            claim: authorized.session_id.clone(),
            allowed,
            _underway: underway,
        };
        // vod keeps an open file per id: a save reads through one of its own.
        let id = bytes::segment(&source.allowed.file.id);
        let id = match source.allowed.on_demand {
            true => format!("{SAVE_PREFIX}{id}"),
            false => id,
        };
        if protocol == PROTOCOL && !whole_file {
            let path = match artifact
                .strip_prefix("sub-t")
                .and_then(|t| t.split_once('.'))
            {
                Some((track, _)) if !track.bytes().all(|b| b.is_ascii_digit()) => None,
                Some((track, "ass")) => Some(format!("/hlsfmp4/{id}/sub-t{track}.ass")),
                Some((track, "vtt")) => Some(format!("/dash/{id}/sub-t{track}.vtt")),
                Some((track, "sup")) => {
                    let request = vod(&request, String::new(), &source.claim);
                    return source.whole_pictures(&id, track, request).await;
                }
                _ => None,
            };
            let Some(path) = path else { return not_found() };
            let request = vod(&request, path, &source.claim);
            return source.serve(request).await;
        }
        if protocol == "hlsfmp4" && source.allowed.serves(artifact) {
            let name = authorized.escaped_path.splitn(4, '/').nth(3);
            let path = format!("/hlsfmp4/{id}/{}", name.unwrap_or_default());
            let request = vod(&request, path, &source.claim);
            return source.serve(request).await;
        }
        not_found()
    }
}

fn vod(request: &Request, path: String, claim: &str) -> VodRequest {
    vod_request(request, path.clone(), path, claim.to_string(), 0)
}

/// 503: the file is out of reach for now.
fn try_later(method: &Method) -> Response {
    let mut response = text_page(StatusCode::SERVICE_UNAVAILABLE, method);
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, RETRY_AFTER);
    response
}

/// The engine, asked for one save.
struct SaveSource {
    engine: Arc<dyn Engine>,
    saves: Arc<Saves>,
    claim: String,
    allowed: Arc<Allowed>,
    _underway: Option<Underway>,
}

/// Why the engine's answer does not go out.
enum Refused {
    /// The file was replaced.
    Gone,
    /// The file is out of reach.
    Missing,
}

impl SaveSource {
    /// The engine's answer, read in a turn of its own.
    async fn ask(&self, request: VodRequest) -> Result<VodResponse, Refused> {
        let turn = self.saves.turn(&self.allowed).await;
        let mut response = self.engine.serve(request.clone()).await;
        if self.allowed.on_demand && response.status >= 500 {
            // Playback can keep a save's read waiting past its time limit. What
            // came in is in the cache, so asking again goes on from there.
            response = self.engine.serve(request).await;
            if response.status >= 500 {
                return Err(Refused::Missing);
            }
        }
        drop(turn);
        // The engine reads the file that is there. A file that was replaced
        // just now must not end up in the copy.
        match self.allowed.on_disk().await {
            OnDisk::Other => Err(Refused::Gone),
            OnDisk::Missing if response.status >= 400 => Err(Refused::Missing),
            OnDisk::Same | OnDisk::Missing => Ok(response),
        }
    }

    async fn serve(&self, request: VodRequest) -> Response {
        let method = Method::from_bytes(request.method.as_bytes()).unwrap_or(Method::GET);
        match self.ask(request).await {
            Ok(response) => vod_response(response, &method),
            Err(Refused::Gone) => text_page(StatusCode::GONE, &method),
            Err(Refused::Missing) => try_later(&method),
        }
    }

    /// Picture track `track` as one `.sup` file: the engine has it only in
    /// segments, and those put together are the whole track.
    async fn whole_pictures(self, id: &str, track: &str, request: VodRequest) -> Response {
        let method = Method::from_bytes(request.method.as_bytes()).unwrap_or(Method::GET);
        let get = |path: String| VodRequest {
            method: "GET".to_string(),
            headers: Default::default(),
            path,
            ..request.clone()
        };
        let playlist = match self
            .ask(get(format!("/hlsfmp4/{id}/index-t{track}.m3u8")))
            .await
        {
            Ok(playlist) if playlist.status == 200 => playlist,
            Ok(refused) => return vod_response(refused, &method),
            Err(Refused::Gone) => return text_page(StatusCode::GONE, &method),
            Err(Refused::Missing) => return try_later(&method),
        };
        let segments = String::from_utf8_lossy(&playlist.body)
            .lines()
            .filter(|line| line.starts_with("#EXTINF:"))
            .count();
        let paths: Vec<VodRequest> = (1..=segments)
            .map(|index| get(format!("/hlsfmp4/{id}/seg-{index}-t{track}.sup")))
            .collect();
        let mut rest = paths.into_iter();
        // The first segment also says whether the track is a picture track.
        let first = match rest.next() {
            None => VodResponse::default(),
            Some(first) => match self.ask(first).await {
                Ok(first) if first.status == 200 => first,
                Ok(refused) => return vod_response(refused, &method),
                Err(Refused::Gone) => return text_page(StatusCode::GONE, &method),
                Err(Refused::Missing) => return try_later(&method),
            },
        };
        let first = futures_util::stream::iter([Ok(Bytes::from(first.body))]);
        let rest = futures_util::stream::unfold(Some((self, rest)), |state| async move {
            let (source, mut rest) = state?;
            let request = rest.next()?;
            match source.ask(request).await {
                Ok(part) if part.status == 200 => {
                    Some((Ok(Bytes::from(part.body)), Some((source, rest))))
                }
                // The transfer ends cut off, and the app asks again.
                Ok(part) => Some((Err(cut(format!("status {}", part.status))), None)),
                Err(_) => Some((Err(cut("the file changed".to_string())), None)),
            }
        });
        let body = match method == Method::HEAD {
            true => Body::empty(),
            false => Body::from_stream(futures_util::StreamExt::chain(first, rest)),
        };
        let mut response = Response::new(body);
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
        response
    }
}

fn cut(why: String) -> std::io::Error {
    std::io::Error::other(format!("a picture subtitle segment: {why}"))
}
