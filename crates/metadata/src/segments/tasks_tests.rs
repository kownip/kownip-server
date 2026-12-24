//! Detection wiring: the feature cache, the governor, planning, the season
//! comparison and the `segments` job on a real scheduler.

use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use super::cache::FeatureCache;
use super::detect::tests::synthetic_season;
use super::detect::{self, extract};
use super::governor::Governor;
use super::scope::LibraryMode;
use super::store::{self};
use super::tasks::{self};
use super::{content_key, Kind, Source};
use moss_jobs::tasks::{self as sched, Governor as _, JobState, Priority, Scheduler};
use moss_platform::db::dbtest::open_test_db;
use moss_platform::schedule::QuietHours;
use moss_platform::schedule::ServerZone;
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND};

const DUR: i64 = 1_320_000;

// ---- features and cache ----

#[test]
fn cache_stores_by_content_key_and_remembers_failures() {
    let dir = tempfile::tempdir().expect("dir");
    let cache = FeatureCache::new(dir.path().join("features"));
    let key = content_key(1000, DUR);
    assert!(!cache.has(&key));
    assert_eq!(cache.load(&key), None);
    let f = synthetic_season(2, &[(5_000, 1_260_000)]).remove(0);
    cache.save(&key, &f).expect("save");
    assert!(cache.has(&key));
    assert_eq!(cache.load(&key), Some(f));
    assert!(!cache.has(&content_key(1001, DUR)));
    let name = cache.path(&key);
    let name = name.file_name().unwrap().to_string_lossy();
    assert_eq!(
        name,
        format!("1000-{DUR}.v{}.bin", detect::FEATURES_VERSION)
    );

    let bad = content_key(5, 6);
    assert!(!cache.failed_recently(&bad));
    cache.mark_failed(&bad, "ffmpeg: broken").expect("mark");
    assert!(cache.failed_recently(&bad));
    assert!(!cache.has(&bad));
}

/// A second pass over a file whose features are stored does not read it:
/// the ffmpeg path is bogus and no error comes back.
#[tokio::test]
async fn ensure_features_reads_a_file_once() {
    let ffmpeg = std::path::Path::new("ffmpeg");
    let ok = std::process::Command::new(ffmpeg)
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("ffmpeg not found; skipped");
        return;
    }
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("t.mkv");
    let made = std::process::Command::new(ffmpeg)
        .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("sine=frequency=440:duration=40")
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=40",
        ])
        .args(["-shortest", "-c:v", "mpeg4", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("ffmpeg");
    assert!(made.success());
    let mut cfg = tasks::Config {
        ffmpeg: ffmpeg.into(),
        decode: extract::Decode::default(),
        cache: FeatureCache::new(dir.path().join("features")),
        params: detect::Params::default(),
        scorer: None,
        new_anytime: true,
        trust_community: false,
        zone: Arc::new(ServerZone::new(chrono_tz::UTC)),
    };
    let key = content_key(7, 40_000);
    let cancel = tokio_util::sync::CancellationToken::new();
    assert!(
        tasks::ensure_features(&cfg, &path, &key, 40_000, None, &cancel)
            .await
            .expect("first")
    );
    assert!(cfg.cache.load(&key).is_some());
    cfg.ffmpeg = "/nonexistent/ffmpeg".into();
    assert!(
        !tasks::ensure_features(&cfg, &path, &key, 40_000, None, &cancel)
            .await
            .expect("second")
    );
}

// ---- governor ----

#[test]
fn governor_closes_only_the_segments_lane() {
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let now = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let gov = {
        let busy = Arc::clone(&busy);
        let now = Arc::clone(&now);
        Governor::new(
            QuietHours::parse("01:00-05:00").unwrap(),
            Arc::new(ServerZone::default()),
            Arc::new(move || {
                busy.load(std::sync::atomic::Ordering::Relaxed)
                    .then_some(Timestamp(i64::MAX))
            }),
        )
        .with_clock(Arc::new(move || {
            Timestamp(now.load(std::sync::atomic::Ordering::Relaxed))
        }))
    };
    let at = |h: i64| now.store(h * 3_600_000, std::sync::atomic::Ordering::Relaxed);
    at(2);
    assert_eq!(
        gov.capacity(sched::LANE_SEGMENTS, 1),
        1,
        "inside quiet hours"
    );
    at(12);
    assert_eq!(gov.capacity(sched::LANE_SEGMENTS, 1), 0, "outside");
    assert_eq!(
        gov.capacity(sched::LANE_SEGMENTS_NOW, 1),
        1,
        "urgent reads ignore the quiet hours"
    );
    assert_eq!(
        gov.capacity(sched::LANE_REREAD, 1),
        1,
        "old files are read at any time"
    );
    assert_eq!(gov.capacity(sched::LANE_DISK, 4), 4, "other lanes pass");
    at(3);
    busy.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(gov.capacity(sched::LANE_SEGMENTS, 1), 0, "playback first");
    assert_eq!(
        gov.capacity(sched::LANE_SEGMENTS_NOW, 1),
        0,
        "playback first, urgent or not"
    );
    assert_eq!(gov.capacity(sched::LANE_REREAD, 1), 0, "playback first");
    assert_eq!(gov.capacity(sched::LANE_CPU, 2), 2);
    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    gov.set_quiet(None);
    at(12);
    assert_eq!(gov.capacity(sched::LANE_SEGMENTS, 1), 1, "no quiet hours");
}

#[test]
fn governor_says_why_a_lane_is_closed_and_until_when() {
    use sched::{Governor as _, Hold, HoldReason};
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hour = |h: i64| Timestamp(h * 3_600_000);
    let now = Arc::new(std::sync::atomic::AtomicI64::new(hour(12).0));
    let gov = {
        let busy = Arc::clone(&busy);
        let now = Arc::clone(&now);
        Governor::new(
            QuietHours::parse("01:00-05:00").unwrap(),
            Arc::new(ServerZone::default()),
            Arc::new(move || {
                busy.load(std::sync::atomic::Ordering::Relaxed)
                    .then_some(Timestamp(i64::MAX))
            }),
        )
        .with_clock(Arc::new(move || {
            Timestamp(now.load(std::sync::atomic::Ordering::Relaxed))
        }))
    };
    let quiet = Some(Hold {
        reason: HoldReason::QuietHours,
        until: Some(hour(25)),
    });
    let playback = Some(Hold {
        reason: HoldReason::Transcoding,
        until: None,
    });
    assert_eq!(gov.hold(sched::LANE_SEGMENTS), quiet);
    assert_eq!(gov.hold(sched::LANE_SEGMENTS_NOW), None);

    busy.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        gov.hold(sched::LANE_SEGMENTS),
        quiet,
        "the end of playback does not open it at noon"
    );
    assert_eq!(gov.hold(sched::LANE_SEGMENTS_NOW), playback);

    now.store(hour(2).0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(gov.hold(sched::LANE_SEGMENTS), playback);
    assert_eq!(gov.hold(sched::LANE_DISK), None, "other lanes pass");

    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(gov.hold(sched::LANE_SEGMENTS), None, "open");
}

#[test]
fn governor_plans_its_next_change() {
    use sched::Governor as _;
    let busy_until = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let gov = {
        let busy_until = Arc::clone(&busy_until);
        Governor::new(
            QuietHours::parse("01:00-05:00").unwrap(),
            Arc::new(ServerZone::default()),
            Arc::new(move || {
                let at = busy_until.load(std::sync::atomic::Ordering::Relaxed);
                (at > 0).then_some(Timestamp(at))
            }),
        )
    };
    let hour = |h: i64| Timestamp(h * 3_600_000);
    assert_eq!(
        gov.next_change(hour(2)),
        Some(hour(5)),
        "the quiet hours end"
    );
    assert_eq!(
        gov.next_change(hour(12)),
        Some(hour(25)),
        "they start the next day"
    );
    busy_until.store(hour(13).0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        gov.next_change(hour(12)),
        Some(hour(13)),
        "playback ends first"
    );
    gov.set_quiet(None);
    busy_until.store(0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        gov.next_change(hour(12)),
        None,
        "nothing changes on the clock"
    );
}

// ---- planning and comparing ----

// ---- the job ----

pub(super) async fn seed_season(db: &moss_platform::db::Db, n: i64) {
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'TV', 'shows', '/media/tv', 0)",
        "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at) VALUES ('ser', 'lib', 'Show', 'show', 0, 0)",
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES ('sea', 'ser', 1, 0, 0)",
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES ('sp', 'ser', 0, 0, 0)",
    ] {
        db.execute(sql).await.unwrap();
    }
    for i in 1..=n {
        db.query(
            "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) \
             VALUES (?, 'sea', 'ser', ?, 'Ep', 0, 0)",
        )
        .bind(format!("ep{i}"))
        .bind(i)
        .execute(db)
        .await
        .unwrap();
        db.query(
            "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, \
             version, duration_ms, added_at) VALUES (?, 'episode', ?, 'lib', ?, ?, 0, 'v1', ?, 0)",
        )
        .bind(format!("f{i}"))
        .bind(format!("ep{i}"))
        .bind(format!("Show/S01E0{i}.mkv"))
        .bind(1000 + i)
        .bind(DUR)
        .execute(db)
        .await
        .unwrap();
    }
    // A special: never compared.
    db.execute(
        "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) \
         VALUES ('sp1', 'sp', 'ser', 1, 'Special', 0, 0)",
    )
    .await
    .unwrap();
    db.execute(
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, \
         version, duration_ms, added_at) VALUES ('fsp', 'episode', 'sp1', 'lib', 'Show/S00E01.mkv', 9, 0, 'v1', 1320000, 0)",
    )
    .await
    .unwrap();
}

pub(super) async fn wait_job(s: &Scheduler, id: &str) -> sched::Job {
    let deadline = Instant::now() + StdDuration::from_secs(20);
    loop {
        let job = s.store().get_job(id).await.expect("job");
        if !job.state.active() {
            return job;
        }
        assert!(Instant::now() < deadline, "job is {:?}", job.state);
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }
}

/// With every file's features stored, a plan needs no ffmpeg: the job
/// compares the season, writes fingerprint candidates, resolves the files and
/// records the run; a second plan finds nothing to do.
#[tokio::test]
async fn job_compares_a_stored_season_and_resolves_it() {
    let db = open_test_db().await;
    seed_season(&db, 3).await;
    let dir = tempfile::tempdir().expect("dir");
    let cache = FeatureCache::new(dir.path());
    let feats = synthetic_season(
        5,
        &[(30_000, 1_250_000), (95_000, 1_240_000), (5_000, 1_260_000)],
    );
    for (i, f) in feats.iter().enumerate() {
        cache
            .save(&content_key(1001 + i as i64, DUR), f)
            .expect("save");
    }
    let scheduler = Arc::new(Scheduler::new(
        Arc::new(sched::Store::new(db.db().clone())),
        sched::Options {
            flush_interval: Duration(10 * MILLISECOND.0),
            procs: 4,
            ..sched::Options::default()
        },
    ));
    let t = tasks::register(
        &scheduler,
        db.db().clone(),
        tasks::Config {
            ffmpeg: "/nonexistent/ffmpeg".into(),
            decode: extract::Decode::default(),
            cache,
            params: detect::Params::default(),
            scorer: None,
            new_anytime: true,
            trust_community: false,
            zone: Arc::new(ServerZone::new(chrono_tz::UTC)),
        },
    )
    .expect("register");
    let cancel = tokio_util::sync::CancellationToken::new();
    let running = Arc::clone(&scheduler);
    let token = cancel.clone();
    let handle = tokio::spawn(async move {
        let _ = running.run(token).await;
    });

    let (job, _) = t
        .start_library("lib", Priority::Requested, "")
        .await
        .expect("start");
    let job = wait_job(&scheduler, &job.id).await;
    assert_eq!(job.state, JobState::Completed, "{job:?}");
    for (i, intro_at) in [(1, 30_000), (2, 95_000), (3, 5_000)] {
        let segs = store::resolve_file(&db, &format!("f{i}")).await.unwrap();
        let intro = segs
            .iter()
            .find(|s| s.kind == Kind::Intro)
            .unwrap_or_else(|| panic!("f{i}: no intro in {segs:?}"));
        assert!(
            (intro.start_ms - intro_at).abs() <= 1_000,
            "f{i}: {intro:?}"
        );
        assert_eq!(intro.source, Source::Fingerprint);
    }
    assert!(store::season_run(&db, "sea").await.unwrap().is_some());
    // The job says what it found, not only how many tasks ran.
    let found: tasks::FoundCounts =
        serde_json::from_str(job.result.as_ref().expect("result").get()).expect("found counts");
    assert_eq!((found.files, found.with_segments), (3, 3), "{found:?}");
    assert!(found.segments >= 3, "{found:?}");
    assert!(
        store::season_run(&db, "sp").await.unwrap().is_none(),
        "specials are skipped"
    );

    // Nothing changed: the second job only plans.
    let (again, _) = t
        .start_library("lib", Priority::Requested, "")
        .await
        .expect("start");
    let again = wait_job(&scheduler, &again.id).await;
    assert_eq!(again.state, JobState::Completed);
    assert_eq!(again.tasks_total, 1, "only the plan ran: {again:?}");

    // "Detect now" compares the season again although nothing changed, and
    // ignores scope (the library is off).
    super::scope::set_library(&db, "lib", LibraryMode::Off, None)
        .await
        .unwrap();
    let (now, _) = t
        .detect_now(&tasks::Target::Series("ser".into()), None, "admin")
        .await
        .expect("detect now");
    let now = wait_job(&scheduler, &now.id).await;
    assert_eq!(now.state, JobState::Completed, "{now:?}");
    assert_eq!(now.tasks_total, 2, "plan_now and one compare: {now:?}");

    // The library is off: a plan queues nothing.
    let (off, _) = t
        .start_library("lib", Priority::Requested, "")
        .await
        .expect("start");
    let off = wait_job(&scheduler, &off.id).await;
    assert_eq!(off.tasks_total, 1, "{off:?}");

    // The scan hand-off: a scan that finishes after the first look plans the
    // library once (the scanner's after-scan hook runs it).
    let latest = |sched: Arc<Scheduler>| async move {
        sched
            .store()
            .latest_job(tasks::JOB_KIND, "lib")
            .await
            .unwrap()
            .map(|j| j.id)
    };
    let mut seen = std::collections::HashMap::new();
    t.after_scans(&mut seen).await.unwrap();
    assert_eq!(
        latest(Arc::clone(&scheduler)).await,
        Some(off.id.clone()),
        "first look only records"
    );
    moss_catalog::Store::new(db.db().clone())
        .touch_scan("lib", Timestamp::now())
        .await
        .expect("a scan finishes");
    t.after_scans(&mut seen).await.unwrap();
    let planned = latest(Arc::clone(&scheduler)).await.expect("plan");
    assert_ne!(planned, off.id, "a finished scan starts a plan");
    wait_job(&scheduler, &planned).await;
    t.after_scans(&mut seen).await.unwrap();
    assert_eq!(
        latest(Arc::clone(&scheduler)).await,
        Some(planned),
        "no new scan, no new plan"
    );

    scheduler.close().await;
    cancel.cancel();
    handle.abort();
}

// ---- movies ----

/// A movies library with a credits model: the plan detects a movie whose
/// scored features are stored, records the run, and plans nothing more.
#[tokio::test]
async fn job_detects_a_stored_movies_credits() {
    let db = open_test_db().await;
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('mlib', 'Films', 'movies', '/media/films', 0)",
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES ('mov', 'mlib', 'Film', 'film', 0, 0)",
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, \
         version, duration_ms, added_at) VALUES ('mf', 'movie', 'mov', 'mlib', 'Film.mkv', 5000, 0, 'v1', 7200000, 0)",
    ] {
        db.execute(sql).await.unwrap();
    }
    let dir = tempfile::tempdir().expect("dir");
    let cache = FeatureCache::new(dir.path());
    let scorer = super::detect::score::testing::DarkScorer;
    let key = tasks::movie_key(&content_key(5000, 7_200_000), "test-dark-v1");
    cache
        .save(
            &key,
            &super::detect::tests::scored_movie((6_800_000, 7_170_000), "test-dark-v1"),
        )
        .expect("save");
    let scheduler = Arc::new(Scheduler::new(
        Arc::new(sched::Store::new(db.db().clone())),
        sched::Options {
            flush_interval: Duration(10 * MILLISECOND.0),
            procs: 4,
            ..sched::Options::default()
        },
    ));
    let t = tasks::register(
        &scheduler,
        db.db().clone(),
        tasks::Config {
            ffmpeg: "/nonexistent/ffmpeg".into(),
            decode: extract::Decode::default(),
            cache,
            params: detect::Params::default(),
            scorer: Some(Arc::new(scorer)),
            new_anytime: true,
            trust_community: false,
            zone: Arc::new(ServerZone::new(chrono_tz::UTC)),
        },
    )
    .expect("register");
    let cancel = tokio_util::sync::CancellationToken::new();
    let running = Arc::clone(&scheduler);
    let token = cancel.clone();
    let handle = tokio::spawn(async move {
        let _ = running.run(token).await;
    });

    let (job, _) = t
        .start_library("mlib", Priority::Requested, "")
        .await
        .expect("start");
    let job = wait_job(&scheduler, &job.id).await;
    assert_eq!(job.state, JobState::Completed, "{job:?}");
    assert_eq!(job.tasks_total, 2, "plan and one movie compare: {job:?}");
    let segs = store::resolve_file(&db, "mf").await.unwrap();
    let credits = segs
        .iter()
        .find(|s| s.kind == Kind::Credits)
        .unwrap_or_else(|| panic!("no credits in {segs:?}"));
    assert_eq!(
        (credits.start_ms, credits.source),
        (6_800_000, Source::Visual)
    );
    assert_eq!(store::file_run(&db, "mf").await.unwrap(), Some(key));
    let found: tasks::FoundCounts =
        serde_json::from_str(job.result.as_ref().expect("result").get()).expect("found counts");
    assert_eq!((found.files, found.with_segments), (1, 1), "{found:?}");
    assert!(found.segments >= 1, "{found:?}");

    let (again, _) = t
        .start_library("mlib", Priority::Requested, "")
        .await
        .expect("start");
    let again = wait_job(&scheduler, &again.id).await;
    assert_eq!(again.tasks_total, 1, "only the plan ran: {again:?}");

    let (now, _) = t
        .detect_now(&tasks::Target::Movie("mov".into()), None, "admin")
        .await
        .expect("detect now");
    let now = wait_job(&scheduler, &now.id).await;
    assert_eq!(now.state, JobState::Completed, "{now:?}");
    assert_eq!(now.tasks_total, 2, "plan_now and the compare: {now:?}");

    scheduler.close().await;
    cancel.cancel();
    handle.abort();
}

/// Runs a library plan with community intro and credits stored for every
/// file of a five-episode season and features only for the sample (f1, f3,
/// f5). Returns the finished job.
async fn plan_with_community_intros(offset_ms: i64) -> sched::Job {
    let db = open_test_db().await;
    seed_season(&db, 5).await;
    let at = [30_000, 95_000, 5_000, 60_000, 20_000];
    for (i, start) in at.iter().enumerate() {
        let id = format!("f{}", i + 1);
        let key = content_key(1001 + i as i64, DUR);
        let community = [
            super::Candidate::new(
                Source::Introdb,
                Kind::Intro,
                start + offset_ms,
                Some(start + offset_ms + 60_000),
                0.7,
            ),
            super::Candidate::new(Source::Introdb, Kind::Credits, 1_250_000, None, 0.7),
        ];
        store::replace_candidates(&db, &id, &key, Source::Introdb, &community)
            .await
            .unwrap();
    }
    let dir = tempfile::tempdir().expect("dir");
    let cache = FeatureCache::new(dir.path());
    let feats = synthetic_season(5, &at.map(|s| (s, 1_250_000)));
    for i in [0, 2, 4] {
        cache
            .save(&content_key(1001 + i as i64, DUR), &feats[i])
            .expect("save");
    }
    // An ffmpeg that always fails: a read is tried, fails for good, and is
    // counted.
    let ffmpeg = dir.path().join("ffmpeg");
    std::fs::write(&ffmpeg, "#!/bin/sh\nexit 1\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let scheduler = Arc::new(Scheduler::new(
        Arc::new(sched::Store::new(db.db().clone())),
        sched::Options {
            flush_interval: Duration(10 * MILLISECOND.0),
            procs: 4,
            ..sched::Options::default()
        },
    ));
    let t = tasks::register(
        &scheduler,
        db.db().clone(),
        tasks::Config {
            ffmpeg,
            decode: extract::Decode::default(),
            cache,
            params: detect::Params::default(),
            scorer: None,
            new_anytime: true,
            trust_community: true,
            zone: Arc::new(ServerZone::new(chrono_tz::UTC)),
        },
    )
    .expect("register");
    let cancel = tokio_util::sync::CancellationToken::new();
    let running = Arc::clone(&scheduler);
    let token = cancel.clone();
    let handle = tokio::spawn(async move {
        let _ = running.run(token).await;
    });
    let (job, _) = t
        .start_library("lib", Priority::Requested, "")
        .await
        .expect("start");
    let job = wait_job(&scheduler, &job.id).await;
    scheduler.close().await;
    cancel.cancel();
    handle.abort();
    job
}

#[tokio::test]
async fn a_sample_that_disagrees_reads_the_whole_season() {
    let job = plan_with_community_intros(120_000).await;
    assert_eq!(
        (job.tasks_total, job.tasks_failed),
        (4, 2),
        "plan, compare, then reads of f2 and f4 (which fail here): {job:?}"
    );
}

#[tokio::test]
async fn a_detect_now_subject_names_the_title() {
    let db = open_test_db().await;
    seed_season(&db, 2).await;
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('mlib', 'Films', 'movies', '/media/films', 0)",
        "INSERT INTO movies (id, library_id, title, sort_title, year, added_at, updated_at) VALUES ('mov', 'mlib', 'Dune', 'dune', 2021, 0, 0)",
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES ('old', 'mlib', 'Undated', 'undated', 0, 0)",
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, \
         version, duration_ms, added_at) VALUES ('mf', 'movie', 'mov', 'mlib', 'Dune.mkv', 5000, 0, 'v1', 7200000, 0)",
        "INSERT INTO video_file_media (file_id, media_info) VALUES ('mf', '{}')",
    ] {
        db.execute(sql).await.unwrap();
    }
    let subject = |kind: &'static str, id: &'static str| {
        let db = db.clone();
        async move { store::subject(&db, kind, id).await.unwrap() }
    };
    assert_eq!(subject("series", "ser").await.as_deref(), Some("Show"));
    assert_eq!(
        subject("season", "sea").await.as_deref(),
        Some("Show · Season 1")
    );
    assert_eq!(
        subject("season", "sp").await.as_deref(),
        Some("Show · Specials")
    );
    assert_eq!(
        subject("movie", "mov").await.as_deref(),
        Some("Dune (2021)")
    );
    assert_eq!(subject("movie", "old").await.as_deref(), Some("Undated"));
    assert_eq!(
        subject("file", "f2").await.as_deref(),
        Some("Show · S01E02")
    );
    assert_eq!(subject("file", "mf").await.as_deref(), Some("Dune (2021)"));
    assert_eq!(subject("series", "gone").await, None);
    assert_eq!(subject("file", "gone").await, None);
}
