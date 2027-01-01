//! The index rebuild job: its kind, its starter and its progress shape. Port of
//! `internal/catalog/search/tasks.go`.

use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use serde::{Deserialize, Serialize};

use super::Index;
use moss_jobs::tasks::{self, Job, JobSpec, Kind, NewTask, Priority, Scheduler, TaskFailure};
use moss_platform::timestamp::{Duration, MINUTE};

/// The scheduler job kind of an index rebuild; [`JOB_KEY`] its only key.
pub const JOB_KIND: &str = "reindex";
/// The only key of a rebuild job.
pub const JOB_KEY: &str = "search";
/// The one task of a rebuild job.
pub const KIND_REINDEX: &str = "search.reindex";

/// Provisional: no real rebuild was measured for it yet.
pub const REINDEX_NO_PROGRESS: Duration = Duration(30 * MINUTE.0);

/// How often a running rebuild passes its progress on.
pub const REPORT_EVERY: StdDuration = StdDuration::from_millis(250);

/// The progress of a rebuild job: index entries written of total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Entries written so far.
    pub done: i64,
    /// Entries in the catalog.
    pub total: i64,
}

/// Adds the `search.reindex` kind to `scheduler`. It holds no lane beyond the
/// workers lane, and a rebuild is preemptible: an interrupted one starts over,
/// since it runs in one transaction and has no partial state to resume from.
/// Call it before the scheduler runs.
pub fn register(scheduler: &Arc<Scheduler>, index: &Arc<Index>) -> tasks::Result<()> {
    let index = Arc::clone(index);
    scheduler.register(Kind {
        preemptible: true,
        no_progress: REINDEX_NO_PROGRESS,
        ..Kind::new(KIND_REINDEX, move |_task, rt| {
            let index = Arc::clone(&index);
            Box::pin(async move { rebuild(index, rt).await })
        })
    })
}

async fn rebuild(index: Arc<Index>, rt: tasks::Runtime) -> Result<(), TaskFailure> {
    // The rebuild holds a write transaction until it commits, and a progress
    // flush needs the database too. Reporting from the batch callback would
    // make the rebuild wait for that flush, so a separate task reports what the
    // callback last stored.
    let latest: Arc<Mutex<Option<Progress>>> = Arc::new(Mutex::new(None));
    let stop = Arc::new(tokio::sync::Notify::new());
    let reporter = {
        let rt = rt.clone();
        let latest = Arc::clone(&latest);
        let stop = Arc::clone(&stop);
        tokio::spawn(async move {
            let mut sent: Option<Progress> = None;
            loop {
                tokio::select! {
                    _ = stop.notified() => return,
                    _ = tokio::time::sleep(REPORT_EVERY) => {
                        let progress = latest.lock().ok().and_then(|p| *p);
                        if progress.is_some() && progress != sent {
                            let progress = progress.unwrap_or_default();
                            rt.report(tasks::to_raw(&progress));
                            sent = Some(progress);
                        }
                    }
                }
            }
        })
    };
    let record = Arc::clone(&latest);
    let progress = move |done, total| {
        if let Ok(mut latest) = record.lock() {
            *latest = Some(Progress { done, total });
        }
    };
    let result = index.rebuild(Some(&progress)).await;
    stop.notify_one();
    let _ = reporter.await;
    if let Err(e) = result {
        return Err(TaskFailure::plain(e.to_string()));
    }
    let last = latest.lock().ok().and_then(|p| *p).unwrap_or_default();
    rt.report(tasks::to_raw(&last));
    rt.set_result(|_| tasks::to_raw(&last)).await;
    Ok(())
}

/// Starts index rebuilds as scheduler jobs.
#[derive(Clone)]
pub struct Starter {
    sched: Arc<Scheduler>,
}

impl std::fmt::Debug for Starter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("search::Starter").finish_non_exhaustive()
    }
}

impl Starter {
    /// A starter over `sched`.
    pub fn new(sched: Arc<Scheduler>) -> Starter {
        Starter { sched }
    }

    /// What the admin button calls: a rebuild at the requested level. A rebuild
    /// already queued, running or paused is promoted to requested and returned,
    /// and `promoted` is true. `created_by` is the user id.
    pub async fn start(&self, created_by: &str) -> moss_catalog::Result<(Job, bool)> {
        self.sched
            .start_job(
                &JobSpec {
                    kind: JOB_KIND.to_string(),
                    key: JOB_KEY.to_string(),
                    subject: None,
                    priority: Priority::Requested,
                    created_by: created_by.to_string(),
                    params: None,
                },
                vec![NewTask::new(KIND_REINDEX, JOB_KEY)],
            )
            .await
            .map_err(|e| moss_catalog::Error::Message(format!("search: {e}")))
    }
}
