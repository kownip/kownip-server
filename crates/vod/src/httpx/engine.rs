//! Shared asset loading and source revalidation for HTTP requests.
use super::indexwriter::{IndexWriter, Pending, SaveJob};
use super::{
    Asset, AssetLease, AuthorizerRequest, CacheEntry, LoadEvent, MetadataCache, ReadCounters,
};
use crate::{
    context::Context,
    error::{Error, Result},
    lru::LruMap,
    segment,
    source::{self, Id, Source},
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// How many files the engine remembers the container format of.
pub(super) const MAX_INDEX_FORMATS: usize = 1024;

/// One load shared by the concurrent requests for an asset. It runs under its
/// own context, not under the context of the request that started it: a
/// request that goes away leaves the load running while another still waits
/// for it, and the load is cancelled only when no request waits any more.
struct Flight {
    state: Mutex<FlightState>,
    done: Condvar,
    /// The load's context (and read context), cancelled when the last waiter
    /// leaves before the load is done.
    ctx: Context,
    cancel: crate::context::CancelFunc,
}

struct FlightState {
    result: Option<Result<u64>>,
    /// The requests that wait for the result: the leader, which runs the
    /// load, and every follower.
    waiters: usize,
    /// Every waiter left before the result and the load was cancelled: the
    /// flight takes no new waiters, and its result is not an answer.
    abandoned: bool,
}

impl Flight {
    fn new() -> Self {
        let (ctx, cancel) = Context::background().with_cancel();
        Flight {
            state: Mutex::new(FlightState {
                result: None,
                waiters: 1,
                abandoned: false,
            }),
            done: Condvar::new(),
            ctx,
            cancel,
        }
    }
}

/// The leader's duty to publish its flight's result. A load that panics
/// publishes an error on the way out (V-R1): the waiters answer it and the
/// flight leaves the map, so the next request loads again. Before, the flight
/// stayed in the map without a result and every later request on the file
/// joined it and waited until its own deadline.
struct Lead<'a> {
    flights: &'a Mutex<HashMap<Id, Arc<Flight>>>,
    id: &'a Id,
    flight: &'a Arc<Flight>,
    done: bool,
}

impl Lead<'_> {
    fn finish(mut self, result: Result<u64>) {
        self.done = true;
        self.publish(result);
    }
    // The flight locks guard a few field and map updates and nothing that
    // can panic, so they are never poisoned and `unwrap` stays.
    fn publish(&self, result: Result<u64>) {
        let mut flights = self.flights.lock().unwrap();
        self.flight.state.lock().unwrap().result = Some(result);
        if flights
            .get(self.id)
            .is_some_and(|f| Arc::ptr_eq(f, self.flight))
        {
            flights.remove(self.id);
        }
        drop(flights);
        self.flight.done.notify_all();
    }
}

impl Drop for Lead<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.publish(Err(crate::error::Error::new(format!(
                "the load of {:?} panicked",
                self.id
            ))));
        }
    }
}

/// One request's place in a [`Flight`]. It leaves when its context is done
/// (on the cancelling thread) or when it gives up waiting, whichever comes
/// first, and only once.
struct Waiter {
    flight: Arc<Flight>,
    left: std::sync::atomic::AtomicBool,
}

impl Waiter {
    fn leave(&self) {
        if self.left.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut state = self.flight.state.lock().unwrap();
        if state.result.is_some() {
            return;
        }
        state.waiters -= 1;
        let abandon = state.waiters == 0;
        if abandon {
            state.abandoned = true;
        }
        drop(state);
        // Wake a follower whose own request ended, so it stops waiting.
        self.flight.done.notify_all();
        if abandon {
            self.flight.cancel.cancel();
        }
    }
}

/// Everything an Authorizer sees before the source is opened. The ID is passed
/// as raw bytes; see [`Id`].
pub type AuthorizerFn = Arc<dyn Fn(&AuthorizerRequest, &Id) -> Result<()> + Send + Sync>;
/// The request hook the server fires after a response was written.
pub type RequestHook = Arc<dyn Fn(&super::RequestEvent) + Send + Sync>;
/// The load hook the engine fires once per memory miss.
pub type LoadHook = Arc<dyn Fn(&LoadEvent) + Send + Sync>;

/// The parse outcome a LoadEvent reports.
pub(super) struct LoadOutcome {
    pub source: &'static str,
    /// The index to save. Whoever takes the outcome submits it.
    pub save: Option<SaveJob>,
}

/// counts every ReadAt the parse path makes, for the load event.
pub(super) struct CountingFile<'a> {
    inner: &'a dyn source::File,
    calls: AtomicU64,
    bytes: AtomicU64,
}
impl<'a> CountingFile<'a> {
    pub(super) fn new(inner: &'a dyn source::File) -> Self {
        Self {
            inner,
            calls: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    }
    fn stats(&self) -> (u64, i64) {
        (
            self.calls.load(Ordering::Relaxed),
            self.bytes.load(Ordering::Relaxed) as i64,
        )
    }
}
impl source::File for CountingFile<'_> {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let (n, error) = self.inner.read_at(buf, off);
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        (n, error)
    }
    fn read_at_access(
        &self,
        buf: &mut [u8],
        off: i64,
        access: source::Access,
    ) -> (usize, Option<Error>) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let (n, error) = self.inner.read_at_access(buf, off, access);
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        (n, error)
    }
    fn close(&self) -> Result<()> {
        self.inner.close()
    }
    fn size(&self) -> i64 {
        self.inner.size()
    }
    fn mod_time(&self) -> crate::gotime::Time {
        self.inner.mod_time()
    }
    fn version(&self) -> String {
        self.inner.version()
    }
    fn on_demand(&self) -> bool {
        self.inner.on_demand()
    }
}

/// Why [`Engine::close_report`] failed.
#[derive(Debug)]
pub enum CloseError {
    /// The metadata cache, or a pending background index write, did not settle
    /// inside the close timeout.
    TimedOut,
    /// The transcode session manager's close returned an error: its context was
    /// cancelled or had expired while a supervisor was still exiting.
    Transcode(Error),
}

/// Request engine. Each cached entry owns the exact file used to parse it.
pub struct Engine {
    source: Arc<dyn Source>,
    pub segment_conf: segment::Conf,
    pub cache: MetadataCache,
    pub counters: Arc<ReadCounters>,
    max_metadata_size: u64,
    pub(super) ignore_edit_list: bool,
    /// Matroska files with Cues at or above this size load through their
    /// Cues instead of a whole-file scan (see `cues.rs`).
    mkv_cues_min_size: u64,
    /// How long a subtitle route waits for a Cues-loaded asset's subtitle
    /// build (the whole-document routes), or for a window another request
    /// is reading (the segmented routes).
    pub(super) subtitle_wait: Duration,
    revalidate: Option<Duration>,
    flights: Mutex<HashMap<Id, Arc<Flight>>>,
    loads: AtomicU64,
    index: Option<Arc<dyn crate::indexstore::IndexStore>>,
    /// Interrupted reads of transport streams.
    pub(super) ts_scans: crate::tsdemux::Shelf,
    pub(super) index_formats: Mutex<LruMap<(Id, String), crate::media::FormatId>>,
    index_hits: AtomicU64,
    index_misses: AtomicU64,
    index_parses: AtomicU64,
    index_writes: Pending,
    pub(super) index_writer: IndexWriter,
    pub(crate) transcode: OnceLock<super::TranscodeRuntime>,
    pub(super) fillers: super::filler::Fillers,
    load_hook: Option<LoadHook>,
    pub(crate) authorizer: Option<AuthorizerFn>,
    pub(crate) on_request: Option<RequestHook>,
    /// For the engine's own problem lines (an index read, encode or write
    /// failure; a subtitle track dropped) and the request line.
    pub(crate) logger: crate::transcode::log::Logger,
    /// The probes the media server stored (`set_stored_probe`).
    stored_probe: Option<Arc<dyn StoredProbe>>,
}

/// The probe a media server stored for an item (`api::ProbeStore`), read
/// back when the item loads to be served: what a Cues load
/// (`super::load_lazy`) cannot know without reading the end of the file.
pub trait StoredProbe: Send + Sync {
    /// The last frame of each track the probe of `id` at `version`
    /// measured. `None` when no probe of that version is stored.
    fn last_frames(&self, id: &Id, version: &str) -> Result<Option<Vec<StoredLastFrame>>>;
}

/// One track's last frame in a stored probe ([`StoredProbe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredLastFrame {
    /// The track's position in the asset's tracks.
    pub track: usize,
    /// What the probe saw at that position, to check it is the same track:
    /// its type, and the timescale of a `Starts` time (0 with `NoFrames`).
    pub media_type: crate::media::MediaType,
    pub timescale: u32,
    pub frame: crate::media::LastFrame,
}
impl Engine {
    pub fn new(source: Arc<dyn Source>, segment_duration: u64) -> Result<Self> {
        let mut conf = segment::Conf {
            segment_duration: if segment_duration == 0 {
                4000
            } else {
                segment_duration
            },
            ..Default::default()
        };
        conf.init_config()?;
        let index_writes = Pending::default();
        Ok(Self {
            source,
            segment_conf: conf,
            cache: MetadataCache::new(64),
            counters: Arc::default(),
            max_metadata_size: 64 << 20,
            ignore_edit_list: false,
            mkv_cues_min_size: super::DEFAULT_MKV_CUES_MIN_SIZE,
            subtitle_wait: super::DEFAULT_SUBTITLE_WAIT,
            revalidate: Some(Duration::from_secs(2)),
            flights: Mutex::new(HashMap::new()),
            loads: AtomicU64::new(0),
            index: None,
            index_formats: Mutex::default(),
            ts_scans: Default::default(),
            index_hits: AtomicU64::new(0),
            index_misses: AtomicU64::new(0),
            index_parses: AtomicU64::new(0),
            index_writer: IndexWriter::new(index_writes.clone()),
            index_writes,
            transcode: OnceLock::new(),
            fillers: Default::default(),
            load_hook: None,
            authorizer: None,
            on_request: None,
            logger: crate::transcode::log::Logger::default(),
            stored_probe: None,
        })
    }
    /// Sets the logger for the engine's own lines and for the request line.
    /// Call it before serving starts.
    pub fn set_logger(&mut self, logger: crate::transcode::log::Logger) {
        self.logger = logger;
    }
    /// The engine's logger, for the serving paths that build a line themselves.
    pub(crate) fn logger(&self) -> &crate::transcode::log::Logger {
        &self.logger
    }
    /// SetLoadHook registers the memory-miss hook. Called once at construction.
    pub fn set_load_hook(&mut self, hook: LoadHook) {
        self.load_hook = Some(hook);
    }
    /// SetAuthorizer registers the per-request authorizer. It runs after the
    /// route has been parsed and before the source is opened.
    pub fn set_authorizer(&mut self, authorizer: AuthorizerFn) {
        self.authorizer = Some(authorizer);
    }
    /// Where a Cues-loaded asset finds its stored probe (see
    /// [`StoredProbe`]); without one, its transcode grid counts from the
    /// file's stated duration. Call it before serving starts.
    pub fn set_stored_probe(&mut self, store: Arc<dyn StoredProbe>) {
        self.stored_probe = Some(store);
    }
    /// SetOnRequest registers the request hook.
    pub fn set_on_request(&mut self, hook: RequestHook) {
        self.on_request = Some(hook);
    }
    /// Whether transcoding was wired by `enable_transcode`.
    pub fn transcode_enabled(&self) -> bool {
        self.transcode.get().is_some()
    }
    /// The answer to every request for a conversion by a viewer whose film
    /// cannot be converted (`transcode::session::ERR_REFUSED`).
    pub(super) fn conversion_refused(&self, viewer: &str) -> Option<Error> {
        let refusal = self.transcode.get()?.manager.refusal(viewer)?;
        Some(super::transcode::transcode_http_error(&refusal))
    }
    /// Install a transcode runtime built by an embedding caller (the public
    /// API configures the manager itself so the hardware policy is wired). It
    /// may come while the engine serves; an engine keeps its first one.
    pub fn set_transcode(&self, runtime: super::TranscodeRuntime) {
        let _ = self.transcode.set(runtime);
    }
    /// None requests a version check on every load; zero restores the default.
    /// Mirrors nginx-vod-module's `vod_ignore_edit_list`. Set it before the
    /// engine serves: parsed assets are cached with the setting in force.
    /// Matroska files with Cues at or above `size` bytes load through their
    /// Cues: metadata-only probes and manifests, per-segment cluster reads
    /// (see `cues.rs` for what that costs). `u64::MAX` turns it off; the
    /// default is `DEFAULT_MKV_CUES_MIN_SIZE`. Call it before serving starts.
    pub fn set_mkv_cues_min_size(&mut self, size: u64) {
        self.mkv_cues_min_size = size;
    }
    /// How long a subtitle route waits for a Cues-loaded asset's subtitle
    /// build before it answers 503; zero restores `DEFAULT_SUBTITLE_WAIT`.
    /// Call it before serving starts.
    pub fn set_subtitle_wait(&mut self, wait: Duration) {
        self.subtitle_wait = if wait.is_zero() {
            super::DEFAULT_SUBTITLE_WAIT
        } else {
            wait
        };
    }
    pub fn set_ignore_edit_list(&mut self, ignore: bool) {
        self.ignore_edit_list = ignore;
    }
    pub fn parse_flags(&self) -> u32 {
        super::container::parse_flags(self.ignore_edit_list)
    }
    pub fn set_revalidate_after(&mut self, interval: Option<Duration>) {
        self.revalidate = interval.map(|d| {
            if d.is_zero() {
                Duration::from_secs(2)
            } else {
                d
            }
        });
    }
    pub fn set_cache_size(&mut self, capacity: usize) {
        let max_bytes = self.cache.max_bytes();
        self.cache = MetadataCache::new(capacity);
        self.cache.set_max_bytes(max_bytes);
    }
    pub fn set_cache_bytes(&self, size: usize) {
        self.cache.set_max_bytes(size);
    }
    /// Invalidate drops the cached metadata and held File for id. The ID is
    /// accepted as any bytes; a non-UTF-8 name is a real ID on Unix.
    pub fn invalidate(&self, id: impl AsRef<[u8]>) {
        self.cache.invalidate(&Id::new(id.as_ref()));
    }
    /// Release stops the transcode runs that only `viewer` used
    /// (see `transcode::session::Manager::release`). Without transcoding there
    /// is nothing to stop. Returns how many runs it stopped.
    pub fn release(&self, viewer: &str) -> usize {
        self.fillers.release(viewer);
        match self.transcode.get() {
            Some(t) => t.manager.release(viewer),
            None => 0,
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn load_count(&self) -> u64 {
        self.loads.load(Ordering::Relaxed)
    }
    pub fn set_index_store(&mut self, store: Arc<dyn crate::indexstore::IndexStore>) {
        self.index = Some(store);
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn index_stats(&self) -> (u64, u64) {
        (
            self.index_hits.load(Ordering::Relaxed),
            self.index_misses.load(Ordering::Relaxed),
        )
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn index_parse_count(&self) -> u64 {
        self.index_parses.load(Ordering::Relaxed)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn flush_index_writes(&self) {
        let _ = self.wait_index_writes(None);
    }
    fn wait_index_writes(&self, deadline: Option<Instant>) -> bool {
        let (lock, cv) = &*self.index_writes;
        let mut pending = lock.lock().unwrap();
        while *pending != 0 {
            if let Some(deadline) = deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                let (next, timeout) = cv.wait_timeout(pending, left).unwrap();
                pending = next;
                if timeout.timed_out() && *pending != 0 {
                    return false;
                }
            } else {
                pending = cv.wait(pending).unwrap();
            }
        }
        true
    }
    /// Closes the transcode stack first (so every ffmpeg run stops and its
    /// source lease is released), then the metadata cache and the background
    /// index writes.
    pub fn close(&self, timeout: Option<Duration>) -> bool {
        matches!(self.close_report(timeout), Some(CloseError::TimedOut))
    }

    /// Close, reporting what went wrong: a metadata cache or index-write
    /// timeout first, then the transcode session manager's own error.
    pub fn close_report(&self, timeout: Option<Duration>) -> Option<CloseError> {
        let timeout = timeout.filter(|d| !d.is_zero());
        let mut transcode_err = None;
        if let Some(t) = self.transcode.get() {
            // The session manager gets the same close timeout, so a wedged
            // ffmpeg cannot hold shutdown past it; a zero timeout waits
            // forever.
            let ctx;
            let _cancel;
            match timeout {
                Some(d) => {
                    let (with_timeout, cancel) =
                        crate::context::Context::background().with_timeout(d);
                    ctx = with_timeout;
                    _cancel = Some(cancel);
                }
                None => {
                    ctx = crate::context::Context::background();
                    _cancel = None;
                }
            }
            transcode_err = t.close(&ctx);
        }
        // One deadline for both waits: the index wait only gets what the cache
        // close left.
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        if self.cache.close(timeout) {
            return Some(CloseError::TimedOut);
        }
        self.index_writer.stop();
        if !self.wait_index_writes(deadline) {
            return Some(CloseError::TimedOut);
        }
        self.index_writer.join();
        transcode_err.map(CloseError::Transcode)
    }

    /// The returned lease owns the handle until it is dropped. `id` is
    /// accepted as any bytes (see [`Id`]).
    pub fn load_asset(&self, ctx: &Context, id: impl AsRef<[u8]>) -> Result<AssetLease> {
        self.load_asset_id(ctx, &Id::new(id.as_ref()))
    }

    /// Byte-exact variant of [`Engine::load_asset`]; callers that already hold
    /// an [`Id`] use this to avoid copying it.
    pub fn load_asset_id(&self, ctx: &Context, id: &Id) -> Result<AssetLease> {
        loop {
            if let Some(lease) = self
                .cache
                .acquire_fresh(id, self.revalidate, Instant::now())
            {
                return Ok(lease);
            }
            let id = self.flight(ctx, id)?;
            if let Some(lease) = self.cache.acquire(id) {
                return Ok(lease);
            }
        }
    }
    /// The cache id of `id` loaded once for every concurrent request: the
    /// first runs the load (see [`Flight`]), the others wait for its result.
    /// A request whose own context ends stops waiting and answers that
    /// context's error.
    fn flight(&self, ctx: &Context, id: &Id) -> Result<u64> {
        loop {
            if self.cache.is_closed() {
                return Err(super::unavailable("engine is closed"));
            }
            let (flight, leader) = {
                let mut flights = self.flights.lock().unwrap();
                let joined = flights.get(id).filter(|flight| {
                    let mut state = flight.state.lock().unwrap();
                    if state.abandoned {
                        return false;
                    }
                    state.waiters += 1;
                    true
                });
                match joined {
                    Some(flight) => (flight.clone(), false),
                    None => {
                        let flight = Arc::new(Flight::new());
                        flights.insert(id.clone(), flight.clone());
                        (flight, true)
                    }
                }
            };
            let waiter = Arc::new(Waiter {
                flight: flight.clone(),
                left: std::sync::atomic::AtomicBool::new(false),
            });
            // Registered with no lock held: it runs inline when `ctx` is
            // already done.
            let _watch = {
                let waiter = waiter.clone();
                ctx.on_done(move || waiter.leave())
            };
            let result = if leader {
                let lead = Lead {
                    flights: &self.flights,
                    id,
                    flight: &flight,
                    done: false,
                };
                let result = crate::source::with_read_context(&flight.ctx, || {
                    self.load_or_revalidate(&flight.ctx, id)
                });
                lead.finish(result.clone());
                result
            } else {
                let mut state = flight.state.lock().unwrap();
                loop {
                    if let Some(result) = &state.result {
                        break result.clone();
                    }
                    if let Some(error) = ctx.err() {
                        drop(state);
                        waiter.leave();
                        return Err(error);
                    }
                    state = match ctx.deadline() {
                        None => flight.done.wait(state).unwrap(),
                        Some(deadline) => {
                            let left = deadline.saturating_duration_since(Instant::now());
                            flight.done.wait_timeout(state, left).unwrap().0
                        }
                    };
                }
            };
            // A load cancelled because every waiter had left is no answer for
            // a request that is still live: it loads again.
            if result.is_err() && flight.state.lock().unwrap().abandoned && ctx.err().is_none() {
                continue;
            }
            return result;
        }
    }
    fn load_or_revalidate(&self, ctx: &Context, id: &Id) -> Result<u64> {
        if let Some((cache_id, entry, checked)) = self.cache.lookup(id) {
            if self
                .revalidate
                .is_some_and(|d| Instant::now().saturating_duration_since(checked) < d)
            {
                return Ok(cache_id);
            }
            let (file, cancel) = self.open_source(ctx, id)?;
            if file.version() == entry.version {
                cancel.cancel();
                let _ = file.close();
                self.cache.mark_checked(cache_id, Instant::now());
                return Ok(cache_id);
            }
            return self.load_entry(ctx, id, Some((file, cancel)));
        }
        self.load_entry(ctx, id, None)
    }
    pub(super) fn open_source(
        &self,
        ctx: &Context,
        id: &Id,
    ) -> Result<(Arc<dyn source::File>, crate::context::CancelFunc)> {
        let (open_ctx, cancel) = ctx.without_cancel().with_cancel();
        match self.source.open(&open_ctx, id) {
            Ok(file) => Ok((Arc::from(file), cancel)),
            Err(error) => {
                cancel.cancel();
                if error.is(&source::ERR_CHANGED) {
                    self.cache.invalidate(id);
                    Err(super::unavailable(format!(
                        "source changed while reading {:?}",
                        id
                    )))
                } else {
                    Err(super::source_failed(
                        format!("failed to open {:?}", id),
                        Some(&error),
                    ))
                }
            }
        }
    }
    fn load_entry(
        &self,
        ctx: &Context,
        id: &Id,
        file: Option<(Arc<dyn source::File>, crate::context::CancelFunc)>,
    ) -> Result<u64> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        let (file, cancel) = match file {
            Some(f) => f,
            None => self.open_source(ctx, id)?,
        };
        let version = file.version();
        let started = Instant::now();
        let counted = CountingFile::new(file.as_ref());
        let loaded =
            self.load_indexed(ctx, &counted, id, &version)
                .and_then(|(mut asset, outcome)| {
                    self.apply_stored_probe(id, &version, &counted, &mut asset)?;
                    Ok((asset, outcome))
                });
        let (asset, outcome) = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                let stats = counted.stats();
                cancel.cancel();
                let _ = file.close();
                let mapped = if error.is(&source::ERR_CHANGED) {
                    self.cache.invalidate(id);
                    super::unavailable(format!("source changed while reading {:?}", id))
                } else {
                    error
                };
                self.emit_load(id, &version, None, stats, started, Some(mapped.clone()));
                return Err(mapped);
            }
        };
        let stats = counted.stats();
        let inserted = self.cache.insert(
            CacheEntry {
                asset,
                file,
                version: version.clone(),
                cancel,
            },
            Instant::now(),
        );
        let Some(entry) = inserted else {
            if let Some(job) = outcome.save {
                self.index_writer.submit(job);
            }
            return Err(super::unavailable("engine is closed"));
        };
        self.emit_load(id, &version, Some(outcome), stats, started, None);
        Ok(entry)
    }
    /// emit_load queues the index write of a cold parse and reports the
    /// memory-cache miss to the load hook. The hook of a load with an index
    /// write runs on the index writer thread after that write; every other load
    /// fires immediately.
    fn emit_load(
        &self,
        id: &Id,
        version: &str,
        outcome: Option<LoadOutcome>,
        stats: (u64, i64),
        started: Instant,
        err: Option<Error>,
    ) {
        let (source, save) = match outcome {
            Some(outcome) => (outcome.source, outcome.save),
            None => ("parse", None),
        };
        let Some(hook) = self.load_hook.clone() else {
            if let Some(job) = save {
                self.index_writer.submit(job);
            }
            return;
        };
        let (calls, bytes) = stats;
        let mut event = LoadEvent {
            id: id.clone(),
            version: version.to_string(),
            source: source.to_string(),
            index_saved: false,
            read_at_calls: calls,
            bytes_read: bytes,
            duration: started.elapsed(),
            err,
        };
        match save {
            None => hook(&event),
            Some(mut job) => {
                job.then = Some(Box::new(move |saved| {
                    event.index_saved = saved;
                    hook(&event);
                }));
                self.index_writer.submit(job);
            }
        }
    }
    /// Give the frameless tracks of a Cues-loaded asset the last frames its
    /// stored probe measured, and end them there
    /// (`MkvLazy::end_at_last_frames`). A stored track that is not the asset's (another
    /// type or timescale at that position) is left out. A store that fails
    /// fails the load: an asset cached without them would list a transcode
    /// segment past the end for as long as it stays cached.
    fn apply_stored_probe(
        &self,
        id: &Id,
        version: &str,
        file: &dyn source::File,
        asset: &mut Asset,
    ) -> Result<()> {
        let Some(store) = &self.stored_probe else {
            return Ok(());
        };
        let Some(lazy) = asset.mkv_lazy.clone() else {
            return Ok(());
        };
        let stored = store.last_frames(id, version).map_err(|error| {
            super::source_failed(
                format!("failed to read the stored probe of {:?}", id),
                Some(&error),
            )
        })?;
        for s in stored.into_iter().flatten() {
            let Some(track) = asset.tracks.get_mut(s.track) else {
                continue;
            };
            let same_clock = matches!(s.frame, crate::media::LastFrame::NoFrames)
                || track.media_info.timescale == s.timescale;
            if track.media_info.media_type == s.media_type && same_clock && track.frames.is_empty()
            {
                track.last_frame = Some(s.frame);
            }
        }
        if asset.tracks.iter().any(|t| t.last_frame.is_some()) {
            // The first segment reads the same clusters.
            let tl = lazy.timeline(&self.counters, file, self.ignore_edit_list)?;
            lazy.end_at_last_frames(tl, &mut asset.tracks);
        }
        Ok(())
    }
    pub(super) fn load_indexed(
        &self,
        ctx: &Context,
        file: &dyn source::File,
        id: &Id,
        version: &str,
    ) -> Result<(Asset, LoadOutcome)> {
        use crate::transcode::log::{attr, attr_bytes};
        let memo_key = (id.clone(), version.to_string());
        let store = self.index.as_ref().filter(|_| {
            self.index_formats
                .lock()
                .unwrap()
                .touch(&memo_key)
                .is_none_or(|f| super::indexed(*f))
        });
        if let Some(store) = store {
            match store.get(id, version) {
                Ok(Some(blob)) => {
                    if let Ok(mut asset) = super::decode_index(&blob) {
                        if asset.file_size == file.size() {
                            asset.id = id.clone();
                            // The blob does not carry the version; it is in the
                            // row key.
                            asset.version = file.version();
                            self.index_hits.fetch_add(1, Ordering::Relaxed);
                            self.remember_format(memo_key.clone(), asset.format);
                            return Ok((
                                asset,
                                LoadOutcome {
                                    source: "index",
                                    save: None,
                                },
                            ));
                        }
                    }
                }
                Ok(None) => {}
                // A cancelled request is not a store failure.
                Err(error) => {
                    if ctx.err().is_none() {
                        self.logger.warn(
                            "video: index read failed",
                            &format!(
                                "{} {}",
                                attr_bytes("id", id.as_bytes()),
                                attr("err", error.message())
                            ),
                        );
                    }
                }
            }
            self.index_misses.fetch_add(1, Ordering::Relaxed);
            self.index_parses.fetch_add(1, Ordering::Relaxed);
        }
        let loaded = super::load_file(
            &self.counters,
            &self.logger,
            file,
            id,
            self.max_metadata_size,
            self.ignore_edit_list,
            self.mkv_cues_min_size,
            &self.ts_scans,
        )?;
        let asset = Asset::from_loaded(id.clone(), file, loaded);
        let mut save = None;
        // A Cues-loaded asset has no frame tables to store: the index is for
        // whole-file parses.
        let store = store.filter(|_| asset.mkv_lazy.is_none());
        if let Some(store) = store {
            self.remember_format(memo_key, asset.format);
            if super::indexed(asset.format) {
                match super::encode_index(&asset) {
                    Ok(blob) => {
                        save = Some(SaveJob {
                            store: store.clone(),
                            id: id.clone(),
                            version: version.to_string(),
                            format: asset.format,
                            blob,
                            logger: self.logger.clone(),
                            then: None,
                        });
                    }
                    Err(error) => {
                        // Only an indexed format reaches here, so this is a real encoder
                        // failure.
                        if !error.is(&super::ERR_INDEX_UNSUPPORTED) {
                            self.logger.warn(
                                "video: index encode failed",
                                &format!(
                                    "{} {}",
                                    attr_bytes("id", id.as_bytes()),
                                    attr("err", error.message())
                                ),
                            );
                        }
                    }
                }
            }
        }
        Ok((
            asset,
            LoadOutcome {
                source: "parse",
                save,
            },
        ))
    }
    /// Start the subtitle build of the leased asset on its own thread when it
    /// is Cues-loaded, its tracks are not built and no build is running. It
    /// returns at once. Only the whole-document routes (`sub-tN.ass`,
    /// the DASH `sub-tN.vtt`) of a Cues-loaded asset use it: it reads every
    /// block of the text subtitle tracks. The segmented routes harvest
    /// from the video windows instead (see `cues.rs`).
    pub(super) fn start_subtitle_build(&self, lease: &AssetLease) {
        let Some(lazy) = &lease.asset().mkv_lazy else {
            return;
        };
        if !lazy.claim_subtitles() {
            return;
        }
        let entry = lease.entry();
        let counters = self.counters.clone();
        let logger = self.logger.clone();
        let ignore_edit_list = self.ignore_edit_list;
        let spawned = std::thread::Builder::new()
            .name("vod-subtitles".into())
            .spawn(move || {
                let asset = &entry.asset;
                let lazy = asset.mkv_lazy.as_ref().expect("a Cues-loaded asset");
                // A build that panics still ends as a failed build: its
                // waiters answer an error and the next request builds again.
                // Uncaught, the state stayed "running" and every later
                // request waited out the subtitle wait.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    lazy.build_subtitles(
                        &counters,
                        &logger,
                        entry.file.as_ref(),
                        &asset.id,
                        &asset.tracks,
                        ignore_edit_list,
                    )
                }));
                lazy.finish_subtitles(result.unwrap_or_else(|_| {
                    Err(crate::error::Error::new("the subtitle build panicked"))
                }));
            });
        if let Err(error) = spawned {
            lazy.finish_subtitles(Err(crate::error::Error::new(format!(
                "start the subtitle build: {error}"
            ))));
        }
    }

    /// The subtitle tracks of a Cues-loaded asset, waiting up to the subtitle
    /// wait for its build (started here when none runs); `None` for any other
    /// asset, whose tracks were read at load. A build still running at the
    /// deadline answers 503 and keeps running; a failed build answers its
    /// error.
    pub(super) fn lazy_subtitles<'a>(
        &self,
        lease: &'a AssetLease,
    ) -> Result<Option<&'a super::LazySubtitles>> {
        let Some(lazy) = &lease.asset().mkv_lazy else {
            return Ok(None);
        };
        let deadline = Instant::now() + self.subtitle_wait;
        loop {
            self.start_subtitle_build(lease);
            match lazy.wait_subtitles(deadline)? {
                super::SubtitleWait::Built(subs) => return Ok(Some(subs)),
                super::SubtitleWait::Idle => continue,
                super::SubtitleWait::TimedOut => {
                    return Err(super::unavailable(format!(
                        "the embedded subtitles of {:?} are still being read",
                        lease.asset().id
                    )))
                }
            }
        }
    }

    pub(super) fn remember_format(&self, key: (Id, String), format: crate::media::FormatId) {
        let mut formats = self.index_formats.lock().unwrap();
        formats.insert(key, format);
        if formats.len() > MAX_INDEX_FORMATS {
            formats.pop_oldest();
        }
    }
    /// Read exactly one span through the held lease, so versions cannot mix.
    fn read_samples(&self, lease: &AssetLease, (lo, hi): (u64, u64)) -> Result<Vec<u8>> {
        self.counters
            .read_at(lease.file(), lo, hi - lo, true, 0)
            .map_err(|error| {
                if !error.is(&source::ERR_CHANGED) {
                    return error;
                }
                let id = &lease.asset().id;
                self.cache.invalidate(id);
                super::unavailable(format!("source changed while reading {id:?}"))
            })
    }

    /// The bytes of one segment's frames and their base, for `sample_frame`.
    /// `sliced` holds the frames of each of `tracks`; those of a packed track
    /// are replaced with unpacked ones, so the writers never see a packing.
    /// A range `kept` holds (the bytes its Cues window read) is not read: a
    /// single range is lent from it, not copied.
    pub fn segment_samples<'k>(
        &self,
        lease: &AssetLease,
        tracks: &[crate::media::Track],
        sliced: &mut [(Vec<crate::media::Frame>, u64, u32)],
        kept: Option<&'k super::WindowBytes>,
    ) -> Result<(std::borrow::Cow<'k, [u8]>, u64)> {
        use std::borrow::Cow;
        let groups: Vec<_> = sliced.iter().map(|(f, _, _)| f.as_slice()).collect();
        let ranges = super::sample_ranges(&groups)?;
        let stored_at: Vec<Vec<u64>> = groups
            .iter()
            .map(|frames| frames.iter().map(|f| f.offset).collect())
            .collect();
        let read = |range: (u64, u64)| match kept.and_then(|k| k.get(range.0, range.1)) {
            Some(held) => Ok(Cow::Borrowed(held)),
            None => self.read_samples(lease, range).map(Cow::Owned),
        };
        let (mut src, base) = match ranges[..] {
            [] => (Cow::Borrowed(&[][..]), 0),
            [range] => (read(range)?, range.0),
            _ => {
                let mut src = Vec::new();
                for &(lo, hi) in &ranges {
                    let part = read((lo, hi))?;
                    if part.len() as u64 != hi - lo {
                        return Err(super::not_found(format!(
                            "frames at offset {lo} beyond the end of the file"
                        )));
                    }
                    src.extend_from_slice(&part);
                }
                for (frames, _, _) in sliced.iter_mut() {
                    super::move_frames(&ranges, frames);
                }
                (Cow::Owned(src), 0)
            }
        };
        let mut room = crate::media::MAX_UNPACKED_SEGMENT;
        for ((track, (frames, _, _)), stored_at) in tracks.iter().zip(sliced).zip(&stored_at) {
            let packing = &track.media_info.packing;
            if *packing != crate::media::Packing::None {
                super::unpack_frames(packing, stored_at, frames, src.to_mut(), base, &mut room)?;
            }
        }
        Ok((src, base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        error::{Error, EOF},
        gotime::Time,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    const VTT: &[u8] = b"WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nhello\n";
    struct TestSource {
        version: Mutex<u32>,
        opens: AtomicUsize,
        closes: Arc<AtomicUsize>,
    }
    struct TestFile {
        version: u32,
        closes: Arc<AtomicUsize>,
    }
    impl Source for TestSource {
        fn open(&self, _: &Context, _: &Id) -> Result<Box<dyn source::File>> {
            self.opens.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(TestFile {
                version: *self.version.lock().unwrap(),
                closes: self.closes.clone(),
            }))
        }
    }
    impl source::File for TestFile {
        fn read_at(&self, dst: &mut [u8], offset: i64) -> (usize, Option<Error>) {
            let offset = offset as usize;
            let n = VTT.len().saturating_sub(offset).min(dst.len());
            if n > 0 {
                dst[..n].copy_from_slice(&VTT[offset..offset + n]);
            }
            (n, (n < dst.len()).then(|| EOF.clone()))
        }
        fn close(&self) -> Result<()> {
            self.closes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn size(&self) -> i64 {
            VTT.len() as i64
        }
        fn mod_time(&self) -> Time {
            Time::default()
        }
        fn version(&self) -> String {
            self.version.to_string()
        }
    }
    fn source() -> Arc<TestSource> {
        Arc::new(TestSource {
            version: Mutex::new(1),
            opens: AtomicUsize::new(0),
            closes: Arc::new(AtomicUsize::new(0)),
        })
    }
    #[test]
    fn eviction_retains_leased_file_and_close_timeout_force_closes() {
        let source = source();
        let mut engine = Engine::new(source.clone(), 0).unwrap();
        engine.set_cache_size(1);
        let context = Context::background();
        let old = engine.load_asset(&context, "one").unwrap();
        let new = engine.load_asset(&context, "two").unwrap();
        assert_eq!(engine.cache.stats().2, 1);
        assert_eq!(source.closes.load(Ordering::SeqCst), 0);
        drop(old);
        assert_eq!(source.closes.load(Ordering::SeqCst), 1);
        assert!(engine.close(Some(Duration::from_millis(1))));
        assert_eq!(source.closes.load(Ordering::SeqCst), 2);
        drop(new);
        assert_eq!(source.closes.load(Ordering::SeqCst), 2);
        assert_eq!(
            super::super::status_code(&match engine.load_asset(&context, "one") {
                Err(e) => e,
                Ok(_) => panic!("closed engine loaded"),
            }),
            503
        );
    }
    struct GatedSource {
        source: Arc<TestSource>,
        started: std::sync::mpsc::Sender<()>,
        gate: Arc<(Mutex<bool>, Condvar)>,
    }
    impl Source for GatedSource {
        fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn source::File>> {
            let _ = self.started.send(());
            let (lock, ready) = &*self.gate;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = ready.wait(open).unwrap();
            }
            self.source.open(ctx, id)
        }
    }
    /// How many requests wait for the load of `id` (0: none runs).
    fn flight_waiters(engine: &Engine, id: &str) -> usize {
        engine
            .flights
            .lock()
            .unwrap()
            .get(id.as_bytes())
            .map_or(0, |flight| flight.state.lock().unwrap().waiters)
    }

    /// Opens [`TestSource`] files whose reads behave like moss's on-demand
    /// reads: a read fails once the reading thread's read context is done.
    /// The first read waits until [`Hold::release`] or until that context
    /// ends, and records the context it read under.
    struct HeldSource {
        source: Arc<TestSource>,
        hold: Arc<Hold>,
    }
    #[derive(Default)]
    struct Hold {
        state: Mutex<HoldState>,
        changed: Condvar,
    }
    #[derive(Default)]
    struct HoldState {
        reading: Option<Context>,
        released: bool,
    }
    impl Hold {
        fn release(&self) {
            self.state.lock().unwrap().released = true;
            self.changed.notify_all();
        }
        /// The read context of the first read, once it is reading.
        fn reading(&self) -> Context {
            let state = self.state.lock().unwrap();
            let (state, timeout) = self
                .changed
                .wait_timeout_while(state, Duration::from_secs(5), |s| s.reading.is_none())
                .unwrap();
            assert!(!timeout.timed_out(), "the load did not start reading");
            state.reading.clone().unwrap()
        }
    }
    struct HeldFile {
        file: Box<dyn source::File>,
        hold: Arc<Hold>,
    }
    impl Source for HeldSource {
        fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn source::File>> {
            Ok(Box::new(HeldFile {
                file: self.source.open(ctx, id)?,
                hold: self.hold.clone(),
            }))
        }
    }
    impl source::File for HeldFile {
        fn read_at(&self, dst: &mut [u8], offset: i64) -> (usize, Option<Error>) {
            let ctx = source::read_context().unwrap_or_default();
            let first = {
                let mut state = self.hold.state.lock().unwrap();
                let first = state.reading.is_none();
                if first {
                    state.reading = Some(ctx.clone());
                }
                first
            };
            if first {
                self.hold.changed.notify_all();
                let hold = self.hold.clone();
                let _watch = ctx.on_done(move || {
                    let _state = hold.state.lock().unwrap();
                    hold.changed.notify_all();
                });
                let state = self.hold.state.lock().unwrap();
                let _state = self
                    .hold
                    .changed
                    .wait_while(state, |s| !s.released && !ctx.is_done())
                    .unwrap();
            }
            if let Some(error) = ctx.err() {
                return (0, Some(error));
            }
            self.file.read_at(dst, offset)
        }
        fn close(&self) -> Result<()> {
            self.file.close()
        }
        fn size(&self) -> i64 {
            self.file.size()
        }
        fn mod_time(&self) -> Time {
            self.file.mod_time()
        }
        fn version(&self) -> String {
            self.file.version()
        }
    }
    fn held_engine() -> (Arc<Engine>, Arc<TestSource>, Arc<Hold>) {
        let source = source();
        let hold = Arc::new(Hold::default());
        let held = HeldSource {
            source: source.clone(),
            hold: hold.clone(),
        };
        (
            Arc::new(Engine::new(Arc::new(held), 0).unwrap()),
            source,
            hold,
        )
    }
    /// A request as the handler runs it: its reads use its context.
    fn spawn_request(
        engine: &Arc<Engine>,
    ) -> (
        crate::context::CancelFunc,
        std::thread::JoinHandle<Result<String>>,
    ) {
        let (ctx, cancel) = Context::background().with_cancel();
        let engine = engine.clone();
        let worker = std::thread::spawn(move || {
            source::with_read_context(&ctx, || {
                engine
                    .load_asset(&ctx, "one")
                    .map(|lease| lease.version().to_string())
            })
        });
        (cancel, worker)
    }
    fn wait_waiters(engine: &Engine, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while flight_waiters(engine, "one") != n {
            assert!(Instant::now() < deadline, "waiters did not join the flight");
            std::thread::yield_now();
        }
    }
    #[test]
    fn a_shared_load_outlives_the_request_that_started_it() {
        let (engine, source, hold) = held_engine();
        let (cancel_first, first) = spawn_request(&engine);
        let reading = hold.reading();
        let (_cancel_second, second) = spawn_request(&engine);
        wait_waiters(&engine, 2);
        // The request that started the load goes away (a player aborts it).
        cancel_first.cancel();
        assert!(!reading.is_done(), "the load must not end with its leader");
        assert_eq!(flight_waiters(&engine, "one"), 1);
        hold.release();
        assert_eq!(second.join().unwrap().unwrap(), "1");
        let _ = first.join().unwrap();
        assert_eq!(source.opens.load(Ordering::SeqCst), 1);
        assert_eq!(engine.load_count(), 1);
        assert!(!engine.close(None));
    }
    #[test]
    fn a_shared_load_stops_when_every_request_left() {
        let (engine, source, hold) = held_engine();
        let (cancel_first, first) = spawn_request(&engine);
        let reading = hold.reading();
        let (cancel_second, second) = spawn_request(&engine);
        wait_waiters(&engine, 2);
        cancel_first.cancel();
        assert!(!reading.is_done());
        cancel_second.cancel();
        // The last waiter left, so the load's reads end: here, or on the thread
        // of a request that has joined and not yet watched its context.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reading.is_done() {
            assert!(
                Instant::now() < deadline,
                "the load must stop with its last waiter"
            );
            std::thread::yield_now();
        }
        assert!(first.join().unwrap().is_err());
        assert!(second.join().unwrap().is_err());
        assert!(engine.flights.lock().unwrap().is_empty());
        // The cancelled load is not an answer: the next request loads again.
        hold.release();
        let lease = engine.load_asset(&Context::background(), "one").unwrap();
        assert_eq!(lease.version(), "1");
        drop(lease);
        assert_eq!(source.opens.load(Ordering::SeqCst), 2);
        assert!(!engine.close(None));
    }
}
