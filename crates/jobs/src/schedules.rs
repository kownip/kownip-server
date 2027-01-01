//! When recurring work last ran and next runs, and how "Run now" starts it.
//!
//! Timed work an admin follows runs as a job (optimizations M-X1): its timer
//! starts the job with [`Scheduler::start_timed`](crate::tasks::Scheduler::start_timed),
//! so a run that found nothing to do leaves no history, and its [`Runner`]
//! starts the same job for "Run now", at `requested` and kept. Each server
//! timer records its passes in a [`Registry`].

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::tasks::{self, Job, JobSpec, NewTask, Priority, Scheduler};
use moss_platform::api;
use moss_platform::timestamp::Timestamp;

/// One recurring runner, as the route lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Schedule {
    /// A stable id: `metadata.changes`, `metadata.sweep`, `tasks.prune`, `scan.<library id>`.
    pub id: String,
    /// A short name for people.
    pub label: String,
    /// `server` or `library`.
    pub scope: &'static str,
    /// The library a `library` schedule belongs to.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub library_id: String,
    /// The schedule as text: an interval such as `6h0m0s`, a cron schedule such
    /// as `0 3 * * *`, or `manual`.
    pub schedule: String,
    /// Seconds between passes; null when there is no fixed gap (a cron
    /// schedule, manual scans).
    pub cadence_s: Option<i64>,
    /// When it last ran; null when it has not.
    pub last_run: Option<Timestamp>,
    /// When it runs next; null when that is not known, with `next_run_reason`.
    pub next_run: Option<Timestamp>,
    /// Why `next_run` is null.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub next_run_reason: String,
    /// Whether a pass starts a job or task (it then shows on the Jobs page).
    pub runs_as_task: bool,
    /// How the last pass went, for a runner that reports it (the `.strm`
    /// export); absent for the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RunStatus>,
    /// The key of the setting that holds this schedule (for example
    /// `KOWNIP_METADATA_SWEEP_SCHEDULE`), so a client can change it with the
    /// settings route; absent when the schedule is fixed or has no setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setting: Option<String>,
}

/// How a runner's last pass went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RunStatus {
    /// `ok`, `error` (the pass could not run, or some files failed) or `off`
    /// (the runner is turned off; the pass did nothing).
    pub state: &'static str,
    /// What happened, in words.
    pub message: String,
    /// The files the pass wrote.
    pub files_written: u64,
    /// The files the pass removed.
    pub files_removed: u64,
    /// The files the pass could not write or remove.
    pub errors: u64,
}

/// The jobs a run started, each with whether it was already active and
/// was raised instead.
pub type Started = Vec<(Job, bool)>;

/// A boxed future of a [`Runner`].
pub type RunFuture = Pin<Box<dyn Future<Output = Result<Started, RunError>> + Send>>;

/// Starts a schedule's job for "Run now", at `requested` and created by the
/// user it is given, or raises the active one.
pub type Runner = Arc<dyn Fn(String) -> RunFuture + Send + Sync>;

/// Starts a library's scan for "Run now": `(library id, user id)`.
pub type ScanRunner = Arc<dyn Fn(String, String) -> RunFuture + Send + Sync>;

/// The job of a schedule that runs one task: a `job` job keyed `key` with
/// one `task` task. A timer starts it at `level` with
/// [`Scheduler::start_timed`]; "Run now" at `requested`.
#[derive(Clone, Copy, Debug)]
pub struct OneTaskJob {
    pub job: &'static str,
    pub key: &'static str,
    pub task: &'static str,
    pub level: Priority,
}

impl OneTaskJob {
    fn spec(&self, priority: Priority, created_by: String) -> JobSpec {
        JobSpec {
            kind: self.job.to_string(),
            key: self.key.to_string(),
            subject: None,
            priority,
            created_by,
            params: None,
        }
    }

    /// Starts the job for its timer: none when its task kind says there is
    /// nothing to do, and kept only when the run did something.
    pub async fn start_timed(
        &self,
        scheduler: &Arc<Scheduler>,
    ) -> tasks::Result<Option<(Job, bool)>> {
        scheduler
            .start_timed(
                &self.spec(self.level, String::new()),
                vec![NewTask::new(self.task, self.key)],
            )
            .await
    }

    /// Starts the job for a person, or raises the active one.
    pub async fn start_for(
        &self,
        scheduler: &Arc<Scheduler>,
        user: String,
    ) -> tasks::Result<(Job, bool)> {
        scheduler
            .start_job(
                &self.spec(Priority::Requested, user),
                vec![NewTask::new(self.task, self.key)],
            )
            .await
    }

    /// Runs `timer`, starting the job at each of its runs and waiting for
    /// it to end, and sets the job's "Run now" in `schedules`. The timer's
    /// id is the schedule's.
    pub fn every(
        self,
        timer: crate::timer::Timer,
        scheduler: Arc<Scheduler>,
        schedules: Arc<Registry>,
        background: &moss_platform::background::Background,
    ) -> tokio::task::JoinHandle<()> {
        schedules.set_runner(self.job, self.runner(Arc::clone(&scheduler)));
        let cancel = background.token();
        timer.spawn(background, Some(schedules), move |_| {
            let (scheduler, cancel) = (Arc::clone(&scheduler), cancel.clone());
            async move { self.run_timed(&scheduler, &cancel).await }
        })
    }

    /// Starts the job for its timer and waits until it has ended or `cancel`
    /// is cancelled.
    pub async fn run_timed(
        &self,
        scheduler: &Arc<Scheduler>,
        cancel: &tokio_util::sync::CancellationToken,
    ) {
        match self.start_timed(scheduler).await {
            Ok(None) => {}
            Ok(Some((job, _))) => {
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = scheduler.until_job_done(&job.id) => {}
                }
            }
            Err(e) => tracing::warn!(job = self.job, error = %e, "schedules: cannot start the job"),
        }
    }

    /// The "Run now" runner of this job.
    pub fn runner(self, scheduler: Arc<Scheduler>) -> Runner {
        Arc::new(move |user| {
            let scheduler = Arc::clone(&scheduler);
            Box::pin(async move {
                self.start_for(&scheduler, user)
                    .await
                    .map(|started| vec![started])
                    .map_err(RunError::failed)
            })
        })
    }
}

/// Why "Run now" did not start anything.
#[derive(Debug, PartialEq)]
pub enum RunError {
    /// No schedule has the id.
    Unknown,
    /// The schedule has no "Run now".
    NotRunnable,
    /// The work is off; a 409 with the code.
    Off(api::ErrorCode, String),
    /// Starting the job failed.
    Failed(String),
}

impl RunError {
    /// A start that failed.
    pub fn failed(e: impl std::fmt::Display) -> RunError {
        RunError::Failed(e.to_string())
    }
}

/// The server timers' records.
pub struct Registry {
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    entries: Mutex<BTreeMap<String, Schedule>>,
    zone: Arc<moss_platform::schedule::ServerZone>,
    runners: Mutex<BTreeMap<String, Runner>>,
    scans: Mutex<Option<ScanRunner>>,
}

impl Registry {
    /// Uses `zone` for cron times.
    pub fn with_zone(mut self, zone: Arc<moss_platform::schedule::ServerZone>) -> Registry {
        self.zone = zone;
        self
    }

    /// The server time zone.
    pub fn zone(&self) -> chrono_tz::Tz {
        self.zone.get()
    }

    /// A registry on the real clock.
    pub fn new() -> Registry {
        Registry::with_clock(Arc::new(Timestamp::now))
    }

    /// A registry on `now`, for tests.
    pub fn with_clock(now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Registry {
        Registry {
            now,
            entries: Mutex::new(BTreeMap::new()),
            zone: Arc::new(moss_platform::schedule::ServerZone::default()),
            runners: Mutex::new(BTreeMap::new()),
            scans: Mutex::new(None),
        }
    }

    /// Sets how "Run now" starts the job of the server timer `id`.
    pub fn set_runner(&self, id: &str, runner: Runner) {
        self.runners
            .lock()
            .expect("schedules")
            .insert(id.to_string(), runner);
    }

    /// Sets how "Run now" starts a library's scan.
    pub fn set_scan_runner(&self, runner: ScanRunner) {
        *self.scans.lock().expect("schedules") = Some(runner);
    }

    /// "Run now" for the server timer `id`.
    pub async fn run_now(&self, id: &str, user: &str) -> Result<Started, RunError> {
        if !self.entries.lock().expect("schedules").contains_key(id) {
            return Err(RunError::Unknown);
        }
        let runner = self.runners.lock().expect("schedules").get(id).cloned();
        let runner = runner.ok_or(RunError::NotRunnable)?;
        runner(user.to_string()).await
    }

    /// "Run now" for a library's scan.
    pub async fn scan_now(&self, library_id: &str, user: &str) -> Result<Started, RunError> {
        let runner = self.scans.lock().expect("schedules").clone();
        let runner = runner.ok_or(RunError::NotRunnable)?;
        runner(library_id.to_string(), user.to_string()).await
    }

    /// Adds a server timer on `schedule`. Until it reports, `next_run` is null.
    /// Its label is a title, which a debug build and every test check here.
    pub fn register(
        &self,
        id: &str,
        label: &str,
        schedule: &moss_platform::schedule::Schedule,
        runs_as_task: bool,
    ) {
        #[cfg(debug_assertions)]
        moss_platform::title_case::assert_title_case([label]);
        let entry = Schedule {
            id: id.to_string(),
            label: label.to_string(),
            scope: "server",
            library_id: String::new(),
            schedule: schedule.text(),
            cadence_s: cadence_of(schedule),
            last_run: None,
            next_run: None,
            next_run_reason: "Has not run yet".to_string(),
            runs_as_task,
            status: None,
            setting: None,
        };
        self.entries
            .lock()
            .expect("schedules")
            .insert(id.to_string(), entry);
    }

    /// Records that the timer `id` is due to run first at `at`.
    pub fn planned(&self, id: &str, at: Timestamp) {
        if let Some(e) = self.entries.lock().expect("schedules").get_mut(id) {
            e.next_run = Some(at);
            e.next_run_reason.clear();
        }
    }

    /// Records a pass of `id` now.
    pub fn ran(&self, id: &str) {
        let now = (self.now)();
        if let Some(e) = self.entries.lock().expect("schedules").get_mut(id) {
            e.last_run = Some(now);
        }
    }

    /// Changes the schedule of `id`. The next run is the one the timer plans
    /// when it takes the change (an interval counts from now, a cron schedule
    /// waits for its next time), so the list shows it at once; the timer then
    /// records its own plan.
    pub fn set_schedule(&self, id: &str, schedule: &moss_platform::schedule::Schedule) {
        let now = (self.now)();
        let next = schedule.next_after(now, self.zone.get());
        if let Some(e) = self.entries.lock().expect("schedules").get_mut(id) {
            e.schedule = schedule.text();
            e.cadence_s = cadence_of(schedule);
            e.next_run = next;
            e.next_run_reason = if next.is_some() {
                String::new()
            } else {
                "Manual runs only".to_string()
            };
        }
    }

    /// Records how the last pass of `id` went.
    pub fn set_status(&self, id: &str, status: RunStatus) {
        if let Some(e) = self.entries.lock().expect("schedules").get_mut(id) {
            e.status = Some(status);
        }
    }

    /// Names the setting that holds the schedule of the timer `id`.
    pub fn set_setting(&self, id: &str, key: &str) {
        if let Some(e) = self.entries.lock().expect("schedules").get_mut(id) {
            e.setting = Some(key.to_string());
        }
    }

    /// The server timers, by id.
    pub fn snapshot(&self) -> Vec<Schedule> {
        self.entries
            .lock()
            .expect("schedules")
            .values()
            .cloned()
            .collect()
    }

    /// The clock the registry reads.
    pub fn now(&self) -> Timestamp {
        (self.now)()
    }
}

impl Default for Registry {
    fn default() -> Registry {
        Registry::new()
    }
}

pub fn cadence_of(schedule: &moss_platform::schedule::Schedule) -> Option<i64> {
    match schedule.every_seconds() {
        0 => None,
        n => Some(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moss_platform::schedule::Schedule as Plan;
    use moss_platform::timestamp::{Duration, HOUR};

    fn registry() -> Registry {
        Registry::with_clock(Arc::new(|| Timestamp(1_000_000)))
    }

    #[test]
    fn a_schedule_names_its_setting_only_when_it_has_one() {
        let reg = registry();
        let every_day = Plan::Every(Duration(24 * HOUR.0));
        reg.register("metadata.sweep", "Sweep", &every_day, true);
        reg.register("wanted.missing", "Missing", &every_day, true);
        reg.set_setting("metadata.sweep", "KOWNIP_METADATA_SWEEP_SCHEDULE");
        let by_id = |id: &str| {
            reg.snapshot()
                .into_iter()
                .find(|s| s.id == id)
                .expect("schedule")
        };
        assert_eq!(
            by_id("metadata.sweep").setting.as_deref(),
            Some("KOWNIP_METADATA_SWEEP_SCHEDULE")
        );
        assert_eq!(by_id("wanted.missing").setting, None);
        let json = serde_json::to_value(by_id("wanted.missing")).expect("json");
        assert!(json.get("setting").is_none(), "{json}");
        // A schedule that is not registered is left alone.
        reg.set_setting("nothing", "KOWNIP_NOTHING");
        assert_eq!(reg.snapshot().len(), 2);
    }

    #[test]
    fn a_changed_schedule_shows_its_next_run_at_once() {
        let reg = registry();
        reg.register(
            "db.backup",
            "Snapshot",
            &Plan::Every(Duration(24 * HOUR.0)),
            true,
        );
        reg.set_schedule("db.backup", &Plan::Every(Duration(6 * HOUR.0)));
        let s = reg.snapshot().remove(0);
        assert_eq!(s.schedule, "6h0m0s");
        assert_eq!(s.cadence_s, Some(6 * 3600));
        assert_eq!(
            s.next_run,
            Some(Timestamp(1_000_000 + 6 * HOUR.0 / 1_000_000))
        );
        assert_eq!(s.next_run_reason, "");
    }

    #[test]
    fn a_manual_schedule_has_no_next_run_and_says_why() {
        let reg = registry();
        reg.register("x", "X", &Plan::Every(Duration(HOUR.0)), true);
        reg.set_schedule("x", &Plan::Manual);
        let s = reg.snapshot().remove(0);
        assert_eq!(s.next_run, None);
        assert_eq!(s.next_run_reason, "Manual runs only");
    }
}
