//! The one byte server: a catalog file's bytes over HTTP, for the download
//! link (`/video/<token>/download/...`), the per-file URLs (`/x/...`) and
//! WebDAV GET and HEAD (`/dav/...`). The caller has already decided the
//! request may read the file; this module only serves it.
//!
//! The body is the file's bytes as they are on disk, or for an on-demand
//! file (one with a `stream_sources` row) the stream's bytes, read through the
//! storage layer in chunks on blocking threads. A single `Range` is
//! honoured. When the client goes away the body is dropped, which cancels a
//! read that is waiting on a download engine (the same read cancellation
//! vod's requests use).
//!
//! The name the file is served under is the last segment of its path, which
//! also gives the `Content-Type`. The
//! validators come from the catalog: `ETag` is the file's catalog version
//! and `Last-Modified` its catalog time, so a conditional request
//! (`If-None-Match`, `If-Range`) is answered without opening the source, and
//! they match what the export tree lists.
//!
//! An on-demand file whose source is not available (the engine is not
//! running, the provider or torrent is gone, the provider cannot be reached)
//! answers 503 `text/plain` with [`Unavailable::message`]; the
//! [`REASON_HEADER`] header carries [`Unavailable::reason`].

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::response::Response;
use http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use tokio_util::sync::{CancellationToken, DropGuard};

use moss_catalog::VideoFile;
use moss_platform::db::Db;
use moss_platform::timestamp::Timestamp;
use moss_vodengine::storage::local::Located;
use moss_vodengine::storage::stream::{self, CheckError, OnDemand, Opener, Unavailable};
use moss_vodengine::File;

/// The header a 503 for an unavailable source names the reason in
/// ([`Unavailable::reason`]).
pub const REASON_HEADER: HeaderName = HeaderName::from_static("x-kownip-unavailable");

/// How many bytes one read of the body asks the storage layer for.
pub const CHUNK: usize = 256 << 10;

/// What happens around each read of a body, up to [`CHUNK`] bytes. An error
/// ends the body, which the client sees as a cut transfer.
#[async_trait::async_trait]
pub trait Pace: Send + Sync {
    /// Waits until the read may begin. The answer is dropped after the read.
    async fn before(&self) -> Result<Box<dyn Send>, String>;

    /// Whether the bytes just read may go out.
    async fn after(&self) -> Result<(), String> {
        Ok(())
    }
}

/// How a client should treat the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// Save to a file (the download link).
    Attachment,
    /// Use in place (a player, a media server, a mount).
    Inline,
}

/// What a file is: the name it is served under and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    /// The export name (the last segment of its path).
    pub name: String,
    /// The size in bytes: the stream's size for an on-demand file.
    pub size: u64,
    /// The stream, for an on-demand file.
    pub stream: Option<OnDemand>,
}

/// The stream of catalog file `file_id` (its `stream_sources` row), `None`
/// for a file on disk.
pub async fn stream_of(db: &Db, file_id: &str) -> Result<Option<OnDemand>, String> {
    moss_vodengine::storage::stream_sources::get(db, file_id)
        .await
        .map_err(|e| format!("read the file's stream: {e}"))
}

/// Describes the file `rel` under `root`: its export name and its size. An
/// on-demand file (`stream`) is described from its stream, without disk or
/// network; a file on disk from its metadata. An unsafe path, a missing file
/// and anything that is not a regular file are `NotFound`. Blocks: run it
/// on a blocking thread.
pub fn describe(root: &str, rel: &str, stream: Option<OnDemand>) -> std::io::Result<Described> {
    let not_found = || std::io::Error::from(std::io::ErrorKind::NotFound);
    let path = moss_vodengine::storage::local::file_path(root, rel).ok_or_else(not_found)?;
    let name = crate::tree::file_name(rel).to_string();
    if let Some(stream) = stream {
        return Ok(Described {
            name,
            size: stream.size(),
            stream: Some(stream),
        });
    }
    let meta = std::fs::metadata(&path)?;
    if !meta.is_file() {
        return Err(not_found());
    }
    Ok(Described {
        name,
        size: meta.len(),
        stream: None,
    })
}

/// The parts of a request the byte server reads.
struct Ask {
    method: Method,
    range: Option<String>,
    if_none_match: Option<String>,
    if_range: Option<String>,
}

impl Ask {
    fn of(headers: &HeaderMap, method: Method) -> Ask {
        let text = |name: header::HeaderName| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        };
        Ask {
            method,
            range: text(header::RANGE),
            if_none_match: text(header::IF_NONE_MATCH),
            if_range: text(header::IF_RANGE),
        }
    }
}

/// The validators of a file: the catalog's, or a [`Loose`] file's own.
struct Validators {
    /// The strong entity tag, quoted; `None` when the version cannot be one.
    etag: Option<String>,
    /// The modified time as an HTTP date; `None` when the time is not set.
    last_modified: Option<String>,
    /// The modified time in whole seconds.
    modified_secs: i64,
}

impl Validators {
    fn of(version: &str, modified: Timestamp) -> Validators {
        Validators {
            etag: etag(version),
            last_modified: http_date(modified),
            modified_secs: modified.0.div_euclid(1000),
        }
    }

    /// Whether an `If-None-Match` value matches (weak comparison).
    fn none_match(&self, value: &str) -> bool {
        let Some(etag) = &self.etag else {
            return false;
        };
        value
            .split(',')
            .map(str::trim)
            .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag.as_str())
    }

    /// Whether an `If-Range` value matches: the same strong entity tag, or
    /// exactly the `Last-Modified` date.
    fn range_matches(&self, value: &str) -> bool {
        let value = value.trim();
        if value.starts_with('"') || value.starts_with("W/") {
            return self.etag.as_deref() == Some(value);
        }
        self.last_modified.is_some()
            && chrono::DateTime::parse_from_rfc2822(value)
                .is_ok_and(|date| date.timestamp() == self.modified_secs)
    }

    fn apply(&self, headers: &mut HeaderMap) {
        if let Some(value) = self
            .etag
            .as_deref()
            .and_then(|v| HeaderValue::from_str(v).ok())
        {
            headers.insert(header::ETAG, value);
        }
        if let Some(value) = self
            .last_modified
            .as_deref()
            .and_then(|v| HeaderValue::from_str(v).ok())
        {
            headers.insert(header::LAST_MODIFIED, value);
        }
    }
}

/// The strong entity tag of a file whose catalog version is `version`,
/// quoted, as the byte server sends it in `ETag` (and WebDAV lists it in
/// `getetag`); `None` when the version cannot be one.
pub fn etag(version: &str) -> Option<String> {
    (!version.is_empty()
        && version
            .bytes()
            .all(|b| b == 0x21 || (0x23..=0x7e).contains(&b)))
    .then(|| format!("\"{version}\""))
}

/// `at` as an HTTP date (`Sun, 06 Nov 1994 08:49:37 GMT`, RFC 1123), or
/// `None` for the not-set time.
pub fn http_date(at: Timestamp) -> Option<String> {
    if at.is_zero() {
        return None;
    }
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp(at.0.div_euclid(1000), 0)?;
    Some(date.format("%a, %d %b %Y %H:%M:%S GMT").to_string())
}

/// Serves `file`, which lives under `root`, for `request`. The caller has
/// checked the request may read it. `db` says whether it is on-demand;
/// `opener` opens on-demand files and checks their source (`None`: no
/// engine).
pub async fn serve(
    db: &Db,
    file: &VideoFile,
    root: &str,
    disposition: Disposition,
    opener: Option<Arc<dyn Opener>>,
    request: Request,
) -> Response {
    serve_paced(db, file, root, disposition, opener, None, request).await
}

/// [`serve`] with `pace` around each read of the body.
pub async fn serve_paced(
    db: &Db,
    file: &VideoFile,
    root: &str,
    disposition: Disposition,
    opener: Option<Arc<dyn Opener>>,
    pace: Option<Arc<dyn Pace>>,
    request: Request,
) -> Response {
    let validators = Validators::of(&file.version, file.mtime);
    let opening = open(db, &file.id, root, &file.rel_path, file.mtime, opener);
    answer(&file.id, validators, opening, disposition, pace, request).await
}

/// A file that is not in the catalog (a file of a download job).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loose {
    /// Names it in the log.
    pub id: String,
    /// Changes when its bytes do; the entity tag is made of it ([`etag`]).
    pub version: String,
    /// Where its bytes are. Its `mtime_ms` is the `Last-Modified` time.
    pub at: Located,
}

/// Serves `file` for `request` as [`serve`] serves a catalog file. The caller
/// has checked the request may read it; `opener` opens its stream when it has
/// one.
pub async fn serve_loose(
    file: Loose,
    disposition: Disposition,
    opener: Option<Arc<dyn Opener>>,
    request: Request,
) -> Response {
    let validators = Validators::of(&file.version, Timestamp(file.at.mtime_ms));
    let opening = open_at(&file.id, file.at, opener);
    answer(&file.id, validators, opening, disposition, None, request).await
}

/// Answers `request` for the file `id` with the bytes of `opening`, which is
/// not polled when the validators answer alone.
async fn answer(
    id: &str,
    validators: Validators,
    opening: impl std::future::Future<Output = Result<(Described, Arc<Opened>), OpenFailure>>,
    disposition: Disposition,
    pace: Option<Arc<dyn Pace>>,
    request: Request,
) -> Response {
    let ask = Ask::of(request.headers(), request.method().clone());
    drop(request);
    let method = ask.method.clone();
    if method != Method::GET && method != Method::HEAD {
        let mut response = text_page(StatusCode::METHOD_NOT_ALLOWED, &method);
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return response;
    }

    if ask
        .if_none_match
        .as_deref()
        .is_some_and(|value| validators.none_match(value))
    {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        let headers = response.headers_mut();
        validators.apply(headers);
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
        return response;
    }

    let (described, opened) = match opening.await {
        Ok(opened) => opened,
        Err(OpenFailure::NotFound) => return text_page(StatusCode::NOT_FOUND, &method),
        Err(OpenFailure::Unavailable(unavailable)) => {
            return unavailable_page(unavailable, &method)
        }
        Err(OpenFailure::Failed(message)) => {
            tracing::error!(error = %message, file_id = %id, "bytes: open the file");
            return text_page(StatusCode::INTERNAL_SERVER_ERROR, &method);
        }
    };

    // A Range under an If-Range that does not match is ignored: the client's
    // copy is stale, so it gets the whole file.
    let range = match (&ask.range, &ask.if_range) {
        (Some(_), Some(if_range)) if !validators.range_matches(if_range) => None,
        (range, _) => range.as_deref(),
    };
    let size = opened.size();
    let source = (opened, pace);
    let mut response = respond(source, size, &described.name, disposition, range, &method);
    if response.status().is_success() {
        validators.apply(response.headers_mut());
    }
    response
}

/// Why [`open`] gave no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenFailure {
    /// The file is not on disk (or is not a regular file).
    NotFound,
    /// An on-demand file whose source is not available.
    Unavailable(Unavailable),
    /// Anything else, as text for the log.
    Failed(String),
}

/// Opens the file `rel` under `root` (catalog file `file_id`, modified at
/// `mtime`) for reading: the byte server's one reader path, which every way
/// in (HTTP, WebDAV, NFS) reads through. It describes the file, checks an
/// on-demand file's source first so a gone source answers at once instead of
/// after an open that waits on the network, then opens it through the
/// storage layer (an on-demand file as its stream through `opener`, `None`:
/// no engine).
pub(crate) async fn open(
    db: &Db,
    file_id: &str,
    root: &str,
    rel: &str,
    mtime: Timestamp,
    opener: Option<Arc<dyn Opener>>,
) -> Result<(Described, Arc<Opened>), OpenFailure> {
    let stream = stream_of(db, file_id).await.map_err(OpenFailure::Failed)?;
    let at = Located {
        root: root.to_string(),
        rel: rel.to_string(),
        stream,
        mtime_ms: mtime.0,
    };
    open_at(file_id, at, opener).await
}

/// [`open`] for a file whose place is known (`id` names it in errors).
async fn open_at(
    id: &str,
    at: Located,
    opener: Option<Arc<dyn Opener>>,
) -> Result<(Described, Arc<Opened>), OpenFailure> {
    let (root, rel, stream) = (at.root.clone(), at.rel.clone(), at.stream.clone());
    let described = match tokio::task::spawn_blocking(move || describe(&root, &rel, stream)).await {
        Ok(Ok(described)) => described,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(OpenFailure::NotFound)
        }
        Ok(Err(e)) => return Err(OpenFailure::Failed(format!("stat the file: {e}"))),
        Err(e) => return Err(OpenFailure::Failed(format!("stat task: {e}"))),
    };

    if let Some(stream) = &described.stream {
        check_source(stream, opener.as_ref()).await?;
    }

    let id = id.to_string();
    let opened = tokio::task::spawn_blocking(move || {
        moss_vodengine::storage::local::open_file(&id, &at, opener)
    })
    .await;
    match opened {
        Ok(Ok(opened)) => Ok((described, Arc::new(Opened(opened)))),
        Ok(Err(e)) => {
            if let Some(unavailable) = e.downcast_ref::<Unavailable>() {
                return Err(OpenFailure::Unavailable(*unavailable));
            }
            if e.is(&moss_vodengine::ERR_NOT_FOUND) {
                return Err(OpenFailure::NotFound);
            }
            Err(OpenFailure::Failed(format!(
                "open the file: {}",
                e.message()
            )))
        }
        Err(e) => Err(OpenFailure::Failed(format!("open task: {e}"))),
    }
}

/// Whether the source of an on-demand file is set up and its layout can be
/// read, without network ([`stream::check`]).
pub(crate) async fn check_source(
    stream: &OnDemand,
    opener: Option<&Arc<dyn Opener>>,
) -> Result<(), OpenFailure> {
    stream::check(stream, opener).await.map_err(|e| match e {
        CheckError::Unavailable(u) => OpenFailure::Unavailable(u),
        CheckError::InvalidLayout(message) => OpenFailure::Failed(message),
    })
}

/// Reads `want` bytes of `file` at `at` on a blocking thread, with
/// `cancel` as the read cancellation (it stops an on-demand read that waits
/// on a download engine). Anything short of `want` bytes is an error: the
/// file ended early or the read failed. The caller keeps `at + want` inside
/// the file.
pub(crate) async fn read_at(
    file: Arc<Opened>,
    at: u64,
    want: usize,
    cancel: CancellationToken,
) -> Result<Vec<u8>, String> {
    let read = tokio::task::spawn_blocking(move || {
        stream::with_read_cancel(cancel, || {
            let mut buf = vec![0u8; want];
            let (n, error) = file.0.read_at(&mut buf, at as i64);
            buf.truncate(n);
            (buf, error)
        })
    })
    .await;
    match read {
        Ok((buf, None)) if buf.len() == want => Ok(buf),
        Ok((_, error)) => Err(error
            .map(|e| e.message().to_string())
            .unwrap_or_else(|| "short read".to_string())),
        Err(e) => Err(e.to_string()),
    }
}

/// Builds the answer for an opened file of `size` bytes and the request's
/// `Range` header, if any.
fn respond(
    (file, pace): (Arc<Opened>, Option<Arc<dyn Pace>>),
    size: u64,
    name: &str,
    disposition: Disposition,
    range: Option<&str>,
    method: &Method,
) -> Response {
    let range = range
        .map(|value| parse_range(value, size))
        .unwrap_or(RangeAsk::Whole);
    let (status, start, end) = match range {
        RangeAsk::Whole => (StatusCode::OK, 0, size),
        RangeAsk::Part(start, end) => (StatusCode::PARTIAL_CONTENT, start, end),
        RangeAsk::Unsatisfiable => {
            let mut response = text_page(StatusCode::RANGE_NOT_SATISFIABLE, method);
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            response
                .headers_mut()
                .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            return response;
        }
    };

    let body = if method == Method::HEAD || start == end {
        Body::empty()
    } else {
        body(file, pace, start, end)
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(name)),
    );
    if let Ok(value) = HeaderValue::from_str(&content_disposition(disposition, name)) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(end - start));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{}/{size}", end - 1)) {
            headers.insert(header::CONTENT_RANGE, value);
        }
    }
    response
}

/// An opened file, closed when the last reader lets go of it.
pub(crate) struct Opened(Box<dyn File>);

impl Opened {
    /// The size in bytes, as the storage layer reports it.
    pub(crate) fn size(&self) -> u64 {
        self.0.size().max(0) as u64
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

/// What the body reads, one chunk at a time.
struct Reader {
    file: Arc<Opened>,
    pace: Option<Arc<dyn Pace>>,
    at: u64,
    end: u64,
    /// Cancels a read under way; fired when the body is dropped.
    cancel: CancellationToken,
    _stop_on_drop: DropGuard,
}

impl Reader {
    /// The next `want` bytes, at the body's pace.
    async fn read(&self, want: usize) -> Result<Vec<u8>, String> {
        let file = Arc::clone(&self.file);
        let read = read_at(file, self.at, want, self.cancel.clone());
        let Some(pace) = &self.pace else {
            return read.await;
        };
        let turn = pace.before().await?;
        let bytes = read.await?;
        drop(turn);
        pace.after().await?;
        Ok(bytes)
    }
}

/// The body over `start..end` of `file`. Each chunk is read on a blocking
/// thread with the body's cancellation as the read cancellation, so a client
/// that disconnects stops an on-demand read that is waiting on the network.
fn body(file: Arc<Opened>, pace: Option<Arc<dyn Pace>>, start: u64, end: u64) -> Body {
    let cancel = CancellationToken::new();
    let reader = Reader {
        file,
        pace,
        at: start,
        end,
        _stop_on_drop: cancel.clone().drop_guard(),
        cancel,
    };
    let stream = futures_util::stream::unfold(Some(reader), |reader| async move {
        let mut reader = reader?;
        if reader.at >= reader.end {
            return None;
        }
        let want = (reader.end - reader.at).min(CHUNK as u64) as usize;
        match reader.read(want).await {
            // A whole chunk, or the last bytes of the range.
            Ok(buf) => {
                reader.at += want as u64;
                Some((Ok(Bytes::from(buf)), Some(reader)))
            }
            // A short read inside the range: the file ended early or the
            // download failed. The body ends with an error, so the client
            // sees a truncated transfer rather than a whole one.
            Err(message) => Some((Err(std::io::Error::other(message)), None)),
        }
    });
    Body::from_stream(stream)
}

/// What a `Range` header asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RangeAsk {
    /// No usable range: the whole file. A malformed header and a request for
    /// several ranges get this too (RFC 9110 lets a server ignore `Range`).
    Whole,
    /// Bytes `start..end` (end exclusive).
    Part(u64, u64),
    /// A well-formed range wholly past the end.
    Unsatisfiable,
}

/// Parses one `bytes=` range against a file of `size` bytes.
pub(crate) fn parse_range(value: &str, size: u64) -> RangeAsk {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeAsk::Whole;
    };
    let spec = spec.trim();
    if spec.contains(',') {
        return RangeAsk::Whole;
    }
    let Some((first, last)) = spec.split_once('-') else {
        return RangeAsk::Whole;
    };
    let (first, last) = (first.trim(), last.trim());
    let number = |text: &str| -> Option<u64> {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    };
    if first.is_empty() {
        // A suffix: the last n bytes.
        let Some(n) = number(last) else {
            return RangeAsk::Whole;
        };
        if n == 0 || size == 0 {
            return RangeAsk::Unsatisfiable;
        }
        return RangeAsk::Part(size - n.min(size), size);
    }
    let Some(start) = number(first) else {
        return RangeAsk::Whole;
    };
    let end = if last.is_empty() {
        size
    } else {
        match number(last) {
            Some(last) if last >= start => last.saturating_add(1).min(size),
            _ => return RangeAsk::Whole,
        }
    };
    if start >= size {
        return RangeAsk::Unsatisfiable;
    }
    RangeAsk::Part(start, end)
}

/// The media type for a file name, by extension.
pub fn content_type(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mkv" | "mk3d" => "video/x-matroska",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" | "m2ts" | "mts" => "video/mp2t",
        "wmv" => "video/x-ms-wmv",
        "mpg" | "mpeg" => "video/mpeg",
        _ => "application/octet-stream",
    }
}

/// `attachment` or `inline`, with an ASCII `filename` for old clients and
/// the exact name as RFC 8187 `filename*`.
pub(crate) fn content_disposition(disposition: Disposition, name: &str) -> String {
    let kind = match disposition {
        Disposition::Attachment => "attachment",
        Disposition::Inline => "inline",
    };
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let exact = percent_encoding::utf8_percent_encode(name, ATTR_CHAR).to_string();
    format!("{kind}; filename=\"{fallback}\"; filename*=UTF-8''{exact}")
}

/// Everything RFC 8187's `attr-char` does not allow.
const ATTR_CHAR: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'!')
    .remove(b'#')
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b'-')
    .remove(b'.')
    .remove(b'^')
    .remove(b'_')
    .remove(b'`')
    .remove(b'|')
    .remove(b'~');

/// Everything a URL path segment must escape (RFC 3986 `unreserved` passes).
const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// `text` as one escaped URL path segment.
pub fn segment(text: &str) -> String {
    percent_encoding::utf8_percent_encode(text, SEGMENT).to_string()
}

/// A plain-text status page: the status text and a newline.
pub fn text_page(status: StatusCode, method: &Method) -> Response {
    let text = format!("{}\n", status.canonical_reason().unwrap_or(status.as_str()));
    plain(status, text, method)
}

/// The 503 for an on-demand file whose source is not available: the
/// message as text, the reason in [`REASON_HEADER`].
fn unavailable_page(unavailable: Unavailable, method: &Method) -> Response {
    let mut response = plain(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("{}\n", unavailable.message()),
        method,
    );
    response.headers_mut().insert(
        REASON_HEADER,
        HeaderValue::from_static(unavailable.reason()),
    );
    response
}

/// A `text/plain` page with `text` (no body for HEAD).
fn plain(status: StatusCode, text: String, method: &Method) -> Response {
    let length = text.len();
    let mut response = Response::new(if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(text)
    });
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if method != Method::HEAD {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    }
    response
}
