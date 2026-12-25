//! Tests of the job that reads old files again after an update.

use std::sync::Arc;

use moss_catalog::probe::{stale, tried, PROBE_TIMEOUT, PROBE_VERSION};
use moss_jobs::tasks::{self, JobState, NewTask, Priority, TaskState};
use moss_platform::timestamp::{Duration, HOUR};

use crate::testing::*;
use crate::*;

/// The media info that a prober without a version stored for a 10-bit HEVC
/// video.
const OLD: &str =
    r#"{"container":"matroska","tracks":[{"type":"video","codec":"hvc1.2.4.H150.b0"}]}"#;

/// A scanned movies library with `names`, each as an old prober left it.
async fn old_files(names: &[&str]) -> Fixture {
    let f = Fixture::movies().await;
    for name in names {
        f.write(name, name);
    }
    f.scan().await;
    for name in names {
        f.store
            .db()
            .query("UPDATE video_file_media SET media_info = ? WHERE file_id = ?")
            .bind(OLD)
            .bind(f.file(name).await.id)
            .execute(f.store.db())
            .await
            .expect("old media info");
        assert!(stale(&f.file(name).await), "{name} is out of date");
    }
    f
}

async fn start(f: &Fixture) -> Option<tasks::Job> {
    start_reread(&f.scheduler, &f.store).await.expect("start")
}

async fn jobs(f: &Fixture) -> usize {
    let store = f.scheduler.store();
    let all = store.list_jobs(&[]).await.expect("jobs");
    all.iter().filter(|j| j.kind == JOB_KIND_REREAD).count()
}

/// Drops the job with its tasks, as the job history cleanup does.
async fn prune(f: &Fixture, job: &tasks::Job) {
    let store = f.scheduler.store();
    store.delete_job(&job.id).await.expect("delete job");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn old_files_are_read_again_once() {
    let f = old_files(&["A (2001).mkv", "B (2002).mkv", "C (2003).mkv"]).await;
    // A file that is gone has nothing to read, and a new file is right.
    std::fs::remove_file(f.root.join("C (2003).mkv")).expect("remove");
    f.write("D (2004).mkv", "d");
    f.scan().await;
    let before = f.engine.probes();

    let job = start(&f).await.expect("a job");
    assert_eq!(
        job.subject.as_deref(),
        Some("Fonts, chapters, Dolby Vision, MPEG-2, MPEG-4 and VC-1 details of 2 files")
    );
    assert_eq!(job.priority, Priority::Idle);
    let job = f.finish(&job.id).await;
    assert_eq!(job.state, JobState::Completed);
    assert_eq!((job.tasks_done, job.tasks_failed), (2, 0));
    assert_eq!(f.engine.probes() - before, 2);
    for name in ["A (2001).mkv", "B (2002).mkv"] {
        assert!(!stale(&f.file(name).await), "{name}");
    }

    // The next start finds nothing: no job, also none in the history.
    prune(&f, &job).await;
    assert!(start(&f).await.is_none());
    assert_eq!(jobs(&f).await, 0);
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_fails_is_not_read_at_every_start() {
    let f = old_files(&["Bad (2001).mkv", "Good (2002).mkv"]).await;
    f.engine.fail("Bad (2001).mkv");
    let job = start(&f).await.expect("a job");
    let job = f.finish(&job.id).await;
    assert_eq!((job.tasks_done, job.tasks_failed), (1, 1));

    // The old probe stays in use, and the file is no failed probe.
    let bad = f.file("Bad (2001).mkv").await;
    assert!(moss_catalog::probe::probed(&bad) && stale(&bad) && tried(&bad));
    let store = f.scheduler.store();
    assert!(failed_probes(store).await.expect("failed").is_empty());

    let probes = f.engine.probes();
    assert!(start(&f).await.is_none(), "the next start");
    prune(&f, &job).await;
    assert!(start(&f).await.is_none(), "a start without the job history");
    assert_eq!(f.engine.probes(), probes);

    // A person who plays the file has it read all the same.
    f.engine.unfail("Bad (2001).mkv");
    probe_now(&f.scanner, &bad.id).await.expect("probe");
    assert!(!stale(&f.file("Bad (2001).mkv").await));
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_file_has_the_idle_retries_of_the_queue() {
    let f = old_files(&["Bad (2001).mkv"]).await;
    f.engine.fail("Bad (2001).mkv");
    let job = start(&f).await.expect("a job");
    f.finish(&job.id).await;
    let probes = f.engine.probes();
    f.engine.unfail("Bad (2001).mkv");
    f.advance(Duration(25 * HOUR.0));
    f.until_probes(probes + 1).await;
    f.until_no_probe_runs().await;
    assert!(!stale(&f.file("Bad (2001).mkv").await));
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_that_is_away_says_nothing_about_the_file() {
    let f = old_files(&["Away (2001).mkv"]).await;
    f.engine.unavailable("Away (2001).mkv", true);
    let job = start(&f).await.expect("a job");
    let job = f.finish(&job.id).await;
    assert_eq!(job.tasks_failed, 1);
    assert!(!tried(&f.file("Away (2001).mkv").await));
    assert!(start(&f).await.is_none(), "the failed task waits to retry");
    assert_eq!(jobs(&f).await, 1);

    prune(&f, &job).await;
    f.engine.unavailable("Away (2001).mkv", false);
    let job = start(&f).await.expect("the file is still in the list");
    f.finish(&job.id).await;
    assert!(!stale(&f.file("Away (2001).mkv").await));
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_goes_on_with_the_rest_one_file_at_a_time() {
    let names = ["A (2001).mkv", "B (2002).mkv", "C (2003).mkv"];
    let mut f = old_files(&names).await;
    let gate = f.engine.gate_probes();
    let before = f.engine.probes();
    let job = start(&f).await.expect("a job");
    f.until_probes(before + 1).await;
    let store = Arc::clone(f.scheduler.store());
    let in_state = |state| {
        let (store, id) = (Arc::clone(&store), job.id.clone());
        async move { store.job_tasks(&id, state, 0).await.expect("tasks").len() }
    };
    assert_eq!(in_state(TaskState::Running).await, 1);
    assert_eq!(in_state(TaskState::Pending).await, 2);

    f.shutdown().await;
    for name in names {
        let file = f.file(name).await;
        assert!(stale(&file) && !tried(&file), "{name}: stopped, not failed");
    }
    f.run_scheduler();
    assert!(start(&f).await.is_none(), "the job is still there");
    gate.cancel();
    let done = f.finish(&job.id).await;
    assert_eq!((done.tasks_total, done.tasks_done), (3, 3));
    assert_eq!(jobs(&f).await, 1);
    for name in names {
        assert!(!stale(&f.file(name).await), "{name}");
    }
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_that_takes_too_long_counts_as_tried() {
    let f = old_files(&["Slow (2001).mkv"]).await;
    let _gate = f.engine.gate_probes();
    let before = f.engine.probes();
    let job = start(&f).await.expect("a job");
    f.until_probes(before + 1).await;
    f.advance(PROBE_TIMEOUT);
    let job = f.finish(&job.id).await;
    assert_eq!(job.tasks_failed, 1);
    assert!(tried(&f.file("Slow (2001).mkv").await));
    f.stop().await;
}

/// Failed tasks of the scan's own probe and of an older prober have the same
/// file and file version. They do not stop the new read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_failed_task_does_not_hide_the_file() {
    let f = old_files(&["A (2001).mkv"]).await;
    let file = f.file("A (2001).mkv").await;
    let key = format!("{}@{}", file.id, file.version);
    let store = f.scheduler.store();
    let before = [
        NewTask::new(KIND_PROBE, &key),
        NewTask::new(KIND_REREAD, &format!("{key}#{}", PROBE_VERSION - 1)),
    ];
    store
        .enqueue_standalone(Priority::Idle, &before)
        .await
        .expect("enqueue");
    let ended = store
        .db()
        .query("UPDATE tasks SET state = 'failed', finished_at = ? WHERE state = 'pending'")
        .bind(f.now().0)
        .execute(store.db())
        .await
        .expect("fail");
    assert_eq!(ended, 2);

    let job = start(&f).await.expect("a job");
    let job = f.finish(&job.id).await;
    assert_eq!((job.tasks_done, job.tasks_failed), (1, 0));
    assert!(!stale(&f.file("A (2001).mkv").await));
    f.stop().await;
}
