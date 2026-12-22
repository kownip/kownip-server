//! How the mock's downloads behave: their speed, how long each step takes,
//! and the share of each outcome. A job's plan is fixed when it is added
//! (from the behaviour in effect then, or from a scripted outcome), so a
//! change of behaviour applies to the next jobs only.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::rng::Rng;

/// How the downloads of the mock behave. `Default` is every job ok and fast.
///
/// As TOML (every field may be left out):
///
/// ```toml
/// speed_bytes_per_sec = 52428800
/// speed_jitter = 0.2
/// queued_secs = 1.0
/// verify_secs = 2.0
/// repair_secs = 0.0
/// extract_secs = 2.0
/// default_size_bytes = 734003200
///
/// [shares]
/// ok = 0.9
/// stall = 0.05
/// not_on_server = 0.01
/// password = 0.01
/// truncated = 0.01
///
/// [stall]
/// at = 0.5
/// lasts_secs = 600.0
/// resumes = 0.5
/// ```
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DownloadBehaviour {
    /// The speed of one job, in bytes per second.
    pub speed_bytes_per_sec: u64,
    /// How far a job's speed strays from `speed_bytes_per_sec`, as a part of
    /// it (0.2: up to 20% slower or faster).
    pub speed_jitter: f64,
    /// How long a job waits in the queue before it downloads.
    pub queued_secs: f64,
    /// How long the check of the download takes.
    pub verify_secs: f64,
    /// How long a repair takes.
    pub repair_secs: f64,
    /// How long the unpack takes.
    pub extract_secs: f64,
    /// The size of a job whose NZB gives none.
    pub default_size_bytes: u64,
    /// The share of each outcome.
    pub shares: Shares,
    /// What a stall picked by share does.
    pub stall: StallShare,
}

impl Default for DownloadBehaviour {
    fn default() -> DownloadBehaviour {
        DownloadBehaviour {
            speed_bytes_per_sec: 50 * 1024 * 1024,
            speed_jitter: 0.0,
            queued_secs: 0.0,
            verify_secs: 1.0,
            repair_secs: 0.0,
            extract_secs: 1.0,
            default_size_bytes: 700 * 1024 * 1024,
            shares: Shares::default(),
            stall: StallShare::default(),
        }
    }
}

/// The weight of each outcome. They need not add up to 1: an outcome is
/// picked with its weight divided by the sum. All zero is every job ok.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shares {
    pub ok: f64,
    pub stall: f64,
    pub not_on_server: f64,
    pub verify_failed: f64,
    pub repair_failed: f64,
    pub unpack_failed: f64,
    pub password: f64,
    pub truncated: f64,
    pub wrong_extension: f64,
    pub sample_only: f64,
    pub different_title: f64,
    pub garbage: f64,
}

impl Default for Shares {
    fn default() -> Shares {
        Shares {
            ok: 1.0,
            stall: 0.0,
            not_on_server: 0.0,
            verify_failed: 0.0,
            repair_failed: 0.0,
            unpack_failed: 0.0,
            password: 0.0,
            truncated: 0.0,
            wrong_extension: 0.0,
            sample_only: 0.0,
            different_title: 0.0,
            garbage: 0.0,
        }
    }
}

/// What a stall that the shares pick does.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StallShare {
    /// The part of the download done when it stalls (0 to 1).
    pub at: f64,
    /// How long the speed stays at 0 when it resumes.
    pub lasts_secs: f64,
    /// The chance that it resumes; else it stays at 0 for good.
    pub resumes: f64,
}

impl Default for StallShare {
    fn default() -> StallShare {
        StallShare {
            at: 0.5,
            lasts_secs: 600.0,
            resumes: 1.0,
        }
    }
}

/// How one job ends.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub enum Outcome {
    /// It completes with the film it names.
    Ok,
    /// Its speed drops to 0 for a while, then it goes on as `Ok`, or never.
    Stall(Stall),
    /// It fails, with SABnzbd's own message for the failure.
    Fail(Failure),
    /// It completes, but its files are wrong. These test moss's import
    /// checks, not the client.
    Corrupt(CorruptKind),
}

/// A stall: the download stops at `at` (the part done, 0 to 1) for `lasts`,
/// or for good when `lasts` is `None`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Stall {
    pub at: f64,
    pub lasts: Option<Duration>,
}

/// A step of a job, as SABnzbd names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Step {
    Downloading,
    Verifying,
    Repairing,
    Extracting,
}

/// A failure, at the step where SABnzbd finds it. Read in snake case
/// (`not_on_server`) by `POST /__mocks/downloads/next`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "snake_case"))]
pub enum Failure {
    /// Articles are missing (out of retention, taken down): found when the
    /// download ends.
    NotOnServer,
    /// The PAR2 files are broken: found while verifying.
    VerifyFailed,
    /// Too few repair blocks: found while repairing.
    RepairFailed,
    /// The archive is broken: found while unpacking.
    UnpackFailed,
    /// The archive needs a password: found while unpacking.
    Password,
}

impl Failure {
    /// The step it fails at.
    pub fn step(self) -> Step {
        match self {
            Failure::NotOnServer => Step::Downloading,
            Failure::VerifyFailed => Step::Verifying,
            Failure::RepairFailed => Step::Repairing,
            Failure::UnpackFailed | Failure::Password => Step::Extracting,
        }
    }

    /// SABnzbd's `fail_message` (sabnzbd/postproc.py and newsunpack.py).
    /// `short` is how many repair blocks a failed repair lacked.
    pub fn message(self, short: u32) -> String {
        match self {
            Failure::NotOnServer => {
                "Download failed - Not on your server(s) - https://sabnzbd.org/not-complete".into()
            }
            Failure::VerifyFailed => {
                "Invalid par2 files or invalid PAR2 parameters, cannot verify or repair".into()
            }
            Failure::RepairFailed => {
                format!("Repair failed, not enough repair blocks ({short} short)")
            }
            Failure::UnpackFailed => "Unpacking failed, CRC error".into(),
            Failure::Password => "Unpacking failed, archive requires a password".into(),
        }
    }
}

/// What is wrong with the files of a job that completes. Read in snake
/// case (`wrong_extension`) by `POST /__mocks/downloads/next`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "snake_case"))]
pub enum CorruptKind {
    /// The film's first half only, under the release's name.
    Truncated,
    /// The film under the release's name with a non-video extension
    /// (`.exe`, as a fake post has).
    WrongExtension,
    /// Only a sample (`<release>-sample.<ext>`), no film.
    SampleOnly,
    /// Another film, under that film's own name.
    DifferentTitle,
    /// Random bytes under the release's name with a `.mkv` extension.
    Garbage,
}

impl DownloadBehaviour {
    /// The outcome of a new job, picked with `rng` by the shares.
    pub(crate) fn pick(&self, rng: &mut Rng) -> Outcome {
        let s = &self.shares;
        let options: [(f64, Outcome); 12] = [
            (s.ok, Outcome::Ok),
            (s.stall, Outcome::Stall(self.stall_of(rng.clone()))),
            (s.not_on_server, Outcome::Fail(Failure::NotOnServer)),
            (s.verify_failed, Outcome::Fail(Failure::VerifyFailed)),
            (s.repair_failed, Outcome::Fail(Failure::RepairFailed)),
            (s.unpack_failed, Outcome::Fail(Failure::UnpackFailed)),
            (s.password, Outcome::Fail(Failure::Password)),
            (s.truncated, Outcome::Corrupt(CorruptKind::Truncated)),
            (
                s.wrong_extension,
                Outcome::Corrupt(CorruptKind::WrongExtension),
            ),
            (s.sample_only, Outcome::Corrupt(CorruptKind::SampleOnly)),
            (
                s.different_title,
                Outcome::Corrupt(CorruptKind::DifferentTitle),
            ),
            (s.garbage, Outcome::Corrupt(CorruptKind::Garbage)),
        ];
        let weight = |w: f64| if w.is_finite() && w > 0.0 { w } else { 0.0 };
        let total: f64 = options.iter().map(|(w, _)| weight(*w)).sum();
        // Drawn even when not needed, so the job's later draws do not depend
        // on whether the shares are all zero.
        let mut point = rng.next_f64() * total;
        if total <= 0.0 {
            return Outcome::Ok;
        }
        for (w, outcome) in options {
            let w = weight(w);
            if point < w {
                return outcome;
            }
            point -= w;
        }
        Outcome::Ok
    }

    /// The stall the shares give, drawn from its own fork of `rng`.
    fn stall_of(&self, rng: Rng) -> Stall {
        let mut rng = rng.fork("stall");
        let resumes = rng.chance(self.stall.resumes);
        Stall {
            at: self.stall.at.clamp(0.0, 1.0),
            lasts: resumes.then(|| secs(self.stall.lasts_secs)),
        }
    }
}

/// `s` seconds; a negative, infinite or NaN count is 0.
pub(crate) fn secs(s: f64) -> Duration {
    if s.is_finite() && s > 0.0 {
        Duration::from_secs_f64(s)
    } else {
        Duration::ZERO
    }
}
