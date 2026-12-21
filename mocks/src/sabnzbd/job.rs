//! One job and its state machine. A job's plan (size, speed, how long each
//! step takes, how it ends) is fixed when it is added; its state at any time
//! is a function of the plan and of the job's own time, which stands still
//! while the job (or the whole queue) is paused in the queue.

use std::path::PathBuf;

use serde::Serialize;

use super::behaviour::{secs, CorruptKind, DownloadBehaviour, Failure, Outcome, Step};
use crate::rng::Rng;

/// The state of a job, as SABnzbd shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum JobState {
    Queued,
    Downloading,
    Paused,
    Verifying,
    Repairing,
    Extracting,
    Completed,
    Failed,
}

impl JobState {
    /// SABnzbd's word for it.
    pub fn word(self) -> &'static str {
        match self {
            JobState::Queued => "Queued",
            JobState::Downloading => "Downloading",
            JobState::Paused => "Paused",
            JobState::Verifying => "Verifying",
            JobState::Repairing => "Repairing",
            JobState::Extracting => "Extracting",
            JobState::Completed => "Completed",
            JobState::Failed => "Failed",
        }
    }

    /// Whether the job is in the queue (else in the history).
    pub fn in_queue(self) -> bool {
        matches!(
            self,
            JobState::Queued | JobState::Downloading | JobState::Paused
        )
    }
}

/// How a planned job ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    Ok,
    Corrupt(CorruptKind),
    Fail(Failure),
}

/// A planned stall, in bytes and seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct StallPlan {
    at_bytes: f64,
    /// `None`: for good.
    lasts: Option<f64>,
}

/// What a job will do, fixed when it is added. Times in seconds of the
/// job's own time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plan {
    pub size: u64,
    /// Bytes per second.
    pub speed: f64,
    queued: f64,
    stall: Option<StallPlan>,
    verify: f64,
    repair: f64,
    extract: f64,
    pub end: End,
    /// How many repair blocks a failed repair lacked (its message says).
    pub short: u32,
}

/// Where a job is at one time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Queued,
    Downloading { done: f64, stalled: bool },
    Verifying,
    Repairing,
    Extracting,
    Completed,
    Failed,
}

impl Plan {
    /// The plan of a job of `size` bytes (`None`: the behaviour's default)
    /// that ends as `outcome`, its random parts drawn from `rng`.
    pub fn new(
        behaviour: &DownloadBehaviour,
        size: Option<u64>,
        outcome: Outcome,
        rng: &mut Rng,
    ) -> Plan {
        let size = size.unwrap_or(behaviour.default_size_bytes);
        let jitter = behaviour.speed_jitter.clamp(0.0, 0.95);
        let factor = 1.0 + jitter * (2.0 * rng.next_f64() - 1.0);
        let speed = (behaviour.speed_bytes_per_sec.max(1) as f64 * factor).max(1.0);
        let short = rng.range(1, 250) as u32;
        let (stall, end) = match outcome {
            Outcome::Ok => (None, End::Ok),
            Outcome::Stall(s) => (
                Some(StallPlan {
                    at_bytes: s.at.clamp(0.0, 1.0) * size as f64,
                    lasts: s.lasts.map(|d| d.as_secs_f64()),
                }),
                End::Ok,
            ),
            Outcome::Fail(f) => (None, End::Fail(f)),
            Outcome::Corrupt(k) => (None, End::Corrupt(k)),
        };
        Plan {
            size,
            speed,
            queued: secs(behaviour.queued_secs).as_secs_f64(),
            stall,
            verify: secs(behaviour.verify_secs).as_secs_f64(),
            repair: secs(behaviour.repair_secs).as_secs_f64(),
            extract: secs(behaviour.extract_secs).as_secs_f64(),
            end,
            short,
        }
    }

    /// The job time at which the download ends (infinite for a stall that
    /// never resumes).
    pub fn download_end(&self) -> f64 {
        let full = self.size as f64 / self.speed;
        let stalled = match self.stall {
            Some(StallPlan {
                at_bytes,
                lasts: None,
            }) if at_bytes < self.size as f64 => f64::INFINITY,
            Some(StallPlan { lasts: Some(l), .. }) => l,
            _ => 0.0,
        };
        self.queued + full + stalled
    }

    /// Where the job is at job time `tau`.
    pub fn at(&self, tau: f64) -> Phase {
        if tau < self.queued {
            return Phase::Queued;
        }
        let end = self.download_end();
        if tau < end {
            let t = tau - self.queued;
            let (done, stalled) = match self.stall {
                None => (self.speed * t, false),
                Some(s) => {
                    let reach = s.at_bytes / self.speed;
                    if t < reach {
                        (self.speed * t, false)
                    } else {
                        match s.lasts {
                            Some(l) if t >= reach + l => {
                                (s.at_bytes + self.speed * (t - reach - l), false)
                            }
                            _ => (s.at_bytes, true),
                        }
                    }
                }
            };
            return Phase::Downloading {
                done: done.min(self.size as f64),
                stalled,
            };
        }
        let fails_at = match self.end {
            End::Fail(f) => Some(f.step()),
            _ => None,
        };
        if fails_at == Some(Step::Downloading) {
            return Phase::Failed;
        }
        let mut from = end;
        for (step, phase, length) in [
            (Step::Verifying, Phase::Verifying, self.verify),
            (Step::Repairing, Phase::Repairing, self.repair),
            (Step::Extracting, Phase::Extracting, self.extract),
        ] {
            if tau < from + length {
                return phase;
            }
            from += length;
            if fails_at == Some(step) {
                return Phase::Failed;
            }
        }
        Phase::Completed
    }
}

/// One job.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub nzo_id: String,
    pub name: String,
    pub category: String,
    pub outcome: Outcome,
    pub plan: Plan,
    /// Seconds since the Unix epoch when it was added.
    pub added_unix: u64,
    /// Paused on its own (`queue&name=pause`).
    pub paused: bool,
    /// The job time when it last stopped or started.
    tau_base: f64,
    /// The clock time it has run since; `None` while it stands still.
    since: Option<f64>,
    /// Where its files went, once it completed and they were written.
    pub storage: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Why it failed, once it did.
    pub fail_message: Option<String>,
    /// Its random source, for what its files hold.
    pub rng: Rng,
    /// A job that failed before it could start (the NZB could not be
    /// fetched or read).
    pub failed_at_add: bool,
}

impl Job {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        nzo_id: String,
        name: String,
        category: String,
        outcome: Outcome,
        plan: Plan,
        added_unix: u64,
        paused: bool,
        rng: Rng,
        now: f64,
        queue_paused: bool,
    ) -> Job {
        let mut job = Job {
            nzo_id,
            name,
            category,
            outcome,
            plan,
            added_unix,
            paused,
            tau_base: 0.0,
            since: None,
            storage: None,
            files: Vec::new(),
            fail_message: None,
            rng,
            failed_at_add: false,
        };
        job.since = job.runs(0.0, queue_paused).then_some(now);
        job
    }

    /// A job that failed before it started, with `message`.
    pub fn failed(
        nzo_id: String,
        name: String,
        category: String,
        added_unix: u64,
        message: String,
        rng: Rng,
    ) -> Job {
        let plan = Plan::new(
            &DownloadBehaviour::default(),
            Some(0),
            Outcome::Fail(Failure::NotOnServer),
            &mut rng.clone(),
        );
        Job {
            fail_message: Some(message),
            failed_at_add: true,
            ..Job::new(
                nzo_id,
                name,
                category,
                Outcome::Fail(Failure::NotOnServer),
                plan,
                added_unix,
                false,
                rng,
                0.0,
                false,
            )
        }
    }

    /// Whether the job's time runs at job time `tau`: always after the
    /// download (post-processing does not pause), else while neither it nor
    /// the queue is paused.
    fn runs(&self, tau: f64, queue_paused: bool) -> bool {
        tau >= self.plan.download_end() || !(self.paused || queue_paused)
    }

    /// The job's time at clock time `now`.
    pub fn tau(&self, now: f64) -> f64 {
        match self.since {
            Some(since) => self.tau_base + (now - since).max(0.0),
            None => self.tau_base,
        }
    }

    /// Takes the job's time up to `now`, then lets it run or stand still as
    /// the pause flags now say. Call it after changing a flag.
    pub fn settle(&mut self, now: f64, queue_paused: bool) {
        self.tau_base = self.tau(now);
        self.since = self.runs(self.tau_base, queue_paused).then_some(now);
    }

    /// Where the job is at clock time `now`.
    pub fn phase(&self, now: f64) -> Phase {
        if self.failed_at_add {
            return Phase::Failed;
        }
        self.plan.at(self.tau(now))
    }

    /// Its state as SABnzbd shows it, at `now`.
    pub fn state(&self, now: f64) -> JobState {
        match self.phase(now) {
            Phase::Queued | Phase::Downloading { .. } if self.paused => JobState::Paused,
            Phase::Queued => JobState::Queued,
            Phase::Downloading { .. } => JobState::Downloading,
            Phase::Verifying => JobState::Verifying,
            Phase::Repairing => JobState::Repairing,
            Phase::Extracting => JobState::Extracting,
            Phase::Completed if self.fail_message.is_some() => JobState::Failed,
            Phase::Completed => JobState::Completed,
            Phase::Failed => JobState::Failed,
        }
    }

    /// The bytes downloaded at `now`.
    pub fn done_bytes(&self, now: f64) -> u64 {
        match self.phase(now) {
            Phase::Queued => 0,
            Phase::Downloading { done, .. } => done as u64,
            _ if self.failed_at_add => 0,
            _ => self.plan.size,
        }
    }

    /// The speed now, in bytes per second: 0 unless it downloads and runs.
    pub fn speed(&self, now: f64, queue_paused: bool) -> f64 {
        match self.phase(now) {
            Phase::Downloading { stalled: false, .. } if !self.paused && !queue_paused => {
                self.plan.speed
            }
            _ => 0.0,
        }
    }

    /// Whether it downloads at 0 bytes per second for a stall.
    pub fn stalled(&self, now: f64) -> bool {
        matches!(self.phase(now), Phase::Downloading { stalled: true, .. })
    }

    /// Its fail message at `now`, once it failed.
    pub fn fail_message_at(&self, now: f64) -> Option<String> {
        if let Some(m) = &self.fail_message {
            return Some(m.clone());
        }
        match (self.phase(now), self.plan.end) {
            (Phase::Failed, End::Fail(f)) => Some(f.message(self.plan.short)),
            _ => None,
        }
    }
}
