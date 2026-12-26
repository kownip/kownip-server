//! Saving a title's original file to the viewer's device.
//!
//! `POST /api/v1/files/{id}/download` checks that the user may see the file's
//! library and answers a signed link, issued by the same signer and with the
//! same lifetime as a playback link. The link is
//! `/video/<token>/download/<fileID>/<name>`, so the `/video/` mount's
//! signed-link check authorizes it as it does a playback path; the mount then
//! hands it to [`Downloads::serve`] instead of vod, when the link carries a
//! download claim ([`claim_for`]) and its user may still have the file. The name segment is only
//! there so a browser saving the URL picks a sensible name; the
//! `Content-Disposition` the server sends is built from the catalog.
//!
//! The bytes are served by the shared byte server
//! ([`crate::bytes`]) as an `attachment`.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;

use crate::bytes::{self, segment, text_page, Disposition, Pace};
use crate::saves::turns::Turns;
use moss_catalog::Store;
use moss_platform::api::{self, Failure, Level};
use moss_platform::identity::{self, CurrentUser};
use moss_platform::timestamp::{Duration, Timestamp};
use moss_playback::signedlink::Signer;
use moss_vodengine::storage::stream::Opener;

/// The protocol segment of a download link: `/video/<token>/download/...`.
pub const PROTOCOL: &str = "download";

/// What a download link carries where a playback link carries its session:
/// this prefix and the id of the user the link was made for. A playback
/// session id is hex, so it never starts with it. The `/video/` mount serves
/// a download only for such a claim, so a link made to play a file (also one
/// from a Watch Party room pass) cannot fetch the original, and it checks the
/// user again on every request.
const CLAIM_PREFIX: &str = "download.";

/// The claim of a download link made for `user_id`.
pub fn claim_for(user_id: &str) -> String {
    format!("{CLAIM_PREFIX}{user_id}")
}

/// The user a download link was made for; `None` when `claim` is not a
/// download claim.
pub fn claim_user(claim: &str) -> Option<&str> {
    claim.strip_prefix(CLAIM_PREFIX).filter(|id| !id.is_empty())
}

/// The answer of `POST /api/v1/files/{id}/download`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FileDownload {
    /// The signed link. Clients use it as it is.
    pub url: String,
    /// The name the file is saved under.
    pub file_name: String,
    /// The size in bytes.
    pub size: u64,
}

/// Issues download links and serves them.
pub struct Downloads {
    store: Arc<Store>,
    signer: Arc<Signer>,
    access: Option<Arc<dyn identity::Access>>,
    ttl: Arc<dyn Fn() -> Duration + Send + Sync>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    /// Opens on-demand files; `None`: no engine, they are unavailable.
    opener: Option<Arc<dyn Opener>>,
    /// Notes the reads of a direct play, so that saves make room.
    turns: Option<Arc<Turns>>,
}

/// The pace of a direct play: it never waits.
struct PlayPace(Arc<Turns>);

#[async_trait::async_trait]
impl Pace for PlayPace {
    async fn before(&self) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(self.0.playing()))
    }
}

impl Downloads {
    /// Builds the service. `ttl` is read at every issue, so a changed playback
    /// link lifetime applies to downloads at once.
    pub fn new(
        store: Arc<Store>,
        signer: Arc<Signer>,
        ttl: Arc<dyn Fn() -> Duration + Send + Sync>,
    ) -> Downloads {
        Downloads {
            store,
            signer,
            access: None,
            ttl,
            now: Arc::new(Timestamp::now),
            opener: None,
            turns: None,
        }
    }

    /// Notes the reads of direct plays in `turns`.
    pub fn with_turns(mut self, turns: Arc<Turns>) -> Downloads {
        self.turns = Some(turns);
        self
    }

    /// Limits links to files in libraries the user may see; others are 404.
    pub fn with_access(mut self, access: Arc<dyn identity::Access>) -> Downloads {
        self.access = Some(access);
        self
    }

    /// Overrides the time source.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Downloads {
        self.now = now;
        self
    }

    /// Opens on-demand files with `opener`.
    pub fn with_opener(mut self, opener: Arc<dyn Opener>) -> Downloads {
        self.opener = Some(opener);
        self
    }

    /// Registers `POST /api/v1/files/{id}/download`. The link it issues is
    /// served by the `/video/` mount.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self)).add(
            "POST /api/v1/files/{id}/download",
            Level::User,
            start,
        );
    }

    /// The catalog row and library root of a present file, or `None` when the
    /// file is unknown or removed.
    async fn locate(
        &self,
        file_id: &str,
    ) -> Result<Option<(moss_catalog::VideoFile, String)>, Failure> {
        let internal = |e: moss_catalog::Error| Failure::internal(DownloadError(e.to_string()));
        let file = match self.store.get_video_file(file_id).await {
            Ok(file) if !file.removed() => file,
            Ok(_) | Err(moss_catalog::Error::NotFound) => return Ok(None),
            Err(e) => return Err(internal(e)),
        };
        let library = match self.store.get_library(&file.library_id).await {
            Ok(library) => library,
            Err(moss_catalog::Error::NotFound) => return Ok(None),
            Err(e) => return Err(internal(e)),
        };
        Ok(Some((file, library.root_path)))
    }

    /// Serves the file `file_id` for a request whose signed link the `/video/`
    /// mount has already verified for that file.
    pub async fn serve(&self, file_id: &str, request: Request) -> Response {
        self.serve_as(file_id, Disposition::Attachment, request)
            .await
    }

    /// Serves the file `file_id` to a player: a direct play's link
    /// (`/video/<token>/file/<fileID>/<name>`), which the `/video/` mount has
    /// verified for that file. Only the disposition differs from a download.
    pub async fn play(&self, file_id: &str, request: Request) -> Response {
        self.serve_as(file_id, Disposition::Inline, request).await
    }

    async fn serve_as(
        &self,
        file_id: &str,
        disposition: Disposition,
        request: Request,
    ) -> Response {
        let method = request.method().clone();
        let (file, root) = match self.locate(file_id).await {
            Ok(Some(found)) => found,
            Ok(None) => return text_page(StatusCode::NOT_FOUND, &method),
            Err(e) => {
                tracing::error!(error = %e, file_id, "download: look the file up");
                return text_page(StatusCode::INTERNAL_SERVER_ERROR, &method);
            }
        };
        let playing = self
            .turns
            .as_ref()
            .filter(|_| disposition == Disposition::Inline);
        let pace = playing.map(|turns| Arc::new(PlayPace(Arc::clone(turns))) as Arc<dyn Pace>);
        bytes::serve_paced(
            self.store.db(),
            &file,
            &root,
            disposition,
            self.opener.clone(),
            pace,
            request,
        )
        .await
    }
}

/// Answers the link for one file.
async fn start(
    State(h): State<Arc<Downloads>>,
    CurrentUser(user): CurrentUser,
    Path(file_id): Path<String>,
) -> Result<Response, Failure> {
    let not_found = || -> Failure { api::not_found("file", &file_id, "file not found").into() };

    let Some((file, root)) = h.locate(&file_id).await? else {
        return Err(not_found());
    };
    let visible = identity::can_see(Some(&user), h.access.as_deref(), &file.library_id)
        .await
        .map_err(|e| Failure::internal(DownloadError(e.to_string())))?;
    if !visible {
        return Err(not_found());
    }

    let stream = bytes::stream_of(h.store.db(), &file.id)
        .await
        .map_err(|e| Failure::internal(DownloadError(e)))?;
    let rel = file.rel_path.clone();
    let described = tokio::task::spawn_blocking(move || bytes::describe(&root, &rel, stream))
        .await
        .map_err(|e| Failure::internal(DownloadError(e.to_string())))?;
    let bytes::Described {
        name: file_name,
        size,
        ..
    } = match described {
        Ok(described) => described,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_found()),
        Err(e) => {
            return Err(Failure::internal(DownloadError(format!(
                "file {file_id}: {e}"
            ))))
        }
    };

    let token = h
        .signer
        .issue_session(&file.id, &claim_for(&user.id), (h.ttl)(), (h.now)());
    let answer = FileDownload {
        url: format!(
            "/video/{token}/{PROTOCOL}/{}/{}",
            segment(&file.id),
            segment(&file_name)
        ),
        file_name,
        size,
    };
    Ok(api::write_json(StatusCode::OK, &answer))
}

/// A failure the client sees as a 500.
#[derive(Debug)]
struct DownloadError(String);

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "download: {}", self.0)
    }
}

impl std::error::Error for DownloadError {}
