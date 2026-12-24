//! Reading files again after an update. When the prober learns to read
//! something new (`PROBE_VERSION` in `moss_catalog::probe`), the stored probes
//! of some files are out of date. Playing such a file probes it again; this
//! job does it for all of them, so their labels are right before that.
//!
//! It runs once for each file and version. A file that was read has the new
//! version. A file that could not be read gets a note in its row, because the
//! failed task goes away with the job history. Neither is in the list at the
//! next start. The queue itself tries a failed task a few more times over the
//! next days, as it does for every kind.

use std::collections::HashSet;
use std::sync::Arc;

use super::probe::{join_probe, ProbeError, ProbePayload};
use super::Scanner;
use moss_catalog::probe::{stale, OldFile, PROBE_READS, PROBE_TIMEOUT, PROBE_VERSION};
use moss_catalog::Store;
use moss_jobs::tasks::{self, Kind, NewJob, NewTask, Priority, Runtime, Scheduler, TaskFailure};

/// The job that reads old files again; its key is the prober's version.
pub const JOB_KIND_REREAD: &str = "reread";
/// One file to read again. It is not a [`KIND_PROBE`](super::KIND_PROBE)
/// task: it has a lane of its own, and a failure is not a failed probe of the
/// file, whose old probe stays in use.
pub const KIND_REREAD: &str = "reread";

/// The task that reads `file` again. The key has the prober's version, so a
/// failure of one version never hides the file from the next.
fn task(file: &OldFile) -> NewTask {
    let payload = ProbePayload {
        file_id: file.id.clone(),
        version: file.version.clone(),
        path: file.rel_path.clone(),
    };
    NewTask {
        payload: serde_json::to_value(&payload).ok(),
        ..NewTask::new(
            KIND_REREAD,
            &format!("{}@{}#{PROBE_VERSION}", file.id, file.version),
        )
    }
}

/// The task kind: one file at a time, not while a stream transcodes.
pub(crate) fn kind(scanner: &Arc<Scanner>) -> Kind {
    let scanner = Arc::clone(scanner);
    Kind {
        lanes: vec![tasks::LANE_DISK.to_string(), tasks::LANE_REREAD.to_string()],
        preemptible: true,
        skip_if_failed: true,
        max_attempts: 1,
        timeout: PROBE_TIMEOUT,
        ..Kind::new(KIND_REREAD, move |task, rt| {
            let scanner = Arc::clone(&scanner);
            Box::pin(async move { reread(&scanner, task.payload, &rt).await })
        })
    }
}

async fn reread(
    scanner: &Scanner,
    payload: Option<serde_json::Value>,
    rt: &Runtime,
) -> Result<(), TaskFailure> {
    let payload: ProbePayload = serde_json::from_value(payload.unwrap_or_default())
        .map_err(|e| TaskFailure::permanent(format!("probe: bad payload: {e}")))?;
    let file = match scanner.store.get_video_file(&payload.file_id).await {
        Ok(file) => file,
        Err(moss_catalog::Error::NotFound) => return Ok(()),
        Err(e) => return Err(TaskFailure::plain(format!("probe: {e}"))),
    };
    if file.removed() || file.version != payload.version || !stale(&file) {
        return Ok(());
    }
    let cancel = rt.cancel_token();
    let failure = match join_probe(scanner, file.clone(), &cancel, false).await {
        Ok(_) => return Ok(()),
        Err(failure) => failure,
    };
    // A source that is away and an interrupted attempt say nothing about the
    // file, so it stays in the list.
    let says_nothing = matches!(failure, ProbeError::Unavailable(..))
        || (cancel.is_cancelled() && !rt.timed_out());
    if !says_nothing {
        scanner
            .store
            .note_probe_tried(&file)
            .await
            .map_err(|e| TaskFailure::plain(format!("probe: {e}")))?;
    }
    Err(TaskFailure::plain(failure.message().to_string()))
}

/// Starts the job that reads the out-of-date files of every library again,
/// at the lowest priority. `None` when no file needs it, or when the job of
/// this version is still active: that one has them all and goes on after a
/// restart by itself.
pub async fn start_reread(
    sched: &Arc<Scheduler>,
    store: &Store,
) -> moss_catalog::Result<Option<tasks::Job>> {
    let queue = sched.store();
    let key = PROBE_VERSION.to_string();
    let active = queue.active_job(JOB_KIND_REREAD, &key).await;
    if active.map_err(tasks_error)?.is_some() {
        return Ok(None);
    }
    let files = store.files_to_reread().await?;
    if files.is_empty() {
        return Ok(None);
    }
    // A file whose task failed (its source was away) or waits for its next
    // try has its task already.
    let failed = queue.failed_tasks(KIND_REREAD, 0).await;
    let failed: HashSet<String> = failed
        .map_err(tasks_error)?
        .into_iter()
        .map(|task| task.key)
        .collect();
    let mut seed = Vec::with_capacity(files.len());
    for task in files.iter().map(task) {
        let live = queue.live_task(KIND_REREAD, &task.key).await;
        if !failed.contains(&task.key) && !live.map_err(tasks_error)? {
            seed.push(task);
        }
    }
    if seed.is_empty() {
        return Ok(None);
    }
    let files = match seed.len() {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    let job = NewJob {
        kind: JOB_KIND_REREAD.to_string(),
        key,
        subject: Some(format!("{PROBE_READS} of {files}")),
        priority: Priority::Idle,
        ..NewJob::default()
    };
    let (job, _) = sched.start_job(&job, seed).await.map_err(tasks_error)?;
    Ok(Some(job))
}

fn tasks_error(error: tasks::Error) -> moss_catalog::Error {
    moss_catalog::Error::Message(format!("reread: {error}"))
}
