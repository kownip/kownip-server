//! The time limits of a connection that hyper cannot hold on its own. Its one
//! `header_read_timeout` runs from the moment it waits for a request head, so it
//! cannot be short for a slow head and long for an idle kept-alive connection at
//! once (measured: an idle connection closed at 10.001 s). A request in flight
//! has no limit in hyper at all: a body that never comes, or a client that
//! never reads, holds the socket for good. The limits here close those holes,
//! and each waits on the socket, never on a handler:
//!
//! - HTTP/1.1: a request head must be complete [`HEAD`] after its first byte
//!   arrived (a client that trickles bytes is cut then);
//! - a connection with no request in flight is closed after [`IDLE`]: for
//!   HTTP/1.1 without traffic, for HTTP/2 counted from the end of its last
//!   stream (ping answers and trickled header frames are not requests);
//! - a request body that stops coming for [`BODY`] ends the request
//!   ([`body`], also over HTTP/2);
//! - a write that makes no progress for [`WRITE_STALL`] (a client that does not
//!   read) closes the connection;
//! - a connection that became a WebSocket has no idle limit. Only the write
//!   stall applies.
//!
//! A handler that is silent (a stream between events, a slow query) is never
//! waiting on the socket, so none of these limits touch it.
//!
//! The same socket also knows how an HTTP/1.1 connection must end
//! ([`Activity::broke_off`]).

use std::collections::HashMap;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::Notify;
use tokio::time::Instant;

/// The longest between the first byte of a request head and its end.
pub const HEAD: Duration = Duration::from_secs(10);
/// The longest a connection may sit without a request in flight. A client that
/// reuses a connection (a player between two range requests) is quiet for
/// longer than [`HEAD`], so this is a minute, as long as the HTTP/2 ping.
pub const IDLE: Duration = Duration::from_secs(60);
/// The longest a request body may stall while the server waits for it.
pub const BODY: Duration = Duration::from_secs(30);
/// The longest a response may make no progress: the socket takes less than
/// [`WRITE_PROGRESS`] while data waits, or hyper is not asked for the next
/// frame. Five minutes, because a paused player (a browser, AVPlayer, rclone on
/// a long `/x/` or `/dav` file) stops reading and may stay paused a while; the
/// per-address share bounds what that costs.
pub const WRITE_STALL: Duration = Duration::from_secs(300);
/// What must be delivered within [`WRITE_STALL`] to count as progress. A client
/// that reads one byte a minute is stalled, one at 55 bytes a second is not.
pub(crate) const WRITE_PROGRESS: usize = 16 * 1024;
/// A request body that ends the request when no data comes for [`BODY`].
pub fn body<B>(body: B) -> tower_http::timeout::TimeoutBody<B> {
    tower_http::timeout::TimeoutBody::new(BODY, body)
}

/// What the connection did last, shared by its socket, its requests and its
/// watcher.
pub struct Activity {
    state: Mutex<State>,
    /// Woken when a deadline may have moved earlier.
    changed: Notify,
}

struct State {
    http2: bool,
    in_flight: usize,
    /// HTTP/1.1: the last traffic. HTTP/2: the last start or end of a stream.
    last: Instant,
    head_since: Option<Instant>,
    /// Since when data waits and the socket has not taken [`WRITE_PROGRESS`].
    write_stalled: Option<Instant>,
    /// What the socket took since `write_stalled`.
    write_taken: usize,
    /// Response bodies whose last frame went to hyper, which has not asked for
    /// the next one yet, by id and since when.
    handed: HashMap<u64, Instant>,
    next_body: u64,
    /// Response bodies that hyper still holds.
    bodies: usize,
    /// A response body ended with an error.
    failed: bool,
    upgraded: bool,
}

/// What to do with a connection whose deadline passed.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Cut {
    /// A slow head or a stalled write: close at once.
    Hard,
    /// Idle: finish and close.
    Idle,
}

impl Activity {
    pub fn new(http2: bool) -> Arc<Activity> {
        Arc::new(Activity {
            state: Mutex::new(State {
                http2,
                in_flight: 0,
                last: Instant::now(),
                head_since: None,
                write_stalled: None,
                write_taken: 0,
                handed: HashMap::new(),
                next_body: 0,
                bodies: 0,
                failed: false,
                upgraded: false,
            }),
            changed: Notify::new(),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read(&self) {
        let mut s = self.state();
        if s.http2 {
            return;
        }
        s.last = Instant::now();
        if s.in_flight == 0 && s.head_since.is_none() && !s.upgraded {
            s.head_since = Some(s.last);
            drop(s);
            self.changed.notify_one();
        }
    }

    /// The socket took `n` bytes.
    fn wrote(&self, n: usize) {
        let mut s = self.state();
        if s.write_stalled.is_some() {
            s.write_taken += n;
            if s.write_taken >= WRITE_PROGRESS {
                s.write_stalled = None;
            }
        }
        if !s.http2 {
            s.last = Instant::now();
        }
    }

    /// A write could not go on: the socket is full.
    fn write_pending(&self) {
        let mut s = self.state();
        if s.write_stalled.is_none() {
            s.write_stalled = Some(Instant::now());
            s.write_taken = 0;
            drop(s);
            self.changed.notify_one();
        }
    }

    /// Everything waiting went out: the answer is done.
    fn write_done(&self) {
        self.state().write_stalled = None;
    }

    /// A response body gives hyper its next frame: hyper has to ask again.
    fn body_handed(&self, id: u64) {
        self.state().handed.insert(id, Instant::now());
        self.changed.notify_one();
    }

    /// Hyper asks a response body for a frame.
    fn body_asked(&self, id: u64) {
        self.state().handed.remove(&id);
    }

    fn new_body(&self) -> u64 {
        let mut s = self.state();
        s.next_body += 1;
        s.bodies += 1;
        s.next_body
    }

    /// Hyper drops a response body, at its end or before.
    fn body_dropped(&self, id: u64) {
        let mut s = self.state();
        s.handed.remove(&id);
        s.bodies -= 1;
    }

    /// Whether an HTTP/1.1 connection that ends now cuts an answer off. An
    /// answer without a length then lacks its last chunk, but AVPlayer takes it
    /// for whole when the connection closes in order. Such a connection must
    /// end in a reset. Over HTTP/2 hyper resets the stream.
    fn broke_off(&self) -> bool {
        let s = self.state();
        !s.http2 && !s.upgraded && (s.failed || s.bodies > 0)
    }

    /// Whether the connection is HTTP/2.
    pub fn is_http2(&self) -> bool {
        self.state().http2
    }

    /// A request head is complete and its handler starts. The guard ends it
    /// when the response, body included, is dropped.
    pub fn begin(self: &Arc<Self>) -> Arc<Flight> {
        let mut s = self.state();
        s.in_flight += 1;
        s.head_since = None;
        s.last = Instant::now();
        drop(s);
        self.changed.notify_one();
        Arc::new(Flight(Arc::clone(self)))
    }

    /// The connection is handed over (a WebSocket): no limit of this module
    /// applies any more.
    pub fn upgraded(&self) {
        self.state().upgraded = true;
        self.changed.notify_one();
    }

    /// The next time to look at the connection, and what then.
    pub fn deadline(&self) -> Option<(Instant, Cut)> {
        let s = self.state();
        let stall = s
            .write_stalled
            .into_iter()
            .chain(s.handed.values().copied())
            .min()
            .map(|since| (since + WRITE_STALL, Cut::Hard));
        let other = if s.upgraded || s.in_flight > 0 {
            None
        } else if let Some(since) = s.head_since {
            Some((since + HEAD, Cut::Hard))
        } else {
            Some((s.last + IDLE, Cut::Idle))
        };
        [stall, other]
            .into_iter()
            .flatten()
            .min_by_key(|(at, _)| *at)
    }

    /// Resolves when a deadline may have moved earlier.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }
}

/// A request that is being answered. Shared: a WebSocket on HTTP/2 keeps its
/// stream counted for as long as its task holds a [`Tunnel`].
pub struct Flight(Arc<Activity>);

/// What a handler that takes the connection over (a WebSocket) holds for the
/// life of the tunnel, so its stream stays a request in flight. Over HTTP/2
/// the stream, not the connection, is the tunnel.
#[derive(Clone)]
pub struct Tunnel(#[allow(dead_code)] pub Arc<Flight>);

impl Drop for Flight {
    fn drop(&mut self) {
        let mut s = self.0.state();
        s.in_flight = s.in_flight.saturating_sub(1);
        // A stream that ends is traffic for HTTP/1.1 and the mark for HTTP/2.
        s.last = Instant::now();
        drop(s);
        self.0.changed.notify_one();
    }
}

/// A connection's socket that reports its traffic to an [`Activity`]. When it
/// is dropped in the middle of an answer, `reset` makes its close a reset.
pub struct Tracked<I> {
    inner: I,
    activity: Arc<Activity>,
    reset: fn(&I),
}

impl<I> Tracked<I> {
    pub fn new(inner: I, activity: Arc<Activity>, reset: fn(&I)) -> Self {
        Tracked {
            inner,
            activity,
            reset,
        }
    }
}

impl<I> Drop for Tracked<I> {
    fn drop(&mut self) {
        if self.activity.broke_off() {
            (self.reset)(&self.inner);
        }
    }
}

impl<I: AsyncRead + Unpin> AsyncRead for Tracked<I> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.activity.read();
        }
        polled
    }
}

impl<I: AsyncWrite + Unpin> AsyncWrite for Tracked<I> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, data);
        match polled {
            Poll::Pending => self.activity.write_pending(),
            Poll::Ready(Ok(n)) if n > 0 => self.activity.wrote(n),
            Poll::Ready(_) => {}
        }
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.inner).poll_flush(cx);
        match polled {
            Poll::Pending => self.activity.write_pending(),
            Poll::Ready(_) => self.activity.write_done(),
        }
        polled
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        match polled {
            Poll::Pending => self.activity.write_pending(),
            Poll::Ready(Ok(n)) if n > 0 => self.activity.wrote(n),
            Poll::Ready(_) => {}
        }
        polled
    }
}

/// A response body that tells the connection when hyper does not come back for
/// its next frame. A body that returns Pending is the handler being silent, and
/// never counts; a frame that hyper does not ask past (a client that does not
/// read: a full socket, or no HTTP/2 window) counts from the frame on. It also
/// keeps the request in flight until the body is dropped.
pub struct Watched {
    body: axum::body::Body,
    activity: Arc<Activity>,
    id: u64,
    _flight: Arc<Flight>,
}

impl Watched {
    pub fn new(body: axum::body::Body, activity: Arc<Activity>, flight: Arc<Flight>) -> Self {
        let id = activity.new_body();
        Watched {
            body,
            activity,
            id,
            _flight: flight,
        }
    }
}

impl http_body::Body for Watched {
    type Data = bytes::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        self.activity.body_asked(self.id);
        let polled = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(polled, Poll::Ready(Some(Ok(_)))) && !http_body::Body::is_end_stream(&self.body)
        {
            self.activity.body_handed(self.id);
        }
        if matches!(polled, Poll::Ready(Some(Err(_)))) {
            self.activity.state().failed = true;
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        http_body::Body::is_end_stream(&self.body)
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::Body::size_hint(&self.body)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.activity.body_dropped(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_handler_that_panics_ends_its_request() {
        let activity = Activity::new(false);
        let flight = activity.begin();
        assert_eq!(activity.deadline(), None, "a request is in flight");
        let handler = tokio::spawn(async move {
            let _flight = flight;
            panic!("handler");
        });
        assert!(handler.await.is_err());
        assert!(
            activity.deadline().is_some(),
            "the request is still counted"
        );
    }
}
