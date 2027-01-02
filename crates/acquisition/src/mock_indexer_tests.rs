//! Searches and the RSS sync against the mock indexer
//! (`kownip_mocks::indexer`), for each way it can answer: what moss lists,
//! grabs, surfaces and pauses. Real time over a real socket; the client's
//! wait is cut to [`WAIT`] so a timeout costs little.

use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use serde_json::json;

use super::grab::{GrabStore, Grabber};
use super::health::{Health, PauseReason, Status, LIMIT_PAUSE};
use super::search::{Outcome, SearchInput, Searcher, SkipReason};
use super::titles::TitleSearch;
use super::wanted::{RssResult, Wanted};
use crate::clients::model::{ClientSettings, IndexerSettings, LimitPeriod};
use crate::clients::store::Store;
use crate::quality::Store as QualityStore;
use kownip_mocks::http::{ok, FakeHttp, Seen};
use kownip_mocks::indexer::{
    CallLimit, Edge, IndexerBehaviour, IndexerTitle, MockIndexer, RunningIndexer,
};
use moss_catalog::{Library, Movie, KIND_MOVIES, TITLE_MOVIE};
use moss_download::indexer::{FetchError, Outbound, Query};
use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::{Duration, Timestamp, SECOND};
use moss_release::Profile;

const KEY: &str = "mock-key";
/// How long the client waits for one indexer call here.
const WAIT: StdDuration = StdDuration::from_millis(300);

struct Env {
    mock: RunningIndexer,
    sab: FakeHttp,
    searcher: Searcher,
    wanted: Wanted,
    health: Health,
    db: dbtest::TestDb,
    _root: tempfile::TempDir,
}

fn indexer_settings(url: &str) -> IndexerSettings {
    IndexerSettings {
        name: "Mock".into(),
        kind: "newznab".into(),
        base_url: url.into(),
        api_path: "/api".into(),
        categories: vec![2000, 5000],
        extra_query: String::new(),
        priority: 25,
        enable_automatic_search: true,
        enable_interactive_search: true,
        minimum_seeders: 1,
        query_limit: None,
        grab_limit: None,
        limit_period: LimitPeriod::Day,
        search_pages: 3,
        cache_minutes: 0,
        download_client_id: None,
        tags: Vec::new(),
        rss: true,
        multi_languages: Vec::new(),
    }
}

fn sab_settings(port: u16) -> ClientSettings {
    ClientSettings {
        name: "SAB".into(),
        kind: "sabnzbd".into(),
        host: "127.0.0.1".into(),
        port,
        use_tls: false,
        url_base: String::new(),
        username: String::new(),
        category: "kownip".into(),
        priority: 1,
        enabled: true,
        remove_completed: true,
        remove_failed: true,
        watch_folder: String::new(),
        completed_folder: String::new(),
        mode: None,
        accounts: Vec::new(),
        speed_limit_bytes_per_second: None,
        active_jobs: None,
        verify: None,
        repair: None,
        on_unhealthy: None,
        paused: false,
        resume_at: None,
        seed_ratio: None,
        seed_minutes: None,
        on_import_failure: None,
        redownload_failed: None,
        tags: Vec::new(),
        path_mappings: Vec::new(),
    }
}

/// One newznab indexer `i1` on the mock, a SABnzbd stand-in, and a wanted
/// film "Batman" (1989, TMDB 268) that the mock lists.
async fn env() -> Env {
    let db = dbtest::open_test_db().await;
    let mock = MockIndexer::new(
        KEY,
        vec![IndexerTitle::movie("Batman", 1989, 268)
            .with_imdb("tt0096895")
            .with_runtime(126)],
        11,
    )
    .start()
    .await;
    let sab = FakeHttp::start(|seen: &Seen| match seen.q("mode") {
        "addfile" | "addurl" => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#),
        _ => ok("{}"),
    })
    .await;
    let store = Store::new(db.db().clone());
    let quality = QualityStore::new(db.db().clone());
    // As an owner sets it up: a dub without the original language scores
    // below the profile's minimum.
    let format: moss_release::CustomFormat = serde_json::from_value(json!({
        "name": "Not the original language",
        "conditions": [{"type": "language", "value": "Original", "negate": true}],
    }))
    .unwrap();
    quality
        .create_format("dub", &format, Timestamp::now())
        .await
        .unwrap();
    let profile: Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [
            {"qualities": ["webdl-720p"], "allowed": true},
            {"qualities": ["webdl-1080p"], "allowed": true},
            {"qualities": ["bluray-1080p"], "allowed": true},
        ],
        "cutoff": 2,
        "upgrade_allowed": true,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
        "scores": [{"format": "dub", "score": -1000}],
    }))
    .unwrap();
    quality
        .create_profile("hd", &profile, Timestamp::now())
        .await
        .unwrap();
    store
        .create_indexer(
            "i1",
            &indexer_settings(&mock.newznab_url()),
            &Secret::new(KEY),
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    store
        .create_client(
            "c1",
            &sab_settings(sab.port),
            &Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let searcher = Searcher::new(
        store.clone(),
        quality,
        Outbound::new().with_max_timeout(WAIT),
    );
    let grabber = Grabber::new(
        store.clone(),
        GrabStore::new(db.db().clone()),
        crate::poll::PollWaker::default(),
    );
    let titles = Arc::new(TitleSearch::new(db.db().clone(), searcher.clone(), grabber));

    // The library and the wanted film.
    let root = tempfile::tempdir().unwrap();
    let catalog = moss_catalog::Store::new(db.db().clone());
    let mut library = Library {
        name: "Films".into(),
        kind: KIND_MOVIES.into(),
        root_path: root.path().to_str().unwrap().into(),
        ..Library::default()
    };
    catalog.create_library(&mut library).await.unwrap();
    store.set_library_profile(&library.id, "hd").await.unwrap();
    let mut movie = Movie {
        library_id: library.id.clone(),
        title: "Batman".into(),
        sort_title: "Batman".into(),
        year: 1989,
        runtime_s: 126 * 60,
        ..Movie::default()
    };
    catalog.create_movie(&mut movie).await.unwrap();
    for (provider, id) in [("tmdb", "268"), ("imdb", "tt0096895")] {
        db.db()
            .query(
                "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, ?, ?)",
            )
            .bind(TITLE_MOVIE)
            .bind(movie.id.as_str())
            .bind(provider)
            .bind(id)
            .execute(db.db())
            .await
            .unwrap();
    }
    db.db()
        .query("UPDATE movies SET monitored = ?, digital_release_date = '2020-01-01' WHERE id = ?")
        .bind(true)
        .bind(movie.id.as_str())
        .execute(db.db())
        .await
        .unwrap();

    Env {
        searcher,
        wanted: Wanted::new(titles),
        health: Health::new(db.db().clone()),
        mock,
        sab,
        db,
        _root: root,
    }
}

impl Env {
    fn behave(&self, behaviour: IndexerBehaviour) {
        self.mock.set_behaviour(behaviour);
    }

    /// An automatic search for the film, or an administrator's.
    async fn search(&self, interactive: bool) -> Outcome {
        let input = SearchInput {
            query: Query::Movie {
                title: "Batman".into(),
                year: Some(1989),
                imdb_id: Some("tt0096895".into()),
                tmdb_id: Some(268),
            },
            profile_id: "hd".into(),
            runtime_minutes: Some(126.0),
            season_episodes: Default::default(),
            original_language: Some("English".into()),
            anime: false,
            interactive,
            blocklist: vec![],
            refresh: false,
            held: None,
            tags: None,
        };
        self.searcher.search(&input).await.unwrap()
    }

    /// Runs the `rss-sync` job's work; its result and warnings.
    async fn rss(&self) -> (RssResult, Vec<String>) {
        let warnings: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = Arc::clone(&warnings);
        let result = self
            .wanted
            .rss(&|_| {}, &move |w| sink.lock().unwrap().push(w))
            .await
            .unwrap();
        let warnings = warnings.lock().unwrap().clone();
        (result, warnings)
    }

    async fn status(&self) -> Status {
        self.health.status("i1").await.unwrap()
    }

    /// Ends the indexer's pause, as if its time had passed.
    async fn pause_over(&self) {
        self.db
            .db()
            .query("UPDATE indexer_status SET paused_until = ? WHERE indexer_id = 'i1'")
            .bind(Timestamp::now().0 - 1)
            .execute(self.db.db())
            .await
            .unwrap();
    }

    fn grabs_sent(&self) -> usize {
        self.sab
            .seen()
            .iter()
            .filter(|s| matches!(s.q("mode"), "addfile" | "addurl"))
            .count()
    }

    fn api_calls(&self) -> u64 {
        self.mock.counters().api_calls()
    }
}

fn near(t: Option<Timestamp>, expected: Timestamp) -> bool {
    t.is_some_and(|t| (t.0 - expected.0).abs() < 10_000)
}

/// What the happy path lists and grabs: every release judged, the traps
/// refused, the best one sent to the client from the NZB the mock serves.
async fn assert_happy(env: &Env) {
    let outcome = env.search(false).await;
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.found.len(), 13);
    for found in &outcome.found {
        let mock = env.mock.release(&found.item.guid).unwrap();
        assert_eq!(found.item.title, mock.name);
        assert_eq!(found.item.size, Some(mock.size));
        assert_eq!(found.item.tmdb_id, Some(268));
        assert_eq!(found.item.imdb_id.as_deref(), Some("tt0096895"));
        let refused_trap = matches!(mock.edge, Some(Edge::SampleOnly | Edge::WrongLanguage));
        if refused_trap || mock.resolution == 480 || mock.resolution == 2160 {
            assert!(!found.accepted(), "{} is refused", mock.name);
        }
    }
    assert!(outcome.found[0].accepted());

    let (rss, warnings) = env.rss().await;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(rss.indexers[0].outcome, "read");
    assert_eq!(rss.items, 13);
    assert_eq!(rss.new_items, 13);
    assert_eq!(rss.grabbed, 1, "{rss:?}");
    assert_eq!(env.grabs_sent(), 1);
    assert_eq!(
        env.mock.counters().downloads,
        1,
        "the NZB came from the mock"
    );
}

#[tokio::test]
async fn the_happy_path_lists_judges_and_grabs() {
    let env = env().await;
    assert_happy(&env).await;
    // A second sync finds nothing new.
    let (rss, _) = env.rss().await;
    assert_eq!((rss.items, rss.new_items, rss.skipped_read), (13, 0, 13));
}

#[tokio::test]
async fn a_slow_indexer_is_read_as_usual() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        latency_ms: 30,
        jitter_ms: 20,
        ..IndexerBehaviour::default()
    });
    assert_happy(&env).await;
}

/// A failure the indexer is to blame for: the RSS sync reports it, the
/// indexer backs off (an automatic search skips it, an administrator's asks
/// and shows the error), and a good answer clears it.
async fn assert_backs_off(env: &Env, error: impl Fn(&FetchError) -> bool) {
    let (rss, warnings) = env.rss().await;
    assert_eq!(rss.indexers[0].outcome, "failed", "{rss:?}");
    let message = rss.indexers[0].message.as_deref().unwrap_or("");
    assert!(message.starts_with("indexer: "), "{message}");
    assert_eq!(warnings.len(), 1);
    assert_eq!(rss.grabbed, 0);
    let status = env.status().await;
    assert_eq!(status.pause_reason, Some(PauseReason::Failing));
    assert_eq!(status.failures, 1);
    assert!(near(
        status.paused_until,
        Timestamp::now().add(super::health::backoff(1))
    ));

    let calls = env.api_calls();
    let outcome = env.search(false).await;
    assert_eq!(outcome.skipped[0].reason, SkipReason::Failing);
    assert_eq!(env.api_calls(), calls, "an automatic search waits");
    let outcome = env.search(true).await;
    assert!(error(&outcome.failures[0].error), "{:?}", outcome.failures);
    assert_eq!(env.status().await.failures, 2);

    env.behave(IndexerBehaviour::default());
    let outcome = env.search(true).await;
    assert_eq!(outcome.found.len(), 13);
    let status = env.status().await;
    assert_eq!(status.failures, 0);
    assert_eq!(
        status.paused(Timestamp::now()),
        None,
        "a good answer ends the back-off"
    );
}

#[tokio::test]
async fn a_timeout_is_reported_and_backed_off() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        timeout_share: 1.0,
        ..IndexerBehaviour::default()
    });
    assert_backs_off(&env, |e| *e == FetchError::Connect("timed out".into())).await;
    assert_eq!(
        env.status().await.last_error.as_deref(),
        Some("indexer: cannot connect: timed out")
    );
    assert_eq!(
        env.status().await.last_error_code.as_deref(),
        Some("connect")
    );
}

#[tokio::test]
async fn server_errors_are_reported_and_backed_off() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        server_error_share: 1.0,
        ..IndexerBehaviour::default()
    });
    assert_backs_off(&env, |e| matches!(e, FetchError::Http(500..=599))).await;
}

#[tokio::test]
async fn malformed_answers_are_reported_and_backed_off() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        malformed_share: 1.0,
        ..IndexerBehaviour::default()
    });
    assert_backs_off(&env, |e| matches!(e, FetchError::Parse(_))).await;
}

/// The indexer said its limit is used up: moss stops asking it, for an
/// automatic search, an administrator's search and the RSS sync alike, until
/// `until`; then it asks again.
async fn assert_waits_until(env: &Env, until: Timestamp) {
    let status = env.status().await;
    assert_eq!(status.pause_reason, Some(PauseReason::Limit));
    assert_eq!(status.failures, 0, "a limit is not a failure");
    assert!(near(status.paused_until, until), "{status:?}");

    let calls = env.api_calls();
    for interactive in [false, true] {
        let outcome = env.search(interactive).await;
        assert!(outcome.failures.is_empty());
        assert_eq!(outcome.skipped[0].reason, SkipReason::IndexerLimit);
        assert!(near(outcome.skipped[0].until, until));
    }
    let (rss, _) = env.rss().await;
    assert_eq!(rss.indexers[0].outcome, "skipped");
    assert_eq!(
        rss.indexers[0].message.as_deref(),
        Some(SkipReason::IndexerLimit.text())
    );
    assert_eq!(env.api_calls(), calls, "not asked while paused");

    env.pause_over().await;
    env.behave(IndexerBehaviour::default());
    let outcome = env.search(false).await;
    assert_eq!(outcome.found.len(), 13);
    assert!(env.api_calls() > calls);
}

#[tokio::test]
async fn a_429_pauses_the_indexer_for_its_retry_after() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 1,
            window_secs: 7200,
        }),
        ..IndexerBehaviour::default()
    });
    // Caps take the one call; the search is refused.
    let outcome = env.search(false).await;
    assert_eq!(
        outcome.failures[0].error,
        FetchError::Limited {
            retry_after: Some(7200)
        }
    );
    assert_eq!(env.mock.counters().rate_limited, 1);
    assert_waits_until(&env, Timestamp::now().add(Duration(7200 * SECOND.0))).await;
}

#[tokio::test]
async fn a_429_on_the_rss_sync_pauses_it_too() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 1,
            window_secs: 600,
        }),
        ..IndexerBehaviour::default()
    });
    let (rss, warnings) = env.rss().await;
    assert_eq!(rss.indexers[0].outcome, "failed");
    assert_eq!(
        rss.indexers[0].message.as_deref(),
        Some("indexer: the request limit is reached")
    );
    assert_eq!(warnings.len(), 1);
    assert_waits_until(&env, Timestamp::now().add(Duration(600 * SECOND.0))).await;
}

#[tokio::test]
async fn a_request_limit_error_pauses_the_indexer_for_the_default_wait() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        request_limit: Some(CallLimit {
            calls: 1,
            window_secs: 3600,
        }),
        ..IndexerBehaviour::default()
    });
    let outcome = env.search(false).await;
    assert_eq!(
        outcome.failures[0].error,
        FetchError::Limited { retry_after: None }
    );
    assert_eq!(env.mock.counters().request_limited, 1);
    assert_waits_until(&env, Timestamp::now().add(LIMIT_PAUSE)).await;
}

#[tokio::test]
async fn an_empty_indexer_lists_nothing_and_is_healthy() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        empty: true,
        ..IndexerBehaviour::default()
    });
    let outcome = env.search(false).await;
    assert!(outcome.found.is_empty() && outcome.failures.is_empty());
    let (rss, warnings) = env.rss().await;
    assert!(warnings.is_empty());
    assert_eq!(
        (rss.indexers[0].outcome.as_str(), rss.items, rss.grabbed),
        ("read", 0, 0)
    );
    assert_eq!(env.status().await, Status::default());
}

#[tokio::test]
async fn a_search_reads_every_page_and_the_rss_sync_the_first() {
    let env = env().await;
    env.behave(IndexerBehaviour {
        page_size: Some(5),
        ..IndexerBehaviour::default()
    });
    let outcome = env.search(false).await;
    assert_eq!(outcome.found.len(), 13);
    assert_eq!(env.mock.counters().requests_for("movie"), 3);
    let (rss, _) = env.rss().await;
    assert_eq!(rss.items, 5);
    assert_eq!(env.mock.counters().requests_for("search"), 1);
}
