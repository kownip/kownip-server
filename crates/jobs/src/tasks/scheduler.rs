//! The scheduler: dispatches tasks from the store to their kind's handler,
//! owns the lanes and the in-memory index, runs the workers, buffers progress
//! and logs, and shuts down cleanly. Port of `internal/platform/tasks`'
//! `scheduler.go`, `worker.go` and the index bookkeeping in `preempt.go`.
//!
//! Differences from Go, all internal: the index scans instead of using heaps
//! (same order), the dispatcher is one async task rather than a goroutine plus
//! channels, and a running task is cancelled through a `CancellationToken`
//! with a recorded cause instead of a context cause.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use moss_platform::timestamp::{Duration, Timestamp, HOUR, MINUTE, SECOND};

use super::clock::{Clock, RealClock, Stop};
use super::index::Index;
use super::lanes::{Governor, LaneSizes, StaticGovernor, LANE_WORKERS};
use super::logs::{Level, LogEvent, LogFilter, LogHub, LogLine};
use super::{
    default_backoff, idle_retry_delays, Error, FailSpec, Job, JobData, Kind, NewJob, NewTask,
    PendingTask, Priority, RequeueOptions, Result, Steer, Task, TaskFailure, TaskState,
    DEFAULT_MAX_ATTEMPTS, OUTCOME_CANCELED, OUTCOME_FAILED, OUTCOME_INTERRUPTED, OUTCOME_RETRIED,
    OUTCOME_SUCCEEDED,
};

/// How long a kind's lanes pause after `Unavailable`.
pub const DEFAULT_LANE_PAUSE: Duration = Duration(3 * MINUTE.0);

/// How long a background task waits before it counts as normal, when
/// `Options::age_after` gives none.
pub const DEFAULT_AGE_AFTER: Duration = Duration(6 * HOUR.0);

/// A job to start; see [`Scheduler::start_job`].
pub type JobSpec = NewJob;

/// Reports a claimed task: its kind and how long it waited.
pub type StartHook = Arc<dyn Fn(&str, Duration) + Send + Sync>;

/// Reports a finished attempt: its kind, its outcome and how long it took.
pub type FinishHook = Arc<dyn Fn(&str, &str, Duration) + Send + Sync>;

/// Configures a [`Scheduler`]. Only the store is required.
#[derive(Default)]
pub struct Options {
    /// The time source; defaults to [`RealClock`]. `new` sets the store's clock
    /// to it, so timestamps and timers agree.
    pub clock: Option<Arc<dyn Clock>>,
    /// The lane governor; defaults to [`StaticGovernor`].
    pub governor: Option<Arc<dyn Governor>>,
    /// The configured lane sizes, read at every dispatch round.
    pub sizes: Option<Arc<dyn Fn() -> LaneSizes + Send + Sync>>,
    /// How long a background task may wait before it is ordered as normal.
    pub age_after: Option<Arc<dyn Fn() -> Duration + Send + Sync>>,
    /// Caps the stored lines per job; 0 means the default of 500.
    pub log_entries: i64,
    /// How often progress, checkpoints and log lines are written; zero means
    /// one second.
    pub flush_interval: Duration,
    /// Overrides [`DEFAULT_LANE_PAUSE`].
    pub lane_pause: Duration,
    /// Called when a task is claimed, with how long it waited.
    pub on_start: Option<StartHook>,
    /// Called when an attempt ends, with its outcome.
    pub on_finish: Option<FinishHook>,
    /// `runtime.GOMAXPROCS`; zero means the machine's parallelism.
    pub procs: i64,
    /// The dispatcher's wake, shared with code that changes what the
    /// governor answers (`notify_one` runs a dispatch round). `None`: a wake
    /// of its own.
    pub wake: Option<Arc<Notify>>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options").finish_non_exhaustive()
    }
}

/// Why a running task was cancelled. Go's `context.Cause`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Shutdown,
    Canceled,
    Paused,
    Preempted,
    Timeout(Duration),
    NoProgress(Duration),
}

impl Cause {
    fn message(self) -> String {
        match self {
            Cause::Shutdown => "tasks: scheduler closing".to_string(),
            Cause::Canceled => "tasks: job canceled".to_string(),
            Cause::Paused => "tasks: job paused".to_string(),
            Cause::Preempted => "tasks: preempted".to_string(),
            Cause::Timeout(d) => format!("tasks: timed out after {}", d),
            Cause::NoProgress(d) => format!("tasks: no progress for {}", d),
        }
    }
}

/// A claimed task and what its worker needs.
pub(super) struct Run {
    pub(super) task: Task,
    pub(super) kind: Arc<Kind>,
    pub(super) lanes: Vec<String>,
    cancel: CancellationToken,
    cause: Mutex<Option<Cause>>,
    pub(super) started: Timestamp,
    /// Set, under the scheduler's lock, once the scheduler canceled the task to
    /// free its lanes for a requested task.
    pub(super) preempting: AtomicBool,
    /// The task's job level now: `task.priority` is a copy from the claim and
    /// a promote can raise the job meanwhile.
    level: AtomicU8,
    last_progress: Mutex<Timestamp>,
    pub(super) job: Option<Arc<JobBuf>>,
    checkpoint: Mutex<Checkpoint>,
    timers: Mutex<Vec<Stop>>,
}

/// A task's buffered checkpoint.
#[derive(Debug, Default)]
struct Checkpoint {
    value: Option<serde_json::Value>,
    dirty: bool,
}

impl Run {
    fn cause(&self) -> Option<Cause> {
        self.cause.lock().ok().and_then(|c| *c)
    }

    fn cancel_with(&self, cause: Cause) {
        if let Ok(mut slot) = self.cause.lock() {
            if slot.is_none() {
                *slot = Some(cause);
            }
        }
        self.cancel.cancel();
    }

    pub(super) fn level(&self) -> Priority {
        Priority::from_i64(i64::from(self.level.load(Ordering::SeqCst)))
    }

    fn set_level(&self, level: Priority) {
        self.level.store(level.as_i64() as u8, Ordering::SeqCst);
    }

    fn touch(&self, now: Timestamp) {
        if let Ok(mut last) = self.last_progress.lock() {
            *last = now;
        }
    }

    fn last_progress(&self) -> Timestamp {
        self.last_progress
            .lock()
            .map(|t| *t)
            .unwrap_or(Timestamp::ZERO)
    }

    fn add_timer(&self, stop: Stop) {
        if let Ok(mut timers) = self.timers.lock() {
            timers.push(stop);
        }
    }

    fn stop_timers(&self) {
        let timers = match self.timers.lock() {
            Ok(mut timers) => std::mem::take(&mut *timers),
            Err(_) => Vec::new(),
        };
        for stop in timers {
            stop.stop();
        }
    }
}

/// Buffers a job's progress, result and warnings between flushes. It lives
/// while a task of the job runs.
pub(super) struct JobBuf {
    pub(super) id: String,
    flush: tokio::sync::Mutex<()>,
    state: Mutex<JobBufState>,
    /// Told once the job's last running task has ended and the buffer is
    /// flushed.
    released: Notify,
}

#[derive(Default)]
struct JobBufState {
    loaded: bool,
    progress: Option<super::RawJson>,
    result: Option<super::RawJson>,
    warnings: Vec<String>,
    dirty_progress: bool,
    dirty_result: bool,
    dirty_warnings: bool,
}

impl JobBuf {
    fn new(id: &str) -> JobBuf {
        JobBuf {
            id: id.to_string(),
            flush: tokio::sync::Mutex::new(()),
            state: Mutex::new(JobBufState::default()),
            released: Notify::new(),
        }
    }
}

/// A timed job while it is active.
#[derive(Clone, Copy)]
struct Timed {
    /// The tasks it was started with.
    seeded: i64,
    /// A line went to its stored log.
    noted: bool,
}

/// Everything the scheduler guards with one lock, as Go's `mu` does.
pub(super) struct Inner {
    pub(super) kinds: BTreeMap<String, Arc<Kind>>,
    pub(super) ix: Index,
    pub(super) used: BTreeMap<String, i64>,
    pub(super) lane_until: BTreeMap<String, Timestamp>,
    pub(super) expedite: Vec<String>,
    pub(super) running: BTreeMap<String, Arc<Run>>,
    pub(super) next_retry: Option<Timestamp>,
    started: bool,
    looping: bool,
    closing: bool,
}

/// Dispatches tasks from the store to handlers.
pub struct Scheduler {
    pub(super) store: Arc<super::Store>,
    pub(super) clock: Arc<dyn Clock>,
    gov: Arc<dyn Governor>,
    pub(super) sizes: Arc<dyn Fn() -> LaneSizes + Send + Sync>,
    log_entries: i64,
    flush_every: Duration,
    lane_pause: Duration,
    on_start: Option<StartHook>,
    on_finish: Option<FinishHook>,
    pub(super) procs: i64,

    pub(super) inner: Mutex<Inner>,
    jobs: Mutex<BTreeMap<String, Arc<JobBuf>>>,
    logs: Arc<LogHub>,
    wake: Arc<Notify>,
    idle: Notify,

    /// Ends the dispatcher loop.
    loop_stop: CancellationToken,
    /// Ends the flush loop.
    flush_stop: CancellationToken,
    /// Set once [`Scheduler::close`] has run.
    closed: AtomicBool,
    /// Set while the dispatcher loop is running.
    loop_running: AtomicBool,
    loop_done: Notify,
    /// The active jobs a timer started: they leave no history when they
    /// found nothing to do ([`Scheduler::start_timed`]).
    timed: Mutex<BTreeMap<String, Timed>>,
    /// Told whenever a job may have ended ([`Scheduler::until_job_done`]).
    ended: Notify,
    /// The error of the last timed run of each (kind, key) that failed, until
    /// one succeeds: the same failure again is not kept.
    failing: Mutex<BTreeMap<(String, String), String>>,
    /// Runs in [`Scheduler::start_job`] after the insert found an active job
    /// and before anything else touches it, with that job's id: tests force
    /// the job to end in that window.
    #[cfg(test)]
    pub(super) after_join: Mutex<Option<AfterJoin>>,
}

/// See [`Scheduler::after_join`].
#[cfg(test)]
pub(super) type AfterJoin =
    Arc<dyn Fn(String) -> super::futures_future::BoxFuture<()> + Send + Sync>;

impl std::fmt::Debug for Scheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scheduler").finish_non_exhaustive()
    }
}

impl Scheduler {
    /// A scheduler over `store`.
    pub fn new(store: Arc<super::Store>, options: Options) -> Scheduler {
        let clock = options.clock.unwrap_or_else(|| Arc::new(RealClock));
        let source = Arc::clone(&clock);
        store.set_clock(Arc::new(move || source.now()));
        let inner_age = options.age_after.clone();
        let age_after: Arc<dyn Fn() -> Duration + Send + Sync> = match inner_age {
            None => Arc::new(|| DEFAULT_AGE_AFTER),
            Some(inner) => Arc::new(move || {
                let d = inner();
                if d.0 > 0 {
                    d
                } else {
                    DEFAULT_AGE_AFTER
                }
            }),
        };
        let log_entries = if options.log_entries > 0 {
            options.log_entries
        } else {
            super::logs::DEFAULT_LOG_ENTRIES
        };
        let flush_every = if options.flush_interval.0 > 0 {
            options.flush_interval
        } else {
            SECOND
        };
        let lane_pause = if options.lane_pause.0 > 0 {
            options.lane_pause
        } else {
            DEFAULT_LANE_PAUSE
        };
        let procs = if options.procs > 0 {
            options.procs
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get() as i64)
                .unwrap_or(1)
        };
        Scheduler {
            store,
            clock,
            gov: options.governor.unwrap_or_else(|| Arc::new(StaticGovernor)),
            sizes: options
                .sizes
                .unwrap_or_else(|| Arc::new(LaneSizes::default)),
            log_entries,
            flush_every,
            lane_pause,
            on_start: options.on_start,
            on_finish: options.on_finish,
            procs,
            inner: Mutex::new(Inner {
                kinds: BTreeMap::new(),
                ix: Index::new(age_after),
                used: BTreeMap::new(),
                lane_until: BTreeMap::new(),
                expedite: Vec::new(),
                running: BTreeMap::new(),
                next_retry: None,
                started: false,
                looping: false,
                closing: false,
            }),
            jobs: Mutex::new(BTreeMap::new()),
            logs: Arc::new(LogHub::new(usize::try_from(log_entries).unwrap_or(500))),
            wake: options.wake.unwrap_or_default(),
            idle: Notify::new(),
            loop_stop: CancellationToken::new(),
            flush_stop: CancellationToken::new(),
            closed: AtomicBool::new(false),
            loop_running: AtomicBool::new(false),
            loop_done: Notify::new(),
            timed: Mutex::new(BTreeMap::new()),
            ended: Notify::new(),
            failing: Mutex::new(BTreeMap::new()),
            #[cfg(test)]
            after_join: Mutex::new(None),
        }
    }

    /// The scheduler's store, for reads (job lists, logs, tasks).
    pub fn store(&self) -> &Arc<super::Store> {
        &self.store
    }

    /// The clock, for a caller that needs the queue's notion of now.
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// Adds a kind. A missing name or handler, a duplicate, or a call after
    /// [`Scheduler::run`] is a programming error and an `Err`.
    pub fn register(&self, kind: Kind) -> Result<()> {
        let Ok(mut inner) = self.inner.lock() else {
            return Err(Error::message("tasks: scheduler poisoned"));
        };
        if inner.started {
            return Err(Error::message("tasks: Register after Run"));
        }
        if inner.kinds.contains_key(&kind.name) {
            return Err(Error::message(format!(
                "tasks: kind registered twice: {}",
                kind.name
            )));
        }
        inner.kinds.insert(kind.name.clone(), Arc::new(kind));
        Ok(())
    }

    /// A kind's lanes: `workers`, its own sorted, or a private one.
    fn lanes_of(inner: &Inner, kind: &str) -> Option<Vec<String>> {
        let k = inner.kinds.get(kind)?;
        let mut lanes = vec![LANE_WORKERS.to_string()];
        for lane in &k.lanes {
            if lane != LANE_WORKERS && !lanes.contains(lane) {
                lanes.push(lane.clone());
            }
        }
        lanes[1..].sort();
        if lanes.len() == 1 {
            lanes.push(format!("kind:{kind}"));
        }
        if k.upkeep {
            lanes.remove(0);
        }
        Some(lanes)
    }

    /// Asks the dispatcher to run a round now.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Recovers from the last run, loads the index and dispatches until
    /// `cancel` fires or [`Scheduler::close`] is called, then closes.
    pub async fn run(self: &Arc<Self>, cancel: CancellationToken) -> Result<()> {
        {
            let mut inner = self.lock()?;
            if inner.started || inner.closing {
                return Err(Error::message("tasks: scheduler already started or closed"));
            }
            inner.started = true;
        }
        let recovered = self.store.recover().await?;
        let pending = self.store.list_pending().await?;
        let next_retry = self.store.next_retry().await?;
        let mut skipped = 0;
        {
            let mut inner = self.lock()?;
            let now = self.clock.now();
            for p in pending.clone() {
                match Self::lanes_of(&inner, &p.kind) {
                    Some(lanes) => inner.ix.add(p, lanes, now),
                    None => skipped += 1,
                }
            }
            inner.next_retry = next_retry;
            inner.looping = true;
        }
        self.loop_running.store(true, Ordering::SeqCst);
        tracing::info!(
            pending = (pending.len() as i64 - skipped),
            unknown_kind = skipped,
            requeued = recovered.requeued,
            resumed = recovered.resumed,
            "tasks: scheduler started"
        );

        let flusher = tokio::spawn(self.clone().flush_loop());
        self.dispatch_loop(&cancel).await;
        self.loop_running.store(false, Ordering::SeqCst);
        self.loop_done.notify_waiters();
        {
            let mut inner = self.lock()?;
            inner.looping = false;
        }
        self.shutdown().await;
        flusher.abort();
        Ok(())
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>> {
        self.inner
            .lock()
            .map_err(|_| Error::message("tasks: scheduler poisoned"))
    }

    async fn dispatch_loop(self: &Arc<Self>, cancel: &CancellationToken) {
        let mut timer: Option<Stop> = None;
        loop {
            let next = self.round().await;
            if let Some(stop) = timer.take() {
                stop.stop();
            }
            if let Some(at) = next {
                let wake = self.wake.clone();
                timer = Some(self.clock.at(at, Box::new(move || wake.notify_one())));
            }
            let notified = self.wake.notified();
            tokio::select! {
                _ = cancel.cancelled() => {}
                _ = self.loop_stop.cancelled() => {}
                _ = notified => { continue; }
            }
            if let Some(stop) = timer.take() {
                stop.stop();
            }
            return;
        }
    }

    /// Starts every task it can, and returns when the dispatcher should wake
    /// next on its own.
    async fn round(self: &Arc<Self>) -> Option<Timestamp> {
        self.due_retries().await;
        loop {
            let picked = {
                let Ok(mut inner) = self.inner.lock() else {
                    return None;
                };
                if inner.closing || self.loop_stop.is_cancelled() {
                    None
                } else {
                    let now = self.clock.now();
                    inner.ix.promote_due(now);
                    let caps = self.capacities();
                    let expedite = std::mem::take(&mut inner.expedite);
                    let expedite: Vec<String> = expedite
                        .into_iter()
                        .filter(|id| {
                            inner
                                .ix
                                .get(id)
                                .map(|e| e.loc == super::index::Loc::Ready)
                                .unwrap_or(false)
                        })
                        .collect();
                    let used = inner.used.clone();
                    let lane_until = inner.lane_until.clone();
                    let room = |lanes: &[String]| {
                        lanes.iter().all(|lane| {
                            if lane_until
                                .get(lane)
                                .map(|until| until.0 > now.0)
                                .unwrap_or(false)
                            {
                                return false;
                            }
                            match caps.get(lane) {
                                Some(capacity) => used.get(lane).copied().unwrap_or(0) < *capacity,
                                None => true,
                            }
                        })
                    };
                    let held = Self::held(&inner, now);
                    let picked = inner.ix.pick(now, &expedite, &held, room);
                    match picked {
                        None => {
                            inner.expedite = expedite;
                            None
                        }
                        Some(pending) => {
                            // The preemptor that was not picked stays queued.
                            inner.expedite = expedite
                                .into_iter()
                                .filter(|id| *id != pending.id)
                                .collect();
                            let lanes = Self::lanes_of(&inner, &pending.kind)
                                .unwrap_or_else(|| vec![LANE_WORKERS.to_string()]);
                            for lane in &lanes {
                                *inner.used.entry(lane.clone()).or_insert(0) += 1;
                            }
                            Some((pending, lanes, now))
                        }
                    }
                }
            };
            let Some((pending, lanes, now)) = picked else {
                let inner = self.lock().ok()?;
                return self.next_wake(&inner, now_for(&self.clock));
            };
            let waited = Duration(((now.0 - pending.created_at.0).max(0)) * 1_000_000);
            match self.store.claim(&pending.id).await {
                Ok(Some(task)) => {
                    if let Some(on_start) = &self.on_start {
                        on_start(&task.kind, waited);
                    }
                    self.start(task, lanes).await;
                }
                Ok(None) => {
                    let mut inner = self.lock().ok()?;
                    self.unuse(&mut inner, &lanes);
                    if inner.ix.is_paused(&pending.job_id) {
                        // Paused between pick and claim: hold it.
                        if let Some(entry_lanes) = Self::lanes_of(&inner, &pending.kind) {
                            inner.ix.add(pending, entry_lanes, now);
                        }
                    }
                }
                Err(e) => {
                    let mut inner = self.lock().ok()?;
                    self.unuse(&mut inner, &lanes);
                    if !self.loop_stop.is_cancelled() {
                        tracing::error!(task = %pending.id, error = %e, "tasks: claim");
                    }
                    if let Some(entry_lanes) = Self::lanes_of(&inner, &pending.kind) {
                        inner.ix.add(pending, entry_lanes, now);
                    }
                    let wake = self.wake.clone();
                    self.clock.at(
                        Timestamp(now.0 + 5_000),
                        Box::new(move || wake.notify_one()),
                    );
                    return self.next_wake(&inner, now);
                }
            }
        }
    }

    /// The kinds that must wait for another kind now ([`Kind::after`]), with
    /// the highest priority that waits.
    pub(super) fn held(inner: &Inner, now: Timestamp) -> BTreeMap<String, Priority> {
        let mut held = BTreeMap::new();
        for kind in inner.kinds.values().filter(|k| !k.after.is_empty()) {
            let runs = inner
                .running
                .values()
                .any(|run| kind.after.contains(&run.task.kind));
            let until = if runs {
                Some(Priority::Requested)
            } else {
                inner.ix.ready_priority(&kind.after, now)
            };
            if let Some(until) = until {
                held.insert(kind.name.clone(), until);
            }
        }
        held
    }

    /// Why `lane` is closed, as its governor says.
    pub(super) fn governor_hold(&self, lane: &str) -> Option<super::Hold> {
        self.gov.hold(lane)
    }

    /// The lanes of the registered kinds that [`super::LANE_WORK`] does not
    /// name: there is no row for their tasks on the Activity page.
    pub fn unnamed_lanes(&self) -> Vec<String> {
        let Ok(inner) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out: Vec<String> = inner
            .kinds
            .values()
            .flat_map(|kind| &kind.lanes)
            .filter(|lane| *lane != LANE_WORKERS && super::Work::of_lane(lane).is_none())
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub(super) fn capacities(&self) -> BTreeMap<String, i64> {
        let configured = (self.sizes)().resolve(self.procs);
        configured
            .into_iter()
            .map(|(lane, n)| {
                let capacity = self.gov.capacity(&lane, n);
                (lane, capacity)
            })
            .collect()
    }

    fn unuse(&self, inner: &mut Inner, lanes: &[String]) {
        for lane in lanes {
            if let Some(used) = inner.used.get_mut(lane) {
                *used -= 1;
                if *used <= 0 {
                    inner.used.remove(lane);
                }
            }
        }
    }

    fn next_wake(&self, inner: &Inner, now: Timestamp) -> Option<Timestamp> {
        let mut next = inner.ix.next_due();
        let mut consider = |t: Timestamp| match next {
            None => next = Some(t),
            Some(current) if t.0 < current.0 => next = Some(t),
            _ => {}
        };
        for until in inner.lane_until.values() {
            if until.0 > now.0 {
                consider(*until);
            }
        }
        if let Some(retry) = inner.next_retry {
            consider(retry);
        }
        if let Some(change) = self.gov.next_change(now).filter(|at| at.0 > now.0) {
            consider(change);
        }
        next
    }

    /// Requeues failed tasks whose `retry_at` has passed, at idle.
    async fn due_retries(self: &Arc<Self>) {
        let due = {
            match self.inner.lock() {
                Ok(inner) => inner
                    .next_retry
                    .map(|at| at.0 <= self.clock.now().0)
                    .unwrap_or(false),
                Err(_) => false,
            }
        };
        if !due {
            return;
        }
        loop {
            if self.loop_stop.is_cancelled() {
                return;
            }
            let list = match self.store.due_retries(100).await {
                Ok(list) => list,
                Err(e) => {
                    tracing::error!(error = %e, "tasks: due retries");
                    return;
                }
            };
            if list.is_empty() {
                break;
            }
            for task in list {
                let mut requeued = false;
                match self
                    .store
                    .retry_failed(&task.id, Priority::Idle, true)
                    .await
                {
                    Ok(value) => requeued = value,
                    Err(Error::JobInactive) => {
                        if let Err(e) = self.store.stop_retry(&task.id).await {
                            tracing::error!(task = %task.id, error = %e, "tasks: idle retry");
                            return;
                        }
                    }
                    Err(Error::NotFailed) | Err(Error::NotFound) => {}
                    Err(e) => {
                        tracing::error!(task = %task.id, error = %e, "tasks: idle retry");
                        return;
                    }
                }
                if requeued {
                    self.reindex(&task.id).await;
                }
            }
        }
        match self.store.next_retry().await {
            Ok(next) => {
                if let Ok(mut inner) = self.inner.lock() {
                    inner.next_retry = next;
                }
            }
            Err(e) => tracing::error!(error = %e, "tasks: next retry"),
        }
    }

    /// Reads a task that went (back) to pending and puts it in the index. It
    /// never checks preemption: a requeued preempted task must not preempt in
    /// turn.
    async fn reindex(self: &Arc<Self>, id: &str) {
        let task = match self.store.get_task(id).await {
            Ok(task) if task.state == TaskState::Pending => task,
            _ => return,
        };
        let pending = PendingTask::from(&task);
        let now = self.clock.now();
        {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            if let Some(lanes) = Self::lanes_of(&inner, &pending.kind) {
                inner.ix.add(pending, lanes, now);
            }
        }
        self.wake();
    }

    /// Adds tasks that were enqueued, retried by a person or moved up by dedup,
    /// and checks whether a requested one should preempt.
    fn index_pending(self: &Arc<Self>, pending: &[PendingTask]) {
        let now = self.clock.now();
        {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            for p in pending {
                if let Some(lanes) = Self::lanes_of(&inner, &p.kind) {
                    inner.ix.add(p.clone(), lanes, now);
                }
            }
            self.after_add(&mut inner, pending, now);
        }
        self.wake();
    }

    /// Checks the kinds of new tasks and applies each kind's `skip_if_failed`.
    fn prepare(&self, tasks: Vec<NewTask>) -> Result<Vec<NewTask>> {
        let inner = self.lock()?;
        let mut out = Vec::with_capacity(tasks.len());
        for mut task in tasks {
            let Some(kind) = inner.kinds.get(&task.kind) else {
                return Err(Error::message(format!(
                    "tasks: unknown kind {:?}",
                    task.kind
                )));
            };
            task.skip_if_failed = kind.skip_if_failed;
            out.push(task);
        }
        Ok(out)
    }

    /// Starts a job with seed tasks. If a job with the same kind and key is
    /// active, none is created: that job is raised to `spec.priority` (it never
    /// goes down), the seed joins it, and `promoted` is true.
    pub async fn start_job(
        self: &Arc<Self>,
        spec: &JobSpec,
        seed: Vec<NewTask>,
    ) -> Result<(Job, bool)> {
        self.start_job_as(spec, seed, false).await
    }

    /// [`Scheduler::start_job`] for a timer, so that a frequent timer does
    /// not push everything else out of the history.
    ///
    /// First, before any job row exists, each seed task's [`Kind::has_work`]
    /// is asked; a task with nothing to do is dropped, and when no task is
    /// left no job is created and the answer is `None`.
    ///
    /// Then, when the job is new and ends having found nothing to do (it
    /// succeeded, enqueued nothing more, wrote no line to its stored log and
    /// no warning) it is deleted: that covers work whose outcome is known only
    /// by doing it (an RSS sync that grabbed nothing). A failed run is kept,
    /// but not when the last timed run of the same kind and key failed with
    /// the same error. A start that is not timed (an admin's "Run now") makes
    /// the job kept.
    pub async fn start_timed(
        self: &Arc<Self>,
        spec: &JobSpec,
        seed: Vec<NewTask>,
    ) -> Result<Option<(Job, bool)>> {
        let seed = self.with_work(seed).await;
        if seed.is_empty() {
            return Ok(None);
        }
        self.start_job_as(spec, seed, true).await.map(Some)
    }

    /// The tasks of `seed` that have work, by their kind's check.
    async fn with_work(&self, seed: Vec<NewTask>) -> Vec<NewTask> {
        let mut out = Vec::with_capacity(seed.len());
        for task in seed {
            let check = match self.inner.lock() {
                Ok(inner) => inner.kinds.get(&task.kind).and_then(|k| k.has_work.clone()),
                Err(_) => None,
            };
            let Some(check) = check else {
                out.push(task);
                continue;
            };
            match check(&task).await {
                Ok(true) => out.push(task),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(kind = %task.kind, key = %task.key, error = %e,
                        "tasks: cannot tell whether a timed task has work; it runs");
                    out.push(task);
                }
            }
        }
        out
    }

    async fn start_job_as(
        self: &Arc<Self>,
        spec: &JobSpec,
        seed: Vec<NewTask>,
        timed: bool,
    ) -> Result<(Job, bool)> {
        let seed = self.prepare(seed)?;
        loop {
            let (job, res, conflict) = self.store.insert_job(spec, &seed).await?;
            let Some(conflict) = conflict else {
                if timed && !seed.is_empty() {
                    let seeded = seed.len() as i64;
                    let timed = Timed {
                        seeded,
                        noted: false,
                    };
                    self.timed_jobs().insert(job.id.clone(), timed);
                }
                self.index_pending(&res.pending);
                if seed.is_empty() {
                    self.store.complete_empty(&job.id).await?;
                    let job = self.store.get_job(&job.id).await?;
                    return Ok((job, false));
                }
                return Ok((job, false));
            };
            if !matches!(conflict, Error::JobActive) {
                return Err(conflict);
            }
            #[cfg(test)]
            {
                let hook = self.after_join.lock().expect("after join").clone();
                if let Some(hook) = hook {
                    hook(job.id.clone()).await;
                }
            }
            if !timed {
                self.timed_jobs().remove(&job.id);
            }
            // The active job can end after the insert saw it, and a quiet
            // timed job is then deleted: either way start over, and the next
            // insert creates the job.
            match self.promote(&job.id, spec.priority).await {
                Ok(()) => {}
                Err(Error::JobInactive | Error::NotFound) => continue,
                Err(e) => return Err(e),
            }
            match self.enqueue_job(&job.id, seed.clone()).await {
                Ok(()) => {}
                Err(Error::JobInactive | Error::NotFound) => continue,
                Err(e) => return Err(e),
            }
            let job = self.store.get_job(&job.id).await?;
            return Ok((job, true));
        }
    }

    /// Adds standalone tasks at priority `p` (a per-title refresh).
    pub async fn enqueue(self: &Arc<Self>, p: Priority, tasks: Vec<NewTask>) -> Result<()> {
        let tasks = self.prepare(tasks)?;
        let res = self.store.enqueue_standalone(p, &tasks).await?;
        self.index_pending(&res.pending);
        Ok(())
    }

    async fn enqueue_job(self: &Arc<Self>, job_id: &str, tasks: Vec<NewTask>) -> Result<()> {
        if tasks.is_empty() {
            return Ok(());
        }
        let res = self.store.enqueue(job_id, &tasks).await?;
        self.index_pending(&res.pending);
        Ok(())
    }

    /// Raises a job and its pending tasks to `p`; it never lowers anything.
    pub async fn promote(self: &Arc<Self>, job_id: &str, p: Priority) -> Result<()> {
        let changed = self.store.promote_job(job_id, p).await?;
        if !changed {
            return Ok(());
        }
        let now = self.clock.now();
        let raised = {
            let Ok(mut inner) = self.inner.lock() else {
                return Ok(());
            };
            let raised = inner.ix.raise_job(job_id, p, now);
            for run in inner.running.values() {
                if run.task.job_id == job_id && run.level() < p {
                    run.set_level(p);
                }
            }
            self.after_add(&mut inner, &raised, now);
            raised
        };
        let _ = raised;
        self.wake();
        Ok(())
    }

    /// Stops dispatching a job's pending tasks. Running preemptible tasks are
    /// interrupted and requeued; others finish.
    pub async fn pause_job(self: &Arc<Self>, id: &str) -> Result<()> {
        let was_paused = {
            let Ok(mut inner) = self.inner.lock() else {
                return Err(Error::message("tasks: scheduler poisoned"));
            };
            let was_paused = inner.ix.is_paused(id);
            let now = self.clock.now();
            inner.ix.hold(id, now);
            was_paused
        };
        if let Err(e) = self.store.pause_job(id).await {
            if !was_paused {
                let now = self.clock.now();
                if let Ok(mut inner) = self.inner.lock() {
                    inner.ix.release(id, now);
                }
                self.wake();
            }
            return Err(e);
        }
        if let Ok(inner) = self.inner.lock() {
            for run in inner.running.values() {
                if run.task.job_id == id && run.kind.preemptible {
                    run.cancel_with(Cause::Paused);
                }
            }
        }
        // A task of another job may have waited for a held one ([`Kind::after`]).
        self.wake();
        Ok(())
    }

    /// Makes a paused job's tasks eligible again.
    pub async fn resume_job(self: &Arc<Self>, id: &str) -> Result<()> {
        self.store.resume_job(id).await?;
        let now = self.clock.now();
        if let Ok(mut inner) = self.inner.lock() {
            inner.ix.release(id, now);
        }
        self.wake();
        Ok(())
    }

    /// Cancels a job: pending tasks are canceled, running ones interrupted.
    pub async fn cancel_job(self: &Arc<Self>, id: &str) -> Result<()> {
        let cancellation = self.store.cancel_job(id).await?;
        if let Ok(mut inner) = self.inner.lock() {
            inner.ix.remove_job(id);
            self.interrupt(&inner, &cancellation.running, Cause::Canceled);
        }
        if cancellation.running.is_empty() {
            self.timed_jobs().remove(id);
            self.ended.notify_waiters();
        }
        self.wake();
        Ok(())
    }

    fn interrupt(&self, inner: &Inner, ids: &[String], cause: Cause) {
        for id in ids {
            if let Some(run) = inner.running.get(id) {
                run.cancel_with(cause);
            }
        }
    }

    /// Requeues a failed task at requested with its attempts reset.
    pub async fn retry_task(self: &Arc<Self>, id: &str) -> Result<()> {
        let requeued = self
            .store
            .retry_failed(id, Priority::Requested, false)
            .await?;
        if !requeued {
            return Ok(());
        }
        let task = self.store.get_task(id).await?;
        self.index_pending(&[PendingTask::from(&task)]);
        Ok(())
    }

    /// Publishes a log line as a running task would, for a test of the live
    /// stream that has no handler to run.
    #[cfg(any(test, feature = "testing"))]
    pub async fn publish_for_test(&self, event: super::LogEvent, store: bool) {
        self.logs.publish(event, store);
    }

    /// Streams live task log lines and returns the cancel that closes the
    /// channel, like Go's `Subscribe`.
    pub fn subscribe_cancellable(
        self: &Arc<Self>,
        filter: LogFilter,
    ) -> (
        tokio::sync::mpsc::Receiver<LogEvent>,
        impl Fn() + Send + Sync + 'static,
    ) {
        Arc::clone(&self.logs).subscribe_cancellable(filter)
    }

    /// The last lines of the running tasks, oldest first per task.
    pub fn recent(&self, filter: &LogFilter) -> Vec<LogEvent> {
        self.logs.recent(filter)
    }

    /// Writes everything buffered: job progress, results and warnings, task
    /// checkpoints and stored log lines.
    pub async fn flush(self: &Arc<Self>) {
        let buffers: Vec<Arc<JobBuf>> = match self.jobs.lock() {
            Ok(jobs) => jobs.values().cloned().collect(),
            Err(_) => Vec::new(),
        };
        for buffer in buffers {
            self.flush_job(&buffer).await;
        }
        let runs: Vec<Arc<Run>> = match self.inner.lock() {
            Ok(inner) => inner.running.values().cloned().collect(),
            Err(_) => Vec::new(),
        };
        for run in runs {
            self.flush_checkpoint(&run).await;
        }
        for (job_id, lines) in self.logs.take_all() {
            self.write_logs(&job_id, &lines).await;
        }
    }

    async fn flush_loop(self: Arc<Self>) {
        loop {
            let tick = Arc::new(Notify::new());
            let at = Timestamp(self.clock.now().0 + self.flush_every.0 / 1_000_000);
            let notify = Arc::clone(&tick);
            let stop = self.clock.at(at, Box::new(move || notify.notify_one()));
            let notified = tick.notified();
            tokio::select! {
                _ = self.flush_stop.cancelled() => { stop.stop(); return; }
                _ = notified => { self.flush().await; }
            }
        }
    }

    /// Stops dispatching, interrupts running tasks so they return to pending,
    /// waits for them, and flushes buffered progress and logs. Safe to call
    /// more than once, and from [`Scheduler::run`]'s own shutdown.
    pub async fn close(self: &Arc<Self>) {
        if self.closed.swap(true, Ordering::SeqCst) {
            self.wait_idle().await;
            return;
        }
        self.inner_even_poisoned().closing = true;
        self.loop_stop.cancel();
        loop {
            let done = self.loop_done.notified();
            tokio::pin!(done);
            done.as_mut().enable();
            if !self.loop_running.load(Ordering::SeqCst) {
                break;
            }
            done.await;
        }
        for run in self.inner_even_poisoned().running.values() {
            run.cancel_with(Cause::Shutdown);
        }
        self.wait_idle().await;
        self.flush_stop.cancel();
        self.flush().await;
    }

    async fn shutdown(self: &Arc<Self>) {
        self.close().await;
    }

    async fn wait_idle(self: &Arc<Self>) {
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self.inner_even_poisoned().running.is_empty() {
                return;
            }
            idle.await;
        }
    }

    /// The scheduler state, also after a holder panicked: shutdown must
    /// still see the running tasks.
    fn inner_even_poisoned(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // --- workers -------------------------------------------------------

    /// Launches a worker for a claimed task. The lanes are already counted.
    async fn start(self: &Arc<Self>, task: Task, lanes: Vec<String>) {
        let kind = {
            let Ok(inner) = self.inner.lock() else {
                return;
            };
            inner.kinds.get(&task.kind).cloned()
        };
        let Some(kind) = kind else {
            return;
        };
        let now = self.clock.now();
        let level = task.priority;
        let job = self.acquire_job(&task.job_id);
        let run = Arc::new(Run {
            task: task.clone(),
            kind,
            lanes,
            cancel: CancellationToken::new(),
            cause: Mutex::new(None),
            started: now,
            preempting: AtomicBool::new(false),
            level: AtomicU8::new(level.as_i64() as u8),
            last_progress: Mutex::new(now),
            job,
            checkpoint: Mutex::new(Checkpoint::default()),
            timers: Mutex::new(Vec::new()),
        });
        {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.running.insert(task.id.clone(), Arc::clone(&run));
        }
        tokio::spawn(self.clone().work(run));
    }

    async fn work(self: Arc<Self>, run: Arc<Run>) {
        let kind = Arc::clone(&run.kind);
        if kind.timeout.0 > 0 {
            let at = Timestamp(run.started.0 + kind.timeout.0 / 1_000_000);
            let cancel = Arc::clone(&run);
            let timeout = kind.timeout;
            run.add_timer(self.clock.at(
                at,
                Box::new(move || cancel.cancel_with(Cause::Timeout(timeout))),
            ));
        }
        self.watch_progress(&run);
        self.emit(
            &run,
            Level::Debug,
            "task started",
            false,
            vec![("attempt", serde_json::json!(run.task.attempts + 1))],
        );

        let runtime = Runtime {
            scheduler: self.clone(),
            run: Arc::clone(&run),
        };
        // Go recovers a panic in a handler and fails the task with it. A Rust
        // panic aborts the task that panicked, so the handler runs in its own
        // task and a join error becomes the same failure.
        let handle = Arc::clone(&kind.handle);
        let task = run.task.clone();
        let result = match tokio::spawn(async move { handle(task, runtime).await }).await {
            Ok(result) => result,
            Err(error) => {
                let message = panic_message(error);
                let stack = std::backtrace::Backtrace::force_capture().to_string();
                self.emit(
                    &run,
                    Level::Error,
                    "task panicked",
                    true,
                    vec![
                        ("panic", serde_json::json!(message)),
                        ("stack", serde_json::json!(stack)),
                    ],
                );
                Err(TaskFailure::plain(message))
            }
        };
        run.stop_timers();
        self.finish(&run, result).await;

        {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.running.remove(&run.task.id);
            self.unuse(&mut inner, &run.lanes);
        }
        self.logs.forget(&run.task.id);
        self.release_job(&run.task.job_id).await;
        self.idle.notify_waiters();
        self.wake();
    }

    /// Arms the no-progress check: it fires `no_progress` after the last sign
    /// of life and re-arms for the remainder if there was one meanwhile.
    fn watch_progress(self: &Arc<Self>, run: &Arc<Run>) {
        let np = run.kind.no_progress;
        if np.0 <= 0 {
            return;
        }
        let last = run.last_progress();
        let now = self.clock.now();
        if now.0 >= last.0 + np.0 / 1_000_000 {
            run.cancel_with(Cause::NoProgress(np));
            return;
        }
        let at = Timestamp(last.0 + np.0 / 1_000_000);
        let scheduler = self.clone();
        let watched = Arc::clone(run);
        run.add_timer(self.clock.at(
            at,
            Box::new(move || {
                if !watched.cancel.is_cancelled() {
                    scheduler.watch_progress(&watched);
                }
            }),
        ));
    }

    /// Ends the attempt: saves the checkpoint, then applies the outcome in the
    /// store and the index.
    async fn finish(
        self: &Arc<Self>,
        run: &Arc<Run>,
        result: std::result::Result<(), TaskFailure>,
    ) {
        let task = &run.task;
        let duration = Duration((self.clock.now().0 - run.started.0).max(0) * 1_000_000);
        let dur_attr = vec![("duration_ms", serde_json::json!(duration.0 / 1_000_000))];
        if result.is_err() {
            self.flush_checkpoint(run).await;
        }
        self.flush_result(run).await;
        let cause = run.cause();
        let failure = result.err();
        match (failure, cause) {
            (None, _) => {
                self.emit(run, Level::Debug, "task finished", false, dur_attr);
                self.store_error(run, "succeed", self.store.succeed(&task.id).await);
                self.finish_outcome(run, OUTCOME_SUCCEEDED, duration);
            }
            (Some(_), Some(Cause::Shutdown)) => {
                self.emit(
                    run,
                    Level::Debug,
                    "task interrupted: shutdown",
                    false,
                    dur_attr,
                );
                self.requeue(run, RequeueOptions::default()).await;
                self.finish_outcome(run, OUTCOME_INTERRUPTED, duration);
            }
            (Some(_), Some(Cause::Paused)) => {
                self.emit(
                    run,
                    Level::Debug,
                    "task interrupted: job paused",
                    false,
                    dur_attr,
                );
                self.requeue(run, RequeueOptions::default()).await;
                self.finish_outcome(run, OUTCOME_INTERRUPTED, duration);
            }
            (Some(_), Some(Cause::Preempted)) => {
                self.emit(
                    run,
                    Level::Debug,
                    "task interrupted: preempted",
                    false,
                    dur_attr,
                );
                self.requeue(
                    run,
                    RequeueOptions {
                        preempted: true,
                        ..RequeueOptions::default()
                    },
                )
                .await;
                self.finish_outcome(run, OUTCOME_INTERRUPTED, duration);
            }
            (Some(_), Some(Cause::Canceled)) => {
                self.emit(run, Level::Debug, "task canceled", false, dur_attr);
                match self.store.cancel_task(&task.id).await {
                    Ok(()) => {}
                    Err(Error::NotRunning) => {}
                    Err(e) => self.store_error(run, "cancel", Err(e)),
                }
                self.finish_outcome(run, OUTCOME_CANCELED, duration);
            }
            (Some(failure), cause) => {
                let message = match cause {
                    Some(Cause::Timeout(_)) | Some(Cause::NoProgress(_)) => {
                        cause.map(|c| c.message()).unwrap_or_default()
                    }
                    _ => failure.message.clone(),
                };
                let steer = match cause {
                    Some(Cause::Timeout(_)) | Some(Cause::NoProgress(_)) => Steer::Plain,
                    _ => failure.steer,
                };
                self.apply_failure(run, &message, steer, dur_attr).await;
                // Go's `finish`: only an unavailable dependency reports an
                // interruption; a plain failure that will be retried reports
                // `retried`, and every other steering fails the attempt.
                let outcome = match steer {
                    Steer::Unavailable => OUTCOME_INTERRUPTED,
                    Steer::Plain
                        if task.idle_retries == 0
                            && task.attempts + 1 < run.kind.max_attempts() =>
                    {
                        OUTCOME_RETRIED
                    }
                    _ => OUTCOME_FAILED,
                };
                self.finish_outcome(run, outcome, duration);
            }
        }
    }

    fn finish_outcome(&self, run: &Arc<Run>, outcome: &str, duration: Duration) {
        if let Some(on_finish) = &self.on_finish {
            on_finish(&run.task.kind, outcome, duration);
        }
    }

    async fn apply_failure(
        self: &Arc<Self>,
        run: &Arc<Run>,
        message: &str,
        steer: Steer,
        dur_attr: Vec<(&'static str, serde_json::Value)>,
    ) {
        let task = &run.task;
        let error_attr = vec![("error", serde_json::json!(message))];
        match steer {
            Steer::Unavailable => {
                let until = Timestamp(self.clock.now().0 + self.lane_pause.0 / 1_000_000);
                if let Ok(mut inner) = self.inner.lock() {
                    for lane in &run.lanes {
                        if lane != LANE_WORKERS {
                            inner.lane_until.insert(lane.clone(), until);
                        }
                    }
                }
                let mut attrs = dur_attr;
                attrs.extend(error_attr);
                attrs.push(("until", serde_json::json!(until.0)));
                self.emit(
                    run,
                    Level::Warn,
                    "dependency unavailable: lanes paused",
                    true,
                    attrs,
                );
                self.requeue(run, RequeueOptions::default()).await;
            }
            Steer::Fatal => {
                let mut attrs = dur_attr;
                attrs.extend(error_attr);
                self.emit(
                    run,
                    Level::Error,
                    "task failed fatally: job failed",
                    true,
                    attrs,
                );
                match self.store.fail_fatal(&task.id, message).await {
                    Ok(cancellation) => {
                        if let Ok(mut inner) = self.inner.lock() {
                            inner.ix.remove_job(&task.job_id);
                            self.interrupt(&inner, &cancellation.running, Cause::Canceled);
                        }
                    }
                    Err(e) => self.store_error(run, "fail fatal", Err(e)),
                }
            }
            Steer::Permanent => {
                let mut attrs = dur_attr;
                attrs.extend(error_attr);
                self.emit(run, Level::Error, "task failed permanently", true, attrs);
                self.fail(run, message).await;
            }
            Steer::Plain => {
                let attempts = task.attempts + 1;
                if !run.kind.upkeep && task.idle_retries == 0 && attempts < run.kind.max_attempts()
                {
                    let wait = run.kind.backoff(attempts);
                    let mut attrs = dur_attr;
                    attrs.extend(error_attr);
                    attrs.push(("backoff", serde_json::json!(wait.to_string())));
                    self.emit(run, Level::Warn, "task failed, will retry", true, attrs);
                    let run_after = Timestamp(self.clock.now().0 + wait.0 / 1_000_000);
                    match self.store.retry(&task.id, message, run_after).await {
                        Ok(()) => self.reindex(&task.id).await,
                        Err(e) => self.store_error(run, "retry", Err(e)),
                    }
                    return;
                }
                let mut attrs = dur_attr;
                attrs.extend(error_attr);
                self.emit(run, Level::Error, "task failed", true, attrs);
                self.fail(run, message).await;
            }
        }
    }

    /// Writes a job result the task set before the outcome is applied.
    async fn flush_result(self: &Arc<Self>, run: &Arc<Run>) {
        let Some(buffer) = &run.job else {
            return;
        };
        let dirty = match buffer.state.lock() {
            Ok(state) => state.dirty_result || state.dirty_warnings,
            Err(_) => false,
        };
        if dirty {
            self.flush_job(buffer).await;
        }
    }

    /// Ends the task as failed and schedules the next idle retry.
    async fn fail(self: &Arc<Self>, run: &Arc<Run>, message: &str) {
        let mut spec = FailSpec {
            error: message.to_string(),
            retry_at: Timestamp::ZERO,
        };
        let delays = idle_retry_delays();
        let n = run.task.idle_retries;
        if !run.kind.upkeep && n >= 0 && (n as usize) < delays.len() {
            spec.retry_at = Timestamp(self.clock.now().0 + delays[n as usize].0 / 1_000_000);
        }
        if let Err(e) = self.store.fail(&run.task.id, &spec).await {
            self.store_error(run, "fail", Err(e));
            return;
        }
        if !spec.retry_at.is_zero() {
            if let Ok(mut inner) = self.inner.lock() {
                let earlier = inner
                    .next_retry
                    .map(|at| spec.retry_at.0 < at.0)
                    .unwrap_or(true);
                if earlier {
                    inner.next_retry = Some(spec.retry_at);
                }
            }
        }
    }

    async fn requeue(self: &Arc<Self>, run: &Arc<Run>, opts: RequeueOptions) {
        if let Err(e) = self.store.requeue(&run.task.id, &opts).await {
            self.store_error(run, "requeue", Err(e));
            return;
        }
        self.reindex(&run.task.id).await;
    }

    fn store_error(&self, run: &Arc<Run>, op: &str, error: Result<()>) {
        if let Err(e) = error {
            tracing::error!(task = %run.task.id, kind = %run.task.kind, error = %e, "tasks: {op}");
        }
    }

    async fn flush_checkpoint(self: &Arc<Self>, run: &Arc<Run>) {
        let checkpoint = {
            let Ok(mut cp) = run.checkpoint.lock() else {
                return;
            };
            if !cp.dirty {
                return;
            }
            cp.dirty = false;
            cp.value.clone()
        };
        match self
            .store
            .save_checkpoint(&run.task.id, checkpoint.as_ref())
            .await
        {
            Ok(()) => {}
            Err(Error::NotRunning) => {}
            Err(e) => {
                if let Ok(mut cp) = run.checkpoint.lock() {
                    cp.dirty = true;
                }
                self.store_error(run, "save checkpoint", Err(e));
            }
        }
    }

    fn acquire_job(self: &Arc<Self>, id: &str) -> Option<Arc<JobBuf>> {
        if id.is_empty() {
            return None;
        }
        let Ok(mut jobs) = self.jobs.lock() else {
            return None;
        };
        let buffer = jobs
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(JobBuf::new(id)));
        Some(Arc::clone(buffer))
    }

    /// Flushes a job's buffers when its last running task ends.
    async fn release_job(self: &Arc<Self>, id: &str) {
        if id.is_empty() {
            return;
        }
        let buffer = {
            let Ok(mut jobs) = self.jobs.lock() else {
                return;
            };
            let Some(buffer) = jobs.get(id).cloned() else {
                return;
            };
            // `refs` is the number of running tasks holding it.
            let refs = match self.inner.lock() {
                Ok(inner) => inner
                    .running
                    .values()
                    .filter(|r| r.task.job_id == id)
                    .count(),
                Err(_) => 0,
            };
            if refs > 0 {
                return;
            }
            jobs.remove(id);
            buffer
        };
        self.flush_job(&buffer).await;
        buffer.released.notify_waiters();
        self.settle_timed(id).await;
        self.ended.notify_waiters();
    }

    /// Returns once job `id` is no longer active (or no longer stored),
    /// and, for a timed job, once [`Scheduler::start_timed`]'s rule is
    /// applied.
    pub async fn until_job_done(&self, id: &str) {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            let active = match self.store.get_job(id).await {
                Ok(job) => job.state.active(),
                Err(_) => false,
            };
            if !active && !self.timed_jobs().contains_key(id) {
                return;
            }
            ended.await;
        }
    }

    fn timed_jobs(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Timed>> {
        self.timed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Applies [`Scheduler::start_timed`]'s rule once a timed job is done.
    async fn settle_timed(self: &Arc<Self>, id: &str) {
        let Some(timed) = self.timed_jobs().get(id).copied() else {
            return;
        };
        let job = match self.store.get_job(id).await {
            Ok(job) => job,
            Err(e) => {
                tracing::error!(job = %id, error = %e, "tasks: read timed job");
                self.timed_jobs().remove(id);
                return;
            }
        };
        if job.state.active() {
            return;
        }
        let failure = if job.state == super::JobState::Failed {
            Some(job.error.clone())
        } else if job.tasks_failed > 0 {
            let failed = self
                .store
                .job_tasks(id, TaskState::Failed, 1)
                .await
                .unwrap_or_default();
            Some(
                failed
                    .first()
                    .map(|t| t.last_error.clone())
                    .unwrap_or_default(),
            )
        } else {
            None
        };
        let key = (job.kind.clone(), job.key.clone());
        let drop = {
            let mut failing = self
                .failing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match failure {
                Some(error) if job.state != super::JobState::Canceled => {
                    failing.insert(key, error.clone()).as_ref() == Some(&error)
                }
                Some(_) => false,
                None => {
                    failing.remove(&key);
                    job.state == super::JobState::Completed
                        && job.tasks_total == timed.seeded
                        && !timed.noted
                        && job
                            .warnings
                            .as_ref()
                            .is_none_or(|w| w.as_array().is_none_or(Vec::is_empty))
                }
            }
        };
        if drop {
            if let Err(e) = self.store.delete_job(id).await {
                tracing::error!(job = %id, error = %e, "tasks: delete a quiet timed job");
            }
        }
        self.timed_jobs().remove(id);
    }

    /// Returns once no task of job `id` runs: at once when none runs now,
    /// else when the last running one has ended and its outcome is stored.
    pub async fn until_job_idle(&self, id: &str) {
        let buffer = match self.jobs.lock() {
            Ok(jobs) => jobs.get(id).cloned(),
            Err(poisoned) => poisoned.into_inner().get(id).cloned(),
        };
        let Some(buffer) = buffer else {
            return;
        };
        let released = buffer.released.notified();
        tokio::pin!(released);
        released.as_mut().enable();
        let held = match self.jobs.lock() {
            Ok(jobs) => jobs.get(id).is_some_and(|b| Arc::ptr_eq(b, &buffer)),
            Err(poisoned) => poisoned
                .into_inner()
                .get(id)
                .is_some_and(|b| Arc::ptr_eq(b, &buffer)),
        };
        if held {
            released.await;
        }
    }

    /// Returns once no task of `kind` in job `id` runs: at once when none
    /// runs now, else when the last one has ended and its outcome is stored.
    /// A test uses it to know that a new seed of that kind is not covered by
    /// a running task.
    #[cfg(any(test, feature = "testing"))]
    pub async fn until_kind_idle(&self, id: &str, kind: &str) {
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            let runs = self
                .inner_even_poisoned()
                .running
                .values()
                .any(|r| r.task.job_id == id && r.task.kind == kind);
            if !runs {
                return;
            }
            idle.await;
        }
    }

    async fn flush_job(self: &Arc<Self>, buffer: &Arc<JobBuf>) {
        let _guard = buffer.flush.lock().await;
        let (data, warnings) = {
            let Ok(mut state) = buffer.state.lock() else {
                return;
            };
            let data = JobData {
                progress: if state.dirty_progress {
                    state.progress.clone()
                } else {
                    None
                },
                result: if state.dirty_result {
                    state.result.clone()
                } else {
                    None
                },
                warnings: if state.dirty_warnings {
                    Some(serde_json::json!(state.warnings))
                } else {
                    None
                },
            };
            state.dirty_progress = false;
            state.dirty_result = false;
            state.dirty_warnings = false;
            (data, state.warnings.clone())
        };
        let _ = warnings;
        if data.progress.is_some() || data.result.is_some() || data.warnings.is_some() {
            if let Err(e) = self.store.update_job(&buffer.id, &data).await {
                if !matches!(e, Error::NotFound) {
                    tracing::error!(job = %buffer.id, error = %e, "tasks: update job");
                    if let Ok(mut state) = buffer.state.lock() {
                        state.dirty_progress |= data.progress.is_some();
                        state.dirty_result |= data.result.is_some();
                        state.dirty_warnings |= data.warnings.is_some();
                    }
                }
            }
        }
        let lines = self.logs.take(&buffer.id);
        if !lines.is_empty() {
            self.write_logs(&buffer.id, &lines).await;
        }
    }

    /// Reads the stored result and warnings once, so merges start from them.
    async fn load_job(self: &Arc<Self>, buffer: &Arc<JobBuf>) {
        {
            let Ok(state) = buffer.state.lock() else {
                return;
            };
            if state.loaded {
                return;
            }
        }
        let job = self.store.get_job(&buffer.id).await;
        let Ok(job) = job else {
            return;
        };
        if let Ok(mut state) = buffer.state.lock() {
            state.loaded = true;
            state.result = job.result;
            if let Some(serde_json::Value::Array(items)) = job.warnings {
                state.warnings = items
                    .into_iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect();
            }
        }
    }

    async fn write_logs(self: &Arc<Self>, job_id: &str, lines: &[LogLine]) {
        if let Err(e) = self
            .store
            .append_logs(job_id, lines, self.log_entries)
            .await
        {
            tracing::error!(job = %job_id, error = %e, "tasks: write job log");
        }
    }

    /// Sends one task line to the process log, the live stream and, when
    /// `store` is set, the job's stored log.
    pub(super) fn emit(
        &self,
        run: &Arc<Run>,
        level: Level,
        message: &str,
        store: bool,
        attrs: Vec<(&str, serde_json::Value)>,
    ) {
        let task = &run.task;
        let mut base: Vec<(&str, serde_json::Value)> = vec![
            ("task", serde_json::json!(task.id)),
            ("kind", serde_json::json!(task.kind)),
            ("key", serde_json::json!(task.key)),
        ];
        if !task.job_id.is_empty() {
            base.push(("job", serde_json::json!(task.job_id)));
        }
        // Go's slog event carries the attrs; tracing only takes literal field
        // names, so they ride along as `key=value` text after the message.
        // `task` and `job` (empty for a standalone task) link the stored app
        // log to the job log.
        let rendered = attrs
            .iter()
            .map(|(key, value)| match value {
                serde_json::Value::String(text) => format!("{key}={text}"),
                other => format!("{key}={other}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let line = if rendered.is_empty() {
            message.to_string()
        } else {
            format!("{message} {rendered}")
        };
        match level {
            Level::Debug => {
                tracing::debug!(task = %task.id, job = %task.job_id, kind = %task.kind, key = %task.key, "{line}")
            }
            Level::Info => {
                tracing::info!(task = %task.id, job = %task.job_id, kind = %task.kind, key = %task.key, "{line}")
            }
            Level::Warn => {
                tracing::warn!(task = %task.id, job = %task.job_id, kind = %task.kind, key = %task.key, "{line}")
            }
            Level::Error => {
                tracing::error!(task = %task.id, job = %task.job_id, kind = %task.kind, key = %task.key, "{line}")
            }
        }
        let mut stored = if level >= Level::Warn {
            let mut all = base;
            all.extend(attrs);
            all.push(("attempt", serde_json::json!(task.attempts + 1)));
            all
        } else {
            attrs
        };
        let raw = if stored.is_empty() {
            stored.clear();
            None
        } else {
            let mut map = serde_json::Map::new();
            for (key, value) in stored.drain(..) {
                map.insert(key.to_string(), value);
            }
            Some(serde_json::Value::Object(map))
        };
        if store {
            if let Some(timed) = self.timed_jobs().get_mut(&run.task.job_id) {
                timed.noted = true;
            }
        }
        self.logs.publish(
            LogEvent {
                line: LogLine {
                    seq: 0,
                    at: self.clock.now(),
                    level: level.as_str().to_string(),
                    message: message.to_string(),
                    attrs: raw,
                },
                job_id: task.job_id.clone(),
                task_id: task.id.clone(),
                kind: task.kind.clone(),
                key: task.key.clone(),
            },
            store,
        );
    }

    // --- preemption ----------------------------------------------------

    /// Counts the running tasks already being preempted that hold `lane`.
    fn freeing(inner: &Inner, lane: &str) -> i64 {
        let mut n = 0;
        for run in inner.running.values() {
            if run.preempting.load(Ordering::SeqCst) && run.lanes.iter().any(|l| l == lane) {
                n += 1;
            }
        }
        n
    }

    /// Checks preemption for tasks that entered or moved in the index.
    fn after_add(self: &Arc<Self>, inner: &mut Inner, pending: &[PendingTask], now: Timestamp) {
        let mut caps: Option<BTreeMap<String, i64>> = None;
        for p in pending {
            if p.priority != Priority::Requested || p.boost {
                continue;
            }
            let Some(entry) = inner.ix.get(&p.id) else {
                continue;
            };
            if entry.loc != super::index::Loc::Ready
                || entry.pending.priority != Priority::Requested
            {
                continue;
            }
            let entry_lanes = entry.lanes.clone();
            if caps.is_none() {
                caps = Some(self.capacities());
            }
            let caps = caps.clone().unwrap_or_default();
            self.preempt_for(inner, &p.id, &entry_lanes, &caps, now);
        }
    }

    fn preempt_for(
        self: &Arc<Self>,
        inner: &mut Inner,
        id: &str,
        lanes: &[String],
        caps: &BTreeMap<String, i64>,
        now: Timestamp,
    ) {
        let mut blocked: Vec<String> = Vec::new();
        for lane in lanes {
            if inner
                .lane_until
                .get(lane)
                .map(|until| until.0 > now.0)
                .unwrap_or(false)
            {
                return; // paused: no kill reopens it
            }
            let Some(capacity) = caps.get(lane) else {
                continue;
            };
            let over =
                inner.used.get(lane).copied().unwrap_or(0) - Self::freeing(inner, lane) - capacity
                    + 1;
            if over <= 0 {
                continue;
            }
            if over == 1 {
                blocked.push(lane.clone());
            } else {
                return; // one victim cannot unblock it
            }
        }
        if blocked.is_empty() {
            return;
        }
        let priority = match inner.ix.get(id) {
            Some(entry) => entry.pending.priority,
            None => return,
        };
        let mut victim: Option<Arc<Run>> = None;
        for run in inner.running.values() {
            if !run.kind.preemptible
                || run.preempting.load(Ordering::SeqCst)
                || run.cancel.is_cancelled()
                || run.level() >= priority
                || !holds_all(&run.lanes, &blocked)
            {
                continue;
            }
            victim = match victim {
                None => Some(Arc::clone(run)),
                Some(current) => {
                    if worse_victim(run, &current) {
                        Some(Arc::clone(run))
                    } else {
                        Some(current)
                    }
                }
            };
        }
        let Some(victim) = victim else {
            return;
        };
        victim.preempting.store(true, Ordering::SeqCst);
        inner.expedite.push(id.to_string());
        tracing::info!(
            victim = %victim.task.id,
            victim_kind = %victim.task.kind,
            victim_level = victim.level().as_str(),
            for_task = %id,
            lanes = ?blocked,
            "tasks: preempting"
        );
        victim.cancel_with(Cause::Preempted);
    }
}

/// Whether `have` contains every lane of `need`.
fn holds_all(have: &[String], need: &[String]) -> bool {
    need.iter().all(|n| have.iter().any(|h| h == n))
}

/// Go's `fmt.Errorf("panic: %v", p)`: the panic payload when it is a string,
/// and a plain description otherwise.
fn panic_message(error: tokio::task::JoinError) -> String {
    if error.is_cancelled() {
        return "panic: task cancelled".to_string();
    }
    match error.try_into_panic() {
        Ok(payload) => {
            if let Some(text) = payload.downcast_ref::<&str>() {
                return format!("panic: {text}");
            }
            if let Some(text) = payload.downcast_ref::<String>() {
                return format!("panic: {text}");
            }
            "panic: task panicked".to_string()
        }
        Err(error) => format!("panic: {error}"),
    }
}

/// Whether `a` is a better victim than `b`: lower level, then started later,
/// then by id for a stable choice.
fn worse_victim(a: &Run, b: &Run) -> bool {
    if a.level() != b.level() {
        return a.level() < b.level();
    }
    if a.started != b.started {
        return a.started.0 > b.started.0;
    }
    a.task.id < b.task.id
}

fn now_for(clock: &Arc<dyn Clock>) -> Timestamp {
    clock.now()
}

/// One running task's [`Runtime`]: what a handler may do.
pub struct Runtime {
    scheduler: Arc<Scheduler>,
    run: Arc<Run>,
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("task", &self.run.task.id)
            .finish()
    }
}

impl Clone for Runtime {
    fn clone(&self) -> Runtime {
        Runtime {
            scheduler: Arc::clone(&self.scheduler),
            run: Arc::clone(&self.run),
        }
    }
}

impl Runtime {
    /// The task this runtime belongs to.
    pub fn task(&self) -> &Task {
        &self.run.task
    }

    /// Cancelled when the scheduler ends this attempt.
    pub fn cancel_token(&self) -> CancellationToken {
        self.run.cancel.clone()
    }

    /// Whether this attempt ended because it ran longer than its kind's
    /// timeout. A cancelled attempt for which this is false was interrupted
    /// or canceled, which says nothing about the work.
    pub fn timed_out(&self) -> bool {
        matches!(self.run.cause(), Some(Cause::Timeout(_)))
    }

    /// Adds children to the handler's job at the job's priority, or, for a
    /// standalone task, standalone tasks at its own priority.
    pub async fn enqueue(&self, tasks: Vec<NewTask>) -> Result<()> {
        self.run.touch(self.scheduler.clock.now());
        if self.run.task.job_id.is_empty() {
            self.scheduler.enqueue(self.run.task.priority, tasks).await
        } else {
            self.scheduler
                .enqueue_job(&self.run.task.job_id, tasks)
                .await
        }
    }

    /// Starts or joins another job (scan to metadata) with the same rules as
    /// [`Scheduler::start_job`].
    pub async fn enqueue_into(&self, spec: JobSpec, tasks: Vec<NewTask>) -> Result<()> {
        self.run.touch(self.scheduler.clock.now());
        self.scheduler.start_job(&spec, tasks).await.map(|_| ())
    }

    /// Sets the job's progress.
    pub fn report(&self, progress: super::RawJson) {
        self.run.touch(self.scheduler.clock.now());
        let Some(buffer) = &self.run.job else {
            return;
        };
        if let Ok(mut state) = buffer.state.lock() {
            state.progress = Some(progress);
            state.dirty_progress = true;
        }
    }

    /// Where a restarted task resumes; `None` on a first run.
    pub fn checkpoint(&self) -> Option<serde_json::Value> {
        self.run.task.checkpoint.clone()
    }

    /// Stores the task's checkpoint, flushed at most once a second and always
    /// when the task stops or is interrupted.
    pub fn save_checkpoint(&self, checkpoint: serde_json::Value) {
        if let Ok(mut cp) = self.run.checkpoint.lock() {
            cp.value = Some(checkpoint);
            cp.dirty = true;
        }
        self.run.touch(self.scheduler.clock.now());
    }

    /// Merges into the job result.
    pub async fn set_result<F>(&self, f: F)
    where
        F: FnOnce(Option<super::RawJson>) -> super::RawJson,
    {
        let Some(buffer) = self.run.job.as_ref() else {
            return;
        };
        let buffer = Arc::clone(buffer);
        self.scheduler.load_job(&buffer).await;
        let mut state = match buffer.state.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        let previous = state.result.clone();
        state.result = Some(f(previous));
        state.dirty_result = true;
    }

    /// Adds a job warning.
    pub async fn warn(&self, message: &str) {
        if let Some(buffer) = self.run.job.clone() {
            self.scheduler.load_job(&buffer).await;
            if let Ok(mut state) = buffer.state.lock() {
                state.warnings.push(message.to_string());
                state.dirty_warnings = true;
            }
        }
        self.scheduler
            .emit(&self.run, Level::Warn, message, true, Vec::new());
    }

    /// Writes to the job log (info and above, batched), the live stream (all
    /// levels) and the process log.
    pub fn log(&self, level: Level, message: &str, attrs: Vec<(&str, serde_json::Value)>) {
        let store = level >= Level::Info;
        self.scheduler.emit(&self.run, level, message, store, attrs);
    }
}

impl Scheduler {
    /// The scheduler's lane governor answer for a lane, for the queue view.
    pub fn lane_capacity(&self, lane: &str, configured: i64) -> i64 {
        self.gov.capacity(lane, configured)
    }
}

/// The default backoff, exposed for a kind that picks its own.
pub fn default_backoff_for(kind: &Kind, failed: i64) -> Duration {
    match &kind.backoff {
        Some(f) => f(failed),
        None => default_backoff(failed),
    }
}

/// [`DEFAULT_MAX_ATTEMPTS`], re-exported for a handler that needs it.
pub const MAX_ATTEMPTS_DEFAULT: i64 = DEFAULT_MAX_ATTEMPTS;
