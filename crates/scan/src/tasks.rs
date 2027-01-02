//! The scan job's kinds, its starter, and the shapes the admin reads.
//! Port of `internal/catalog/scan/tasks.go`.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::probe::{probe, ProbePayload};
use super::walk::walk;
use super::{classify_outcome, FileError, Result, Scanner, MAX_FAILED};
use moss_catalog::Store;
use moss_jobs::tasks::{self, Kind, NewJob, NewTask, Priority, Scheduler, TaskState};
use moss_platform::timestamp::Timestamp;

/// The job kind of a scan job; its key is the library id.
pub const JOB_KIND: &str = "scan";
/// The one task per scan that walks the library.
pub const KIND_WALK: &str = "scan.walk";
/// One file to probe, in the scan job.
pub const KIND_PROBE: &str = "probe";

/// The task that moves a title's files (`moss_admin::titles::moving`). A walk
/// starts only when none runs or is next: it would take a file that is on its
/// way for a removed one, and add it a second time.
pub const KIND_TITLE_MOVE: &str = "title-move.run";

/// Adds the `scan.walk` and `probe` kinds to `scheduler`.
pub fn register(scheduler: &Arc<Scheduler>, scanner: &Arc<Scanner>) -> tasks::Result<()> {
    let walks = Arc::clone(scanner);
    let walk_kind = Kind {
        lanes: vec![tasks::LANE_DISK.to_string()],
        after: vec![KIND_TITLE_MOVE.to_string()],
        preemptible: true,
        no_progress: super::WALK_NO_PROGRESS,
        ..Kind::new(KIND_WALK, move |task, rt| {
            let scanner = Arc::clone(&walks);
            Box::pin(async move { walk(&scanner, task, rt).await })
        })
    };
    scheduler.register(walk_kind)?;

    let probes = Arc::clone(scanner);
    let probe_kind = Kind {
        lanes: vec![tasks::LANE_DISK.to_string()],
        skip_if_failed: true,
        max_attempts: 1,
        timeout: moss_catalog::probe::PROBE_TIMEOUT,
        backoff: Some(Arc::new(tasks::steps(&[
            super::PROBE_BACKOFF_FIRST,
            super::PROBE_BACKOFF_SECOND,
        ]))),
        ..Kind::new(KIND_PROBE, move |task, rt| {
            let scanner = Arc::clone(&probes);
            Box::pin(async move { probe(&scanner, task, &rt.cancel_token()).await })
        })
    };
    scheduler.register(probe_kind)?;
    scheduler.register(super::reread::kind(scanner))?;
    Ok(())
}

/// Starts scans as scheduler jobs.
#[derive(Clone)]
pub struct Starter {
    sched: Arc<Scheduler>,
    store: Arc<Store>,
}

impl std::fmt::Debug for Starter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("scan::Starter").finish_non_exhaustive()
    }
}

impl Starter {
    /// A starter over the scheduler and the catalog.
    pub fn new(sched: Arc<Scheduler>, store: Arc<Store>) -> Starter {
        Starter { sched, store }
    }

    /// What a person asking for a scan calls: the library's scan job at
    /// [`Priority::Requested`], or the active one promoted.
    pub async fn start(
        &self,
        library_id: &str,
        created_by: &str,
    ) -> moss_catalog::Result<(tasks::Job, bool)> {
        self.start_at(library_id, Priority::Requested, created_by)
            .await
    }

    /// What the timer calls: a scan at [`Priority::Normal`]. If the library
    /// already has an active scan it does nothing and reports `false`; the
    /// timer never promotes anything.
    pub async fn start_timed(&self, library_id: &str) -> moss_catalog::Result<bool> {
        if let Some(_active) = self
            .sched
            .store()
            .active_job(JOB_KIND, library_id)
            .await
            .map_err(tasks_error)?
        {
            return Ok(false);
        }
        let (_, promoted) = self.start_at(library_id, Priority::Normal, "").await?;
        Ok(!promoted)
    }

    async fn start_at(
        &self,
        library_id: &str,
        priority: Priority,
        created_by: &str,
    ) -> moss_catalog::Result<(tasks::Job, bool)> {
        self.store
            .get_library(library_id)
            .await
            .map_err(|e| match e {
                // Go wraps with %w, so errors.Is(err, ErrNotFound) holds.
                moss_catalog::Error::NotFound => moss_catalog::Error::NotFound,
                other => moss_catalog::Error::Message(format!("scan: {other}")),
            })?;
        self.sched
            .start_job(
                &NewJob {
                    kind: JOB_KIND.to_string(),
                    key: library_id.to_string(),
                    subject: None,
                    priority,
                    created_by: created_by.to_string(),
                    params: None,
                },
                vec![NewTask::new(KIND_WALK, library_id)],
            )
            .await
            .map_err(tasks_error)
    }

    /// The newest scan job of a library.
    pub async fn latest(&self, library_id: &str) -> moss_catalog::Result<Option<tasks::Job>> {
        self.sched
            .store()
            .latest_job(JOB_KIND, library_id)
            .await
            .map_err(tasks_error)
    }
}

fn tasks_error(error: tasks::Error) -> moss_catalog::Error {
    moss_catalog::Error::Message(format!("scan: {error}"))
}

/// Starts the library's scan job at `priority`, or joins and raises the active
/// one. The free-function form, for callers that only hold the scheduler.
pub async fn start_job(
    sched: &Arc<Scheduler>,
    store: &Store,
    library_id: &str,
    priority: Priority,
    created_by: &str,
) -> moss_catalog::Result<(tasks::Job, bool)> {
    store.get_library(library_id).await.map_err(|e| match e {
        moss_catalog::Error::NotFound => moss_catalog::Error::NotFound,
        other => moss_catalog::Error::Message(format!("scan: {other}")),
    })?;
    sched
        .start_job(
            &NewJob {
                kind: JOB_KIND.to_string(),
                key: library_id.to_string(),
                subject: None,
                priority,
                created_by: created_by.to_string(),
                params: None,
            },
            vec![NewTask::new(KIND_WALK, library_id)],
        )
        .await
        .map_err(tasks_error)
}

/// Reads a scan job's result: the walk's counters, plus the probe failures
/// taken from the job's failed tasks, and the outcome.
pub async fn job_result(store: &tasks::Store, job: &tasks::Job) -> moss_catalog::Result<Result> {
    let mut result = match &job.result {
        Some(value) => serde_json::from_str::<Result>(value.get())
            .map_err(|e| moss_catalog::Error::Message(format!("scan: job result: {e}")))?,
        None => Result::default(),
    };
    let probe_failures = job.tasks_failed;
    if probe_failures > 0 {
        let failed = store
            .job_tasks(&job.id, TaskState::Failed, MAX_FAILED as i64)
            .await
            .map_err(tasks_error)?;
        let mut errs = Vec::new();
        for task in failed {
            if task.kind != KIND_PROBE {
                continue;
            }
            let payload: ProbePayload = match &task.payload {
                Some(value) => serde_json::from_value(value.clone()).unwrap_or_default(),
                None => ProbePayload::default(),
            };
            errs.push(FileError {
                rel_path: payload.path,
                message: task.last_error,
            });
        }
        result.failed_total += probe_failures;
        let room = (MAX_FAILED as i64 - result.failed.len() as i64).max(0) as usize;
        result.failed.extend(errs.into_iter().take(room));
    }
    // Added and Updated count a file before its probe, so a probe failure still
    // appears in them; subtract those failures to count files processed without
    // error.
    let succeeded =
        result.added + result.updated + result.unchanged + result.restored - probe_failures;
    result.outcome = classify_outcome(succeeded, result.failed_total).to_string();
    Ok(result)
}

/// A probe task that ended failed, as the admin library page lists it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FailedProbe {
    /// The failed task.
    pub task_id: String,
    /// The file version the task probed.
    pub version: String,
    /// Why it failed.
    pub error: String,
    /// How many attempts it took.
    pub attempts: i64,
    /// When it failed.
    pub at: Timestamp,
}

/// How many failed probe tasks the admin list reads.
pub const MAX_FAILED_PROBES: i64 = 5000;

/// The stored failed probe tasks by file id, latest failure first when a file
/// has more than one.
pub async fn failed_probes(
    store: &tasks::Store,
) -> moss_catalog::Result<BTreeMap<String, FailedProbe>> {
    let failed = store
        .failed_tasks(KIND_PROBE, MAX_FAILED_PROBES)
        .await
        .map_err(tasks_error)?;
    let mut out = BTreeMap::new();
    for task in failed {
        let payload: ProbePayload = match &task.payload {
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(payload) => payload,
                Err(_) => continue,
            },
            None => continue,
        };
        if payload.file_id.is_empty() {
            continue;
        }
        if out.contains_key(&payload.file_id) {
            continue;
        }
        out.insert(
            payload.file_id,
            FailedProbe {
                task_id: task.id,
                version: payload.version,
                error: task.last_error,
                attempts: task.attempts,
                at: task.finished_at,
            },
        );
    }
    Ok(out)
}
