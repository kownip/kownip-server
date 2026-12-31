//! HTTPS over real sockets: both ports of one app, HTTP/1.1 and HTTP/2. The
//! time limits of a connection are tested over memory (see "connections over
//! memory").

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::connect_info::ConnectInfo;
use axum::routing::{get, Router};
use http::{header, Method, Request, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::pki_types::{pem::PemObject as _, CertificateDer, ServerName};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::WebSocketStream;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

use super::app_tests::{new_env_with, Env};
use super::app_tests_watch_party_socket::recv;
use super::listener::{Limits, Listeners};
use crate::tls::testing::TestCert;
use moss_config::Config;

const HOST: &str = "media.test";

/// A route of the test server that answers at once, from memory.
const OK: &str = "/test-ok";
/// Far longer than anything here takes.
const LONG: Duration = Duration::from_secs(60);

/// An app that serves both ports.
struct Running {
    env: Env,
    https: SocketAddr,
    files: TestCert,
    stop: CancellationToken,
    served: JoinHandle<Result<(), String>>,
}

/// The settings of an HTTPS server on free ports, with its files in the data
/// folder.
fn https_on(cfg: &mut Config) -> TestCert {
    std::fs::create_dir_all(&cfg.data_dir).expect("data dir");
    let files = TestCert::write(std::path::Path::new(&cfg.data_dir), &[HOST]);
    cfg.http_addr = "127.0.0.1:0".into();
    cfg.tls = true;
    cfg.tls_port = 0;
    cfg.tls_cert = files.cert.clone();
    cfg.tls_key = files.key.clone();
    files
}

async fn https_env(mutate: impl FnOnce(&mut Config)) -> (Env, TestCert) {
    let mut files = None;
    let env = new_env_with(|cfg| {
        files = Some(https_on(cfg));
        mutate(cfg);
    })
    .await;
    (env, files.expect("files"))
}

/// Serves the app and `extra` routes; open connections have `grace` at the end.
async fn start_with(extra: Router, grace: Duration) -> Running {
    let (env, files) = https_env(|_| {}).await;
    let listeners = Listeners::bind(&env.app).await.expect("bind");
    let https = listeners.https_addr().expect("https is on");
    let stop = CancellationToken::new();
    let (app, token) = (Arc::clone(&env.app), stop.clone());
    // An answer that waits on nothing: tests on a paused clock must not use a
    // route that goes to the database, because while tokio waits on the
    // database thread the paused clock jumps ahead by a load-dependent amount.
    let router = env
        .router()
        .merge(Router::new().route(OK, get(|| async { "ok" })))
        .merge(extra);
    let served = tokio::spawn(async move { listeners.serve(&app, router, token, grace).await });
    Running {
        env,

        https,
        files,
        stop,
        served,
    }
}

async fn start() -> Running {
    start_with(Router::new(), LONG).await
}

impl Running {
    fn url(&self, path: &str) -> String {
        format!("https://{HOST}:{}{path}", self.https.port())
    }

    /// A TLS connection that offers the protocol `alpn`.
    async fn connect(&self, alpn: &str) -> TlsStream<TcpStream> {
        let tcp = TcpStream::connect(self.https).await.expect("connect");
        tls_connect(&self.files, alpn, tcp).await
    }

    async fn finish(self) {
        self.stop.cancel();
        let served = tokio::time::timeout(LONG, self.served).await;
        served.expect("serve ends").expect("join").expect("served");
        self.env.app.close().await.expect("close");
    }
}

/// The event stream reaches a client over `ws`: its first frame, then a
/// change. An administrator also hears the job that the server starts itself
/// (`metadata`, `changes:tmdb`), which may still run: its changes may come
/// first, or share a frame with ours.
async fn streams<S: super::app_tests_watch_party_socket::Io>(
    env: &Env,
    ws: &mut WebSocketStream<S>,
) {
    assert_eq!(recv(ws).await, json!({"t": "reset", "reason": "connected"}));
    env.app
        .db
        .announce(vec![moss_platform::changes::Change::job("j1")]);
    let ours = async {
        loop {
            let frame = recv(ws).await;
            let ids = frame["ids"].clone();
            assert_eq!(frame, json!({"t": "change", "kind": "job", "ids": ids}));
            let ids: Vec<String> = serde_json::from_value(ids).expect("ids");
            if ids.iter().any(|id| id == "j1") {
                break;
            }
        }
    };
    tokio::time::timeout(LONG, ours)
        .await
        .expect("no j1 change");
}

/// RFC 8441, as for the Watch Party room socket.
#[tokio::test]
async fn the_event_stream_opens_over_http2() {
    let server = start().await;
    let io = TokioIo::new(server.connect("h2").await);
    let (mut client, connection) = hyper::client::conn::http2::handshake(TokioExecutor::new(), io)
        .await
        .expect("http2");
    tokio::spawn(connection);
    // The client knows the server's settings after the first answer.
    let first = Request::get(server.url("/healthz")).body(Body::empty());
    let first = client.send_request(first.expect("request")).await;
    assert_eq!(first.expect("answer").status(), 200);
    let request = Request::connect(server.url("/api/v1/events"))
        .extension(hyper::ext::Protocol::from_static("websocket"))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", server.env.token),
        )
        .header(header::SEC_WEBSOCKET_VERSION, "13")
        .header(header::ORIGIN, server.url(""))
        .body(Body::empty())
        .expect("request");
    let opened = client.send_request(request).await.expect("answer");
    assert_eq!(opened.status(), 200);
    let io = hyper::upgrade::on(opened).await.expect("upgrade");
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(io), Role::Client, None).await;
    streams(&server.env, &mut ws).await;
    drop(ws);
    drop(client);
    server.finish().await;
}

/// A TLS connection over `io` that trusts `files` and offers the protocol
/// `alpn`.
async fn tls_connect<I>(files: &TestCert, alpn: &str, io: I) -> TlsStream<I>
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut roots = rustls::RootCertStore::empty();
    let der = CertificateDer::from_pem_slice(files.pem.as_bytes()).expect("pem");
    roots.add(der).expect("root");
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![alpn.as_bytes().to_vec()];
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from(HOST).expect("name"), io)
        .await
        .expect("handshake")
}

fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32).to_be_bytes()[1..].to_vec();
    out.extend([kind, flags]);
    out.extend(stream.to_be_bytes());
    out.extend(payload);
    out
}

// --- the redirect --------------------------------------------------------

/// What the plain port answers to a client at `peer` that asks `host` for
/// `path`: the status and the `Location`.
async fn plain(router: &Router, peer: &str, host: &str, path: &str) -> (u16, String) {
    let mut request = Request::get(path)
        .header(header::HOST, host)
        .body(Body::empty())
        .expect("request");
    let peer: SocketAddr = peer.parse().expect("peer");
    let local = moss_platform::http::LocalAddr("192.0.2.1:8080".parse().expect("addr"));
    request.extensions_mut().insert(ConnectInfo(peer));
    request.extensions_mut().insert(local);
    let answer = router.clone().oneshot(request).await.expect("answer");
    let status = answer.status();
    let location = answer.headers().get(header::LOCATION);
    let location = location.map(|l| l.to_str().expect("text").to_string());
    if status == StatusCode::PERMANENT_REDIRECT || status == StatusCode::MISDIRECTED_REQUEST {
        assert_eq!(answer.headers()[header::CACHE_CONTROL], "no-store");
    }
    (status.as_u16(), location.unwrap_or_default())
}

const PEER: &str = "198.51.100.7:40000";

#[tokio::test]
async fn the_plain_port_sends_its_clients_to_https() {
    let (env, _) = https_env(|cfg| {
        cfg.tls_redirect = true;
        cfg.trusted_proxies = "198.51.100.200".into();
    })
    .await;
    let listeners = Listeners::bind(&env.app).await.expect("bind");
    let port = listeners.https_addr().expect("https").port();
    let router = listeners.plain_router(&env.app, env.router());
    let to = |host: &str, path: &str| (308, format!("https://{host}:{port}{path}"));

    for path in ["/app/?a=b%20c", "/api/v1/server", "/xx/", "/davx/"] {
        let got = plain(&router, PEER, "Media.test:8080", path).await;
        assert_eq!(got, to(HOST, path));
    }
    // The server's own address, which the certificate need not name.
    let got = plain(&router, PEER, "192.0.2.1:8080", "/").await;
    assert_eq!(got, to("192.0.2.1", "/"));

    // A name the client made up gets no link.
    for host in [
        "evil.test",
        "media.test.evil.test",
        "192.0.2.9",
        "a@evil.test",
        "",
    ] {
        let got = plain(&router, PEER, host, "//evil.test/").await;
        assert_eq!(got, (421, String::new()), "{host}");
    }

    // File links (`.strm` files hold them) are never redirected: players do
    // not follow it. Whatever they answer, it is not a redirect.
    for path in ["/x/k/m/f.mkv"] {
        let (status, location) = plain(&router, PEER, HOST, path).await;
        assert!(status != 308 && status != 421, "{path}: {status}");
        assert_eq!(location, "", "{path}");
    }

    // Health checks, this computer and a proxy that speaks HTTPS itself.
    for (peer, path) in [
        (PEER, "/healthz"),
        ("127.0.0.1:40000", "/api/v1/server"),
        ("[::1]:40000", "/api/v1/server"),
        ("198.51.100.200:40000", "/api/v1/server"),
    ] {
        let got = plain(&router, peer, HOST, path).await;
        assert_eq!(got, (200, String::new()), "{peer} {path}");
    }
}

// --- wrong settings ------------------------------------------------------

/// The port that the server uses now is not "in use".
#[tokio::test]
async fn the_running_port_can_be_saved_again() {
    let server = start().await;
    let (status, answer, _) = server
        .env
        .call(
            Method::PATCH,
            "/api/v1/admin/config",
            Some(json!({
                "KOWNIP_SERVER_TLS": "true",
                "KOWNIP_SERVER_TLS_CERT": server.files.cert,
                "KOWNIP_SERVER_TLS_KEY": server.files.key,
                "KOWNIP_SERVER_TLS_PORT": server.https.port(),
            })),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    server.finish().await;
}

// --- connections over memory ---------------------------------------------
//
// The time limit tests serve one connection over an in-memory pipe, with the
// builders, limits and request wrapping of a port, on a paused clock. All the
// connection waits on is then a task of the test's own runtime, so the clock
// moves only when every task waits on a timer, and each time measured is the
// exact one. Over a real socket the runtime also waits on the kernel, and the
// paused clock jumps ahead meanwhile by a load-dependent amount.

/// The client's end of a connection served over memory.
type Pipe = tokio::io::DuplexStream;

/// Room in each direction of a [`Pipe`]. A client that does not read fills
/// it, as it fills a socket's buffer.
const PIPE_ROOM: usize = 64 * 1024;

/// How late a timer may fire: tokio rounds a deadline up to its next
/// millisecond.
const TICK: Duration = Duration::from_millis(1);

/// A router that answers [`OK`] from memory, and `extra`.
fn memory_router(extra: Router) -> Router {
    Router::new().route(OK, get(|| async { "ok" })).merge(extra)
}

/// Serves one connection to `router` over memory: HTTP/2 when `http2`
/// (prior knowledge, no TLS), else HTTP/1.1. Returns the client's end.
fn serve_in_memory(router: Router, http2: bool) -> Pipe {
    use super::listener::{http1_builder, http2_builder, serve_http1, serve_http2, Client};
    let (client, server) = tokio::io::duplex(PIPE_ROOM);
    let side = Client::new(router, PEER.parse().expect("peer"), None, false);
    let stop = CancellationToken::new();
    if http2 {
        tokio::spawn(serve_http2(http2_builder(), server, side, stop));
    } else {
        tokio::spawn(serve_http1(http1_builder(), server, side, stop));
    }
    client
}

/// Sends `head` on a new HTTP/1.1 connection to `router` over memory.
async fn request_in_memory(router: Router, head: &str) -> Pipe {
    let mut io = serve_in_memory(router, false);
    io.write_all(head.as_bytes()).await.expect("send");
    io
}

// --- idle connections and accepts ----------------------------------------

/// An HTTP/1.1 connection over memory that has been answered once.
async fn answered_once() -> Pipe {
    let head = format!("GET {OK} HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    let mut io = request_in_memory(memory_router(Router::new()), &head).await;
    let mut answer = [0; 1024];
    assert!(io.read(&mut answer).await.expect("answer") > 0);
    io
}

/// Whether `io` is closed within `wait` of paused time. What it still
/// carries is read and dropped.
async fn closed_within(io: &mut Pipe, wait: Duration) -> bool {
    let mut rest = Vec::new();
    tokio::time::timeout(wait, io.read_to_end(&mut rest))
        .await
        .is_ok()
}

/// Asserts that `waited` is `limit`, give or take a timer [`TICK`].
#[track_caller]
fn assert_at_limit(waited: Duration, limit: Duration) {
    assert!(
        waited >= limit && waited <= limit + TICK,
        "{waited:?}, limit {limit:?}"
    );
}

/// Trickles a request head onto `io`, a byte every 3 s, and returns the time
/// until the connection was cut, if it was.
async fn trickle_head(io: &mut Pipe) -> Option<Duration> {
    let begun = tokio::time::Instant::now();
    for byte in b"GET /test-ok HTTP/1.1\r\nHost: x\r\n"
        .iter()
        .cycle()
        .take(40)
    {
        if io.write_all(&[*byte]).await.is_err() || closed_within(io, Duration::from_secs(3)).await
        {
            return Some(begun.elapsed());
        }
    }
    None
}

#[tokio::test(start_paused = true)]
async fn an_idle_keep_alive_connection_lives_past_the_head_limit_and_closes_at_the_idle_limit() {
    let mut io = answered_once().await;
    // Still open after the head limit (hyper alone closed it at 10 s) ...
    assert!(!closed_within(&mut io, moss_platform::http::idle::HEAD * 2).await);
    // ... and a second request on it works ...
    let ask = format!("GET {OK} HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    io.write_all(ask.as_bytes()).await.expect("send");
    let mut answer = [0; 1024];
    assert!(io.read(&mut answer).await.expect("answer") > 0);
    // ... until the idle limit, counted from the last traffic.
    let answered = tokio::time::Instant::now();
    assert!(closed_within(&mut io, moss_platform::http::idle::IDLE * 2).await);
    assert_at_limit(answered.elapsed(), moss_platform::http::idle::IDLE);
}

#[tokio::test(start_paused = true)]
async fn a_slow_request_head_is_cut_at_the_head_limit_however_it_trickles() {
    let mut io = answered_once().await;
    // Each byte is traffic, the head is never complete.
    let cut = trickle_head(&mut io).await;
    let waited = cut.expect("the connection stayed open");
    assert_at_limit(waited, moss_platform::http::idle::HEAD);
}

#[tokio::test(start_paused = true)]
async fn a_silent_response_is_not_an_idle_connection() {
    // A handler that answers late keeps its connection: a request in flight is
    // not idle.
    let slow = Router::new().route(
        "/slow",
        get(|| async {
            tokio::time::sleep(moss_platform::http::idle::IDLE * 2).await;
            "late"
        }),
    );
    let head = format!("GET /slow HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    let mut io = request_in_memory(memory_router(slow), &head).await;
    let mut answer = vec![0; 1024];
    let read =
        tokio::time::timeout(moss_platform::http::idle::IDLE * 4, io.read(&mut answer)).await;
    let n = read.expect("an answer").expect("read");
    assert!(String::from_utf8_lossy(&answer[..n]).starts_with("HTTP/1.1 200"));
}

#[test]
fn failed_accepts_wait_longer_each_time_up_to_a_second() {
    use super::listener::Backoff;
    let mut backoff = Backoff::default();
    let waits: Vec<_> = (0..12).map(|_| backoff.next()).collect();
    assert_eq!(waits[0], Duration::from_millis(5));
    assert_eq!(waits[1], Duration::from_millis(10));
    assert!(waits.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(*waits.last().unwrap(), Duration::from_secs(1));
    backoff.reset();
    assert_eq!(backoff.next(), Duration::from_millis(5));
}

#[tokio::test]
async fn accepted_connections_have_nodelay_on_the_plain_port_too() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let stop = CancellationToken::new();
    let (seen, mut got) = mpsc::channel(1);
    let serving = tokio::spawn(super::listener::accept_loop(
        listener,
        stop.clone(),
        Duration::from_secs(1),
        limits(8, 8),
        move |stream, _| {
            let seen = seen.clone();
            async move {
                seen.send(stream.nodelay().expect("nodelay"))
                    .await
                    .expect("send");
            }
        },
    ));
    let _client = TcpStream::connect(addr).await.expect("connect");
    assert!(
        got.recv().await.expect("a connection"),
        "TCP_NODELAY is off"
    );
    stop.cancel();
    serving.await.expect("ends");
}

/// `router` on a real port, plain or under TLS.
struct OnPort {
    addr: SocketAddr,
    files: TestCert,
    stop: CancellationToken,
    serving: JoinHandle<()>,
    _folder: tempfile::TempDir,
}

impl OnPort {
    async fn start(router: Router, tls: bool) -> OnPort {
        use super::listener::{http1_builder, http2_builder, serve_http1, serve_tls, Client};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let folder = tempfile::tempdir().expect("folder");
        let files = TestCert::write(folder.path(), &[HOST]);
        let certificate = crate::tls::Certificate::open(&files.cert, &files.key)
            .await
            .expect("certificate");
        let config = Arc::new(certificate).server_config().expect("config");
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let serving = tokio::spawn(super::listener::accept_loop(
            listener,
            stop.clone(),
            Duration::ZERO,
            limits(1, 1),
            move |stream, peer| {
                let side = Client::new(router.clone(), peer, None, tls);
                let (acceptor, stop) = (acceptor.clone(), stopped.clone());
                async move {
                    if tls {
                        let builders = (http1_builder(), http2_builder());
                        serve_tls(acceptor, builders, stream, side, stop).await;
                    } else {
                        serve_http1(http1_builder(), stream, side, stop).await;
                    }
                }
            },
        ));
        OnPort {
            addr,
            files,
            stop,
            serving,
            _folder: folder,
        }
    }

    /// A connection for HTTP/1.1.
    async fn connect(&self, tls: bool) -> Box<dyn Both> {
        let tcp = TcpStream::connect(self.addr).await.expect("connect");
        if tls {
            Box::new(tls_connect(&self.files, "http/1.1", tcp).await)
        } else {
            Box::new(tcp)
        }
    }

    async fn finish(self) {
        self.stop.cancel();
        self.serving.await.expect("ends");
    }
}

trait Both: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Both for T {}

/// Sends a request with the header lines `more` and reads its answer up to
/// `until`.
async fn ask(io: &mut dyn Both, line: &str, more: &str, until: &str) {
    let head = format!("{line} HTTP/1.1\r\nHost: {HOST}\r\n{more}\r\n");
    io.write_all(head.as_bytes()).await.expect("send");
    let mut got = Vec::new();
    while !String::from_utf8_lossy(&got).contains(until) {
        let n = io.read_buf(&mut got).await.expect("answer");
        assert!(n > 0, "ended before {until:?}: {got:?}");
    }
}

/// How the connection ends for a client that got the first piece of an answer,
/// after `then`.
async fn end_of_an_answer(
    router: Router,
    tls: bool,
    then: impl FnOnce(&CancellationToken),
) -> Result<usize, std::io::ErrorKind> {
    let server = OnPort::start(router, tls).await;
    let mut io = server.connect(tls).await;
    let last = "Connection: close\r\n";
    ask(&mut *io, "GET /answer", last, "first piece").await;
    then(&server.stop);
    let mut rest = Vec::new();
    let end = tokio::time::timeout(LONG, io.read_to_end(&mut rest)).await;
    server.finish().await;
    end.expect("it ends").map_err(|e| e.kind())
}

/// A route that sends a first piece, and what `rest` gives once it is told to.
fn in_pieces(rest: Option<Result<Bytes, std::io::Error>>) -> (Router, Arc<tokio::sync::Notify>) {
    let go = Arc::new(tokio::sync::Notify::new());
    let (told, rest) = (Arc::clone(&go), Arc::new(std::sync::Mutex::new(rest)));
    let answer = move || {
        let (told, rest) = (Arc::clone(&told), Arc::clone(&rest));
        async move {
            use futures_util::StreamExt as _;
            let first = futures_util::stream::once(async { Ok(Bytes::from("first piece")) });
            let rest = futures_util::stream::once(async move {
                told.notified().await;
                rest.lock().expect("rest").take().expect("asked once")
            });
            Body::from_stream(first.chain(rest))
        }
    };
    (Router::new().route("/answer", get(answer)), go)
}

/// AVPlayer takes an HTTP/1.1 answer in pieces for whole when the connection
/// closes in order, also without the last chunk. So an answer that breaks off
/// must end in a reset.
#[tokio::test]
async fn an_answer_that_breaks_off_resets_the_connection() {
    for tls in [false, true] {
        let (router, go) = in_pieces(Some(Err(std::io::Error::other("the conversion failed"))));
        let end = end_of_an_answer(router, tls, |_| go.notify_one()).await;
        assert_eq!(end, Err(std::io::ErrorKind::ConnectionReset), "tls: {tls}");
    }
}

#[tokio::test]
async fn an_answer_that_the_end_of_the_server_cuts_resets_the_connection() {
    for tls in [false, true] {
        let (router, _go) = in_pieces(None);
        let end = end_of_an_answer(router, tls, CancellationToken::cancel).await;
        assert_eq!(end, Err(std::io::ErrorKind::ConnectionReset), "tls: {tls}");
    }
}

/// A whole answer, and an answer to HEAD that never sends its body, leave the
/// connection as it was: it takes the next request, and it ends in order.
#[tokio::test]
async fn a_whole_answer_keeps_the_connection_and_ends_it_in_order() {
    for tls in [false, true] {
        let (router, go) = in_pieces(Some(Ok(Bytes::from("the rest"))));
        go.notify_one();
        let server = OnPort::start(memory_router(router), tls).await;
        let mut io = server.connect(tls).await;
        ask(&mut *io, "GET /answer", "", "the rest\r\n0\r\n\r\n").await;
        ask(&mut *io, "HEAD /answer", "", "\r\n\r\n").await;
        ask(
            &mut *io,
            &format!("GET {OK}"),
            "Connection: close\r\n",
            "ok",
        )
        .await;
        let end = tokio::time::timeout(LONG, io.read_to_end(&mut Vec::new())).await;
        assert_eq!(end.expect("it ends").expect("in order"), 0, "tls: {tls}");
        server.finish().await;
    }
}

/// The server drops the answer and the connection of a client that left, and
/// the one place on this port goes to the next client.
#[tokio::test]
async fn a_client_that_leaves_in_an_answer_frees_its_connection() {
    for tls in [false, true] {
        let (endless, dropped) = stalls();
        let server = OnPort::start(memory_router(endless), tls).await;
        let mut io = server.connect(tls).await;
        ask(&mut *io, "GET /endless", "", "\u{7}\u{7}").await;
        drop(io);
        tokio::time::timeout(LONG, dropped.wait())
            .await
            .expect("the answer is dropped");
        let mut next = server.connect(tls).await;
        ask(&mut *next, &format!("GET {OK}"), "", "ok").await;
        server.finish().await;
    }
}

/// Over HTTP/2 only the stream of the answer is reset. The others go on, on the
/// same connection.
#[tokio::test]
async fn an_answer_that_breaks_off_over_http2_resets_only_its_stream() {
    use http_body_util::BodyExt as _;
    let (router, go) = in_pieces(Some(Err(std::io::Error::other("the conversion failed"))));
    let server = OnPort::start(memory_router(router), true).await;
    let tcp = TcpStream::connect(server.addr).await.expect("connect");
    let io = TokioIo::new(tls_connect(&server.files, "h2", tcp).await);
    let (mut client, connection) = hyper::client::conn::http2::handshake(TokioExecutor::new(), io)
        .await
        .expect("http2");
    let connection = tokio::spawn(connection);
    let request = |path: &str| {
        Request::get(format!("https://{HOST}{path}"))
            .body(Body::empty())
            .expect("request")
    };
    let mut broken = client.send_request(request("/answer")).await.expect("head");
    let first = broken.body_mut().frame().await.expect("a frame");
    assert_eq!(
        first.expect("first").into_data().expect("data"),
        "first piece"
    );
    go.notify_one();
    let end = broken.body_mut().frame().await.expect("not the end");
    assert!(end.is_err(), "the answer broke off");
    let next = client.send_request(request(OK)).await.expect("answer");
    let body = next.into_body().collect().await.expect("body").to_bytes();
    assert_eq!(body, "ok");
    assert!(!connection.is_finished());
    drop(client);
    server.finish().await;
}

#[tokio::test]
async fn no_more_connections_run_than_the_limit_and_the_rest_wait() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let stop = CancellationToken::new();
    let running = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (started, mut starts) = mpsc::unbounded_channel();
    let release = Arc::new(tokio::sync::Notify::new());
    let (r, rel) = (Arc::clone(&running), Arc::clone(&release));
    let serving = tokio::spawn(super::listener::accept_loop(
        listener,
        stop.clone(),
        Duration::from_secs(1),
        limits(2, 2),
        move |_stream, _| {
            let (r, rel, started) = (Arc::clone(&r), Arc::clone(&rel), started.clone());
            async move {
                r.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                started.send(()).expect("send");
                rel.notified().await;
                r.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
        },
    ));
    let mut clients = Vec::new();
    for _ in 0..3 {
        clients.push(TcpStream::connect(addr).await.expect("connect"));
    }
    starts.recv().await.expect("first");
    starts.recv().await.expect("second");
    // The third is not served while two run, however long it waits.
    tokio::task::yield_now().await;
    let third = tokio::time::timeout(Duration::from_millis(300), starts.recv()).await;
    assert!(third.is_err(), "a third connection ran");
    assert_eq!(running.load(std::sync::atomic::Ordering::SeqCst), 2);
    // One ends: the third gets its turn.
    release.notify_one();
    tokio::time::timeout(LONG, starts.recv())
        .await
        .expect("third in time");
    release.notify_waiters();
    stop.cancel();
    serving.await.expect("ends");
}

#[test]
fn only_a_clients_own_failure_skips_the_accept_wait() {
    use super::listener::is_client_error;
    use std::io::{Error, ErrorKind};
    assert!(is_client_error(&Error::from(ErrorKind::ConnectionAborted)));
    assert!(is_client_error(&Error::from(ErrorKind::ConnectionReset)));
    // No free file descriptors (EMFILE) and the like need the wait.
    assert!(!is_client_error(&Error::from_raw_os_error(24)));
    assert!(!is_client_error(&Error::other("full")));
}

/// What the plain port answers to a GET of `path`, and whether it asks for a
/// password.
async fn dav_on_plain(router: &Router, peer: &str, path: &str) -> (u16, Value, bool) {
    let mut request = Request::get(path)
        .header(header::HOST, HOST)
        .header(header::AUTHORIZATION, "Basic dXNlcjpzZWNyZXQ=")
        .body(Body::empty())
        .expect("request");
    let peer: SocketAddr = peer.parse().expect("peer");
    request.extensions_mut().insert(ConnectInfo(peer));
    let answer = router.clone().oneshot(request).await.expect("answer");
    let status = answer.status().as_u16();
    let challenged = answer.headers().contains_key(header::WWW_AUTHENTICATE);
    let body = axum::body::to_bytes(answer.into_body(), 1 << 20)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
        challenged,
    )
}

#[tokio::test]
async fn webdav_on_the_plain_port_is_refused_while_https_is_on() {
    for redirect in [false, true] {
        let (env, _) = https_env(|cfg| {
            cfg.tls_redirect = redirect;
            cfg.export_webdav_enabled = true;
        })
        .await;
        let listeners = Listeners::bind(&env.app).await.expect("bind");
        let router = listeners.plain_router(&env.app, env.router());
        for path in ["/dav", "/dav/", "/dav/library/Films/"] {
            let (status, body, challenged) = dav_on_plain(&router, PEER, path).await;
            assert_eq!(status, 403, "{path} redirect={redirect}");
            assert_eq!(body["error"]["code"], "dav_needs_https");
            assert!(
                !challenged,
                "{path}: the client must not be asked for the secret"
            );
        }
        // This computer is not refused (the secret does not cross a network).
        let (status, _, _) = dav_on_plain(&router, "127.0.0.1:40000", "/dav/").await;
        assert_ne!(status, 403);
        // Other paths are not touched by this rule.
        let (status, _, _) = dav_on_plain(&router, PEER, "/davx/").await;
        assert_ne!(status, 403);
    }
}

#[tokio::test]
async fn searching_apps_are_sent_to_https_only_when_the_plain_port_sends_them() {
    for redirect in [false, true] {
        let (env, _) = https_env(|cfg| cfg.tls_redirect = redirect).await;
        let listeners = Listeners::bind(&env.app).await.expect("bind");
        let http = listeners.for_apps(&env.app).expect("addresses");
        assert_eq!(http.addr, listeners.plain_addr().expect("plain"));
        let https = listeners.https_addr().expect("https").port();
        assert_eq!(http.https_only, redirect.then_some(https));
    }
}

/// The key is in the address, so no redirect repeats it, and the app shows what
/// to change.
#[tokio::test]
async fn the_sabnzbd_api_on_the_plain_port_is_refused_while_https_is_on() {
    for redirect in [false, true] {
        let (env, _) = https_env(|cfg| {
            cfg.tls_redirect = redirect;
            cfg.export_sabnzbd_enabled = true;
        })
        .await;
        let listeners = Listeners::bind(&env.app).await.expect("bind");
        let router = listeners.plain_router(&env.app, env.router());
        let path = "/sabnzbd/api?mode=queue&apikey=k";
        let (status, body, _) = dav_on_plain(&router, PEER, path).await;
        assert_eq!(status, 200, "redirect={redirect}");
        assert_eq!(body["status"], false);
        let error = body["error"].as_str().expect("error");
        assert!(error.contains("https address"), "{error}");
        // This computer gets the API's own answer.
        let (_, body, _) = dav_on_plain(&router, "127.0.0.1:40000", path).await;
        assert_eq!(body["error"], "API Key Incorrect");
    }
}

#[tokio::test]
async fn webdav_on_the_plain_port_works_while_https_is_off() {
    let env = new_env_with(|cfg| cfg.export_webdav_enabled = true).await;
    let (status, _, challenged) = dav_on_plain(&env.router(), PEER, "/dav/").await;
    assert_eq!(status, 401);
    assert!(challenged, "the normal sign-in challenge");
}

// --- limits that hyper has not -------------------------------------------

fn limits(total: usize, per_address: usize) -> Limits {
    Limits {
        total,
        per_address,
        exempt: Box::new(|_| false),
    }
}

/// Set when the endless answer of [`stalls`] is dropped.
#[derive(Default)]
struct Dropped {
    set: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
}

impl Dropped {
    fn is_set(&self) -> bool {
        self.set.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn wait(&self) {
        self.wake.notified().await;
    }
}

/// A router with the handlers the limit tests need.
fn stalls() -> (Router, Arc<Dropped>) {
    struct Guard(Arc<Dropped>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.set.store(true, std::sync::atomic::Ordering::SeqCst);
            // Kept for a later `wait` when nobody waits yet.
            self.0.wake.notify_one();
        }
    }
    let dropped = Arc::new(Dropped::default());
    let flag = Arc::clone(&dropped);
    let router = Router::new()
        // Reads its body: a body that stops coming must not hold it for good.
        .route(
            "/echo",
            axum::routing::post(|body: Bytes| async move { body.len().to_string() }),
        )
        // An endless answer: a client that does not read must not hold it.
        .route(
            "/endless",
            get(move || {
                let guard = Guard(Arc::clone(&flag));
                async move {
                    let chunks = futures_util::stream::unfold(guard, |guard| async move {
                        Some((
                            Ok::<_, std::io::Error>(Bytes::from(vec![7u8; 64 * 1024])),
                            guard,
                        ))
                    });
                    Body::from_stream(chunks)
                }
            }),
        )
        // Silent for longer than every limit between two chunks.
        .route(
            "/quiet",
            get(|| async {
                let chunks = futures_util::stream::unfold(0, |n| async move {
                    if n == 2 {
                        return None;
                    }
                    if n == 1 {
                        tokio::time::sleep(moss_platform::http::idle::IDLE * 2).await;
                    }
                    Some((Ok::<_, std::io::Error>(Bytes::from_static(b"x")), n + 1))
                });
                Body::from_stream(chunks)
            }),
        );
    (router, dropped)
}

#[tokio::test(start_paused = true)]
async fn a_request_body_that_stops_coming_ends_the_request_and_frees_the_slot() {
    let (extra, _) = stalls();
    let head = format!("POST /echo HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 1000\r\n\r\nabc");
    let mut io = request_in_memory(memory_router(extra), &head).await;
    let begun = tokio::time::Instant::now();
    let mut seen = Vec::new();
    let closed = tokio::time::timeout(
        moss_platform::http::idle::BODY * 4,
        io.read_to_end(&mut seen),
    )
    .await;
    assert!(closed.is_ok(), "the connection stayed open");
    assert_at_limit(begun.elapsed(), moss_platform::http::idle::BODY);
    assert!(
        String::from_utf8_lossy(&seen).starts_with("HTTP/1.1 4"),
        "{seen:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_client_that_does_not_read_is_cut_when_a_write_stalls() {
    let (extra, dropped) = stalls();
    let head = format!("GET /endless HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    let _silent = request_in_memory(memory_router(extra), &head).await;
    // The pipe is full at once.
    let begun = tokio::time::Instant::now();
    let limit = moss_platform::http::idle::WRITE_STALL;
    let cut = tokio::time::timeout(limit * 3, dropped.wait()).await;
    cut.expect("never cut");
    assert_at_limit(begun.elapsed(), limit);
}

#[tokio::test(start_paused = true)]
async fn a_handler_that_is_silent_between_chunks_is_not_cut() {
    let (extra, _) = stalls();
    let head = format!("GET /quiet HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n");
    let mut io = request_in_memory(memory_router(extra), &head).await;
    let mut seen = Vec::new();
    let read = tokio::time::timeout(
        moss_platform::http::idle::IDLE * 4,
        io.read_to_end(&mut seen),
    )
    .await;
    read.expect("an answer").expect("read");
    let text = String::from_utf8_lossy(&seen);
    assert!(
        text.starts_with("HTTP/1.1 200") && text.ends_with("0\r\n\r\n"),
        "{text:?}"
    );
    assert_eq!(text.matches("1\r\nx\r\n").count(), 2, "{text:?}");
}

/// `GET path` as the first stream of a raw HTTP/2 client of `router` over
/// memory: the connection preface, its SETTINGS (`settings`, as written on
/// the wire), and the request.
async fn h2_get(router: Router, path: &str, settings: &[u8]) -> Pipe {
    let mut io = serve_in_memory(router, true);
    let mut sent = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
    sent.extend(frame(4, 0, 0, settings));
    // :method GET, :scheme https, :path (literal), :authority (literal).
    let mut head = vec![0x82, 0x87, 0x44, path.len() as u8];
    head.extend(path.as_bytes());
    head.extend([0x41, HOST.len() as u8]);
    head.extend(HOST.as_bytes());
    sent.extend(frame(1, 0x5, 1, &head));
    io.write_all(&sent).await.expect("preface and request");
    io
}

/// What the server sends on a raw HTTP/2 connection, frame by frame, until it
/// ends or says GOAWAY. PINGs from the server are answered; the client sends a
/// PING of its own every `ping_every`, if given.
fn h2_frames(io: Pipe, ping_every: Option<Duration>) -> mpsc::UnboundedReceiver<(u8, u8, u32)> {
    let (mut reader, mut writer) = tokio::io::split(io);
    let (frames, got) = mpsc::unbounded_channel();
    let (answers, mut to_answer) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        loop {
            let mut head = [0; 9];
            if reader.read_exact(&mut head).await.is_err() {
                return;
            }
            let length = u32::from_be_bytes([0, head[0], head[1], head[2]]);
            let mut payload = vec![0; length as usize];
            if reader.read_exact(&mut payload).await.is_err() {
                return;
            }
            let stream = u32::from_be_bytes([head[5] & 0x7f, head[6], head[7], head[8]]);
            if head[3] == 6 && head[4] & 1 == 0 {
                let _ = answers.send(frame(6, 1, 0, &payload));
            }
            let _ = frames.send((head[3], head[4], stream));
            if head[3] == 7 {
                return;
            }
        }
    });
    tokio::spawn(async move {
        loop {
            let tick = async {
                match ping_every {
                    Some(every) => tokio::time::sleep(every).await,
                    None => std::future::pending().await,
                }
            };
            let out = tokio::select! {
                out = to_answer.recv() => match out { Some(out) => out, None => return },
                _ = tick => frame(6, 0, 0, &[0; 8]),
            };
            if writer.write_all(&out).await.is_err() {
                return;
            }
        }
    });
    got
}

/// Waits for a frame that ends stream 1.
async fn until_stream_one_ends(got: &mut mpsc::UnboundedReceiver<(u8, u8, u32)>) {
    while let Some((kind, flags, stream)) = got.recv().await {
        if stream == 1 && (kind == 0 || kind == 1) && flags & 1 != 0 {
            return;
        }
    }
    panic!("the connection ended before the stream did");
}

/// How long until the server says GOAWAY or closes.
async fn until_closed(
    got: &mut mpsc::UnboundedReceiver<(u8, u8, u32)>,
    within: Duration,
) -> Option<Duration> {
    let begun = tokio::time::Instant::now();
    let ended = tokio::time::timeout(within, async {
        while let Some((kind, ..)) = got.recv().await {
            if kind == 7 {
                return;
            }
        }
    })
    .await;
    ended.ok().map(|()| begun.elapsed())
}

#[tokio::test(start_paused = true)]
async fn an_http2_connection_without_streams_closes_a_minute_after_the_last_one() {
    let io = h2_get(memory_router(Router::new()), OK, &[]).await;
    // The client pings every 20 s: traffic that is not a request must not keep
    // the connection open, and the server's own pings are answered.
    let mut got = h2_frames(io, Some(Duration::from_secs(20)));
    until_stream_one_ends(&mut got).await;
    let waited = until_closed(&mut got, moss_platform::http::idle::IDLE * 4).await;
    let waited = waited.expect("the connection stayed open");
    assert_at_limit(waited, moss_platform::http::idle::IDLE);
}

#[tokio::test(start_paused = true)]
async fn a_stream_with_a_silent_handler_is_not_cut_over_http2() {
    use http_body_util::BodyExt as _;
    let (extra, _) = stalls();
    let io = serve_in_memory(memory_router(extra), true);
    let (mut send, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(io))
            .await
            .expect("handshake");
    tokio::spawn(connection);
    let request = Request::get(format!("https://{HOST}/quiet"))
        .body(http_body_util::Empty::<Bytes>::new())
        .expect("request");
    let answer = tokio::time::timeout(
        moss_platform::http::idle::IDLE * 4,
        send.send_request(request),
    )
    .await
    .expect("an answer")
    .expect("send");
    let body = tokio::time::timeout(
        moss_platform::http::idle::IDLE * 4,
        answer.into_body().collect(),
    )
    .await
    .expect("a body")
    .expect("bytes")
    .to_bytes();
    assert_eq!(&body[..], b"xx");
}

#[tokio::test(start_paused = true)]
async fn an_http2_client_that_gives_no_window_is_cut_after_the_stall_limit() {
    let (extra, dropped) = stalls();
    // SETTINGS_INITIAL_WINDOW_SIZE (4) = 0: no stream may receive data, the
    // pipe is never full.
    let settings = [0, 4, 0, 0, 0, 0];
    let io = h2_get(memory_router(extra), "/endless", &settings).await;
    let _frames = h2_frames(io, None);
    let begun = tokio::time::Instant::now();
    let limit = moss_platform::http::idle::WRITE_STALL;
    let cut = tokio::time::timeout(limit * 2, dropped.wait()).await;
    cut.expect("never cut");
    assert_at_limit(begun.elapsed(), limit);
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_that_ended_does_not_exempt_its_http2_connection() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let held = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&held);
    let extra = Router::new().route(
        "/tunnel",
        axum::routing::on(
            axum::routing::MethodFilter::GET.or(axum::routing::MethodFilter::CONNECT),
            move |axum::Extension(tunnel): axum::Extension<moss_platform::http::idle::Tunnel>| {
                let seen = Arc::clone(&seen);
                async move {
                    // Like a socket task: holds the tunnel, then ends.
                    tokio::spawn(async move {
                        seen.store(true, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_secs(90)).await;
                        drop(tunnel);
                        seen.store(false, Ordering::SeqCst);
                    });
                    "ok"
                }
            },
        ),
    );
    let io = h2_get(memory_router(extra), "/tunnel", &[]).await;
    let mut got = h2_frames(io, None);
    until_stream_one_ends(&mut got).await;
    // While the tunnel is held the connection is not idle, even past a minute.
    tokio::time::sleep(moss_platform::http::idle::IDLE + Duration::from_secs(10)).await;
    assert!(held.load(Ordering::SeqCst), "the tunnel task ended early");
    assert!(
        until_closed(&mut got, Duration::from_secs(1))
            .await
            .is_none(),
        "closed while the tunnel was open"
    );
    // After it ends (at 90 s), the idle limit applies again.
    let waited = until_closed(&mut got, moss_platform::http::idle::IDLE * 4).await;
    let waited = waited.expect("the connection stayed open for good");
    let ended =
        Duration::from_secs(90) - (moss_platform::http::idle::IDLE + Duration::from_secs(11));
    assert_at_limit(waited, ended + moss_platform::http::idle::IDLE);
}

#[tokio::test(start_paused = true)]
async fn a_connect_that_was_refused_does_not_turn_off_the_limits_of_its_connection() {
    // Answered 4xx by the router, and hyper keeps the connection.
    let connect = format!("CONNECT {HOST}:443 HTTP/1.1\r\nHost: {HOST}:443\r\n\r\n");
    let refused = async || {
        let mut io = request_in_memory(memory_router(Router::new()), &connect).await;
        let mut answer = [0; 1024];
        let n = io.read(&mut answer).await.expect("an answer");
        let text = String::from_utf8_lossy(&answer[..n]).to_string();
        assert!(
            !text.starts_with("HTTP/1.1 2") && !text.starts_with("HTTP/1.1 101"),
            "{text}"
        );
        io
    };
    // The idle limit still applies, counted from the answer ...
    let mut io = refused().await;
    let answered = tokio::time::Instant::now();
    assert!(closed_within(&mut io, moss_platform::http::idle::IDLE * 2).await);
    assert_at_limit(answered.elapsed(), moss_platform::http::idle::IDLE);
    // ... and the head limit too.
    let mut io = refused().await;
    let cut = trickle_head(&mut io).await;
    assert_at_limit(
        cut.expect("the head trickled on"),
        moss_platform::http::idle::HEAD,
    );
}

#[tokio::test]
async fn a_public_request_body_has_a_total_deadline() {
    // The app's router, set up on the real clock (it waits on the database).
    let env = new_env_with(|_| {}).await;
    let router = env.router();
    tokio::time::pause();
    let head = format!(
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: application/json\r\nContent-Length: 200\r\n\r\n"
    );
    let mut io = request_in_memory(router, &head).await;
    let begun = tokio::time::Instant::now();
    // A byte every 8 s: well inside the frame limit, never done.
    let mut seen = Vec::new();
    loop {
        if io.write_all(b" ").await.is_err() {
            break;
        }
        let mut chunk = [0; 512];
        match tokio::time::timeout(Duration::from_secs(8), io.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(n)) => seen.extend_from_slice(&chunk[..n]),
            Err(_) => {}
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the body trickled on"
        );
    }
    assert_at_limit(begun.elapsed(), moss_platform::api::routes::PUBLIC_BODY);
    let seen = String::from_utf8_lossy(&seen);
    assert!(seen.starts_with("HTTP/1.1 408"), "{seen}");
    assert!(seen.contains(r#""code":"body_timeout""#), "{seen}");
    tokio::time::resume();
    env.app.close().await.expect("close");
}

#[test]
fn an_ipv6_client_is_one_client_by_its_64() {
    use super::listener::share_key;
    use std::net::IpAddr;
    let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
    let b: IpAddr = "2001:db8:1:2:ffff:ffff:ffff:ffff".parse().unwrap();
    let other: IpAddr = "2001:db8:1:3::1".parse().unwrap();
    assert_eq!(share_key(a), share_key(b));
    assert_ne!(share_key(a), share_key(other));
    let v4: IpAddr = "192.0.2.7".parse().unwrap();
    assert_eq!(share_key(v4), v4);
}

/// A reader that takes `bytes` every `every` of the endless answer, and the
/// time until the server drops the answer, if it does within `within`.
async fn reader_cut_after(bytes: usize, every: Duration, within: Duration) -> Option<Duration> {
    let (extra, dropped) = stalls();
    let head = format!("GET /endless HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
    let mut io = request_in_memory(memory_router(extra), &head).await;
    let begun = tokio::time::Instant::now();
    let mut buffer = vec![0; bytes];
    loop {
        if dropped.is_set() {
            return Some(begun.elapsed());
        }
        if begun.elapsed() > within {
            return None;
        }
        tokio::time::sleep(every).await;
        let read = tokio::time::timeout(Duration::from_millis(1), io.read(&mut buffer)).await;
        if matches!(read, Ok(Ok(0)) | Ok(Err(_))) {
            return Some(begun.elapsed());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_reader_that_takes_a_byte_a_minute_is_cut_but_a_slow_one_is_not() {
    let stall = moss_platform::http::idle::WRITE_STALL;
    // One byte every 59 s is no progress.
    let cut = reader_cut_after(1, Duration::from_secs(59), stall * 3).await;
    let cut = cut.expect("a trickle reader was not cut");
    assert!(
        cut >= stall && cut < stall + Duration::from_secs(70),
        "{cut:?}"
    );
    // 256 KiB every 30 s is slow, and well above 16 KiB in five minutes.
    let cut = reader_cut_after(256 * 1024, Duration::from_secs(30), stall * 3).await;
    assert_eq!(cut, None, "a reader above the rate was cut");
}

#[tokio::test]
async fn the_wait_for_a_graceful_close_is_bounded() {
    use moss_platform::http::idle::Activity;
    // A connection that never ends, however it is asked to.
    let mut never = std::pin::pin!(std::future::pending::<()>());
    let activity = Activity::new(true);
    let stop = CancellationToken::new();
    tokio::time::pause();
    let begun = tokio::time::Instant::now();
    super::listener::watch(never.as_mut(), |_| {}, &activity, &stop).await;
    let waited = begun.elapsed();
    let want = moss_platform::http::idle::IDLE + moss_platform::http::idle::HEAD;
    assert!(
        waited >= want && waited < want + Duration::from_secs(1),
        "{waited:?}"
    );
}

#[tokio::test]
async fn one_address_cannot_take_more_than_its_share() {
    let accepted = |limits: Limits| async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let stop = CancellationToken::new();
        let release = Arc::new(tokio::sync::Notify::new());
        let (started, mut starts) = mpsc::unbounded_channel();
        let rel = Arc::clone(&release);
        let serving = tokio::spawn(super::listener::accept_loop(
            listener,
            stop.clone(),
            Duration::from_secs(1),
            limits,
            move |stream, _| {
                let (rel, started) = (Arc::clone(&rel), started.clone());
                async move {
                    let _open = stream;
                    started.send(()).expect("send");
                    rel.notified().await;
                }
            },
        ));
        let mut clients = Vec::new();
        for _ in 0..3 {
            clients.push(TcpStream::connect(addr).await.expect("connect"));
        }
        let mut served = 0;
        while tokio::time::timeout(Duration::from_millis(300), starts.recv())
            .await
            .is_ok()
        {
            served += 1;
        }
        // The third, if refused, is closed at once.
        let mut byte = [0; 1];
        let refused = tokio::time::timeout(Duration::from_millis(300), clients[2].read(&mut byte))
            .await
            .is_ok();
        // A slot given back is used again.
        release.notify_waiters();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _again = TcpStream::connect(addr).await.expect("connect");
        let again = tokio::time::timeout(Duration::from_secs(5), starts.recv())
            .await
            .is_ok();
        release.notify_waiters();
        stop.cancel();
        serving.await.expect("ends");
        (served, refused, again)
    };
    assert_eq!(accepted(limits(10, 2)).await, (2, true, true));
    // A trusted proxy's address is not limited.
    let proxy = Limits {
        exempt: Box::new(|_| true),
        ..limits(10, 2)
    };
    assert_eq!(accepted(proxy).await, (3, false, true));
}

#[tokio::test]
async fn a_connection_that_ends_at_once_gives_its_slot_back() {
    // A failed TLS handshake ends its task like this.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let stop = CancellationToken::new();
    let (started, mut starts) = mpsc::unbounded_channel();
    let serving = tokio::spawn(super::listener::accept_loop(
        listener,
        stop.clone(),
        Duration::from_secs(1),
        limits(1, 1),
        move |_stream, _| {
            let started = started.clone();
            async move {
                started.send(()).expect("send");
            }
        },
    ));
    for _ in 0..4 {
        let _client = TcpStream::connect(addr).await.expect("connect");
        tokio::time::timeout(LONG, starts.recv())
            .await
            .expect("served")
            .expect("open");
    }
    stop.cancel();
    serving.await.expect("ends");
}
