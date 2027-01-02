//! Finding movie files in a library, probing them and recording the result in
//! the catalog. Port of `internal/catalog/scan`.
//!
//! The scanner does its work as scheduler tasks: [`register`] adds the
//! `scan.walk` and `probe` kinds, a walk checkpoints after each directory so a
//! stopped scan resumes, and every file that needs one gets a probe task.
//! After an update that reads more from a file, [`start_reread`] probes the
//! files again that an older version may have got wrong. The
//! engine is the [`Engine`](moss_vodengine::Engine) trait, never vod
//! directly (handoff O4).
#![deny(unsafe_code)]

mod probe;
mod reread;
pub mod shows;
mod tasks;
mod timer;
mod walk;

#[cfg(test)]
mod double_tests;
#[cfg(test)]
mod reread_tests;
#[cfg(test)]
mod seed_catalogue_tests;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use moss_catalog::Store;
use moss_platform::timestamp::{Duration, Timestamp};

pub use probe::{probe_in_background, probe_now};
pub use reread::{start_reread, JOB_KIND_REREAD, KIND_REREAD};
pub use shows::read_double_episodes;
pub use tasks::{
    failed_probes, job_result, register, start_job, FailedProbe, Starter, JOB_KIND, KIND_PROBE,
    KIND_TITLE_MOVE, KIND_WALK,
};
pub use timer::{LibraryLister, TimedStarter, Timer, DEFAULT_TICK};

/// How long a removed file is kept before the scan deletes its row.
pub const DEFAULT_PURGE_GRACE: Duration = Duration(30 * 24 * moss_platform::timestamp::HOUR.0);

/// Caps `Result::failed` so one scan over a broken library cannot produce an
/// unbounded response.
pub const MAX_FAILED: usize = 100;

/// Caps `Result::skipped` the same way.
pub const MAX_SKIPPED: usize = 100;

/// A hook the walk runs after each directory's checkpoint is saved; a test
/// holds a walk at a known place with it. Go's `afterDir` func field took the
/// context, which its tests blocked on; the async method is the same seam.
#[async_trait::async_trait]
pub trait AfterDir: Send + Sync {
    /// Called once per finished directory, with its slash path and the walk's
    /// cancellation token (Go passed the context).
    async fn after_dir(&self, rel: &str, cancel: &tokio_util::sync::CancellationToken);
}

/// Brings the catalog in line with the files of a movies or shows library.
pub struct Scanner {
    store: Arc<Store>,
    engine: Arc<dyn moss_vodengine::Engine>,
    /// How long removed files are kept; negative disables purging.
    pub purge_grace: Duration,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    /// Runs after each directory's checkpoint is saved; a test hook that holds
    /// a walk at a known place.
    after_dir: Option<Arc<dyn AfterDir>>,
    /// Watch Party, told when a scan removes files. Set once, after the
    /// rooms exist (they probe through this scanner).
    watch_party: std::sync::OnceLock<Arc<dyn moss_catalog::libraries::WatchPartyRooms>>,
    /// The probes running now, one per file version; a second caller joins.
    flights: Arc<probe::Flights>,
}

impl std::fmt::Debug for Scanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("scan::Scanner").finish_non_exhaustive()
    }
}

impl Scanner {
    /// A scanner over `store` and the probe engine; probes run on
    /// `background`.
    pub fn new(
        store: Arc<Store>,
        engine: Arc<dyn moss_vodengine::Engine>,
        background: moss_platform::background::Background,
    ) -> Scanner {
        Scanner {
            store,
            engine,
            purge_grace: DEFAULT_PURGE_GRACE,
            now: Arc::new(Timestamp::now),
            after_dir: None,
            watch_party: std::sync::OnceLock::new(),
            flights: Arc::new(probe::Flights::new(background)),
        }
    }

    /// Tells Watch Party about files a scan removes. Later calls do
    /// nothing.
    pub fn set_watch_party(&self, watch_party: Arc<dyn moss_catalog::libraries::WatchPartyRooms>) {
        let _ = self.watch_party.set(watch_party);
    }

    /// Replaces the clock, as Go's unexported `now` field let its tests.
    pub fn set_clock(&mut self, clock: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>) {
        self.now = clock.unwrap_or_else(|| Arc::new(Timestamp::now));
    }

    /// Replaces the after-directory hook.
    pub fn set_after_dir(&mut self, hook: Option<Arc<dyn AfterDir>>) {
        self.after_dir = hook;
    }

    /// Forgets the probe failures the playback start remembers, so the next
    /// start probes again. Called when a download client is added or
    /// changed: an on-demand file that failed to open may read now.
    pub fn forget_probe_failures(&self) {
        self.flights.forget_failures();
    }

    /// The store underneath.
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    fn now(&self) -> Timestamp {
        (self.now)()
    }
}

/// What one scan counted.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Result {
    /// Video files seen on disk.
    pub found: i64,
    /// New files.
    pub added: i64,
    /// Changed files, plus files whose earlier probe failed.
    pub updated: i64,
    /// Files that needed nothing.
    pub unchanged: i64,
    /// Removed files that came back unchanged.
    pub restored: i64,
    /// Files that disappeared.
    pub removed: i64,
    /// Removed files deleted after the grace period.
    pub purged: i64,
    /// At most [`MAX_FAILED`] failures.
    pub failed: Vec<FileError>,
    /// Every failed file, including those beyond the cap.
    pub failed_total: i64,
    /// At most [`MAX_SKIPPED`] video files the scan saw and did not add, with
    /// why: a file of a shows library that is no episode.
    pub skipped: Vec<FileError>,
    /// Every skipped file, including those beyond the cap.
    pub skipped_total: i64,
    /// `ok`, `partial` or `all_failed`; empty on a result that never ran.
    pub outcome: String,
}

impl serde::Serialize for Result {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("Result", 12)?;
        out.serialize_field("found", &self.found)?;
        out.serialize_field("added", &self.added)?;
        out.serialize_field("updated", &self.updated)?;
        out.serialize_field("unchanged", &self.unchanged)?;
        out.serialize_field("restored", &self.restored)?;
        out.serialize_field("removed", &self.removed)?;
        out.serialize_field("purged", &self.purged)?;
        // An empty failure list is written as [] rather than null, so clients
        // can always iterate it.
        out.serialize_field("failed", &self.failed)?;
        out.serialize_field("failed_total", &self.failed_total)?;
        out.serialize_field("skipped", &self.skipped)?;
        out.serialize_field("skipped_total", &self.skipped_total)?;
        if !self.outcome.is_empty() {
            out.serialize_field("outcome", &self.outcome)?;
        }
        out.end()
    }
}

/// Records failures, counting all of them in `failed_total` but keeping at most
/// [`MAX_FAILED`] entries.
pub(crate) fn add_failures(result: &mut Result, errs: Vec<FileError>) {
    result.failed_total += errs.len() as i64;
    let room = MAX_FAILED.saturating_sub(result.failed.len());
    if room == 0 {
        return;
    }
    result.failed.extend(errs.into_iter().take(room));
}

/// Records a file the walk saw and did not add, counting every one in
/// `skipped_total` but keeping at most [`MAX_SKIPPED`] entries.
pub(crate) fn add_skipped(result: &mut Result, rel_path: &str, message: &str) {
    result.skipped_total += 1;
    if result.skipped.len() < MAX_SKIPPED {
        result.skipped.push(FileError {
            rel_path: rel_path.to_string(),
            message: message.to_string(),
        });
    }
}

/// One file a walk or a probe could not handle.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileError {
    /// The path relative to the library root.
    #[serde(rename = "path")]
    pub rel_path: String,
    /// Why it failed.
    pub message: String,
}

/// The job progress of a running walk.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Progress {
    /// `walking`, `cleaning` or `walked`.
    pub phase: String,
    /// Video files seen on disk so far.
    pub found: i64,
    /// The directory being walked, relative to the root.
    pub dir: String,
}

/// How a scan ended.
pub const OUTCOME_OK: &str = "ok";
/// Some files failed and at least one succeeded.
pub const OUTCOME_PARTIAL: &str = "partial";
/// Every processed file failed, and at least one did.
pub const OUTCOME_ALL_FAILED: &str = "all_failed";

/// The outcome for `succeeded` files processed without error and `failed`
/// files counted by `failed_total`.
pub fn classify_outcome(succeeded: i64, failed: i64) -> &'static str {
    if failed == 0 {
        OUTCOME_OK
    } else if succeeded > 0 {
        OUTCOME_PARTIAL
    } else {
        OUTCOME_ALL_FAILED
    }
}

/// The owner record a newly found file belongs to.
#[derive(Debug, Clone, Default)]
pub struct Owner {
    pub kind: String,
    pub id: String,
    pub edition: String,
    /// The episodes of the file after `id`.
    pub later: Vec<String>,
}

/// Names the audio profile the probe can see: only TrueHD's codec name is
/// itself the profile today.
pub(crate) fn audio_profile(track: &moss_vodengine::Track) -> String {
    if track.track_type == moss_vodengine::TRACK_AUDIO && track.codec_name == "truehd" {
        return "truehd".to_string();
    }
    String::new()
}

/// The queryable tracks of one probe result.
pub(crate) fn tracks_from(info: &moss_vodengine::MediaInfo) -> Vec<moss_catalog::Track> {
    let mut tracks = Vec::with_capacity(info.tracks.len());
    for t in &info.tracks {
        let mut track = moss_catalog::Track {
            r#type: t.track_type.clone(),
            number: t.number,
            codec: t.codec_name.clone(),
            language: t.language.clone(),
            title: t.title.clone(),
            default: t.default,
            forced: t.forced,
            profile: audio_profile(t),
            ..moss_catalog::Track::default()
        };
        if let Some(video) = &t.video {
            track.width = video.width;
            track.height = video.height;
            track.hdr_format = moss_catalog::probe::hdr_format(video);
        }
        if let Some(audio) = &t.audio {
            track.channels = audio.channels;
        }
        tracks.push(track);
    }
    tracks
}

pub(crate) fn under_any(rel: &str, prefixes: &[String]) -> bool {
    prefixes
        .iter()
        .any(|p| rel == p || rel.starts_with(&format!("{p}/")))
}

/// The constant a scan job uses for its kind: the queue's minute-based steps.
pub(crate) const WALK_NO_PROGRESS: Duration = Duration(30 * moss_platform::timestamp::MINUTE.0);
pub(crate) const PROBE_BACKOFF_FIRST: Duration = moss_platform::timestamp::MINUTE;
pub(crate) const PROBE_BACKOFF_SECOND: Duration = Duration(10 * moss_platform::timestamp::MINUTE.0);

// The playback start probes a file the scan has not reached yet through the
// same scanner, as Go's `start.WithProber(a.Scanner, ...)` did.
#[async_trait::async_trait]
impl moss_catalog::probe::Prober for Scanner {
    async fn probe_now(&self, file_id: &str) -> moss_catalog::Result<moss_catalog::VideoFile> {
        probe::probe_now(self, file_id).await
    }

    async fn probe_in_background(&self, file_id: &str, max: Duration) {
        probe::probe_in_background(self, file_id, max.std()).await
    }
}
