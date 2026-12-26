//! HTTP response policy and dispatch for the local media engine.
use super::{filler::Filler, Engine, InitMode, Kind};
use crate::{context::Context, error::Result, source::Id};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct Request {
    pub method: String,
    /// The request target's path as sent, still percent-encoded; the route
    /// grammar is parsed from it. An Authorizer sees the decoded bytes instead
    /// (`AuthorizerRequest::path`).
    pub path: String,
    /// The raw query bytes without the `?`. The router ignores it; an
    /// Authorizer reads it (`AuthorizerRequest::query`).
    pub query: Vec<u8>,
    /// Lower-case names, byte-string values in wire order.
    pub headers: super::Headers,
    /// Who asks, as the media server names its viewers (a playback session);
    /// empty when unknown. It never decides what is served, only which
    /// transcode runs [`Engine::release`] stops when that viewer leaves.
    pub viewer: String,
    /// Where that viewer will begin to play, as far as the media server knows;
    /// 0 when it does not. A conversion that starts for the init segment starts
    /// there, so that it also makes the first segment.
    pub start_ms: u64,
    /// The request's own lifetime, not the work it starts.
    ///
    /// A transport fills this with a cancelable child
    /// ([`Context::with_cancel`](crate::context::Context::with_cancel)) and
    /// cancels it when the client goes away. It ends the wait for a transcode
    /// segment. A cold metadata parse is **not** aborted: a cancelled request
    /// still finishes a parse it had already started, and its lease is released
    /// when the request path returns.
    pub context: Context,
    /// Hears that a conversion is slow, so that the transport can begin the
    /// answer: AVPlayer, Media3 and many proxies drop a silent request.
    pub on_wait: Option<OnWait>,
}

/// Called every 2 s with the next piece of a 200 answer whose segment is still
/// being converted. A transport that sends one piece sends them all, in order,
/// and then the body of the [`Response`] if its status is 200. Any other
/// status comes too late to be sent: the transport cuts the connection, so that
/// the player asks again.
pub type OnWait = std::sync::Arc<dyn Fn(Response) + Send + Sync>;

impl Request {
    /// The first value as bytes, empty when absent.
    fn header(&self, name: &str) -> &[u8] {
        self.headers.get(name).unwrap_or_default()
    }

    /// The first value as text, None when absent or not UTF-8.
    pub(super) fn header_str(&self, name: &str) -> Option<&str> {
        self.headers.get_str(name)
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    /// Install the per-request context a transport cancels on a disconnect;
    /// the builder form of the public field.
    pub fn with_context(mut self, context: Context) -> Request {
        self.context = context;
        self
    }
}
#[derive(Default, Debug)]
pub struct Response {
    pub status: u16,
    /// An error page has no `Content-Length`: the HTTP server sets it, and
    /// `Date`.
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    /// The typed error behind a status >= 400.
    pub status_error: Option<crate::error::Error>,
    /// Media time the response covers, for the request hook: a segment or
    /// fragment fills it when its body is built, every other kind leaves it
    /// zero.
    pub start_ms: u64,
    pub end_ms: u64,
    /// A payload read failed after the success headers were set. The answer is
    /// the error page, but the request hook reports **0** bytes for it.
    pub fail_body: bool,
    /// The request's own context ended it before any response was written (the
    /// client went away while a transcode segment was being produced). The hook
    /// sees one event with status 0, zero bytes, no media window and the
    /// context's error, and no request line is written.
    ///
    /// `status` stays 200. Nobody reads this response: the client is gone.
    pub cancelled: bool,
}
fn error_response(error: &crate::error::Error) -> Response {
    let body = format!("{error}\n").into_bytes();
    let mut response = Response {
        status: super::status_code(error),
        body,
        status_error: Some(error.clone()),
        ..Default::default()
    };
    response
        .headers
        .insert("content-type".into(), "text/plain; charset=utf-8".into());
    response
        .headers
        .insert("x-content-type-options".into(), "nosniff".into());
    // The HTTP server sets Content-Length.
    let retry = super::retry_after(error);
    if retry > 0 {
        response
            .headers
            .insert("retry-after".into(), retry.to_string());
    }
    response
}
/// The answer when the payload read failed after the success headers were set:
/// the error page, with the CORS header kept and the ETag of the body that was
/// not sent withdrawn.
fn fail_body_response(mut response: Response, error: &crate::error::Error) -> Response {
    response.headers.remove("etag");
    response.headers.remove("accept-ranges");
    response.headers.remove("content-range");
    let mut page = error_response(error);
    if let Some(cors) = response.headers.remove("access-control-allow-origin") {
        page.headers
            .insert("access-control-allow-origin".into(), cors);
    }
    page.fail_body = true;
    page
}
/// The answer for a malformed percent escape in the path: a fixed short body
/// and `Connection: close`. hyper passes such a target through.
fn bad_request_target() -> Response {
    let mut response = Response {
        status: 400,
        body: b"400 Bad Request".to_vec(),
        ..Default::default()
    };
    response
        .headers
        .insert("content-type".into(), "text/plain; charset=utf-8".into());
    response.headers.insert("connection".into(), "close".into());
    response
}
/// The answer of a request its own context ended, see [`Response::cancelled`].
fn cancelled_response(error: &crate::error::Error) -> Response {
    Response {
        status: 200,
        cancelled: true,
        status_error: Some(error.clone()),
        ..Default::default()
    }
}
fn etag_matches(header: &str, etag: &str) -> bool {
    let header = header.trim();
    header == "*"
        || header
            .split(',')
            .any(|member| member.trim().strip_prefix("W/").unwrap_or(member.trim()) == etag)
}
// None means ignore; Err means unsatisfiable.
pub(super) fn single_range(
    header: &str,
    len: usize,
) -> Option<std::result::Result<(usize, usize), ()>> {
    if len == 0 {
        return Some(Err(()));
    }
    let (unit, spec) = header.split_once('=')?;
    if unit.trim() != "bytes" || spec.contains(',') {
        return None;
    }
    let (first, last) = spec.trim().split_once('-')?;
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        let n: isize = last.parse().ok()?;
        if n <= 0 {
            return None;
        }
        return Some(Ok((len - (n as usize).min(len), len - 1)));
    }
    let start: isize = first.parse().ok()?;
    if start < 0 {
        return None;
    }
    let start = start as usize;
    if start >= len {
        return Some(Err(()));
    }
    if last.is_empty() {
        return Some(Ok((start, len - 1)));
    }
    let end: isize = match last.parse() {
        Ok(n) => n,
        Err(_) => return Some(Err(())),
    };
    if end < start as isize {
        return Some(Err(()));
    }
    Some(Ok((start, (end as usize).min(len - 1))))
}
const RANGE_ERROR: &[u8] = b"<html>\r\n<head><title>416 Requested Range Not Satisfiable</title></head>\r\n<body><center><h1>416 Requested Range Not Satisfiable</h1>cannot satisfy the requested byte range</center></body>\r\n</html>\r\n";
fn success(request: &Request, mut body: Vec<u8>, content_type: &str) -> Response {
    let size = body.len();
    // The body moves into the response; a range keeps only its bytes.
    success_from_reader(request, size, content_type, |start, len| {
        let mut body = std::mem::take(&mut body);
        body.truncate(start + len);
        body.drain(..start);
        Ok(body)
    })
    .unwrap()
}
fn success_from_reader<F>(
    request: &Request,
    size: usize,
    content_type: &str,
    mut read: F,
) -> Result<Response>
where
    F: FnMut(usize, usize) -> Result<Vec<u8>>,
{
    let etag = format!("\"-1-{size:x}\"");
    let mut response = Response {
        status: 200,
        ..Default::default()
    };
    response
        .headers
        .insert("access-control-allow-origin".into(), "*".into());
    response.headers.insert("etag".into(), etag.clone());
    if let Some(inm) = request.header_str("if-none-match") {
        if !inm.is_empty() && etag_matches(inm, &etag) {
            response.status = 304;
            return Ok(response);
        }
    }
    response
        .headers
        .insert("content-type".into(), content_type.into());
    let mut span = (0, size);
    if request.method == "GET"
        && !request.header("range").is_empty()
        && (request.header("if-range").is_empty()
            || request
                .header_str("if-range")
                .is_some_and(|ir| etag_matches(ir, &etag)))
    {
        let range = request
            .header_str("range")
            .and_then(|r| single_range(r, size));
        match range {
            Some(Err(())) => {
                response.status = 416;
                response.body = RANGE_ERROR.to_vec();
                // The hook and the request line report the typed error, but
                // this is not an error page: the status is 416 and the body is
                // the whole range page.
                response.status_error = Some(super::range_not_satisfiable());
                response.headers.remove("etag");
                response
                    .headers
                    .insert("content-type".into(), "text/html".into());
                response
                    .headers
                    .insert("content-range".into(), format!("bytes */{size}"));
            }
            Some(Ok((start, end))) => {
                response.status = 206;
                span = (start, end - start + 1);
                response.headers.insert(
                    "content-range".into(),
                    format!("bytes {start}-{end}/{size}"),
                );
            }
            None => {}
        }
    }
    if response.status == 200 {
        response
            .headers
            .insert("accept-ranges".into(), "bytes".into());
    }
    let length = if response.status == 416 {
        response.body.len()
    } else {
        span.1
    };
    if request.method == "GET" && response.status != 416 {
        match read(span.0, span.1) {
            Ok(body) => response.body = body,
            // The success headers are already set.
            Err(error) => return Ok(fail_body_response(response, &error)),
        }
    }
    response
        .headers
        .insert("content-length".into(), length.to_string());
    Ok(response)
}

impl Engine {
    fn attachment_response(
        &self,
        ctx: &Context,
        request: &Request,
        route: &super::Route,
    ) -> Result<Response> {
        let id = Id::new(route.id.as_slice());
        let lease = self.load_asset_id(ctx, &id)?;
        let file = lease.file();
        if lease.asset().format != crate::media::FormatId::MKV {
            return Err(super::not_found(format!("no attachments in {:?}", id)));
        }
        let extra = crate::mkv::read_extra(file.size(), |offset, buf| {
            let (n, _) = file.read_at(buf, offset);
            n == buf.len()
        });
        let attachment = extra
            .attachments
            .get(route.attachment_index)
            .ok_or_else(|| {
                super::not_found(format!("attachment {} of {:?}", route.attachment_index, id))
            })?;
        super::check_attachment_size(attachment.size_bytes)?;
        let mime = String::from_utf8_lossy(attachment.mime_type.as_bytes());
        let mime = super::attachment_mime(&mime);
        success_from_reader(
            request,
            attachment.size_bytes as usize,
            mime,
            |start, len| {
                let bytes = self
                    .counters
                    .read_at(
                        file,
                        (attachment.offset + start as i64) as u64,
                        len as u64,
                        true,
                        crate::media::READ_FLAG_ALLOW_EMPTY_READ,
                    )
                    .map_err(|err| {
                        if err.is(&crate::source::ERR_CHANGED) {
                            self.cache.invalidate(&id);
                            super::unavailable(format!("source changed while reading {:?}", id))
                        } else {
                            err
                        }
                    })?;
                if bytes.len() != len {
                    return Err(super::not_found(format!(
                        "attachment of {:?} is truncated",
                        id
                    )));
                }
                Ok(bytes)
            },
        )
    }
    fn dispatch_request(
        &self,
        ctx: &Context,
        path: &str,
    ) -> Result<(Vec<u8>, &'static str, (u64, u64))> {
        let route = super::parse_route(path)?;
        let transcode_token = route
            .tokens
            .as_ref()
            .is_some_and(|t| t.transcode.is_some() || t.audio_transcode.is_some());
        // One gate and one message for `-q` and `-qa`.
        if transcode_token && !self.transcode_enabled() {
            return Err(super::unsupported_transcode("transcoding is not enabled"));
        }
        let id = Id::new(route.id.as_slice());
        let lease = self.load_asset_id(ctx, &id)?;
        let asset = lease.asset();
        // The media window is reported with the body, from the same loaded
        // asset: a second load after the fact could see a different file and
        // would report a window for a request that failed.
        let mut window = (0, 0);
        // A Cues-loaded Matroska asset reads its timeline constants before a
        // request that needs its key-frame grid or its frames.
        if let Some(lazy) = &asset.mkv_lazy {
            let needs = match route.kind {
                Kind::HlsTs
                | Kind::HlsFmp4
                | Kind::HlsKeyFrame
                | Kind::DashFragment
                | Kind::DashWebmFragment => true,
                // A master names the I-frame playlist when there is a grid.
                Kind::HlsMaster | Kind::HlsIndex | Kind::HlsIframes => {
                    route.proto == super::Proto::HlsFmp4
                        || super::serve_tracks(
                            &route,
                            asset.format,
                            &asset.tracks,
                            &asset.subtitle_offer(),
                        )
                        .is_ok_and(|t| super::hls_segments_aligned(&route, &t))
                }
                _ => false,
            } || self.subtitle_needs_timeline(&route, asset);
            if needs {
                lazy.timeline(&self.counters, lease.file(), self.ignore_edit_list)?;
            }
            // The whole WebVTT document (DASH) waits for the embedded
            // subtitle build. Segments come from the windows read
            // (`segment_blocks`), and manifests and playlists from metadata.
            if route.kind == Kind::DashVtt {
                self.lazy_subtitles(&lease)?;
            }
        }
        let body = match route.kind {
            Kind::HlsMaster => Ok((
                self.hls_master_body(&route, asset)?,
                crate::hls::CONTENT_TYPE_M3U8,
            )),
            Kind::HlsIndex => Ok((
                self.hls_index_body(&route, asset)?,
                crate::hls::CONTENT_TYPE_M3U8,
            )),
            Kind::HlsIframes => Ok((
                self.iframe_body(&route, asset)?,
                crate::hls::CONTENT_TYPE_M3U8,
            )),
            Kind::HlsInit => self.init_body(InitMode::Hls, &route, asset),
            Kind::DashInit => self.init_body(InitMode::Dash, &route, asset),
            Kind::HlsFmp4 | Kind::DashFragment => {
                window = self.segment_window(&route, asset);
                self.fragment_body(&route, &lease)
            }
            // No window: a scrub is not a position.
            Kind::HlsKeyFrame => self.key_frame_body(&route, &lease),
            Kind::HlsTs => {
                // The window follows the resolved container, not the muxer: a
                // .ts URL on the hlsfmp4 location reports the aligned grid
                // while the body itself is muxed on the nominal one.
                window = self.segment_window(&route, asset);
                self.ts_body(&route, &lease)
            }
            Kind::DashManifest => Ok((
                self.dash_manifest_body(&route, asset)?,
                "application/dash+xml",
            )),
            Kind::DashWebmInit => self.webm_init_body(&route, asset),
            Kind::DashWebmFragment => {
                window = self.segment_window(&route, asset);
                self.webm_fragment_body(&route, &lease)
            }
            Kind::HlsVtt => self.subtitle_segment_body(&route, &lease),
            Kind::HlsAss => self.ass_segment_body(&route, &lease),
            Kind::HlsPgs => self.pgs_segment_body(&route, &lease),
            Kind::SubtitleAssHead => self.ass_head_body(&route, asset),
            Kind::DashVtt => self.subtitle_file_body(&route, asset),
            Kind::SubtitleAss => self.raw_subtitle_body(&route, &lease),
            Kind::HlsEncryptionKey => Err(super::bad_request("unidentified request")),
            Kind::DashTtml => {
                super::serve_tracks(&route, asset.format, &asset.tracks, &asset.subtitle_offer())?;
                Err(super::not_found("subtitles are not implemented yet (T9)"))
            }
            _ => Err(super::not_implemented("request is not implemented yet")),
        };
        body.map(|(body, content_type)| (body, content_type, window))
    }
    /// Serve one request, fire `OnRequest` and write the request line.
    ///
    /// A CORS preflight, another method and a malformed target get neither: no
    /// item was asked for. A route that does not parse gets only the line.
    pub fn handle_request(self: &std::sync::Arc<Self>, request: &Request) -> Response {
        // The request's reads stop when the request is cancelled (see
        // `source::with_read_context`).
        let (response, event) =
            crate::source::with_read_context(&request.context, || self.serve_request(request));
        if let Some(event) = event {
            if let Some(hook) = &self.on_request {
                hook(&event);
            }
            log_request_line(self.logger(), &request.method, &event);
        }
        response
    }
    fn serve_request(
        self: &std::sync::Arc<Self>,
        request: &Request,
    ) -> (Response, Option<super::RequestEvent>) {
        let started = std::time::Instant::now();
        // A malformed percent escape is not a route error: no item was parsed,
        // so no hook event is emitted.
        if super::invalid_percent_escape(&request.path) {
            return (bad_request_target(), None);
        }
        if request.method == "OPTIONS"
            && !request.header("origin").is_empty()
            && !request.header("access-control-request-method").is_empty()
        {
            let mut response = Response {
                status: 204,
                ..Default::default()
            };
            for (name, value) in [
                ("access-control-allow-origin", "*"),
                ("access-control-allow-methods", "GET, HEAD, OPTIONS"),
                ("access-control-max-age", "86400"),
                ("vary", "Access-Control-Request-Headers"),
            ] {
                response.headers.insert(name.into(), value.into());
            }
            let headers = String::from_utf8_lossy(request.header("access-control-request-headers"));
            response.headers.insert(
                "access-control-allow-headers".into(),
                if headers.is_empty() {
                    "Range, If-None-Match, If-Range, Authorization".to_string()
                } else {
                    headers.into_owned()
                },
            );
            return (response, None);
        }
        if request.method != "GET" && request.method != "HEAD" {
            return (
                error_response(&super::bad_request("method not allowed")).with_status(405),
                None,
            );
        }
        let route = match super::parse_route(&request.path) {
            Ok(route) => route,
            // No item ID was parsed, so there is nothing to report: a hook
            // event with an empty ID would be noise, not an observation.
            // The request line still goes out, with the error's status.
            Err(error) => {
                let mut response = error_response(&error);
                // The event reports 0 bytes although the page goes out.
                if request.method == "HEAD" {
                    response.body.clear();
                }
                let event = super::RequestEvent {
                    status: response.status,
                    duration: started.elapsed(),
                    err: Some(error),
                    ..Default::default()
                };
                log_request_line(self.logger(), &request.method, &event);
                return (response, None);
            }
        };
        let id = Id::new(route.id.as_slice());
        let kind = super::request_kind(route.kind).to_string();
        let segment = if kind == "segment" {
            route
                .tokens
                .as_ref()
                .map_or(0, |t| i64::from(t.segment_index) + 1)
        } else {
            0
        };
        let has_range = !request.header("range").is_empty();
        let mut response = if let Some(authorizer) = self.authorizer.clone() {
            let auth_request = super::AuthorizerRequest {
                method: request.method.clone(),
                path: super::percent_decode(&request.path),
                query: request.query.clone(),
                headers: request.headers.clone(),
            };
            match authorizer(&auth_request, &id) {
                Ok(()) => self.dispatch_parsed(request, &route),
                Err(error) => deny_response(&error),
            }
        } else {
            self.dispatch_parsed(request, &route)
        };
        // An error *caused by the request's own context* is not a server error:
        // the client went away, so nothing is written.
        let context_error = request.context.err();
        if let Some(context_error) = context_error {
            if response
                .status_error
                .as_ref()
                .is_some_and(|err| err.is(&context_error))
            {
                response = cancelled_response(&context_error);
            }
        }
        // The event of an error page has the byte count of the page, even for
        // HEAD, while a success HEAD reports 0. A `fail_body` page also reports
        // 0.
        let intended = response.body.len() as i64;
        if request.method == "HEAD" {
            response.body.clear();
        }
        let bytes = if response.cancelled || response.fail_body {
            0
        } else if response.status_error.is_some() {
            intended
        } else {
            response.body.len() as i64
        };
        let (start_ms, end_ms) = if response.cancelled {
            (0, 0)
        } else {
            (response.start_ms, response.end_ms)
        };
        let event = super::RequestEvent {
            id,
            kind,
            segment,
            status: if response.cancelled {
                0
            } else {
                response.status
            },
            bytes,
            range: has_range,
            start_ms,
            end_ms,
            duration: started.elapsed(),
            err: response.status_error.clone(),
        };
        (response, Some(event))
    }
    fn dispatch_parsed(
        self: &std::sync::Arc<Self>,
        request: &Request,
        route: &super::Route,
    ) -> Response {
        if route
            .tokens
            .as_ref()
            .is_some_and(|t| t.transcode.is_some() || t.audio_transcode.is_some())
            && matches!(
                route.kind,
                Kind::HlsMaster | Kind::HlsIndex | Kind::HlsTs | Kind::HlsFmp4 | Kind::HlsInit
            )
        {
            return self.handle_transcode_route(request, route);
        }
        if route.kind == Kind::Attachment {
            return match self.attachment_response(request.context(), request, route) {
                Ok(response) => response,
                Err(error) => error_response(&error),
            };
        }
        match self.dispatch_request(request.context(), &request.path) {
            Ok((body, content_type, (start_ms, end_ms))) => {
                let mut response = success(request, body, content_type);
                response.start_ms = start_ms;
                response.end_ms = end_ms;
                response
            }
            Err(error) => error_response(&error),
        }
    }
}

/// log_request_line writes the one line per request. A request the client
/// cancelled (status 0) got no response and gets no line. The attributes carry
/// no URL, token, query, storage identifier or request body.
fn log_request_line(
    logger: &crate::transcode::log::Logger,
    method: &str,
    event: &super::RequestEvent,
) {
    use crate::transcode::log::{attr, attr_bytes, attr_duration, attr_int};
    if event.status == 0 {
        return;
    }
    let mut attrs = format!(
        "{} {} {} {} {} {}",
        attr("method", method),
        attr_bytes("id", event.id.as_bytes()),
        attr("kind", &event.kind),
        attr_int("status", i64::from(event.status)),
        attr_int("bytes", event.bytes),
        attr_duration("duration", event.duration)
    );
    if event.segment > 0 {
        attrs.push_str(&format!(" {}", attr_int("segment", event.segment)));
    }
    if event.range {
        attrs.push_str(" range=true");
    }
    if let Some(error) = &event.err {
        attrs.push(' ');
        attrs.push_str(&attr("err", error.message()));
    }
    match request_level(event.status) {
        "ERROR" => logger.error("video: request", &attrs),
        "INFO" => logger.info("video: request", &attrs),
        _ => logger.debug("video: request", &attrs),
    }
}

/// request_level maps a finished request to its log level: 2xx and 304 are
/// Debug, 4xx Info, 5xx Error.
pub(crate) fn request_level(status: u16) -> &'static str {
    match status {
        500.. => "ERROR",
        400.. => "INFO",
        _ => "DEBUG",
    }
}

/// deny answers an Authorizer refusal with a short status text and no
/// WWW-Authenticate (the media server owns the challenge). The Authorizer's
/// message is deliberately not echoed: it may describe storage or credentials.
fn deny_response(error: &crate::error::Error) -> Response {
    use crate::source;
    use crate::verr;
    let code = if error.is(&verr::ERR_UNAUTHORIZED) {
        401
    } else if error.is(&verr::ERR_FORBIDDEN) {
        403
    } else if error.is(&source::ERR_NOT_FOUND) {
        404
    } else {
        500
    };
    let text = status_text(code);
    let status_error = super::retryable(code, 0, text);
    let mut response = error_response(&status_error);
    response.status_error = Some(error.clone());
    response
}

/// The status text for the codes of an Authorizer refusal.
fn status_text(code: u16) -> &'static str {
    match code {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        416 => "Requested Range Not Satisfiable",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}
impl Engine {
    fn handle_transcode_route(
        self: &std::sync::Arc<Self>,
        request: &Request,
        route: &super::Route,
    ) -> Response {
        if !self.transcode_enabled() {
            return error_response(&super::unsupported_transcode("transcoding is not enabled"));
        }
        if let Some(refused) = self.conversion_refused(&request.viewer) {
            return error_response(&refused);
        }
        let id = Id::new(route.id.as_slice());
        let lease = match self.load_asset_id(request.context(), &id) {
            Ok(lease) => lease,
            Err(err) => return error_response(&err),
        };
        let audio = route
            .tokens
            .as_ref()
            .is_some_and(|t| t.audio_transcode.is_some());
        match route.kind {
            Kind::HlsMaster => {
                let video = route.tokens.as_ref().is_some_and(|t| t.transcode.is_some());
                let body = if audio && !video {
                    self.audio_master_body(route, &lease)
                } else {
                    self.transcode_master_body(route, &lease)
                };
                match body {
                    Ok(body) => success(request, body, crate::hls::CONTENT_TYPE_M3U8),
                    Err(err) => error_response(&err),
                }
            }
            Kind::HlsIndex => {
                let body = if audio {
                    self.audio_index_body(route, &lease)
                } else {
                    self.transcode_index_body(route, &lease)
                };
                match body {
                    Ok(body) => success(request, body, crate::hls::CONTENT_TYPE_M3U8),
                    Err(err) => error_response(&err),
                }
            }
            Kind::HlsTs | Kind::HlsFmp4 | Kind::HlsInit => {
                let filler = Filler::new(&self.fillers, request, route.kind);
                let waiting = || filler.send();
                match self.transcode_segment_body(request, route, &lease, &waiting) {
                    Ok((body, (start_ms, end_ms))) => {
                        let mut response = filler.answer(body);
                        response.start_ms = start_ms;
                        response.end_ms = end_ms;
                        response
                    }
                    Err(err) => error_response(&err),
                }
            }
            _ => error_response(&super::not_found(
                "transcoding is not supported for this request",
            )),
        }
    }
}

/// One piece for [`Request::on_wait`].
pub(super) fn waiting_response(content_type: &str, piece: Vec<u8>) -> Response {
    let mut response = Response {
        status: 200,
        body: piece,
        ..Default::default()
    };
    for (name, value) in [
        ("access-control-allow-origin", "*"),
        ("content-type", content_type),
        // nginx else keeps the pieces until the segment is there.
        ("x-accel-buffering", "no"),
    ] {
        response.headers.insert(name.into(), value.into());
    }
    response
}
/// A 416 for generated bytes: `size` of them.
pub(super) fn range_refused(size: usize) -> Response {
    let mut response = Response {
        status: 416,
        body: RANGE_ERROR.to_vec(),
        status_error: Some(super::range_not_satisfiable()),
        ..Default::default()
    };
    for (name, value) in [
        ("access-control-allow-origin", "*".into()),
        ("content-type", "text/html".into()),
        ("content-range", format!("bytes */{size}")),
        ("content-length", RANGE_ERROR.len().to_string()),
    ] {
        response.headers.insert(name.into(), value);
    }
    response
}
/// generated_response serves generated bytes the way http.ServeContent does:
/// HEAD, Range, Content-Length and CORS, but no validator because the bytes are
/// not reproducible across runs.
pub(super) fn generated_response(request: &Request, body: Vec<u8>, content_type: &str) -> Response {
    let size = body.len();
    let mut response = Response {
        status: 200,
        ..Default::default()
    };
    response
        .headers
        .insert("access-control-allow-origin".into(), "*".into());
    response
        .headers
        .insert("content-type".into(), content_type.into());
    let mut span = (0, size);
    if request.method == "GET" && !request.header("range").is_empty() {
        let range = request
            .header_str("range")
            .and_then(|r| single_range(r, size));
        match range {
            Some(Err(())) => return range_refused(size),
            Some(Ok((start, end))) => {
                response.status = 206;
                span = (start, end - start + 1);
                response.headers.insert(
                    "content-range".into(),
                    format!("bytes {start}-{end}/{size}"),
                );
            }
            None => {}
        }
    }
    if request.method == "GET" {
        response.body = body[span.0..span.0 + span.1].to_vec();
    }
    response
        .headers
        .insert("accept-ranges".into(), "bytes".into());
    response
        .headers
        .insert("content-length".into(), span.1.to_string());
    response
}

impl Response {
    fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn attachment_reads_only_the_selected_payload() {
        let Some(corpus) = std::env::var_os("VOD_TEST_CORPUS") else {
            return;
        };
        let engine = std::sync::Arc::new(
            Engine::new(
                Arc::new(crate::source::DirSource::new(
                    corpus.to_string_lossy().into_owned(),
                )),
                4000,
            )
            .unwrap(),
        );
        let mut request = Request {
            method: "HEAD".into(),
            path: "/hls/avc_aac_meta.mkv/attachment-0".into(),
            ..Default::default()
        };
        let response = engine.handle_request(&request);
        assert_eq!(response.status, 200);
        engine.counters.reset();
        assert_eq!(engine.handle_request(&request).status, 200);
        assert_eq!(engine.counters.read_bytes().1, 0);
        request.method = "GET".into();
        request.headers.insert("range", "bytes=1-12");
        let response = engine.handle_request(&request);
        assert_eq!((response.status, response.body.len()), (206, 12));
        assert_eq!(engine.counters.read_bytes().1, 12);
        request.headers.insert("if-none-match", "*");
        assert_eq!(engine.handle_request(&request).status, 304);
        assert_eq!(engine.counters.read_bytes().1, 12);
    }
}
