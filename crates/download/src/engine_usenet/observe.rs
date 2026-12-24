//! What a [`super::UsenetRuntime`] counts about what its accounts deliver: per server,
//! and across every server ([`Throughput`]), both in the [`Collector`] its NNTP client
//! reports to. Read by [`super::snapshot`].

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

use moss_usenet::nntp::{Metrics, Outcome, Reason, Workload};

use super::rate::RateMeter;

/// Warnings kept, newest first.
pub(super) const WARNINGS_KEPT: usize = 100;

/// The same warning inside this long of the last one is folded into it.
pub(super) const FOLD_WITHIN: Duration = Duration::from_secs(60);

/// How long the history of the download rate reaches, in seconds.
pub(super) const HISTORY_SECONDS: usize = 300;

/// How far back a server's rate looks, in whole seconds.
const SERVER_WINDOW: u64 = 5;

/// How serious a [`Warning`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Warning,
    Error,
}

/// Something that went wrong, as a person reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// The last time it happened.
    pub at: SystemTime,
    pub level: Level,
    /// The id of the account it is about.
    pub server: Option<String>,
    /// The id of the job.
    pub job: Option<String>,
    pub text: String,
    /// How many times it happened within [`FOLD_WITHIN`] of each other.
    pub repeats: u32,
}

/// Bytes per second, a slot per second. Lock-free: a slot holds the second it counts
/// (high half) and the bytes of it (low half), changed with one compare-and-swap.
pub(super) struct Seconds {
    origin: Instant,
    slots: Vec<AtomicU64>,
}

impl Seconds {
    pub(super) fn new(origin: Instant, seconds: usize) -> Self {
        Self {
            origin,
            slots: (0..seconds).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    fn second(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.origin).as_secs()
    }

    pub(super) fn add(&self, at: Instant, bytes: u64) {
        let second = self.second(at);
        let slot = &self.slots[(second % self.slots.len() as u64) as usize];
        let add = bytes.min(u64::from(u32::MAX));
        let mut seen = slot.load(Ordering::Relaxed);
        loop {
            let (stamp, held) = (seen >> 32, seen & u64::from(u32::MAX));
            let total = if stamp == second & u64::from(u32::MAX) {
                (held + add).min(u64::from(u32::MAX))
            } else {
                add
            };
            let next = ((second & u64::from(u32::MAX)) << 32) | total;
            match slot.compare_exchange_weak(seen, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return,
                Err(now) => seen = now,
            }
        }
    }

    /// Bytes per second over the [`SERVER_WINDOW`] whole seconds before the one `now` is in.
    pub(super) fn rate(&self, now: Instant) -> u64 {
        let current = self.second(now);
        let from = current.saturating_sub(SERVER_WINDOW);
        let mut sum = 0;
        for second in from..current {
            let seen =
                self.slots[(second % self.slots.len() as u64) as usize].load(Ordering::Relaxed);
            if seen >> 32 == second & u64::from(u32::MAX) {
                sum += seen & u64::from(u32::MAX);
            }
        }
        sum / SERVER_WINDOW
    }
}

/// One server's counters.
pub(super) struct ServerStats {
    pub(super) ok: AtomicU64,
    pub(super) missing: AtomicU64,
    pub(super) failed: AtomicU64,
    pub(super) bytes: AtomicU64,
    /// The last connect or login error, in plain words, and when it happened.
    last_error: Mutex<Option<(String, SystemTime)>>,
    rate: Seconds,
}

/// What [`Collector::server`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServerCounts {
    pub(super) ok: u64,
    pub(super) missing: u64,
    pub(super) failed: u64,
    pub(super) bytes: u64,
    pub(super) rate: u64,
    pub(super) error: Option<(String, SystemTime)>,
}

/// Counts what the downloader's NNTP client does, per server and across them, and
/// keeps the warnings. The per-server counting is atomics; the rate across servers
/// and a warning take a lock.
pub(super) struct Collector {
    origin: Instant,
    servers: RwLock<HashMap<String, std::sync::Arc<ServerStats>>>,
    /// The bytes every server delivered, for every workload: downloads, streams,
    /// probes and checks.
    pub(super) throughput: Throughput,
    warnings: Mutex<VecDeque<Warning>>,
}

impl Collector {
    pub(super) fn new() -> Self {
        let origin = Instant::now();
        Self {
            origin,
            servers: RwLock::default(),
            throughput: Throughput::counting_from(origin),
            warnings: Mutex::default(),
        }
    }

    fn stats(&self, key: &str) -> std::sync::Arc<ServerStats> {
        if let Some(stats) = self
            .servers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
        {
            return std::sync::Arc::clone(stats);
        }
        let mut servers = self.servers.write().unwrap_or_else(PoisonError::into_inner);
        std::sync::Arc::clone(servers.entry(key.to_string()).or_insert_with(|| {
            std::sync::Arc::new(ServerStats {
                ok: AtomicU64::new(0),
                missing: AtomicU64::new(0),
                failed: AtomicU64::new(0),
                bytes: AtomicU64::new(0),
                last_error: Mutex::new(None),
                rate: Seconds::new(self.origin, SERVER_WINDOW as usize * 2),
            })
        }))
    }

    /// The counts of the server with `key`, at `now`.
    pub(super) fn server(&self, key: &str, now: Instant) -> ServerCounts {
        let stats = self.stats(key);
        let error = stats
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        ServerCounts {
            ok: stats.ok.load(Ordering::Relaxed),
            missing: stats.missing.load(Ordering::Relaxed),
            failed: stats.failed.load(Ordering::Relaxed),
            // Acquire: with the bytes comes what their readers were told before.
            bytes: stats.bytes.load(Ordering::Acquire),
            rate: stats.rate.rate(now),
            error,
        }
    }

    /// Notes `text` as a warning or error, folded into the newest equal one that is
    /// within [`FOLD_WITHIN`].
    pub(super) fn warn(&self, level: Level, server: Option<&str>, job: Option<&str>, text: &str) {
        self.warn_at(level, server, job, text, SystemTime::now());
    }

    pub(super) fn warn_at(
        &self,
        level: Level,
        server: Option<&str>,
        job: Option<&str>,
        text: &str,
        at: SystemTime,
    ) {
        let mut warnings = self.warnings.lock().unwrap_or_else(PoisonError::into_inner);
        let same = warnings.iter().position(|w| {
            w.text == text
                && w.level == level
                && w.server.as_deref() == server
                && w.job.as_deref() == job
                && at.duration_since(w.at).is_ok_and(|ago| ago <= FOLD_WITHIN)
        });
        let warning = match same.and_then(|i| warnings.remove(i)) {
            Some(mut folded) => {
                folded.at = at;
                folded.repeats += 1;
                folded
            }
            None => Warning {
                at,
                level,
                server: server.map(str::to_string),
                job: job.map(str::to_string),
                text: text.to_string(),
                repeats: 1,
            },
        };
        warnings.push_front(warning);
        warnings.truncate(WARNINGS_KEPT);
    }

    /// The warnings, newest first.
    pub(super) fn warnings(&self) -> Vec<Warning> {
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    fn remember_error(&self, provider: &str, problem: &str, at: SystemTime) {
        *self
            .stats(provider)
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((problem.to_string(), at));
    }
}

impl Metrics for Collector {
    fn request(
        &self,
        provider: &str,
        _workload: Workload,
        outcome: Outcome,
        bytes: u32,
        _took: Duration,
    ) {
        let stats = self.stats(provider);
        match outcome {
            Outcome::Retrieved => {
                stats.ok.fetch_add(1, Ordering::Relaxed);
            }
            Outcome::NotFound => {
                stats.missing.fetch_add(1, Ordering::Relaxed);
            }
            Outcome::Cancelled => {}
            Outcome::NotRetrieved(reason) => {
                stats.failed.fetch_add(1, Ordering::Relaxed);
                if reason == Reason::Auth {
                    let problem = "The server rejected the username or password.";
                    self.remember_error(provider, problem, SystemTime::now());
                    self.warn(Level::Error, Some(provider), None, problem);
                }
            }
        }
        if bytes > 0 {
            let now = Instant::now();
            stats.bytes.fetch_add(u64::from(bytes), Ordering::Release);
            stats.rate.add(now, u64::from(bytes));
            self.throughput.add(u64::from(bytes), now);
        }
    }

    fn connect_failed(&self, provider: &str, reason: Reason, problem: &str) {
        let at = SystemTime::now();
        self.remember_error(provider, problem, at);
        let level = if reason == Reason::Auth {
            Level::Error
        } else {
            Level::Warning
        };
        self.warn_at(level, Some(provider), None, problem, at);
    }

    fn tripped(&self, provider: &str) {
        self.warn(
            Level::Warning,
            Some(provider),
            None,
            "The server kept failing, so kownip stops asking it for a while.",
        );
    }
}

/// The rate of a runtime across its servers: the bytes of each article they deliver,
/// as a rate over the last seconds and as a bucket per second for the last
/// [`HISTORY_SECONDS`]. Written on each article; nothing runs on a timer, and the
/// seconds nothing arrived in are zeros when read.
pub(super) struct Throughput {
    origin: Instant,
    inner: Mutex<Written>,
}

struct Written {
    total: u64,
    meter: RateMeter,
    /// Each bucket: the second it counts and its bytes.
    buckets: Vec<(u64, u64)>,
}

impl Throughput {
    /// Seconds are counted from `origin`.
    pub(super) fn counting_from(origin: Instant) -> Self {
        Self {
            origin,
            inner: Mutex::new(Written {
                total: 0,
                meter: RateMeter::default(),
                buckets: vec![(0, 0); HISTORY_SECONDS],
            }),
        }
    }

    fn second(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.origin).as_secs()
    }

    /// Notes `bytes` delivered at `at`.
    pub(super) fn add(&self, bytes: u64, at: Instant) {
        if bytes == 0 {
            return;
        }
        let second = self.second(at);
        let mut written = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        written.total += bytes;
        let total = written.total;
        written.meter.record(at, total);
        let bucket = &mut written.buckets[(second % HISTORY_SECONDS as u64) as usize];
        if bucket.0 == second {
            bucket.1 += bytes;
        } else {
            *bucket = (second, bytes);
        }
    }

    /// Bytes per second over the last few seconds, 0 before enough arrived to tell.
    pub(super) fn rate(&self, now: Instant) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .meter
            .rate(now)
            .unwrap_or(0)
    }

    /// Bytes delivered in each of the last [`HISTORY_SECONDS`] seconds up to the one
    /// `now` is in, oldest first.
    pub(super) fn history(&self, now: Instant) -> Vec<u64> {
        let current = self.second(now);
        let written = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        (0..HISTORY_SECONDS as u64)
            .map(|back| {
                let Some(second) = current.checked_sub(HISTORY_SECONDS as u64 - 1 - back) else {
                    return 0;
                };
                let bucket = written.buckets[(second % HISTORY_SECONDS as u64) as usize];
                if bucket.0 == second {
                    bucket.1
                } else {
                    0
                }
            })
            .collect()
    }
}
