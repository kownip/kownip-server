// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/nntp/src/client.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{watch, OwnedSemaphorePermit};

use super::article::Body;
use super::breaker::{Breaker, Outcome as Verdict};
use super::connection::{validate_message_id, Endpoint, Progress};
use super::downloads::Downloads;
use super::metrics::{Meter, Metrics, Outcome, Unexpected, Workload};
use super::missing::Missing;
use super::pool::{
    health_reserve, join_all, Account, Command, Failure, Pool, PoolConfig, Tag, STREAM_WAIT,
};
use super::{ClientOptions, Error, Need, Provider, Stage, Step};

/// Sees every body a request returns, with the message-id, who asked, and whether the
/// caller had already left (the reply was drained to keep the connection in sync).
pub type BodySink = Box<dyn Fn(&str, Workload, &Body, bool) + Send + Sync>;

/// A future that [`RepairLookup`] returns.
pub type RepairFuture<'a> = Pin<Box<dyn Future<Output = Result<Option<Body>, Error>> + Send + 'a>>;

/// A verified local copy of an article (a PAR2 repair), by message-id. `None` skips the
/// lookup without allocating a future when no repair can exist.
pub type RepairLookup = Box<dyn for<'a> Fn(&'a str) -> Option<RepairFuture<'a>> + Send + Sync>;

/// Told the size of every article a provider delivers, just before [`Metrics`](super::Metrics)
/// counts it: also of a copy nobody waited for in the end.
#[derive(Clone)]
pub struct Received(Arc<dyn Fn(u32) + Send + Sync>);

impl Received {
    #[must_use]
    pub fn new(tell: impl Fn(u32) + Send + Sync + 'static) -> Self {
        Self(Arc::new(tell))
    }

    pub(crate) fn tell(&self, bytes: u32) {
        (self.0)(bytes);
    }
}

impl std::fmt::Debug for Received {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Received")
    }
}

/// What a body request expects and who watches it.
#[derive(Clone, Debug, Default)]
pub struct BodyOpts {
    /// The expected `=ypart` offset: a provider serving another part of the posted file
    /// counts as corrupt and the next provider is tried.
    pub begin: Option<u64>,
    /// Expected decoded size; larger articles take more request slots.
    pub size: Option<u32>,
    /// Receives decoded bytes as they arrive, once wanted.
    pub progress: Option<Progress>,
    /// Told each [`Step`] the request takes.
    pub stage: Option<Arc<watch::Sender<Step>>>,
    /// Set for a body fetched ahead of its reader; `None` is one the caller waits for.
    pub need: Option<Need>,
    /// Told what providers deliver for this request.
    pub received: Option<Received>,
    /// A slot of a limit the caller keeps. It is given back only when the request has left
    /// its connection, also when the caller stopped waiting before that.
    pub slot: Option<Arc<OwnedSemaphorePermit>>,
}

/// One provider's pool, as [`Client::providers`] reports it.
#[derive(Clone, Debug)]
pub struct ProviderState {
    pub key: String,
    pub priority: u32,
    pub backup: bool,
    /// Open connections.
    pub live: usize,
    /// Requests in flight or queued on a connection.
    pub busy: usize,
    /// Open connections with at least one request on them.
    pub active: usize,
    pub max_connections: usize,
    /// The connection limit now: lower than `max_connections` while the provider
    /// refuses connects.
    pub limit: usize,
    /// Connects in progress.
    pub connecting: usize,
    /// Cooldown left while the circuit is open.
    pub open_for: Option<Duration>,
    /// A connection opened since the provider was (re)configured.
    pub connected: bool,
    /// Why the last connect failed with no connection open; cleared when one opens.
    pub connect_error: Option<Arc<str>>,
}

/// Fetches bodies across providers: primaries before backups, then by priority, least
/// busy first within a level, failing over on misses, corrupt articles and provider
/// failures.
pub struct Client {
    options: ClientOptions,
    metrics: Arc<dyn Metrics>,
    stream_wait: Duration,
    /// Requests work on a snapshot, so a swap never cuts off transfers in flight; the old
    /// pools close once their last request finishes.
    providers: RwLock<Arc<[Entry]>>,
    /// The connection count of each provider key, kept while a pool or connection uses
    /// it, so a key removed and added again still counts its old connections. The lock
    /// also serialises [`replace`](Self::replace) calls.
    accounts: Mutex<HashMap<String, Weak<Account>>>,
    missing: Missing,
    sink: Arc<OnceLock<BodySink>>,
    repairs: OnceLock<RepairLookup>,
}

struct Entry {
    provider: Provider,
    pool: Pool,
    breaker: Breaker,
    meter: Meter,
    unexpected: Unexpected,
}

impl Entry {
    /// Request order: lower first.
    fn preference(&self) -> ((bool, u32), bool, bool, usize) {
        // A due probe goes first on its level, or a peer serving every request
        // keeps it from ever being sent.
        let due = self.breaker.probe_due();
        (
            self.provider.level(),
            self.breaker.is_open() && !due,
            !due,
            self.pool.busy_permille(),
        )
    }
}

impl Client {
    /// Without providers, every request fails with [`Error::Unavailable`].
    pub fn new(
        providers: impl IntoIterator<Item = Provider>,
        options: ClientOptions,
        metrics: Arc<dyn Metrics>,
    ) -> Result<Self, Error> {
        Self::build(providers, options, metrics, STREAM_WAIT)
    }

    pub(crate) fn build(
        providers: impl IntoIterator<Item = Provider>,
        options: ClientOptions,
        metrics: Arc<dyn Metrics>,
        stream_wait: Duration,
    ) -> Result<Self, Error> {
        if options.pipeline_depth == 0 {
            return Err(Error::InvalidArgument("pipeline depth"));
        }
        let client = Self {
            options,
            metrics,
            stream_wait,
            providers: RwLock::new(Arc::new([])),
            accounts: Mutex::default(),
            missing: Missing::default(),
            sink: Arc::default(),
            repairs: OnceLock::new(),
        };
        client.replace(providers)?;
        Ok(client)
    }

    /// Switches every new request to `providers`, with fresh circuit breakers, and
    /// forgets which provider lacked which article. The pools replaced or removed keep
    /// no connection idle; connections they still have count against the new pool of
    /// the same key until they close. On an error nothing changes.
    pub fn replace(&self, providers: impl IntoIterator<Item = Provider>) -> Result<(), Error> {
        let mut accounts = self.accounts.lock().unwrap_or_else(PoisonError::into_inner);
        let providers: Vec<Provider> = providers.into_iter().collect();
        let depth = self.options.pipeline_depth;
        let permits = providers
            .iter()
            .map(|p| p.max_connections.max(1) * depth)
            .sum::<usize>()
            .max(1);
        let health_reserve = providers
            .iter()
            .map(|p| health_reserve(p.max_connections.max(1)) * depth)
            .sum::<usize>();
        let downloads = Downloads::new(permits, health_reserve);
        let mut next = Vec::with_capacity(providers.len());
        for provider in providers {
            let endpoint = Endpoint::new(&provider, self.options.timeout)?;
            let max_connections = provider.max_connections.max(1);
            let config = PoolConfig {
                max_connections,
                pipeline_depth: self.options.pipeline_depth,
                idle_timeout: self.options.idle_timeout,
                min_connections: provider.min_connections.min(max_connections),
            };
            let mut pool = Pool::new(endpoint, config, Arc::clone(&downloads))?
                .with_stream_wait(self.stream_wait);
            let meter = Meter::new(&provider.key, Arc::clone(&self.metrics));
            pool.set_meter(meter.clone());
            next.push(Entry {
                provider,
                pool,
                breaker: Breaker::new(),
                meter,
                unexpected: Unexpected::default(),
            });
        }
        for entry in &mut next {
            let key = &entry.provider.key;
            if let Some(account) = accounts.get(key).and_then(Weak::upgrade) {
                entry.pool.join_account(account);
            } else {
                accounts.insert(key.clone(), Arc::downgrade(entry.pool.account()));
            }
        }
        for old in self.snapshot().iter() {
            old.pool.retire();
        }
        accounts.retain(|_, account| account.strong_count() > 0);
        *self
            .providers
            .write()
            .unwrap_or_else(PoisonError::into_inner) = next.into();
        self.missing.clear();
        Ok(())
    }

    /// Sets the [`BodySink`]; only the first call takes effect.
    pub fn set_sink(&self, sink: BodySink) {
        let _ = self.sink.set(sink);
    }

    /// Sets the [`RepairLookup`], asked before any provider; only the first call takes
    /// effect.
    pub fn set_repairs(&self, lookup: RepairLookup) {
        let _ = self.repairs.set(lookup);
    }

    /// Whether a local repair may hold the article, so a caller must not serve filler
    /// for it.
    pub fn may_repair(&self, message_id: &str) -> bool {
        self.repairs
            .get()
            .and_then(|lookup| lookup(message_id))
            .is_some()
    }

    /// The verified local copy, if any. Uses no provider, request slot or metrics.
    pub async fn repaired(
        &self,
        message_id: &str,
        begin: Option<u64>,
    ) -> Result<Option<Body>, Error> {
        if message_id.is_empty() {
            return Ok(None);
        }
        let Some(read) = self.repairs.get().and_then(|lookup| lookup(message_id)) else {
            return Ok(None);
        };
        validate_message_id(message_id)?;
        let body = read.await?;
        let wrong = body.as_ref().is_some_and(|body| {
            body.data.is_empty()
                || body.data.len() > super::MAX_DECODED_LEN
                || body
                    .offset
                    .checked_add(body.data.len() as u64)
                    .is_none_or(|end| end > body.file_size)
                || begin.is_some_and(|begin| begin != body.offset)
        });
        if wrong {
            return Err(Error::Repair(
                "posted range differs from the requested article",
            ));
        }
        Ok(body)
    }

    /// Requests that skipped a provider because it recently lacked the article.
    #[must_use]
    pub fn missing_hits(&self) -> u64 {
        self.missing.hits()
    }

    /// Every configured provider's pool, in configuration order.
    #[must_use]
    pub fn providers(&self) -> Vec<ProviderState> {
        self.snapshot()
            .iter()
            .map(|e| {
                let pool = &e.pool;
                let (open, idle) = pool.connections();
                let (connected, connect_error, connecting, limit) = pool.connect_status();
                ProviderState {
                    key: e.provider.key.clone(),
                    priority: e.provider.priority,
                    backup: e.provider.backup,
                    live: pool.live(),
                    busy: pool.busy(),
                    active: open.saturating_sub(idle),
                    max_connections: pool.max_connections(),
                    limit,
                    connecting,
                    open_for: e.breaker.open_for(),
                    connected,
                    connect_error,
                }
            })
            .collect()
    }

    /// Open connections across providers, and how many have no request on them.
    #[must_use]
    pub fn connections(&self) -> (usize, usize) {
        self.snapshot()
            .iter()
            .map(|e| e.pool.connections())
            .fold((0, 0), |(open, idle), (o, i)| (open + o, idle + i))
    }

    /// Whether the provider a request would try first has room for a [`hedge`](Self::hedge)
    /// of `size` bytes right now: a request slot and an idle or new connection. A
    /// snapshot, not a reservation, and no promise that the provider has the article.
    #[must_use]
    pub fn can_hedge(&self, size: u32) -> bool {
        let providers = self.snapshot();
        providers
            .iter()
            .filter(|entry| !entry.breaker.is_open() || entry.breaker.probe_due())
            .min_by_key(|entry| entry.preference())
            .is_some_and(|entry| entry.pool.can_hedge(size))
    }

    /// Connection limit of the first level.
    #[must_use]
    pub fn max_connections(&self) -> usize {
        let providers = self.snapshot();
        let level = providers.iter().map(|e| e.provider.level()).min();
        providers
            .iter()
            .filter(|e| Some(e.provider.level()) == level)
            .map(|e| e.pool.max_connections())
            .sum()
    }

    fn snapshot(&self) -> Arc<[Entry]> {
        Arc::clone(
            &self
                .providers
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Opens up to `connections` across the first healthy level, split by connection
    /// limits, so a stream's first reads skip the handshakes.
    pub async fn prewarm(&self, connections: usize) {
        let providers = self.snapshot();
        let healthy = || providers.iter().filter(|e| !e.breaker.is_open());
        let Some(level) = healthy().map(|e| e.provider.level()).min() else {
            return;
        };
        let pools: Vec<_> = healthy()
            .filter(|e| e.provider.level() == level)
            .map(|e| &e.pool)
            .collect();
        let total: usize = pools.iter().map(|p| p.max_connections()).sum();
        join_all(
            pools
                .iter()
                .map(|p| p.prewarm((connections * p.max_connections()).div_ceil(total.max(1)))),
        )
        .await;
    }

    /// Tops each pool up to its warm floor, skipping open circuits. Failed opens are left
    /// to the pool's connect backoff, not the circuit breaker.
    pub async fn warm(&self) {
        let providers = self.snapshot();
        join_all(
            providers
                .iter()
                .filter(|e| e.pool.min_connections() > 0 && !e.breaker.is_open())
                .map(|e| e.pool.prewarm(e.pool.min_connections())),
        )
        .await;
    }

    /// Fetches and decodes one body (message-id without angle brackets), from a local
    /// repair if there is one, else from the providers.
    ///
    /// [`Error::NotFound`] only when every provider answered that it lacks the article,
    /// or the id is empty (an article the NZB never listed); otherwise the last provider
    /// error, or [`Error::Unavailable`] when open circuits were skipped. A final corrupt
    /// copy becomes [`Error::Unavailable`] when another provider was skipped or failed.
    pub async fn body(
        &self,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
    ) -> Result<Body, Error> {
        if let Some(body) = self.repaired(message_id, opts.begin).await? {
            return Ok(body);
        }
        self.provider_body(message_id, Self::tag(workload, opts))
            .await
    }

    /// A body racing a slow fetch of the same article: waits for an idle connection
    /// rather than pipeline behind another request.
    pub async fn hedge(
        &self,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
    ) -> Result<Body, Error> {
        if let Some(body) = self.repaired(message_id, opts.begin).await? {
            return Ok(body);
        }
        self.provider_hedge(message_id, workload, opts).await
    }

    /// [`body`](Self::body) from providers only, for a caller that asked
    /// [`repaired`](Self::repaired) itself.
    pub(crate) async fn provider_body_with(
        &self,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
    ) -> Result<Body, Error> {
        self.provider_body(message_id, Self::tag(workload, opts))
            .await
    }

    /// [`hedge`](Self::hedge) from providers only.
    pub(crate) async fn provider_hedge(
        &self,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
    ) -> Result<Body, Error> {
        let tag = Tag {
            fresh: true,
            ..Self::tag(workload, opts)
        };
        self.provider_body(message_id, tag).await
    }

    fn tag(workload: Workload, opts: BodyOpts) -> Tag {
        Tag {
            size: opts.size,
            stage: opts.stage,
            progress: opts.progress,
            begin: opts.begin,
            need: opts.need.unwrap_or_else(Need::now),
            received: opts.received,
            slot: opts.slot,
            ..Tag::new(workload)
        }
    }

    async fn provider_body(&self, message_id: &str, tag: Tag) -> Result<Body, Error> {
        let workload = tag.workload;
        let body = self
            .request(Command::Body, message_id, tag)
            .await?
            .ok_or(Error::Protocol)?;
        if let Some(sink) = self.sink.get() {
            sink(message_id, workload, &body, false);
        }
        Ok(body)
    }

    /// Whether a local repair or a provider can serve the article.
    pub async fn stat(&self, message_id: &str, workload: Workload) -> Result<(), Error> {
        if self.repaired(message_id, None).await?.is_some() {
            return Ok(());
        }
        self.request(Command::Stat, message_id, Tag::new(workload))
            .await
            .map(drop)
    }

    async fn request(
        &self,
        command: Command,
        message_id: &str,
        base: Tag,
    ) -> Result<Option<Body>, Error> {
        if message_id.is_empty() {
            return Err(Error::NotFound);
        }
        validate_message_id(message_id)?;
        let workload = base.workload;
        let providers = self.snapshot();
        if providers.is_empty() {
            return Err(Error::Unavailable);
        }
        let mut order: Vec<_> = providers.iter().collect();
        order.sort_by_cached_key(|entry| entry.preference());

        let mut last_error = None;
        let mut skipped = false;
        // Some attempt ended in a provider failure rather than an answer.
        let mut failed = false;
        // The first provider that missed or failed, for rescue counts.
        let mut first_miss: Option<(&str, Outcome)> = None;
        // When every circuit is open, try them anyway: the fault is likely ours.
        for force in [false, true] {
            let mut attempted = false;
            for entry in &order {
                let key = entry.provider.key.as_str();
                if self.missing.contains(key, message_id) {
                    first_miss.get_or_insert((key, Outcome::NotFound));
                    continue;
                }
                let Some(attempt) = entry.breaker.attempt(force) else {
                    skipped = true;
                    continue;
                };
                attempted = true;
                let tag = Tag {
                    meter: Some(entry.meter.clone()),
                    sink: Some(Arc::clone(&self.sink)),
                    ..base.clone()
                };
                let result = entry.pool.fetch(command, message_id, &tag).await;
                // No slot in time says nothing about the provider: the attempt drops unrecorded.
                if matches!(result, Err(Failure::Request(Error::Unavailable))) {
                    skipped = true;
                    continue;
                }
                if let Err(Failure::Request(error @ (Error::Status { .. } | Error::Protocol))) =
                    &result
                {
                    let code = match error {
                        Error::Status { code, .. } => Some(*code),
                        _ => None,
                    };
                    if let Some(suppressed) = entry.unexpected.log(code, Instant::now()) {
                        tracing::warn!(
                            provider = key,
                            reason = %error,
                            suppressed,
                            "provider sent an unexpected reply; trying the next provider"
                        );
                    }
                }
                let (verdict, error) = match result {
                    Ok(body) => {
                        // Only a delivered body proves the provider fully healthy.
                        attempt.finish(if body.is_some() {
                            Verdict::Success
                        } else {
                            Verdict::Miss
                        });
                        if let Some((from, reason)) = first_miss {
                            entry.meter.rescued(from, reason);
                        }
                        return Ok(body);
                    }
                    Err(Failure::Request(Error::NotFound)) => (Verdict::Miss, None),
                    Err(Failure::Request(
                        error @ (Error::CrcMismatch { .. } | Error::Yenc(_) | Error::TooLarge),
                    )) => (Verdict::Miss, Some(error)),
                    Err(
                        Failure::Connect(error)
                        | Failure::Request(error @ Error::Status { code: 502, .. }),
                    ) => (Verdict::Fatal, Some(error)),
                    Err(Failure::Request(error)) => (Verdict::Failure, Some(error)),
                };
                failed |= matches!(verdict, Verdict::Failure | Verdict::Fatal);
                if verdict == Verdict::Miss && error.is_none() {
                    self.missing.insert(key, message_id);
                }
                first_miss.get_or_insert_with(|| {
                    (key, error.as_ref().map_or(Outcome::NotFound, Outcome::of))
                });
                if attempt.finish(verdict) {
                    entry.meter.tripped();
                }
                last_error = error.map(|e| (e, &entry.meter)).or(last_error);
            }
            if attempted || !skipped || force {
                break;
            }
            skipped = false;
        }
        base.stage(Stage::Done);
        Err(match last_error {
            // A skipped or failed provider may hold an intact copy.
            Some((Error::CrcMismatch { .. } | Error::Yenc(_) | Error::TooLarge, meter))
                if skipped || failed =>
            {
                meter.failed(workload);
                Error::Unavailable
            }
            Some((error, meter)) => {
                meter.failed(workload);
                error
            }
            None if skipped => Error::Unavailable,
            None => Error::NotFound,
        })
    }

    /// Request slots nobody holds.
    #[cfg(test)]
    pub(crate) fn free_permits(&self) -> usize {
        self.snapshot()
            .first()
            .map_or(0, |e| e.pool.downloads().available_permits())
    }
}
