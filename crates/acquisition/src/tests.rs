//! Search tests against fake Newznab and Torznab feeds.

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::search::*;
use crate::clients::model::IndexerSettings;
use crate::clients::store::Store as IndexerStore;
use crate::quality::Store as QualityStore;
use kownip_mocks::http::{closed_port, ok, FakeHttp, Seen};
use moss_download::indexer::Query;
use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::{Blocked, Profile, Protocol};

const GIB: u64 = 1 << 30;

const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid,tmdbid"/>
  <tv-search available="yes" supportedParams="q,tvdbid,season,ep"/>
</searching></caps>"#;

fn item(title: &str, size: u64, extra: &str) -> String {
    format!(
        r#"<item><title>{title}</title><guid>{title}</guid>
        <link>https://feed.example/get/{title}</link>
        <pubDate>Tue, 14 Nov 2023 22:13:20 +0000</pubDate>
        <newznab:attr name="size" value="{size}"/>{extra}</item>"#
    )
}

fn feed(items: &[String]) -> String {
    format!(
        r#"<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>{}</channel></rss>"#,
        items.join("")
    )
}

fn newznab(seen: &Seen) -> kownip_mocks::http::Reply {
    match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok(feed(&[
            item("The.Movie.2021.1080p.WEB-DL.H.264-GRP", 4 * GIB, ""),
            item("The.Movie.2021.CAM-GRP", GIB, ""),
            item("The.Movie.2021.1080p.WEB-DL.H.264-BAD", 4 * GIB, ""),
        ])),
    }
}

fn torznab(seen: &Seen) -> kownip_mocks::http::Reply {
    let seeders = |n: u32| format!(r#"<newznab:attr name="seeders" value="{n}"/>"#);
    match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok(feed(&[
            item(
                "The.Movie.2021.720p.WEB-DL.H.264-SEED",
                2 * GIB,
                &seeders(10),
            ),
            item(
                "The.Movie.2021.720p.WEB-DL.H.264-DEAD",
                2 * GIB,
                &seeders(0),
            ),
        ])),
    }
}

fn profile() -> Profile {
    serde_json::from_value(json!({
        "name": "HD",
        "items": [
            {"qualities": ["webdl-720p"], "allowed": true},
            {"qualities": ["webdl-1080p"], "allowed": true},
        ],
        "cutoff": 1,
        "upgrade_allowed": true,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap()
}

fn settings(name: &str, kind: &str, url: &str) -> IndexerSettings {
    IndexerSettings {
        name: name.into(),
        kind: kind.into(),
        base_url: url.into(),
        api_path: "/api".into(),
        categories: vec![2000],
        extra_query: String::new(),
        priority: 25,
        enable_automatic_search: true,
        enable_interactive_search: true,
        minimum_seeders: 1,
        query_limit: None,
        grab_limit: None,
        limit_period: Default::default(),
        search_pages: 3,
        // Off, so a test that changes the fake indexer between searches
        // sees the change; the cache tests turn it on.
        cache_minutes: 0,
        download_client_id: None,
        tags: Vec::new(),
        rss: true,
        multi_languages: Vec::new(),
    }
}

struct Setup {
    searcher: Searcher,
    indexers: IndexerStore,
    _db: dbtest::TestDb,
}

async fn setup() -> Setup {
    let db = dbtest::open_test_db().await;
    let indexers = IndexerStore::new(db.db().clone());
    let quality = QualityStore::new(db.db().clone());
    quality
        .create_profile("p1", &profile(), Timestamp::now())
        .await
        .unwrap();
    Setup {
        searcher: Searcher::new(
            indexers.clone(),
            quality,
            moss_download::indexer::Outbound::new(),
        ),
        indexers,
        _db: db,
    }
}

fn movie_input() -> SearchInput {
    SearchInput {
        query: Query::Movie {
            title: "The Movie".into(),
            year: Some(2021),
            imdb_id: Some("tt0133093".into()),
            tmdb_id: Some(603),
        },
        profile_id: "p1".into(),
        runtime_minutes: Some(100.0),
        season_episodes: Default::default(),
        original_language: None,
        anime: false,
        interactive: true,
        refresh: false,
        held: None,
        tags: None,
        blocklist: vec![Blocked {
            title: "The.Movie.2021.1080p.WEB-DL.H.264-BAD".into(),
            info_hash: None,
        }],
    }
}

#[tokio::test]
async fn a_search_merges_judges_and_ranks_every_indexer() {
    let nzb = FakeHttp::start(newznab).await;
    let tor = FakeHttp::start(torznab).await;
    let off_calls = Arc::new(Mutex::new(0u32));
    let counter = Arc::clone(&off_calls);
    let off = FakeHttp::start(move |_| {
        *counter.lock().unwrap() += 1;
        ok(CAPS)
    })
    .await;
    let down = closed_port().await;

    let s = setup().await;
    let key = Secret::new("k");
    let now = Timestamp::now();
    s.indexers
        .create_indexer(
            "i1",
            &settings("Usenet", "newznab", &nzb.url()),
            &key,
            Some(true),
            now,
        )
        .await
        .unwrap();
    s.indexers
        .create_indexer(
            "i2",
            &settings("Tracker", "torznab", &tor.url()),
            &key,
            Some(true),
            now,
        )
        .await
        .unwrap();
    s.indexers
        .create_indexer(
            "i3",
            &settings("Down", "newznab", &format!("http://127.0.0.1:{down}")),
            &key,
            Some(true),
            now,
        )
        .await
        .unwrap();
    let mut disabled = settings("Off", "newznab", &off.url());
    disabled.enable_interactive_search = false;
    s.indexers
        .create_indexer("i4", &disabled, &key, Some(true), now)
        .await
        .unwrap();

    let outcome = s.searcher.search(&movie_input()).await.unwrap();
    assert_eq!(outcome.asked, 3, "the disabled indexer is not asked");
    assert_eq!(*off_calls.lock().unwrap(), 0);

    let names: Vec<(&str, Option<usize>)> = outcome
        .found
        .iter()
        .map(|f| (f.item.title.as_str(), f.rank))
        .collect();
    assert_eq!(
        names,
        [
            ("The.Movie.2021.1080p.WEB-DL.H.264-GRP", Some(1)),
            ("The.Movie.2021.720p.WEB-DL.H.264-SEED", Some(2)),
            // Refused ones follow in indexer order (by name: Tracker, Usenet).
            ("The.Movie.2021.720p.WEB-DL.H.264-DEAD", None),
            ("The.Movie.2021.CAM-GRP", None),
            ("The.Movie.2021.1080p.WEB-DL.H.264-BAD", None),
        ]
    );
    let codes = |title: &str| -> Vec<&str> {
        outcome
            .found
            .iter()
            .find(|f| f.item.title == title)
            .unwrap()
            .refusals
            .iter()
            .map(|r| r.code)
            .collect()
    };
    assert_eq!(codes("The.Movie.2021.CAM-GRP"), ["quality_not_allowed"]);
    assert_eq!(
        codes("The.Movie.2021.1080p.WEB-DL.H.264-BAD"),
        ["blocklisted"]
    );
    assert_eq!(
        codes("The.Movie.2021.720p.WEB-DL.H.264-DEAD"),
        [NOT_ENOUGH_SEEDERS]
    );

    let best = &outcome.found[0];
    assert_eq!(best.indexer_id, "i1");
    assert_eq!(best.protocol, Protocol::Usenet);
    assert!(best.release.age_minutes.is_some());
    assert_eq!(outcome.found[1].protocol, Protocol::Torrent);

    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.failures[0].indexer_id, "i3");
    assert!(matches!(
        outcome.failures[0].error,
        moss_download::indexer::FetchError::Connect(_)
    ));

    // The query used the ids the caps allow, and the caps were kept.
    let search = nzb
        .seen()
        .into_iter()
        .find(|r| r.q("t") == "movie")
        .unwrap();
    assert_eq!(search.q("imdbid"), "0133093");
    assert_eq!(search.q("tmdbid"), "603");
    assert_eq!(search.q("cat"), "2000");
    assert!(s.indexers.get_indexer("i1").await.unwrap().caps.is_some());
    assert!(s.indexers.get_indexer("i3").await.unwrap().caps.is_none());

    // A second search does not ask for the caps again.
    s.searcher.search(&movie_input()).await.unwrap();
    let caps_calls = nzb.seen().iter().filter(|r| r.q("t") == "caps").count();
    assert_eq!(caps_calls, 1);
}

#[tokio::test]
async fn an_automatic_search_asks_only_automatic_indexers() {
    let nzb = FakeHttp::start(newznab).await;
    let s = setup().await;
    let mut manual_only = settings("Manual", "newznab", &nzb.url());
    manual_only.enable_automatic_search = false;
    s.indexers
        .create_indexer(
            "i1",
            &manual_only,
            &Secret::new("k"),
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let mut input = movie_input();
    input.interactive = false;
    let outcome = s.searcher.search(&input).await.unwrap();
    assert_eq!(outcome.asked, 0);
    assert!(outcome.found.is_empty());
    assert!(nzb.seen().is_empty());
}

#[tokio::test]
async fn an_indexer_whose_key_does_not_open_is_skipped() {
    let nzb = FakeHttp::start(newznab).await;
    let s = setup().await;
    s.indexers
        .create_indexer(
            "i1",
            &settings("Usenet", "newznab", &nzb.url()),
            &Secret::new("k"),
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    // A damaged sealed value.
    s._db
        .db()
        .query("UPDATE indexers SET secret = ? WHERE id = ?")
        .bind("sealed:v1:AAAA")
        .bind("i1")
        .execute(s._db.db())
        .await
        .unwrap();
    let outcome = s.searcher.search(&movie_input()).await.unwrap();
    assert_eq!(outcome.skipped.len(), 1);
    assert_eq!(outcome.skipped[0].reason, SkipReason::SecretUnreadable);
    assert!(nzb.seen().is_empty(), "not asked with an empty key");
}

// --- grabs -------------------------------------------------------------

mod grabs {
    use super::*;
    use crate::clients::model::ClientSettings;
    use crate::grab::{GrabError, GrabRequest, GrabStore, Grabber};
    use http::StatusCode;
    use moss_download::info_hash_of_file;

    const NZB: &str =
        r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#;
    const TORRENT: &[u8] = b"d8:announce3:url4:infod4:name4:file6:lengthi5eee";
    const MAGNET_HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    /// One fake that is both the indexer (`/get/...`) and the client (SABnzbd
    /// `/api`, qBittorrent `/api/v2/...`).
    fn responder(seen: &Seen) -> kownip_mocks::http::Reply {
        match seen.path.as_str() {
            "/get/nzb" => ok(NZB),
            "/get/html" => ok("<html>please log in</html>"),
            "/get/torrent" => (
                StatusCode::OK,
                vec![],
                String::from_utf8_lossy(TORRENT).into(),
            ),
            "/get/magnet" => (
                StatusCode::FOUND,
                vec![("location", format!("magnet:?xt=urn:btih:{MAGNET_HASH}"))],
                String::new(),
            ),
            "/get/missing" => (StatusCode::NOT_FOUND, vec![], String::new()),
            "/api" => match seen.q("mode") {
                "addfile" | "addurl" => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#),
                _ => ok("{}"),
            },
            "/api/v2/auth/login" => ok("Ok."),
            "/api/v2/torrents/add" => {
                if seen.body_text().contains("refuse-me") {
                    ok("Fails.")
                } else {
                    ok("Ok.")
                }
            }
            _ => (StatusCode::NOT_FOUND, vec![], String::new()),
        }
    }

    fn client(name: &str, kind: &str, port: u16, priority: u8, enabled: bool) -> ClientSettings {
        ClientSettings {
            name: name.into(),
            kind: kind.into(),
            host: "127.0.0.1".into(),
            port,
            use_tls: false,
            url_base: String::new(),
            username: "admin".into(),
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

    struct G {
        grabber: Grabber,
        grabs: GrabStore,
        fake: FakeHttp,
        _db: dbtest::TestDb,
    }

    async fn setup(clients: &[ClientSettings]) -> G {
        let fake = FakeHttp::start(responder).await;
        let db = dbtest::open_test_db().await;
        let store = IndexerStore::new(db.db().clone());
        // The indexer that lists the releases: its base URL is the fake, so
        // its grab links may reach it on loopback (`indexer::outbound`).
        store
            .create_indexer(
                "i1",
                &settings("Indexer", "newznab", &fake.url()),
                &Secret::new("key"),
                Some(true),
                Timestamp::now(),
            )
            .await
            .unwrap();
        for (n, c) in clients.iter().enumerate() {
            let mut c = c.clone();
            c.port = fake.port;
            store
                .create_client(&format!("c{n}"), &c, &Secret::new("key"), Timestamp::now())
                .await
                .unwrap();
        }
        let grabs = GrabStore::new(db.db().clone());
        let waker = crate::poll::PollWaker::default();
        G {
            grabber: Grabber::new(store, grabs.clone(), waker.clone()),
            grabs,
            fake,
            _db: db,
        }
    }

    fn request(g: &G, protocol: Protocol, path: Option<&str>) -> GrabRequest {
        GrabRequest {
            custom_formats: Vec::new(),
            languages: Vec::new(),
            indexer_id: Some("i1".into()),
            title: "The.Movie.2021.1080p.WEB-DL-GRP".into(),
            guid: "guid-1".into(),
            protocol,
            download_url: path.map(|p| format!("{}{p}", g.fake.url())),
            magnet_url: None,
            info_hash: None,
            info_url: None,
            size: Some(4 * GIB),
            quality: Some("webdl-1080p".into()),
            target: None,
        }
    }

    #[tokio::test]
    async fn a_grab_link_reaches_the_local_network_only_on_the_indexers_base_url() {
        let g = setup(&[client("SAB", "sabnzbd", 0, 1, true)]).await;
        // On the base URL's host and port (127.0.0.1): allowed.
        g.grabber
            .grab(&request(&g, Protocol::Usenet, Some("/get/nzb")))
            .await
            .unwrap();

        // Another port on the same host: refused, nothing fetched.
        let other = FakeHttp::start(responder).await;
        let mut req = request(&g, Protocol::Usenet, None);
        req.guid = "guid-other-port".into();
        req.download_url = Some(format!("{}/get/nzb", other.url()));
        let err = g.grabber.grab(&req).await.unwrap_err();
        assert!(
            matches!(err, GrabError::Fetch(ref m) if m.contains("local network")),
            "{err:?}"
        );
        assert!(other.seen().is_empty(), "the other port saw nothing");

        // The cloud metadata address, and the fake from a grab with no
        // indexer: refused.
        let mut req = request(&g, Protocol::Usenet, None);
        req.guid = "guid-metadata".into();
        req.download_url = Some("http://169.254.169.254/latest/meta-data/".into());
        let err = g.grabber.grab(&req).await.unwrap_err();
        assert!(matches!(err, GrabError::Fetch(_)), "{err:?}");
        let mut req = request(&g, Protocol::Usenet, Some("/get/nzb"));
        req.guid = "guid-no-indexer".into();
        req.indexer_id = None;
        let err = g.grabber.grab(&req).await.unwrap_err();
        assert!(
            matches!(err, GrabError::Fetch(ref m) if m.contains("local network")),
            "{err:?}"
        );
        assert_eq!(
            g.grabs.list(10).await.unwrap().len(),
            1,
            "only the first grab"
        );
    }

    #[tokio::test]
    async fn a_torrent_grab_sends_the_file_and_keeps_its_hash() {
        let g = setup(&[client("qB", "qbittorrent", 0, 1, true)]).await;
        let record = g
            .grabber
            .grab(&request(&g, Protocol::Torrent, Some("/get/torrent")))
            .await
            .unwrap();
        let hash = info_hash_of_file(TORRENT).unwrap();
        assert_eq!(record.client_item_id, hash);
        assert_eq!(record.info_hash.as_deref(), Some(hash.as_str()));
    }

    #[tokio::test]
    async fn a_link_that_redirects_to_a_magnet_sends_the_magnet() {
        let g = setup(&[client("qB", "qbittorrent", 0, 1, true)]).await;
        let record = g
            .grabber
            .grab(&request(&g, Protocol::Torrent, Some("/get/magnet")))
            .await
            .unwrap();
        assert_eq!(record.client_item_id, MAGNET_HASH);
        let add = g
            .fake
            .seen()
            .into_iter()
            .find(|s| s.path == "/api/v2/torrents/add")
            .unwrap();
        assert!(add
            .body_text()
            .contains(&format!("magnet:?xt=urn:btih:{MAGNET_HASH}")));

        // A magnet link with no download link.
        let mut req = request(&g, Protocol::Torrent, None);
        req.magnet_url = Some(format!("magnet:?xt=urn:btih:{MAGNET_HASH}"));
        req.guid = "guid-2".into();
        let record = g.grabber.grab(&req).await.unwrap();
        assert_eq!(record.client_item_id, MAGNET_HASH);
    }
}

// --- imports and polls ---------------------------------------------------

mod imports {
    use std::collections::HashMap;
    use std::path::Path;

    use super::*;
    use crate::blocklist::Blocklist;
    use crate::clients::model::ClientSettings;
    use crate::grab::{state, GrabRecord, GrabStore};
    use crate::import::{
        ImportError, Importer, Libraries, LibraryRoot, ScanTrigger, Target, TargetEpisode,
    };
    use crate::naming::Store as NamingStore;
    use crate::poll::{Poller, LOST_AFTER};
    use async_trait::async_trait;

    struct FakeLibraries(HashMap<String, LibraryRoot>);

    #[async_trait]
    impl Libraries for FakeLibraries {
        async fn library_root(&self, id: &str) -> Result<Option<LibraryRoot>, String> {
            Ok(self.0.get(id).cloned())
        }
    }

    #[derive(Default)]
    struct Scans(Mutex<Vec<String>>);

    #[async_trait]
    impl ScanTrigger for Scans {
        async fn scan(&self, library_id: &str) {
            self.0.lock().unwrap().push(library_id.to_string());
        }
    }

    struct I {
        importer: Importer,
        movies: tempfile::TempDir,
        shows: tempfile::TempDir,
        downloads: tempfile::TempDir,
        db: dbtest::TestDb,
    }

    async fn setup() -> I {
        let db = dbtest::open_test_db().await;
        let movies = tempfile::tempdir().unwrap();
        let shows = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let libraries = FakeLibraries(HashMap::from([
            (
                "lm".to_string(),
                LibraryRoot {
                    root_path: movies.path().to_str().unwrap().into(),
                    kind: "movies".into(),
                },
            ),
            (
                "ls".to_string(),
                LibraryRoot {
                    root_path: shows.path().to_str().unwrap().into(),
                    kind: "shows".into(),
                },
            ),
        ]));
        let scans = Arc::new(Scans::default());
        let importer = Importer::new(
            Arc::new(libraries),
            NamingStore::new(db.db().clone()),
            QualityStore::new(db.db().clone()),
            Some(Arc::clone(&scans) as Arc<dyn ScanTrigger>),
        );
        I {
            importer,
            movies,
            shows,
            downloads,
            db,
        }
    }

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, crate::testing::video_bytes(bytes)).unwrap();
    }

    fn files_under(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else {
                    out.push(
                        e.path()
                            .strip_prefix(root)
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_string(),
                    );
                }
            }
        }
        out.sort();
        out
    }

    fn movie_target() -> Target {
        Target::Movie {
            title_id: None,
            library_id: "lm".into(),
            title: "The Movie".into(),
            year: Some(2021),
            imdb_id: Some("tt0133093".into()),
            tmdb_id: Some(603),
            folder: None,
            tags: Vec::new(),
            client_id: None,
        }
    }

    const MOVIE_RELEASE: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";

    #[tokio::test]
    async fn a_file_in_the_way_is_replaced_only_by_an_equal_or_better_release() {
        let i = setup().await;
        QualityStore::new(i.db.db().clone())
            .create_profile("p1", &profile(), Timestamp::now())
            .await
            .unwrap();
        i.db.db()
            .query(
                "INSERT INTO libraries (id, name, kind, root_path, created_at) \
                 VALUES ('lm', 'Films', 'movies', ?, 1)",
            )
            .bind(i.movies.path().to_str().unwrap())
            .execute(i.db.db())
            .await
            .unwrap();
        // A name without the quality, so every release lands on one path.
        let naming = NamingStore::new(i.db.db().clone());
        let mut config = naming.get().await.unwrap();
        config.movie_file = "{Movie Title} ({Release Year})".into();
        naming.put(&config, Timestamp::now()).await.unwrap();
        let importer = i.importer.clone().with_marks(i.db.db().clone());
        let import =
            |dir: &str, release: &'static str, bytes: usize, grab: Option<&'static str>| {
                let job = i.downloads.path().join(dir);
                write(&job.join("abc123.mkv"), bytes);
                let importer = importer.clone();
                async move {
                    importer
                        .import_grab(
                            Some(&movie_target()),
                            job.to_str().unwrap(),
                            release,
                            Protocol::Torrent,
                            grab,
                            false,
                        )
                        .await
                        .unwrap()
                }
            };
        let path = i
            .movies
            .path()
            .join("The Movie (2021)/The Movie (2021).mkv");
        let size = || std::fs::metadata(&path).unwrap().len();

        let first = import("a", MOVIE_RELEASE, 4000, None).await;
        assert_eq!(first.files, std::slice::from_ref(&path));

        // A worse release (720p under a profile that ranks 1080p higher)
        // leaves the better file alone.
        let worse = import("b", "The.Movie.2021.720p.WEB-DL.H.264-GRP", 3000, None).await;
        assert!(worse.files.is_empty());
        assert_eq!(worse.kept, std::slice::from_ref(&path));
        assert_eq!(size(), 4000);

        // A proper of the same quality ranks better: it replaces the file
        // through a temporary name.
        let better = import(
            "c",
            "The.Movie.2021.1080p.WEB-DL.PROPER.H.264-GRP",
            5000,
            None,
        )
        .await;
        assert_eq!(better.files, std::slice::from_ref(&path));
        assert!(better.kept.is_empty());
        assert_eq!(size(), 5000);
        assert_eq!(
            files_under(i.movies.path()).len(),
            1,
            "no temporary file is left"
        );

        // An administrator's pick always replaces, even a worse release.
        i.db.db()
            .query(
                "INSERT INTO title_history (id, title_kind, title_id, event, grab_id, data, created_at) \
                 VALUES ('h1', 'movie', 'm1', 'grabbed', 'g_manual', '{\"manual\":true}', 1)",
            )
            .execute(i.db.db())
            .await
            .unwrap();
        let picked = import(
            "d",
            "The.Movie.2021.720p.WEB-DL.H.264-GRP",
            3000,
            Some("g_manual"),
        )
        .await;
        assert_eq!(picked.files, std::slice::from_ref(&path));
        assert_eq!(size(), 3000);
    }

    fn anime_target(season: u32, episodes: Vec<TargetEpisode>) -> Target {
        Target::Episode {
            title_id: None,
            library_id: "ls".into(),
            title: "Jujutsu Kaisen".into(),
            year: Some(2020),
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: Some(377543),
            season,
            episodes,
            folder: None,
            tags: Vec::new(),
            client_id: None,
        }
    }

    fn tep(number: u32, title: &str, absolute: Option<u32>) -> TargetEpisode {
        TargetEpisode {
            id: None,
            number,
            season: None,
            title: title.into(),
            absolute,
            alt: None,
        }
    }

    /// Libraries whose show has specials (season 0).
    struct WithSpecials(HashMap<String, LibraryRoot>, Vec<(u32, String)>);

    #[async_trait]
    impl Libraries for WithSpecials {
        async fn library_root(&self, id: &str) -> Result<Option<LibraryRoot>, String> {
            Ok(self.0.get(id).cloned())
        }
        async fn specials(&self, _target: &Target) -> Result<Vec<(u32, String)>, String> {
            Ok(self.1.clone())
        }
    }

    #[tokio::test]
    async fn a_pack_leaves_out_extras_and_maps_half_episodes_to_specials() {
        let i = setup().await;
        let importer = Importer::new(
            Arc::new(WithSpecials(
                HashMap::from([(
                    "ls".to_string(),
                    LibraryRoot {
                        root_path: i.shows.path().to_str().unwrap().into(),
                        kind: "shows".into(),
                    },
                )]),
                vec![(1, "Recap Special".into()), (2, "Beach Episode".into())],
            )),
            NamingStore::new(i.db.db().clone()),
            QualityStore::new(i.db.db().clone()),
            None,
        );
        let job = i.downloads.path().join("[Grp] Show S01 [1080p]");
        for name in [
            "[Grp] Show - 01 [1080p].mkv",
            "[Grp] Show - 02 [1080p].mkv",
            "[Grp] Show - S01E03 - The Trailer [1080p].mkv",
            "[Grp] Show - 02.5 - Recap Special [1080p].mkv",
            "[Grp] Show - 03.5 - Something Else [1080p].mkv",
            "[Grp] Show - NCOP1 [1080p].mkv",
            "[Grp] Show - NCED [1080p].mkv",
            "[Grp] Show - NC ED2 [1080p].mkv",
            "[Grp] Show - Creditless Opening [1080p].mkv",
            "[Grp] Show - OP2 [1080p].mkv",
            "[Grp] Show - ED 1 [1080p].mkv",
            "[Grp] Show - PV01 [1080p].mkv",
            "[Grp] Show - CM2 [1080p].mkv",
            "[Grp] Show - Menu [1080p].mkv",
            "[Grp] Show - Trailer [1080p].mkv",
            "[Grp] Show - 03 Preview [1080p].mkv",
            "Extras/[Grp] Show - Interview [1080p].mkv",
            "SPs/[Grp] Show - Making Of [1080p].mkv",
        ] {
            write(&job.join(name), 1000);
        }
        let target = Target::Episode {
            title_id: None,
            library_id: "ls".into(),
            title: "Show".into(),
            year: Some(2020),
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: Some(1),
            season: 1,
            episodes: vec![
                tep(1, "First", Some(1)),
                tep(2, "Second", Some(2)),
                tep(3, "Third", Some(3)),
            ],
            folder: None,
            tags: Vec::new(),
            client_id: None,
        };
        let imported = importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                "[Grp] Show S01 [1080p]",
                Protocol::Torrent,
            )
            .await
            .unwrap();
        let files = files_under(i.shows.path());
        assert_eq!(imported.files.len(), 4, "{files:?}");
        assert_eq!(files.len(), 4, "{files:?}");
        for (folder, episode, title) in [
            ("Season 1", "S01E01", "First"),
            ("Season 1", "S01E02", "Second"),
            ("Season 1", "S01E03", "Third"),
            ("Specials", "S00E01", "Recap Special"),
        ] {
            assert!(
                files
                    .iter()
                    .any(|f| f.starts_with(&format!("Show/{folder}/Show - {episode} - {title}"))),
                "{episode}: {files:?}"
            );
        }
    }

    const KAIZOKU: &str = "[Kaizoku].Jujutsu.Kaisen-03.BD.1080p.[F87A51A2]";

    #[tokio::test]
    async fn an_absolute_numbered_file_imports() {
        let i = setup().await;
        let job = i.downloads.path().join(KAIZOKU);
        write(&job.join(format!("{KAIZOKU}.mkv")), 1000);
        let target = anime_target(1, vec![tep(3, "Girl of Steel", Some(3))]);
        i.importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                KAIZOKU,
                Protocol::Torrent,
            )
            .await
            .unwrap();
        let files = files_under(i.shows.path());
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].contains("S01E03 - Girl of Steel"), "{files:?}");
    }

    #[tokio::test]
    async fn an_old_target_without_absolute_imports_a_lone_file() {
        let i = setup().await;
        let job = i.downloads.path().join(KAIZOKU);
        write(&job.join(format!("{KAIZOKU}.mkv")), 1000);
        let target = anime_target(1, vec![tep(3, "Girl of Steel", None)]);
        i.importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                KAIZOKU,
                Protocol::Torrent,
            )
            .await
            .unwrap();
        let files = files_under(i.shows.path());
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].contains("S01E03"), "{files:?}");
    }

    #[tokio::test]
    async fn absolute_numbers_map_to_later_seasons() {
        let i = setup().await;
        let release = "[SubsPlease] Jujutsu Kaisen - 25 (1080p) [ABCD1234]";
        let job = i.downloads.path().join(release);
        write(&job.join(format!("{release}.mkv")), 1000);
        let target = anime_target(2, vec![tep(1, "", Some(25))]);
        i.importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                release,
                Protocol::Torrent,
            )
            .await
            .unwrap();
        let files = files_under(i.shows.path());
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].contains("S02E01"), "{files:?}");

        // A pack of two files in one job.
        for entry in std::fs::read_dir(i.shows.path()).unwrap() {
            std::fs::remove_dir_all(entry.unwrap().path()).unwrap();
        }
        let pack = "[SubsPlease] Jujutsu Kaisen - 25-26 (1080p) [BATCH]";
        let job = i.downloads.path().join(pack);
        write(
            &job.join("[SubsPlease] Jujutsu Kaisen - 25 (1080p) [ABCD1234].mkv"),
            1000,
        );
        write(
            &job.join("[SubsPlease] Jujutsu Kaisen - 26 (1080p) [ABCD1235].mkv"),
            1000,
        );
        let target = anime_target(2, vec![tep(1, "", Some(25)), tep(2, "", Some(26))]);
        i.importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                pack,
                Protocol::Torrent,
            )
            .await
            .unwrap();
        let files = files_under(i.shows.path());
        assert_eq!(files.len(), 2, "{files:?}");
        assert!(files.iter().any(|f| f.contains("S02E01")), "{files:?}");
        assert!(files.iter().any(|f| f.contains("S02E02")), "{files:?}");
    }

    #[tokio::test]
    async fn a_file_for_another_episode_says_which_file() {
        let i = setup().await;
        let release = "[Kaizoku].Jujutsu.Kaisen-04.BD.1080p.[F87A51A3]";
        let job = i.downloads.path().join(release);
        write(&job.join(format!("{release}.mkv")), 1000);
        let target = anime_target(1, vec![tep(3, "", Some(3))]);
        let err = i
            .importer
            .import(
                Some(&target),
                job.to_str().unwrap(),
                release,
                Protocol::Torrent,
            )
            .await
            .unwrap_err();
        match err {
            ImportError::NoEpisodeMatch(name) => assert!(name.contains("Kaisen-04"), "{name}"),
            other => panic!("{other:?}"),
        }
        assert!(files_under(i.shows.path()).is_empty());
    }

    /// A show library whose series "The Show (2008)" already has a file in
    /// `The Show (2008)/Season 01/`, and an importer over the real catalog.
    async fn show_with_a_folder(i: &I, with_file: bool) -> (Importer, std::path::PathBuf, String) {
        let catalog = Arc::new(moss_catalog::Store::new(i.db.db().clone()));
        let root = i.shows.path().to_path_buf();
        let mut library = moss_catalog::Library {
            name: "Shows".into(),
            kind: moss_catalog::KIND_SHOWS.into(),
            root_path: root.to_str().unwrap().into(),
            ..moss_catalog::Library::default()
        };
        catalog.create_library(&mut library).await.unwrap();
        let mut series = moss_catalog::Series {
            library_id: library.id.clone(),
            title: "The Show".into(),
            sort_title: "The Show".into(),
            year: 2008,
            ..moss_catalog::Series::default()
        };
        catalog.create_series(&mut series).await.unwrap();
        i.db.query(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, 'tvdb', '81189')",
        )
        .bind(moss_catalog::OWNER_SERIES)
        .bind(series.id.as_str())
        .execute(i.db.db())
        .await
        .unwrap();
        if with_file {
            let mut season = moss_catalog::Season {
                series_id: series.id.clone(),
                number: 1,
                ..moss_catalog::Season::default()
            };
            catalog.create_season(&mut season).await.unwrap();
            let mut episode = moss_catalog::Episode {
                season_id: season.id.clone(),
                series_id: series.id.clone(),
                number: 1,
                ..moss_catalog::Episode::default()
            };
            catalog.save_episode(&mut episode).await.unwrap();
            let mut file = moss_catalog::VideoFile {
                owner_kind: moss_catalog::OWNER_EPISODE.into(),
                owner_id: episode.id.clone(),
                library_id: library.id.clone(),
                rel_path: "The Show (2008)/Season 01/The Show - S01E01.mkv".into(),
                size: 100,
                mtime: Timestamp(1_000),
                version: "v1".into(),
                ..moss_catalog::VideoFile::default()
            };
            catalog.save_video_file(&mut file, &mut []).await.unwrap();
        }
        let importer = Importer::new(
            catalog,
            NamingStore::new(i.db.db().clone()),
            QualityStore::new(i.db.db().clone()),
            None,
        );
        (importer, root, library.id)
    }

    fn show_target(library_id: &str, folder: Option<&str>) -> Target {
        Target::Episode {
            title_id: None,
            library_id: library_id.into(),
            title: "The Show".into(),
            year: Some(2008),
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: Some(81189),
            season: 1,
            episodes: vec![tep(2, "Second", None)],
            folder: folder.map(str::to_string),
            tags: Vec::new(),
            client_id: None,
        }
    }

    #[tokio::test]
    async fn an_import_goes_into_the_titles_existing_folder() {
        let release = "The.Show.S01E02.720p.WEB-DL-GRP";
        for (with_file, folder, want) in [
            (true, None, "The Show (2008)/Season 1/"),
            (false, None, "The Show/Season 1/"),
            (true, Some("Picked"), "Picked/Season 1/"),
        ] {
            let i = setup().await;
            let (importer, root, library_id) = show_with_a_folder(&i, with_file).await;
            let job = i.downloads.path().join(release);
            write(&job.join(format!("{release}.mkv")), 1000);
            let target = show_target(&library_id, folder);
            importer
                .import(
                    Some(&target),
                    job.to_str().unwrap(),
                    release,
                    Protocol::Torrent,
                )
                .await
                .unwrap();
            let files = files_under(&root);
            let new: Vec<&String> = files.iter().filter(|f| f.contains("S01E02")).collect();
            assert_eq!(new.len(), 1, "{files:?}");
            assert!(new[0].starts_with(want), "{want}: {files:?}");
        }
    }

    // --- the poller ---

    fn sab_client(port: u16) -> ClientSettings {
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

    /// `settings` with the client's `/downloads` mapped to `local`.
    fn mapped(mut settings: ClientSettings, local: &Path) -> ClientSettings {
        settings.path_mappings = vec![moss_download::PathMapping {
            remote_path: "/downloads".into(),
            local_path: local.to_str().unwrap().into(),
        }];
        settings
    }

    fn grab(id: &str, client: Option<&str>, item: &str, title: &str) -> GrabRecord {
        let now = Timestamp::now();
        GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: id.into(),
            client_id: client.map(str::to_string),
            client_name: "SAB".into(),
            client_item_id: item.into(),
            protocol: Protocol::Usenet,
            indexer_id: Some("i1".into()),
            release_title: title.into(),
            guid: title.into(),
            info_hash: None,
            info_url: None,
            size: None,
            quality: None,
            target: Some(serde_json::to_value(movie_target()).unwrap()),
            state: state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: None,
        }
    }

    #[tokio::test]
    async fn the_poller_imports_blocklists_and_loses_grabs() {
        let fake = FakeHttp::start(|seen: &Seen| match (seen.q("mode"), seen.q("name")) {
            (_, "delete") => ok(r#"{"status": true}"#),
            ("queue", _) => ok(r#"{"queue": {"paused": false, "slots": [
                {"nzo_id": "n_busy", "filename": "Busy", "cat": "kownip", "status": "Downloading",
                 "mb": "10", "mbleft": "5"}]}}"#),
            ("history", _) => ok(r#"{"history": {"slots": [
                {"nzo_id": "n_done", "name": "Done", "category": "kownip", "status": "Completed",
                 "bytes": 4000, "storage": "/downloads/complete/The.Movie.2021.1080p.WEB-DL.H.264-GRP"},
                {"nzo_id": "n_fail", "name": "Bad", "category": "kownip", "status": "Failed",
                 "bytes": 10, "fail_message": "CRC failed"}]}}"#),
            _ => ok("{}"),
        })
        .await;
        let i = setup().await;
        write(
            &i.downloads
                .path()
                .join("complete")
                .join(MOVIE_RELEASE)
                .join("movie.mkv"),
            4000,
        );
        let clients = IndexerStore::new(i.db.db().clone());
        clients
            .create_client(
                "c0",
                &mapped(sab_client(fake.port), i.downloads.path()),
                &Secret::new("k"),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let grabs = GrabStore::new(i.db.db().clone());
        for g in [
            grab("g_done", Some("c0"), "n_done", MOVIE_RELEASE),
            GrabRecord {
                info_url: Some("https://indexer.example/details/bad".into()),
                ..grab(
                    "g_fail",
                    Some("c0"),
                    "n_fail",
                    "The.Movie.2021.720p.WEB-DL-BAD",
                )
            },
            grab("g_busy", Some("c0"), "n_busy", "Busy"),
            grab("g_gone", Some("c0"), "n_gone", "Gone"),
            grab("g_orphan", None, "n_x", "Orphan"),
        ] {
            grabs.insert(&g).await.unwrap();
        }
        let blocklist = Blocklist::new(i.db.db().clone());
        let poller = Poller::new(
            grabs.clone(),
            clients,
            blocklist.clone(),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        );

        let report = poller.poll_once().await;
        assert_eq!(report.checked, 5);
        assert_eq!(report.imported, 1, "{report:?}");
        assert_eq!(report.failed, 1);
        assert_eq!(report.lost, 1, "the orphan");
        assert!(report.client_errors.is_empty(), "{report:?}");

        let get = |id: &'static str| {
            let grabs = grabs.clone();
            async move { grabs.get(id).await.unwrap().unwrap() }
        };
        assert_eq!(get("g_done").await.state, state::IMPORTED);
        assert_eq!(files_under(i.movies.path()).len(), 1);
        assert_eq!(get("g_fail").await.state, state::FAILED);
        assert_eq!(get("g_fail").await.message.as_deref(), Some("CRC failed"));
        assert_eq!(get("g_busy").await.state, state::DOWNLOADING);
        assert_eq!(get("g_gone").await.state, state::GRABBED, "missed once");
        assert_eq!(get("g_orphan").await.state, state::LOST);

        let blocked = blocklist.list().await.unwrap();
        assert_eq!(blocked.len(), 1);
        assert_eq!(blocked[0].release_title, "The.Movie.2021.720p.WEB-DL-BAD");
        assert_eq!(blocked[0].grab_id.as_deref(), Some("g_fail"));
        assert_eq!(blocked[0].reason, "CRC failed");
        assert_eq!(
            blocked[0].info_url.as_deref(),
            Some("https://indexer.example/details/bad"),
            "the entry keeps the failed grab's page"
        );

        let deletes: Vec<String> = fake
            .seen()
            .iter()
            .filter(|s| s.q("name") == "delete" && s.q("mode") == "history")
            .map(|s| s.q("value").to_string())
            .collect();
        assert!(deletes.contains(&"n_fail".to_string()), "{deletes:?}");
        assert!(deletes.contains(&"n_done".to_string()), "{deletes:?}");

        for _ in 1..LOST_AFTER {
            poller.poll_once().await;
        }
        assert_eq!(get("g_gone").await.state, state::LOST);
        assert_eq!(get("g_busy").await.state, state::DOWNLOADING, "still seen");
    }

    /// A download that its client could not delete is asked for again until it
    /// is gone, but never when the client has the same download anew.
    #[tokio::test]
    async fn a_removal_that_failed_is_asked_for_again() {
        let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let broken = Arc::clone(&down);
        let fake = FakeHttp::start(move |seen: &Seen| match (seen.q("mode"), seen.q("name")) {
            (_, "delete") if broken.load(std::sync::atomic::Ordering::SeqCst) => {
                ok(r#"{"status": false, "error": "busy"}"#)
            }
            (_, "delete") => ok(r#"{"status": true}"#),
            ("history", _) => ok(r#"{"history": {"slots": [
                {"nzo_id": "n_fail", "name": "Bad", "category": "kownip", "status": "Failed",
                 "bytes": 10, "fail_message": "CRC failed"},
                {"nzo_id": "n_again", "name": "Again", "category": "kownip", "status": "Failed",
                 "bytes": 10, "fail_message": "CRC failed"}]}}"#),
            _ => ok(r#"{"queue": {"paused": false, "slots": []}}"#),
        })
        .await;
        let i = setup().await;
        let clients = IndexerStore::new(i.db.db().clone());
        clients
            .create_client(
                "c0",
                &sab_client(fake.port),
                &Secret::new("k"),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let grabs = GrabStore::new(i.db.db().clone());
        for g in [
            grab("g_fail", Some("c0"), "n_fail", "Bad"),
            grab("g_again", Some("c0"), "n_again", "Again"),
        ] {
            grabs.insert(&g).await.unwrap();
        }
        let poller = Poller::new(
            grabs.clone(),
            clients,
            Blocklist::new(i.db.db().clone()),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        );
        let deletes = || -> Vec<String> {
            fake.seen()
                .iter()
                .filter(|s| s.q("name") == "delete" && s.q("mode") == "history")
                .map(|s| s.q("value").to_string())
                .collect()
        };
        assert_eq!(poller.poll_once().await.failed, 2);
        assert_eq!(grabs.removals_owed().await.unwrap().len(), 2);
        let report = poller.poll_once().await;
        assert_eq!(report.client_errors.len(), 2, "still down: {report:?}");

        grabs
            .insert(&GrabRecord {
                state: state::IMPORT_FAILED.into(),
                ..grab("g_new", Some("c0"), "N_AGAIN", "Again")
            })
            .await
            .unwrap();
        down.store(false, std::sync::atomic::Ordering::SeqCst);
        let before = deletes().len();
        let report = poller.poll_once().await;
        assert!(report.client_errors.is_empty(), "{report:?}");
        assert_eq!(deletes()[before..], ["n_fail".to_string()]);
        assert!(grabs.removals_owed().await.unwrap().is_empty());
        poller.poll_once().await;
        assert_eq!(deletes().len(), before + 1, "asked for once");
    }

    /// A client's path mappings are its own: a mapping of another client on
    /// the same host does not map this client's paths, so its download is
    /// looked for where the client reports it.
    #[tokio::test]
    async fn a_mapping_of_one_client_does_not_map_another_on_the_same_host() {
        let fake = FakeHttp::start(|seen: &Seen| match (seen.q("mode"), seen.q("name")) {
            (_, "delete") => ok(r#"{"status": true}"#),
            ("history", _) => ok(r#"{"history": {"slots": [
                {"nzo_id": "n_done", "name": "Done", "category": "kownip", "status": "Completed",
                 "bytes": 4000, "storage": "/downloads/complete/The.Movie.2021.1080p.WEB-DL.H.264-GRP"}]}}"#),
            _ => ok(r#"{"queue": {"paused": false, "slots": []}}"#),
        })
        .await;
        let i = setup().await;
        write(
            &i.downloads
                .path()
                .join("complete")
                .join(MOVIE_RELEASE)
                .join("movie.mkv"),
            4000,
        );
        let clients = IndexerStore::new(i.db.db().clone());
        let mut other = mapped(sab_client(fake.port), i.downloads.path());
        other.name = "SAB with a mapping".into();
        clients
            .create_client("c_mapped", &other, &Secret::new("k"), Timestamp::now())
            .await
            .unwrap();
        clients
            .create_client(
                "c_plain",
                &sab_client(fake.port),
                &Secret::new("k"),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let grabs = GrabStore::new(i.db.db().clone());
        grabs
            .insert(&grab("g1", Some("c_plain"), "n_done", MOVIE_RELEASE))
            .await
            .unwrap();
        let poller = Poller::new(
            grabs.clone(),
            clients,
            Blocklist::new(i.db.db().clone()),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        );

        let report = poller.poll_once().await;
        assert_eq!(report.imported, 0, "{report:?}");
        let stored = grabs.get("g1").await.unwrap().unwrap();
        assert_eq!(stored.state, state::IMPORT_FAILED);
        let message = stored.message.unwrap();
        assert!(
            message.contains("/downloads/complete/The.Movie.2021"),
            "looked for at the path the client reports: {message}"
        );
        assert!(files_under(i.movies.path()).is_empty());
    }

    /// A grab is looked for in the category it was sent with: renaming the
    /// client's category does not lose the downloads it has open.
    #[tokio::test]
    async fn a_category_change_keeps_the_open_grabs() {
        let fake = FakeHttp::start(|seen: &Seen| match seen.q("mode") {
            "queue" => ok(r#"{"queue": {"paused": false, "slots": [
                {"nzo_id": "n_busy", "filename": "Busy", "cat": "kownip", "status": "Downloading",
                 "mb": "10", "mbleft": "5"}]}}"#),
            "history" => ok(r#"{"history": {"slots": []}}"#),
            _ => ok("{}"),
        })
        .await;
        let i = setup().await;
        let clients = IndexerStore::new(i.db.db().clone());
        let mut settings = sab_client(fake.port);
        clients
            .create_client("c0", &settings, &Secret::new("k"), Timestamp::now())
            .await
            .unwrap();
        let grabs = GrabStore::new(i.db.db().clone());
        let mut sent = grab("g_busy", Some("c0"), "n_busy", "Busy");
        sent.category = Some("kownip".into());
        grabs.insert(&sent).await.unwrap();

        // The administrator renames the category.
        settings.category = "moss".into();
        clients
            .update_client("c0", &settings, None, Timestamp::now())
            .await
            .unwrap();
        let poller = Poller::new(
            grabs.clone(),
            clients,
            Blocklist::new(i.db.db().clone()),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        );
        for _ in 0..=LOST_AFTER {
            let report = poller.poll_once().await;
            assert_eq!(report.lost, 0, "{report:?}");
        }
        let got = grabs.get("g_busy").await.unwrap().unwrap();
        assert_eq!(got.state, state::DOWNLOADING);
        assert_eq!(got.category.as_deref(), Some("kownip"));
    }

    /// A completed download whose job holds only a sample: the import
    /// fails. Runs two passes and returns what the store holds.
    async fn failed_import(
        on_import_failure: Option<moss_download::OnImportFailure>,
    ) -> (
        I,
        GrabStore,
        Blocklist,
        crate::poll::PollReport,
        crate::poll::PollReport,
    ) {
        let fake = FakeHttp::start(|seen: &Seen| match (seen.q("mode"), seen.q("name")) {
            (_, "delete") => ok(r#"{"status": true}"#),
            ("history", _) => ok(r#"{"history": {"slots": [
                {"nzo_id": "n_done", "name": "Done", "category": "kownip", "status": "Completed",
                 "bytes": 4000, "storage": "/downloads/complete/The.Movie.2021.1080p.WEB-DL.H.264-GRP"}]}}"#),
            _ => ok(r#"{"queue": {"paused": false, "slots": []}}"#),
        })
        .await;
        let i = setup().await;
        write(
            &i.downloads
                .path()
                .join("complete")
                .join(MOVIE_RELEASE)
                .join("sample.mkv"),
            10,
        );
        let catalog = moss_catalog::Store::new(i.db.db().clone());
        let mut library = moss_catalog::Library {
            id: "lm".into(),
            name: "Films".into(),
            kind: moss_catalog::KIND_MOVIES.into(),
            root_path: i.movies.path().to_str().unwrap().into(),
            ..moss_catalog::Library::default()
        };
        catalog.create_library(&mut library).await.unwrap();
        let mut movie = moss_catalog::Movie {
            library_id: "lm".into(),
            title: "The Movie".into(),
            sort_title: "The Movie".into(),
            year: 2021,
            ..moss_catalog::Movie::default()
        };
        catalog.create_movie(&mut movie).await.unwrap();
        i.db.query(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, 'tmdb', '603')",
        )
        .bind(moss_catalog::OWNER_MOVIE)
        .bind(movie.id.as_str())
        .execute(i.db.db())
        .await
        .unwrap();
        let clients = IndexerStore::new(i.db.db().clone());
        let mut settings = mapped(sab_client(fake.port), i.downloads.path());
        settings.on_import_failure = on_import_failure;
        clients
            .create_client("c0", &settings, &Secret::new("k"), Timestamp::now())
            .await
            .unwrap();
        let grabs = GrabStore::new(i.db.db().clone());
        grabs
            .insert(&grab("g1", Some("c0"), "n_done", MOVIE_RELEASE))
            .await
            .unwrap();
        let blocklist = Blocklist::new(i.db.db().clone());
        let poller = Poller::new(
            grabs.clone(),
            clients,
            blocklist.clone(),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        );
        let first = poller.poll_once().await;
        let second = poller.poll_once().await;
        (i, grabs, blocklist, first, second)
    }

    #[tokio::test]
    async fn a_failed_import_waits_for_an_administrator() {
        let (i, grabs, blocklist, first, second) = failed_import(None).await;
        assert_eq!(first.checked, 1);
        assert_eq!(first.imported, 0);
        assert_eq!(second.checked, 0, "an import_failed grab is not polled");
        let stored = grabs.get("g1").await.unwrap().unwrap();
        assert_eq!(stored.state, state::IMPORT_FAILED);
        let message = stored.message.unwrap();
        assert!(message.starts_with("import: no video file"), "{message}");
        assert!(blocklist.list().await.unwrap().is_empty());
        let rows =
            i.db.query("SELECT event, data FROM title_history WHERE grab_id = ?")
                .bind("g1")
                .fetch_all(i.db.db())
                .await
                .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get::<String>("event").unwrap(), "import_failed");
    }

    #[tokio::test]
    async fn a_failed_import_can_research() {
        let (i, grabs, blocklist, first, second) =
            failed_import(Some(moss_download::OnImportFailure::Research)).await;
        assert_eq!(first.checked, 1);
        assert_eq!(second.checked, 0);
        let stored = grabs.get("g1").await.unwrap().unwrap();
        assert_eq!(stored.state, state::FAILED);
        let blocked = blocklist.list().await.unwrap();
        assert_eq!(blocked.len(), 1);
        assert!(
            blocked[0].reason.starts_with("the import failed:"),
            "{}",
            blocked[0].reason
        );
        let rows =
            i.db.query("SELECT event FROM title_history WHERE grab_id = ?")
                .bind("g1")
                .fetch_all(i.db.db())
                .await
                .unwrap();
        assert_eq!(rows.len(), 1, "only import_failed, no download_failed");
    }

    /// A wake runs a pass soon, without waiting for the timer.
    #[tokio::test]
    async fn a_wake_runs_a_pass_promptly() {
        let i = setup().await;
        let grabs = GrabStore::new(i.db.db().clone());
        let poller = Arc::new(Poller::new(
            grabs.clone(),
            IndexerStore::new(i.db.db().clone()),
            Blocklist::new(i.db.db().clone()),
            i.importer.clone(),
            crate::poll::PollWaker::default(),
        ));
        let waker = poller.waker();
        let background = moss_platform::background::Background::new();
        let scheduler = Arc::new(moss_jobs::tasks::Scheduler::new(
            Arc::new(moss_jobs::tasks::Store::new(i.db.db().clone())),
            moss_jobs::tasks::Options::default(),
        ));
        poller.register(&scheduler).unwrap();
        let run = {
            let (scheduler, token) = (Arc::clone(&scheduler), background.token());
            tokio::spawn(async move { scheduler.run(token).await })
        };
        let task = Arc::clone(&poller).start(
            Arc::clone(&scheduler),
            Arc::new(moss_jobs::schedules::Registry::new()),
            &background,
        );
        // Let the first (immediate) pass run on an empty store.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // A grab with no client: the next pass loses it.
        grabs
            .insert(&grab("g1", None, "n1", "Orphan"))
            .await
            .unwrap();
        waker.wake();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let g = grabs.get("g1").await.unwrap().unwrap();
            if g.state == state::LOST {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no pass after the wake"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        background.cancel();
        task.await.unwrap();
        run.await.unwrap().unwrap();
        scheduler.close().await;
    }

    /// The import mark keeps the import's target, so the scan can put the
    /// file on the title it was imported for.
    #[tokio::test]
    async fn the_import_mark_keeps_the_target() {
        let i = setup().await;
        let mut library = moss_catalog::Library {
            id: "lm".into(),
            name: "Films".into(),
            kind: moss_catalog::KIND_MOVIES.into(),
            root_path: i.movies.path().to_str().unwrap().into(),
            ..moss_catalog::Library::default()
        };
        moss_catalog::Store::new(i.db.db().clone())
            .create_library(&mut library)
            .await
            .unwrap();
        let importer = i.importer.clone().with_marks(i.db.db().clone());
        let job = i.downloads.path().join(MOVIE_RELEASE);
        write(&job.join("abc123.mkv"), 4000);
        let target = movie_target();
        importer
            .import_grab(
                Some(&target),
                job.to_str().unwrap(),
                MOVIE_RELEASE,
                Protocol::Usenet,
                Some("g1"),
                false,
            )
            .await
            .unwrap();
        let files = files_under(i.movies.path());
        assert_eq!(files.len(), 1, "{files:?}");
        let row =
            i.db.query("SELECT rel_path, target FROM import_marks WHERE library_id = 'lm'")
                .fetch_one(i.db.db())
                .await
                .unwrap();
        assert_eq!(row.get::<String>("rel_path").unwrap(), files[0]);
        let stored: Target = serde_json::from_str(&row.get::<String>("target").unwrap()).unwrap();
        assert_eq!(stored, target);
    }
}

// --- requests ------------------------------------------------------------

mod request_flow {
    use std::collections::HashMap;

    use super::*;
    use crate::clients::model::ClientSettings;
    use crate::grab::{GrabStore, Grabber};
    use crate::import::{Libraries, LibraryInfo, LibraryRoot};
    use crate::poll::GrabEvents;
    use crate::requests::{
        state, Actor, NewRequest, RequestError, RequestStore, Requests, SeasonFacts, TitleDetails,
        TitleFacts, TitleOptions, Titles,
    };
    use async_trait::async_trait;

    /// A library row of `FakeTitles`: (metadata id, library id) and series type.
    type LibraryRow = ((String, String), Option<String>);

    #[derive(Default)]
    struct FakeTitles {
        wanted: Mutex<HashMap<String, bool>>,
        /// The search hits whose details were fetched; the bool is whether
        /// the provider gave the ids.
        fetched: Mutex<HashMap<String, bool>>,
        /// The library: (metadata id, library id) to the series type
        /// (`None` for a film), in the order added.
        library: Mutex<Vec<LibraryRow>>,
    }

    impl FakeTitles {
        fn in_library(&self, metadata_id: &str, library_id: &str) -> Option<Option<String>> {
            self.library
                .lock()
                .unwrap()
                .iter()
                .find(|((m, l), _)| m == metadata_id && l == library_id)
                .map(|(_, t)| t.clone())
        }
    }

    #[async_trait]
    impl Titles for FakeTitles {
        async fn library_title(
            &self,
            metadata_id: &str,
            library_id: &str,
        ) -> Result<Option<crate::requests::LibraryTitle>, String> {
            Ok(self.in_library(metadata_id, library_id).map(|series_type| {
                crate::requests::LibraryTitle {
                    id: format!("row_{metadata_id}_{library_id}"),
                    series_type,
                }
            }))
        }

        async fn add_to_library(
            &self,
            metadata_id: &str,
            library_id: &str,
        ) -> Result<Option<(crate::requests::LibraryTitle, bool)>, String> {
            if let Some(t) = self.library_title(metadata_id, library_id).await? {
                return Ok(Some((t, false)));
            }
            let Some(facts) = self.title(metadata_id).await? else {
                return Ok(None);
            };
            let series_type = (facts.kind == "series").then(|| "standard".to_string());
            self.library
                .lock()
                .unwrap()
                .push(((metadata_id.into(), library_id.into()), series_type));
            Ok(self
                .library_title(metadata_id, library_id)
                .await?
                .map(|t| (t, true)))
        }

        async fn set_series_type(
            &self,
            metadata_id: &str,
            library_id: &str,
            series_type: &str,
        ) -> Result<(), String> {
            for ((m, l), t) in self.library.lock().unwrap().iter_mut() {
                if m == metadata_id && l == library_id {
                    *t = Some(series_type.to_string());
                }
            }
            Ok(())
        }

        async fn title(&self, id: &str) -> Result<Option<TitleFacts>, String> {
            let fetched = self.fetched.lock().unwrap().get(id).copied();
            let with_ids = fetched == Some(true);
            Ok(match id {
                // Search hits: a TMDB id and a title until the details come.
                "t_hit" => Some(TitleFacts {
                    kind: "movie".into(),
                    title: "The Movie".into(),
                    year: Some(2021),
                    tmdb_id: Some(603),
                    runtime_minutes: with_ids.then_some(100.0),
                    imdb_id: with_ids.then(|| "tt0133093".into()),
                    tvdb_id: None,
                    detailed: fetched.is_some(),
                    original_language: None,
                    anime: false,
                }),
                "t_hit_show" => Some(TitleFacts {
                    kind: "series".into(),
                    title: "The Show".into(),
                    year: Some(2008),
                    tmdb_id: Some(1396),
                    runtime_minutes: None,
                    imdb_id: with_ids.then(|| "tt0903747".into()),
                    tvdb_id: with_ids.then_some(81189),
                    detailed: fetched.is_some(),
                    original_language: None,
                    anime: false,
                }),
                "t_movie" => Some(TitleFacts {
                    kind: "movie".into(),
                    title: "The Movie".into(),
                    year: Some(2021),
                    tmdb_id: Some(603),
                    runtime_minutes: Some(100.0),
                    imdb_id: None,
                    tvdb_id: None,
                    detailed: true,
                    original_language: None,
                    anime: false,
                }),
                "t_show" => Some(TitleFacts {
                    kind: "series".into(),
                    title: "The Show".into(),
                    year: Some(2008),
                    tmdb_id: Some(1396),
                    runtime_minutes: Some(45.0),
                    imdb_id: None,
                    tvdb_id: None,
                    detailed: true,
                    original_language: None,
                    anime: false,
                }),
                "t_anime" => Some(TitleFacts {
                    kind: "series".into(),
                    title: "The Anime".into(),
                    year: Some(2020),
                    tmdb_id: Some(1397),
                    runtime_minutes: Some(24.0),
                    imdb_id: None,
                    tvdb_id: None,
                    detailed: true,
                    original_language: None,
                    anime: true,
                }),
                // A show only the details make known: its seasons, and that
                // it is anime.
                "t_new_show" => Some(TitleFacts {
                    kind: "series".into(),
                    title: "The New Show".into(),
                    year: Some(2024),
                    tmdb_id: Some(1500),
                    runtime_minutes: None,
                    imdb_id: None,
                    tvdb_id: with_ids.then_some(90001),
                    detailed: fetched.is_some(),
                    original_language: None,
                    anime: fetched.is_some(),
                }),
                "t_episode" => Some(TitleFacts {
                    kind: "episode".into(),
                    title: "Pilot".into(),
                    year: None,
                    tmdb_id: None,
                    runtime_minutes: None,
                    imdb_id: None,
                    tvdb_id: None,
                    detailed: true,
                    original_language: None,
                    anime: false,
                }),
                _ => None,
            })
        }

        async fn set_wanted(&self, id: &str, wanted: bool) -> Result<(), String> {
            self.wanted.lock().unwrap().insert(id.to_string(), wanted);
            Ok(())
        }

        async fn seasons(
            &self,
            id: &str,
            _library_id: Option<&str>,
        ) -> Result<Vec<SeasonFacts>, String> {
            let season = |number: u32, episode_count: u32| SeasonFacts {
                number,
                name: if number == 0 {
                    "Specials".into()
                } else {
                    format!("Season {number}")
                },
                episode_count,
                aired_count: episode_count,
                available_count: 0,
                air_date: (number > 0).then(|| format!("200{number}-01-20")),
            };
            Ok(match id {
                "t_show" => vec![season(0, 2), season(1, 7), season(2, 13)],
                "t_anime" => vec![season(1, 12), season(2, 12)],
                "t_new_show" if self.fetched.lock().unwrap().contains_key(id) => {
                    vec![season(0, 1), season(1, 10), season(2, 10)]
                }
                _ => Vec::new(),
            })
        }
    }

    /// What the fake provider does when asked for details.
    #[derive(Clone, Copy, PartialEq)]
    enum Provider {
        /// Gives the details with the ids.
        Ids,
        /// Gives the details without the ids.
        NoIds,
        /// Fails.
        Down,
    }

    struct FakeDetails {
        titles: Arc<FakeTitles>,
        provider: Provider,
        asked: Mutex<Vec<String>>,
        /// The library rows refreshed (a title just added).
        refreshed: Mutex<Vec<String>>,
    }

    impl FakeDetails {
        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl TitleDetails for FakeDetails {
        async fn fetch_details(&self, id: &str) -> Result<(), String> {
            self.asked.lock().unwrap().push(id.to_string());
            if self.provider == Provider::Down {
                return Err("tmdb: unavailable".into());
            }
            self.titles
                .fetched
                .lock()
                .unwrap()
                .insert(id.to_string(), self.provider == Provider::Ids);
            Ok(())
        }

        async fn refresh_library_title(&self, _movie: bool, id: &str) -> Result<(), String> {
            self.refreshed.lock().unwrap().push(id.to_string());
            Ok(())
        }
    }

    /// A film library `lm` over a real folder, and two show libraries:
    /// `ls` ("Shows") and `lz` ("Zoo shows").
    struct Libs {
        films: String,
    }

    #[async_trait]
    impl Libraries for Libs {
        async fn library_root(&self, id: &str) -> Result<Option<LibraryRoot>, String> {
            Ok(match id {
                "lm" => Some(LibraryRoot {
                    root_path: self.films.clone(),
                    kind: "movies".into(),
                }),
                "ls" => Some(LibraryRoot {
                    root_path: "/shows".into(),
                    kind: "shows".into(),
                }),
                "lz" => Some(LibraryRoot {
                    root_path: "/zoo".into(),
                    kind: "shows".into(),
                }),
                _ => None,
            })
        }

        async fn libraries(&self) -> Result<Vec<LibraryInfo>, String> {
            let info = |id: &str, name: &str, kind: &str| LibraryInfo {
                id: id.into(),
                name: name.into(),
                kind: kind.into(),
            };
            Ok(vec![
                info("lm", "Films", "movies"),
                info("lz", "Zoo shows", "shows"),
                info("ls", "Shows", "shows"),
            ])
        }
    }

    /// Lets every user see only `lz` and `lm`.
    struct ZooAccess;

    #[async_trait]
    impl moss_platform::identity::Access for ZooAccess {
        async fn libraries(&self, _: &str) -> Result<Vec<String>, moss_platform::identity::Error> {
            Ok(vec!["lz".into(), "lm".into()])
        }
    }

    /// NZBgeek's caps: a film is searched by text or IMDb id, not TMDB id.
    const NZBGEEK_CAPS: &str = r#"<caps><limits max="100"/><searching>
      <search available="yes" supportedParams="q"/>
      <movie-search available="yes" supportedParams="q,imdbid,genre"/>
      <tv-search available="yes" supportedParams="q,tvdbid,imdbid,season,ep"/>
    </searching></caps>"#;

    /// The indexer (`/api?t=...`, `/get/...`) and SABnzbd (`/api?mode=...`)
    /// in one fake.
    fn responder(seen: &Seen) -> kownip_mocks::http::Reply {
        indexer(seen, CAPS)
    }

    /// Like NZBgeek: a text-only film or show search finds nothing.
    fn nzbgeek(seen: &Seen) -> kownip_mocks::http::Reply {
        let by_text = match seen.q("t") {
            "movie" => seen.q("imdbid").is_empty(),
            "tvsearch" => seen.q("tvdbid").is_empty() && seen.q("imdbid").is_empty(),
            _ => false,
        };
        if by_text {
            return ok(r#"<rss><channel></channel></rss>"#);
        }
        indexer(seen, NZBGEEK_CAPS)
    }

    fn indexer(seen: &Seen, caps: &str) -> kownip_mocks::http::Reply {
        if seen.path.starts_with("/get/") {
            return ok(r#"<?xml version="1.0"?><nzb></nzb>"#);
        }
        match (seen.q("t"), seen.q("mode")) {
            ("caps", _) => ok(caps.to_string()),
            ("movie", _) | ("search", _) | ("tvsearch", _) => ok(format!(
                r#"<rss xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>
                <item><title>The.Movie.2021.1080p.WEB-DL.H.264-BEST</title><guid>g1</guid>
                  <link>{0}/get/best</link><newznab:attr name="size" value="4294967296"/></item>
                <item><title>The.Movie.2021.720p.WEB-DL.H.264-NEXT</title><guid>g2</guid>
                  <link>{0}/get/next</link><newznab:attr name="size" value="2147483648"/></item>
                </channel></rss>"#,
                seen.headers
                    .get("host")
                    .map(|h| format!("http://{}", h.to_str().unwrap()))
                    .unwrap_or_default()
            )),
            (_, "addfile") => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#),
            _ => ok("{}"),
        }
    }

    struct R {
        requests: Arc<Requests>,
        titles: Arc<FakeTitles>,
        grabs: GrabStore,
        fake: FakeHttp,
        films: tempfile::TempDir,
        _db: dbtest::TestDb,
    }

    impl R {
        /// The indexer searches seen so far (`t` is not caps).
        fn searches(&self) -> Vec<Seen> {
            self.fake
                .seen()
                .into_iter()
                .filter(|s| s.path.ends_with("/api") && !matches!(s.q("t"), "" | "caps"))
                .collect()
        }
    }

    const ADMIN: Actor = Actor {
        id: String::new(),
        is_admin: true,
    };

    fn user(id: &str) -> Actor {
        Actor {
            id: id.into(),
            is_admin: false,
        }
    }

    async fn setup(profile_json: serde_json::Value) -> R {
        setup_with(profile_json, responder, None).await
    }

    /// A setup against an NZBgeek-like indexer, with a provider that does
    /// `provider` when asked for a title's details.
    async fn setup_nzbgeek(provider: Option<Provider>) -> (R, Option<Arc<FakeDetails>>) {
        let titles = Arc::new(FakeTitles::default());
        let details = provider.map(|provider| {
            Arc::new(FakeDetails {
                titles: Arc::clone(&titles),
                provider,
                asked: Mutex::new(Vec::new()),
                refreshed: Mutex::new(Vec::new()),
            })
        });
        let r = setup_with(
            profile_json(),
            nzbgeek,
            details
                .clone()
                .map(|d| (titles, d as Arc<dyn TitleDetails>)),
        )
        .await;
        (r, details)
    }

    async fn setup_with(
        profile_json: serde_json::Value,
        responder: fn(&Seen) -> kownip_mocks::http::Reply,
        details: Option<(Arc<FakeTitles>, Arc<dyn TitleDetails>)>,
    ) -> R {
        setup_full(profile_json, responder, details, false).await
    }

    /// A setup whose users see only `lz` and `lm` (administrators see all).
    async fn setup_zoo() -> R {
        setup_full(profile_json(), responder, None, true).await
    }

    async fn setup_full(
        profile_json: serde_json::Value,
        responder: fn(&Seen) -> kownip_mocks::http::Reply,
        details: Option<(Arc<FakeTitles>, Arc<dyn TitleDetails>)>,
        zoo: bool,
    ) -> R {
        let films = tempfile::tempdir().unwrap();
        let fake = FakeHttp::start(responder).await;
        let db = dbtest::open_test_db().await;
        let quality = QualityStore::new(db.db().clone());
        quality
            .create_profile(
                "p1",
                &serde_json::from_value::<Profile>(profile_json).unwrap(),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let clients = IndexerStore::new(db.db().clone());
        clients
            .create_indexer(
                "i1",
                &settings("Feed", "newznab", &fake.url()),
                &Secret::new("k"),
                Some(true),
                Timestamp::now(),
            )
            .await
            .unwrap();
        clients
            .create_client(
                "c1",
                &ClientSettings {
                    name: "SAB".into(),
                    kind: "sabnzbd".into(),
                    host: "127.0.0.1".into(),
                    port: fake.port,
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
                },
                &Secret::new("k"),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let grabs = GrabStore::new(db.db().clone());
        let (titles, details) = match details {
            Some((titles, details)) => (titles, Some(details)),
            None => (Arc::new(FakeTitles::default()), None),
        };
        let mut requests = Requests::new(
            RequestStore::new(db.db().clone()),
            Arc::clone(&titles) as Arc<dyn Titles>,
            Arc::new(Libs {
                films: films.path().to_str().unwrap().into(),
            }),
            quality.clone(),
            Searcher::new(
                clients.clone(),
                quality,
                moss_download::indexer::Outbound::new(),
            ),
            Grabber::new(clients, grabs.clone(), crate::poll::PollWaker::default()),
            moss_platform::background::Background::new(),
        );
        if let Some(details) = details {
            requests = requests.with_title_details(details);
        }
        if zoo {
            requests = requests.with_access(Arc::new(ZooAccess));
        }
        R {
            requests: Arc::new(requests),
            titles,
            grabs,
            fake,
            films,
            _db: db,
        }
    }

    fn film() -> NewRequest {
        NewRequest {
            metadata_id: "t_movie".into(),
            library_id: "lm".into(),
            profile_id: None,
            season: None,
            episodes: Vec::new(),
            ..Default::default()
        }
    }

    fn search_hit() -> NewRequest {
        NewRequest {
            metadata_id: "t_hit".into(),
            ..film()
        }
    }

    #[tokio::test]
    async fn a_search_hit_fetches_its_details_and_searches_by_imdb_id() {
        let (r, details) = setup_nzbgeek(Some(Provider::Ids)).await;
        let details = details.unwrap();
        let req = r.requests.create(&ADMIN, search_hit()).await.unwrap();
        assert_eq!(req.state, state::GRABBED, "{:?}", req.reason);
        assert_eq!(details.asked(), ["t_hit"]);
        let searches = r.searches();
        assert_eq!(searches.len(), 1, "{searches:?}");
        assert_eq!(searches[0].q("t"), "movie");
        assert_eq!(searches[0].q("imdbid"), "0133093");
        assert_eq!(searches[0].q("q"), "", "an id search, not a text search");
        let facts = r.titles.title("t_hit").await.unwrap().unwrap();
        assert_eq!(facts.runtime_minutes, Some(100.0));
        assert!(!facts.needs_details());

        // A second search does not fetch the details again.
        r.requests
            .removed(
                req.grab_id.as_deref().unwrap(),
                crate::poll::Removed::BlockAndSearch,
            )
            .await;
        assert_eq!(details.asked(), ["t_hit"]);
    }

    #[tokio::test]
    async fn details_without_the_ids_are_fetched_once() {
        let (r, details) = setup_nzbgeek(Some(Provider::NoIds)).await;
        let details = details.unwrap();
        let req = r.requests.create(&ADMIN, search_hit()).await.unwrap();
        assert_eq!(req.state, state::WANTED);
        r.requests.search_now(&req.id).await.unwrap();
        assert_eq!(details.asked(), ["t_hit"], "once per title");
        assert_eq!(r.searches().len(), 2);
    }

    #[tokio::test]
    async fn a_search_hit_show_fetches_its_details_and_searches_by_tvdb_id() {
        let (r, details) = setup_nzbgeek(Some(Provider::Ids)).await;
        let details = details.unwrap();
        let show = NewRequest {
            metadata_id: "t_hit_show".into(),
            library_id: "ls".into(),
            profile_id: None,
            season: Some(1),
            episodes: vec![2],
            ..Default::default()
        };
        r.requests.create(&ADMIN, show).await.unwrap();
        assert_eq!(details.asked(), ["t_hit_show"]);
        let searches = r.searches();
        assert_eq!(searches.len(), 1, "{searches:?}");
        assert_eq!(searches[0].q("t"), "tvsearch");
        assert_eq!(searches[0].q("tvdbid"), "81189");
        assert_eq!(searches[0].q("season"), "1");
        assert_eq!(searches[0].q("ep"), "2");
    }

    #[tokio::test]
    async fn a_provider_failure_still_searches() {
        let (r, details) = setup_nzbgeek(Some(Provider::Down)).await;
        let details = details.unwrap();
        let req = r.requests.create(&ADMIN, search_hit()).await.unwrap();
        assert_eq!(details.asked(), ["t_hit"]);
        let searches = r.searches();
        assert_eq!(searches.len(), 1, "searched with what is known");
        assert_eq!(searches[0].q("t"), "movie");
        assert_eq!(searches[0].q("q"), "The Movie 2021");
        assert_eq!(req.state, state::WANTED);
        assert_eq!(req.reason.as_deref(), Some("no releases were found"));

        // A failed fetch is tried again on the next search.
        r.requests.search_now(&req.id).await.unwrap();
        assert_eq!(details.asked(), ["t_hit", "t_hit"]);
    }

    #[tokio::test]
    async fn no_results_say_no_releases_were_found() {
        let (r, _) = setup_nzbgeek(None).await;
        let req = r.requests.create(&ADMIN, search_hit()).await.unwrap();
        assert_eq!(req.state, state::WANTED);
        assert_eq!(req.reason.as_deref(), Some("no releases were found"));
    }

    /// An indexer that answers its caps and fails every search.
    fn broken(seen: &Seen) -> kownip_mocks::http::Reply {
        match seen.q("t") {
            "caps" => ok(CAPS),
            _ => kownip_mocks::http::status(http::StatusCode::INTERNAL_SERVER_ERROR),
        }
    }

    #[tokio::test]
    async fn every_indexer_failing_says_why() {
        let r = setup_with(profile_json(), broken, None).await;
        let req = r.requests.create(&ADMIN, film()).await.unwrap();
        assert_eq!(req.state, state::WANTED);
        let reason = req.reason.unwrap();
        assert!(
            reason.starts_with("every indexer failed: ") && reason.len() > 22,
            "{reason}"
        );

        // One indexer answers with nothing, another fails: nothing was found.
        let (r, _) = setup_nzbgeek(None).await;
        let other = FakeHttp::start(broken).await;
        IndexerStore::new(r._db.db().clone())
            .create_indexer(
                "i2",
                &settings("Broken", "newznab", &other.url()),
                &Secret::new("k"),
                Some(true),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let req = r.requests.create(&ADMIN, search_hit()).await.unwrap();
        assert_eq!(req.reason.as_deref(), Some("no releases were found"));
        assert!(other.seen().iter().any(|s| s.q("t") == "movie"));
    }

    fn profile_json() -> serde_json::Value {
        serde_json::json!({
            "name": "HD",
            "items": [
                {"qualities": ["webdl-720p"], "allowed": true},
                {"qualities": ["webdl-1080p"], "allowed": true},
            ],
            "cutoff": 1,
            "upgrade_allowed": true,
            "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
        })
    }

    // --- T8: request options -------------------------------------------------

    /// A request for a series into `ls`. An administrator sees two show
    /// libraries and none is the stored default, so the request names one.
    fn quick(metadata_id: &str) -> NewRequest {
        NewRequest {
            metadata_id: metadata_id.into(),
            library_id: "ls".into(),
            ..Default::default()
        }
    }

    fn with_options(mut new: NewRequest, options: TitleOptions) -> NewRequest {
        new.options = options;
        new
    }

    /// Adds a SABnzbd client on the fake with `priority` and `tags`.
    async fn add_client(r: &R, id: &str, priority: u8, tags: &[&str]) {
        IndexerStore::new(r._db.db().clone())
            .create_client(
                id,
                &ClientSettings {
                    name: format!("SAB {id}"),
                    kind: "sabnzbd".into(),
                    host: "127.0.0.1".into(),
                    port: r.fake.port,
                    use_tls: false,
                    url_base: String::new(),
                    username: String::new(),
                    category: "kownip".into(),
                    priority,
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
                    tags: tags.iter().map(|t| t.to_string()).collect(),
                    path_mappings: Vec::new(),
                },
                &Secret::new("k"),
                Timestamp::now(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_japanese_animation_defaults_to_the_anime_series_type() {
        let r = setup_zoo().await;
        let standard = r.requests.options(&ADMIN, true, "t_show").await.unwrap();
        assert_eq!(standard.defaults.series_type.as_deref(), Some("standard"));
        let anime = r.requests.options(&ADMIN, true, "t_anime").await.unwrap();
        assert_eq!(anime.defaults.series_type.as_deref(), Some("anime"));

        // A request that names no series_type gets the same inferred one.
        let got = r.requests.create(&ADMIN, quick("t_anime")).await.unwrap();
        assert_eq!(got.options.series_type.as_deref(), Some("anime"));
        let got = r.requests.create(&ADMIN, quick("t_show")).await.unwrap();
        assert_eq!(got.options.series_type.as_deref(), Some("standard"));
        // A series_type the request names is kept.
        let named = with_options(
            quick("t_anime"),
            TitleOptions {
                series_type: Some("standard".into()),
                ..Default::default()
            },
        );
        let got = r.requests.create(&ADMIN, named).await.unwrap();
        assert_eq!(got.options.series_type.as_deref(), Some("standard"));
    }

    /// A client says before the request what happens after it.
    #[tokio::test]
    async fn the_options_say_whether_a_request_waits() {
        let r = setup(profile_json()).await;
        let bob = user("u1");
        for (approval, by_user) in [(true, true), (false, false)] {
            r.requests.set_approval(approval);
            for (actor, waits) in [(&bob, by_user), (&ADMIN, false)] {
                let title = film().metadata_id;
                let options = r.requests.options(actor, false, &title).await.unwrap();
                assert_eq!(options.needs_approval, waits, "{}", actor.id);
            }
        }
    }

    #[tokio::test]
    async fn search_false_runs_no_search() {
        let r = setup(profile_json()).await;
        let req = r
            .requests
            .create(
                &ADMIN,
                with_options(
                    film(),
                    TitleOptions {
                        search: false,
                        ..Default::default()
                    },
                ),
            )
            .await
            .unwrap();
        assert_eq!(req.state, state::WANTED);
        assert!(req.searched_at.is_none());
        assert!(!req.options.search);
        assert!(r.searches().is_empty(), "no search at creation");
        // The periodic search leaves it until its retry interval passed.
        r.requests.sweep_once().await;
        assert!(r.searches().is_empty(), "no search on the next sweep");

        // A user's request with search off is not searched at approval.
        r.requests.cancel(&ADMIN, &req.id).await.unwrap();
        r.requests.set_approval(true);
        let pending = r
            .requests
            .create(
                &user("u1"),
                with_options(
                    film(),
                    TitleOptions {
                        search: false,
                        ..Default::default()
                    },
                ),
            )
            .await
            .unwrap();
        assert_eq!(pending.state, state::PENDING);
        let approved = r.requests.approve(&ADMIN, &pending.id).await.unwrap();
        assert_eq!(approved.state, state::WANTED);
        assert!(r.searches().is_empty(), "no search at approval");
    }

    #[tokio::test]
    async fn a_pin_the_tag_rule_refuses_is_refused_when_requested() {
        let r = setup(profile_json()).await;
        add_client(&r, "c3", 9, &["anime"]).await;
        let pin = |tags: Vec<String>, client: &str| TitleOptions {
            client_id: Some(client.into()),
            tags,
            ..Default::default()
        };
        // The untagged film may not use the `anime` client.
        let err = r
            .requests
            .create(&ADMIN, with_options(film(), pin(Vec::new(), "c3")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, RequestError::Invalid("client_id", _)),
            "{err:?}"
        );
        let err = r
            .requests
            .create(&ADMIN, with_options(film(), pin(Vec::new(), "nope")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, RequestError::Invalid("client_id", _)),
            "{err:?}"
        );
        assert!(r
            .requests
            .store()
            .list(&Default::default())
            .await
            .unwrap()
            .items
            .is_empty());

        // The request's own tag lets it, and the grab goes there.
        let req = r
            .requests
            .create(
                &ADMIN,
                with_options(film(), pin(vec!["anime".into()], "c3")),
            )
            .await
            .unwrap();
        assert_eq!(req.state, state::GRABBED, "{:?}", req.reason);
        let grab = r
            .grabs
            .get(req.grab_id.as_deref().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(grab.client_id.as_deref(), Some("c3"));
        assert_eq!(
            grab.target.as_ref().unwrap()["tags"],
            serde_json::json!(["anime"])
        );
    }

    #[tokio::test]
    async fn a_folder_the_library_holds_is_taken() {
        let r = setup(profile_json()).await;
        let root = r.films.path();
        std::fs::create_dir_all(root.join("Taken")).unwrap();
        std::fs::write(root.join("Taken/old.mkv"), b"x").unwrap();
        std::fs::write(root.join("A file"), b"x").unwrap();
        std::fs::create_dir_all(root.join("Empty")).unwrap();
        let folder = |name: &str| TitleOptions {
            folder: Some(name.into()),
            search: false,
            ..Default::default()
        };
        for taken in ["Taken", "A file"] {
            assert_eq!(
                r.requests
                    .create(&ADMIN, with_options(film(), folder(taken)))
                    .await
                    .unwrap_err(),
                RequestError::FolderTaken(taken.into()),
                "{taken}"
            );
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("Empty"), root.join("Link")).unwrap();
            assert_eq!(
                r.requests
                    .create(&ADMIN, with_options(film(), folder("Link")))
                    .await
                    .unwrap_err(),
                RequestError::FolderTaken("Link".into()),
            );
        }
        for free in ["Empty", "New Name"] {
            let req = r
                .requests
                .create(&ADMIN, with_options(film(), folder(free)))
                .await
                .unwrap();
            assert_eq!(req.options.folder.as_deref(), Some(free));
            r.requests.cancel(&ADMIN, &req.id).await.unwrap();
        }
    }

    // --- One open request per season; the POST saves and adds ------------

    /// A setup whose provider does `provider` when asked for details.
    async fn setup_details(provider: Provider) -> (R, Arc<FakeDetails>) {
        let titles = Arc::new(FakeTitles::default());
        let details = Arc::new(FakeDetails {
            titles: Arc::clone(&titles),
            provider,
            asked: Mutex::new(Vec::new()),
            refreshed: Mutex::new(Vec::new()),
        });
        let r = setup_with(
            profile_json(),
            responder,
            Some((titles, Arc::clone(&details) as Arc<dyn TitleDetails>)),
        )
        .await;
        (r, details)
    }

    /// The open requests of `metadata_id`, by season.
    async fn open_of(r: &R, metadata_id: &str) -> Vec<crate::requests::RequestRecord> {
        let mut open = RequestStore::new(r._db.db().clone())
            .open_for_title(metadata_id)
            .await
            .unwrap();
        open.sort_by_key(|r| r.season);
        open
    }

    #[tokio::test]
    async fn a_season_request_while_the_quick_one_is_open_is_covered() {
        // The provider is down: the record with no season stays open.
        let (r, _details) = setup_details(Provider::Down).await;
        let new = |season: Option<u32>| NewRequest {
            metadata_id: "t_new_show".into(),
            library_id: "ls".into(),
            season,
            ..Default::default()
        };
        let (made, task) = r.requests.create_now(&ADMIN, new(None)).await.unwrap();
        task.unwrap().await.unwrap();
        let quick = r
            .requests
            .get_for(&ADMIN, &made.records[0].id)
            .await
            .unwrap();
        assert_eq!((quick.season, quick.state.as_str()), (None, state::WANTED));
        assert_eq!(
            quick.reason.as_deref(),
            Some("no seasons are known for this show yet; the periodic search tries again")
        );
        assert_eq!(
            r.titles.in_library("t_new_show", "ls"),
            Some(Some("standard".into())),
            "the series stays in the library"
        );

        for again in [new(Some(2)), new(None)] {
            let (got, task) = r.requests.create_now(&ADMIN, again).await.unwrap();
            assert_eq!(got.records[0].id, quick.id, "covered by the open record");
            assert!(got.changed.is_empty() && task.is_none() && !got.searching);
        }
        // The specials are not in it.
        let (specials, _) = r.requests.create_now(&ADMIN, new(Some(0))).await.unwrap();
        assert_ne!(specials.records[0].id, quick.id);
        assert_eq!(open_of(&r, "t_new_show").await.len(), 2);
    }
}

// --- on-demand imports -----------------------------------------------------

mod on_demand {}

// --- D8: approval switch and library defaults ---------------------------

mod request_settings {}

/// The title is English and the profile refuses every other language, as the
/// public guides do it.
#[tokio::test]
async fn a_release_with_no_language_counts_as_one_in_the_original_language() {
    const NAMES: [(&str, &str); 6] = [
        ("The.Movie.2021.1080p.WEB-DL.H.264-PLAIN", ""),
        ("The.Movie.2021.GERMAN.1080p.WEB-DL.H.264-NAMED", ""),
        ("The.Movie.2021.GERMAN.DL.1080p.WEB-DL.H.264-DUAL", ""),
        ("The.Movie.2021.1080p.WEB-DL.H.264-GIVEN", "German"),
        // What the indexer gives wins over the name.
        ("The.Movie.2021.GERMAN.1080p.WEB-DL.H.264-WRONG", "English"),
        ("The.Movie.2021.FRENCH.MULTi.1080p.WEB-DL.H.264-MANY", ""),
    ];
    let nzb = FakeHttp::start(|seen: &Seen| match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok(feed(&NAMES.map(|(name, language)| {
            let attr = format!(r#"<newznab:attr name="language" value="{language}"/>"#);
            item(name, 4 * GIB, if language.is_empty() { "" } else { &attr })
        }))),
    })
    .await;
    let s = setup().await;
    let quality = QualityStore::new(s._db.db().clone());
    let format = serde_json::from_value(json!({
        "name": "Not Original",
        "conditions": [{"type": "language", "value": "Original", "negate": true, "required": true}],
    }))
    .unwrap();
    let now = Timestamp::now();
    quality.create_format("no", &format, now).await.unwrap();
    let mut strict = profile();
    strict.scores = vec![moss_release::FormatScore {
        format: "no".into(),
        score: -10_000,
    }];
    quality.update_profile("p1", &strict, now).await.unwrap();
    let mut indexer = settings("Usenet", "newznab", &nzb.url());
    let key = Secret::new("k");
    s.indexers
        .create_indexer("i1", &indexer, &key, Some(true), now)
        .await
        .unwrap();

    let groups = |original: Option<&str>| {
        let input = SearchInput {
            original_language: original.map(str::to_string),
            ..movie_input()
        };
        let searcher = &s.searcher;
        async move {
            let outcome = searcher.search(&input).await.unwrap();
            assert_eq!(outcome.found.len(), NAMES.len());
            let mut taken: Vec<String> = outcome
                .found
                .iter()
                .filter(|f| f.accepted())
                .map(|f| f.item.title.rsplit('-').next().unwrap().to_string())
                .collect();
            taken.sort();
            taken
        }
    };
    assert_eq!(groups(Some("English")).await, ["DUAL", "PLAIN", "WRONG"]);
    assert_eq!(
        groups(Some("German")).await,
        ["DUAL", "GIVEN", "NAMED", "PLAIN"]
    );
    // Nobody knows the original language: a release that says none is taken,
    // else such a title would never get one.
    assert_eq!(groups(None).await, ["PLAIN"]);

    // The administrator says what MULTi stands for at this indexer.
    indexer.multi_languages = vec!["Original".into()];
    s.indexers
        .update_indexer("i1", &indexer, None, Some(true), now)
        .await
        .unwrap();
    assert_eq!(
        groups(Some("English")).await,
        ["DUAL", "MANY", "PLAIN", "WRONG"]
    );
}
