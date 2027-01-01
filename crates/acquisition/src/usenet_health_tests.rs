//! Usenet health checks against the fake NNTP server: schedule, seeding,
//! the two-miss rule and each action, inconclusive checks, the blocklist,
//! playback misses, the request bound, checks that run while a stream is
//! open and the first check queued at import. The admin
//! health-check route and files listing over the same fixture are tested in
//! moss: admin/titles/health_tests.rs.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use serde_json::json;
use tokio::io::AsyncReadExt as _;

use super::blocklist::Blocklist;
use super::usenet_health::*;
use crate::testing::usenet_health::*;
use moss_download::usenet_testkit::{counting_proxy, release, LoopbackServer, ARTICLE};
use moss_download::OnUnhealthy;
use moss_platform::timestamp::Timestamp;
use moss_release::{
    decide, Context, FormatSet, Profile, Propers, Protocol, RejectionCode, Release as Candidate,
    TermSet,
};

// ---- schedule ----

// ---- seeding ----

// ---- checks ----

/// Checks the file twice with segment 5 gone.
async fn two_misses(prefix: &str, action: OnUnhealthy) -> Env {
    let e = env(Setup {
        missing: &[5],
        action,
        ..Setup::new(prefix)
    })
    .await;
    e.health.seed(now()).await.unwrap();
    let first = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(first.state, state::SUSPECT);
    e.health.check(&e.file_id).await.unwrap();
    e
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_blocklist_stops_a_new_grab_of_the_same_release() {
    let e = two_misses("cb", OnUnhealthy::Research).await;
    let blocklist: Vec<_> = Blocklist::new(e.db.db().clone()).blocked().await.unwrap();
    let profile: Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
    }))
    .unwrap();
    let (formats, terms) = (FormatSet::default(), TermSet::default());
    let ctx = Context {
        profile: &profile,
        formats: &formats,
        terms: &terms,
        limits: &[],
        release_limits: Default::default(),
        protocols: Default::default(),
        runtime_minutes: Some(100.0),
        blocklist: &blocklist,
        held: None,
        propers: Propers::default(),
        preferred_protocol: None,
        prefer_indexer_flags: false,
        anime: false,
    };
    let codes = |name: &str| -> Vec<RejectionCode> {
        decide(&ctx, &Candidate::new(name, Protocol::Usenet))
            .rejections
            .iter()
            .map(|r| r.code)
            .collect()
    };
    assert!(codes(TITLE).contains(&RejectionCode::Blocklisted));
    assert!(!codes("The.Movie.2021.1080p.WEB-DL.H.264-OTHER").contains(&RejectionCode::Blocklisted));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_check_keeps_at_most_ten_requests_in_flight() {
    let r = release("cf");
    let nntp = LoopbackServer::start(r.served(&[])).await.unwrap();
    let nntp: &'static LoopbackServer = Box::leak(Box::new(nntp));
    let proxy = counting_proxy(nntp.addr(), StdDuration::from_millis(2)).await;
    // 20 connections × 4 pipelined: the pool alone would allow 80.
    let e = env(Setup {
        port: Some(proxy.addr.port()),
        connections: 20,
        ..Setup::new("cf")
    })
    .await;
    e.health.seed(now()).await.unwrap();
    let h = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(h.state, state::HEALTHY);
    let peak = proxy.peak.load(std::sync::atomic::Ordering::SeqCst);
    assert!((2..=MAX_IN_FLIGHT).contains(&peak), "peak {peak}");

    // The proxy does see more when the bound is raised.
    let proxy = counting_proxy(nntp.addr(), StdDuration::from_millis(2)).await;
    let wide = env(Setup {
        port: Some(proxy.addr.port()),
        connections: 20,
        ..Setup::new("cf")
    })
    .await;
    let health = UsenetHealth::new(
        wide.db.db().clone(),
        Arc::clone(&wide.catalog),
        None,
        &moss_platform::background::Background::new(),
        Arc::clone(&wide.usenet),
    )
    .with_in_flight(60);
    health.seed(now()).await.unwrap();
    health.check(&wide.file_id).await.unwrap();
    let peak = proxy.peak.load(std::sync::atomic::Ordering::SeqCst);
    assert!(peak > MAX_IN_FLIGHT, "peak {peak}");
}

/// Another on-demand client comes first by priority, has every article and
/// would search again; the file's own client lacks one article and removes.
/// The check reads through the file's own downloader and does what its
/// client says.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_health_check_reads_through_the_files_own_client_and_uses_its_on_unhealthy() {
    let e = env(Setup {
        missing: &[5],
        action: OnUnhealthy::Remove,
        ..Setup::new("own")
    })
    .await;
    let clients = crate::clients::store::Store::new(e.db.db().clone());
    let mut own = clients.get_client(CLIENT_ID).await.unwrap();
    own.settings.priority = 2;
    clients
        .update_client(CLIENT_ID, &own.settings, None, Timestamp::now())
        .await
        .unwrap();
    let whole = LoopbackServer::start(e.release.served(&[])).await.unwrap();
    let other = crate::clients::model::ClientSettings {
        name: "Other".into(),
        priority: 1,
        on_unhealthy: Some(OnUnhealthy::Research),
        ..crate::testing::usenet_client(
            "Other",
            crate::clients::model::Mode::OnDemand,
            vec![crate::testing::account(
                "a1",
                "127.0.0.1",
                whole.addr().port(),
                4,
            )],
        )
    };
    clients
        .create_client(
            "other",
            &other,
            &crate::testing::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    crate::downloaders::sync(e.db.db(), &e.usenet)
        .await
        .unwrap();

    e.health.seed(now()).await.unwrap();
    let first = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(first.state, state::SUSPECT);
    e.health.check(&e.file_id).await.unwrap();
    assert_eq!(whole.stat_commands() + whole.body_commands(), 0);

    // Removed and blocklisted, and no search: the own client's `remove`.
    assert!(e.removed().await);
    assert_eq!(e.blocked().await.len(), 1);
    assert!(e.searches.0.lock().unwrap().is_empty());
    let events = e.events().await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["action"], "remove");
}

// ---- stream signals ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_job_checks_a_file_while_a_stream_is_open() {
    let e = env(Setup::new("cy")).await;
    e.health.seed(now()).await.unwrap();
    let open = e.downloader.activity();
    assert!(e.downloader.busy());
    let result = e.health.tick(BUDGET, &|_| {}).await.unwrap();
    assert_eq!(result.checked, 1, "{result:?}");
    assert_eq!(result.healthy, 1, "{result:?}");
    assert_eq!(result.left, 0);
    assert_eq!(e.row().await.unwrap().state, state::HEALTHY);
    drop(open);
}

/// The check shares the connections with a stream that is reading: both end,
/// and the stream gets every byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_check_and_a_stream_read_side_by_side() {
    let e = env(Setup::new("cz")).await;
    e.health.seed(now()).await.unwrap();
    let mut reader = e
        .downloader
        .open_stored(&e.layout, &e.release.files[0].name, None)
        .unwrap();
    let mut first = [0u8; 1];
    reader.read_exact(&mut first).await.unwrap();
    assert!(e.downloader.busy());

    let health = e.health.clone();
    let id = e.file_id.clone();
    let check = tokio::spawn(async move { health.check(&id).await });
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).await.unwrap();
    assert!(rest.len() >= ARTICLE, "the stream read to its end");
    let h = check.await.unwrap().unwrap().unwrap();
    assert_eq!(h.state, state::HEALTHY);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_counts_as_open_from_its_open_until_dropped() {
    let e = env(Setup::new("co")).await;
    assert!(!e.downloader.busy());
    let mut reader = e
        .downloader
        .open_stored(&e.layout, &e.release.files[0].name, None)
        .unwrap();
    assert!(e.downloader.busy());
    let mut byte = [0u8; 1];
    reader.read_exact(&mut byte).await.unwrap();
    assert!(e.downloader.busy());
    drop(reader);
    assert!(!e.downloader.busy());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_streaming_miss_makes_the_file_due_and_keeps_its_state() {
    let e = env(Setup {
        missing: &[3],
        verify: Some("full"),
        ..Setup::new("cs")
    })
    .await;
    e.health.seed(now()).await.unwrap();
    assert!(e.row().await.unwrap().next_check_at > now() + DAY);

    let mut reader = e
        .downloader
        .open_stored(&e.layout, &e.release.files[0].name, None)
        .unwrap();
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).await.unwrap();
    drop(reader);
    // The missing article reads as zeros.
    assert!(buf[3 * ARTICLE..4 * ARTICLE].iter().all(|b| *b == 0));

    let at = now();
    assert_eq!(drain_misses(e.db.db(), &e.usenet, at).await.unwrap(), 1);
    let row = e.row().await.unwrap();
    assert_eq!(row.next_check_at, at);
    assert_eq!(row.state, state::HEALTHY);
    // Taken once: nothing left to drain.
    assert_eq!(drain_misses(e.db.db(), &e.usenet, at + 1).await.unwrap(), 0);
}

// --- timed runs (question 29 (a)) --------------------------------------------

fn health_scheduler(e: &Env) -> Arc<moss_jobs::tasks::Scheduler> {
    let s = Arc::new(moss_jobs::tasks::Scheduler::new(
        Arc::new(moss_jobs::tasks::Store::new(e.db.db().clone())),
        moss_jobs::tasks::Options::default(),
    ));
    register(&s, &e.health).unwrap();
    s
}

/// No file due: the timer's start creates no job row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_timed_start_with_no_file_due_creates_no_job() {
    let e = env(Setup {
        verify: Some("full"),
        ..Setup::new("ti")
    })
    .await;
    e.health.seed(now()).await.unwrap();
    let s = health_scheduler(&e);
    assert_eq!(start(&s).await.unwrap(), Start::Idle);
    assert!(s.store().list_jobs(&[]).await.unwrap().is_empty());

    // The idle pass still counts as the last run: it checked for work.
    let schedules = moss_jobs::schedules::Registry::new();
    schedules.register(
        SCHEDULE_ID,
        "Usenet Health Check",
        &moss_platform::schedule::Schedule::Every(EVERY),
        true,
    );
    pass(&s, &schedules).await;
    let row = schedules.snapshot().remove(0);
    assert!(row.last_run.is_some(), "{row:?}");
    assert!(s.store().list_jobs(&[]).await.unwrap().is_empty());
}

// --- the first check, queued at import ------------------------------------------

async fn pending_checks(s: &Arc<moss_jobs::tasks::Scheduler>) -> Vec<String> {
    s.store()
        .list_pending()
        .await
        .unwrap()
        .into_iter()
        .filter(|t| t.kind == KIND_CHECK)
        .map(|t| t.key)
        .collect()
}

/// A file that was never checked gets one task; queueing again while it
/// waits adds none; a file imported with a `full` check gets none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_file_gets_one_first_check_task() {
    let e = env(Setup::new("fc")).await;
    e.health.seed(now()).await.unwrap();
    let s = health_scheduler(&e);
    assert_eq!(e.health.queue_first_checks(&s, now()).await.unwrap(), 1);
    assert_eq!(e.health.queue_first_checks(&s, now()).await.unwrap(), 1);
    assert_eq!(pending_checks(&s).await, vec![e.file_id.clone()]);

    let full = env(Setup {
        verify: Some("full"),
        ..Setup::new("fd")
    })
    .await;
    full.health.seed(now()).await.unwrap();
    let s = health_scheduler(&full);
    assert_eq!(full.health.queue_first_checks(&s, now()).await.unwrap(), 0);
    assert!(pending_checks(&s).await.is_empty());
}

/// The task checks the file, with a stream open, and finds the gap: the file
/// is `suspect` and due again in 15 minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_check_task_finds_a_gap_while_a_stream_is_open() {
    let e = env(Setup {
        missing: &[5],
        ..Setup::new("fe")
    })
    .await;
    e.health.seed(now()).await.unwrap();
    let s = health_scheduler(&e);
    assert_eq!(e.health.queue_first_checks(&s, now()).await.unwrap(), 1);
    let open = e.downloader.activity();

    let token = tokio_util::sync::CancellationToken::new();
    let run = {
        let s = Arc::clone(&s);
        let token = token.clone();
        tokio::spawn(async move { s.run(token).await })
    };
    let mut state_now = String::new();
    for _ in 0..400 {
        state_now = e.row().await.unwrap().state;
        if state_now != state::UNKNOWN {
            break;
        }
        tokio::time::sleep(StdDuration::from_millis(25)).await;
    }
    token.cancel();
    let _ = run.await;
    drop(open);
    assert_eq!(state_now, state::SUSPECT);
    let row = e.row().await.unwrap();
    assert!(row.next_check_at <= now() + SUSPECT_RECHECK_MS + 1000);
    assert!(pending_checks(&s).await.is_empty(), "the task is done");
}

/// A file that has a first result is not queued again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_checked_file_is_not_queued_for_a_first_check() {
    let e = env(Setup::new("ff")).await;
    e.health.seed(now()).await.unwrap();
    e.health.check(&e.file_id).await.unwrap();
    let s = health_scheduler(&e);
    assert_eq!(e.health.queue_first_checks(&s, now()).await.unwrap(), 0);
}

/// A file the scan found long ago is left to the timed job, so a library
/// with many unchecked files does not sweep them all at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_old_unchecked_file_is_left_to_the_timed_job() {
    let e = env(Setup::new("fg")).await;
    e.health.seed(now()).await.unwrap();
    e.db.db()
        .query("UPDATE video_files SET added_at = ? WHERE id = ?")
        .bind(now() - NEW_FILE_MS - 60_000)
        .bind(e.file_id.as_str())
        .execute(e.db.db())
        .await
        .unwrap();
    let s = health_scheduler(&e);
    assert_eq!(e.health.queue_first_checks(&s, now()).await.unwrap(), 0);
    // The timed job still checks it.
    let result = e.health.tick(BUDGET, &|_| {}).await.unwrap();
    assert_eq!(result.checked, 1, "{result:?}");
}

/// The first-check task and the timed job both reach a new file: the one that
/// comes second does not count a second miss before the wait is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_automatic_check_waits_for_the_recheck_time() {
    let e = env(Setup {
        missing: &[5],
        action: OnUnhealthy::Research,
        ..Setup::new("fg")
    })
    .await;
    e.health.seed(now()).await.unwrap();
    let listed = due(e.db.db(), now(), 1000).await.unwrap();
    assert_eq!(listed, vec![e.file_id.clone()]);
    let first = e.health.check_if_due(&e.file_id).await.unwrap().unwrap();
    assert_eq!(first.state, state::SUSPECT);
    for id in &listed {
        let h = e.health.check_if_due(id).await.unwrap().unwrap();
        assert_eq!(h.state, state::SUSPECT);
    }
    assert!(
        e.row().await.is_some(),
        "the file is kept until the recheck"
    );
}
