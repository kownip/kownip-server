//! Indexer back-off, limits, the result cache and the indexer's own client,
//! against fake feeds and a fake SABnzbd.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use http::StatusCode;
use serde_json::json;

use super::grab::{GrabError, GrabRequest, GrabStore, Grabber};
use super::health::{Health, PauseReason, LIMIT_PAUSE};
use super::search::{SearchInput, Searcher};
use crate::clients::model::{ClientSettings, IndexerSettings, LimitPeriod};
use crate::clients::store::Store;
use crate::quality::Store as QualityStore;
use kownip_mocks::http::{ok, FakeHttp, Reply, Seen};
use moss_download::indexer::Query;
use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::{Duration, Timestamp, SECOND};
use moss_release::{Profile, Protocol};

const GIB: u64 = 1 << 30;
const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid"/>
</searching></caps>"#;
const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#;
const BEST: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";
const NEXT: &str = "The.Movie.2021.720p.WEB-DL.H.264-GRP";

fn results() -> String {
    let item = |title: &str| {
        format!(
            r#"<item><title>{title}</title><guid>{title}</guid><link>https://feed.example/get/{title}</link>
            <pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate><newznab:attr name="size" value="{}"/></item>"#,
            4 * GIB
        )
    };
    format!(
        r#"<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>{}{}</channel></rss>"#,
        item(BEST),
        item(NEXT)
    )
}

/// What the fake indexer does with a search.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Answer,
    Fail,
    TooMany,
    LimitDocument,
}

/// A fake indexer whose search answer is switched by `mode` (0 answer, 1
/// HTTP 500, 2 HTTP 429 with `Retry-After: 120`, 3 Newznab error 500), and
/// that counts every request in `calls`. It also serves `/get/nzb` and acts
/// as SABnzbd on `/api` with `mode=addfile`.
struct Indexer {
    fake: FakeHttp,
    mode: Arc<AtomicU32>,
    calls: Arc<AtomicU32>,
}

impl Indexer {
    async fn start() -> Indexer {
        let mode = Arc::new(AtomicU32::new(0));
        let calls = Arc::new(AtomicU32::new(0));
        let (m, c) = (Arc::clone(&mode), Arc::clone(&calls));
        let fake = FakeHttp::start(move |seen: &Seen| -> Reply {
            if seen.q("mode") == "addfile" {
                return ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#);
            }
            c.fetch_add(1, Ordering::SeqCst);
            let mode = match m.load(Ordering::SeqCst) {
                1 => Mode::Fail,
                2 => Mode::TooMany,
                3 => Mode::LimitDocument,
                _ => Mode::Answer,
            };
            match mode {
                Mode::Fail => (StatusCode::INTERNAL_SERVER_ERROR, vec![], String::new()),
                Mode::TooMany => (
                    StatusCode::TOO_MANY_REQUESTS,
                    vec![("retry-after", "120".into())],
                    String::new(),
                ),
                Mode::LimitDocument => {
                    ok(r#"<error code="500" description="Request limit reached"/>"#)
                }
                Mode::Answer if seen.path == "/get/nzb" => ok(NZB),
                Mode::Answer if seen.q("t") == "caps" => ok(CAPS),
                Mode::Answer => ok(results()),
            }
        })
        .await;
        Indexer { fake, mode, calls }
    }

    fn set(&self, mode: Mode) {
        let n = match mode {
            Mode::Answer => 0,
            Mode::Fail => 1,
            Mode::TooMany => 2,
            Mode::LimitDocument => 3,
        };
        self.mode.store(n, Ordering::SeqCst);
    }

    fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }
}

fn settings(url: &str) -> IndexerSettings {
    IndexerSettings {
        name: "Feed".into(),
        kind: "newznab".into(),
        base_url: url.into(),
        api_path: "/api".into(),
        categories: vec![],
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

fn client(name: &str, port: u16, priority: u8, enabled: bool) -> ClientSettings {
    ClientSettings {
        name: name.into(),
        kind: "sabnzbd".into(),
        host: "127.0.0.1".into(),
        port,
        use_tls: false,
        url_base: String::new(),
        username: String::new(),
        category: "kownip".into(),
        priority,
        enabled,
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

struct Setup {
    indexer: Indexer,
    store: Store,
    searcher: Searcher,
    grabber: Grabber,
    health: Health,
    _db: dbtest::TestDb,
}

/// One indexer `i1` with `settings` changed by `edit`.
async fn setup(edit: impl FnOnce(&mut IndexerSettings)) -> Setup {
    let indexer = Indexer::start().await;
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let quality = QualityStore::new(db.db().clone());
    let profile: Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [
            {"qualities": ["webdl-720p"], "allowed": true},
            {"qualities": ["webdl-1080p"], "allowed": true},
        ],
        "cutoff": 1,
        "upgrade_allowed": true,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    quality
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    let mut s = settings(&indexer.fake.url());
    edit(&mut s);
    store
        .create_indexer("i1", &s, &Secret::new("k"), Some(true), Timestamp::now())
        .await
        .unwrap();
    Setup {
        searcher: Searcher::new(
            store.clone(),
            quality,
            moss_download::indexer::Outbound::new(),
        ),
        grabber: Grabber::new(
            store.clone(),
            GrabStore::new(db.db().clone()),
            crate::poll::PollWaker::default(),
        ),
        health: Health::new(db.db().clone()),
        indexer,
        store,
        _db: db,
    }
}

fn input(interactive: bool) -> SearchInput {
    SearchInput {
        query: Query::Movie {
            title: "The Movie".into(),
            year: Some(2021),
            imdb_id: None,
            tmdb_id: None,
        },
        profile_id: "p1".into(),
        runtime_minutes: Some(100.0),
        season_episodes: Default::default(),
        original_language: None,
        anime: false,
        interactive,
        blocklist: vec![],
        refresh: false,
        held: None,
        tags: None,
    }
}

/// A request for another release (a release being downloaded is refused).
fn grab_request_n(s: &Setup, n: u32) -> GrabRequest {
    let mut r = grab_request(s);
    r.guid = format!("{}-{n}", r.guid);
    r
}

fn grab_request(s: &Setup) -> GrabRequest {
    GrabRequest {
        custom_formats: Vec::new(),
        languages: Vec::new(),
        indexer_id: Some("i1".into()),
        title: BEST.into(),
        guid: BEST.into(),
        protocol: Protocol::Usenet,
        download_url: Some(format!("{}/get/nzb", s.indexer.fake.url())),
        magnet_url: None,
        info_hash: None,
        info_url: None,
        size: Some(4 * GIB),
        quality: Some("webdl-1080p".into()),
        target: None,
    }
}

fn near(t: Option<Timestamp>, expected: Timestamp) -> bool {
    t.is_some_and(|t| (t.0 - expected.0).abs() < 5_000)
}

#[tokio::test]
async fn a_newznab_limit_error_pauses_for_an_hour() {
    let s = setup(|_| {}).await;
    s.indexer.set(Mode::LimitDocument);
    s.searcher.search(&input(false)).await.unwrap();
    let status = s.health.status("i1").await.unwrap();
    assert_eq!(status.pause_reason, Some(PauseReason::Limit));
    assert!(near(status.paused_until, Timestamp::now().add(LIMIT_PAUSE)));
}

#[tokio::test]
async fn a_settings_change_misses_the_cache() {
    let s = setup(|i| i.cache_minutes = 30).await;
    s.searcher.search(&input(false)).await.unwrap();
    let calls = s.indexer.calls();
    let mut changed = s.store.get_indexer("i1").await.unwrap().row.settings;
    changed.categories = vec![2000];
    s.store
        .update_indexer("i1", &changed, None, Some(true), Timestamp::now())
        .await
        .unwrap();
    let outcome = s.searcher.search(&input(false)).await.unwrap();
    assert!(outcome.cached.is_empty());
    assert!(s.indexer.calls() > calls);
}

#[tokio::test]
async fn the_grab_limit_refuses_before_fetching() {
    let s = setup(|i| i.grab_limit = Some(1)).await;
    s.store
        .create_client(
            "c1",
            &client("SAB", s.indexer.fake.port, 1, true),
            &Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    s.grabber.grab(&grab_request(&s)).await.unwrap();
    let calls = s.indexer.calls();
    let err = s.grabber.grab(&grab_request_n(&s, 462)).await.unwrap_err();
    assert!(
        matches!(&err, GrabError::Limited { indexer, until: Some(_), .. } if indexer == "Feed"),
        "{err:?}"
    );
    assert_eq!(s.indexer.calls(), calls, "the file is not fetched");
}

#[tokio::test]
async fn a_download_limit_from_the_indexer_pauses_grabs_only() {
    let s = setup(|_| {}).await;
    s.store
        .create_client(
            "c1",
            &client("SAB", s.indexer.fake.port, 1, true),
            &Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    s.indexer.set(Mode::TooMany);
    let err = s.grabber.grab(&grab_request_n(&s, 483)).await.unwrap_err();
    assert!(matches!(err, GrabError::Limited { .. }), "{err:?}");
    let status = s.health.status("i1").await.unwrap();
    assert!(near(
        status.grabs_paused_until,
        Timestamp::now().add(Duration(120 * SECOND.0))
    ));
    assert_eq!(status.paused(Timestamp::now()), None, "searches go on");

    s.indexer.set(Mode::Answer);
    let calls = s.indexer.calls();
    assert!(matches!(
        s.grabber.grab(&grab_request_n(&s, 495)).await,
        Err(GrabError::Limited { .. })
    ));
    assert_eq!(s.indexer.calls(), calls);
    let outcome = s.searcher.search(&input(false)).await.unwrap();
    assert_eq!(outcome.found.len(), 2);
}

#[tokio::test]
async fn grabs_go_to_the_client_the_indexer_names() {
    let s = setup(|i| i.download_client_id = Some("c2".into())).await;
    let port = s.indexer.fake.port;
    let now = Timestamp::now();
    let key = Secret::new("k");
    s.store
        .create_client("c1", &client("First", port, 1, true), &key, now)
        .await
        .unwrap();
    s.store
        .create_client("c2", &client("Pinned", port, 9, true), &key, now)
        .await
        .unwrap();
    let record = s.grabber.grab(&grab_request(&s)).await.unwrap();
    assert_eq!(record.client_name, "Pinned");

    s.store
        .update_client("c2", &client("Pinned", port, 9, false), None, now)
        .await
        .unwrap();
    let err = s.grabber.grab(&grab_request_n(&s, 524)).await.unwrap_err();
    assert!(
        matches!(&err, GrabError::PinnedClient(m) if m.contains("disabled")),
        "{err:?}"
    );

    s.store.delete_client("c2").await.unwrap();
    let err = s.grabber.grab(&grab_request_n(&s, 531)).await.unwrap_err();
    assert!(
        matches!(&err, GrabError::PinnedClient(m) if m.contains("no longer exists")),
        "{err:?}"
    );
}
