//! The scan package's tests. Ports of `internal/catalog/scan/*_test.go`.
//!
//! The harness is [`crate::testing`].

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use moss_jobs::tasks::{self, JobState, Priority, TaskState};
use moss_platform::timestamp::{Duration, Timestamp, HOUR, MILLISECOND};

use super::timer::{LibraryLister, TimedStarter};
use super::*;
use crate::testing::*;

fn expect(what: &str, got: &Result, want: Result) {
    assert_eq!(
        got.failed.len(),
        want.failed.len(),
        "{what}: failed = {got:?}"
    );
    let mut got = got.clone();
    let mut want = want;
    got.failed.clear();
    want.failed.clear();
    assert_eq!(got, want, "{what}");
}

// --- scan lifecycle ------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_lifecycle() {
    let f = Fixture::movies().await;
    f.write("Dune (2021)/Dune (2021).mkv", "aaaa");
    f.write("Dune (2021)/Dune (2021) - 4K.mkv", "bbbbbbbb");
    f.write("Arrival (2016).mp4", "cc");
    f.write("notes.txt", "not a video");
    f.write(".hidden/Secret (2000).mkv", "hidden");

    // First scan: three videos, two movies (the Dune files are versions of one).
    let (result, _) = f.scan().await;
    expect(
        "first",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 3,
            added: 3,
            ..Result::default()
        },
    );
    assert_eq!(f.engine.probes(), 3, "probes");
    let dune = f
        .store
        .find_movie(&f.lib.id, "Dune", 2021)
        .await
        .expect("dune");
    f.store
        .find_movie(&f.lib.id, "Arrival", 2016)
        .await
        .expect("arrival");
    let plain = f.file("Dune (2021)/Dune (2021).mkv").await;
    let four_k = f.file("Dune (2021)/Dune (2021) - 4K.mkv").await;
    assert_eq!(plain.owner_id, dune.id);
    assert_eq!(four_k.owner_id, dune.id);
    assert_eq!(four_k.edition, "4K");
    assert_eq!(plain.edition, "");
    assert!(!plain.probed_at.is_zero());
    assert_eq!(plain.container, "matroska");
    assert_eq!(plain.duration_ms, 7_200_000);
    assert!(!plain.media_info.is_empty());
    let tracks = f.store.list_tracks(&plain.id).await.expect("tracks");
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[2].width, 1920);
    assert_eq!(tracks[0].channels, 6);
    assert_eq!(tracks[0].language, "eng");
    let library = f.store.get_library(&f.lib.id).await.expect("library");
    assert!(!library.last_scan_at.is_zero(), "last_scan_at not recorded");

    // Nothing changed: no probes, no invalidations.
    let invalidated_before = f.engine.invalidations();
    let (result, _) = f.scan().await;
    expect(
        "unchanged",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 3,
            unchanged: 3,
            ..Result::default()
        },
    );
    assert!(
        f.engine.invalidated_since(invalidated_before).is_empty(),
        "unchanged scan invalidated"
    );
    assert_eq!(f.engine.probes(), 3);

    // A file is replaced by different content: invalidate, re-probe, same id.
    let invalidated_before = f.engine.invalidations();
    f.write("Arrival (2016).mp4", "a longer replacement");
    let old_version = f.file("Arrival (2016).mp4").await.version;
    let arrival = f.file("Arrival (2016).mp4").await;
    let (result, _) = f.scan().await;
    expect(
        "changed",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 3,
            updated: 1,
            unchanged: 2,
            ..Result::default()
        },
    );
    let after = f.file("Arrival (2016).mp4").await;
    assert_eq!(after.id, arrival.id);
    assert_ne!(after.version, old_version);
    assert!(!after.probed_at.is_zero());
    let invalidated = f.engine.invalidated_since(invalidated_before);
    assert_eq!(f.engine.probes(), 4);
    assert_eq!(invalidated, vec![arrival.id.clone()]);

    // A file disappears: flagged, not deleted; its movie stays.
    let away = f.root.join("Arrival (2016).mp4");
    let moved = f.root.join("Arrival (2016).mp4.away");
    std::fs::rename(&away, &moved).expect("move away");
    let invalidated_before = f.engine.invalidations();
    let (result, _) = f.scan().await;
    expect(
        "removed",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 2,
            unchanged: 2,
            removed: 1,
            ..Result::default()
        },
    );
    assert!(f.file("Arrival (2016).mp4").await.removed());
    assert_eq!(
        f.engine.invalidated_since(invalidated_before),
        vec![arrival.id.clone()]
    );
    assert!(f.store.locate(&arrival.id).await.is_err());
    f.store
        .find_movie(&f.lib.id, "Arrival", 2016)
        .await
        .expect("movie lost when its file was removed");

    // The same file comes back untouched: restored without a probe.
    std::fs::rename(&moved, &away).expect("move back");
    let probes_before = f.engine.probes();
    let (result, _) = f.scan().await;
    expect(
        "restored",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 3,
            unchanged: 2,
            restored: 1,
            ..Result::default()
        },
    );
    assert_eq!(f.engine.probes(), probes_before);
    assert!(!f.file("Arrival (2016).mp4").await.removed());
    let tracks = f.store.list_tracks(&arrival.id).await.expect("tracks");
    assert_eq!(tracks.len(), 3, "tracks lost across remove/restore");
    f.stop().await;
}

/// A failed probe completes its scan immediately, remains scheduled for an
/// idle retry, and does not make a later scan wait when that retry is running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_probe_failure_is_not_rescanned_but_idle_retried() {
    let f = Fixture::movies().await;
    f.write("Broken (2000).mkv", "xx");
    f.write("Fine (2001).mkv", "yy");
    f.engine.fail("Broken (2000).mkv");

    let (result, first_job) = f.scan().await;
    expect(
        "first",
        &result,
        Result {
            outcome: OUTCOME_PARTIAL.to_string(),
            found: 2,
            added: 2,
            failed: vec![FileError::default()],
            failed_total: 1,
            ..Result::default()
        },
    );
    assert_eq!(result.failed[0].rel_path, "Broken (2000).mkv");
    assert!(!result.failed[0].message.is_empty());
    assert_eq!(result.outcome, OUTCOME_PARTIAL);
    assert_eq!(first_job.state, JobState::Completed);
    let failed_probe = f
        .scheduler
        .store()
        .job_tasks(&first_job.id, TaskState::Failed, 10)
        .await
        .expect("failed probe task")
        .into_iter()
        .find(|task| task.kind == KIND_PROBE)
        .expect("probe failed");
    assert_eq!(failed_probe.attempts, 1, "probe gets one attempt per scan");
    assert!(
        !failed_probe.retry_at.is_zero(),
        "probe keeps its idle retry scheduled"
    );
    assert!(f.file("Broken (2000).mkv").await.probed_at.is_zero());
    assert!(!f.file("Fine (2001).mkv").await.probed_at.is_zero());
    let probes = f.engine.probes();

    // A rescan asks again, but the failed task of this version blocks the new
    // one: no probe runs, and the good file is untouched.
    let result = f.scan().await.0;
    expect(
        "rescan",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 2,
            updated: 1,
            unchanged: 1,
            ..Result::default()
        },
    );
    assert_eq!(f.engine.probes(), probes);

    // Fixed, and once the idle retry starts, a same-library scan completes
    // without taking ownership of that delayed recovery task.
    f.engine.unfail("Broken (2000).mkv");
    let gate = f.engine.gate_probes();
    f.advance(Duration(25 * HOUR.0));
    f.until_probes(probes + 1).await;
    let (_, retry_scan) = f.scan().await;
    assert_eq!(retry_scan.state, JobState::Completed);
    gate.cancel();
    f.until_no_probe_runs().await;
    assert!(
        !f.file("Broken (2000).mkv").await.probed_at.is_zero(),
        "the idle retry did not probe the file"
    );
    let result = f.scan().await.0;
    expect(
        "settled",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 2,
            unchanged: 2,
            ..Result::default()
        },
    );
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_unavailable_root_removes_nothing() {
    let f = Fixture::movies().await;
    f.write("Dune (2021).mkv", "aa");
    f.scan().await;

    let gone = f.root.with_extension("unmounted");
    std::fs::rename(&f.root, &gone).expect("move root");
    let (_, job) = f.scan_job(&f.lib.id).await;
    assert_eq!(job.state, JobState::Failed, "scan of a missing root");
    assert!(!job.error.is_empty(), "failed job carries a message");
    std::fs::rename(&gone, &f.root).expect("restore root");
    assert!(
        !f.file("Dune (2021).mkv").await.removed(),
        "an unavailable root flagged files as removed"
    );
    f.stop().await;
}

/// A root that is there but empty (a mount point with nothing mounted) fails
/// the scan, and every file stays live. Hidden entries do not count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_empty_root_removes_nothing() {
    let f = Fixture::movies().await;
    f.write("Dune (2021).mkv", "aa");
    f.write("Arrival (2016)/Arrival (2016).mkv", "bb");
    f.scan().await;

    let away = f.root.with_extension("unmounted");
    std::fs::rename(&f.root, &away).expect("move root");
    std::fs::create_dir(&f.root).expect("empty mount point");
    std::fs::write(f.root.join(".DS_Store"), b"").expect("hidden file");
    let (_, job) = f.scan_job(&f.lib.id).await;
    assert_eq!(job.state, JobState::Failed, "scan of an empty root");
    assert!(job.error.contains("is the drive mounted"), "{}", job.error);
    for rel in ["Dune (2021).mkv", "Arrival (2016)/Arrival (2016).mkv"] {
        assert!(!f.file(rel).await.removed(), "{rel} was flagged removed");
    }

    // With the drive back, the next scan finds everything in place.
    std::fs::remove_dir_all(&f.root).expect("drop mount point");
    std::fs::rename(&away, &f.root).expect("restore root");
    let (result, _) = f.scan().await;
    expect(
        "remounted",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 2,
            unchanged: 2,
            ..Result::default()
        },
    );
    f.stop().await;
}

// --- scan tasks ----------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_scan_promotes_active_job() {
    let f = Fixture::movies().await;
    f.write("Dune (2021).mkv", "aa");
    f.hold_walk_at("");

    assert!(f.starter.start_timed(&f.lib.id).await.expect("start timed"));
    f.until_walked("the walk to start", || async { !f.visited().is_empty() })
        .await;
    let active = f
        .scheduler
        .store()
        .list_jobs(&[JobState::Queued, JobState::Running])
        .await
        .expect("jobs");
    assert_eq!(active.len(), 1, "want one normal job made by the system");
    assert_eq!(active[0].priority, Priority::Normal);
    assert_eq!(active[0].created_by, "");

    assert!(
        !f.starter
            .start_timed(&f.lib.id)
            .await
            .expect("timed on active"),
        "StartTimed on an active scan must not start one"
    );
    let (job, promoted) = f.starter.start(&f.lib.id, "user-1").await.expect("start");
    assert!(promoted);
    assert_eq!(job.id, active[0].id);
    assert_eq!(job.priority, Priority::Requested);
    let (again, promoted) = f.starter.start(&f.lib.id, "user-2").await.expect("start");
    assert!(promoted);
    assert_eq!(again.id, job.id);
    assert_eq!(again.priority, Priority::Requested);
    assert!(!f
        .starter
        .start_timed(&f.lib.id)
        .await
        .expect("timed after promotion"));
    let stored = f.scheduler.store().get_job(&job.id).await.expect("job");
    assert_eq!(
        stored.priority,
        Priority::Requested,
        "a timed start lowered it"
    );
    let active = f
        .scheduler
        .store()
        .list_jobs(&[JobState::Queued, JobState::Running])
        .await
        .expect("jobs");
    assert_eq!(active.len(), 1, "active scan jobs");

    // Releasing the hold lets the scan finish; the library can be scanned again.
    // Releasing the hold lets the scan finish; the library can be scanned again.
    f.scheduler.cancel_job(&job.id).await.expect("cancel");
    f.finish(&job.id).await;
    let (fresh, promoted) = f.starter.start(&f.lib.id, "").await.expect("start after");
    assert!(!promoted);
    assert_ne!(fresh.id, job.id);
    f.stop().await;
}

/// The probe handler checks that its work is still needed when it runs (the
/// task may have waited in the queue for a long time) and does nothing when it
/// is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_rechecks_before_running() {
    let f = Fixture::movies().await;
    f.write("Broken (2000).mkv", "xx");
    f.engine.fail("Broken (2000).mkv"); // the scan leaves it unprobed
    f.write("Fine (2001).mkv", "yy");
    f.scan().await;
    f.engine.unfail("Broken (2000).mkv");
    let token = CancellationToken::new();

    async fn run(
        f: &Fixture,
        name: &str,
        task: tasks::Task,
        want: usize,
        token: &CancellationToken,
    ) {
        let before = f.engine.probes();
        super::probe::probe(&f.scanner, task, token)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.engine.probes() - before, want, "{name}");
    }

    run(
        &f,
        "already probed at this version",
        f.probe_task_of("Fine (2001).mkv").await,
        0,
        &token,
    )
    .await;

    let mut gone = f.probe_task_of("Fine (2001).mkv").await;
    gone.payload = Some(serde_json::json!({
        "file_id": "no-such-file",
        "version": "v",
        "path": "x",
    }));
    run(&f, "file row gone", gone, 0, &token).await;

    let broken = f.file("Broken (2000).mkv").await;
    let mut stale = f.probe_task_of("Broken (2000).mkv").await;
    stale.payload = Some(serde_json::json!({
        "file_id": broken.id,
        "version": "an-older-version",
        "path": "x",
    }));
    run(&f, "version superseded", stale, 0, &token).await;
    assert!(f.file("Broken (2000).mkv").await.probed_at.is_zero());

    f.store
        .mark_file_removed(&broken.id, Timestamp::now())
        .await
        .expect("mark removed");
    run(
        &f,
        "file removed",
        f.probe_task_of("Broken (2000).mkv").await,
        0,
        &token,
    )
    .await;
    f.store
        .mark_file_restored(&broken.id)
        .await
        .expect("restore");

    run(
        &f,
        "still needed",
        f.probe_task_of("Broken (2000).mkv").await,
        1,
        &token,
    )
    .await;
    let got = f.file("Broken (2000).mkv").await;
    assert!(!got.probed_at.is_zero());
    assert_eq!(got.container, "matroska");
    let tracks = f.store.list_tracks(&broken.id).await.expect("tracks");
    assert_eq!(tracks.len(), 3);
    f.stop().await;
}

/// `probe_now` probes a file the scan left unprobed and saves the result; a
/// file that already has one is returned without asking the engine; a failure
/// leaves the row unprobed and is remembered for a while, after which the next
/// play tries again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_now() {
    let f = Fixture::movies().await;
    f.write("Broken (2000).mkv", "xx");
    f.engine.fail("Broken (2000).mkv");
    f.write("Fine (2001).mkv", "yy");
    f.scan().await;
    let broken = f.file("Broken (2000).mkv").await;
    let fine = f.file("Fine (2001).mkv").await;

    let before = f.engine.probes();
    assert!(
        super::probe::probe_now(&f.scanner, &broken.id)
            .await
            .is_err(),
        "ProbeNow of a file the engine refuses returned no error"
    );
    assert!(f.file("Broken (2000).mkv").await.probed_at.is_zero());
    assert!(
        super::probe::probe_now(&f.scanner, &broken.id)
            .await
            .is_err(),
        "the remembered failure was not returned"
    );
    assert_eq!(
        f.engine.probes() - before,
        1,
        "the failure was probed again"
    );

    f.engine.unfail("Broken (2000).mkv");
    f.scanner.flights.forget_failures();
    let got = super::probe::probe_now(&f.scanner, &broken.id)
        .await
        .expect("probe now");
    assert!(!got.probed_at.is_zero());
    assert!(!got.media_info.is_empty());
    assert_eq!(got.container, "matroska");
    assert!(!f.file("Broken (2000).mkv").await.probed_at.is_zero());
    let tracks = f.store.list_tracks(&broken.id).await.expect("tracks");
    assert_eq!(tracks.len(), 3);
    let after_broken = f.engine.probes();
    assert_eq!(after_broken - before, 2);

    super::probe::probe_now(&f.scanner, &fine.id)
        .await
        .expect("probe now fine");
    assert_eq!(f.engine.probes(), after_broken);
    f.stop().await;
}

/// A stored probe that an older prober may have got wrong (a 10-bit HEVC file
/// from before Dolby Vision was read) is made again when the file is played.
/// A scan leaves it alone: for an on-demand file every probe costs downloads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_probe_is_made_again_on_play_only() {
    let f = Fixture::movies().await;
    f.write("Old (2000).mkv", "xx");
    f.scan().await;
    let mut old = f.file("Old (2000).mkv").await;
    old.media_info = serde_json::json!({
        "container": "matroska",
        "tracks": [{"type": "video", "codec": "hvc1.2.4.H150.b0", "video": {"hdr": ""}}],
    })
    .to_string();
    f.store
        .save_video_file(&mut old, &mut [])
        .await
        .expect("an old probe");
    let before = f.engine.probes();
    f.scan().await;
    assert_eq!(f.engine.probes(), before, "a scan read the file again");
    for _ in 0..2 {
        let got = super::probe::probe_now(&f.scanner, &old.id)
            .await
            .expect("probe now");
        assert!(moss_catalog::probe::current(&got));
        assert_eq!(f.engine.probes(), before + 1);
    }
    f.stop().await;
}

/// A probe error the parser says is final is permanent: one attempt, no
/// backoff.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_unsupported_format_is_permanent() {
    let f = Fixture::movies().await;
    f.write("Broken (2000).mkv", "xx");
    f.engine.fail("Broken (2000).mkv");
    f.scan().await;

    let job_id = f.last_job_id().await;
    let failed = f
        .scheduler
        .store()
        .job_tasks(&job_id, TaskState::Failed, 0)
        .await
        .expect("failed tasks");
    assert_eq!(failed.len(), 1, "one failed task");
    assert_eq!(failed[0].attempts, 1, "permanent: no retry");
    assert!(!failed[0].retry_at.is_zero(), "an idle retry is due");
    assert_eq!(f.engine.probes(), 1);
    f.stop().await;
}

// --- walk resume ---------------------------------------------------------

/// The removed-files pass uses the scan id kept across the resume: a file the
/// walk saw before the interruption is not flagged, one that vanished from the
/// part still to walk is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removed_files_pass_after_resume() {
    let f = Fixture::movies().await;
    f.walk_tree();
    f.scan().await;
    f.engine.clear_invalidated();

    f.hold_walk_at("B");
    let (job, _) = f.starter.start(&f.lib.id, "").await.expect("start");
    f.until_walked_to("B").await;
    f.scheduler.pause_job(&job.id).await.expect("pause");
    f.until_job_idle(&job.id).await;
    assert_eq!(
        f.pending_walk_tasks(&job.id).await.len(),
        1,
        "the walk did not stop"
    );

    // While paused: one file vanishes from the part not yet walked, one from
    // the part already walked.
    let gone = "D/Delta (2004).mkv";
    let walked = "A/Alpha (2001).mkv";
    for rel in [gone, walked] {
        std::fs::remove_file(f.root.join(rel)).expect("remove");
    }
    f.scheduler.resume_job(&job.id).await.expect("resume");
    let done = f.finish(&job.id).await;
    let result = job_result(f.scheduler.store(), &done)
        .await
        .expect("result");
    // Found counts the three files seen before the pause and C after it; D is
    // gone, and A, stamped before the pause, is left for the next scan.
    expect(
        "resumed",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 4,
            unchanged: 4,
            removed: 1,
            ..Result::default()
        },
    );
    assert!(
        f.file(gone).await.removed(),
        "{gone} was not flagged removed"
    );
    assert!(
        !f.file(walked).await.removed(),
        "{walked} was flagged although the interrupted scan had seen it"
    );
    assert_eq!(
        f.engine.invalidated_since(0),
        vec![f.file(gone).await.id],
        "invalidated"
    );

    // The next scan, with a new id, catches the other one.
    let (result, _) = f.scan().await;
    expect(
        "next scan",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 3,
            unchanged: 3,
            removed: 1,
            ..Result::default()
        },
    );
    assert!(f.file(walked).await.removed());
    f.stop().await;
}

// --- shows ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_show_purges_after_grace_period() {
    let f = Fixture::with_grace(
        moss_catalog::KIND_SHOWS,
        "Shows",
        Some(Duration(24 * HOUR.0)),
    )
    .await;
    const REL: &str = "Show (2020)/Season 1/Show - S01E01.mkv";
    f.write(REL, "aa");
    f.scan().await;
    let file = f.file(REL).await;
    let series = f
        .store
        .find_series(&f.lib.id, "Show", 2020)
        .await
        .expect("series");

    std::fs::remove_file(f.root.join(REL)).expect("remove");
    let (result, _) = f.scan().await;
    expect(
        "removed",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            found: 0,
            removed: 1,
            ..Result::default()
        },
    );

    f.add_clock(Duration(23 * HOUR.0));
    let (result, _) = f.scan().await;
    expect(
        "within grace",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            ..Result::default()
        },
    );
    f.store
        .get_video_file(&file.id)
        .await
        .expect("file purged inside the grace period");

    f.add_clock(Duration(2 * HOUR.0));
    let (result, _) = f.scan().await;
    expect(
        "after grace",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            purged: 1,
            ..Result::default()
        },
    );
    assert!(matches!(
        f.store.get_video_file(&file.id).await,
        Err(moss_catalog::Error::NotFound)
    ));
    // The emptied owner chain goes with the file: no episode, no season, no
    // series.
    assert!(matches!(
        f.store.get_episode(&file.owner_id).await,
        Err(moss_catalog::Error::NotFound)
    ));
    let seasons = f.store.list_seasons(&series.id).await.expect("seasons");
    assert_eq!(seasons.len(), 0);
    assert!(matches!(
        f.store.get_series(&series.id).await,
        Err(moss_catalog::Error::NotFound)
    ));
    f.stop().await;
}

// --- result readers ------------------------------------------------------

// --- the timer -----------------------------------------------------------

struct FakeLister {
    libs: Vec<moss_catalog::Library>,
}

#[async_trait]
impl LibraryLister for FakeLister {
    async fn list_libraries(&self) -> moss_catalog::Result<Vec<moss_catalog::Library>> {
        Ok(self.libs.clone())
    }
}

#[derive(Default)]
struct FakeStarter {
    ids: Mutex<Vec<String>>,
    error_for: Mutex<Vec<String>>,
    busy: std::sync::atomic::AtomicBool,
    start: Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>,
}

impl FakeStarter {
    fn ids(&self) -> Vec<String> {
        self.ids.lock().map(|v| v.clone()).unwrap_or_default()
    }

    fn on_start(&self) -> tokio::sync::mpsc::UnboundedReceiver<String> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        if let Ok(mut start) = self.start.lock() {
            *start = Some(sender);
        }
        receiver
    }
}

#[async_trait]
impl TimedStarter for FakeStarter {
    async fn start_timed(&self, library_id: &str) -> moss_catalog::Result<bool> {
        if let Ok(mut ids) = self.ids.lock() {
            ids.push(library_id.to_string());
        }
        if let Ok(start) = self.start.lock() {
            if let Some(sender) = start.as_ref() {
                let _ = sender.send(library_id.to_string());
            }
        }
        let failed = self
            .error_for
            .lock()
            .map(|ids| ids.iter().any(|id| id == library_id))
            .unwrap_or(false);
        if failed {
            return Err(moss_catalog::Error::Message("boom".to_string()));
        }
        Ok(!self.busy.load(Ordering::SeqCst))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timer_start_stops() {
    let now = Timestamp(1_000_000_000_000);
    let starter = Arc::new(FakeStarter::default());
    let mut receiver = starter.on_start();
    let mut timer = Timer::new(
        Arc::new(FakeLister {
            libs: vec![moss_catalog::Library {
                id: "lib".to_string(),
                scan_interval_s: 60,
                ..moss_catalog::Library::default()
            }],
        }),
        starter.clone(),
    );
    timer.now = Arc::new(move || now);
    timer.tick = Duration(MILLISECOND.0);

    let background = moss_platform::background::Background::new();
    let task = Arc::new(timer).start(&background);
    guard("the timer to start a scan", receiver.recv())
        .await
        .expect("started id");
    background.cancel();
    task.await.expect("the timer ends");

    let before = starter.ids().len();
    tokio::time::sleep(StdDuration::from_millis(20)).await;
    assert_eq!(starter.ids().len(), before, "timer kept running after stop");
}

/// The quality fields one file has, as stored.
async fn quality_of(f: &Fixture, rel: &str) -> (Option<String>, Option<String>, Option<String>) {
    let id = f.file(rel).await.id;
    let row =
        f.db.query("SELECT quality, release_group, quality_source FROM video_files WHERE id = ?")
            .bind(id.as_str())
            .fetch_one(f.db.db())
            .await
            .expect("file row");
    (
        row.get("quality").expect("quality"),
        row.get("release_group").expect("group"),
        row.get("quality_source").expect("source"),
    )
}

/// The scan fills a file's quality fields from its name, and refreshes them
/// when it saves the file again, but never overwrites values from a release
/// or an administrator.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_refreshes_name_quality_but_keeps_release_and_manual() {
    let f = Fixture::movies().await;
    let by_name = "Dune (2021)/Dune.2021.1080p.BluRay.x264-GRP.mkv";
    let imported = "Arrival (2016)/Arrival (2016).mkv";
    let manual = "Heat (1995)/Heat.1995.720p.WEB-DL-AAA.mkv";
    // An import mark gives the imported file its release's values.
    moss_catalog::file_quality::put_import_mark(
        f.db.db(),
        &f.lib.id,
        imported,
        "Arrival.2016.2160p.WEB-DL.DDP5.1-REL",
        None,
        None,
    )
    .await
    .expect("mark");
    f.write(by_name, "aaaa");
    f.write(imported, "bb");
    f.write(manual, "cc");
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 3, "first scan");
    assert_eq!(
        quality_of(&f, by_name).await,
        (
            Some("bluray-1080p".into()),
            Some("GRP".into()),
            Some("name".into())
        )
    );
    assert_eq!(
        quality_of(&f, imported).await,
        (
            Some("webdl-2160p".into()),
            Some("REL".into()),
            Some("release".into())
        )
    );
    let heat = f.file(manual).await;
    f.store
        .set_file_quality(&heat.id, Some("remux-1080p"), None, Some(None))
        .await
        .expect("manual");
    // A stale name value is refreshed when the scan saves the file again.
    f.db.query("UPDATE video_files SET quality = 'sdtv' WHERE rel_path = ?")
        .bind(by_name)
        .execute(f.db.db())
        .await
        .expect("stale");

    // Every file changes on disk, so the scan saves each again.
    f.write(by_name, "aaaaaa");
    f.write(imported, "bbbbbb");
    f.write(manual, "cccccc");
    let (result, _) = f.scan().await;
    assert_eq!(result.found, 3, "second scan");
    assert_eq!(
        quality_of(&f, by_name).await,
        (
            Some("bluray-1080p".into()),
            Some("GRP".into()),
            Some("name".into())
        ),
        "name values are refreshed"
    );
    assert_eq!(
        quality_of(&f, imported).await,
        (
            Some("webdl-2160p".into()),
            Some("REL".into()),
            Some("release".into())
        ),
        "release values are kept"
    );
    assert_eq!(
        quality_of(&f, manual).await,
        (Some("remux-1080p".into()), None, Some("manual".into())),
        "manual values are kept"
    );
}

/// The `imported` history rows of the file at `rel`, oldest first, as
/// `(source_title, grab_id)`.
async fn imported_rows(f: &Fixture, rel: &str) -> Vec<(Option<String>, Option<String>)> {
    let id = f.file(rel).await.id;
    f.db.query(
        "SELECT source_title, grab_id FROM title_history WHERE event = 'imported' \
         AND data LIKE ? ORDER BY created_at, id",
    )
    .bind(format!("%\"file_id\":\"{id}\"%"))
    .fetch_all(f.db.db())
    .await
    .expect("history")
    .iter()
    .map(|r| (r.get("source_title").unwrap(), r.get("grab_id").unwrap()))
    .collect()
}

/// A second import of the same file (the same stream marker or bytes at
/// the same path) leaves the file unchanged on disk, so the scan does not
/// save it; the end of the scan still takes the import mark, writes the
/// `imported` row and keeps the release name on the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reimport_of_an_unchanged_file_writes_the_imported_row() {
    let f = Fixture::movies().await;
    let rel = "Arrival (2016)/Arrival (2016) WEBDL-2160p.mkv";
    let release = "Arrival.2016.2160p.WEB-DL.DDP5.1-REL";
    let mark = |grab: &'static str| {
        let db = f.db.db().clone();
        let lib = f.lib.id.clone();
        async move {
            moss_catalog::file_quality::put_import_mark(&db, &lib, rel, release, Some(grab), None)
                .await
                .expect("mark");
        }
    };
    mark("g1").await;
    f.write(rel, "bb");
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 1, "first scan");
    assert_eq!(
        imported_rows(&f, rel).await,
        vec![(Some(release.to_string()), Some("g1".to_string()))]
    );

    // The same file is imported again: nothing changes on disk.
    mark("g2").await;
    let (result, _) = f.scan().await;
    assert_eq!(result.unchanged, 1, "second scan");
    assert_eq!(
        imported_rows(&f, rel).await,
        vec![
            (Some(release.to_string()), Some("g1".to_string())),
            (Some(release.to_string()), Some("g2".to_string())),
        ]
    );
    let left: i64 =
        f.db.query("SELECT COUNT(*) AS n FROM import_marks")
            .fetch_one(f.db.db())
            .await
            .expect("marks")
            .get("n")
            .expect("n");
    assert_eq!(left, 0, "the mark is taken");
    let row = f
        .db
        .query("SELECT release_title, quality, quality_source FROM video_files WHERE rel_path = ?")
        .bind(rel)
        .fetch_one(f.db.db())
        .await
        .expect("file");
    assert_eq!(
        (
            row.get::<Option<String>>("release_title").unwrap(),
            row.get::<Option<String>>("quality").unwrap(),
            row.get::<Option<String>>("quality_source").unwrap(),
        ),
        (
            Some(release.to_string()),
            Some("webdl-2160p".to_string()),
            Some("release".to_string())
        )
    );
    // A later scan with no new import writes nothing more.
    f.scan().await;
    assert_eq!(imported_rows(&f, rel).await.len(), 2);
    f.stop().await;
}

// --- scan exclusions (title delete) ---------------------------------------

async fn remove(f: &Fixture, kind: moss_catalog::title_remove::TitleKind, id: &str, exclude: bool) {
    moss_catalog::title_remove::remove_title(
        &f.store,
        kind,
        id,
        moss_catalog::title_remove::RemoveOptions {
            delete_files: false,
            exclude,
        },
        "admin",
    )
    .await
    .expect("remove title");
}

#[tokio::test]
async fn rescan_skips_a_series_deleted_with_exclusion() {
    use moss_catalog::title_remove::TitleKind;
    let f = Fixture::shows().await;
    const WIRE: &str = "The Wire (2002)/Season 1/The Wire - S01E01 - The Target.mkv";
    const OTHER: &str = "Other Show/Season 1/other.show.1x01.mkv";
    f.write(WIRE, "aaaa");
    f.write(OTHER, "dd");
    f.scan().await;
    let wire = f
        .store
        .find_series(&f.lib.id, "The Wire", 2002)
        .await
        .expect("the wire");
    remove(&f, TitleKind::Series, &wire.id, true).await;
    assert_eq!(
        f.store.scan_exclusions(&f.lib.id).await.expect("ex"),
        vec!["The Wire (2002)".to_string()]
    );
    // A new episode in the excluded folder is skipped too.
    f.write(
        "The Wire (2002)/Season 2/The Wire - S02E01 - Ebb Tide.mkv",
        "cc",
    );
    let (result, _) = f.scan().await;
    assert_eq!((result.found, result.added), (1, 0), "{result:?}");
    assert!(f
        .store
        .find_series(&f.lib.id, "The Wire", 2002)
        .await
        .is_err());
    f.store
        .find_series(&f.lib.id, "Other Show", 0)
        .await
        .expect("other show");

    // Enabled again, the series comes back with all its files.
    let disabled = f.store.disabled_titles(&f.lib.id).await.expect("disabled");
    assert_eq!(disabled.len(), 1);
    assert_eq!(disabled[0].title, "The Wire");
    f.store
        .remove_exclusions(&f.lib.id, &disabled[0].paths)
        .await
        .expect("enable");
    let (result, _) = f.scan().await;
    assert_eq!((result.found, result.added), (3, 2), "{result:?}");
    f.store
        .find_series(&f.lib.id, "The Wire", 2002)
        .await
        .expect("the wire back");

    // Without exclusion a series comes back.
    let other = f
        .store
        .find_series(&f.lib.id, "Other Show", 0)
        .await
        .expect("other");
    remove(&f, TitleKind::Series, &other.id, false).await;
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 1, "{result:?}");
    f.store
        .find_series(&f.lib.id, "Other Show", 0)
        .await
        .expect("other show back");
}

#[tokio::test]
async fn a_year_less_folder_scans_into_the_series_of_any_year() {
    let f = Fixture::shows().await;
    f.write("Show (2020)/Season 1/Show - S01E01.mkv", "aaaa");
    f.scan().await;
    let dated = f
        .store
        .find_series(&f.lib.id, "Show", 2020)
        .await
        .expect("the dated series");
    f.write("Show/Season 1/Show - S01E02.mkv", "bbbb");
    f.scan().await;
    assert_eq!(f.store.list_series(&f.lib.id).await.unwrap().len(), 1);
    let found = f
        .store
        .find_series(&f.lib.id, "Show", 0)
        .await
        .expect("found without a year");
    assert_eq!(found.id, dated.id);
    let seasons = f.store.list_seasons(&dated.id).await.unwrap();
    let episodes = f.store.list_episodes(&seasons[0].id).await.unwrap();
    assert_eq!(episodes.len(), 2, "{episodes:?}");
}

// --- probe cancellation and single flight (D16) ---------------------------

/// A download that delivers 1 KiB every 5 ms and counts what it delivered.
struct SlowStream {
    pos: u64,
    read: Arc<AtomicUsize>,
    sleep: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
}

impl tokio::io::AsyncRead for SlowStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = &mut *self;
        let sleep = this
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(StdDuration::from_millis(5))));
        std::task::ready!(std::future::Future::poll(sleep.as_mut(), cx));
        this.sleep = None;
        let n = buf.remaining().min(1024);
        buf.put_slice(&vec![0u8; n]);
        this.pos += n as u64;
        this.read.fetch_add(n, Ordering::SeqCst);
        std::task::Poll::Ready(Ok(()))
    }
}

impl tokio::io::AsyncSeek for SlowStream {
    fn start_seek(
        mut self: std::pin::Pin<&mut Self>,
        to: std::io::SeekFrom,
    ) -> std::io::Result<()> {
        if let std::io::SeekFrom::Start(at) = to {
            self.pos = at;
        }
        Ok(())
    }

    fn poll_complete(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        std::task::Poll::Ready(Ok(self.pos))
    }
}

impl moss_vodengine::storage::stream::Stream for SlowStream {}

struct SlowOpener {
    read: Arc<AtomicUsize>,
    runtime: tokio::runtime::Handle,
}

#[async_trait::async_trait]
impl moss_vodengine::storage::stream::Opener for SlowOpener {
    async fn check(
        &self,
        _stream: &moss_vodengine::storage::stream::OnDemand,
    ) -> std::result::Result<(), moss_vodengine::storage::stream::CheckError> {
        Ok(())
    }

    fn open(
        &self,
        _stream: &moss_vodengine::storage::stream::OnDemand,
    ) -> std::result::Result<
        (
            std::pin::Pin<Box<dyn moss_vodengine::storage::stream::Stream>>,
            tokio::runtime::Handle,
        ),
        moss_vodengine::storage::stream::OpenError,
    > {
        let stream = SlowStream {
            pos: 0,
            read: Arc::clone(&self.read),
            sleep: None,
        };
        Ok((Box::pin(stream), self.runtime.clone()))
    }
}

/// An unprobed on-demand file of 1 GiB behind a slow download, and a scanner
/// over the real vod engine that reads it. Returns the read counter.
async fn slow_stream(f: &Fixture) -> (Arc<Scanner>, moss_catalog::VideoFile, Arc<AtomicUsize>) {
    let rel = "Slow (2020).mkv";
    let stream = moss_vodengine::storage::stream::OnDemand::Torrent {
        hash: "abc".into(),
        file: 0,
        size: 1 << 30,
        name: "Slow (2020).mkv".into(),
        client: None,
    };
    f.mark_stream(rel, &stream).await;
    f.engine.fail(rel); // the scan leaves it unprobed
    f.scan().await;
    let file = f.file(rel).await;
    assert!(file.probed_at.is_zero());
    let read = Arc::new(AtomicUsize::new(0));
    let locator = moss_vodengine::storage::local::Fixed::default().with_stream(
        &file.id,
        &f.root.to_string_lossy(),
        rel,
        stream,
    );
    let source =
        moss_vodengine::storage::local::new(Arc::new(locator)).with_opener(Arc::new(SlowOpener {
            read: Arc::clone(&read),
            runtime: tokio::runtime::Handle::current(),
        }));
    let engine = moss_vodengine::adapter::open_engine(moss_vodengine::adapter::EngineOptions {
        source: Arc::new(source),
        ..moss_vodengine::adapter::EngineOptions::default()
    })
    .expect("engine");
    let scanner = Arc::new(Scanner::new(
        Arc::clone(&f.store),
        Arc::new(engine),
        moss_platform::background::Background::new(),
    ));
    (scanner, file, read)
}

/// Fails if the download is still being read: the head read alone (64 KiB)
/// takes over 300 ms, so a probe that was not stopped keeps the count rising.
async fn assert_reads_stopped(read: &AtomicUsize) {
    tokio::time::sleep(StdDuration::from_millis(50)).await;
    let at = read.load(Ordering::SeqCst);
    assert!(at > 0, "the probe never read");
    tokio::time::sleep(StdDuration::from_millis(500)).await;
    assert_eq!(
        read.load(Ordering::SeqCst),
        at,
        "the download kept being read after the probe gave up"
    );
}

/// The playback start's timeout drops the probe; the download stops being
/// read and no probe is left running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_timeout_stops_reading() {
    let f = Fixture::movies().await;
    let (scanner, file, read) = slow_stream(&f).await;
    let prober: Arc<dyn moss_catalog::probe::Prober> = scanner.clone();
    let got = tokio::time::timeout(StdDuration::from_millis(100), prober.probe_now(&file.id)).await;
    assert!(got.is_err(), "the probe finished: {got:?}");
    assert_reads_stopped(&read).await;
    assert_eq!(scanner.flights.len(), 0, "a probe is still running");
    f.stop().await;
}

/// The scheduler cancels a probe task at its timeout; the download stops
/// being read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_task_cancel_stops_reading() {
    let f = Fixture::movies().await;
    let (scanner, file, read) = slow_stream(&f).await;
    let task = tasks::Task {
        payload: Some(serde_json::json!({
            "file_id": file.id,
            "version": file.version,
            "path": file.rel_path,
        })),
        ..tasks::Task::default()
    };
    let token = CancellationToken::new();
    let running = {
        let scanner = Arc::clone(&scanner);
        let token = token.clone();
        tokio::spawn(async move { super::probe::probe(&scanner, task, &token).await })
    };
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    token.cancel();
    let got = guard("the handler to return", running).await.expect("join");
    assert!(got.is_err(), "a cancelled probe succeeded");
    assert_reads_stopped(&read).await;
    assert_eq!(scanner.flights.len(), 0, "a probe is still running");
    f.stop().await;
}

/// Two callers probing the same file version share one engine probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_probes_of_a_file_run_once() {
    let f = Fixture::movies().await;
    f.write("Dune (2021).mkv", "aa");
    f.engine.fail("Dune (2021).mkv");
    f.scan().await;
    f.engine.unfail("Dune (2021).mkv");
    let file = f.file("Dune (2021).mkv").await;
    let before = f.engine.probes();
    let gate = f.engine.gate_probes();

    let spawn = |scanner: Arc<Scanner>, id: String| {
        tokio::spawn(async move { super::probe::probe_now(&scanner, &id).await })
    };
    let key = format!("{}@{}", file.id, file.version);
    let first = spawn(Arc::clone(&f.scanner), file.id.clone());
    f.until_probes(before + 1).await;
    let second = spawn(Arc::clone(&f.scanner), file.id.clone());
    guard(
        "the second caller to join",
        f.scanner
            .flights
            .until(|flights| flights.waiters(&key) == 2),
    )
    .await;
    assert_eq!(f.scanner.flights.len(), 1);
    gate.cancel();
    let a = first.await.expect("join").expect("first probe");
    let b = second.await.expect("join").expect("second probe");
    assert!(!a.probed_at.is_zero() && !b.probed_at.is_zero());
    assert_eq!(
        f.engine.probes() - before,
        1,
        "one engine probe for two callers"
    );
    assert_eq!(f.scanner.flights.len(), 0);
    f.stop().await;
}

/// The caller that started a probe gives up; the probe goes on for the caller
/// still waiting, which gets the result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_outlives_the_caller_that_started_the_probe() {
    let f = Fixture::movies().await;
    f.write("Dune (2021).mkv", "aa");
    f.engine.fail("Dune (2021).mkv");
    f.scan().await;
    f.engine.unfail("Dune (2021).mkv");
    let file = f.file("Dune (2021).mkv").await;
    let before = f.engine.probes();
    let gate = f.engine.gate_probes();
    let key = format!("{}@{}", file.id, file.version);
    let waiters = |n: usize| {
        let key = key.clone();
        let flights = Arc::clone(&f.scanner.flights);
        async move {
            guard(
                &format!("{n} callers to wait for the probe"),
                flights.until(|flights| flights.waiters(&key) == n),
            )
            .await;
        }
    };

    // The leader gives up as a timed-out playback start does: its probe
    // future is dropped. It gives up once the follower has joined.
    let give_up = CancellationToken::new();
    let leader = {
        let scanner = Arc::clone(&f.scanner);
        let id = file.id.clone();
        let give_up = give_up.clone();
        tokio::spawn(async move {
            tokio::select! {
                got = super::probe::probe_now(&scanner, &id) => Some(got),
                _ = give_up.cancelled() => None,
            }
        })
    };
    f.until_probes(before + 1).await;
    waiters(1).await;
    let follower = {
        let scanner = Arc::clone(&f.scanner);
        let id = file.id.clone();
        tokio::spawn(async move { super::probe::probe_now(&scanner, &id).await })
    };
    waiters(2).await;
    give_up.cancel();
    assert!(leader.await.expect("join").is_none(), "the leader gave up");
    assert_eq!(f.scanner.flights.len(), 1, "the probe still runs");
    assert_eq!(f.scanner.flights.waiters(&key), 1, "the follower waits");
    gate.cancel();
    let got = guard("the follower to be answered", follower)
        .await
        .expect("join")
        .expect("follower probe");
    assert!(!got.probed_at.is_zero());
    assert_eq!(f.engine.probes() - before, 1);
    f.stop().await;
}

/// A torrent stream of 58.9 GB.
fn big_stream() -> moss_vodengine::storage::stream::OnDemand {
    moss_vodengine::storage::stream::OnDemand::Torrent {
        hash: "abc".into(),
        file: 0,
        size: 58_900_000_000,
        name: "Night (1968).mkv".into(),
        client: None,
    }
}

/// The `stream_sources` row of file `id`.
async fn stream_of(f: &Fixture, id: &str) -> Option<moss_vodengine::storage::stream::OnDemand> {
    moss_vodengine::storage::stream_sources::get(f.store.db(), id)
        .await
        .expect("stream source")
}

/// The scan adds an on-demand file from its import mark, under the id the
/// mark names, with its stream size and `stream_sources` row; nothing is on
/// disk. The next scan neither sees it as changed nor removes it.
#[tokio::test]
async fn a_stream_mark_adds_an_on_demand_file() {
    let f = Fixture::movies().await;
    let rel = "Night (1968)/Night (1968).mkv";
    let stream = big_stream();
    let id = f.mark_stream(rel, &stream).await;
    let (result, _) = f.scan().await;
    assert_eq!((result.found, result.added), (1, 1), "{result:?}");
    let file = f.file(rel).await;
    assert_eq!(file.id, id);
    assert_eq!(file.size, stream.size() as i64);
    assert_eq!(file.version, stream.version());
    assert!(!file.probed_at.is_zero());
    assert_eq!(stream_of(&f, &id).await, Some(stream));
    assert!(!f.root.join(rel).exists());

    let probes = f.engine.probes();
    let invalidated_before = f.engine.invalidations();
    let (result, _) = f.scan().await;
    expect(
        "again",
        &result,
        Result {
            outcome: OUTCOME_OK.to_string(),
            ..Result::default()
        },
    );
    assert_eq!(
        f.engine.probes(),
        probes,
        "the on-demand file was re-probed"
    );
    assert!(f.engine.invalidated_since(invalidated_before).is_empty());
    let again = f.file(rel).await;
    assert!(!again.removed());
    assert_eq!(again.version, file.version);
    f.stop().await;
}

/// A new stream mark at an on-demand file's path (a re-grab, which keeps the
/// file id) changes the file in place.
#[tokio::test]
async fn a_new_stream_mark_replaces_the_stream() {
    let f = Fixture::movies().await;
    let rel = "Night (1968).mkv";
    let id = f.mark_stream(rel, &big_stream()).await;
    f.scan().await;
    let other = moss_vodengine::storage::stream::OnDemand::Usenet {
        file_id: id.clone(),
        layout_key: "0123456789abcdef01234567".into(),
        size: 4_000_000_000,
        name: "Night.1968.mkv".into(),
        job: Some("job".into()),
        client: None,
    };
    let json = serde_json::to_string(&other).expect("json");
    moss_catalog::file_quality::put_stream_mark(
        f.store.db(),
        &f.lib.id,
        rel,
        "",
        None,
        None,
        moss_catalog::file_quality::StreamMark {
            stream: &json,
            file_id: &id,
        },
    )
    .await
    .expect("mark");
    let (result, _) = f.scan().await;
    assert_eq!(result.updated, 1, "{result:?}");
    let file = f.file(rel).await;
    assert_eq!(file.id, id);
    assert_eq!(file.size, 4_000_000_000);
    assert_eq!(stream_of(&f, &id).await, Some(other));
    f.stop().await;
}

/// A real file that appears at an on-demand file's path takes it over: the
/// file is on disk now and its `stream_sources` row is gone.
#[tokio::test]
async fn a_real_file_replaces_an_on_demand_one() {
    let f = Fixture::movies().await;
    let rel = "Night (1968).mkv";
    let id = f.mark_stream(rel, &big_stream()).await;
    f.scan().await;
    f.write(rel, "real bytes");
    let (result, _) = f.scan().await;
    assert_eq!(result.updated, 1, "{result:?}");
    let file = f.file(rel).await;
    assert_eq!(file.id, id);
    assert_eq!(file.size, "real bytes".len() as i64);
    assert_eq!(stream_of(&f, &id).await, None);
    // Gone from disk, it is removed like any real file (another file keeps
    // the root from looking unmounted).
    f.write("Other (2000).mkv", "other");
    std::fs::remove_file(f.root.join(rel)).expect("remove");
    let (result, _) = f.scan().await;
    assert_eq!(result.removed, 1, "{result:?}");
    f.stop().await;
}

/// A stream mark at the path of a real file is not added: the real file wins.
#[tokio::test]
async fn a_real_file_wins_over_a_stream_mark() {
    let f = Fixture::movies().await;
    let rel = "Night (1968).mkv";
    f.write(rel, "real bytes");
    let id = f.mark_stream(rel, &big_stream()).await;
    let (result, _) = f.scan().await;
    assert_eq!((result.found, result.added), (1, 1), "{result:?}");
    let file = f.file(rel).await;
    assert_ne!(file.id, id);
    assert_eq!(stream_of(&f, &file.id).await, None);
    f.stop().await;
}

// --- title identity ------------------------------------------------------

/// A series row `title` in the fixture's library with TMDB id `tmdb`.
async fn series_with_tmdb(f: &Fixture, title: &str, original: Option<&str>, tmdb: &str) -> String {
    let mut series = moss_catalog::Series {
        library_id: f.lib.id.clone(),
        title: title.to_string(),
        sort_title: title.to_string(),
        original_title: original.unwrap_or_default().to_string(),
        ..moss_catalog::Series::default()
    };
    f.store.create_series(&mut series).await.expect("series");
    f.db.db()
        .query(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, 'tmdb', ?)",
        )
        .bind(moss_catalog::OWNER_SERIES)
        .bind(series.id.as_str())
        .bind(tmdb)
        .execute(f.db.db())
        .await
        .expect("external id");
    series.id
}

/// The series the episode file at `rel` belongs to, and whether that
/// episode has a file (what keeps the wanted search off it).
async fn series_of(f: &Fixture, rel: &str) -> (String, bool) {
    let file = f.file(rel).await;
    assert_eq!(file.owner_kind, moss_catalog::OWNER_EPISODE);
    let row =
        f.db.db()
            .query("SELECT series_id, has_file FROM episodes WHERE id = ?")
            .bind(file.owner_id.as_str())
            .fetch_one(f.db.db())
            .await
            .expect("episode");
    (
        row.get::<String>("series_id").expect("series_id"),
        row.get::<bool>("has_file").expect("has_file"),
    )
}

const REPO_TITLE: &str = "Magic Repo Man: Dumped by My Party";
const REPO_E1: &str = "Magic Repo Man - Dumped by My Party/Season 1/Magic Repo Man - Dumped by My Party - S01E01 - WEBDL-1080p.mkv";
const REPO_E2: &str = "Magic Repo Man - Dumped by My Party/Season 1/Magic Repo Man - Dumped by My Party - S01E02 - WEBDL-1080p.mkv";

/// The naming engine writes `Title: Part` as `Title - Part`: the scan finds
/// the series by its title with the punctuation ignored, scan after scan,
/// and makes no second series (the loop that re-grabbed the episode).
#[tokio::test]
async fn scan_show_finds_a_series_whose_title_the_folder_name_changed() {
    let f = Fixture::shows().await;
    let id = series_with_tmdb(&f, REPO_TITLE, None, "250001").await;
    f.write(REPO_E1, "aa");
    f.scan().await;
    f.write(REPO_E2, "bb");
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 1, "second scan");
    let series = f.store.list_series(&f.lib.id).await.expect("series");
    assert_eq!(series.len(), 1, "{series:?}");
    assert_eq!(series_of(&f, REPO_E1).await, (id.clone(), true));
    assert_eq!(series_of(&f, REPO_E2).await, (id, true));
    f.stop().await;
}

/// A folder named after the series' original title finds it too.
#[tokio::test]
async fn scan_show_finds_a_series_by_its_original_title() {
    let f = Fixture::shows().await;
    let id = series_with_tmdb(&f, "Spirited Show", Some("Sen: to Chihiro"), "250002").await;
    let rel = "Sen to Chihiro/Season 1/Sen to Chihiro - S01E01.mkv";
    f.write(rel, "aa");
    f.scan().await;
    assert_eq!(
        f.store.list_series(&f.lib.id).await.expect("series").len(),
        1
    );
    assert_eq!(series_of(&f, rel).await, (id, true));
    f.stop().await;
}

/// A file an import wrote goes to the series its target named, even in a
/// folder whose name matches no title (a folder a request picked); the rest
/// of that folder follows it.
#[tokio::test]
async fn scan_show_puts_an_imported_file_on_the_series_it_was_imported_for() {
    let f = Fixture::shows().await;
    let id = series_with_tmdb(&f, REPO_TITLE, None, "250001").await;
    // An older series of another title: the mark must not fall back to it.
    series_with_tmdb(&f, "Something Else", None, "999").await;
    let e1 = "Picked Folder/Season 1/Picked Folder - S01E01.mkv";
    let e2 = "Picked Folder/Season 1/Picked Folder - S01E02.mkv";
    let target = serde_json::json!({
        "kind": "episode",
        "library_id": f.lib.id,
        "title": REPO_TITLE,
        "tmdb_id": 250001,
        "season": 1,
        "episodes": [{"number": 1}, {"number": 2}],
    })
    .to_string();
    for rel in [e1, e2] {
        moss_catalog::file_quality::put_import_mark(
            f.db.db(),
            &f.lib.id,
            rel,
            "Magic.Repo.Man.S01E01.1080p.WEB-DL-GRP",
            Some("g1"),
            Some(&target),
        )
        .await
        .expect("mark");
        f.write(rel, "aa");
    }
    f.scan().await;
    let series = f.store.list_series(&f.lib.id).await.expect("series");
    assert_eq!(series.len(), 2, "no series made for the folder: {series:?}");
    assert_eq!(series_of(&f, e1).await, (id.clone(), true));
    assert_eq!(series_of(&f, e2).await, (id, true));
    f.stop().await;
}

/// A film whose title the folder name changed (`Title: Part`) is found, not
/// made again.
#[tokio::test]
async fn scan_movie_finds_a_film_whose_title_the_folder_name_changed() {
    let f = Fixture::movies().await;
    let mut movie = moss_catalog::Movie {
        library_id: f.lib.id.clone(),
        title: "Star Wars: Episode IV".to_string(),
        sort_title: "Star Wars: Episode IV".to_string(),
        year: 1977,
        ..moss_catalog::Movie::default()
    };
    f.store.create_movie(&mut movie).await.expect("movie");
    let rel = "Star Wars - Episode IV (1977)/Star Wars - Episode IV (1977).mkv";
    f.write(rel, "aa");
    f.scan().await;
    assert_eq!(
        f.store.list_movies(&f.lib.id).await.expect("movies").len(),
        1
    );
    let file = f.file(rel).await;
    assert_eq!(file.owner_kind, moss_catalog::OWNER_MOVIE);
    assert_eq!(file.owner_id, movie.id);
    f.stop().await;
}

/// An imported film goes to the movie its target named, whatever its
/// folder is called.
#[tokio::test]
async fn scan_movie_puts_an_imported_file_on_the_film_it_was_imported_for() {
    let f = Fixture::movies().await;
    let mut movie = moss_catalog::Movie {
        library_id: f.lib.id.clone(),
        title: "The Movie".to_string(),
        sort_title: "The Movie".to_string(),
        year: 2021,
        ..moss_catalog::Movie::default()
    };
    f.store.create_movie(&mut movie).await.expect("movie");
    f.db.db()
        .query(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, 'tmdb', '603')",
        )
        .bind(moss_catalog::OWNER_MOVIE)
        .bind(movie.id.as_str())
        .execute(f.db.db())
        .await
        .expect("external id");
    let rel = "My Pick (2021)/My Pick (2021).mkv";
    let target = serde_json::json!({
        "kind": "movie",
        "library_id": f.lib.id,
        "title": "The Movie",
        "tmdb_id": 603,
    })
    .to_string();
    moss_catalog::file_quality::put_import_mark(
        f.db.db(),
        &f.lib.id,
        rel,
        "The.Movie.2021.1080p.WEB-DL-GRP",
        None,
        Some(&target),
    )
    .await
    .expect("mark");
    f.write(rel, "aa");
    f.scan().await;
    assert_eq!(
        f.store.list_movies(&f.lib.id).await.expect("movies").len(),
        1
    );
    assert_eq!(f.file(rel).await.owner_id, movie.id);
    f.stop().await;
}

// --- files a shows library does not take -----------------------------------

/// Video that is no episode is left out of a shows library, and the result
/// says which files and why, instead of an empty library with no word on it.
#[tokio::test]
async fn scan_show_reports_the_files_it_does_not_add() {
    let f = Fixture::shows().await;
    f.write("Clips/ashe_maree_130114_0730_myfreecams.mp4", "aa");
    f.write("Clips/Some Film (2015).mp4", "bb");
    f.write("Show (2020)/Season 1/Show - S01E01.mkv", "cc");
    let (result, _) = f.scan().await;
    assert_eq!(result.found, 3);
    assert_eq!(result.added, 1);
    assert_eq!(result.skipped_total, 2, "{:?}", result.skipped);
    let mut paths: Vec<&str> = result.skipped.iter().map(|s| s.rel_path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        [
            "Clips/Some Film (2015).mp4",
            "Clips/ashe_maree_130114_0730_myfreecams.mp4"
        ]
    );
    assert!(
        result.skipped[0].message.contains("episode number"),
        "{:?}",
        result.skipped
    );
    // Nothing of the clips is a series.
    let series = f.store.list_series(&f.lib.id).await.expect("series");
    assert_eq!(series.len(), 1, "{series:?}");
    f.stop().await;
}

/// A series `title` with the guide's rows: seasons of the sizes in `seasons`,
/// in seasons order, each row with its absolute number and its place in
/// absolute order, as a metadata refresh leaves them.
async fn guided_series(f: &Fixture, title: &str, seasons: &[i64]) -> moss_catalog::Series {
    use moss_catalog::testing::{episode, season, series};
    let show = series(&f.store, &f.lib, title, 0).await;
    let mut target = Vec::new();
    for (s, count) in seasons.iter().enumerate() {
        let row = season(&f.store, &show, s as i64 + 1).await;
        for n in 1..=*count {
            episode(&f.store, &row, n, "").await;
            target.push((s as i64 + 1, n));
        }
    }
    let flat: Vec<(i64, i64)> = (1..=target.len() as i64).map(|n| (1, n)).collect();
    let plan = moss_catalog::Regroup {
        sources: vec![target.clone(), flat.clone()],
        target,
        alternate: flat,
    };
    f.store
        .regroup_episodes(&show.id, &plan, None)
        .await
        .expect("regroup");
    show
}

/// The (season, number) of the episode that owns the file at `rel`.
async fn owner_place(f: &Fixture, rel: &str) -> (i64, i64) {
    let row =
        f.db.query(
            "SELECT se.number AS season, e.number FROM video_files v \
             JOIN episodes e ON e.id = v.owner_id JOIN seasons se ON se.id = e.season_id \
             WHERE v.rel_path = ?",
        )
        .bind(rel)
        .fetch_one(f.db.db())
        .await
        .expect("file owner");
    (row.get("season").unwrap(), row.get("number").unwrap())
}

/// A file named by absolute number in a season folder (Sonarr's anime
/// naming) belongs to the guide episode of that absolute number, when its
/// season and number are not a guide episode and that episode airs in the
/// folder's season. A name that gives its season is taken as it is, and a
/// number the guide has in the folder's season stays there.
#[tokio::test]
async fn scan_show_reads_a_bare_number_in_a_season_folder_against_the_guide() {
    let f = Fixture::shows().await;
    guided_series(&f, "Rin", &[4, 4]).await;
    // Seasons of 2 and 6: 03-05 are both S02E03-E05 and absolute 3-5.
    guided_series(&f, "Long", &[2, 6]).await;
    let rin = [
        ("Rin/Season 2/Rin - 005 - Express Delivery.mkv", (2, 1)),
        ("Rin/Season 2/Rin - 006 - Fragile.mkv", (2, 2)),
        ("Rin/Season 2/Rin - 007 - Lost in Transit.mkv", (2, 3)),
        // No episode 9: a row of its own, as before.
        ("Rin/Season 2/Rin - 009 - Unlisted.mkv", (2, 9)),
        // Never read as absolute 6 (S02E02).
        ("Rin/Season 2/Rin - S02E06.mkv", (2, 6)),
        ("Long/Season 2/Long - 03.mkv", (2, 3)),
        ("Long/Season 2/Long - 04.mkv", (2, 4)),
        ("Long/Season 2/Long - 05.mkv", (2, 5)),
    ];
    for (rel, _) in rin {
        f.write(rel, "aa");
    }
    let (result, _) = f.scan().await;
    assert_eq!(result.added, rin.len() as i64, "{:?}", result.skipped);
    for (rel, place) in rin {
        assert_eq!(owner_place(&f, rel).await, place, "{rel}");
    }
    f.stop().await;
}

/// Files that carry only a number are episodes when the folder holds a run of
/// them, in batches too: the run is read over the whole folder.
#[tokio::test]
async fn scan_show_takes_a_run_of_numbered_files_as_episodes() {
    let f = Fixture::shows().await;
    for n in 1..=4 {
        f.write(&format!("Frieren/[Grp] Frieren - {n:02} [1080p].mkv"), "aa");
    }
    f.write("Frieren/readme.mkv", "zz");
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 4, "{:?}", result.skipped);
    assert_eq!(result.skipped_total, 1);
    let series = f.store.list_series(&f.lib.id).await.expect("series");
    assert_eq!(series.len(), 1, "{series:?}");
    assert_eq!(series[0].title, "Frieren");
    f.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_waits_until_a_title_is_moved() {
    let f = Fixture::movies().await;
    f.write("Dune (2021)/Dune (2021).mkv", "aaaa");
    let (mover, _) = f
        .scheduler
        .start_job(
            &tasks::NewJob {
                kind: "title-move".to_string(),
                key: "movie:m1".to_string(),
                subject: None,
                priority: Priority::Requested,
                created_by: String::new(),
                params: None,
            },
            vec![tasks::NewTask::new(KIND_TITLE_MOVE, "movie:m1")],
        )
        .await
        .expect("start the move");
    let (scan, _) = f.starter.start(&f.lib.id, "").await.expect("start scan");
    tokio::time::sleep(StdDuration::from_millis(300)).await;
    let walks = |state| {
        let store = f.scheduler.store();
        let id = scan.id.clone();
        async move { store.job_tasks(&id, state, 0).await.expect("tasks").len() }
    };
    assert_eq!(walks(TaskState::Pending).await, 1, "the walk waits");
    f.title_moves.add_permits(1);
    assert_eq!(f.finish(&mover.id).await.state, JobState::Completed);
    assert_eq!(f.finish(&scan.id).await.state, JobState::Completed);
    assert_eq!(f.engine.probes(), 1);
}
