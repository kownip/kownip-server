// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/nntp/src/pool.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot, watch, Notify, OwnedSemaphorePermit};
use tokio::time::timeout;

use super::article::Body;
use super::client::{BodySink, Received};
#[cfg(test)]
use super::connection::validate_message_id;
use super::connection::{Commands, Connection, Endpoint, Progress, Replies};
use super::downloads::{Ask, Downloads, Permit};
use super::metrics::{Meter, Outcome, Reason, Workload};
use super::{Error, Need, Stage, Step};

/// Retries after this request's own read failed at the connection level (stale idle
/// socket, stall) before giving up.
const MAX_RETRIES: usize = 2;
/// Re-dispatches of requests lost unanswered when their connection died under another
/// request; bounds a provider that drops every connection.
const MAX_UNANSWERED: usize = 16;
/// After a connect fails with no other connection live or connecting, requests fail
/// fast for this long instead of each waiting out its own connect.
const CONNECT_BACKOFF: Duration = Duration::from_secs(1);
/// A connect that never reached the provider while others are open holds back new
/// connects for [`CONNECT_BACKOFF`], doubling up to this while they keep failing.
const MAX_CONNECT_BACKOFF: Duration = Duration::from_secs(30);
/// A refused connect shrinks the limit to the connections we have; it then regrows by
/// one per step.
const THROTTLE_STEP: Duration = Duration::from_secs(5);
/// Playback gives up waiting for a download slot and connection after this long.
pub(crate) const STREAM_WAIT: Duration = Duration::from_secs(30);
/// Playback waits at most this long (or half the endpoint timeout) for a new connection
/// while another is live, then pipelines on that one.
const STREAM_CONNECT_WAIT: Duration = Duration::from_secs(3);
/// From this effective limit up, background work leaves one connection slot for playback.
const STREAM_HEADROOM_MIN_CONNECTIONS: usize = 4;
/// From this effective limit up, the download queue leaves two connection slots for
/// health checks instead of one.
const HEALTH_RESERVE_TWO_CONNECTIONS: usize = 16;

/// Connection slots of a pool limited to `limit` that the download queue leaves to
/// health checks, so they never starve behind it: none for a single connection, two
/// from [`HEALTH_RESERVE_TWO_CONNECTIONS`] up, else one. Part of the limit, never
/// added to it.
pub(crate) const fn health_reserve(limit: usize) -> usize {
    if limit <= 1 {
        0
    } else if limit < HEALTH_RESERVE_TWO_CONNECTIONS {
        1
    } else {
        2
    }
}

/// Connection slots a request of `workload` leaves idle or unopened for more urgent
/// work in a pool limited to `limit`: playback takes any; background work leaves one
/// for playback from [`STREAM_HEADROOM_MIN_CONNECTIONS`] up, and the download queue
/// also leaves the [`health_reserve`].
const fn headroom(workload: Workload, limit: usize) -> usize {
    let stream = if limit >= STREAM_HEADROOM_MIN_CONNECTIONS {
        1
    } else {
        0
    };
    match workload {
        Workload::Stream | Workload::Probe => 0,
        Workload::Health => stream,
        Workload::Queue => stream + health_reserve(limit),
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PoolConfig {
    /// Provider connection limit; never exceeded.
    pub max_connections: usize,
    /// BODY requests in flight per connection.
    pub pipeline_depth: usize,
    /// Connections with nothing to do for this long are closed, down to
    /// `min_connections`; those are kept alive with keepalives instead.
    pub idle_timeout: Duration,
    /// Warm floor: idle connections are not closed below this many.
    /// [`Client::warm`](super::Client::warm) reopens the ones that die.
    pub min_connections: usize,
}

/// How deep read-ahead must pipeline to keep a pool's connections busy: one reply coming
/// in, and as many requests on their way as a round trip takes replies. What is sent
/// cannot be taken back, so more only makes a read at a new place wait longer, and is
/// wasted when the reader went there for good.
struct Pace {
    downloads: Arc<Downloads>,
    /// The pool's place in `downloads`.
    pool: usize,
    config: PoolConfig,
    measured: Mutex<Measured>,
}

#[derive(Default)]
struct Measured {
    /// From a request's send to its reply, on a connection that had no other reply to
    /// wait for.
    latency: Option<Duration>,
    /// From a body's first bytes to its last.
    transfer: Option<Duration>,
}

impl Measured {
    /// Each sample moves the average by an eighth of the difference.
    fn average(old: &mut Option<Duration>, sample: Duration) {
        *old = Some(old.map_or(sample, |old| (old * 7 + sample) / 8));
    }

    /// Requests to keep on each connection, `most` until measured.
    fn depth(&self, most: usize) -> usize {
        let (Some(latency), Some(transfer)) = (self.latency, self.transfer) else {
            return most;
        };
        let on_their_way = latency
            .as_nanos()
            .div_ceil(transfer.as_nanos().max(1))
            .clamp(1, most as u128);
        (1 + usize::try_from(on_their_way).unwrap_or(most)).min(most)
    }
}

impl Pace {
    fn new(config: PoolConfig, downloads: &Arc<Downloads>) -> Self {
        Self {
            pool: downloads.join(config.max_connections * config.pipeline_depth),
            downloads: Arc::clone(downloads),
            config,
            measured: Mutex::default(),
        }
    }

    /// Takes the times of one body: `latency` when its request waited for no other reply.
    fn body(&self, latency: Option<Duration>, transfer: Duration) {
        let most = self.config.pipeline_depth;
        let depth = {
            let mut measured = self.measured.lock().unwrap_or_else(PoisonError::into_inner);
            let before = measured.depth(most);
            if let Some(latency) = latency {
                Measured::average(&mut measured.latency, latency);
            }
            Measured::average(&mut measured.transfer, transfer);
            let depth = measured.depth(most);
            drop(measured);
            (depth != before).then_some(depth)
        };
        if let Some(depth) = depth {
            self.downloads
                .set_ahead(self.pool, self.config.max_connections * depth);
        }
    }
}

/// Connections to one provider. Each connection is owned by its own task, which
/// pipelines requests and reads every reply to completion, so a caller that stops
/// waiting never desynchronises the connection.
pub(crate) struct Pool {
    endpoint: Endpoint,
    config: PoolConfig,
    downloads: Arc<Downloads>,
    pace: Arc<Pace>,
    /// Requests holding a ticket.
    busy: Arc<AtomicUsize>,
    /// Connection tasks running.
    live: Arc<AtomicUsize>,
    state: Arc<Mutex<State>>,
    /// Shared with the pools this one replaced for the same provider account.
    account: Arc<Account>,
    /// Set once replaced or removed: no connection stays idle.
    retired: Arc<AtomicBool>,
    /// Counts every failed connect, background ones included.
    meter: Meter,
    stream_wait: Duration,
}

/// What the pools of one provider account share across a
/// [`Client::replace`](super::Client::replace): one connection count, held to
/// the newest pool's limit, so connections an older pool still has count too.
pub(crate) struct Account {
    /// Connections open or connecting, across the pools.
    slots: AtomicUsize,
    /// `max_connections` of the newest pool; replaced ones open within it too.
    max: AtomicUsize,
    /// Wakes requests waiting for a connection or a slot, in any of the pools.
    changed: Arc<Notify>,
}

impl Account {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            slots: AtomicUsize::new(0),
            max: AtomicUsize::new(max),
            changed: Arc::default(),
        })
    }

    fn used(&self) -> usize {
        self.slots.load(Ordering::SeqCst)
    }

    /// Takes a slot while fewer than `limit` are used.
    fn reserve(&self, limit: usize) -> bool {
        self.slots
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < limit).then(|| n + 1)
            })
            .is_ok()
    }

    fn release(&self) {
        self.slots.fetch_sub(1, Ordering::SeqCst);
        self.changed.notify_waiters();
    }
}

#[derive(Default)]
struct State {
    workers: Vec<Worker>,
    connecting: usize,
    /// `(limit, since)` after the provider turned a connect away while others were up.
    throttle: Option<(usize, Instant)>,
    /// Set when a connect could not reach the provider while others were up.
    backoff: Option<Backoff>,
    /// Last connect failure on a pool with nothing else live.
    failed_at: Option<Instant>,
    /// Why that connect failed; cleared once one succeeds.
    connect_error: Option<Arc<str>>,
    connected: bool,
}

#[derive(Clone, Copy)]
struct Backoff {
    until: Instant,
    delay: Duration,
    failures: u32,
}

impl State {
    /// Until when new connects wait; never while nothing is open, so an outage still
    /// gets noticed.
    fn held(&self, open: usize) -> Option<Instant> {
        self.backoff
            .map(|backoff| backoff.until)
            .filter(|&until| open > 0 && Instant::now() < until)
    }

    /// Effective connection limit, regrowing one per [`THROTTLE_STEP`] after a throttle.
    fn limit(&self, max: usize) -> usize {
        self.throttle.map_or(max, |(limit, since)| {
            let steps = since.elapsed().as_secs() / THROTTLE_STEP.as_secs();
            limit
                .saturating_add(usize::try_from(steps).unwrap_or(usize::MAX))
                .min(max)
        })
    }

    /// Holds back new connects after one that `started` failed to reach the provider;
    /// `true` when this starts a new run of failures.
    fn back_off(&mut self, started: Instant, now: Instant) -> bool {
        match &mut self.backoff {
            // Judged by start time: a slow failure is still a retry, not a new run.
            Some(backoff) if started < backoff.until + backoff.delay => {
                backoff.failures += 1;
                // A burst started before the hold fails within it; only a retry after it lengthens it.
                if started >= backoff.until {
                    backoff.delay = (backoff.delay * 2).min(MAX_CONNECT_BACKOFF);
                    backoff.until = now + backoff.delay;
                }
                false
            }
            _ => {
                self.backoff = Some(Backoff {
                    until: now + CONNECT_BACKOFF,
                    delay: CONNECT_BACKOFF,
                    failures: 1,
                });
                true
            }
        }
    }
}

/// Why [`Pool::fetch`] failed.
pub(crate) enum Failure {
    /// No connection could be opened and none was live: the provider is unreachable.
    Connect(Error),
    Request(Error),
}

struct Worker {
    tx: mpsc::Sender<Request>,
    load: Arc<AtomicUsize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Body,
    Stat,
}

/// Who a request is for, so its completion lands in the right counters.
#[derive(Clone)]
pub(crate) struct Tag {
    pub(crate) workload: Workload,
    pub(crate) meter: Option<Meter>,
    /// Expected decoded size, for the request's weight.
    pub(crate) size: Option<u32>,
    pub(crate) stage: Option<Arc<watch::Sender<Step>>>,
    pub(crate) progress: Option<Progress>,
    /// Expected `=ypart` offset; see [`Connection::read_body_with`].
    pub(crate) begin: Option<u64>,
    /// Gets bodies whose caller left before they arrived.
    pub(crate) sink: Option<Arc<OnceLock<BodySink>>>,
    /// Waits for a connection with nothing in flight rather than pipeline behind
    /// another request: a hedge queued behind a slow article is as slow as it.
    pub(crate) fresh: bool,
    /// Whether a read waits for it, which lets it go before read-ahead.
    pub(crate) need: Need,
    pub(crate) received: Option<Received>,
    pub(crate) slot: Option<Arc<OwnedSemaphorePermit>>,
}

impl Tag {
    pub(crate) fn new(workload: Workload) -> Self {
        Self {
            workload,
            meter: None,
            size: None,
            stage: None,
            progress: None,
            begin: None,
            sink: None,
            fresh: false,
            need: Need::now(),
            slot: None,
            received: None,
        }
    }

    pub(crate) fn stage(&self, stage: Stage) {
        if let Some(tx) = &self.stage {
            tx.send_modify(|step| *step = step.to(stage));
        }
    }
}

type Reply = Result<Option<Body>, Error>;

/// One attempt on one connection. Records its outcome exactly once: when answered,
/// before the caller sees the reply, or else when dropped. The ticket then releases
/// the permit and connection load.
struct Request {
    command: Command,
    message_id: String,
    /// `None` answers a STAT. Taken by [`answer`](Self::answer).
    reply: Option<oneshot::Sender<Reply>>,
    tag: Tag,
    started: Instant,
    /// When it was sent, if its connection had no other reply to wait for.
    alone: Option<Instant>,
    recorded: bool,
    _ticket: Ticket,
}

impl Request {
    fn answer(mut self, result: Reply) {
        let reply = self.reply.take();
        let bytes = match &result {
            Ok(Some(body)) => u32::try_from(body.data.len()).unwrap_or(u32::MAX),
            _ => 0,
        };
        let ended = match &result {
            // The caller stopped waiting; the reply was drained anyway.
            _ if reply.as_ref().is_none_or(oneshot::Sender::is_closed) => Outcome::Cancelled,
            Ok(_) => Outcome::Retrieved,
            Err(error) => Outcome::of(error),
        };
        self.record(ended, bytes);
        if let Some(reply) = reply.filter(|r| !r.is_closed()) {
            let _ = reply.send(result);
        } else if let (Ok(Some(body)), Some(sink)) =
            (&result, self.tag.sink.as_ref().and_then(|s| s.get()))
        {
            sink(&self.message_id, self.tag.workload, body, true);
        }
    }

    fn record(&mut self, outcome: Outcome, bytes: u32) {
        self.recorded = true;
        // The reader first: see `Received`.
        if let Some(received) = self.tag.received.as_ref().filter(|_| bytes > 0) {
            received.tell(bytes);
        }
        if let Some(meter) = &self.tag.meter {
            meter.request(self.tag.workload, outcome, bytes, self.started.elapsed());
        }
        if matches!(outcome, Outcome::Retrieved | Outcome::Cancelled) {
            self.tag.stage(Stage::Done);
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if self.recorded {
            return;
        }
        // Unanswered: the connection died, or the caller left before it was sent.
        if self.reply.as_ref().is_none_or(oneshot::Sender::is_closed) {
            self.record(Outcome::Cancelled, 0);
        } else {
            // Re-dispatched, so not a provider failure; the error that ended the
            // connection is counted on the request it hit.
            self.tag.meter = None;
            self.record(Outcome::NotRetrieved(Reason::Network), 0);
        }
    }
}

/// Held for exactly the life of one request; dropping it is the completion.
struct Ticket {
    /// Before the permit: the request it lets in looks for the least loaded connection.
    _load: Load,
    _download: Permit,
    _busy: Load,
    /// Last: the request it lets in finds this connection idle.
    _slot: Option<Arc<OwnedSemaphorePermit>>,
}

pub(crate) struct Load(Arc<AtomicUsize>, Option<Arc<Notify>>);

impl Load {
    pub(crate) fn acquire(load: &Arc<AtomicUsize>) -> Self {
        load.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(load), None)
    }

    /// A connection's load; its release wakes requests waiting for an idle one.
    fn watched(load: &Arc<AtomicUsize>, changed: &Arc<Notify>) -> Self {
        load.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(load), Some(Arc::clone(changed)))
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
        if let Some(changed) = &self.1 {
            changed.notify_waiters();
        }
    }
}

impl Pool {
    /// `downloads` caps in-flight requests across every provider sharing it.
    pub(crate) fn new(
        endpoint: Endpoint,
        config: PoolConfig,
        downloads: Arc<Downloads>,
    ) -> Result<Self, Error> {
        if config.max_connections == 0 || config.pipeline_depth == 0 {
            return Err(Error::InvalidArgument("pool config"));
        }
        Ok(Self {
            endpoint,
            config,
            pace: Arc::new(Pace::new(config, &downloads)),
            downloads,
            busy: Arc::default(),
            live: Arc::default(),
            state: Arc::default(),
            account: Account::new(config.max_connections),
            retired: Arc::default(),
            meter: Meter::none(),
            stream_wait: STREAM_WAIT,
        })
    }

    pub(crate) fn set_meter(&mut self, meter: Meter) {
        self.meter = meter;
    }

    /// The connection count, alive while a pool or a connection still uses it.
    pub(crate) const fn account(&self) -> &Arc<Account> {
        &self.account
    }

    /// Takes over the connection count of the provider account's older pools:
    /// connections they still have count against this pool's limit until they close.
    pub(crate) fn join_account(&mut self, account: Arc<Account>) {
        account
            .max
            .store(self.config.max_connections, Ordering::SeqCst);
        self.account = account;
    }

    /// Keeps no connection idle any more, warm floor or not: idle ones close
    /// now, busy ones once their requests are done.
    pub(crate) fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.close_idle();
        self.account.changed.notify_waiters();
    }

    /// How long interactive requests wait for a request slot and a connection.
    pub(crate) const fn with_stream_wait(mut self, wait: Duration) -> Self {
        self.stream_wait = wait;
        self
    }

    #[cfg(test)]
    pub(crate) fn downloads(&self) -> Arc<Downloads> {
        Arc::clone(&self.downloads)
    }

    /// Whether the provider has the article: `Ok` if so, [`Error::NotFound`] if not.
    #[cfg(test)]
    pub(crate) async fn stat(&self, message_id: &str) -> Result<(), Error> {
        validate_message_id(message_id)?;
        match self
            .fetch(Command::Stat, message_id, &Tag::new(Workload::Stream))
            .await
        {
            Ok(_) => Ok(()),
            Err(Failure::Connect(error) | Failure::Request(error)) => Err(error),
        }
    }

    /// Opens connections concurrently until `connections` (capped at the limit) are open
    /// or connecting. Best effort: failures are left to the next request.
    pub(crate) async fn prewarm(&self, connections: usize) {
        let reserved = {
            let mut state = self.lock();
            state.workers.retain(|w| !w.tx.is_closed());
            let open = state.workers.len() + state.connecting;
            let backoff = open == 0
                && state
                    .failed_at
                    .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF);
            let limit = self.limit(&state);
            let wanted =
                if backoff || state.held(open).is_some() || self.retired.load(Ordering::SeqCst) {
                    0
                } else {
                    connections.min(limit).saturating_sub(open)
                };
            let reserved = (0..wanted)
                .take_while(|_| self.account.reserve(limit))
                .count();
            state.connecting += reserved;
            reserved
        };
        // Dropping a new connection's load leaves it idle in the pool.
        join_all((0..reserved).map(|_| self.open(self.connecting(), None))).await;
    }

    /// Closes connections with no request on them.
    pub(crate) fn close_idle(&self) {
        self.lock()
            .workers
            .retain(|w| !w.tx.is_closed() && w.load.load(Ordering::Relaxed) > 0);
    }

    pub(crate) const fn max_connections(&self) -> usize {
        self.config.max_connections
    }

    pub(crate) const fn min_connections(&self) -> usize {
        self.config.min_connections
    }

    /// Download slots one request holds: one per started MB of article, up to the pipeline
    /// depth, so large articles keep about one connection's worth of bytes in flight each
    /// (a seek then waits behind less) while small ones still pipeline.
    fn weight(&self, size: Option<u32>) -> usize {
        const UNIT: u32 = 1_000_000;
        size.map_or(1, |size| {
            (size.div_ceil(UNIT) as usize).clamp(1, self.config.pipeline_depth)
        })
    }

    /// Whether a playback hedge of `size` bytes would get a permit and an idle or new
    /// connection right now. A snapshot, not a reservation.
    pub(crate) fn can_hedge(&self, size: u32) -> bool {
        if !self
            .downloads
            .can_acquire(Workload::Stream, self.weight(Some(size)))
        {
            return false;
        }
        let state = self.lock();
        let live = state.workers.iter().filter(|w| !w.tx.is_closed());
        let idle = live.clone().any(|w| w.load.load(Ordering::Relaxed) == 0);
        let open = live.count() + state.connecting;
        let backed_off = open == 0
            && state
                .failed_at
                .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF);
        let used = open.max(self.account.used());
        let spare = used < self.limit(&state) && !backed_off && state.held(open).is_none();
        drop(state);
        idle || spare
    }

    /// In-flight requests per mille of capacity.
    pub(crate) fn busy_permille(&self) -> usize {
        let capacity = self.config.max_connections * self.config.pipeline_depth;
        self.busy().saturating_mul(1000) / capacity
    }

    /// Requests in flight or queued on a connection.
    pub(crate) fn busy(&self) -> usize {
        self.busy.load(Ordering::Relaxed)
    }

    /// Open connections.
    pub(crate) fn live(&self) -> usize {
        self.live.load(Ordering::Relaxed)
    }

    /// Connection tasks taking requests, and how many of them have none.
    pub(crate) fn connections(&self) -> (usize, usize) {
        let state = self.lock();
        let open = state.workers.iter().filter(|w| !w.tx.is_closed());
        let idle = open
            .clone()
            .filter(|w| w.load.load(Ordering::Relaxed) == 0)
            .count();
        let open = open.count();
        drop(state);
        (open, idle)
    }

    /// Whether a connection ever opened, why the last connect failed while none was
    /// open (cleared when one opens), connects in progress and the effective limit.
    pub(crate) fn connect_status(&self) -> (bool, Option<Arc<str>>, usize, usize) {
        let state = self.lock();
        let limit = self.limit(&state);
        (
            state.connected,
            state.connect_error.clone(),
            state.connecting,
            limit,
        )
    }

    /// [`body`](Self::body) or [`stat`](Self::stat) for a validated message-id.
    #[allow(clippy::significant_drop_tightening)] // False positive: the permit moves into the ticket.
    pub(crate) async fn fetch(
        &self,
        command: Command,
        message_id: &str,
        tag: &Tag,
    ) -> Result<Option<Body>, Failure> {
        let (mut failed, mut unanswered) = (0, 0);
        let stream = tag.workload.interactive();
        // Shared by retries; only admission waits spend it, not transfers.
        let mut budget = self.stream_wait;
        loop {
            let admitted = tokio::time::Instant::now();
            let deadline = stream.then(|| admitted + budget);
            tag.stage(Stage::Permit);
            let acquire = self.downloads.acquire(Ask {
                pool: self.pace.pool,
                workload: tag.workload,
                weight: self.weight(tag.size),
                need: tag.need.clone(),
            });
            let download = match deadline {
                Some(deadline) => tokio::time::timeout_at(deadline, acquire)
                    .await
                    .map_err(|_| Failure::Request(Error::Unavailable))?,
                None => acquire.await,
            }
            .ok_or(Failure::Request(Error::Closed))?;
            tag.stage(Stage::Connection);
            let (tx, load) = self.worker(tag.workload, tag.fresh, deadline).await?;
            budget = budget.saturating_sub(admitted.elapsed());
            tag.stage(Stage::Pipeline);
            let ticket = Ticket {
                _load: load,
                _download: download,
                _busy: Load::acquire(&self.busy),
                _slot: tag.slot.clone(),
            };
            let request = Request {
                command,
                message_id: message_id.to_owned(),
                reply: None,
                tag: tag.clone(),
                started: Instant::now(),
                alone: None,
                recorded: false,
                _ticket: ticket,
            };
            match dispatch(&tx, request).await {
                // Playback fails over to the next provider rather than wait out another stall.
                Some(Err(Error::Timeout)) if stream => {
                    return Err(Failure::Request(Error::Timeout));
                }
                // A 400 ends the session (RFC 3977 §3.2.1); the server closes after it.
                Some(Err(
                    Error::Closed | Error::Io(_) | Error::Timeout | Error::Status { code: 400, .. },
                )) if failed < MAX_RETRIES => {
                    failed += 1;
                }
                Some(result) => return result.map_err(Failure::Request),
                None if unanswered < MAX_UNANSWERED => unanswered += 1,
                None => return Err(Failure::Request(Error::Closed)),
            }
        }
    }

    /// An idle connection, else a new one while the limit allows, else the least loaded;
    /// with the requests already on it and its id. An interactive request that tires of
    /// a connect leaves it running in its own task and pipelines on a live connection
    /// instead. A `fresh` request never pipelines: it waits for an idle connection instead.
    /// Background work leaves its [`headroom`] of idle or unopened slots (for playback,
    /// and from the download queue for health checks) and waits for pending connections
    /// before pipelining.
    /// Past the admission `deadline` it fails as [`Error::Unavailable`], except that a
    /// cold connect it started itself runs on, so a hung provider is blamed for it.
    async fn worker(
        &self,
        workload: Workload,
        fresh: bool,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<(mpsc::Sender<Request>, Load), Failure> {
        let stream = workload.interactive();
        let (mut impatient, mut first) = (false, true);
        loop {
            // A spent budget still takes a connection that is free right away.
            if !std::mem::take(&mut first)
                && deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline)
            {
                return Err(Failure::Request(Error::Unavailable));
            }
            let mut changed = pin!(self.account.changed.notified());
            changed.as_mut().enable();
            let (reserved, live, held) = {
                let mut state = self.lock();
                state.workers.retain(|w| !w.tx.is_closed());
                let open = state.workers.len() + state.connecting;
                let limit = self.limit(&state);
                let held = state.held(open);
                // Counts the connections replaced pools of the account still have.
                let used = open.max(self.account.used());
                let headroom = headroom(workload, limit);
                let hold_headroom = headroom > 0 && {
                    let idle = state
                        .workers
                        .iter()
                        .filter(|worker| worker.load.load(Ordering::Relaxed) == 0)
                        .count();
                    idle + limit.saturating_sub(used) <= headroom
                };
                let spare = used < limit && !hold_headroom && held.is_none();
                let live = !state.workers.is_empty();
                let best = state
                    .workers
                    .iter()
                    .filter(|worker| !hold_headroom || worker.load.load(Ordering::Relaxed) > 0)
                    .min_by_key(|w| w.load.load(Ordering::Relaxed));
                let reserved = match best {
                    // Spread before pipelining: providers cap bandwidth per connection,
                    // and a slot still connecting is idle soon (a cold start's prewarm).
                    Some(w)
                        if (!hold_headroom && w.load.load(Ordering::Relaxed) == 0)
                            || (!fresh && (impatient || (!spare && state.connecting == 0))) =>
                    {
                        return Ok((w.tx.clone(), Load::watched(&w.load, &self.account.changed)));
                    }
                    _ if deadline
                        .is_some_and(|deadline| tokio::time::Instant::now() >= deadline) =>
                    {
                        return Err(Failure::Request(Error::Unavailable));
                    }
                    _ if open == 0
                        && state
                            .failed_at
                            .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF) =>
                    {
                        return Err(Failure::Connect(Error::Unavailable));
                    }
                    _ if spare => {
                        if !self.account.reserve(limit) {
                            // Another pool of the account took the slot: look again.
                            continue;
                        }
                        state.connecting += 1;
                        true
                    }
                    // Every slot is still connecting.
                    _ => false,
                };
                drop(state);
                (reserved, live, held)
            };
            if reserved {
                let now = tokio::time::Instant::now();
                // A detached connect keeps only the endpoint's own deadline.
                let until = deadline
                    .filter(|_| !(stream && live))
                    .map(|deadline| deadline.max(now + STREAM_CONNECT_WAIT));
                let mut open = Box::pin(self.open(self.connecting(), until));
                let opened = if stream && live {
                    let mut patience = now + STREAM_CONNECT_WAIT.min(self.endpoint.timeout() / 2);
                    if let Some(deadline) = deadline {
                        patience = patience.min(deadline);
                    }
                    if let Ok(opened) = tokio::time::timeout_at(patience, &mut open).await {
                        opened
                    } else {
                        // Joins the pool idle if it ever connects.
                        tokio::spawn(open);
                        impatient = true;
                        continue;
                    }
                } else {
                    open.await
                };
                if let Some((tx, load)) = opened? {
                    return Ok((tx, load));
                }
                continue;
            }
            let wake = match (held.map(tokio::time::Instant::from), deadline) {
                (Some(held), Some(deadline)) => Some(held.min(deadline)),
                (held, deadline) => held.or(deadline),
            };
            match wake {
                Some(until) => {
                    let _ = tokio::time::timeout_at(until, changed).await;
                }
                None => changed.await,
            }
        }
    }

    fn limit(&self, state: &State) -> usize {
        state
            .limit(self.config.max_connections)
            .min(self.account.max.load(Ordering::SeqCst))
    }

    /// `None` when the connect was refused but other connections can take the request.
    /// The connect ends by `until` or the endpoint timeout, whichever comes first.
    fn open(
        &self,
        connecting: Connecting,
        until: Option<tokio::time::Instant>,
    ) -> impl Future<Output = Result<Option<(mpsc::Sender<Request>, Load)>, Failure>> + Send + 'static
    {
        let (endpoint, config) = (self.endpoint.clone(), self.config);
        let live = Arc::clone(&self.live);
        let retired = Arc::clone(&self.retired);
        let pace = Arc::clone(&self.pace);
        let meter = self.meter.clone();
        async move {
            let mut connecting = connecting;
            let started = Instant::now();
            let limit = tokio::time::Instant::now() + endpoint.timeout();
            let until = until.map_or(limit, |until| until.min(limit));
            let conn = match Connection::connect_staged_until(&endpoint, until).await {
                Ok(conn) => conn,
                Err((stage, error)) => {
                    meter.connect_failed(&error);
                    let mut state = connecting.lock();
                    let live = state.workers.iter().filter(|w| !w.tx.is_closed()).count();
                    // Excludes this attempt, whose slot `connecting` still holds.
                    let others = live + state.connecting - 1;
                    let now = Instant::now();
                    let (host, port) = (endpoint.host(), endpoint.port());
                    let reason = error.connect_problem();
                    let stage_label = stage.label();
                    let result = if others == 0 {
                        // Warn once per outage; retries while it lasts are debug.
                        if state.failed_at.replace(now).is_none() {
                            tracing::warn!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                "cannot connect to provider"
                            );
                        } else {
                            tracing::debug!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                "provider connect retry failed"
                            );
                        }
                        state.connect_error = Some(reason.into());
                        Err(Failure::Connect(error))
                    } else {
                        if stage.reached() {
                            // Turned away after accepting: likely the provider's connection
                            // limit, which the connections we hold do not exceed.
                            let limit = live.max(1);
                            if state
                                .throttle
                                .replace((limit, now))
                                .is_none_or(|(old, _)| old != limit)
                            {
                                tracing::warn!(
                                    host,
                                    port,
                                    connections = limit,
                                    stage = stage_label,
                                    reason,
                                    "provider refused more connections; limiting pool"
                                );
                            } else {
                                tracing::debug!(
                                    host,
                                    port,
                                    connections = limit,
                                    stage = stage_label,
                                    reason,
                                    "provider still refuses more connections"
                                );
                            }
                        } else if state.back_off(started, now) {
                            tracing::warn!(
                                host,
                                port,
                                connections = live,
                                stage = stage_label,
                                reason,
                                "cannot open more connections to provider; retrying later"
                            );
                        } else {
                            tracing::debug!(
                                host,
                                port,
                                connections = live,
                                stage = stage_label,
                                reason,
                                "provider connect retry failed"
                            );
                        }
                        // A hung handshake is a provider fault the breaker must hear of.
                        match error {
                            Error::Timeout if stage.reached() => Err(Failure::Request(error)),
                            _ => Ok(None),
                        }
                    };
                    drop(state);
                    drop(connecting);
                    return result;
                }
            };
            let (tx, rx) = mpsc::channel(config.pipeline_depth);
            let load = Arc::new(AtomicUsize::new(0));
            let acquired = Load::watched(&load, &connecting.changed);
            tokio::spawn(run(
                Live::acquire(&live, connecting.slot.take()),
                conn,
                rx,
                pace,
                Retiring {
                    pool: retired,
                    load: Arc::clone(&load),
                    released: Arc::clone(&connecting.changed),
                },
                endpoint.host().to_owned(),
            ));
            let mut state = connecting.lock();
            if let Some(backoff) = state.backoff.take() {
                tracing::info!(
                    host = endpoint.host(),
                    port = endpoint.port(),
                    failures = backoff.failures,
                    "provider connects work again"
                );
            }
            state.failed_at = None;
            state.connect_error = None;
            state.connected = true;
            state.workers.push(Worker {
                tx: tx.clone(),
                load,
            });
            // A throttle set while these connects were pending must not hold below them.
            let open = state.workers.iter().filter(|w| !w.tx.is_closed()).count();
            if state.throttle.is_some() && open > state.limit(config.max_connections) {
                state.throttle = Some((open, Instant::now()));
            }
            drop(state);
            drop(connecting);
            Ok(Some((tx, acquired)))
        }
    }

    /// Reserves nothing itself: the caller already counted the slot in `connecting`
    /// and in the account.
    fn connecting(&self) -> Connecting {
        Connecting {
            state: Arc::clone(&self.state),
            changed: Arc::clone(&self.account.changed),
            slot: Some(Arc::clone(&self.account)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Drives every future to completion concurrently, discarding outputs.
pub(crate) async fn join_all<F: Future>(futures: impl IntoIterator<Item = F>) {
    let mut pending: Vec<Pin<Box<F>>> = futures.into_iter().map(Box::pin).collect();
    poll_fn(|cx| {
        pending.retain_mut(|future| future.as_mut().poll(cx).is_pending());
        if pending.is_empty() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

/// `None` when the connection went away before this request was answered.
async fn dispatch(tx: &mpsc::Sender<Request>, mut request: Request) -> Option<Reply> {
    let (reply, response) = oneshot::channel();
    request.reply = Some(reply);
    tx.send(request).await.ok()?;
    response.await.ok()
}

/// Releases a reserved connection slot, also when `connect` fails or is cancelled.
struct Connecting {
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    /// The account slot; a connect that succeeds hands it to its [`Live`].
    slot: Option<Arc<Account>>,
}

impl Connecting {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Connecting {
    fn drop(&mut self) {
        self.lock().connecting -= 1;
        if let Some(account) = self.slot.take() {
            account.slots.fetch_sub(1, Ordering::SeqCst);
        }
        self.changed.notify_waiters();
    }
}

/// What a connection task needs to close once its pool is retired.
struct Retiring {
    /// The pool's retired flag.
    pool: Arc<AtomicBool>,
    /// Requests holding the connection.
    load: Arc<AtomicUsize>,
    /// Notified when a load is released.
    released: Arc<Notify>,
}

/// One running connection task: counted in its pool until it exits or retires
/// itself, and holding its account slot until this is dropped.
struct Live {
    live: Option<Arc<AtomicUsize>>,
    slot: Option<Arc<Account>>,
}

impl Live {
    fn acquire(live: &Arc<AtomicUsize>, slot: Option<Arc<Account>>) -> Self {
        live.fetch_add(1, Ordering::Relaxed);
        Self {
            live: Some(Arc::clone(live)),
            slot,
        }
    }

    /// Leaves the pool's count when more than `floor` remain; `false` keeps this one
    /// alive. The slot stays: the socket is still open.
    fn retire(&mut self, floor: usize) -> bool {
        let Some(live) = &self.live else {
            return true;
        };
        let retired = live
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n > floor).then(|| n - 1)
            })
            .is_ok();
        if retired {
            self.live = None;
        }
        retired
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(live) = self.live.take() {
            live.fetch_sub(1, Ordering::Relaxed);
        }
        if let Some(account) = self.slot.take() {
            account.release();
        }
    }
}

/// Owns one connection: keeps up to `pipeline_depth` requests in flight and answers
/// them in order. Exits on idle timeout above the warm floor, pool drop, as soon as no
/// request holds it (`load`) once the pool is `retired`, or on a connection-level
/// error; any requests still queued are dropped, which callers see as unanswered and
/// retry.
///
/// `live` comes before `conn`: parameters drop last to first, so the socket is closed
/// before its slot is free for another connection.
async fn run(
    mut live: Live,
    mut conn: Connection,
    mut rx: mpsc::Receiver<Request>,
    pace: Arc<Pace>,
    retiring: Retiring,
    host: String,
) {
    let config = pace.config;
    let mut in_flight = VecDeque::with_capacity(config.pipeline_depth);
    loop {
        if in_flight.is_empty() {
            let Retiring {
                pool: retired,
                load,
                released,
            } = &retiring;
            let retiring = retired.load(Ordering::SeqCst);
            let next = match rx.try_recv() {
                Ok(request) => Ok(Some(request)),
                Err(_) if retiring => {
                    let mut wake = pin!(released.notified());
                    wake.as_mut().enable();
                    // Nothing on its way: a request that picked this connection holds its load.
                    if load.load(Ordering::SeqCst) == 0 {
                        return;
                    }
                    let woken = timeout(
                        config.idle_timeout,
                        poll_fn(|cx| {
                            if let Poll::Ready(request) = rx.poll_recv(cx) {
                                return Poll::Ready(Some(request));
                            }
                            wake.as_mut().poll(cx).map(|()| None)
                        }),
                    )
                    .await;
                    match woken {
                        Ok(Some(request)) => Ok(request),
                        // A load was released: look again.
                        Ok(None) => continue,
                        Err(elapsed) => Err(elapsed),
                    }
                }
                Err(_) => timeout(config.idle_timeout, rx.recv()).await,
            };
            match next {
                Ok(Some(request)) => enqueue(conn.halves().0, &mut in_flight, request, true),
                Ok(None) => return,
                Err(_) if live.retire(if retiring { 0 } else { config.min_connections }) => {
                    return;
                }
                Err(_) => {
                    if conn.keepalive().await.is_err() {
                        return;
                    }
                    continue;
                }
            }
        }
        while in_flight.len() < config.pipeline_depth {
            match rx.try_recv() {
                Ok(request) => {
                    let alone = in_flight.is_empty();
                    enqueue(conn.halves().0, &mut in_flight, request, alone);
                }
                Err(_) => break,
            }
        }
        let (commands, replies) = conn.halves();
        if let Err(error) = commands.flush().await {
            let head = in_flight.pop_front();
            dropped(&host, &error, in_flight.len() + rx.len());
            if let Some(request) = head {
                request.answer(Err(error));
            }
            return;
        }
        let Some(request) = in_flight.pop_front() else {
            continue;
        };
        request.tag.stage(Stage::Reply);
        // The requests behind it moved up: a slow article ahead of them is not theirs.
        for behind in &in_flight {
            behind.tag.stage(Stage::Pipeline);
        }
        let (result, began) = {
            let mut reply = pin!(read_reply(replies, &request));
            loop {
                tokio::select! {
                    biased;
                    result = &mut reply => break result,
                    // Sent at once, not after this reply, so its answer is on its way
                    // by then.
                    Some(next) = rx.recv(), if in_flight.len() + 1 < config.pipeline_depth => {
                        enqueue(commands, &mut in_flight, next, false);
                        // A few hundred bytes at most: the socket takes them without the
                        // provider reading on, so the reply does not wait long.
                        if let Err(error) = commands.flush().await {
                            break (Err(error), None);
                        }
                    }
                }
            }
        };
        let reusable = result
            .as_ref()
            .map_or_else(Error::is_connection_reusable, |_| true);
        if let (false, Err(error)) = (reusable, &result) {
            dropped(&host, error, in_flight.len() + rx.len());
        }
        if let (Ok(Some(_)), Some(began)) = (&result, began) {
            pace.body(request.alone.map(|sent| began - sent), began.elapsed());
        }
        // A dropped receiver means the caller was cancelled; the reply is drained anyway.
        request.answer(result);
        if !reusable {
            return;
        }
    }
}

/// Reads the reply to `request`, telling its stages; and when a body began.
async fn read_reply(replies: &mut Replies, request: &Request) -> (Reply, Option<Instant>) {
    let tag = &request.tag;
    let mut began = None;
    let reply = match request.command {
        Command::Body => replies
            .read_body_with(tag.progress.as_ref(), tag.begin, || {
                began.get_or_insert_with(Instant::now);
                tag.stage(Stage::Transfer);
            })
            .await
            .map(Some),
        Command::Stat => replies.read_stat().await.map(|()| None),
    };
    (reply, began)
}

/// Expected now and then (provider resets, stalls); the requests are re-dispatched.
fn dropped(host: &str, error: &Error, requeued: usize) {
    tracing::debug!(host, reason = %error, requeued, "provider connection dropped");
}

/// Queues `request` to be sent; `alone` when no reply is outstanding.
fn enqueue(
    commands: &mut Commands,
    in_flight: &mut VecDeque<Request>,
    mut request: Request,
    alone: bool,
) {
    // The caller left while it was queued: sending it would only delay the requests
    // behind it. Dropping records it cancelled.
    if request
        .reply
        .as_ref()
        .is_none_or(oneshot::Sender::is_closed)
    {
        return;
    }
    request.alone = alone.then(Instant::now);
    let sent = match request.command {
        Command::Body => commands.send_body(&request.message_id),
        Command::Stat => commands.send_stat(&request.message_id),
    };
    match sent {
        Ok(()) => in_flight.push_back(request),
        Err(error) => request.answer(Err(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One reply coming in and enough requests on their way to cover the round trip.
    #[test]
    fn read_ahead_is_as_deep_as_the_round_trip_needs() {
        let depth = |latency, transfer| {
            Measured {
                latency: Some(Duration::from_millis(latency)),
                transfer: Some(Duration::from_millis(transfer)),
            }
            .depth(4)
        };
        assert_eq!(Measured::default().depth(4), 4, "not measured yet");
        assert_eq!(depth(20, 85), 2, "near");
        assert_eq!(depth(130, 140), 2, "far, 5 MB/s a connection");
        assert_eq!(depth(130, 80), 3);
        assert_eq!(depth(130, 35), 4, "far and fast: the whole pipeline");
        assert_eq!(depth(130, 0), 4);
    }

    /// Looks at the socket from the other end at the moment it is woken.
    struct SocketProbe {
        peer: std::net::TcpStream,
        was_open: Mutex<Option<bool>>,
    }

    impl std::task::Wake for SocketProbe {
        fn wake(self: Arc<Self>) {
            let until = Instant::now() + Duration::from_millis(200);
            let mut buf = [0; 64];
            let open = loop {
                match std::io::Read::read(&mut &self.peer, &mut buf) {
                    Ok(0) => break false,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= until {
                            break true;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break false,
                }
            };
            self.was_open.lock().unwrap().get_or_insert(open);
        }
    }

    #[tokio::test]
    async fn a_closing_connection_keeps_its_slot_until_its_socket_is_closed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 1,
            idle_timeout: Duration::from_secs(5),
            min_connections: 0,
        };
        let port = listener.local_addr().unwrap().port();
        let pool = crate::nntp::tests::pool_with(port, config, Downloads::new(1, 0));
        let (opened, peer) = tokio::join!(pool.worker(Workload::Stream, false, None), async {
            let (mut peer, _) = listener.accept().await.unwrap();
            tokio::io::AsyncWriteExt::write_all(&mut peer, b"200 ready\r\n")
                .await
                .unwrap();
            peer
        });
        let Ok((tx, load)) = opened else {
            panic!("the connection opens");
        };
        drop((tx, load));
        assert_eq!(pool.account.used(), 1);

        let probe = Arc::new(SocketProbe {
            peer: peer.into_std().unwrap(),
            was_open: Mutex::new(None),
        });
        let waker = std::task::Waker::from(Arc::clone(&probe));
        let mut released = pin!(pool.account.changed.notified());
        assert!(released
            .as_mut()
            .poll(&mut std::task::Context::from_waker(&waker))
            .is_pending());
        // Ends run(); the next notification is its slot going back.
        pool.close_idle();
        let until = Instant::now() + Duration::from_secs(2);
        while probe.was_open.lock().unwrap().is_none() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(pool.account.used(), 0);
        assert_eq!(
            *probe.was_open.lock().unwrap(),
            Some(false),
            "the socket was still open when its slot was free again"
        );
    }
}
