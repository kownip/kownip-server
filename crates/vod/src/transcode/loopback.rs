//! The two halves of one transcode run
//! on 127.0.0.1, the source file ffmpeg reads (GET with Range) and the segments
//! ffmpeg uploads (PUT). ffmpeg reaches vod only through this listener, so every
//! byte it reads still goes through File::read_at under the caller's lease, and
//! every segment it writes is handed to vod's own storage.
//!
//! Why there are no timeouts past the header read: ffmpeg is paused with SIGSTOP
//! while its run is ahead of the viewer, and it keeps its input and upload
//! connections open for the whole pause. A timer on either side would close them
//! under a process that cannot notice, so connections end only when their run is
//! unregistered or the server is closed.
//!
//! Only a request head is bounded, see [`HEADER_READ_TIMEOUT`].

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context as TaskContext, Poll};
use std::time::SystemTime;

use bytes::{Buf, Bytes};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Either, Full};
use hyper::body::{Body, Frame, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;

use crate::error::Error;
use crate::gotime::Time;
use crate::source::File;

/// maxUpload bounds one segment. A 4 s 1080p segment at the top bitrate is far
/// below it; the bound stops a runaway upload from filling the disk.
pub const MAX_UPLOAD: u64 = 64 << 20;

/// The name ffmpeg posts its `-progress` report to, one request that lasts as
/// long as the process.
pub const PROGRESS: &str = "progress";

/// How long a client has to send a request head. Past the head there is no
/// read, write or idle timeout at all, because a paused ffmpeg holds both
/// connections open and cannot answer a timer (see the module docs).
pub const HEADER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// UploadFunc receives one finished upload for a run. name is the last path
/// element ("seg-12.ts", "ffmpeg.m3u8"). body is the request body; it fails with
/// an error if the upload ends early. The returned status is written back.
pub type UploadFunc = Arc<dyn Fn(&str, &mut dyn Read) -> i32 + Send + Sync>;

/// Run holds the two URLs ffmpeg is given for one run.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub input_url: String,
    pub output_base: String,
}

/// entry is one registered run. inflight and conns are how unregister knows
/// that no request for the run is still reading or uploading, and which
/// connections to close once it is not.
struct Entry {
    file: Arc<dyn File>,
    mod_time: Time,
    on_upload: Option<UploadFunc>,

    inflight: Mutex<usize>,
    inflight_cv: Condvar,
    /// The run's connections, so unregister can close them once no request is
    /// in flight. Only `acquire` holds the entries lock and this one at the
    /// same time, and always in that order; `unregister` and `close` take it
    /// with no other lock held.
    conns: Mutex<Option<HashSet<u64>>>,
    once: Mutex<OnceState>,
    once_cv: Condvar,
}

#[derive(PartialEq, Eq)]
enum OnceState {
    Pending,
    Running,
    Done,
}

/// Server is the loopback listener shared by all runs.
pub struct Server {
    addr: SocketAddr,
    state: Arc<State>,
    stop: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

struct State {
    closed: AtomicBool,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    conns: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    next_conn: AtomicU64,
}

/// Guard that keeps the run pinned until the response body is done.
struct Inflight {
    entry: Arc<Entry>,
}

impl Drop for Inflight {
    fn drop(&mut self) {
        let mut n = self.entry.inflight.lock().unwrap();
        *n -= 1;
        self.entry.inflight_cv.notify_all();
    }
}

struct ChannelBody {
    rx: mpsc::Receiver<Result<Frame<Bytes>, std::convert::Infallible>>,
    _guard: Inflight,
}

impl Body for ChannelBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.rx.poll_recv(cx)
    }
}

type BodyBox = BoxBody<Bytes, std::convert::Infallible>;

fn boxed(body: ChannelBody) -> BodyBox {
    body.boxed()
}

fn full(bytes: Vec<u8>) -> BodyBox {
    Full::new(Bytes::from(bytes))
        .map_err(|never| match never {})
        .boxed()
}

impl Server {
    /// New starts a listener on 127.0.0.1 with an ephemeral port, with the
    /// default logger.
    pub fn new() -> Result<Server, Error> {
        Server::new_with_logger(crate::transcode::log::Logger::default())
    }

    /// `new` with the embedder's logger.
    pub fn new_with_logger(logger: crate::transcode::log::Logger) -> Result<Server, Error> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| Error::new(format!("loopback: listen: {}", e)))?;
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let state = Arc::new(State {
            closed: AtomicBool::new(false),
            entries: Mutex::new(HashMap::new()),
            conns: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
        });
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let accept_state = state.clone();
        let serve_addr = addr;
        let join = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("loopback runtime");
            rt.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(l) => l,
                    Err(error) => {
                        logger.error(
                            "loopback: serve",
                            &crate::transcode::log::attr("err", &error.to_string()),
                        );
                        return;
                    }
                };
                // `accept_error` decides between a retry and the end.
                let mut backoff = std::time::Duration::ZERO;
                tokio::pin!(stop_rx);
                loop {
                    tokio::select! {
                        _ = &mut stop_rx => break,
                        accepted = listener.accept() => {
                            let (stream, _) = match accepted {
                                Ok(v) => v,
                                Err(error) => {
                                    let Some(next) =
                                        accept_error(backoff, &error, serve_addr, &logger)
                                    else {
                                        break;
                                    };
                                    backoff = next;
                                    tokio::time::sleep(backoff).await;
                                    continue;
                                }
                            };
                            backoff = std::time::Duration::ZERO;
                            let id = accept_state.next_conn.fetch_add(1, Ordering::SeqCst);
                            let st = accept_state.clone();
                            let handle = tokio::spawn(async move {
                                serve_connection(stream, id, st.clone()).await;
                                st.conns.lock().unwrap().remove(&id);
                            });
                            accept_state.conns.lock().unwrap().insert(id, handle.abort_handle());
                        }
                    }
                }
            });
        });
        Ok(Server {
            addr,
            state,
            stop: Mutex::new(Some(stop_tx)),
            join: Mutex::new(Some(join)),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    #[cfg(test)]
    pub fn addr_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Register makes f readable at a fresh token and sends its uploads to
    /// on_upload. The caller keeps its File lease until the returned function has
    /// run. After close, register returns a zero Run and a function that does
    /// nothing.
    pub fn register(
        &self,
        file: Arc<dyn File>,
        mod_time: Time,
        on_upload: Option<UploadFunc>,
    ) -> (Run, Box<dyn Fn() + Send + Sync>) {
        let token = random_token();
        let entry = Arc::new(Entry {
            file,
            mod_time,
            on_upload,
            inflight: Mutex::new(0),
            inflight_cv: Condvar::new(),
            conns: Mutex::new(Some(HashSet::new())),
            once: Mutex::new(OnceState::Pending),
            once_cv: Condvar::new(),
        });
        {
            let mut entries = self.state.entries.lock().unwrap();
            if self.state.closed.load(Ordering::SeqCst) {
                return (Run::default(), Box::new(|| {}));
            }
            entries.insert(token.clone(), entry.clone());
        }
        let base = format!("http://{}", self.addr);
        let run = Run {
            input_url: format!("{}/in/{}", base, token),
            output_base: format!("{}/out/{}", base, token),
        };
        let state = self.state.clone();
        let unregister_token = token;
        let unregister_entry = entry;
        let once = move || unregister(&state, &unregister_token, &unregister_entry);
        (run, Box::new(once))
    }

    /// Close stops the listener, closes every connection and waits for the
    /// requests that were in flight.
    pub fn close(&self) -> Result<(), Error> {
        if self.state.closed.swap(true, Ordering::SeqCst) {
            // Already closed; wait for the first close to finish so that later
            // callers observe the same post-conditions.
            let mut join = self.join.lock().unwrap();
            if let Some(handle) = join.take() {
                let _ = handle.join();
            }
            return Ok(());
        }
        let entries = {
            let mut guard = self.state.entries.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        if let Some(stop) = self.stop.lock().unwrap().take() {
            let _ = stop.send(());
        }
        // http.Server.Close closes every connection: abort the connection tasks
        // so their handlers and body streams end.
        let conns: Vec<_> = self
            .state
            .conns
            .lock()
            .unwrap()
            .drain()
            .map(|(_, h)| h)
            .collect();
        for h in conns {
            h.abort();
        }
        if let Some(handle) = self.join.lock().unwrap().take() {
            let _ = handle.join();
        }
        for (token, entry) in entries {
            unregister(&self.state, &token, &entry);
        }
        Ok(())
    }
}

/// One `TcpListener::accept` failure. A *temporary* error is logged and retried
/// with a 5 ms..1 s doubling backoff; a permanent one is logged and ends the
/// loop. Returns the next backoff to retry after, or `None` when the accept
/// loop must stop.
fn accept_error(
    backoff: std::time::Duration,
    error: &std::io::Error,
    addr: SocketAddr,
    logger: &crate::transcode::log::Logger,
) -> Option<std::time::Duration> {
    let text = format!("accept tcp {addr}: {error}");
    if !temporary_accept_error(error) {
        logger.error(
            "loopback: serve",
            &crate::transcode::log::attr("err", &text),
        );
        return None;
    }
    let next = if backoff.is_zero() {
        std::time::Duration::from_millis(5)
    } else {
        (backoff * 2).min(std::time::Duration::from_secs(1))
    };
    logger.error(
        &format!("http: Accept error: {text}; retrying in {next:?}"),
        "",
    );
    Some(next)
}

/// Whether an accept error can go away (see [`accept_error`]). A platform
/// without these errno values falls back to the portable `ErrorKind` words.
fn temporary_accept_error(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    if matches!(
        error.kind(),
        ErrorKind::Interrupted
            | ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
    ) {
        return true;
    }
    #[cfg(unix)]
    if let Some(raw) = error.raw_os_error() {
        let errno = rustix::io::Errno::from_raw_os_error(raw);
        return errno == rustix::io::Errno::MFILE || errno == rustix::io::Errno::NFILE;
    }
    false
}

fn random_token() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    } else {
        // Fall back to a time- and address-derived token; uniqueness is all the
        // tests need.
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut x = now as u64 ^ (now >> 64) as u64;
        for pair in b.chunks_mut(8) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            pair.copy_from_slice(&x.to_le_bytes()[..pair.len()]);
        }
    }
    let mut s = String::with_capacity(32);
    for byte in b {
        s.push_str(&format!("{:02x}", byte));
    }
    s
}

/// unregister removes the run so that new requests get 404, waits for the
/// requests already in flight, and then closes the run's connections. Concurrent
/// callers wait for the first one to finish, so when any call returns no upload
/// for the run can arrive later.
fn unregister(state: &State, token: &str, entry: &Arc<Entry>) {
    {
        let mut once = entry.once.lock().unwrap();
        match *once {
            OnceState::Done => return,
            OnceState::Running => {
                while *once != OnceState::Done {
                    once = entry.once_cv.wait(once).unwrap();
                }
                return;
            }
            OnceState::Pending => *once = OnceState::Running,
        }
    }
    {
        let mut entries = state.entries.lock().unwrap();
        if entries.get(token).is_some_and(|e| Arc::ptr_eq(e, entry)) {
            entries.remove(token);
        }
    }
    {
        // Wait until no handler for this run is reading or uploading.
        let mut n = entry.inflight.lock().unwrap();
        while *n > 0 {
            n = entry.inflight_cv.wait(n).unwrap();
        }
    }
    let conns = {
        let mut guard = entry.conns.lock().unwrap();
        guard.take()
    };
    if let Some(conns) = conns {
        let global = state.conns.lock().unwrap();
        for id in conns {
            if let Some(h) = global.get(&id) {
                h.abort();
            }
        }
    }
    let mut once = entry.once.lock().unwrap();
    *once = OnceState::Done;
    entry.once_cv.notify_all();
}

/// acquire looks up the run for token and pins it until the returned guard is
/// dropped. Taking the inflight count under the entries lock is what makes
/// unregister's wait safe: no request can join a run after it has been removed.
fn acquire(state: &State, conn_id: u64, token: &str) -> Option<Inflight> {
    let entries = state.entries.lock().unwrap();
    let entry = entries.get(token)?.clone();
    *entry.inflight.lock().unwrap() += 1;
    {
        let mut conns = entry.conns.lock().unwrap();
        if let Some(list) = conns.as_mut() {
            list.insert(conn_id);
        }
    }
    Some(Inflight { entry })
}

/// A connection whose uploads all arrive, whoever still reads the answers. ffmpeg sends
/// its last segment and playlist without waiting for the answers before them, and exits.
/// An answer then fails to go out, and a server that closes the connection on that drops
/// the requests it has not read yet: the film ends one segment early. A failed answer to
/// an upload is dropped instead, and the connection ends where ffmpeg's bytes do.
struct Conn {
    stream: tokio::net::TcpStream,
    /// The last request was an upload. A dead reader of the source still ends its connection.
    uploads: Arc<AtomicBool>,
}

impl Conn {
    fn answered<T>(&self, sent: Poll<std::io::Result<T>>, unread: T) -> Poll<std::io::Result<T>> {
        match sent {
            Poll::Ready(Err(_)) if self.uploads.load(Ordering::SeqCst) => Poll::Ready(Ok(unread)),
            sent => sent,
        }
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let sent = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.answered(sent, buf.len())
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let sent = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.answered(sent, bufs.iter().map(|b| b.len()).sum())
    }
    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<std::io::Result<()>> {
        let sent = Pin::new(&mut self.stream).poll_flush(cx);
        self.answered(sent, ())
    }
    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

async fn serve_connection(stream: tokio::net::TcpStream, conn_id: u64, state: Arc<State>) {
    let uploads = Arc::new(AtomicBool::new(false));
    let io = hyper_util::rt::TokioIo::new(Conn {
        stream,
        uploads: uploads.clone(),
    });
    let service = service_fn(move |req: Request<Incoming>| {
        let upload = req.method() == hyper::Method::PUT && req.uri().path().starts_with("/out/");
        uploads.store(upload, Ordering::SeqCst);
        let answer = handle_request(state.clone(), conn_id, req);
        // In a task: hyper drops the answer of a connection that ended, at worst before it
        // ever polled it, and the last upload is taken in all the same.
        let answer = if upload {
            Either::Left(tokio::spawn(answer))
        } else {
            Either::Right(answer)
        };
        async move {
            match answer {
                Either::Left(task) => task.await.map_err(std::io::Error::other),
                Either::Right(answer) => Ok(answer.await),
            }
        }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .title_case_headers(true)
        // `header_read_timeout` needs a timer; `hyper` alone has no runtime
        // clock.
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        .serve_connection(io, service)
        .await;
}

async fn handle_request(
    state: Arc<State>,
    conn_id: u64,
    req: Request<Incoming>,
) -> Response<BodyBox> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    if let Some(token) = path.strip_prefix("/in/") {
        if token.is_empty() || token.contains('/') {
            return not_found();
        }
        return serve_input(state, conn_id, token, req).await;
    }
    if let Some(rest) = path.strip_prefix("/out/") {
        let Some((token, name)) = rest.split_once('/') else {
            return not_found();
        };
        if token.is_empty() || name.is_empty() || name.contains('/') {
            return not_found();
        }
        return serve_output(state, conn_id, token, name, method, req).await;
    }
    not_found()
}

fn not_found() -> Response<BodyBox> {
    let mut r = Response::new(full(b"404 page not found\n".to_vec()));
    *r.status_mut() = StatusCode::NOT_FOUND;
    r.headers_mut()
        .insert("content-type", "text/plain; charset=utf-8".parse().unwrap());
    r.headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    r
}

fn method_not_allowed(allow: &str) -> Response<BodyBox> {
    let mut r = Response::new(full(b"method not allowed\n".to_vec()));
    *r.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
    r.headers_mut().insert("allow", allow.parse().unwrap());
    r.headers_mut()
        .insert("content-type", "text/plain; charset=utf-8".parse().unwrap());
    r.headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    r
}

async fn serve_input(
    state: Arc<State>,
    conn_id: u64,
    token: &str,
    req: Request<Incoming>,
) -> Response<BodyBox> {
    if req.method() != hyper::Method::GET && req.method() != hyper::Method::HEAD {
        return method_not_allowed("GET, HEAD");
    }
    let Some(guard) = acquire(&state, conn_id, token) else {
        return not_found();
    };
    let file = guard.entry.file.clone();
    let mod_time = guard.entry.mod_time;
    let size = file.size().max(0) as u64;

    let range = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut status = StatusCode::OK;
    let mut start = 0u64;
    let mut content_range = String::new();
    let mut payload_len = size;
    if let Some(range) = range {
        match single_range(&range, size) {
            Some(Err(())) => {
                let body = b"<html>\r\n<head><title>416 Requested Range Not Satisfiable</title></head>\r\n<body><center><h1>416 Requested Range Not Satisfiable</h1>cannot satisfy the requested byte range</center></body>\r\n</html>\r\n";
                let mut r = Response::new(full(body.to_vec()));
                *r.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                r.headers_mut()
                    .insert("content-type", "text/html; charset=utf-8".parse().unwrap());
                r.headers_mut().insert(
                    "content-range",
                    format!("bytes */{}", size).parse().unwrap(),
                );
                r.headers_mut()
                    .insert("content-length", body.len().to_string().parse().unwrap());
                return r;
            }
            Some(Ok((s, e))) => {
                status = StatusCode::PARTIAL_CONTENT;
                start = s;
                let end = e;
                payload_len = end - start + 1;
                content_range = format!("bytes {}-{}/{}", start, end, size);
            }
            None => {}
        }
    }
    let head = req.method() == hyper::Method::HEAD;
    let (tx, rx) = mpsc::channel::<Result<Frame<Bytes>, std::convert::Infallible>>(4);
    if !head && payload_len > 0 {
        let file = file.clone();
        tokio::task::spawn_blocking(move || {
            let mut off = start as i64;
            let mut remaining = payload_len;
            while remaining > 0 {
                let n = remaining.min(64 * 1024) as usize;
                let mut buf = vec![0u8; n];
                let (got, err) = file.read_at(&mut buf, off);
                if got > 0 {
                    buf.truncate(got);
                    if tx.blocking_send(Ok(Frame::data(Bytes::from(buf)))).is_err() {
                        break;
                    }
                    off += got as i64;
                    remaining -= got as u64;
                }
                if err.is_some() || got == 0 {
                    break;
                }
            }
        });
    } else {
        drop(tx);
    }
    let mut r = Response::new(boxed(ChannelBody { rx, _guard: guard }));
    *r.status_mut() = status;
    r.headers_mut()
        .insert("accept-ranges", "bytes".parse().unwrap());
    r.headers_mut()
        .insert("content-length", payload_len.to_string().parse().unwrap());
    if !content_range.is_empty() {
        r.headers_mut()
            .insert("content-range", content_range.parse().unwrap());
    }
    let _ = mod_time;
    r
}

async fn serve_output(
    state: Arc<State>,
    conn_id: u64,
    token: &str,
    name: &str,
    method: hyper::Method,
    req: Request<Incoming>,
) -> Response<BodyBox> {
    match method {
        hyper::Method::PUT => {}
        hyper::Method::POST if name == PROGRESS => {}
        hyper::Method::DELETE => {
            if acquire(&state, conn_id, token).is_none() {
                return not_found();
            }
            let mut r = Response::new(full(Vec::new()));
            *r.status_mut() = StatusCode::NO_CONTENT;
            return r;
        }
        _ => return method_not_allowed("PUT, DELETE"),
    }
    let Some(guard) = acquire(&state, conn_id, token) else {
        return not_found();
    };
    let entry = guard.entry.clone();
    let on_upload = entry.on_upload.clone();
    let too_big = Arc::new(AtomicBool::new(false));
    let body = req.into_body();
    let (tx, rx) = mpsc::channel::<BodyChunk>(4);
    let feeder_too_big = too_big.clone();
    tokio::spawn(feed_body(body, tx, feeder_too_big));
    let name = name.to_string();
    let status = tokio::task::spawn_blocking(move || {
        let Some(on_upload) = on_upload else {
            // A run registered without an upload callback is a read-only run.
            return 400;
        };
        let mut reader = BodyReader {
            rx,
            rest: Bytes::new(),
        };
        let status = on_upload(&name, &mut reader);
        drop(guard);
        status
    })
    .await
    .unwrap_or(500);
    let mut status = status;
    if too_big.load(Ordering::SeqCst) {
        status = 413u16 as i32;
    }
    if !(100..=999).contains(&status) {
        status = 500;
    }
    let mut r = Response::new(full(Vec::new()));
    *r.status_mut() =
        StatusCode::from_u16(status as u16).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    r
}

enum BodyChunk {
    Data(Bytes),
    Truncated(Error),
    TooBig,
}

async fn feed_body(mut body: Incoming, tx: mpsc::Sender<BodyChunk>, too_big: Arc<AtomicBool>) {
    let mut total: u64 = 0;
    loop {
        match body.frame().await {
            None => break,
            Some(Ok(frame)) => {
                let Ok(data) = frame.into_data() else {
                    continue;
                };
                total += data.len() as u64;
                if total > MAX_UPLOAD {
                    let allowed = data.len() as u64 - (total - MAX_UPLOAD);
                    if allowed > 0 {
                        let _ = tx
                            .send(BodyChunk::Data(data.slice(..allowed as usize)))
                            .await;
                    }
                    too_big.store(true, Ordering::SeqCst);
                    let _ = tx.send(BodyChunk::TooBig).await;
                    // http.MaxBytesReader leaves the rest of the body unread.
                    return;
                }
                if tx.send(BodyChunk::Data(data)).await.is_err() {
                    return;
                }
            }
            Some(Err(err)) => {
                let _ = tx
                    .send(BodyChunk::Truncated(Error::new(err.to_string())))
                    .await;
                return;
            }
        }
    }
}

struct BodyReader {
    rx: mpsc::Receiver<BodyChunk>,
    rest: Bytes,
}

impl Read for BodyReader {
    fn read(&mut self, p: &mut [u8]) -> std::io::Result<usize> {
        if !self.rest.is_empty() {
            let n = p.len().min(self.rest.len());
            p[..n].copy_from_slice(&self.rest[..n]);
            self.rest.advance(n);
            return Ok(n);
        }
        match self.rx.blocking_recv() {
            None => Ok(0),
            Some(BodyChunk::Data(data)) => {
                let n = p.len().min(data.len());
                p[..n].copy_from_slice(&data[..n]);
                self.rest = data.slice(n..);
                Ok(n)
            }
            Some(BodyChunk::TooBig) => Err(std::io::Error::other("http: request body too large")),
            Some(BodyChunk::Truncated(err)) => Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                err.message(),
            )),
        }
    }
}

/// A single byte range from a Range header. None means ignore; Err means
/// unsatisfiable.
fn single_range(header: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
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
        let n: u64 = last.parse().ok()?;
        if n == 0 {
            return None;
        }
        return Some(Ok((len.saturating_sub(n), len - 1)));
    }
    let start: u64 = first.parse().ok()?;
    if start >= len {
        return Some(Err(()));
    }
    if last.is_empty() {
        return Some(Ok((start, len - 1)));
    }
    let end: u64 = match last.parse() {
        Ok(n) => n,
        Err(_) => return Some(Err(())),
    };
    if end < start {
        return Some(Err(()));
    }
    Some(Ok((start, end.min(len - 1))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::sync::Mutex as StdMutex;

    struct BytesFile(Vec<u8>);
    impl File for BytesFile {
        fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
            if off < 0 || off as usize >= self.0.len() {
                return (0, Some(crate::error::EOF.clone()));
            }
            let n = buf.len().min(self.0.len() - off as usize);
            buf[..n].copy_from_slice(&self.0[off as usize..off as usize + n]);
            if n < buf.len() {
                return (n, Some(crate::error::EOF.clone()));
            }
            (n, None)
        }
        fn close(&self) -> crate::error::Result<()> {
            Ok(())
        }
        fn size(&self) -> i64 {
            self.0.len() as i64
        }
        fn mod_time(&self) -> Time {
            Time::zero()
        }
        fn version(&self) -> String {
            format!("{}", self.0.len())
        }
    }

    struct Collector {
        data: StdMutex<HashMap<String, Vec<u8>>>,
        errs: StdMutex<HashMap<String, String>>,
    }
    impl Collector {
        fn new() -> Arc<Collector> {
            Arc::new(Collector {
                data: StdMutex::new(HashMap::new()),
                errs: StdMutex::new(HashMap::new()),
            })
        }
        fn upload(&self, name: &str, body: &mut dyn Read) -> i32 {
            let mut buf = Vec::new();
            let err = body.read_to_end(&mut buf).err();
            self.data.lock().unwrap().insert(name.into(), buf);
            if let Some(err) = err {
                self.errs
                    .lock()
                    .unwrap()
                    .insert(name.into(), err.to_string());
                return 500;
            }
            200
        }
        fn get(&self, name: &str) -> Option<Vec<u8>> {
            self.data.lock().unwrap().get(name).cloned()
        }
    }

    fn server() -> Server {
        Server::new().unwrap()
    }

    /// ffmpeg's end of a run: it sends its last uploads without reading an answer, and it is
    /// gone before the server answers the first. Every upload still arrives whole.
    #[test]
    fn the_uploads_of_an_encoder_that_exited_all_arrive() {
        const LAST: usize = 8;
        let got = Collector::new();
        let (gone, exited) = std::sync::mpsc::channel::<()>();
        let exited = StdMutex::new(exited);
        let (arrived, uploads) = std::sync::mpsc::channel::<()>();
        let arrived = StdMutex::new(arrived);
        let collector = got.clone();
        let server = server();
        let (run, unregister) = server.register(
            Arc::new(BytesFile(Vec::new())),
            Time::zero(),
            Some(Arc::new(move |name: &str, body: &mut dyn Read| {
                if name == "seg-0.ts" {
                    let _ = exited.lock().unwrap().recv();
                }
                let status = collector.upload(name, body);
                let _ = arrived.lock().unwrap().send(());
                status
            })),
        );
        let base = run
            .output_base
            .split_once(&server.addr().to_string())
            .unwrap()
            .1;
        let body = input_data();
        let mut encoder = std::net::TcpStream::connect(server.addr()).unwrap();
        for k in 0..=LAST {
            let len = body.len();
            write!(
                encoder,
                "PUT {base}/seg-{k}.ts HTTP/1.1\r\nHost: vod\r\nContent-Length: {len}\r\n\r\n"
            )
            .unwrap();
            encoder.write_all(&body).unwrap();
        }
        drop(encoder);
        gone.send(()).unwrap();
        for k in 0..=LAST {
            uploads
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("seg-{k}.ts did not arrive"));
            assert_eq!(got.get(&format!("seg-{k}.ts")).as_ref(), Some(&body));
        }
        assert!(got.errs.lock().unwrap().is_empty());
        unregister();
    }

    struct HttpResponse {
        status: u16,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    /// request sends one request on a fresh connection and reads the whole
    /// response. body is sent with the given transfer mode.
    fn request(
        addr: SocketAddr,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        chunked: bool,
    ) -> HttpResponse {
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
            method, path, addr
        );
        for (k, v) in headers {
            head.push_str(&format!("{}: {}\r\n", k, v));
        }
        if let Some(body) = body {
            if chunked {
                head.push_str("Transfer-Encoding: chunked\r\n\r\n");
            } else {
                head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
            }
        } else {
            head.push_str("\r\n");
        }
        stream.write_all(head.as_bytes()).unwrap();
        if let Some(body) = body {
            if chunked {
                for chunk in body.chunks(4096) {
                    write!(stream, "{:x}\r\n", chunk.len()).unwrap();
                    stream.write_all(chunk).unwrap();
                    stream.write_all(b"\r\n").unwrap();
                }
                stream.write_all(b"0\r\n\r\n").unwrap();
            } else {
                stream.write_all(body).unwrap();
            }
        }
        read_response(&mut stream)
    }

    fn read_response(stream: &mut std::net::TcpStream) -> HttpResponse {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        let head_end = loop {
            let n = stream.read(&mut tmp).unwrap();
            if n == 0 {
                panic!("connection closed before headers");
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = find(&buf, b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let text = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let mut lines = text.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let mut body = buf[head_end..].to_vec();
        if headers
            .get("transfer-encoding")
            .is_some_and(|v| v.contains("chunked"))
        {
            body = read_chunked(&body, stream);
        } else if let Some(len) = headers.get("content-length") {
            let len: usize = len.parse().unwrap();
            while body.len() < len {
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
        } else {
            let _ = stream.read_to_end(&mut body);
        }
        HttpResponse {
            status,
            headers,
            body,
        }
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    fn read_chunked(buf: &[u8], stream: &mut std::net::TcpStream) -> Vec<u8> {
        let mut out = Vec::new();
        let mut current = buf.to_vec();
        loop {
            let line_end = loop {
                if let Some(pos) = find(&current, b"\r\n") {
                    break pos;
                }
                let mut tmp = [0u8; 4096];
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    return out;
                }
                current.extend_from_slice(&tmp[..n]);
            };
            let size = usize::from_str_radix(
                std::str::from_utf8(&current[..line_end]).unwrap().trim(),
                16,
            )
            .unwrap();
            current.drain(..line_end + 2);
            if size == 0 {
                return out;
            }
            while current.len() < size + 2 {
                let mut tmp = [0u8; 4096];
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    return out;
                }
                current.extend_from_slice(&tmp[..n]);
            }
            out.extend_from_slice(&current[..size]);
            current.drain(..size + 2);
        }
    }

    fn input_data() -> Vec<u8> {
        (0..1000).map(|i| i as u8).collect()
    }

    fn register_bytes(s: &Server, data: Vec<u8>) -> (Run, Box<dyn Fn() + Send + Sync>) {
        s.register(Arc::new(BytesFile(data)), Time::zero(), None)
    }

    fn which(name: &str) -> Option<String> {
        let path = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path) {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
        None
    }

    /// A logger that records `(level, message)` pairs.
    fn capture_logger() -> (
        crate::transcode::log::Logger,
        Arc<StdMutex<Vec<(String, String)>>>,
    ) {
        let lines = Arc::new(StdMutex::new(Vec::new()));
        let sink = lines.clone();
        let logger =
            crate::transcode::log::Logger::new(Arc::new(move |level: &str, message: &str| {
                sink.lock()
                    .unwrap()
                    .push((level.to_string(), message.to_string()));
            }));
        (logger, lines)
    }
}
