//! Lanes: what bounds how much runs at once. Port of
//! `internal/platform/tasks/lanes.go`.

/// Total running tasks; every task holds it.
pub const LANE_WORKERS: &str = "workers";
/// File I/O: walk and probe.
pub const LANE_DISK: &str = "disk";
/// CPU-heavy kinds.
pub const LANE_CPU: &str = "cpu";
/// Metadata tasks.
pub const LANE_TMDB: &str = "tmdb";
/// The lane of a title's details (cast, seasons, episodes), which take long:
/// apart from [`LANE_TMDB`], so a new title's poster never waits for another
/// title's details. The size of [`LANE_TMDB`].
pub const LANE_TMDB_DETAILS: &str = "tmdb_details";
/// Intro and credits detection reads (`segments.extract`). Its size is fixed;
/// the governor closes it outside quiet hours and while streams transcode.
pub const LANE_SEGMENTS: &str = "segments";
/// The size of [`LANE_SEGMENTS`]: one file read at a time.
pub const SEGMENTS_LANE_SIZE: i64 = 1;
/// Detection reads that do not wait for quiet hours (`segments.extract_now`:
/// new files and "detect now"). Fixed size [`SEGMENTS_LANE_SIZE`]; the
/// governor closes it only while streams transcode.
pub const LANE_SEGMENTS_NOW: &str = "segments_now";
/// The first health check of a new Usenet file (`usenet-health.check`), queued
/// when the file is imported: a STAT of every article, which runs while a
/// stream is open (the connection pool serves playback first). Fixed size
/// [`HEALTH_NOW_LANE_SIZE`], so a season grab does not sweep every file at once.
pub const LANE_HEALTH_NOW: &str = "health_now";
/// The size of [`LANE_HEALTH_NOW`].
pub const HEALTH_NOW_LANE_SIZE: i64 = 2;
/// Reading again the files that an older prober read (`reread`). Fixed size
/// [`REREAD_LANE_SIZE`]; the governor closes it while streams transcode.
pub const LANE_REREAD: &str = "reread";
/// The size of [`LANE_REREAD`]: one file at a time, because a probe of an
/// on-demand file downloads a part of it.
pub const REREAD_LANE_SIZE: i64 = 1;
/// Requests to the community segment services: a refusal pauses it, not other
/// work. It has no size, so only [`LANE_WORKERS`] limits it.
pub const LANE_SEGMENTS_COMMUNITY: &str = "segments_community";

/// One kind of work, as a person sees it: what the Activity page has one row,
/// one colour and one name for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Work {
    /// Walking the libraries and reading their files.
    Files,
    /// Posters and the details of titles.
    Details,
    /// The first check of a new download.
    DownloadChecks,
    /// Reading files to find intros and credits.
    Intros,
    /// CPU-heavy work.
    Heavy,
    /// Work without a lane of its own: searches, the RSS sync, upkeep.
    Other,
}

/// The kind of work of every lane, so a lane and its `_now` or `_details` lane
/// are one kind. A task that holds two of them belongs to the first here: a
/// detection read also holds the disk lane. A new lane needs a row; the tests
/// `every_sized_lane_has_a_kind_of_work` and (in the app)
/// `every_registered_lane_has_a_kind_of_work` fail without one.
pub const LANE_WORK: [(&str, Work); 9] = [
    (LANE_SEGMENTS, Work::Intros),
    (LANE_SEGMENTS_NOW, Work::Intros),
    (LANE_HEALTH_NOW, Work::DownloadChecks),
    (LANE_TMDB, Work::Details),
    (LANE_TMDB_DETAILS, Work::Details),
    (LANE_CPU, Work::Heavy),
    (LANE_DISK, Work::Files),
    (LANE_REREAD, Work::Files),
    (LANE_SEGMENTS_COMMUNITY, Work::Other),
];

impl Work {
    /// Every kind of work, in the order a client shows them.
    pub const ALL: [Work; 6] = [
        Work::Files,
        Work::Details,
        Work::DownloadChecks,
        Work::Intros,
        Work::Heavy,
        Work::Other,
    ];

    /// The API id.
    pub fn as_str(self) -> &'static str {
        match self {
            Work::Files => "files",
            Work::Details => "details",
            Work::DownloadChecks => "download_checks",
            Work::Intros => "intros",
            Work::Heavy => "heavy",
            Work::Other => "other",
        }
    }

    /// The name a person reads.
    pub fn name(self) -> &'static str {
        match self {
            Work::Files => "Library files",
            Work::Details => "Posters and details",
            Work::DownloadChecks => "New download checks",
            Work::Intros => "Intros and credits",
            Work::Heavy => "Heavy processing",
            Work::Other => "Searches and upkeep",
        }
    }

    /// The kind of work of `lane`; `None` for [`LANE_WORKERS`], a kind's
    /// private lane, and a lane that [`LANE_WORK`] does not name.
    pub fn of_lane(lane: &str) -> Option<Work> {
        LANE_WORK
            .iter()
            .find(|(name, _)| *name == lane)
            .map(|(_, work)| *work)
    }

    /// The kind of work of a task that holds `lanes`.
    pub fn of_lanes(lanes: &[String]) -> Work {
        LANE_WORK
            .iter()
            .find(|(name, _)| lanes.iter().any(|lane| lane == name))
            .map_or(Work::Other, |(_, work)| *work)
    }

    /// The kind of work of a finished job, whose tasks are gone: the kind most
    /// of its tasks had.
    pub fn of_job(kind: &str) -> Work {
        match kind {
            "scan" | "reread" => Work::Files,
            "metadata" => Work::Details,
            "segments" | "segments.now" => Work::Intros,
            _ => Work::Other,
        }
    }
}

/// Why a lane starts nothing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldReason {
    /// The lane works only in the quiet hours.
    QuietHours,
    /// A stream transcodes now; playback comes first.
    Transcoding,
    /// A dependency did not answer; moss waits before it asks again.
    Unavailable,
}

impl HoldReason {
    /// The API name.
    pub fn as_str(self) -> &'static str {
        match self {
            HoldReason::QuietHours => "quiet_hours",
            HoldReason::Transcoding => "transcoding",
            HoldReason::Unavailable => "unavailable",
        }
    }
}

/// A closed lane: why, and when it opens again (`None`: no time is known).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    /// Why it is closed.
    pub reason: HoldReason,
    /// When it opens.
    pub until: Option<moss_platform::timestamp::Timestamp>,
}

/// The configured lane sizes; 0 means auto.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaneSizes {
    /// Total running tasks.
    pub workers: i64,
    /// File I/O slots.
    pub disk: i64,
    /// CPU-heavy slots.
    pub cpu: i64,
    /// Metadata slots.
    pub tmdb: i64,
}

impl LaneSizes {
    /// Applies the defaults for `procs` (`runtime.GOMAXPROCS`): workers
    /// `max(4, procs)`, disk 4, cpu `max(1, procs/2)`, tmdb and
    /// tmdb_details 1, segments and
    /// segments_now [`SEGMENTS_LANE_SIZE`], health_now [`HEALTH_NOW_LANE_SIZE`],
    /// reread [`REREAD_LANE_SIZE`] (not configurable). A lane absent from the result (a kind's private lane) is unlimited.
    pub fn resolve(&self, procs: i64) -> std::collections::BTreeMap<String, i64> {
        let or = |v: i64, auto: i64| if v > 0 { v } else { auto };
        let mut out = std::collections::BTreeMap::new();
        out.insert(LANE_WORKERS.to_string(), or(self.workers, procs.max(4)));
        out.insert(LANE_DISK.to_string(), or(self.disk, 4));
        out.insert(LANE_CPU.to_string(), or(self.cpu, (procs / 2).max(1)));
        out.insert(LANE_TMDB.to_string(), or(self.tmdb, 1));
        out.insert(LANE_TMDB_DETAILS.to_string(), or(self.tmdb, 1));
        out.insert(LANE_SEGMENTS.to_string(), SEGMENTS_LANE_SIZE);
        out.insert(LANE_SEGMENTS_NOW.to_string(), SEGMENTS_LANE_SIZE);
        out.insert(LANE_HEALTH_NOW.to_string(), HEALTH_NOW_LANE_SIZE);
        out.insert(LANE_REREAD.to_string(), REREAD_LANE_SIZE);
        out
    }
}

/// Reports the capacity a lane has right now. `configured` is the lane's
/// configured size. It is called with the scheduler's lock held, so it must be
/// quick and must not call the scheduler.
pub trait Governor: Send + Sync {
    /// The slots `lane` may use now.
    fn capacity(&self, lane: &str, configured: i64) -> i64;

    /// Why `lane` is closed now; `None` while it is open. A governor that
    /// answers a capacity of 0 says why here.
    fn hold(&self, lane: &str) -> Option<Hold> {
        let _ = lane;
        None
    }

    /// The next time after `now` an answer may change without an event (a
    /// window that opens on the clock); the dispatcher runs a round then. A
    /// change that comes from an event wakes the scheduler instead
    /// ([`Options::wake`](super::Options::wake)). `None`: no such time.
    fn next_change(
        &self,
        now: moss_platform::timestamp::Timestamp,
    ) -> Option<moss_platform::timestamp::Timestamp> {
        let _ = now;
        None
    }
}

/// The stub governor: it returns the configured size.
#[derive(Debug, Default)]
pub struct StaticGovernor;

impl Governor for StaticGovernor {
    fn capacity(&self, _lane: &str, configured: i64) -> i64 {
        configured
    }
}
