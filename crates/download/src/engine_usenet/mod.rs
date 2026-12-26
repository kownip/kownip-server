//! The built-in Usenet engine, backed by `moss-usenet`.
//!
//! Each `usenet` download client is a downloader of its own: a
//! [`UsenetRuntime`] in the [`UsenetRuntimes`] registry, with its own NNTP
//! client over its enabled accounts, pause, speed limit and jobs. An NZB is planned with `moss_usenet::plan`:
//! it reads the first articles, names obfuscated files from the PAR2 index,
//! maps stored RAR and 7z members to byte ranges, verifies container headers,
//! and checks that the articles exist. Then, per mode:
//! - **download**: every file is read through a strict `SourceReader` and
//!   written to `<folder>/<category>/<job>/`; the poller imports it. A post whose files
//!   cannot be read that way (a compressed archive, or articles missing that its PAR2
//!   files may replace) is downloaded as it was posted, repaired and unpacked on disk
//!   ([`unpack`]);
//! - **on-demand**: nothing more is fetched; each file's `Source` JSON is
//!   kept, the importer writes stream markers, and articles are fetched
//!   on demand through [`UsenetRuntime`].
//!
//! On demand, compressed archives and posts with articles gone from every provider fail at
//! import with the planner's reason; in both modes, so do encrypted archives no known
//! password opens, and what no repair can save. The poller blocklists them.
//!
//! The `verify` setting picks how many articles the import checks: `header`
//! (the default: first articles and the head and tail probes, then the health
//! check sweeps the rest) or `full` (every segment of every playable file
//! before the file is imported).
//! The import also keeps the PAR2 set and the posted date
//! ([`UsenetRelease`]); the poller stores them for later checks and repair.
//!
//! Jobs are saved under `<folder>/.jobs/<client id>/` (state, `Source` JSON layouts, the NZB):
//! after a restart an unfinished job starts again where it can (a known
//! layout skips the import). On-demand files survive anyway: their markers
//! hold the `Source` JSON.
//!
//! A download goes on where it stopped. Each file is written to
//! `<target>.kownip-partial` and renamed to its target once whole (and synced). Every
//! [`CHECKPOINT_BYTES`] written, and when the engine halts (the downloader is switched
//! off, the server stops), the partial is synced and a checkpoint (the file and
//! how many of its first bytes are kept) is saved with the job. When the download
//! starts again, a file whose target is there at its full size is counted as done and
//! not fetched; the file of the checkpoint is cut back to the checkpoint and read on
//! from there (the bytes after it may be torn by a crash and are never kept); any
//! other file starts from its first byte. The job's progress starts from what is kept.
//! A removed job (its partials) and a failed one (its partial) are deleted instead.

mod active;
mod client;
mod control;
#[cfg(test)]
mod control_tests;
pub mod layouts;
#[cfg(test)]
mod layouts_tests;
mod observe;
#[cfg(test)]
mod observe_tests;
mod open_streams;
mod outside;
mod rate;
#[cfg(test)]
mod rate_tests;
mod runtime;
mod snapshot;
mod unpack;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::future::{BoxFuture, Shared};
use futures_util::FutureExt as _;
use tokio::io::AsyncWriteExt;

use moss_usenet::nntp::Client;
use moss_usenet::nzb;
use moss_usenet::plan::{is_checkable, plan, Cause, PlanError, Progress, Rules, Source, Step};
use moss_usenet::reader::{Budget, Fault, ReaderOpts, Report};

pub use client::{
    client_for_servers, ArticleBody, ArticleError, DataFile, DownloaderConfig, Par2Segment,
    Par2Volume, Server, UsenetClient, UsenetRelease, Workload, DEFAULT_CONNECTIONS, IDLE_TIMEOUT,
};
pub use control::Pause;
pub use layouts::{LayoutHeader, LayoutStore, StoredLayout};
pub use moss_usenet::password::{split_name, Passwords};
pub use moss_usenet::reader::{DiskState, DiskStats, SAVE_CONNECTIONS};
pub use observe::{Level, Warning};
pub use open_streams::StreamSnapshot;
pub use outside::{files_in, JobEntry, JobFile};
pub use runtime::{move_legacy_jobs, Activity, Patch, UsenetRuntime, UsenetRuntimes, PATCH_LIST};
pub use snapshot::{
    ArticleCounts, CacheSnapshot, JobSnapshot, JobState, ServerConnections, ServerSnapshot,
    ServerState, UsenetSnapshot,
};
pub use unpack::{EXTRACTING_STEP, REPAIRING_STEP};

use active::{JobQueue, Place};
use client::release_from_plan;
use rate::RateMeter;
use runtime::{Flow, Settled, Signals};
use unpack::Unpacking;

use super::{
    ActiveJobs, ClientKind, ClientStatus, Connection, DownloadClient, DownloadItem, Error, Grab,
    GrabSource, ItemStatus, Verify,
};

/// The output path prefix of an on-demand Usenet job.
pub const STREAM_PREFIX: &str = "kownip-stream:usenet:";

/// How long the check waits before each new try when the providers are
/// unavailable: 30 s, 1, 2, 5, 10, 20 min. After the last wait the job fails
/// as [`DownloadItem::retryable`].
pub const PROVIDER_RETRY_DELAYS: [Duration; 6] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
    Duration::from_secs(600),
    Duration::from_secs(1200),
];

/// The step a job shows while it waits to try the providers again.
pub const WAITING_STEP: &str = "Waiting for the Usenet provider";

/// The step a job shows while it waits for a place among the `active_jobs` to be
/// checked.
pub const QUEUED_STEP: &str = "Waiting to verify";

/// The step a job shows while it waits for a place among the `active_jobs` to go on
/// with the download a restart stopped.
pub const QUEUED_DOWNLOAD_STEP: &str = "Waiting to download";

/// The import rules for `verify`: `full` checks every segment; `header`
/// checks none beyond the head and tail probes every plan makes. `passwords` are tried
/// after those in the NZB.
fn rules(verify: Verify, passwords: &Passwords) -> Rules {
    Rules {
        passwords: passwords.clone(),
        check_percent: match verify {
            Verify::Full => 100,
            Verify::Header => 0,
        },
        ..Rules::default()
    }
}

fn parsed(nzb_bytes: &[u8]) -> Result<nzb::Nzb, Error> {
    let xml = nzb::decompress(nzb_bytes).map_err(err)?;
    nzb::parse(&xml).map_err(err)
}

/// The distinct segment ids of the checkable files in an NZB (video, audio,
/// books, archives and their volumes; not PAR2, NFO or other sidecars), in
/// NZB order.
pub fn nzb_segments(nzb_bytes: &[u8]) -> Result<Vec<String>, String> {
    let xml = nzb::decompress(nzb_bytes).map_err(|e| e.to_string())?;
    let parsed = nzb::parse(&xml).map_err(|e| e.to_string())?;
    let mut seen = HashSet::new();
    Ok(parsed
        .files
        .iter()
        .filter(|f| is_checkable(f.name()))
        .flat_map(|f| f.segments.iter().map(|s| s.id.clone()))
        .filter(|id| seen.insert(id.clone()))
        .collect())
}

/// Now, in Unix ms (the clock of [`Job::retry_at`]).
fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Every this many bytes written, a download syncs its partial file and saves a
/// [`Checkpoint`].
pub const CHECKPOINT_BYTES: u64 = 64 << 20;

/// How much of the file in progress of a downloading job is on disk: its partial
/// file holds at least `offset` bytes, flushed and synced, that are the first bytes of
/// `file`. Bytes after `offset` are never trusted: a crash can leave them unsynced or
/// torn.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Checkpoint {
    /// The file's path in the job.
    file: String,
    /// The bytes kept.
    offset: u64,
    /// The articles read for them.
    articles: u64,
}

/// Where a file of a job's download starts, read from the disk when the download
/// (re)starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileStart {
    /// Its target is there at its full size: it is not fetched.
    Done,
    /// It is written from byte `offset` on (0: from the start), `articles` read for
    /// the bytes before it.
    At { offset: u64, articles: u64 },
}

/// Where a job's download goes on from: each file's [`FileStart`], and the bytes and
/// articles they hold already.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resume {
    starts: Vec<FileStart>,
    done: u64,
    articles: u64,
}

/// Why a file's download stopped before its end.
enum Stopped {
    /// The job's token fired: the job was removed, or the engine halts.
    Cancelled,
    Failed(Error),
    /// An article is gone from every provider, or corrupt: a repair may help.
    Damaged(Error),
    /// The disk is full or has an error, which is no fault of the post.
    Disk(std::io::Error),
}

/// What the check of a job says to do next.
enum Checked {
    /// Read these files out of the post's articles.
    Files(Vec<(String, Source)>),
    /// Download the post as it is, repair it and unpack it ([`unpack`]).
    Post,
    /// Nothing: the job failed, or was cancelled.
    Ended,
}

/// The file a download writes, and how far it is.
#[derive(Clone, Copy)]
struct FileWrite<'a> {
    /// Its path in the job.
    path: &'a str,
    /// The bytes in its partial file.
    written: u64,
    /// The bytes written since the last checkpoint.
    since: u64,
    /// The articles read for the bytes written.
    articles: u64,
    /// The bytes of the job's other files done before it.
    done: u64,
    /// The articles of the job's other files done before it.
    before: u64,
}

/// The target of file `path` of a job written to `dir`.
fn target_of(dir: &Path, path: &str) -> PathBuf {
    let mut target = dir.to_path_buf();
    for part in path.split('/') {
        target.push(safe(part));
    }
    target
}

/// Where the file of `target` is written until it is whole.
fn partial_of(target: &Path) -> PathBuf {
    target.with_extension("kownip-partial")
}

/// What a job is doing.
#[derive(Debug, Clone, PartialEq)]
enum State {
    Importing,
    Downloading { done: u64 },
    Completed,
    Failed(String),
}

/// One NZB.
#[derive(Clone)]
struct Job {
    name: String,
    /// The password of a `name{{password}}` job name, which `name` no longer holds.
    passwords: Passwords,
    category: String,
    on_demand: bool,
    verify: Verify,
    state: State,
    /// The PAR2 set and posted date, once the import ran.
    release: Option<UsenetRelease>,
    /// Each file: its path in the job and its planned [`Source`].
    /// None for a job that takes the post as it is (`unpack`).
    files: Vec<(String, Source)>,
    total: u64,
    dir: PathBuf,
    /// Set once the job downloads its post as it is, to repair or unpack it
    /// ([`unpack`]): what it is doing.
    unpack: Option<Unpacking>,
    /// The NZB, kept so an unfinished job can start again after a restart.
    nzb: Vec<u8>,
    /// How far the running check got, while the job is `Importing`. In
    /// memory only: a job that starts again after a restart gets a new one.
    progress: Option<Arc<Progress>>,
    /// The bytes written over the last seconds, while the job is
    /// `Downloading`: the time left comes from it. In memory only, like
    /// `progress`; cleared each time the job starts to download.
    rate: RateMeter,
    /// The encoded size of the post (the NZB's article sizes), known once
    /// the check starts; shown as the size while the job is checked.
    nzb_bytes: Option<u64>,
    /// When the job completed or failed in this process; the poller logs
    /// how long it waited from here to its import.
    finished_at: Option<Instant>,
    /// How many times the check found the providers unavailable in a row.
    retry_attempt: u32,
    /// When the check runs again after the providers were unavailable
    /// (Unix ms, so a restart keeps the wait); `None` when no retry waits.
    retry_at: Option<i64>,
    /// A failed job that failed because the providers stayed unavailable
    /// through every retry, not for a fault of the post.
    retryable: bool,
    /// A failed job that failed because the disk was full or had an error, which is no
    /// fault of the post either.
    disk_failed: bool,
    /// When the job was added (Unix ms).
    added_ms: i64,
    /// When the job completed or failed (Unix ms).
    finished_ms: Option<i64>,
    /// The job waits for a pause to end: its check does not start, or its
    /// download takes no new article.
    held: bool,
    /// Articles the download has read, over every file so far (an article read again
    /// after a restart counts again). In memory only.
    articles: u64,
    /// How much of the file in progress is kept on disk, while the job downloads.
    checkpoint: Option<Checkpoint>,
    /// Articles the download found no provider has. In memory only.
    missing: Arc<AtomicU64>,
    /// Cancels this job's background `run()` task on removal or engine halt.
    cancel: tokio_util::sync::CancellationToken,
    /// Resolves once the spawned `run()` task (if any) has exited.
    task: Option<Shared<BoxFuture<'static, ()>>>,
}

/// A job as saved in `<folder>/.jobs/<client id>/<id>.json`.
#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    name: String,
    #[serde(default, skip_serializing_if = "Passwords::is_empty")]
    passwords: Passwords,
    category: String,
    on_demand: bool,
    #[serde(default)]
    verify: Verify,
    #[serde(default)]
    release: Option<UsenetRelease>,
    /// `importing`, `downloading`, `completed` or `failed`.
    state: String,
    message: Option<String>,
    /// Each file: its path and its `Source` JSON.
    files: Vec<(String, String)>,
    total: u64,
    dir: PathBuf,
    /// The job downloads its post as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unpack: bool,
    /// The NZB, base64.
    nzb: String,
    #[serde(default)]
    retry_attempt: u32,
    #[serde(default)]
    retry_at: Option<i64>,
    #[serde(default)]
    retryable: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    disk_failed: bool,
    /// Unix ms. A job saved before they were kept has them from its file's time.
    #[serde(default)]
    added_ms: Option<i64>,
    #[serde(default)]
    finished_ms: Option<i64>,
    /// A job saved before checkpoints were kept has none: its file in progress
    /// starts again from its first byte.
    #[serde(default)]
    checkpoint: Option<Checkpoint>,
}

/// The work in flight on an engine that can write its saved jobs: adds, removes
/// and job tasks. Closing it refuses new work; [`InFlight::close_and_wait`]
/// returns once what was in flight has ended.
#[derive(Default)]
struct InFlight {
    /// Closed, and how many are in flight.
    state: Mutex<(bool, usize)>,
    idle: tokio::sync::Notify,
}

impl InFlight {
    /// Counts a new piece of work; `None` once closed.
    fn enter(self: &Arc<Self>) -> Option<Working> {
        let mut state = self.state.lock().expect("in flight");
        if state.0 {
            return None;
        }
        state.1 += 1;
        Some(Working(Arc::clone(self)))
    }

    /// Refuses new work and waits until none is in flight.
    async fn close_and_wait(&self) {
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            {
                let mut state = self.state.lock().expect("in flight");
                state.0 = true;
                if state.1 == 0 {
                    return;
                }
            }
            idle.await;
        }
    }
}

/// One piece of work counted in an [`InFlight`], until dropped.
struct Working(Arc<InFlight>);

impl Working {
    /// Work this one starts (a job task an add spawns): counted even once
    /// closed, as the close is still waiting for this one.
    fn also(&self) -> Working {
        self.0.state.lock().expect("in flight").1 += 1;
        Working(Arc::clone(&self.0))
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let idle = {
            let mut state = self.0.state.lock().expect("in flight");
            state.1 -= 1;
            state.1 == 0
        };
        if idle {
            self.0.idle.notify_waiters();
        }
    }
}

/// The jobs of one downloader, on its [`UsenetRuntime`]'s NNTP client, with the
/// reader budget every downloader shares.
pub struct UsenetEngine {
    /// The download client's id.
    id: String,
    client: Arc<Client>,
    budget: Budget,
    folder: PathBuf,
    jobs: Mutex<BTreeMap<String, Job>>,
    /// Serializes `<id>.json` writes and deletes (`disk_lock` -> `jobs`, never
    /// reverse). Holds `true` once [`UsenetEngine::retire`] deleted the saved
    /// jobs (the downloader was deleted): the engine then saves and adds nothing.
    disk_lock: Mutex<bool>,
    retry_delays: Mutex<Vec<Duration>>,
    /// The line of active jobs: at most `active_jobs` work at once.
    queue: JobQueue,
    /// The bytes a download writes between two checkpoints: [`CHECKPOINT_BYTES`].
    checkpoint_bytes: AtomicU64,
    stopped: tokio_util::sync::CancellationToken,
    /// Adds, removes and job tasks in flight; closed when the engine halts.
    in_flight: Arc<InFlight>,
    /// Tests: the next add waits here once its NZB is read ([`Self::hold_next_add`]).
    #[cfg(test)]
    add_hold: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    signals: Arc<Signals>,
    flow: Arc<Flow>,
    on_settled: Arc<RwLock<Option<Settled>>>,
}

/// What an add or a remove on a halted engine answers.
fn stopping() -> Error {
    Error::Refused("the downloader is stopping".into())
}

pub(super) fn err(e: impl std::fmt::Display) -> Error {
    Error::Refused(format!("usenet engine: {e}"))
}

/// The message of a job that failed for `error` of the disk its files are on.
fn disk_error(error: &std::io::Error) -> String {
    format!("the disk of the downloader: {error}")
}

/// A file name safe as one path part.
pub fn safe(part: &str) -> String {
    let clean: String = part
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':') {
                '_'
            } else {
                c
            }
        })
        .collect();
    match clean.trim() {
        "" | "." | ".." => "_".into(),
        s => s.into(),
    }
}

impl Drop for UsenetEngine {
    fn drop(&mut self) {
        self.stopped.cancel();
    }
}

impl UsenetEngine {
    fn start_on(
        config: &DownloaderConfig,
        folder: PathBuf,
        client: Arc<Client>,
        budget: Budget,
        signals: Arc<Signals>,
        flow: Arc<Flow>,
        on_settled: Arc<RwLock<Option<Settled>>>,
    ) -> Arc<UsenetEngine> {
        let engine = Arc::new(UsenetEngine {
            id: config.id.clone(),
            client,
            budget,
            folder,
            jobs: Mutex::new(BTreeMap::new()),
            disk_lock: Mutex::new(false),
            retry_delays: Mutex::new(PROVIDER_RETRY_DELAYS.to_vec()),
            queue: JobQueue::new(config.active_jobs),
            checkpoint_bytes: AtomicU64::new(CHECKPOINT_BYTES),
            stopped: tokio_util::sync::CancellationToken::new(),
            in_flight: Arc::default(),
            #[cfg(test)]
            add_hold: Mutex::new(None),
            signals,
            flow,
            on_settled,
        });
        engine.resume();
        engine
    }

    pub(super) fn halt(&self) {
        self.stopped.cancel();
    }

    /// Halts the engine and waits until every add, remove and job task in flight
    /// has ended; from then on it takes no new add or remove, so nothing writes
    /// the engine's saved jobs any more (see [`UsenetRuntimes::stop`]).
    pub(super) async fn halt_and_wait(&self) {
        self.stopped.cancel();
        self.in_flight.close_and_wait().await;
    }

    /// Tests: holds the next [`Self::add`] once it has read its NZB, before it
    /// saves the job. Answers when it got there, and the sender that lets it go on.
    #[cfg(test)]
    pub(super) fn hold_next_add(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (arrived, got_there) = std::sync::mpsc::channel();
        let (go_on, release) = std::sync::mpsc::channel();
        *self.add_hold.lock().expect("add hold") = Some((arrived, release));
        (got_there, go_on)
    }

    /// Tests: whether a halt is waiting for work in flight.
    #[cfg(test)]
    pub(super) fn halt_waits(&self) -> bool {
        let state = self.in_flight.state.lock().expect("in flight");
        state.0 && state.1 > 0
    }

    /// The download client's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Sets the waits between tries when the providers are unavailable (tests).
    pub fn set_retry_delays(&self, delays: Vec<Duration>) {
        *self.retry_delays.lock().expect("retry delays") = delays;
    }

    /// How many jobs are active at once from now on: active ones go on, the next ones
    /// start up to the new limit.
    pub(super) fn set_active_jobs(&self, active_jobs: ActiveJobs) {
        self.queue.set_limit(active_jobs);
    }

    /// A signal that moves whenever a job's state or its place in the line changes:
    /// wait on it, then read [`UsenetEngine::items`].
    pub fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.queue.subscribe()
    }

    /// Tests: the bytes a download writes between two checkpoints.
    #[cfg(test)]
    pub(super) fn set_checkpoint_bytes(&self, bytes: u64) {
        self.checkpoint_bytes.store(bytes, Ordering::Relaxed);
    }

    fn retry_wait(&self, id: &str) -> Option<Duration> {
        let jobs = self.jobs.lock().expect("jobs");
        let job = jobs.get(id)?;
        let left = job.retry_at.map_or(0, |at| at - unix_ms()).max(0);
        Some(Duration::from_millis(left.unsigned_abs()))
    }

    fn schedule_retry(&self, id: &str) -> bool {
        let delays = self.retry_delays.lock().expect("retry delays").clone();
        {
            let mut jobs = self.jobs.lock().expect("jobs");
            let Some(job) = jobs.get_mut(id) else {
                return false;
            };
            let Some(delay) = delays.get(job.retry_attempt as usize) else {
                return false;
            };
            job.retry_attempt += 1;
            job.retry_at =
                Some(unix_ms() + i64::try_from(delay.as_millis()).unwrap_or(i64::MAX / 2));
            job.progress = None;
        }
        self.save(id);
        self.queue.changed();
        true
    }

    /// Takes an NZB and returns the job id. The import and, in download
    /// mode, the download run in the background. The password of a `name{{password}}`
    /// name is tried on the post's archives; the job's name does not hold it.
    pub fn add(
        self: &Arc<Self>,
        nzb_bytes: &[u8],
        name: &str,
        category: &str,
        on_demand: bool,
        verify: Verify,
    ) -> Result<String, Error> {
        let (name, password) = split_name(name);
        let mut passwords = Passwords::default();
        passwords.push(password.as_deref().unwrap_or_default());
        self.add_with(nzb_bytes, &name, passwords, category, on_demand, verify)
    }

    /// [`add`](Self::add) for a `name` that holds no password, with the `passwords` to
    /// try after those in the NZB.
    pub fn add_with(
        self: &Arc<Self>,
        nzb_bytes: &[u8],
        name: &str,
        passwords: Passwords,
        category: &str,
        on_demand: bool,
        verify: Verify,
    ) -> Result<String, Error> {
        let work = self.in_flight.enter().ok_or_else(stopping)?;
        parsed(nzb_bytes)?;
        #[cfg(test)]
        if let Some((arrived, release)) = self.add_hold.lock().expect("add hold").take() {
            let _ = arrived.send(());
            let _ = release.recv();
        }
        let id = moss_platform::random::uuid_v4();
        let dir = self.folder.join(safe(category)).join(safe(name));
        // The insert and the first save are one step under `disk_lock`, so a
        // rekey moves the job with its saved file, or the add is refused.
        let disk = self.disk_lock.lock().expect("disk lock");
        if *disk {
            return Err(Error::Refused("the downloader was deleted".into()));
        }
        let mut jobs = self.jobs.lock().expect("jobs");
        // The time added is also the order of the line of active jobs, so two jobs
        // added in one millisecond still get different ones.
        let last = jobs.values().map(|j| j.added_ms).max().unwrap_or(0);
        jobs.insert(
            id.clone(),
            Job {
                name: name.to_string(),
                passwords,
                category: category.to_string(),
                on_demand,
                verify,
                state: State::Importing,
                release: None,
                files: Vec::new(),
                total: 0,
                dir,
                unpack: None,
                nzb: nzb_bytes.to_vec(),
                progress: None,
                rate: RateMeter::default(),
                nzb_bytes: None,
                finished_at: None,
                retry_attempt: 0,
                retry_at: None,
                retryable: false,
                disk_failed: false,
                added_ms: unix_ms().max(last + 1),
                finished_ms: None,
                held: false,
                articles: 0,
                checkpoint: None,
                missing: Arc::default(),
                cancel: self.stopped.child_token(),
                task: None,
            },
        );
        drop(jobs);
        self.write(&id);
        drop(disk);
        self.spawn_run(&id, work.also());
        Ok(id)
    }

    /// Runs job `id` in a task of its own, counted in flight by `work`. The job takes its
    /// place in the line here, not in the task, so jobs started together keep their
    /// order; one that waits to try the providers again joins when that wait is over.
    fn spawn_run(self: &Arc<Self>, id: &str, work: Working) {
        let mut jobs = self.jobs.lock().expect("jobs");
        let Some(job) = jobs.get_mut(id) else {
            return;
        };
        let cancel = job.cancel.clone();
        let engine = Arc::clone(self);
        let job_id = id.to_string();
        let place = job
            .retry_at
            .is_none_or(|at| at <= unix_ms())
            .then(|| self.queue.join(id));
        let handle = tokio::spawn(async move {
            engine.run(job_id, cancel, place).await;
            drop(work);
        });
        job.task = Some(
            async move {
                let _ = handle.await;
            }
            .boxed()
            .shared(),
        );
    }

    /// Checks job `job_id`, then downloads it. The job is active (it holds `place`) from
    /// the start of its check to its end, but not while it waits to try the providers
    /// again.
    async fn run(
        self: Arc<Self>,
        job_id: String,
        cancel: tokio_util::sync::CancellationToken,
        mut place: Option<Place>,
    ) {
        let engine = self;
        let Some(job) = engine.jobs.lock().expect("jobs").get(&job_id).cloned() else {
            return;
        };
        let checked = if job.unpack.is_some() {
            Checked::Post
        } else if job.files.is_empty() {
            let checked = engine.check(&job_id, &job, &cancel, &mut place).await;
            checked.unwrap_or(Checked::Ended)
        } else if engine.take_turn(&job_id, &mut place, &cancel).await {
            Checked::Files(job.files.clone())
        } else {
            Checked::Ended
        };
        let files = match checked {
            Checked::Files(files) => files,
            Checked::Post => {
                engine.post(&job_id, &job, &cancel, &mut place).await;
                return;
            }
            Checked::Ended => return,
        };
        if cancel.is_cancelled() {
            return;
        }
        if job.on_demand {
            engine.set(&job_id, State::Completed);
            return;
        }
        // A job that was downloading before a restart goes on with what it kept. Its
        // progress starts there, and the rate counts only what is written from now on.
        let resuming = matches!(job.state, State::Downloading { .. });
        let resume = engine
            .resume_point(&job.dir, &files, job.checkpoint.as_ref(), resuming)
            .await;
        engine.set(&job_id, State::Downloading { done: resume.done });
        engine.advance(&job_id, resume.done, resume.articles, Instant::now());
        match engine.download(&job_id, &files, resume, &cancel).await {
            Ok(()) => engine.set(&job_id, State::Completed),
            Err(_) if cancel.is_cancelled() => {}
            Err(Stopped::Cancelled) => {}
            Err(Stopped::Damaged(e)) => match parsed(&job.nzb) {
                Ok(nzb) if Self::can_repair(&nzb) => {
                    tracing::info!(job = %job.name, reason = %e,
                        "usenet engine: articles are missing; the post is repaired");
                    engine.take_the_post(&job_id, &nzb);
                    engine
                        .download_post(&job_id, &job, &nzb, &cancel, &mut place)
                        .await;
                }
                _ => engine.set(&job_id, State::Failed(e.to_string())),
            },
            Err(Stopped::Disk(e)) => {
                engine.blame_disk(&job_id);
                engine.set(&job_id, State::Failed(disk_error(&e)));
            }
            Err(Stopped::Failed(e)) => engine.set(&job_id, State::Failed(e.to_string())),
        }
    }

    /// The job is about to fail because the disk is full or has an error.
    fn blame_disk(&self, id: &str) {
        if let Some(job) = self.jobs.lock().expect("jobs").get_mut(id) {
            job.disk_failed = true;
        }
    }

    /// [`Self::download_post`] of a job that was sent that way before.
    async fn post(
        &self,
        job_id: &str,
        job: &Job,
        cancel: &tokio_util::sync::CancellationToken,
        place: &mut Option<Place>,
    ) {
        match parsed(&job.nzb) {
            Ok(nzb) => self.download_post(job_id, job, &nzb, cancel, place).await,
            Err(e) => self.set(job_id, State::Failed(e.to_string())),
        }
    }

    /// The job failed because the providers stayed unavailable (`error`) through every
    /// retry: that is no fault of its post. Returns the message.
    fn out_of_tries(&self, job_id: &str, error: &str) -> String {
        let mut jobs = self.jobs.lock().expect("jobs");
        let tries = jobs.get_mut(job_id).map_or(0, |job| {
            job.retryable = true;
            job.retry_at = None;
            job.retry_attempt
        });
        format!(
            "the Usenet providers stayed unavailable after {} tries: {error}",
            tries + 1
        )
    }

    /// Waits until the job may be active, joining the line when it has no `place` in it.
    /// `false` when `cancel` fired first.
    async fn take_turn(
        &self,
        id: &str,
        place: &mut Option<Place>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> bool {
        let place = place.get_or_insert_with(|| self.queue.join(id));
        cancel.run_until_cancelled(place.start()).await.is_some()
    }

    /// Plans the job's NZB, trying again while the providers are unavailable, and keeps
    /// its files. `None` when `cancel` fired.
    async fn check(
        &self,
        job_id: &str,
        job: &Job,
        cancel: &tokio_util::sync::CancellationToken,
        place: &mut Option<Place>,
    ) -> Option<Checked> {
        let parsed = match parsed(&job.nzb) {
            Ok(p) => p,
            Err(e) => {
                self.set(job_id, State::Failed(e.to_string()));
                return Some(Checked::Ended);
            }
        };
        let nzb_bytes: u64 = parsed
            .files
            .iter()
            .flat_map(|f| f.segments.iter())
            .map(|s| u64::from(s.bytes))
            .sum();
        if let Some(j) = self.jobs.lock().expect("jobs").get_mut(job_id) {
            j.nzb_bytes = (nzb_bytes > 0).then_some(nzb_bytes);
        }
        let (result, steps, started, checked) = loop {
            let wait = self.retry_wait(job_id)?;
            if !wait.is_zero() {
                *place = None;
                cancel.run_until_cancelled(tokio::time::sleep(wait)).await?;
            }
            if !self.take_turn(job_id, place, cancel).await
                || !self.jobs.lock().expect("jobs").contains_key(job_id)
                || !self.clear_to_go(job_id, cancel).await
            {
                return None;
            }
            let progress = Arc::new(Progress::new());
            if let Some(j) = self.jobs.lock().expect("jobs").get_mut(job_id) {
                j.progress = Some(Arc::clone(&progress));
                j.retry_at = None;
            }
            let started = Instant::now();
            let result = cancel
                .run_until_cancelled(plan(
                    &self.client,
                    &parsed,
                    &job.name,
                    &rules(job.verify, &job.passwords),
                    &progress,
                ))
                .await?;
            let checked = Instant::now();
            let steps = progress.step_times(checked);
            if let Err(PlanError::Unavailable(e)) = &result {
                let attempt = self
                    .jobs
                    .lock()
                    .expect("jobs")
                    .get(job_id)
                    .map_or(0, |j| j.retry_attempt);
                if self.schedule_retry(job_id) {
                    tracing::info!(job = %job.name, attempt = attempt + 1, reason = %e,
                        "usenet engine: the providers are unavailable; the check waits");
                    continue;
                }
                tracing::info!(job = %job.name, steps = %steps, tries = attempt + 1,
                    outcome = "providers unavailable", reason = %e,
                    "usenet engine: check finished");
                let message = self.out_of_tries(job_id, e);
                self.set(job_id, State::Failed(message));
                return Some(Checked::Ended);
            }
            break (result, steps, started, checked);
        };
        let check_ms = checked.duration_since(started).as_millis() as u64;
        let import_plan = match result {
            Ok(p) => p,
            Err(e) => {
                tracing::info!(job = %job.name, steps = %steps, total_ms = check_ms,
                    outcome = "failed", reason = %e, "usenet engine: check finished");
                // A download to disk can still repair a damaged post and unpack a
                // compressed one.
                let helps = match e.cause() {
                    Some(Cause::Compressed) => true,
                    Some(Cause::Damaged) => Self::can_repair(&parsed),
                    _ => false,
                };
                if helps && !job.on_demand {
                    self.take_the_post(job_id, &parsed);
                    return Some(Checked::Post);
                }
                // The job's message is the reason alone: the queue, the history and
                // the blocklist show it. The log above names the file.
                let message = match e {
                    PlanError::Refused(refusal) => refusal.reason,
                    PlanError::Unavailable(e) => e,
                };
                self.set(job_id, State::Failed(message));
                return Some(Checked::Ended);
            }
        };
        let files: Vec<(String, Source)> = import_plan
            .files
            .into_iter()
            .map(|f| (f.path, f.source))
            .collect();
        let total = files.iter().map(|(_, s)| s.len()).sum();
        let release = release_from_plan(import_plan.release, import_plan.passwords);
        tracing::info!(
            job = %job.name,
            steps = %steps,
            check_ms,
            total_ms = check_ms,
            files = files.len(),
            outcome = "ok",
            "usenet engine: check finished"
        );
        if let Some(j) = self.jobs.lock().expect("jobs").get_mut(job_id) {
            j.files = files.clone();
            j.total = total;
            j.release = Some(release);
            j.retry_attempt = 0;
            j.retry_at = None;
        }
        self.save(job_id);
        Some(Checked::Files(files))
    }

    fn jobs_dir(&self) -> PathBuf {
        self.folder.join(".jobs").join(safe(&self.id))
    }

    fn save(&self, id: &str) {
        let disk = self.disk_lock.lock().expect("disk lock");
        if *disk {
            return;
        }
        self.write(id);
        drop(disk);
    }

    /// Writes `<id>.json`. The caller holds `disk_lock`.
    fn write(&self, id: &str) {
        let saved = {
            let jobs = self.jobs.lock().expect("jobs");
            let Some(j) = jobs.get(id) else { return };
            let (state, message) = match &j.state {
                State::Importing => ("importing", None),
                State::Downloading { .. } => ("downloading", None),
                State::Completed => ("completed", None),
                State::Failed(m) => ("failed", Some(m.clone())),
            };
            let files = j
                .files
                .iter()
                .filter_map(|(path, source)| {
                    let json = source.to_json().ok()?;
                    Some((path.clone(), json))
                })
                .collect();
            Saved {
                name: j.name.clone(),
                passwords: j.passwords.clone(),
                category: j.category.clone(),
                on_demand: j.on_demand,
                verify: j.verify,
                release: j.release.clone(),
                state: state.into(),
                message,
                files,
                total: j.total,
                dir: j.dir.clone(),
                unpack: j.unpack.is_some(),
                nzb: base64::engine::general_purpose::STANDARD.encode(&j.nzb),
                retry_attempt: j.retry_attempt,
                retry_at: j.retry_at,
                retryable: j.retryable,
                disk_failed: j.disk_failed,
                added_ms: Some(j.added_ms),
                finished_ms: j.finished_ms,
                checkpoint: j.checkpoint.clone(),
            }
        };
        let dir = self.jobs_dir();
        let write = std::fs::create_dir_all(&dir).and_then(|()| {
            let path = dir.join(format!("{id}.json"));
            let tmp = dir.join(format!("{id}.json.tmp"));
            std::fs::write(&tmp, serde_json::to_vec(&saved).expect("a job is JSON"))?;
            std::fs::rename(&tmp, &path)
        });
        if let Err(e) = write {
            tracing::warn!(job = id, error = %e, "usenet engine: cannot save the job");
        }
    }

    /// Retires the engine of a deleted downloader: from now on it saves and
    /// adds nothing, and its saved jobs are deleted. Call after
    /// [`UsenetEngine::halt_and_wait`].
    pub(super) fn retire(&self) {
        let mut retired = self.disk_lock.lock().expect("disk lock");
        *retired = true;
        if let Err(e) = std::fs::remove_dir_all(self.jobs_dir()) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(error = %e, "usenet engine: the saved jobs of a deleted downloader could not be deleted");
            }
        }
        // The halt kept the partial files of the downloads in progress for a next
        // start; there is none.
        for job in self.jobs.lock().expect("jobs").values() {
            if matches!(job.state, State::Downloading { .. }) {
                remove_partials(job);
            }
        }
    }

    /// Loads the saved jobs and starts the unfinished ones.
    fn resume(self: &Arc<Self>) {
        let Ok(entries) = std::fs::read_dir(self.jobs_dir()) else {
            return;
        };
        let mut unfinished: Vec<(i64, String)> = Vec::new();
        let mut work: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = path.extension().and_then(|e| e.to_str());
            if kind == Some("work") {
                work.push(path);
                continue;
            }
            if kind != Some("json") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if self.jobs.lock().expect("jobs").contains_key(&id) {
                continue;
            }
            let Ok(saved) = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice::<Saved>(&b).map_err(|e| e.to_string()))
            else {
                continue;
            };
            let b64 = base64::engine::general_purpose::STANDARD;
            let files: Vec<(String, Source)> = saved
                .files
                .iter()
                .filter_map(|(p, json)| Some((p.clone(), Source::from_json(json).ok()?)))
                .collect();
            let saved_at = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
            let state = match saved.state.as_str() {
                "completed" => State::Completed,
                "failed" => State::Failed(saved.message.clone().unwrap_or_default()),
                "downloading" => State::Downloading { done: 0 },
                _ => State::Importing,
            };
            let settled = matches!(state, State::Completed | State::Failed(_));
            let added_ms = saved.added_ms.unwrap_or(saved_at);
            if !settled {
                unfinished.push((added_ms, id.clone()));
            }
            self.jobs.lock().expect("jobs").insert(
                id,
                Job {
                    name: saved.name,
                    passwords: saved.passwords,
                    category: saved.category,
                    on_demand: saved.on_demand,
                    verify: saved.verify,
                    release: saved.release,
                    state,
                    files,
                    total: saved.total,
                    dir: saved.dir,
                    unpack: saved.unpack.then_some(Unpacking::Fetching),
                    nzb: b64.decode(&saved.nzb).unwrap_or_default(),
                    progress: None,
                    rate: RateMeter::default(),
                    nzb_bytes: None,
                    finished_at: None,
                    retry_attempt: saved.retry_attempt,
                    retry_at: saved.retry_at,
                    retryable: saved.retryable,
                    disk_failed: saved.disk_failed,
                    added_ms,
                    finished_ms: saved.finished_ms.or(settled.then_some(saved_at)),
                    held: false,
                    articles: 0,
                    checkpoint: saved.checkpoint,
                    missing: Arc::default(),
                    cancel: self.stopped.child_token(),
                    task: None,
                },
            );
        }
        // A stop can leave the work folder of a job that is over, or removed.
        for path in work {
            let id = path.file_stem().and_then(|s| s.to_str());
            if !unfinished.iter().any(|(_, job)| Some(job.as_str()) == id) {
                if let Err(e) = unpack::remove_folder(&path) {
                    tracing::warn!(error = %e, "usenet engine: an old work folder could not be deleted");
                }
            }
        }
        // Back in the line in the order they were added.
        unfinished.sort();
        for (_, id) in unfinished {
            let Some(work) = self.in_flight.enter() else {
                return;
            };
            self.spawn_run(&id, work);
        }
    }

    fn set(&self, id: &str, state: State) {
        self.set_at(id, state, Instant::now());
    }

    /// [`set`](Self::set) at `now`.
    fn set_at(&self, id: &str, state: State, now: Instant) {
        let (changed, settled_now, failure) = {
            let mut jobs = self.jobs.lock().expect("jobs");
            let Some(job) = jobs.get_mut(id) else { return };
            let changed = std::mem::discriminant(&job.state) != std::mem::discriminant(&state);
            let settled_now = changed && matches!(state, State::Completed | State::Failed(_));
            if changed && !matches!(state, State::Importing) {
                job.progress = None;
            }
            // The download (re)starts: also a resumed job, which is already
            // `Downloading` when it starts again. Its progress goes through
            // `advance`.
            if changed || matches!(state, State::Downloading { .. }) {
                job.rate.reset();
                if let State::Downloading { done } = state {
                    job.rate.record(now, done);
                }
            }
            if settled_now {
                job.finished_at = Some(now);
                job.finished_ms = Some(unix_ms());
            }
            let failure = match (&state, settled_now) {
                (State::Failed(message), true) => Some(format!("{}: {message}", job.name)),
                _ => None,
            };
            job.state = state;
            (changed, settled_now, failure)
        };
        if let Some(text) = failure {
            self.flow
                .collector
                .warn(observe::Level::Error, None, Some(id), &text);
        }
        if changed {
            self.save(id);
            self.queue.changed();
        }
        if settled_now {
            if let Some(hook) = self.on_settled.read().expect("settled hook").clone() {
                hook();
            }
        }
    }

    /// Records that a downloading job has written `done` bytes by `at`: its
    /// state and its rate change under one lock. A job that is no longer
    /// `Downloading` (removed, or failed by another path) is left as it is.
    fn advance(&self, id: &str, done: u64, articles: u64, at: Instant) {
        let mut jobs = self.jobs.lock().expect("jobs");
        let Some(job) = jobs.get_mut(id) else { return };
        if let State::Downloading { done: now_done } = &mut job.state {
            *now_done = done;
            job.articles = articles;
            job.rate.record(at, done);
        }
    }

    /// Marks the job as waiting for a pause, or not.
    fn set_held(&self, id: &str, held: bool) {
        if let Some(job) = self.jobs.lock().expect("jobs").get_mut(id) {
            job.held = held;
        }
    }

    /// Returns `true` once downloads may go on: at once when they are not paused,
    /// else when the pause ends. `false` when `cancel` fired first. The job reports
    /// itself waiting meanwhile.
    async fn clear_to_go(&self, id: &str, cancel: &tokio_util::sync::CancellationToken) -> bool {
        if !self.flow.gate.is_paused() {
            return true;
        }
        self.set_held(id, true);
        let open = cancel
            .run_until_cancelled(self.flow.gate.wait_open())
            .await
            .is_some();
        self.set_held(id, false);
        open
    }

    /// Where the download of `files` (written to `dir`) starts. When `resuming` (the
    /// job was downloading before), a file whose target is there at its full size is
    /// done, and one there at another size is deleted to be fetched again; the file of
    /// `checkpoint` goes on from it when its partial holds at least that much. Every
    /// other file starts from its first byte.
    async fn resume_point(
        &self,
        dir: &Path,
        files: &[(String, Source)],
        checkpoint: Option<&Checkpoint>,
        resuming: bool,
    ) -> Resume {
        let mut resume = Resume {
            starts: Vec::with_capacity(files.len()),
            done: 0,
            articles: 0,
        };
        for (path, source) in files {
            let target = target_of(dir, path);
            if resuming {
                match tokio::fs::metadata(&target).await {
                    Ok(meta) if meta.is_file() && meta.len() == source.len() => {
                        resume.starts.push(FileStart::Done);
                        resume.done += source.len();
                        resume.articles += source.segments().count() as u64;
                        continue;
                    }
                    Ok(_) => {
                        if let Err(e) = tokio::fs::remove_file(&target).await {
                            tracing::warn!(error = %e, "usenet engine: a downloaded file of the wrong size could not be deleted");
                        }
                    }
                    Err(_) => {}
                }
            }
            let kept = match checkpoint {
                Some(c) if c.file == *path && c.offset <= source.len() => {
                    tokio::fs::metadata(partial_of(&target))
                        .await
                        .is_ok_and(|meta| meta.is_file() && meta.len() >= c.offset)
                        .then_some((c.offset, c.articles))
                }
                _ => None,
            };
            let (offset, articles) = kept.unwrap_or((0, 0));
            resume.starts.push(FileStart::At { offset, articles });
            resume.done += offset;
            resume.articles += articles;
        }
        resume
    }

    /// Downloads `files` from `resume` on. A cancel (a remove, or the engine halts)
    /// keeps the file in progress to a checkpoint; a failure deletes its partial.
    async fn download(
        &self,
        id: &str,
        files: &[(String, Source)],
        resume: Resume,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(), Stopped> {
        let (dir, missing) = self
            .jobs
            .lock()
            .expect("jobs")
            .get(id)
            .map(|j| (j.dir.clone(), Arc::clone(&j.missing)))
            .ok_or(Stopped::Cancelled)?;
        // A strict read reports only the segment it fails on.
        let damaged = Arc::new(AtomicBool::new(false));
        let faulted = Arc::clone(&damaged);
        let report: Report = Arc::new(move |_, fault| {
            faulted.store(true, Ordering::Relaxed);
            if fault == Fault::Missing {
                missing.fetch_add(1, Ordering::Relaxed);
            }
        });
        // The bytes and articles of every file done, and of what is kept of the one
        // in progress.
        let mut done = resume.done;
        let mut articles = resume.articles;
        for ((path, source), start) in files.iter().zip(resume.starts) {
            let FileStart::At {
                offset,
                articles: kept_articles,
            } = start
            else {
                continue;
            };
            if cancel.is_cancelled() {
                return Err(Stopped::Cancelled);
            }
            let target = target_of(&dir, path);
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(Stopped::Disk)?;
            }
            if cancel.is_cancelled() {
                return Err(Stopped::Cancelled);
            }
            let tmp = partial_of(&target);
            let mut file = FileWrite {
                path,
                written: offset,
                since: 0,
                articles: kept_articles,
                done: done - offset,
                before: articles - kept_articles,
            };
            let result = match self.open_partial(source, &tmp, offset, &report).await {
                Ok((reader, mut out)) => {
                    let mut written = self.copy(id, reader, &mut out, &mut file, cancel).await;
                    if written.is_ok() {
                        written = self.finish_file(&mut out, &tmp, &target, cancel).await;
                    }
                    // A halt also closes the connections: a read that fails as it
                    // stops is the stop, not a fault of the post.
                    if written.is_err() && cancel.is_cancelled() {
                        written = Err(Stopped::Cancelled);
                    }
                    if let Err(Stopped::Cancelled) = written {
                        self.keep(id, &mut out, &file).await;
                    }
                    written
                }
                Err(e) => Err(e),
            };
            match result {
                Ok(()) => {
                    done = file.done + file.written;
                    articles = file.before + file.articles;
                    if let Some(job) = self.jobs.lock().expect("jobs").get_mut(id) {
                        job.checkpoint = None;
                    }
                }
                // The job was removed (`remove` deletes the partial once this task
                // ended) or the engine halts (the partial and its checkpoint stay for
                // the next start).
                Err(Stopped::Cancelled) => return Err(Stopped::Cancelled),
                Err(stopped) => {
                    if let Some(job) = self.jobs.lock().expect("jobs").get_mut(id) {
                        job.checkpoint = None;
                    }
                    if let Err(remove) = tokio::fs::remove_file(&tmp).await {
                        if remove.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(error = %remove, "usenet engine: the partial file of a failed download could not be deleted");
                        }
                    }
                    return Err(match stopped {
                        Stopped::Failed(e) if damaged.load(Ordering::Relaxed) => {
                            Stopped::Damaged(e)
                        }
                        stopped => stopped,
                    });
                }
            }
        }
        Ok(())
    }

    /// Opens the reader of `source` at `offset`, and its partial file `tmp` cut to
    /// `offset` and written from there.
    async fn open_partial(
        &self,
        source: &Source,
        tmp: &Path,
        offset: u64,
        report: &Report,
    ) -> Result<(moss_usenet::plan::SourceReader, tokio::fs::File), Stopped> {
        use tokio::io::AsyncSeekExt as _;
        let mut reader = source
            .open(
                Arc::clone(&self.client),
                ReaderOpts::download(),
                self.budget.clone(),
            )
            .map_err(|e| Stopped::Failed(err(e)))?
            .with_report(Arc::clone(report));
        let mut out = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(tmp)
            .await
            .map_err(Stopped::Disk)?;
        out.set_len(offset).await.map_err(Stopped::Disk)?;
        if offset > 0 {
            out.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(Stopped::Disk)?;
            reader
                .seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| Stopped::Failed(err(e)))?;
        }
        Ok((reader, out))
    }

    /// Reads `reader` to its end into `out`, a checkpoint every [`CHECKPOINT_BYTES`]
    /// (`checkpoint_bytes`).
    async fn copy(
        &self,
        id: &str,
        mut reader: moss_usenet::plan::SourceReader,
        out: &mut tokio::fs::File,
        file: &mut FileWrite<'_>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(), Stopped> {
        let mut activity = Some(Activity::download(&self.signals));
        let mut buf = vec![0u8; 1024 * 1024];
        let read_before = file.articles;
        loop {
            // Between two reads the download holds no request slot and no
            // connection: a pause or the speed limit waits here. A paused
            // download also lets go of its read-ahead and of its activity, so
            // playback and the background checks have the room.
            if self.flow.gate.is_paused() {
                reader.release_ahead();
                drop(activity.take());
                if !self.clear_to_go(id, cancel).await {
                    return Err(Stopped::Cancelled);
                }
                activity = Some(Activity::download(&self.signals));
            }
            let Some(read) = cancel
                .run_until_cancelled(tokio::io::AsyncReadExt::read(&mut reader, &mut buf))
                .await
            else {
                return Err(Stopped::Cancelled);
            };
            let n = read.map_err(|e| Stopped::Failed(err(e)))?;
            if n == 0 {
                break;
            }
            if cancel.is_cancelled() {
                return Err(Stopped::Cancelled);
            }
            if cancel
                .run_until_cancelled(self.flow.limiter.charge(n as u64))
                .await
                .is_none()
            {
                return Err(Stopped::Cancelled);
            }
            out.write_all(&buf[..n]).await.map_err(Stopped::Disk)?;
            file.written += n as u64;
            file.since += n as u64;
            file.articles = read_before + reader.segments_read();
            self.advance(
                id,
                file.done + file.written,
                file.before + file.articles,
                Instant::now(),
            );
            if file.since >= self.checkpoint_bytes.load(Ordering::Relaxed) {
                let kept = self.checkpoint(id, out, file).await;
                kept.map_err(Stopped::Disk)?;
            }
        }
        drop(activity);
        if cancel.is_cancelled() {
            return Err(Stopped::Cancelled);
        }
        Ok(())
    }

    /// Syncs `out` and saves the checkpoint of `file`.
    async fn checkpoint(
        &self,
        id: &str,
        out: &mut tokio::fs::File,
        file: &mut FileWrite<'_>,
    ) -> std::io::Result<()> {
        out.flush().await?;
        out.sync_data().await?;
        file.since = 0;
        if let Some(job) = self.jobs.lock().expect("jobs").get_mut(id) {
            job.checkpoint = Some(Checkpoint {
                file: file.path.to_string(),
                offset: file.written,
                articles: file.articles,
            });
        }
        // Nothing is written for a removed job (`write` finds it gone).
        self.save(id);
        Ok(())
    }

    /// The download of `file` stopped for a cancel: what it wrote is kept to a
    /// checkpoint. When that fails, the last checkpoint saved stays: the bytes before
    /// it were not written again.
    async fn keep(&self, id: &str, out: &mut tokio::fs::File, file: &FileWrite<'_>) {
        let mut file = *file;
        if let Err(e) = self.checkpoint(id, out, &mut file).await {
            tracing::warn!(error = %e, "usenet engine: the partial file of a stopped download could not be kept to its end");
        }
    }

    /// The file was read whole: synced, then renamed to its target.
    async fn finish_file(
        &self,
        out: &mut tokio::fs::File,
        tmp: &Path,
        target: &Path,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(), Stopped> {
        out.flush().await.map_err(Stopped::Disk)?;
        // A restart counts a target at its full size as done: its bytes are on disk
        // before it has its name.
        out.sync_data().await.map_err(Stopped::Disk)?;
        if cancel.is_cancelled() {
            return Err(Stopped::Cancelled);
        }
        tokio::fs::rename(tmp, target).await.map_err(Stopped::Disk)
    }

    /// The jobs of `category`, as client items.
    pub fn items(&self, category: &str) -> Vec<DownloadItem> {
        self.items_at(category, Instant::now())
    }

    /// [`items`](Self::items), with the time left measured at `now`.
    fn items_at(&self, category: &str, now: Instant) -> Vec<DownloadItem> {
        let jobs = self.jobs.lock().expect("jobs");
        jobs.iter()
            .filter(|(_, j)| j.category == category)
            .map(|(id, j)| item_of(id, j, self.queue.is_waiting(id), now))
            .collect()
    }

    /// The files of an on-demand job: path and post list.
    pub fn files(&self, id: &str) -> Option<Vec<(String, StoredLayout)>> {
        let jobs = self.jobs.lock().expect("jobs");
        let job = jobs.get(id)?;
        Some(
            job.files
                .iter()
                .map(|(path, source)| (path.clone(), StoredLayout::of(source.clone())))
                .collect(),
        )
    }

    /// The PAR2 set and posted date of job `id`, once its import ran.
    pub fn release(&self, id: &str) -> Option<UsenetRelease> {
        self.jobs.lock().expect("jobs").get(id)?.release.clone()
    }

    /// The article check job `id` was imported with.
    pub fn verify(&self, id: &str) -> Option<Verify> {
        Some(self.jobs.lock().expect("jobs").get(id)?.verify)
    }

    /// Counts one more open stream or running download on its downloader while held.
    pub fn activity(&self) -> Activity {
        Activity::start(&self.signals)
    }

    /// Whether a stream is open or a download runs on its downloader.
    pub fn busy(&self) -> bool {
        self.signals.is_open()
    }

    /// Forgets a job, cancels any active work, and deletes its folder when `delete_files`.
    pub async fn remove(&self, id: &str, delete_files: bool) -> Result<(), Error> {
        let _work = self.in_flight.enter().ok_or_else(stopping)?;
        let job = self.jobs.lock().expect("jobs").remove(id);
        if let Some(job) = &job {
            job.cancel.cancel();
            if let Some(task) = job.task.clone() {
                task.await;
            }
        }
        {
            let _disk = self.disk_lock.lock().expect("disk lock");
            let dir = self.jobs_dir();
            let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
            let _ = std::fs::remove_file(dir.join(format!("{id}.json.tmp")));
        }
        // Its task has ended: a download it stopped kept its partial file, which goes
        // with the job (a halt keeps it, a remove does not).
        if let Some(job) = &job {
            remove_partials(job);
            self.remove_work(id);
        }
        if let (Some(job), true) = (job, delete_files) {
            if !job.on_demand && job.dir.starts_with(&self.folder) {
                let _ = tokio::fs::remove_dir_all(&job.dir).await;
            }
        }
        Ok(())
    }

    /// Where the engine writes.
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

/// Deletes the partial files of download-mode `job` (those of every file: only the
/// one in progress has one).
fn remove_partials(job: &Job) {
    if job.on_demand {
        return;
    }
    for (path, _) in &job.files {
        let partial = partial_of(&target_of(&job.dir, path));
        if let Err(e) = std::fs::remove_file(&partial) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(error = %e, "usenet engine: the partial file of a stopped download could not be deleted");
            }
        }
    }
}

/// Job `id` as a client item, with the time left measured at `now`. `queued`: it waits
/// for a place among the active jobs.
fn item_of(id: &str, j: &Job, queued: bool, now: Instant) -> DownloadItem {
    let snapshot = match &j.state {
        State::Importing if !queued => j.progress.as_ref().map(|p| p.snapshot()),
        _ => None,
    };
    // Its work on the disk shows as a check, with a step of its own.
    let disk = match (&j.state, &j.unpack) {
        (State::Downloading { .. }, Some(unpack)) if !queued => unpack.step(),
        _ => None,
    };
    let (status, remaining, message) = match &j.state {
        State::Importing => (ItemStatus::Checking, None, None),
        State::Downloading { .. } if disk.is_some() => (ItemStatus::Checking, None, None),
        State::Downloading { done } => (
            if queued {
                ItemStatus::Queued
            } else {
                ItemStatus::Downloading
            },
            Some(j.total.saturating_sub(*done)),
            None,
        ),
        State::Completed => (ItemStatus::Completed, Some(0), None),
        State::Failed(m) => (ItemStatus::Failed, None, Some(m.clone())),
    };
    let output_path = (status == ItemStatus::Completed).then(|| {
        if j.on_demand {
            format!("{STREAM_PREFIX}{id}")
        } else {
            j.dir.display().to_string()
        }
    });
    let total_bytes = match &j.state {
        State::Importing => j.nzb_bytes,
        _ => (j.total > 0).then_some(j.total),
    };
    let checking = status == ItemStatus::Checking;
    let waiting = match (&j.state, j.retry_at) {
        (State::Importing | State::Downloading { .. }, Some(at)) => Some(Duration::from_millis(
            (at - unix_ms()).max(0).unsigned_abs(),
        )),
        _ => None,
    };
    // Time left at the current rate; none before the rate is
    // known and while nothing arrives.
    let download_eta = match (&j.state, remaining) {
        (State::Downloading { .. }, Some(left)) => j
            .rate
            .rate(now)
            .filter(|&r| r > 0)
            .map(|r| Duration::from_secs(left.div_ceil(r))),
        _ => None,
    };
    DownloadItem {
        id: id.to_string(),
        title: j.name.clone(),
        category: j.category.clone(),
        status,
        total_bytes,
        remaining_bytes: remaining,
        eta: waiting
            .or_else(|| snapshot.and_then(|s| s.eta))
            .or(download_eta),
        output_path,
        message,
        seeding: false,
        step: match (checking, queued, waiting) {
            (_, _, Some(_)) => Some(WAITING_STEP),
            (true, false, None) if disk.is_some() => disk.map(|(step, _)| step),
            (true, true, None) => Some(QUEUED_STEP),
            (true, false, None) => {
                Some(snapshot.map_or(Step::Starting.label(), |s| s.step.label()))
            }
            (false, true, _) => Some(QUEUED_DOWNLOAD_STEP),
            (false, false, _) => None,
        }
        .map(str::to_string),
        step_percent: checking.then(|| {
            let percent = disk.map(|(_, percent)| percent);
            percent
                .or(snapshot.map(|s| s.percent))
                .filter(|_| waiting.is_none())
                .unwrap_or(0)
        }),
        finished_at: j.finished_at,
        retryable: matches!(j.state, State::Failed(_)) && (j.retryable || j.disk_failed),
    }
}

/// The `usenet` download client: its own downloader in the registry.
pub struct BuiltinUsenet {
    connection: Connection,
    runtimes: Option<Arc<UsenetRuntimes>>,
}

impl BuiltinUsenet {
    /// An adapter for the downloader of `connection.client_id` in `runtimes`.
    pub fn new(connection: Connection, runtimes: Option<Arc<UsenetRuntimes>>) -> BuiltinUsenet {
        BuiltinUsenet {
            connection,
            runtimes,
        }
    }

    fn runtimes(&self) -> Result<&Arc<UsenetRuntimes>, Error> {
        self.runtimes
            .as_ref()
            .ok_or_else(|| Error::Refused("the built-in Usenet engine is not configured".into()))
    }

    /// The client's downloader, started when it does not run. A switched-off
    /// client's downloader does not run, also when it was switched off after
    /// this adapter read it ([`UsenetRuntimes::start`]).
    async fn engine(&self) -> Result<Arc<UsenetEngine>, Error> {
        let off = || Error::Refused("the downloader is switched off".into());
        if !self.connection.enabled {
            return Err(off());
        }
        let runtime = self
            .runtimes()?
            .start(&DownloaderConfig::of(&self.connection))
            .await?
            .ok_or_else(off)?;
        Ok(Arc::clone(runtime.engine()))
    }
}

#[async_trait]
impl DownloadClient for BuiltinUsenet {
    fn kind(&self) -> ClientKind {
        ClientKind::BuiltinUsenet
    }

    /// Tests the accounts of the connection (the test route sends one).
    async fn test(&self) -> Result<ClientStatus, Error> {
        if self.connection.servers.is_empty() {
            return Err(Error::Refused("no account to test".into()));
        }
        let client = client_for_servers(&self.connection.servers)?;
        client.verify_connection().await?;
        let output_dirs = if self.connection.on_demand {
            Vec::new()
        } else {
            let folder = self
                .runtimes()?
                .folder()
                .join(safe(self.connection.category()));
            let _ = tokio::fs::create_dir_all(&folder).await;
            vec![folder.display().to_string()]
        };
        Ok(ClientStatus {
            version: "moss-usenet".into(),
            output_dirs,
        })
    }

    async fn add(&self, grab: &Grab) -> Result<String, Error> {
        let GrabSource::File { bytes, file_name } = &grab.source else {
            return Err(Error::Refused(
                "the Usenet engine needs the NZB file".into(),
            ));
        };
        // The password of a post can be in the name of its file: `Name{{password}}.nzb`.
        let name = match (split_name(&grab.name), split_name(file_name).1) {
            ((name, None), Some(password)) => format!("{name}{{{{{password}}}}}"),
            _ => grab.name.clone(),
        };
        self.engine().await?.add(
            bytes,
            &name,
            self.connection.category(),
            self.connection.on_demand,
            self.connection.verify,
        )
    }

    async fn items(&self) -> Result<Vec<DownloadItem>, Error> {
        Ok(self.engine().await?.items(self.connection.category()))
    }

    async fn remove(&self, id: &str, delete_data: bool) -> Result<(), Error> {
        self.engine().await?.remove(id, delete_data).await
    }
}
