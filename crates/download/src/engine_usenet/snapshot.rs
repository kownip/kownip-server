//! The state of a [`UsenetRuntime`] at one moment, for its downloader's page: its accounts,
//! its jobs, the download rate, what it holds back and what went wrong lately. Plain
//! data; the admin crate shapes it for the API.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::observe::Warning;
use super::runtime::{Shared, UsenetRuntime, UsenetRuntimes};
use super::{item_of, DiskStats, Job, Pause, State, UsenetEngine};

/// Finished jobs a snapshot lists, the newest first.
pub const FINISHED_JOBS: usize = 50;

/// The words a held job shows as its step.
pub const PAUSED_STEP: &str = "Paused";

/// How a server is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    /// Connections are open.
    Connected,
    /// Opening the first connection.
    Connecting,
    /// No connection open and nothing wrong; one opens when a download or stream needs it.
    Idle,
    /// The server refuses, or kept failing and is left alone for a while.
    Error,
}

/// A server's connections now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerConnections {
    pub open: usize,
    /// Open connections with a request on them.
    pub busy: usize,
    pub connecting: usize,
    /// The most that may be open now: lower than the configured number while the
    /// server turns connections away.
    pub limit: usize,
}

/// Articles a server was asked for, since the server started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArticleCounts {
    pub ok: u64,
    /// The server said it does not have it.
    pub missing: u64,
    pub failed: u64,
}

/// One account of the downloader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSnapshot {
    /// The account's id ([`super::Server::id`]).
    pub id: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    /// 0 asks first.
    pub priority: u32,
    pub state: ServerState,
    pub connections: ServerConnections,
    /// Bytes per second over the last few seconds, of every kind of request.
    pub rate_bytes_per_second: u64,
    pub articles: ArticleCounts,
    pub bytes: u64,
    /// The last connect or login error, in plain words, and when it happened.
    pub error: Option<String>,
    pub error_at: Option<SystemTime>,
}

/// What a job is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    /// Waiting for a place among the active jobs, held by a pause, or waiting to ask the
    /// servers again (`step` says which).
    Waiting,
    Checking,
    Downloading,
    Completed,
    Failed,
}

/// One job (an NZB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobSnapshot {
    /// The job's id, which the grab keeps as its `client_item_id`.
    pub id: String,
    pub name: String,
    pub category: String,
    pub state: JobState,
    pub step: Option<String>,
    pub step_percent: Option<u32>,
    pub total_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub rate_bytes_per_second: Option<u64>,
    pub eta_seconds: Option<u64>,
    /// Articles the download has read.
    pub articles_done: u64,
    /// Articles no server has.
    pub articles_missing: u64,
    pub message: Option<String>,
    /// The job failed because the disk was full or had an error.
    pub disk_failed: bool,
    pub added_at: SystemTime,
    pub finished_at: Option<SystemTime>,
}

impl JobSnapshot {
    /// Whether the job has not finished.
    pub fn is_active(&self) -> bool {
        !matches!(self.state, JobState::Completed | JobState::Failed)
    }
}

/// The article cache: the memory, the disk below it, and what neither had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheSnapshot {
    pub used_bytes: u64,
    pub capacity_bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub disk: DiskStats,
}

/// The downloader's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsenetSnapshot {
    pub paused: bool,
    /// When a timed pause ends.
    pub resume_at: Option<SystemTime>,
    pub speed_limit_bytes_per_second: Option<u64>,
    /// Bytes per second its accounts delivered over the last few seconds, for every
    /// download, stream, probe and check. Bytes a stream reads from the shared cache
    /// are not in it (each stream's own rate has them).
    pub rate_bytes_per_second: u64,
    /// The bytes its accounts delivered in each of the last 300 seconds, oldest first.
    pub rate_history: Vec<u64>,
    /// What the downloads that are not over still have to fetch.
    pub remaining_bytes: u64,
    pub eta_seconds: Option<u64>,
    pub working_folder: PathBuf,
    /// Free space on the folder's volume; `None` when it cannot be read.
    pub free_bytes: Option<u64>,
    /// Files streamed now: one per entry of `open_streams`, however many
    /// readers each has open.
    pub streams: usize,
    /// Every file streamed from it (one with a reader open), the oldest first.
    pub open_streams: Vec<super::StreamSnapshot>,
    /// Downloads running now.
    pub downloads: usize,
    pub cache: CacheSnapshot,
    /// The installed (enabled) accounts, in priority order.
    pub servers: Vec<ServerSnapshot>,
    /// The jobs that are not over, oldest first, then the last [`FINISHED_JOBS`] finished.
    pub jobs: Vec<JobSnapshot>,
    /// Newest first, at most 100.
    pub warnings: Vec<Warning>,
}

/// Reads the space free on the volume that holds a folder; `None` when it cannot be read.
pub(super) type ReadFree = dyn Fn(&Path) -> Option<u64> + Send + Sync;

/// The free space on the working folder's volume, read beside the snapshots instead of
/// inside them. On a network filesystem a statvfs waits in the client's queue behind the
/// writes the downloads have in flight, for seconds while they run at full speed, and the
/// Downloader page asks for a snapshot every two seconds. A snapshot gets the last reading
/// and starts the next one; one reading runs at a time, and only the first is waited for.
pub(super) struct FreeSpace {
    folder: PathBuf,
    read: Box<ReadFree>,
    /// The last reading; `None` before the first one ends.
    last: Mutex<Option<Option<u64>>>,
    reading: AtomicBool,
}

impl FreeSpace {
    pub(super) fn new(folder: PathBuf, read: Box<ReadFree>) -> Arc<Self> {
        Arc::new(Self {
            folder,
            read,
            last: Mutex::new(None),
            reading: AtomicBool::new(false),
        })
    }

    /// The last reading, once the next one is started if none runs.
    pub(super) async fn get(self: &Arc<Self>) -> Option<u64> {
        let started = (!self.reading.swap(true, Ordering::AcqRel)).then(|| {
            let this = Arc::clone(self);
            tokio::task::spawn_blocking(move || {
                let free = (this.read)(&this.folder);
                *this.last.lock().expect("free space") = Some(free);
                this.reading.store(false, Ordering::Release);
                free
            })
        });
        let last = *self.last.lock().expect("free space");
        match (last, started) {
            (Some(free), _) => free,
            (None, Some(first)) => first.await.ok().flatten(),
            (None, None) => None,
        }
    }
}

/// The space free for a user on the volume that holds `dir` (or, when `dir` does not
/// exist yet, its nearest folder that does). `None` when the volume cannot be read.
pub(super) fn free_bytes(dir: &Path) -> Option<u64> {
    let mut probe = dir;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let stats = rustix::fs::statvfs(probe).ok()?;
    Some(stats.f_bavail.saturating_mul(stats.f_frsize))
}

fn at_unix_ms(ms: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

fn job_snapshot(id: &str, j: &Job, queued: bool, now: Instant) -> JobSnapshot {
    let item = item_of(id, j, queued, now);
    let state = match &j.state {
        State::Importing | State::Downloading { .. } if queued => JobState::Waiting,
        State::Importing if j.held || j.retry_at.is_some() => JobState::Waiting,
        State::Importing => JobState::Checking,
        State::Downloading { .. } if j.held || j.retry_at.is_some() => JobState::Waiting,
        State::Downloading { .. } if UsenetEngine::is_on_disk(j) => JobState::Checking,
        State::Downloading { .. } => JobState::Downloading,
        State::Completed => JobState::Completed,
        State::Failed(_) => JobState::Failed,
    };
    let downloading = state == JobState::Downloading;
    JobSnapshot {
        id: id.to_string(),
        name: j.name.clone(),
        category: j.category.clone(),
        state,
        step: if j.held {
            Some(PAUSED_STEP.to_string())
        } else {
            item.step
        },
        step_percent: item.step_percent.map(u32::from),
        total_bytes: item.total_bytes,
        remaining_bytes: item.remaining_bytes,
        rate_bytes_per_second: if downloading { j.rate.rate(now) } else { None },
        eta_seconds: item.eta.map(|eta| eta.as_secs()),
        articles_done: j.articles,
        articles_missing: j.missing.load(std::sync::atomic::Ordering::Relaxed),
        message: item.message,
        disk_failed: state == JobState::Failed && j.disk_failed,
        added_at: at_unix_ms(j.added_ms),
        finished_at: j.finished_ms.map(at_unix_ms),
    }
}

impl UsenetEngine {
    /// Every job of this engine, as [`JobSnapshot`]s, in no set order, and the bytes the
    /// downloads that are not over still have to fetch.
    pub(super) fn job_snapshots(&self, now: Instant) -> (Vec<JobSnapshot>, u64) {
        let jobs = self.jobs.lock().expect("jobs");
        let pending = jobs
            .values()
            .map(|j| match &j.state {
                State::Downloading { .. } if UsenetEngine::is_on_disk(j) => 0,
                State::Downloading { done } => j.total.saturating_sub(*done),
                // Its post is not read yet: the size of its articles stands in.
                State::Importing if !j.on_demand => j.nzb_bytes.unwrap_or(0),
                _ => 0,
            })
            .sum();
        let snapshots = jobs
            .iter()
            .map(|(id, j)| job_snapshot(id, j, self.queue.is_waiting(id), now))
            .collect();
        (snapshots, pending)
    }
}

fn cache_snapshot(shared: &Shared) -> CacheSnapshot {
    let cache = shared.cache.stats();
    CacheSnapshot {
        used_bytes: cache.memory_bytes,
        capacity_bytes: cache.memory_capacity,
        hits: cache.memory_hits,
        misses: cache.misses,
        disk: cache.disk,
    }
}

impl UsenetRuntimes {
    /// The state of a downloader that does not run (switched off): nothing open
    /// and no jobs, with the folder, free space and article cache every
    /// downloader shares.
    pub async fn idle_snapshot(&self) -> UsenetSnapshot {
        UsenetSnapshot {
            paused: false,
            resume_at: None,
            speed_limit_bytes_per_second: None,
            rate_bytes_per_second: 0,
            rate_history: vec![0; super::observe::HISTORY_SECONDS],
            remaining_bytes: 0,
            eta_seconds: None,
            working_folder: self.shared.folder.clone(),
            free_bytes: self.shared.free_space.get().await,
            streams: 0,
            open_streams: Vec::new(),
            downloads: 0,
            cache: cache_snapshot(&self.shared),
            servers: Vec::new(),
            jobs: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

impl UsenetRuntime {
    /// The state of the downloader now.
    pub async fn snapshot(&self) -> UsenetSnapshot {
        let (now, wall) = (Instant::now(), SystemTime::now());
        let pause = self.flow.gate.current(wall);
        let rate = self.flow.collector.throughput.rate(now);

        let (jobs, remaining) = self.engine.job_snapshots(now);
        let (mut active, mut finished): (Vec<_>, Vec<_>) =
            jobs.into_iter().partition(JobSnapshot::is_active);
        active.sort_by_key(|j| (j.added_at, j.id.clone()));
        finished.sort_by_key(|j| std::cmp::Reverse((j.finished_at, j.id.clone())));
        finished.truncate(FINISHED_JOBS);
        active.append(&mut finished);

        let free_bytes = self.shared.free_space.get().await;
        // The accounts first: an article is counted on its stream before it is on its account,
        // so no account shows bytes that an open stream does not have.
        let servers = self.server_snapshots(now);
        let open_streams = self.open_streams.snapshot();
        UsenetSnapshot {
            paused: pause.is_some(),
            resume_at: match pause {
                Some(Pause::Until(at)) => Some(at),
                _ => None,
            },
            speed_limit_bytes_per_second: self.flow.limiter.rate(),
            rate_bytes_per_second: rate,
            rate_history: self.flow.collector.throughput.history(now),
            remaining_bytes: remaining,
            eta_seconds: (rate > 0 && remaining > 0).then(|| remaining.div_ceil(rate)),
            working_folder: self.shared.folder.clone(),
            free_bytes,
            streams: open_streams.len(),
            open_streams,
            downloads: self.signals.downloads(),
            cache: cache_snapshot(&self.shared),
            servers,
            jobs: active,
            warnings: self.flow.collector.warnings(),
        }
    }

    fn server_snapshots(&self, now: Instant) -> Vec<ServerSnapshot> {
        let installed = self.installed.lock().expect("installed").clone();
        let mut servers: Vec<ServerSnapshot> = self
            .client
            .providers()
            .into_iter()
            .filter_map(|p| {
                let server = installed.iter().find(|s| s.id == p.key)?;
                let counts = self.flow.collector.server(&p.key, now);
                let failing = p.open_for.is_some() || p.connect_error.is_some();
                let state = if failing {
                    ServerState::Error
                } else if p.live > 0 {
                    ServerState::Connected
                } else if p.connecting > 0 {
                    ServerState::Connecting
                } else {
                    ServerState::Idle
                };
                let (error, error_at) = match (p.connect_error, counts.error) {
                    (_, Some((text, at))) => (Some(text), Some(at)),
                    (Some(text), None) => (Some(text.to_string()), None),
                    (None, None) => (None, None),
                };
                Some(ServerSnapshot {
                    id: p.key,
                    host: server.host.clone(),
                    port: server.port,
                    tls: server.tls,
                    username: server.username.clone(),
                    priority: p.priority,
                    state,
                    connections: ServerConnections {
                        open: p.live,
                        busy: p.active,
                        connecting: p.connecting,
                        limit: p.limit,
                    },
                    rate_bytes_per_second: counts.rate,
                    articles: ArticleCounts {
                        ok: counts.ok,
                        missing: counts.missing,
                        failed: counts.failed,
                    },
                    bytes: counts.bytes,
                    error,
                    error_at,
                })
            })
            .collect();
        servers.sort_by_key(|s| s.priority);
        servers
    }
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod tests;
