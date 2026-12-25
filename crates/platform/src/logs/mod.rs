//! The process log pipeline: stderr, the stored log `logs.db` and the rolling
//! text file `moss.log`.
//!
//! - Two `tracing` layers, each with its own [`Targets`] filter: the stderr
//!   formatter, and [`StoreLayer`], which turns each event into a [`LogRow`]
//!   and hands it to one writer thread through a bounded channel. A full
//!   channel drops the row and counts it; the caller never waits.
//! - The writer thread scrubs each row once ([`scrub`]), writes it to
//!   `logs.db` (rusqlite, in batches) and to `moss.log`. It is a plain OS
//!   thread, so it works before the runtime exists and during a panic, and
//!   sqlx's own debug lines cannot feed back into it.
//! - [`Levels`] is the settings service's handle: the level, the debug
//!   window, stderr on or off, and the retention.
//!
//! Request rows get their ids from the request span (target
//! [`REQUEST_TARGET`]) or the request id task-local.

mod db;
mod layer;
pub mod read;
pub mod scrub;
mod textfile;
mod writer;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration as StdDuration;

use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::{Layer, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{reload, Registry};

use crate::config::{self, SettingValue};
use crate::logging::{Handle, Level};
use crate::timestamp::{Duration, Timestamp};

pub use layer::StoreLayer;
pub use textfile::{escape_into, list_files, LogFile};

/// The target of the request span. stderr never shows it; the stored log
/// always reads it, whatever the level, so request rows carry their ids.
pub const REQUEST_TARGET: &str = "moss::request";
/// The target of the panic hook's event. stderr leaves it out: the default
/// panic hook prints the panic there already.
pub const PANIC_TARGET: &str = "moss::panic";
/// The target of startup failures written by `main`.
pub const STARTUP_TARGET: &str = "moss::startup";
/// Rows the channel holds before new ones are dropped.
pub const CHANNEL_ROWS: usize = 8192;
/// Rows written to `logs.db` in one transaction.
pub const BATCH_ROWS: usize = 500;
/// The longest a row waits in the writer before it is written.
pub const BATCH_WAIT: StdDuration = StdDuration::from_secs(1);
/// A request this slow is logged at `warn`, so a `warn` level stores it.
pub const SLOW_REQUEST_MS: i64 = 1000;
/// The stored log's file name in the data directory.
pub const DB_FILE: &str = "logs.db";
/// The text log's file name in the log folder.
pub const TEXT_FILE: &str = "moss.log";
/// The text log's size per file before it rotates.
pub const FILE_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// The text log's file count: `moss.log` and `moss.log.1` to `moss.log.4`.
pub const FILE_COUNT: usize = 5;

/// Row priorities. Retention deletes low first and high last.
pub mod priority {
    /// `debug` and `trace`.
    pub const LOW: u8 = 0;
    /// `info` and request lines.
    pub const NORMAL: u8 = 1;
    /// `warn`, `error`, panics, internal errors.
    pub const HIGH: u8 = 2;
}

/// One log event on its way to the writer. Values are not scrubbed yet: the
/// writer does that once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogRow {
    /// Epoch milliseconds.
    pub at: i64,
    /// 0 trace, 1 debug, 2 info, 3 warn, 4 error.
    pub level: u8,
    /// See [`priority`].
    pub priority: u8,
    /// The `tracing` target (the module path for most events).
    pub target: &'static str,
    /// The message text.
    pub message: String,
    /// The other fields, in order.
    pub fields: Vec<(&'static str, String)>,
    /// The server-made request id.
    pub request_id: Option<String>,
    /// The client's `X-Request-Id`.
    pub client_request_id: Option<String>,
    /// The signed-in user of the request.
    pub user_id: Option<String>,
    /// The job a task line belongs to.
    pub job_id: Option<String>,
    /// The task a task line belongs to.
    pub task_id: Option<String>,
}

/// The stored level number of a `tracing` level.
pub fn level_number(level: tracing::Level) -> u8 {
    match level {
        tracing::Level::TRACE => 0,
        tracing::Level::DEBUG => 1,
        tracing::Level::INFO => 2,
        tracing::Level::WARN => 3,
        tracing::Level::ERROR => 4,
    }
}

/// The name of a stored level number.
pub fn level_name(level: u8) -> &'static str {
    match level {
        0 => "TRACE",
        1 => "DEBUG",
        2 => "INFO",
        3 => "WARN",
        _ => "ERROR",
    }
}

/// The default priority of a level: debug and trace low, info normal, warn
/// and error high.
pub fn default_priority(level: u8) -> u8 {
    match level {
        0 | 1 => priority::LOW,
        2 => priority::NORMAL,
        _ => priority::HIGH,
    }
}

/// What one purge deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// Rows older than the age of their priority.
    pub by_age: u64,
    /// Rows deleted to get under the size cap.
    pub by_size: u64,
    /// The used size after the purge, in bytes.
    pub used_bytes: u64,
}

/// The retention in effect. The settings service changes it live; the purge
/// reads it at each run.
#[derive(Debug)]
pub struct Retention {
    max_bytes: AtomicI64,
    /// Ages in milliseconds by priority.
    ages_ms: [AtomicI64; 3],
}

/// One snapshot of [`Retention`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// The size cap in bytes.
    pub max_bytes: i64,
    /// The age per priority in milliseconds (low, normal, high).
    pub ages_ms: [i64; 3],
}

impl Default for Retention {
    fn default() -> Self {
        Retention {
            max_bytes: AtomicI64::new(config::DEFAULT_LOGS_MAX_SIZE_MB * 1024 * 1024),
            ages_ms: [
                AtomicI64::new(ms(config::DEFAULT_LOGS_MAX_AGE_LOW)),
                AtomicI64::new(ms(config::DEFAULT_LOGS_MAX_AGE_NORMAL)),
                AtomicI64::new(ms(config::DEFAULT_LOGS_MAX_AGE_HIGH)),
            ],
        }
    }
}

fn ms(d: Duration) -> i64 {
    d.nanos() / 1_000_000
}

impl Retention {
    /// The policy now.
    pub fn policy(&self) -> Policy {
        Policy {
            max_bytes: self.max_bytes.load(Ordering::Relaxed),
            ages_ms: [
                self.ages_ms[0].load(Ordering::Relaxed),
                self.ages_ms[1].load(Ordering::Relaxed),
                self.ages_ms[2].load(Ordering::Relaxed),
            ],
        }
    }

    /// Applies one retention setting. Zero or invalid values fall back to the
    /// default. Other keys are ignored.
    pub fn set(&self, key: &str, value: &SettingValue) {
        let age = |default: Duration| match Duration::parse(value.text()) {
            Ok(d) if d.nanos() > 0 => ms(d),
            _ => ms(default),
        };
        match key {
            "KOWNIP_LOGS_MAX_SIZE_MB" => {
                let mb = match value.integer() {
                    n if n > 0 => n,
                    _ => config::DEFAULT_LOGS_MAX_SIZE_MB,
                };
                self.max_bytes
                    .store(mb.saturating_mul(1024 * 1024), Ordering::Relaxed);
            }
            "KOWNIP_LOGS_MAX_AGE_LOW" => {
                self.ages_ms[0].store(age(config::DEFAULT_LOGS_MAX_AGE_LOW), Ordering::Relaxed)
            }
            "KOWNIP_LOGS_MAX_AGE_NORMAL" => {
                self.ages_ms[1].store(age(config::DEFAULT_LOGS_MAX_AGE_NORMAL), Ordering::Relaxed)
            }
            "KOWNIP_LOGS_MAX_AGE_HIGH" => {
                self.ages_ms[2].store(age(config::DEFAULT_LOGS_MAX_AGE_HIGH), Ordering::Relaxed)
            }
            _ => {}
        }
    }
}

/// Counters the report and the Logs page show.
#[derive(Debug, Default)]
pub struct Stats {
    /// Rows dropped because the channel was full.
    pub dropped: AtomicU64,
    /// Rows deleted by the purge since start.
    pub purged: AtomicU64,
    /// When the last purge ran (epoch ms) and what it deleted.
    pub last_purge: Mutex<Option<(i64, PurgeReport)>>,
}

/// The writer's channel. Rows count against a bound and are dropped when it
/// is reached, so logging never waits; control messages always go through,
/// behind the rows sent before them.
#[derive(Clone)]
pub(crate) struct Feed {
    tx: mpsc::Sender<Msg>,
    queued: Arc<AtomicUsize>,
    rows: usize,
}

impl Feed {
    /// A feed that holds at most `rows` rows, and its receiving end.
    pub(crate) fn new(rows: usize) -> (Feed, mpsc::Receiver<Msg>, Arc<AtomicUsize>) {
        let (tx, rx) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let feed = Feed {
            tx,
            queued: Arc::clone(&queued),
            rows: rows.max(1),
        };
        (feed, rx, queued)
    }

    /// Sends a row; false when it was dropped (the feed is full or the
    /// writer is gone).
    pub(crate) fn row(&self, row: LogRow) -> bool {
        if self.queued.fetch_add(1, Ordering::AcqRel) >= self.rows {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            return false;
        }
        if self.tx.send(Msg::Row(Box::new(row))).is_err() {
            self.queued.fetch_sub(1, Ordering::AcqRel);
            return false;
        }
        true
    }

    /// Sends a control message; an error when the writer is gone.
    fn control(&self, msg: Msg) -> Result<(), ()> {
        self.tx.send(msg).map_err(|_| ())
    }
}

/// What the admin API shows about the stored log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// `logs.db`; `None` when there is no stored log.
    pub db_path: Option<PathBuf>,
    /// The folder of `moss.log`; `None` when there is no text file.
    pub log_dir: Option<PathBuf>,
    /// Rows dropped because the channel was full, since start.
    pub dropped: u64,
    /// Rows deleted by the purge, since start.
    pub purged: u64,
    /// When the last purge ran and what it deleted.
    pub last_purge: Option<(Timestamp, PurgeReport)>,
    /// The size cap in bytes and the age per priority in ms.
    pub retention: Option<Policy>,
    /// The end of the debug window, if one is set.
    pub debug_until: Option<Timestamp>,
}

/// What travels to the writer thread.
pub(crate) enum Msg {
    /// One row.
    Row(Box<LogRow>),
    /// Write what is pending, then answer.
    Flush(mpsc::Sender<()>),
    /// Run the retention purge, then answer.
    Purge(mpsc::Sender<PurgeReport>),
    /// Write what is pending and stop.
    Stop,
}

/// Where the logs go. [`Options::from_env`] reads the environment only, so
/// logging starts before the configuration is loaded.
#[derive(Debug, Clone)]
pub struct Options {
    /// The level for every output.
    pub level: Level,
    /// Whether stderr gets the lines.
    pub stderr: bool,
    /// `logs.db`; `None` for no stored log.
    pub db_path: Option<PathBuf>,
    /// The folder for `moss.log`; `None` for no text file.
    pub log_dir: Option<PathBuf>,
    /// The text file's size per file.
    pub file_max_bytes: u64,
    /// The text file's file count.
    pub file_count: usize,
    /// The channel size.
    pub channel_rows: usize,
}

impl Options {
    /// The options from `KOWNIP_SERVER_DATA_DIR`, `KOWNIP_SERVER_LOG_DIR`,
    /// `KOWNIP_SERVER_LOG_LEVEL` and `KOWNIP_LOGS_STDERR`, with the defaults
    /// the configuration uses.
    pub fn from_env() -> Options {
        Options::from_lookup(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
    }

    /// [`Options::from_env`] over any lookup.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Options {
        let data_dir = lookup("KOWNIP_SERVER_DATA_DIR").unwrap_or_else(|| "data".to_string());
        let log_dir =
            lookup("KOWNIP_SERVER_LOG_DIR").unwrap_or_else(|| config::default_log_dir(&data_dir));
        let stderr = !matches!(
            lookup("KOWNIP_LOGS_STDERR").as_deref(),
            Some("false" | "0" | "off" | "no")
        );
        Options {
            level: Level::parse(&lookup("KOWNIP_SERVER_LOG_LEVEL").unwrap_or_default()),
            stderr,
            db_path: Some(PathBuf::from(data_dir).join(DB_FILE)),
            log_dir: Some(PathBuf::from(log_dir)),
            file_max_bytes: FILE_MAX_BYTES,
            file_count: FILE_COUNT,
            channel_rows: CHANNEL_ROWS,
        }
    }
}

type FilterHandle = reload::Handle<Targets, Registry>;

/// The level filter of the stored log: `moss=<level>,warn`, plus request
/// spans at every level. The Usenet engine's `moss_usenet` target is named
/// so its warnings (provider errors, slow segments) stay in `moss.log`
/// whatever the default becomes.
pub fn store_targets(level: Level) -> Targets {
    Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("moss", LevelFilter::from_level(level.tracing()))
        .with_target("moss_usenet", LevelFilter::WARN)
        .with_target(REQUEST_TARGET, LevelFilter::TRACE)
}

/// The level filter of stderr: `moss=<level>,warn` without request spans and
/// panic events, or nothing when stderr is off.
pub fn stderr_targets(level: Level, on: bool) -> Targets {
    if !on {
        return Targets::new();
    }
    Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("moss", LevelFilter::from_level(level.tracing()))
        .with_target(REQUEST_TARGET, LevelFilter::OFF)
        .with_target(PANIC_TARGET, LevelFilter::OFF)
}

/// The filter state and the reload handles.
struct Control {
    state: Mutex<State>,
    stderr: Option<FilterHandle>,
    store: Option<FilterHandle>,
    /// The end of the debug window in epoch ms; 0 for none.
    debug_until_ms: AtomicI64,
    /// Whether the filters are raised for the debug window now.
    debug_on: AtomicBool,
}

struct State {
    level: Level,
    stderr: bool,
}

impl Control {
    /// Sets both filters from the state and the debug window. The debug
    /// window raises both outputs; stderr still shows nothing when it is off.
    fn apply(&self, now_ms: i64) {
        let until = self.debug_until_ms.load(Ordering::Relaxed);
        let debug = until > now_ms;
        self.debug_on.store(debug, Ordering::Relaxed);
        let (level, stderr) = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (state.level, state.stderr)
        };
        let stored = if debug { Level::Debug } else { level };
        if let Some(handle) = &self.store {
            let _ = handle.reload(store_targets(stored));
        }
        if let Some(handle) = &self.stderr {
            let _ = handle.reload(stderr_targets(stored, stderr));
        }
    }

    /// Lowers the filters once the debug window has passed.
    fn expire(&self, now_ms: i64) {
        if self.debug_on.load(Ordering::Relaxed)
            && self.debug_until_ms.load(Ordering::Relaxed) <= now_ms
        {
            self.apply(now_ms);
        }
    }
}

/// The settings service's handle on the pipeline.
pub struct Levels {
    control: Arc<Control>,
    tx: Option<Feed>,
    retention: Arc<Retention>,
    stats: Arc<Stats>,
    db_path: Option<PathBuf>,
    log_dir: Option<PathBuf>,
}

impl Levels {
    /// The counters.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The retention in effect.
    pub fn retention(&self) -> Policy {
        self.retention.policy()
    }
}

impl Handle for Levels {
    fn set_level(&self, level: Level) {
        self.control
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .level = level;
        self.control.apply(Timestamp::now().0);
    }

    fn set_logs_setting(&self, key: &str, value: &SettingValue) {
        match key {
            "KOWNIP_LOGS_STDERR" => {
                self.control
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .stderr = value.text() == "true";
                self.control.apply(Timestamp::now().0);
            }
            config::LOGS_DEBUG_UNTIL => {
                let until = Timestamp::parse_rfc3339(value.text())
                    .map(|t| t.0)
                    .unwrap_or(0);
                self.control.debug_until_ms.store(until, Ordering::Relaxed);
                self.control.apply(Timestamp::now().0);
            }
            _ => self.retention.set(key, value),
        }
    }

    fn purge(&self) -> Option<PurgeReport> {
        let tx = self.tx.as_ref()?;
        let (answer, wait) = mpsc::channel();
        tx.control(Msg::Purge(answer)).ok()?;
        let report = wait.recv_timeout(StdDuration::from_secs(300)).ok()?;
        *self
            .stats
            .last_purge
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((Timestamp::now().0, report.clone()));
        Some(report)
    }

    fn status(&self) -> Option<Status> {
        let last_purge = self
            .stats
            .last_purge
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .map(|(at, report)| (Timestamp(at), report));
        Some(Status {
            db_path: self.db_path.clone(),
            log_dir: self.log_dir.clone(),
            dropped: self.stats.dropped.load(Ordering::Relaxed),
            purged: self.stats.purged.load(Ordering::Relaxed),
            last_purge,
            retention: Some(self.retention.policy()),
            debug_until: self.debug_until(),
        })
    }

    fn debug_until(&self) -> Option<Timestamp> {
        self.control.expire(Timestamp::now().0);
        match self.control.debug_until_ms.load(Ordering::Relaxed) {
            0 => None,
            until => Some(Timestamp(until)),
        }
    }
}

/// Owns the writer thread. [`Guard::shutdown`] (or drop) writes what is
/// pending and joins the thread.
pub struct Guard {
    tx: Option<Feed>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Guard {
    /// Writes every row sent so far, waiting up to a few seconds.
    pub fn flush(&self) {
        if let Some(tx) = &self.tx {
            flush_via(tx, StdDuration::from_secs(5));
        }
    }

    /// Writes what is pending and stops the writer.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.control(Msg::Stop);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The pipeline [`build`] made: the subscriber to install, the handle and the
/// writer guard.
pub struct Logging<S> {
    /// The subscriber: install it globally or with `with_default`.
    pub subscriber: S,
    /// The settings handle.
    pub levels: Arc<Levels>,
    /// The writer guard; `None` when there is neither `logs.db` nor a file.
    pub guard: Option<Guard>,
    /// Problems met while opening the outputs (an unwritable folder, a
    /// corrupt `logs.db`), to log as warnings once the subscriber runs.
    pub notes: Vec<String>,
}

/// The installed pipeline's global sender, for [`flush`] from the panic hook.
static GLOBAL: OnceLock<Feed> = OnceLock::new();

/// The writer thread's name; [`flush`] never waits on itself.
const WRITER_THREAD: &str = "moss-logs";

/// Builds the subscriber, opens `logs.db` and the text file, and starts the
/// writer. An output that cannot open is left out with a note; logging never
/// stops startup.
pub fn build(opts: Options) -> Logging<impl tracing::Subscriber + Send + Sync + 'static> {
    let mut notes = Vec::new();
    let stats = Arc::new(Stats::default());
    let db_path = opts.db_path.clone();
    let log_dir = opts.log_dir.clone();
    let retention = Arc::new(Retention::default());

    let database = opts.db_path.as_deref().and_then(|path| {
        let (database, mut opened) = db::open(path);
        notes.append(&mut opened);
        database
    });
    let file = opts.log_dir.as_deref().and_then(|dir| {
        match textfile::TextFile::open(dir, opts.file_max_bytes, opts.file_count) {
            Ok(file) => Some(file),
            Err(e) => {
                notes.push(format!(
                    "logs: cannot write {}: {e}; continuing without a log file",
                    dir.join(TEXT_FILE).display()
                ));
                None
            }
        }
    });

    let mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>> = Vec::new();
    let (stderr_filter, stderr_handle) =
        reload::Layer::new(stderr_targets(opts.level, opts.stderr));
    layers.push(
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_target(false)
            .with_filter(stderr_filter)
            .boxed(),
    );

    let mut tx_out = None;
    let mut guard = None;
    let control = if database.is_some() || file.is_some() {
        let (store_filter, store_handle) = reload::Layer::new(store_targets(opts.level));
        let (tx, rx, queued) = Feed::new(opts.channel_rows);
        layers.push(
            StoreLayer::new(tx.clone(), Arc::clone(&stats))
                .with_filter(store_filter)
                .boxed(),
        );
        let control = Arc::new(Control {
            state: Mutex::new(State {
                level: opts.level,
                stderr: opts.stderr,
            }),
            stderr: Some(stderr_handle),
            store: Some(store_handle),
            debug_until_ms: AtomicI64::new(0),
            debug_on: AtomicBool::new(false),
        });
        let writer = writer::Writer::new(
            database,
            file,
            Arc::clone(&retention),
            Arc::clone(&stats),
            Arc::clone(&control),
        );
        let join = std::thread::Builder::new()
            .name(WRITER_THREAD.to_string())
            .spawn(move || writer.run(rx, queued));
        match join {
            Ok(join) => {
                guard = Some(Guard {
                    tx: Some(tx.clone()),
                    join: Some(join),
                });
                tx_out = Some(tx);
            }
            Err(e) => notes.push(format!("logs: cannot start the writer thread: {e}")),
        }
        control
    } else {
        Arc::new(Control {
            state: Mutex::new(State {
                level: opts.level,
                stderr: opts.stderr,
            }),
            stderr: Some(stderr_handle),
            store: None,
            debug_until_ms: AtomicI64::new(0),
            debug_on: AtomicBool::new(false),
        })
    };

    Logging {
        subscriber: Registry::default().with(layers),
        levels: Arc::new(Levels {
            control,
            tx: tx_out,
            retention,
            stats,
            db_path,
            log_dir,
        }),
        guard,
        notes,
    }
}

/// [`build`] and install the subscriber for the whole process, then log the
/// notes. Returns the handle and the guard; `main` keeps the guard until the
/// end and flushes before `process::exit`.
pub fn init(opts: Options) -> (Arc<Levels>, Option<Guard>) {
    let built = build(opts);
    // `try_init` also forwards `log` records (from crates that use `log`).
    let installed = built.subscriber.try_init().is_ok();
    if installed {
        if let Some(tx) = built.levels.tx.clone() {
            let _ = GLOBAL.set(tx);
        }
    }
    for note in &built.notes {
        if installed {
            tracing::warn!(target: "moss::logs", "{note}");
        } else {
            eprintln!("kownip: {note}");
        }
    }
    (built.levels, built.guard)
}

/// Writes every row sent so far by the installed pipeline, waiting up to two
/// seconds. Safe to call from the panic hook.
pub fn flush() {
    if std::thread::current().name() == Some(WRITER_THREAD) {
        return;
    }
    if let Some(tx) = GLOBAL.get() {
        flush_via(tx, StdDuration::from_secs(2));
    }
}

fn flush_via(tx: &Feed, wait: StdDuration) {
    let (answer, done) = mpsc::channel();
    if tx.control(Msg::Flush(answer)).is_ok() {
        let _ = done.recv_timeout(wait);
    }
}

/// Installs the panic hook: the panic goes through `tracing` (target
/// [`PANIC_TARGET`], with a backtrace), then the previous hook runs, then the
/// pipeline is flushed. Without it a panic in a spawned task reaches stderr
/// only.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_panic(info);
        previous(info);
        flush();
    }));
}

/// The panic hook's log event.
pub fn log_panic(info: &std::panic::PanicHookInfo<'_>) {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".to_string());
    let location = info
        .location()
        .map(|l| format!("{}:{}", l.file(), l.line()))
        .unwrap_or_default();
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_string();
    let backtrace = std::backtrace::Backtrace::force_capture();
    tracing::error!(
        target: PANIC_TARGET,
        location = %location,
        thread = %thread,
        backtrace = %backtrace,
        "panic: {message}"
    );
}
