//! The HTTP listeners: the plain port (HTTP/1.1) and, when it is on, the HTTPS
//! port (HTTP/2 or HTTP/1.1, as the client chooses in the TLS handshake). Both
//! serve the same router with the same limits.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::connect_info::ConnectInfo;
use axum::middleware::from_fn_with_state;
use axum::routing::Router;
use http::{header, HeaderValue, Request, StatusCode, Uri, Version};
use hyper::body::Incoming;
use hyper::server::conn::{http1, http2};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_rustls::rustls::ServerConnection;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

use crate::app::App;
use crate::tls::Certificate;
use moss_platform::config::Source;
use moss_platform::http::client_addr::TrustedProxies;
use moss_platform::http::{LocalAddr, OverTls};

use super::https_redirect::{needs_https, to_https, Redirect};
use moss_platform::http::idle::{self, Activity, Cut, Tracked};

/// The longest a client may take for the TLS handshake and, over HTTP/2, its
/// first bytes. The HTTP/1.1 limits are in [`idle`].
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most connections one port serves at once. At the limit the port stops
/// accepting: new clients wait in the kernel's queue until a connection ends
/// (an idle one ends within [`idle::IDLE`]), and are not refused. Each
/// connection holds a file descriptor, so a lower process limit (`ulimit -n`)
/// is reached first.
pub(super) const MAX_CONNECTIONS: usize = 1024;
/// The most connections one client address may hold on a port, so one host
/// cannot take every slot. Over it, a new connection is closed at once (waiting
/// would still hold a slot). Trusted proxies are exempt: behind one, every
/// client shares its address.
pub(super) const MAX_PER_ADDRESS: usize = 128;

/// The limits of one port's accept loop.
pub(super) struct Limits {
    pub(super) total: usize,
    pub(super) per_address: usize,
    /// Addresses the per-address limit does not apply to.
    pub(super) exempt: Box<dyn Fn(IpAddr) -> bool + Send + Sync>,
}

impl Limits {
    pub(super) fn of(app: &App) -> Limits {
        Limits::trusting(Arc::clone(&app.trusted_proxies))
    }

    /// The limits of a port, with `proxies` exempt.
    fn trusting(proxies: Arc<TrustedProxies>) -> Limits {
        Limits {
            total: MAX_CONNECTIONS,
            per_address: MAX_PER_ADDRESS,
            exempt: Box::new(move |ip| proxies.trusts(ip)),
        }
    }
}

/// What a connection from an address counts against; it gives the slot back
/// when dropped, however the connection ends.
struct AddressSlot {
    ip: IpAddr,
    held: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for AddressSlot {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = held.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                held.remove(&self.ip);
            }
        }
    }
}

/// What an HTTP/2 client sends first.
const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// Requests a client may have open on one HTTP/2 connection.
const MAX_STREAMS: u32 = 100;
/// The largest request head over HTTP/2.
const MAX_HEADER_LIST: u32 = 32 * 1024;
/// What a client may send ahead on one HTTP/2 request, and on the connection.
/// A handler that does not read its body holds back only its own request.
const STREAM_WINDOW: u32 = 256 * 1024;
const CONNECTION_WINDOW: u32 = 1024 * 1024;
/// A silent HTTP/2 client gets a ping after this long and has as long to
/// answer. The answer of a slow viewer waits behind the video that is already
/// on its way, so the time is long.
const PING: Duration = Duration::from_secs(60);

/// The ports moss listens on.
pub struct Listeners {
    plain: TcpListener,
    https: Option<(TcpListener, Arc<Certificate>)>,
}

impl Listeners {
    /// Opens the ports of `app`'s settings. The error tells an admin what is
    /// wrong and, for HTTPS, how to start without it.
    pub async fn bind(app: &App) -> Result<Listeners, String> {
        let addr = &app.config.http_addr;
        let plain = TcpListener::bind(addr)
            .await
            .map_err(|e| format!("listen {addr}: {e}"))?;
        let https = match app.start_tls().await {
            Ok(https) => https,
            Err(e) => {
                let off = turn_off(app).await;
                return Err(format!(
                    "HTTPS is on but cannot start. {e}. To start without HTTPS, {off}."
                ));
            }
        };
        Ok(Listeners { plain, https })
    }

    /// The address of the plain port.
    pub fn plain_addr(&self) -> io::Result<SocketAddr> {
        self.plain.local_addr()
    }

    /// The address of the HTTPS port; `None` when HTTPS is off.
    pub fn https_addr(&self) -> Option<SocketAddr> {
        self.https
            .as_ref()
            .and_then(|(listener, _)| listener.local_addr().ok())
    }

    /// Where apps are sent that find this server: to the plain port, or to
    /// HTTPS when the plain port sends them there anyway.
    pub fn for_apps(&self, app: &App) -> io::Result<moss_discovery::Http> {
        let https = self.https_addr().filter(|_| app.config.tls_redirect);
        Ok(moss_discovery::Http {
            addr: self.plain_addr()?,
            https_only: https.map(|addr| addr.port()),
        })
    }

    /// The router of the plain port: `router`, or the way to HTTPS in front of
    /// it.
    pub(super) fn plain_router(&self, app: &App, router: Router) -> Router {
        let (Some((_, certificate)), Some(addr)) = (&self.https, self.https_addr()) else {
            return router;
        };
        let redirect = Arc::new(Redirect::new(app, addr.port(), Arc::clone(certificate)));
        let router = match app.config.tls_redirect {
            true => router.layer(from_fn_with_state(Arc::clone(&redirect), to_https)),
            false => router,
        };
        // Outermost: what sends a key readable never reaches the redirect or a handler.
        router.layer(from_fn_with_state(redirect, needs_https))
    }

    /// Serves `router` until `stop`. Open connections then have `grace` to
    /// finish; the rest (long media streams) is cut.
    pub async fn serve(
        self,
        app: &Arc<App>,
        router: Router,
        stop: CancellationToken,
        grace: Duration,
    ) -> Result<(), String> {
        let http1 = http1_builder();

        let plain_router = self.plain_router(app, router.clone());
        let plain = {
            let limits = Limits::of(app);
            let (http1, stop) = (http1.clone(), stop.clone());
            accept_loop(
                self.plain,
                stop.clone(),
                grace,
                limits,
                move |stream, peer| {
                    let local = stream.local_addr().ok();
                    let client = Client::new(plain_router.clone(), peer, local, false);
                    serve_http1(http1.clone(), stream, client, stop.clone())
                },
            )
        };
        // A room's sockets end first: one over HTTP/2 keeps its connection
        // open, and the others' requests with it.
        let rooms = async {
            stop.cancelled().await;
            app.watch_party.shutdown().await;
        };
        let Some((listener, certificate)) = self.https else {
            tokio::join!(plain, rooms);
            return Ok(());
        };

        let acceptor = TlsAcceptor::from(Arc::new(
            certificate.server_config().map_err(|e| e.to_string())?,
        ));
        let http2 = http2_builder();
        let https = {
            let limits = Limits::of(app);
            let stop = stop.clone();
            accept_loop(
                listener,
                stop.clone(),
                grace,
                limits,
                move |stream, peer| {
                    let local = stream.local_addr().ok();
                    let client = Client::new(router.clone(), peer, local, true);
                    let builders = (http1.clone(), http2.clone());
                    serve_tls(acceptor.clone(), builders, stream, client, stop.clone())
                },
            )
        };
        tokio::join!(plain, https, rooms);
        Ok(())
    }
}

/// Serves `router` on another plain port (the port for Jellyfin apps) as the
/// main plain port serves: the same limits and timeouts. When the token is
/// cancelled, the port closes and its open connections end at once.
pub(crate) fn serve_other_port(
    router: Router,
    proxies: Arc<TrustedProxies>,
) -> moss_jellyfin::listener::Serve {
    Arc::new(move |listener: TcpListener, stop: CancellationToken| {
        let router = router.clone();
        let limits = Limits::trusting(Arc::clone(&proxies));
        Box::pin(async move {
            let http1 = http1_builder();
            let connection_stop = stop.clone();
            accept_loop(
                listener,
                stop,
                Duration::ZERO,
                limits,
                move |stream, peer| {
                    let local = stream.local_addr().ok();
                    let client = Client::new(router.clone(), peer, local, false);
                    serve_http1(http1.clone(), stream, client, connection_stop.clone())
                },
            )
            .await;
        })
    })
}

/// How the plain and the HTTPS port serve HTTP/1.1.
pub(super) fn http1_builder() -> http1::Builder {
    // No `header_read_timeout`: hyper would also apply it to an idle
    // connection. `idle` holds the head and idle limits.
    http1::Builder::new()
}

/// How the HTTPS port serves HTTP/2.
pub(super) fn http2_builder() -> http2::Builder<TokioExecutor> {
    let mut http2 = http2::Builder::new(TokioExecutor::new());
    http2
        .timer(TokioTimer::new())
        .enable_connect_protocol()
        .max_concurrent_streams(MAX_STREAMS)
        .max_header_list_size(MAX_HEADER_LIST)
        .initial_stream_window_size(STREAM_WINDOW)
        .initial_connection_window_size(CONNECTION_WINDOW)
        .keep_alive_interval(PING)
        .keep_alive_timeout(PING);
    http2
}

/// How an admin turns HTTPS off without the web page: where the setting is.
async fn turn_off(app: &App) -> String {
    let settings = app.settings.get().await.unwrap_or_default();
    let source = settings
        .iter()
        .find(|r| r.key() == moss_platform::config::tls::ON);
    if source.is_some_and(|r| r.source == Source::File) {
        format!(
            "set tls = \"false\" under [server] in {}",
            app.config.settings_file
        )
    } else {
        format!(
            "set {}=false in the environment",
            moss_platform::config::tls::ON
        )
    }
}

/// Accepts connections until `stop`, each on a task of its own, then waits up
/// to `grace` for them and ends the rest. `limits` says how many may run.
pub(super) async fn accept_loop<F>(
    listener: TcpListener,
    stop: CancellationToken,
    grace: Duration,
    limits: Limits,
    connection: impl Fn(TcpStream, SocketAddr) -> F,
) where
    F: Future<Output = ()> + Send + 'static,
{
    let mut connections = JoinSet::new();
    let room = Arc::new(Semaphore::new(limits.total));
    let held = Arc::new(Mutex::new(HashMap::<IpAddr, usize>::new()));
    let mut backoff = Backoff::default();
    loop {
        // Wait for room before accepting, so the clients over the limit queue
        // in the kernel and not here.
        let permit = tokio::select! {
            _ = stop.cancelled() => break,
            // Ended connections do not pile up.
            Some(_) = connections.join_next() => continue,
            permit = Arc::clone(&room).acquire_owned() => permit.expect("the semaphore is never closed"),
        };
        let accepted = tokio::select! {
            _ = stop.cancelled() => break,
            Some(_) = connections.join_next() => continue,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, peer)) => {
                backoff.reset();
                // Small frames must not wait for the answer to the ones before
                // them, on both ports.
                if let Err(e) = stream.set_nodelay(true) {
                    tracing::debug!(%peer, "accept: nodelay: {e}");
                }
                let slot = {
                    let ip = peer.ip().to_canonical();
                    let key = share_key(ip);
                    let mut counts = held.lock().unwrap_or_else(|e| e.into_inner());
                    let count = counts.entry(key).or_insert(0);
                    if *count >= limits.per_address && !(limits.exempt)(ip) {
                        tracing::debug!(%peer, "accept: too many connections from this address");
                        continue;
                    }
                    *count += 1;
                    AddressSlot {
                        ip: key,
                        held: Arc::clone(&held),
                    }
                };
                let served = connection(stream, peer);
                connections.spawn(async move {
                    served.await;
                    drop((slot, permit));
                });
            }
            // One client gave up while it waited in the queue: the next one
            // may be fine, and nothing is wrong with this server.
            Err(e) if is_client_error(&e) => {
                tracing::debug!("accept: {e}");
            }
            // Others may not end by themselves (no free file descriptors),
            // and the listener then fails again at once, so wait before the
            // next try.
            Err(e) => {
                let wait = backoff.next();
                tracing::warn!("accept: {e}; trying again in {wait:?}");
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        }
    }
    // Before the wait, so a new client is refused at once.
    drop(listener);
    let finished = async { while connections.join_next().await.is_some() {} };
    if tokio::time::timeout(grace, finished).await.is_err() {
        connections.shutdown().await;
    }
}

/// What an address counts under: an IPv6 client holds a /64 and can use any
/// address in it, so the /64 is one client; an IPv4 address is one.
pub(super) fn share_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => {
            let high = u128::from(v6) & (u128::MAX << 64);
            IpAddr::V6(high.into())
        }
        v4 => v4,
    }
}

/// Whether a failed accept is one client's doing, not the server's.
pub(super) fn is_client_error(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

/// The wait after failed accepts: 5 ms, doubling for each failure in a row up
/// to a second. A good accept starts it over.
#[derive(Default)]
pub(super) struct Backoff(u32);

impl Backoff {
    const FIRST: Duration = Duration::from_millis(5);
    const LONGEST: Duration = Duration::from_secs(1);

    pub(super) fn next(&mut self) -> Duration {
        let wait = Self::FIRST.saturating_mul(1 << self.0.min(8));
        self.0 = self.0.saturating_add(1);
        wait.min(Self::LONGEST)
    }

    pub(super) fn reset(&mut self) {
        self.0 = 0;
    }
}

/// Serves one connection of the HTTPS port: the TLS handshake within
/// [`HANDSHAKE_TIMEOUT`], then HTTP/2 or HTTP/1.1 as the client chose. `io` is
/// the connection's socket.
pub(super) async fn serve_tls<I>(
    acceptor: TlsAcceptor,
    (http1, http2): (http1::Builder, http2::Builder<TokioExecutor>),
    io: I,
    client: Client,
    stop: CancellationToken,
) where
    I: Socket,
{
    let peer = client.peer;
    let opened = tokio::select! {
        opened = tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake(acceptor, io)) => opened,
        _ = stop.cancelled() => return,
    };
    match opened {
        Ok(Ok((io, true))) => serve_http2(http2, io, client, stop).await,
        Ok(Ok((io, false))) => serve_http1(http1, io, client, stop).await,
        Ok(Err(e)) => tracing::debug!(%peer, "https: handshake: {e}"),
        Err(_) => tracing::debug!(%peer, "https: handshake: too slow"),
    }
}

/// The TLS handshake, and whether the client chose HTTP/2. For HTTP/2 it also
/// waits for the client's first bytes: hyper has no limit for them.
async fn handshake<I>(acceptor: TlsAcceptor, io: I) -> io::Result<(TlsStream<I>, bool)>
where
    I: AsyncRead + AsyncWrite + Unpin,
{
    let mut stream = acceptor.accept(io).await?;
    let (io, session) = stream.get_mut();
    let http2 = session.alpn_protocol() == Some(b"h2");
    if http2 {
        read_preface(io, session).await?;
    }
    Ok((stream, http2))
}

/// Reads from `io` into `session` until the decrypted bytes hold the HTTP/2
/// preface. They stay in `session`, where the TLS stream reads them first.
async fn read_preface<I: AsyncRead + Unpin>(
    io: &mut I,
    session: &mut ServerConnection,
) -> io::Result<()> {
    let mut read = [0; 4096];
    loop {
        let state = session.process_new_packets().map_err(io::Error::other)?;
        if state.plaintext_bytes_to_read() >= PREFACE.len() {
            return Ok(());
        }
        let n = io.read(&mut read).await?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        // rustls takes as much as its buffer has room for: decrypt between
        // the takes to make room.
        let mut rest = &read[..n];
        while !rest.is_empty() {
            if session.read_tls(&mut rest)? == 0 {
                return Err(io::Error::other("TLS: the read buffer is full"));
            }
            session.process_new_packets().map_err(io::Error::other)?;
        }
    }
}

/// One connection's side of the requests it sends.
#[derive(Clone)]
pub(super) struct Client {
    router: Router,
    peer: SocketAddr,
    local: Option<SocketAddr>,
    tls: bool,
    /// The time limits of this connection, once it is being served.
    activity: Option<Arc<Activity>>,
}

impl Client {
    /// The side of a connection from `peer` to `local`.
    pub(super) fn new(
        router: Router,
        peer: SocketAddr,
        local: Option<SocketAddr>,
        tls: bool,
    ) -> Self {
        Client {
            router,
            peer,
            local,
            tls,
            activity: None,
        }
    }

    async fn call(
        self,
        mut request: Request<Incoming>,
    ) -> Result<axum::response::Response, std::convert::Infallible> {
        if request.version() == Version::HTTP_2 {
            to_http1_form(&mut request);
        }
        // The client address resolver reads the socket peer.
        request.extensions_mut().insert(ConnectInfo(self.peer));
        if let Some(local) = self.local {
            request.extensions_mut().insert(LocalAddr(local));
        }
        if self.tls {
            request.extensions_mut().insert(OverTls);
        }
        let request = request.map(|body| Body::new(idle::body(body)));
        let Some(activity) = self.activity else {
            return self.router.oneshot(request).await;
        };
        let connect = request.method() == http::Method::CONNECT;
        let mut request = request;
        let flight = activity.begin();
        // A handler that takes the stream over (a WebSocket) holds this for the
        // life of the tunnel.
        request
            .extensions_mut()
            .insert(idle::Tunnel(Arc::clone(&flight)));
        let response = self.router.oneshot(request).await;
        response.map(|response| {
            // Over HTTP/1.1 the connection itself is handed over, once the
            // answer says it was accepted: 101, or 2xx to CONNECT. Over
            // HTTP/2 only a stream is, and the tunnel holds that.
            let accepted = response.status() == StatusCode::SWITCHING_PROTOCOLS
                || (connect && response.status().is_success());
            if accepted && !activity.is_http2() {
                activity.upgraded();
            }
            // The request lasts until its body is sent or dropped.
            response.map(|body| Body::new(idle::Watched::new(body, Arc::clone(&activity), flight)))
        })
    }
}

/// Gives an HTTP/2 request the form of an HTTP/1.1 one, so no handler has to
/// know both: the name of the server is in `Host` and not in the URI.
fn to_http1_form<B>(request: &mut Request<B>) {
    let uri = request.uri();
    let host = uri
        .authority()
        .and_then(|name| HeaderValue::from_str(name.as_str()).ok());
    let path = uri.path_and_query().cloned();
    if let Some(host) = host {
        request.headers_mut().insert(header::HOST, host);
    }
    *request.uri_mut() = path.map(Uri::from).unwrap_or_default();
}

/// Runs `connection` under the limits of `activity` (see [`idle`]) until
/// it ends. `stop` and an idle connection end it gracefully: the first without
/// a bound (the shutdown grace cuts it), the second within [`idle::HEAD`]. A
/// slow head or a stalled write drops it.
pub(super) async fn watch<C: Future>(
    mut connection: std::pin::Pin<&mut C>,
    graceful: impl Fn(std::pin::Pin<&mut C>),
    activity: &Activity,
    stop: &CancellationToken,
) {
    let idle = loop {
        let at = activity.deadline().map(|(at, _)| at);
        let wait = async {
            match at {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = connection.as_mut() => return,
            _ = stop.cancelled() => break false,
            _ = activity.changed() => {}
            _ = wait => match activity.deadline() {
                Some((at, Cut::Hard)) if at <= tokio::time::Instant::now() => return,
                Some((at, Cut::Idle)) if at <= tokio::time::Instant::now() => break true,
                _ => {}
            },
        }
    };
    graceful(connection.as_mut());
    if idle {
        // A client that does not take the end of its last answer must not hold
        // the slot.
        let _ = tokio::time::timeout(idle::HEAD, connection).await;
    } else {
        let _ = connection.await;
    }
}

/// A connection's socket, plain or under TLS.
pub(super) trait Socket: AsyncRead + AsyncWrite + Unpin + Send + 'static {
    /// Makes the close of this socket a reset, not an end in order.
    fn reset_on_close(&self);
}

impl Socket for TcpStream {
    fn reset_on_close(&self) {
        // Fails when the client has already ended the connection.
        if let Err(e) = self.set_zero_linger() {
            tracing::debug!("reset: {e}");
        }
    }
}

impl<I: Socket> Socket for TlsStream<I> {
    fn reset_on_close(&self) {
        self.get_ref().0.reset_on_close();
    }
}

/// A connection over memory has no reset.
#[cfg(test)]
impl Socket for tokio::io::DuplexStream {
    fn reset_on_close(&self) {}
}

/// `io` is the connection's socket.
pub(super) async fn serve_http1<I>(
    builder: http1::Builder,
    io: I,
    mut client: Client,
    stop: CancellationToken,
) where
    I: Socket,
{
    let activity = Activity::new(false);
    client.activity = Some(Arc::clone(&activity));
    let io = TokioIo::new(Tracked::new(io, Arc::clone(&activity), I::reset_on_close));
    let service = service_fn(move |request| client.clone().call(request));
    // `with_upgrades` lets the Watch Party room socket take over the stream.
    let mut connection = std::pin::pin!(builder.serve_connection(io, service).with_upgrades());
    watch(
        connection.as_mut(),
        |c| c.graceful_shutdown(),
        &activity,
        &stop,
    )
    .await;
}

/// `io` is the connection's socket.
pub(super) async fn serve_http2<I>(
    builder: http2::Builder<TokioExecutor>,
    io: I,
    mut client: Client,
    stop: CancellationToken,
) where
    I: Socket,
{
    let activity = Activity::new(true);
    client.activity = Some(Arc::clone(&activity));
    let io = TokioIo::new(Tracked::new(io, Arc::clone(&activity), I::reset_on_close));
    let service = service_fn(move |request| client.clone().call(request));
    let mut connection = std::pin::pin!(builder.serve_connection(io, service));
    watch(
        connection.as_mut(),
        |c| c.graceful_shutdown(),
        &activity,
        &stop,
    )
    .await;
}
