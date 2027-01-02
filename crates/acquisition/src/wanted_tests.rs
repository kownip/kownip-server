//! Wanted engine tests against a fake indexer and SABnzbd.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::titles::TitleSearch;
use super::wanted::{self, RssResult, Wanted, WantedResult};
use crate::clients::model::{ClientSettings, IndexerSettings};
use crate::clients::store::Store as AcqStore;
use crate::quality::Store as QualityStore;
use kownip_mocks::http::{ok, FakeHttp, Seen};
use moss_catalog::{
    Episode, Library, Movie, Season, Series, VideoFile, KIND_MOVIES, KIND_SHOWS, OWNER_EPISODE,
    OWNER_MOVIE, TITLE_MOVIE, TITLE_SERIES,
};
use moss_jobs::tasks::{JobState, Options, Scheduler, Store as TaskStore};
use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Profile;

const GIB: u64 = 1 << 30;

const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid,tmdbid"/>
  <tv-search available="yes" supportedParams="q,tvdbid,season,ep"/>
</searching></caps>"#;

const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#;

/// What the fake indexer lists for every request: `(title, pubDate)`.
type Feed = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// Stops the fake indexer at a step until the test goes on, to change
/// something while a search runs. The test needs a multi-thread runtime.
#[derive(Default)]
struct Pause {
    at: Mutex<Option<&'static str>>,
    reached: std::sync::atomic::AtomicBool,
}

impl Pause {
    /// A search for releases.
    const LIST: &'static str = "list";
    /// The file of the release to download.
    const FILE: &'static str = "file";

    fn at(&self, step: &'static str) {
        self.reached
            .store(false, std::sync::atomic::Ordering::SeqCst);
        *self.at.lock().unwrap() = Some(step);
    }

    fn pass(&self, step: &str) {
        if *self.at.lock().unwrap() != Some(step) {
            return;
        }
        // The test's other work goes on: its runtime gets another thread.
        tokio::task::block_in_place(|| {
            while *self.at.lock().unwrap() == Some(step) {
                self.reached
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
    }

    /// Runs `change` when `work` is at the step, then lets `work` end.
    async fn during<T>(
        &self,
        work: impl std::future::Future<Output = T>,
        change: impl std::future::Future,
    ) -> T {
        let change = async {
            for _ in 0..5000 {
                if self.reached.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            let reached = self.reached.load(std::sync::atomic::Ordering::SeqCst);
            if reached {
                change.await;
            }
            *self.at.lock().unwrap() = None;
            assert!(reached, "the step was never reached");
        };
        tokio::join!(work, change).0
    }
}

fn responder(feed: Feed, pause: Arc<Pause>) -> impl Fn(&Seen) -> kownip_mocks::http::Reply {
    move |seen: &Seen| {
        if seen.path.starts_with("/get/") {
            pause.pass(Pause::FILE);
            return ok(NZB);
        }
        if seen.path == "/api" && !seen.q("mode").is_empty() {
            return match seen.q("mode") {
                "addfile" | "addurl" => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#),
                _ => ok("{}"),
            };
        }
        if seen.q("t") == "caps" {
            return ok(CAPS);
        }
        pause.pass(Pause::LIST);
        let host = seen
            .headers
            .get("host")
            .map(|h| h.to_str().unwrap().to_string())
            .unwrap_or_default();
        let items: String = feed
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(n, (t, date))| {
                let date = date
                    .as_ref()
                    .map(|d| format!("<pubDate>{d}</pubDate>"))
                    .unwrap_or_default();
                format!(
                    r#"<item><title>{t}</title><guid>g{n}-{t}</guid>{date}
                    <link>http://{host}/get/{n}</link>
                    <newznab:attr name="size" value="{GIB}"/></item>"#
                )
            })
            .collect();
        ok(format!(
            r#"<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>{items}</channel></rss>"#
        ))
    }
}

fn profile(name: &str, qualities: &[&str], cutoff: usize, upgrades: bool) -> Profile {
    let items: Vec<Value> = qualities
        .iter()
        .map(|q| json!({"qualities": [q], "allowed": true}))
        .collect();
    serde_json::from_value(json!({
        "name": name,
        "items": items,
        "cutoff": cutoff,
        "upgrade_allowed": upgrades,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap()
}

fn indexer(name: &str, url: &str, rss: bool) -> IndexerSettings {
    IndexerSettings {
        name: name.into(),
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
        limit_period: Default::default(),
        search_pages: 1,
        cache_minutes: 0,
        download_client_id: None,
        tags: Vec::new(),
        rss,
        multi_languages: Vec::new(),
    }
}

struct Env {
    catalog: Arc<moss_catalog::Store>,
    search: Arc<TitleSearch>,
    wanted: Arc<Wanted>,
    acq: AcqStore,
    feed: Feed,
    fake: FakeHttp,
    pause: Arc<Pause>,
    scheduler: Arc<Scheduler>,
    tasks: Arc<TaskStore>,
    db: dbtest::TestDb,
    roots: Vec<tempfile::TempDir>,
}

async fn env() -> Env {
    let db = dbtest::open_test_db().await;
    let feed: Feed = Arc::default();
    let pause = Arc::<Pause>::default();
    let fake = FakeHttp::start(responder(Arc::clone(&feed), Arc::clone(&pause))).await;
    let catalog = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let quality = QualityStore::new(db.db().clone());
    // "A 720p" is made first, so it is the server default profile.
    for (id, p) in [
        ("pa", profile("A 720p", &["webdl-720p"], 0, false)),
        ("hd", profile("HD", &["webdl-720p", "webdl-1080p"], 1, true)),
        (
            "nu",
            profile("No upgrades", &["webdl-720p", "webdl-1080p"], 1, false),
        ),
    ] {
        quality
            .create_profile(id, &p, Timestamp::now())
            .await
            .unwrap();
    }
    let acq = AcqStore::new(db.db().clone());
    acq.create_indexer(
        "i1",
        &indexer("Feed", &fake.url(), true),
        &Secret::new("k1"),
        Some(true),
        Timestamp::now(),
    )
    .await
    .unwrap();
    acq.create_client(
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
    let tasks = Arc::new(TaskStore::new(db.db().clone()));
    let scheduler = Arc::new(Scheduler::new(
        Arc::clone(&tasks),
        Options {
            procs: 2,
            ..Options::default()
        },
    ));
    let search = Arc::new(TitleSearch::from_db(
        db.db().clone(),
        crate::poll::PollWaker::default(),
    ));
    let wanted = Arc::new(Wanted::new(Arc::clone(&search)));
    wanted::register(&scheduler, &wanted).unwrap();
    Env {
        catalog,
        search,
        wanted,
        acq,
        feed,
        fake,
        pause,
        scheduler,
        tasks,
        db,
        roots: Vec::new(),
    }
}

fn quiet<T>(_: &T) {}
fn no_warn(m: String) {
    panic!("unexpected warning: {m}");
}

impl Env {
    fn list(&self, titles: &[&str]) {
        *self.feed.lock().unwrap() = titles.iter().map(|t| (t.to_string(), None)).collect();
    }

    fn list_dated(&self, titles: &[(&str, &str)]) {
        *self.feed.lock().unwrap() = titles
            .iter()
            .map(|(t, d)| (t.to_string(), Some(d.to_string())))
            .collect();
    }

    /// The searches the indexers saw (not caps, not grabs).
    fn searches(&self) -> Vec<Seen> {
        self.fake
            .seen()
            .into_iter()
            .filter(|s| s.path == "/api" && s.q("mode").is_empty() && s.q("t") != "caps")
            .collect()
    }

    fn grabs_sent(&self) -> usize {
        self.fake
            .seen()
            .into_iter()
            .filter(|s| s.path == "/api" && matches!(s.q("mode"), "addfile" | "addurl"))
            .count()
    }

    async fn exec(&self, sql: &str, args: &[&str]) {
        let mut q = self.db.db().query(sql);
        for a in args {
            q = q.bind(*a);
        }
        q.execute(self.db.db()).await.unwrap();
    }

    async fn library(&mut self, kind: &str, profile: &str) -> Library {
        let root = tempfile::tempdir().unwrap();
        let mut library = Library {
            name: kind.to_string(),
            kind: kind.to_string(),
            root_path: root.path().to_str().unwrap().to_string(),
            ..Library::default()
        };
        self.catalog.create_library(&mut library).await.unwrap();
        self.acq
            .set_library_profile(&library.id, profile)
            .await
            .unwrap();
        self.roots.push(root);
        library
    }

    /// A monitored film "The Movie" (2021, TMDB 603), out on digital since
    /// 2020.
    async fn movie(&self, library: &Library) -> Movie {
        let mut movie = Movie {
            library_id: library.id.clone(),
            title: "The Movie".into(),
            sort_title: "The Movie".into(),
            year: 2021,
            runtime_s: 7200,
            ..Movie::default()
        };
        self.catalog.create_movie(&mut movie).await.unwrap();
        self.exec(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, ?, ?)",
            &[TITLE_MOVIE, &movie.id, "tmdb", "603"],
        )
        .await;
        self.db
            .db()
            .query(
                "UPDATE movies SET monitored = ?, digital_release_date = '2020-01-01' WHERE id = ?",
            )
            .bind(true)
            .bind(movie.id.as_str())
            .execute(self.db.db())
            .await
            .unwrap();
        movie
    }

    /// A monitored series "Show" (TVDB 81189) whose episodes `(season,
    /// number)` all aired and are monitored, by `"s.e"`.
    async fn series(
        &self,
        library: &Library,
        episodes: &[(i64, i64)],
    ) -> (Series, std::collections::BTreeMap<String, Episode>) {
        let mut series = Series {
            library_id: library.id.clone(),
            title: "Show".into(),
            sort_title: "Show".into(),
            year: 2020,
            ..Series::default()
        };
        self.catalog.create_series(&mut series).await.unwrap();
        self.exec(
            "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, ?, ?)",
            &[TITLE_SERIES, &series.id, "tvdb", "81189"],
        )
        .await;
        let mut seasons: std::collections::BTreeMap<i64, Season> = Default::default();
        let mut out = std::collections::BTreeMap::new();
        for (s, e) in episodes {
            if !seasons.contains_key(s) {
                let mut season = Season {
                    series_id: series.id.clone(),
                    number: *s,
                    ..Season::default()
                };
                self.catalog.create_season(&mut season).await.unwrap();
                seasons.insert(*s, season);
            }
            let mut episode = Episode {
                season_id: seasons[s].id.clone(),
                series_id: series.id.clone(),
                number: *e,
                absolute_number: (*s - 1) * 10 + *e,
                title: format!("E{e}"),
                air_date: "2020-01-01".into(),
                runtime_s: 1500,
                ..Episode::default()
            };
            self.catalog.save_episode(&mut episode).await.unwrap();
            out.insert(format!("{s}.{e}"), episode);
        }
        for table in ["series", "seasons", "episodes"] {
            let column = if table == "series" { "id" } else { "series_id" };
            self.db
                .db()
                .query(&format!(
                    "UPDATE {table} SET monitored = ? WHERE {column} = ?"
                ))
                .bind(true)
                .bind(series.id.as_str())
                .execute(self.db.db())
                .await
                .unwrap();
        }
        (series, out)
    }

    async fn file(&self, library: &Library, owner_kind: &str, owner_id: &str, rel: &str) {
        let mut file = VideoFile {
            owner_kind: owner_kind.to_string(),
            owner_id: owner_id.to_string(),
            library_id: library.id.clone(),
            rel_path: rel.to_string(),
            size: 100,
            mtime: Timestamp(1_000),
            version: "v1".to_string(),
            ..VideoFile::default()
        };
        self.catalog
            .save_video_file(&mut file, &mut [])
            .await
            .unwrap();
    }

    /// A file an import wrote at `rel` from the release `release`: the
    /// import mark, then the scan's save (which takes the mark).
    async fn imported_file(
        &self,
        library: &Library,
        owner_kind: &str,
        owner_id: &str,
        rel: &str,
        release: &str,
    ) {
        moss_catalog::file_quality::put_import_mark(
            self.db.db(),
            &library.id,
            rel,
            release,
            None,
            None,
        )
        .await
        .unwrap();
        self.file(library, owner_kind, owner_id, rel).await;
    }

    async fn searched_at(&self, table: &str, id: &str) -> Option<i64> {
        self.db
            .db()
            .query(&format!("SELECT searched_at FROM {table} WHERE id = ?"))
            .bind(id)
            .fetch_one(self.db.db())
            .await
            .unwrap()
            .get("searched_at")
            .unwrap()
    }

    async fn missing(&self) -> WantedResult {
        self.wanted.missing(&quiet, &no_warn).await.unwrap()
    }

    async fn cutoff(&self) -> WantedResult {
        self.wanted.cutoff(&quiet, &no_warn).await.unwrap()
    }

    async fn rss(&self) -> RssResult {
        self.wanted.rss(&quiet, &no_warn).await.unwrap()
    }

    /// Starts job `kind`, runs the scheduler until it ends, and returns the
    /// job's result.
    async fn run_job(&self, kind: &'static str) -> Value {
        let (job, promoted) = wanted::job(kind)
            .start_for(&self.scheduler, String::new())
            .await
            .unwrap();
        assert!(!promoted, "no job is active");
        assert_eq!(job.kind, kind);
        assert_eq!(job.key, kind);
        let token = tokio_util::sync::CancellationToken::new();
        let run = {
            let scheduler = Arc::clone(&self.scheduler);
            let token = token.clone();
            tokio::spawn(async move { scheduler.run(token).await })
        };
        let mut job = self.tasks.get_job(&job.id).await.unwrap();
        for _ in 0..400 {
            if matches!(job.state, JobState::Completed | JobState::Failed) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            job = self.tasks.get_job(&job.id).await.unwrap();
        }
        token.cancel();
        let _ = run.await;
        assert_eq!(job.state, JobState::Completed, "{}", job.error);
        serde_json::from_str(job.result.as_ref().unwrap().get()).unwrap()
    }
}

// --- film availability --------------------------------------------------------

// --- wanted-missing -------------------------------------------------------------

#[tokio::test]
async fn the_missing_job_searches_and_grabs_missing_items() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    let shows = env.library(KIND_SHOWS, "hd").await;
    let movie = env.movie(&films).await;
    let (_, eps) = env.series(&shows, &[(1, 1), (1, 2)]).await;
    // 1.2 has a file: not missing.
    env.file(
        &shows,
        OWNER_EPISODE,
        &eps["1.2"].id,
        "Show/Season 01/Show.S01E02.720p.WEB-DL.H.264-OLD.mkv",
    )
    .await;
    env.list(&[
        "The.Movie.2021.1080p.WEB-DL.H.264-GRP",
        "Show.S01E01.720p.WEB-DL.H.264-GRP",
    ]);
    let result = env.run_job(wanted::JOB_MISSING).await;
    assert_eq!(result["titles"], 2, "{result}");
    assert_eq!(result["wanted"], 2, "{result}");
    assert_eq!(result["searched"], 2);
    assert_eq!(result["grabbed"], 2, "{result}");
    assert_eq!(result["nothing_found"], 0);
    assert_eq!(result["grabs"].as_array().unwrap().len(), 2);
    assert_eq!(env.searches().len(), 2);
    assert_eq!(env.grabs_sent(), 2);
    assert!(env.searched_at("movies", &movie.id).await.is_some());
    assert!(env.searched_at("episodes", &eps["1.1"].id).await.is_some());
    assert!(env.searched_at("episodes", &eps["1.2"].id).await.is_none());

    // The next run skips both: searched within 24 hours and an open grab.
    let again = env.missing().await;
    assert_eq!(again.wanted, 0);
    assert_eq!(again.skipped_recent, 2);
    assert_eq!(env.searches().len(), 2);
}

#[tokio::test]
async fn an_item_with_an_open_grab_is_skipped() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);
    assert_eq!(env.missing().await.grabbed, 1);
    env.exec("UPDATE movies SET searched_at = NULL", &[]).await;
    let result = env.missing().await;
    assert_eq!(result.skipped_in_flight, 1);
    assert_eq!(result.wanted, 0);
    assert_eq!(env.grabs_sent(), 1);
}

#[tokio::test]
async fn an_item_whose_import_failed_is_skipped() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);
    assert_eq!(env.missing().await.grabbed, 1);
    env.exec("UPDATE grabs SET state = 'import_failed'", &[])
        .await;
    env.exec("UPDATE movies SET searched_at = NULL", &[]).await;
    let result = env.missing().await;
    assert_eq!(result.skipped_in_flight, 1);
    assert_eq!(result.wanted, 0);
    assert_eq!(env.grabs_sent(), 1, "it waits for an administrator");
}

/// A film grabbed by the wanted job (no request), then failed: the grab id
/// and the two releases the indexer lists.
async fn failed_grab(env: &mut Env) -> String {
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    env.list(&[
        "The.Movie.2021.1080p.WEB-DL.H.264-BEST",
        "The.Movie.2021.720p.WEB-DL.H.264-NEXT",
    ]);
    assert_eq!(env.missing().await.grabbed, 1);
    let grabs = super::grab::GrabStore::new(env.db.db().clone());
    let grab = grabs.active().await.unwrap().remove(0);
    assert_eq!(grab.release_title, "The.Movie.2021.1080p.WEB-DL.H.264-BEST");
    super::blocklist::Blocklist::new(env.db.db().clone())
        .add(
            &grab.release_title,
            None,
            grab.protocol,
            grab.indexer_id.as_deref(),
            grab.info_url.as_deref(),
            Some(&grab.id),
            "CRC failed",
            Timestamp::now(),
        )
        .await
        .unwrap();
    grabs
        .put_state(&grab.id, "failed", Some("CRC failed"), Timestamp::now())
        .await
        .unwrap();
    grab.id
}

fn redownload(env: &Env) -> super::redownload::Redownload {
    super::redownload::Redownload::new(
        env.db.db().clone(),
        super::requests::RequestStore::new(env.db.db().clone()),
        Arc::clone(&env.search),
        moss_platform::background::Background::new(),
    )
}

#[tokio::test]
async fn a_failed_grab_without_a_request_is_searched_again() {
    use super::poll::GrabEvents;
    let mut env = env().await;
    let id = failed_grab(&mut env).await;
    redownload(&env)
        .failed(&id, "CRC failed", true, false)
        .await;
    // The row is written after the client took the release.
    let grabs = super::grab::GrabStore::new(env.db.db().clone());
    let mut waited = 0;
    while grabs.active().await.unwrap().is_empty() && waited < 400 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        waited += 1;
    }
    assert_eq!(env.grabs_sent(), 2, "the next release is grabbed");
    let next = grabs.active().await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(
        next[0].release_title,
        "The.Movie.2021.720p.WEB-DL.H.264-NEXT"
    );
}

/// CT1: a search again that finds the release an active grab is already
/// downloading logs that at info, not as a failed search.
#[tokio::test]
async fn a_research_that_finds_the_release_already_coming_says_so_at_info() {
    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
        type Writer = Log;
        fn make_writer(&'a self) -> Log {
            self.clone()
        }
    }

    let mut env = env().await;
    let shows = env.library(KIND_SHOWS, "hd").await;
    env.series(&shows, &[(1, 1)]).await;
    env.list(&["Show.S01E01.1080p.WEB-DL.H.264-BEST"]);
    assert_eq!(env.missing().await.grabbed, 1);
    let grabs = super::grab::GrabStore::new(env.db.db().clone());
    let active = grabs.active().await.unwrap().remove(0);
    // An earlier grab of the same episode, of another release, failed.
    env.exec(
        "INSERT INTO grabs (id, client_id, client_name, client_item_id, protocol, indexer_id, \
         release_title, guid, target, state, created_at, updated_at) \
         SELECT 'old', client_id, client_name, 'old-item', protocol, indexer_id, \
         'Show.S01E01.720p.WEB-DL.H.264-OLD', 'old-guid', target, 'failed', created_at, updated_at \
         FROM grabs WHERE id = ?",
        &[&active.id],
    )
    .await;

    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .finish();
    let guard = moss_platform::testlog::capture(subscriber);
    redownload(&env).research("old").await;
    drop(guard);
    let text = String::from_utf8(log.0.lock().expect("log").clone()).expect("utf-8");
    let line = text
        .lines()
        .find(|l| l.contains("redownload: a release is already on its way"))
        .unwrap_or_else(|| panic!("no info line in {text}"));
    assert!(line.contains("INFO"), "{line}");
    assert!(line.contains(&active.id), "names the active grab: {line}");
    assert!(!text.contains("the search failed"), "{text}");
    assert_eq!(grabs.active().await.unwrap().len(), 1, "no second grab");
}

#[tokio::test]
async fn a_failed_grab_is_not_searched_when_the_client_says_no() {
    use super::poll::GrabEvents;
    let mut env = env().await;
    let id = failed_grab(&mut env).await;
    redownload(&env)
        .failed(&id, "CRC failed", false, false)
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.grabs_sent(), 1);
}

#[tokio::test]
async fn a_grab_a_request_holds_is_left_to_the_request() {
    let mut env = env().await;
    let id = failed_grab(&mut env).await;
    let store = super::requests::RequestStore::new(env.db.db().clone());
    store
        .insert(&super::requests::RequestRecord {
            id: "r1".into(),
            user_id: "u1".into(),
            metadata_id: "t1".into(),
            kind: "movie".into(),
            library_id: "lm".into(),
            profile_id: "hd".into(),
            season: None,
            episodes: Vec::new(),
            state: "grabbed".into(),
            reason: None,
            grab_id: Some(id.clone()),
            approved_by: None,
            searched_at: None,
            created_at: Timestamp(1_700_000_000_000),
            updated_at: Timestamp(1_700_000_000_000),
            options: Default::default(),
            job_id: None,
            retry_at: None,
            retry_count: 0,
        })
        .await
        .unwrap();
    redownload(&env).research(&id).await;
    assert_eq!(env.grabs_sent(), 1, "Requests searches, not Redownload");
}

#[tokio::test]
async fn a_grab_removed_with_block_and_search_is_searched_again_but_not_otherwise() {
    use super::poll::{GrabEvents, Removed};
    let mut env = env().await;
    let id = failed_grab(&mut env).await;
    redownload(&env).removed(&id, Removed::Cancel).await;
    redownload(&env).removed(&id, Removed::BlockOnly).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.grabs_sent(), 1, "not blocked, or blocked only: nothing");
    redownload(&env).removed(&id, Removed::BlockAndSearch).await;
    let mut waited = 0;
    while env.grabs_sent() < 2 && waited < 100 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        waited += 1;
    }
    assert_eq!(env.grabs_sent(), 2);
}

#[tokio::test]
async fn an_indexer_the_title_tags_exclude_is_not_asked() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    let movie = env.movie(&films).await;
    let mut settings = indexer("Feed", &env.fake.url(), true);
    settings.tags = vec!["4k".into()];
    env.acq
        .update_indexer("i1", &settings, None, Some(true), Timestamp::now())
        .await
        .unwrap();
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);
    // The film has no tags: a tagged indexer is not for it.
    let result = env.missing().await;
    assert_eq!(result.nothing_found, 1);
    assert!(env.searches().is_empty());

    // Sharing the tag lets it in.
    env.exec(
        "INSERT INTO title_tags (title_kind, title_id, tag, added_at) VALUES (?, ?, '4k', 0)",
        &[TITLE_MOVIE, &movie.id],
    )
    .await;
    env.exec("UPDATE movies SET searched_at = NULL", &[]).await;
    let result = env.missing().await;
    assert_eq!(result.grabbed, 1);
    assert_eq!(env.searches().len(), 1);
}

// --- wanted-cutoff --------------------------------------------------------------

// --- rss-sync ------------------------------------------------------------------

#[tokio::test]
async fn the_rss_job_does_not_read_an_indexer_with_rss_off() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    env.acq
        .update_indexer(
            "i1",
            &indexer("Feed", &env.fake.url(), false),
            None,
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    env.acq
        .create_indexer(
            "i2",
            &indexer("Second", &env.fake.url(), true),
            &Secret::new("k2"),
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    env.list_dated(&[(
        "The.Movie.2021.1080p.WEB-DL.H.264-GRP",
        "Tue, 14 Nov 2023 22:13:20 +0000",
    )]);
    let result = env.rss().await;
    assert_eq!(result.indexers.len(), 1);
    assert_eq!(result.indexers[0].indexer_id, "i2");
    assert_eq!(result.grabbed, 1);
    let searches = env.searches();
    assert_eq!(searches.len(), 1);
    assert_eq!(searches[0].q("apikey"), "k2");
}

#[tokio::test]
async fn the_rss_job_grabs_a_season_pack_only_when_the_whole_season_is_wanted() {
    let mut env = env().await;
    let shows = env.library(KIND_SHOWS, "hd").await;
    let (_, eps) = env.series(&shows, &[(1, 1), (1, 2), (2, 1), (2, 2)]).await;
    // Season 2 has a file at the cutoff: its pack is not wanted.
    env.file(
        &shows,
        OWNER_EPISODE,
        &eps["2.1"].id,
        "Show/Season 02/Show.S02E01.1080p.WEB-DL.H.264-TOP.mkv",
    )
    .await;
    env.list_dated(&[
        (
            "Show.S01.1080p.WEB-DL.H.264-PACK",
            "Tue, 14 Nov 2023 22:13:20 +0000",
        ),
        (
            "Show.S01E01.1080p.WEB-DL.H.264-ONE",
            "Tue, 14 Nov 2023 22:13:00 +0000",
        ),
        (
            "Show.S02.1080p.WEB-DL.H.264-PACK",
            "Tue, 14 Nov 2023 22:12:00 +0000",
        ),
    ]);
    let result = env.rss().await;
    assert_eq!(result.not_wanted, 1, "{result:?}");
    assert_eq!(result.matched, 2);
    // The pack goes first; the single episode it covers is then in flight.
    assert_eq!(result.grabbed, 1);
    assert_eq!(result.skipped_in_flight, 1);
    assert_eq!(result.grabs[0].kind, "season");
    assert_eq!(result.grabs[0].season, Some(1));
    assert_eq!(env.grabs_sent(), 1);
}

#[tokio::test]
async fn a_season_pack_is_judged_by_all_its_aired_episodes() {
    let mut env = env().await;
    let shows = env.library(KIND_SHOWS, "hd").await;
    // Every release of the feed has 1 GiB, and an episode 25 minutes: 41 MB
    // per minute for one episode, 20 for two.
    env.series(&shows, &[(1, 1), (1, 2), (2, 1)]).await;
    env.exec(
        "INSERT INTO quality_sizes (quality, min_mb, preferred_mb, max_mb) VALUES ('webdl-1080p', 15, 20, 30)",
        &[],
    )
    .await;
    let date = "Tue, 14 Nov 2023 22:13:20 +0000";
    env.list_dated(&[
        ("Show.S01.1080p.WEB-DL.H.264-TWO", date),
        ("Show.S02.1080p.WEB-DL.H.264-ONE", date),
    ]);
    let result = env.rss().await;
    assert_eq!(result.matched, 2, "{result:?}");
    assert_eq!(result.grabbed, 1, "{result:?}");
    assert_eq!(result.grabs[0].season, Some(1));
}

#[tokio::test]
async fn the_rss_job_respects_title_tags() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    let mut settings = indexer("Feed", &env.fake.url(), true);
    settings.tags = vec!["4k".into()];
    env.acq
        .update_indexer("i1", &settings, None, Some(true), Timestamp::now())
        .await
        .unwrap();
    env.list_dated(&[(
        "The.Movie.2021.1080p.WEB-DL.H.264-GRP",
        "Tue, 14 Nov 2023 22:13:20 +0000",
    )]);
    let result = env.rss().await;
    assert_eq!(result.new_items, 1);
    assert_eq!(result.not_wanted, 1);
    assert_eq!(result.grabbed, 0);
    assert_eq!(env.grabs_sent(), 0);
}

#[tokio::test]
async fn a_job_already_active_is_not_started_again() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    let first = wanted::start(&env.scheduler, wanted::JOB_MISSING)
        .await
        .unwrap();
    assert!(matches!(first, wanted::Start::Started(_)), "{first:?}");
    let second = wanted::start(&env.scheduler, wanted::JOB_MISSING)
        .await
        .unwrap();
    assert!(matches!(second, wanted::Start::Running), "{second:?}");
}

// --- a held file (D19) ------------------------------------------------------

/// The group `GRP` scores 100; profile `fm` (720p and 1080p WEB-DL, cutoff
/// 1080p, upgrades on) stops at a format score of `format_cutoff`.
async fn group_scored_profile(env: &Env, id: &str, format_cutoff: i32) {
    let quality = QualityStore::new(env.db.db().clone());
    if quality.list_formats().await.unwrap().is_empty() {
        let format: moss_release::CustomFormat = serde_json::from_value(json!({
            "name": "Good group",
            "conditions": [{"type": "group", "pattern": "GRP"}],
        }))
        .unwrap();
        quality
            .create_format("grp", &format, Timestamp::now())
            .await
            .unwrap();
    }
    let profile: Profile = serde_json::from_value(json!({
        "name": format!("Formats {id}"),
        "items": [
            {"qualities": ["webdl-720p"], "allowed": true},
            {"qualities": ["webdl-1080p"], "allowed": true},
        ],
        "cutoff": 1,
        "upgrade_allowed": true,
        "formats": {"min": 0, "cutoff": format_cutoff, "min_upgrade": 1},
        "scores": [{"format": "grp", "score": 100}],
    }))
    .unwrap();
    quality
        .create_profile(id, &profile, Timestamp::now())
        .await
        .unwrap();
}

const SAME: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";

/// The manual search of film `id`: every release is refused, the one the
/// file came from as not an upgrade.
async fn assert_manual_search_refuses_all(env: &Env, id: &str) {
    use moss_release::{Reason, RejectionCode};
    let input = env.search.movie_input(id).await.unwrap();
    assert!(input.held.is_some(), "the held file reaches the search");
    let outcome = env.search.searcher().search(&input).await.unwrap();
    assert!(!outcome.found.is_empty());
    for found in &outcome.found {
        assert!(
            !found.decision.accepted(),
            "{} was accepted",
            found.item.title
        );
    }
    let same = outcome
        .found
        .iter()
        .find(|f| f.item.title == SAME)
        .expect("the same release is listed");
    assert_eq!(same.decision.upgrade, Some(Reason::FormatScoreNotHigher));
    assert!(same
        .decision
        .rejections
        .iter()
        .any(|r| r.code == RejectionCode::Upgrade(Reason::FormatScoreNotHigher)));
}

/// A film whose file (a stream marker or a renamed video file) meets the
/// quality and format cutoffs is wanted by no job, its title search grabs
/// nothing, and a manual search refuses every release. The file name lost
/// the group, so the release the file came from must give its score.
#[tokio::test]
async fn a_held_file_at_the_cutoff_is_not_wanted_and_grabs_nothing() {
    for rel in [
        "The Movie (2021)/The Movie (2021) WEBDL-1080p.kownip-stream",
        "The Movie (2021)/The Movie (2021) WEBDL-1080p.mkv",
    ] {
        let mut env = env().await;
        group_scored_profile(&env, "fm", 100).await;
        let films = env.library(KIND_MOVIES, "fm").await;
        let movie = env.movie(&films).await;
        env.imported_file(&films, OWNER_MOVIE, &movie.id, rel, SAME)
            .await;
        env.list(&[SAME, "The.Movie.2021.1080p.WEB-DL.H.264-OTHER"]);

        assert_eq!(env.missing().await.wanted, 0, "{rel}");
        assert_eq!(env.cutoff().await.wanted, 0, "{rel}");
        assert_eq!(env.rss().await.grabbed, 0, "{rel}");
        assert_eq!(env.grabs_sent(), 0, "{rel}");

        let result = env
            .search
            .search_title(
                super::titles::TitleKind::Movie,
                &movie.id,
                super::holds::How::ByHand,
                &quiet,
            )
            .await
            .unwrap();
        assert_eq!(result.wanted, 1, "a film is searched by hand: {rel}");
        assert_eq!(result.grabbed, 0, "{rel}");
        assert_eq!(result.nothing_found, 1, "{rel}");
        assert_eq!(env.grabs_sent(), 0, "{rel}");

        assert_manual_search_refuses_all(&env, &movie.id).await;
    }
}

/// The live case: the format cutoff is out of reach, so the file is below
/// the cutoff and the cutoff job searches it, but the release the file came
/// from is never an upgrade over it.
#[tokio::test]
async fn the_release_a_held_file_came_from_is_never_an_upgrade() {
    let mut env = env().await;
    group_scored_profile(&env, "fx", 10_000).await;
    let films = env.library(KIND_MOVIES, "fx").await;
    let movie = env.movie(&films).await;
    env.imported_file(
        &films,
        OWNER_MOVIE,
        &movie.id,
        "The Movie (2021)/The Movie (2021) WEBDL-1080p.kownip-stream",
        SAME,
    )
    .await;
    env.list(&[SAME]);
    assert_eq!(env.missing().await.wanted, 0);
    let result = env.cutoff().await;
    assert_eq!(result.wanted, 1);
    assert_eq!(result.grabbed, 0);
    assert_eq!(result.nothing_found, 1);
    let result = env
        .search
        .search_title(
            super::titles::TitleKind::Movie,
            &movie.id,
            super::holds::How::ByHand,
            &quiet,
        )
        .await
        .unwrap();
    assert_eq!(result.grabbed, 0);
    assert_eq!(env.grabs_sent(), 0);
    assert_manual_search_refuses_all(&env, &movie.id).await;
}

/// A stream marker below the cutoff, upgrades on: only the cutoff job
/// searches it, and it grabs the better quality.
#[tokio::test]
async fn a_held_file_below_the_cutoff_is_searched_only_by_the_cutoff_job() {
    let mut env = env().await;
    group_scored_profile(&env, "fm", 100).await;
    let films = env.library(KIND_MOVIES, "fm").await;
    let movie = env.movie(&films).await;
    env.imported_file(
        &films,
        OWNER_MOVIE,
        &movie.id,
        "The Movie (2021)/The Movie (2021) WEBDL-720p.kownip-stream",
        "The.Movie.2021.720p.WEB-DL.H.264-GRP",
    )
    .await;
    env.list(&[SAME]);
    assert_eq!(env.missing().await.wanted, 0);
    assert!(env.searches().is_empty());
    let result = env.cutoff().await;
    assert_eq!(result.wanted, 1);
    assert_eq!(result.grabbed, 1);
    assert_eq!(env.grabs_sent(), 1);
}

// --- requests ------------------------------------------------------------------

use super::grab::{GrabRecord, GrabStore};
use super::poll::GrabEvents;
use super::requests::{RequestRecord, RequestStore, Requests};

/// A unique request id (the job state of requests is process-wide).
fn request_id() -> String {
    format!("rq-{}", moss_platform::api::requestid::new_id())
}

/// Season 1 of "Show" (three aired episodes) in a shows library, linked to
/// the guide row `tm-show`, and the request service.
async fn request_env(
    env: &mut Env,
) -> (
    Library,
    std::collections::BTreeMap<String, Episode>,
    Requests,
) {
    let shows = env.library(KIND_SHOWS, "pa").await;
    let (series, eps) = env.series(&shows, &[(1, 1), (1, 2), (1, 3)]).await;
    env.exec(
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) VALUES ('tm-show', 'series', 'tvdb', '81189', 'Show', 0)",
        &[],
    )
    .await;
    env.exec(
        "UPDATE series SET metadata_id = 'tm-show' WHERE id = ?",
        &[&series.id],
    )
    .await;
    let requests = Requests::from_db(
        env.db.db().clone(),
        Arc::clone(&env.catalog),
        moss_platform::background::Background::new(),
        crate::poll::PollWaker::default(),
    );
    (shows, eps, requests)
}

/// An approved, wanted request for season 1 of `tm-show`.
async fn season_request(env: &Env, library: &Library) -> RequestRecord {
    let r = RequestRecord {
        id: request_id(),
        user_id: "u1".into(),
        metadata_id: "tm-show".into(),
        kind: "series".into(),
        library_id: library.id.clone(),
        profile_id: "pa".into(),
        season: Some(1),
        episodes: Vec::new(),
        state: "wanted".into(),
        reason: None,
        grab_id: None,
        approved_by: Some("admin".into()),
        searched_at: None,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        options: super::requests::TitleOptions {
            series_type: Some("standard".into()),
            ..Default::default()
        },
        job_id: None,
        retry_at: None,
        retry_count: 0,
    };
    RequestStore::new(env.db.db().clone())
        .insert(&r)
        .await
        .unwrap();
    r
}

const SINGLES: [&str; 3] = [
    "Show.S01E01.720p.WEB-DL.H.264-ONE",
    "Show.S01E02.720p.WEB-DL.H.264-TWO",
    "Show.S01E03.720p.WEB-DL.H.264-THREE",
];

/// The request's grabs, by release title.
async fn grabs_by_title(
    env: &Env,
    request: &str,
) -> std::collections::BTreeMap<String, GrabRecord> {
    GrabStore::new(env.db.db().clone())
        .of_request(request)
        .await
        .unwrap()
        .into_iter()
        .map(|g| (g.release_title.clone(), g))
        .collect()
}

async fn settle(env: &Env, grab: &GrabRecord, grab_state: &str) {
    GrabStore::new(env.db.db().clone())
        .put_state(&grab.id, grab_state, None, Timestamp::now())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_request_follows_its_grabs_and_searches_only_what_is_missing() {
    let mut env = env().await;
    let (shows, eps, requests) = request_env(&mut env).await;
    env.list(&SINGLES);
    let r = season_request(&env, &shows).await;
    let r = requests.run_search(r).await;
    assert_eq!(env.grabs_sent(), 3);
    let grabs = grabs_by_title(&env, &r.id).await;
    let (one, two, three) = (&grabs[SINGLES[0]], &grabs[SINGLES[1]], &grabs[SINGLES[2]]);

    // A search while all three download grabs nothing more.
    let searched = env.searches().len();
    let r = requests.run_search(r).await;
    assert_eq!(r.state, "grabbed");
    assert_eq!(
        env.grabs_sent(),
        3,
        "in-flight episodes are not grabbed again"
    );
    assert_eq!(env.searches().len(), searched, "nothing is left to search");

    let store = RequestStore::new(env.db.db().clone());
    let state_of = |id: String| {
        let store = store.clone();
        async move { store.get(&id).await.unwrap().unwrap() }
    };
    // It stays grabbed while one of its grabs is open.
    settle(&env, one, "imported").await;
    env.file(&shows, OWNER_EPISODE, &eps["1.1"].id, "Show/S01E01.mkv")
        .await;
    requests.imported(&one.id).await;
    assert_eq!(state_of(r.id.clone()).await.state, "grabbed");
    settle(&env, three, "imported").await;
    env.file(&shows, OWNER_EPISODE, &eps["1.3"].id, "Show/S01E03.mkv")
        .await;
    requests.imported(&three.id).await;
    assert_eq!(state_of(r.id.clone()).await.state, "grabbed");

    // One imported, one failed: wanted, with what is missing.
    settle(&env, two, "failed").await;
    requests.failed(&two.id, "CRC failed", false, false).await;
    let now = state_of(r.id.clone()).await;
    assert_eq!(now.state, "wanted");
    let reason = now.reason.clone().unwrap();
    assert!(
        reason.starts_with("No release found yet for 1 of 3 episodes (E2)"),
        "{reason}"
    );
    assert!(reason.contains("CRC failed"), "{reason}");

    // The next search asks for episode 2 only.
    let searched = env.searches().len();
    let now = requests.run_search(now).await;
    assert_eq!(now.state, "grabbed", "{:?}", now.reason);
    let searches = env.searches();
    assert_eq!(searches.len(), searched + 1, "{searches:?}");
    assert_eq!(searches[searched].q("season"), "1");
    assert_eq!(searches[searched].q("ep"), "2");
    assert_eq!(env.grabs_sent(), 4);

    // All imported: available.
    let again = GrabStore::new(env.db.db().clone())
        .of_request(&r.id)
        .await
        .unwrap()
        .into_iter()
        .find(|g| g.state == "grabbed")
        .unwrap();
    settle(&env, &again, "imported").await;
    env.file(&shows, OWNER_EPISODE, &eps["1.2"].id, "Show/S01E02.mkv")
        .await;
    requests.imported(&again.id).await;
    let done = state_of(r.id.clone()).await;
    assert_eq!(done.state, "available", "{:?}", done.reason);
    let coverage = requests.coverage(&done).await.unwrap();
    assert_eq!((coverage.total, coverage.covered), (3, 3));
}

#[tokio::test]
async fn a_request_search_runs_as_a_request_search_job() {
    let mut env = env().await;
    let (shows, _, requests) = request_env(&mut env).await;
    env.list(&SINGLES);
    let requests = Arc::new(requests.with_jobs(Arc::clone(&env.scheduler)));
    requests.register_jobs().unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let run = {
        let scheduler = Arc::clone(&env.scheduler);
        let token = token.clone();
        tokio::spawn(async move { scheduler.run(token).await })
    };
    let r = season_request(&env, &shows).await;
    let done = requests.run_search(r.clone()).await;
    token.cancel();
    let _ = run.await;
    assert_eq!(done.state, "grabbed", "{:?}", done.reason);
    assert_eq!(env.grabs_sent(), 3);
    let job_id = done.job_id.clone().expect("the job is on the request");
    let job = env.tasks.get_job(&job_id).await.unwrap();
    assert_eq!(job.kind, "request-search");
    assert_eq!(job.key, r.id);
    assert_eq!(job.created_by, "u1");
    assert_eq!(job.subject.as_deref(), Some("Show · Season 1"));
    let result: Value = serde_json::from_str(job.result.as_ref().unwrap().get()).unwrap();
    assert_eq!(result["grabbed"], 3, "{result}");
    assert!(!requests.is_searching(&r.id));
}

impl Env {
    /// Puts series `series_id` in absolute order (`absolute`) or seasons
    /// order, and gives each episode its place in the other order.
    async fn order(&self, series_id: &str, absolute: bool, alt: &[(&Episode, (i64, i64))]) {
        let order = if absolute { "absolute" } else { "seasons" };
        self.exec(
            "UPDATE series SET episode_order = ? WHERE id = ?",
            &[order, series_id],
        )
        .await;
        for (episode, (season, number)) in alt {
            self.db
                .db()
                .query("UPDATE episodes SET alt_season = ?, alt_number = ? WHERE id = ?")
                .bind(*season)
                .bind(*number)
                .bind(episode.id.as_str())
                .execute(self.db.db())
                .await
                .unwrap();
        }
    }
}

/// A (season, number) place.
type At = (i64, i64);

fn moves(list: &[(At, At)], ids: &[String]) -> Vec<moss_catalog::EpisodeMove> {
    list.iter()
        .zip(ids)
        .map(|((from, to), id)| moss_catalog::EpisodeMove {
            id: id.clone(),
            from: *from,
            to: *to,
        })
        .collect()
}

/// The open requests of `tm-show`: (season, episodes), by season.
async fn open_requests(env: &Env) -> Vec<(Option<u32>, Vec<u32>, String)> {
    let mut out: Vec<(Option<u32>, Vec<u32>, String)> = env
        .db
        .db()
        .query(
            "SELECT id, season, episodes FROM requests WHERE metadata_id = 'tm-show' \
             AND state IN ('pending', 'wanted', 'grabbed')",
        )
        .fetch_all(env.db.db())
        .await
        .unwrap()
        .iter()
        .map(|r| {
            let season: Option<i64> = r.get("season").unwrap();
            let episodes: Option<String> = r.get("episodes").unwrap();
            (
                season.map(|s| s as u32),
                episodes
                    .map(|e| serde_json::from_str(&e).expect("episodes json"))
                    .unwrap_or_default(),
                r.get("id").unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

/// The single grab of the test env.
async fn only_grab(env: &Env) -> GrabRecord {
    let mut grabs = GrabStore::new(env.db.db().clone()).active().await.unwrap();
    assert_eq!(grabs.len(), 1, "{grabs:?}");
    grabs.remove(0)
}

#[tokio::test]
async fn a_grab_follows_its_episode_when_the_order_switches_and_imports_onto_the_row() {
    let mut env = env().await;
    let shows = env.library(KIND_SHOWS, "hd").await;
    // Absolute order: the series' S01E03 airs as S02E01.
    let (series, eps) = env.series(&shows, &[(1, 1), (1, 2), (1, 3)]).await;
    env.order(
        &series.id,
        true,
        &[
            (&eps["1.1"], (1, 1)),
            (&eps["1.2"], (1, 2)),
            (&eps["1.3"], (2, 1)),
        ],
    )
    .await;
    for k in ["1.1", "1.2"] {
        moss_catalog::testing::episode_file(
            &env.catalog,
            &shows,
            &eps[k],
            &format!("Show/Season 01/Show - S01E0{}.mkv", &k[2..]),
        )
        .await;
    }
    const RELEASE: &str = "Show.S02E01.1080p.WEB-DL.H.264-ONE";
    env.list(&[RELEASE]);
    assert_eq!(env.missing().await.grabbed, 1);
    let before = only_grab(&env).await;
    let target = before.target.clone().unwrap();
    assert_eq!(target["season"], 1);
    assert_eq!(target["episodes"][0]["number"], 3);

    // Switch to seasons order: the row moves to S02E01 and the grab with it.
    env.exec(
        "UPDATE series SET episode_order = 'seasons' WHERE id = ?",
        &[&series.id],
    )
    .await;
    let plan = moss_catalog::Regroup {
        target: vec![(1, 1), (1, 2), (2, 1)],
        sources: vec![vec![(1, 1), (1, 2), (1, 3)], vec![(1, 1), (1, 2), (2, 1)]],
        alternate: vec![(1, 1), (1, 2), (1, 3)],
    };
    let hook = RequestStore::new(env.db.db().clone());
    let done = env
        .catalog
        .regroup_episodes(&series.id, &plan, Some(&hook))
        .await
        .unwrap();
    assert!(done.moved());
    let grab = only_grab(&env).await;
    let target = grab.target.clone().unwrap();
    assert_eq!(target["season"], 2, "{target}");
    assert_eq!(target["episodes"][0]["number"], 1, "{target}");
    assert_eq!(target["episodes"][0]["alt"], json!([1, 3]), "{target}");
    // The grab still names the same rows.
    assert_eq!(target["title_id"], series.id.as_str(), "{target}");
    assert_eq!(
        target["episodes"][0]["id"],
        eps["1.3"].id.as_str(),
        "{target}"
    );
    // The moved row is still in flight, not wanted again.
    env.exec("UPDATE episodes SET searched_at = NULL", &[])
        .await;
    let result = env.missing().await;
    assert_eq!(result.skipped_in_flight, 1, "{result:?}");
    assert_eq!(result.wanted, 0, "{result:?}");

    // The import names the file by the row's new place, and the scanner
    // links it to that row.
    let downloads = tempfile::tempdir().unwrap();
    let job = downloads.path().join(RELEASE);
    std::fs::create_dir_all(&job).unwrap();
    std::fs::write(
        job.join(format!("{RELEASE}.mkv")),
        crate::testing::video_bytes(1000),
    )
    .unwrap();
    let importer = super::import::Importer::new(
        Arc::clone(&env.catalog) as Arc<dyn super::import::Libraries>,
        crate::naming::Store::new(env.db.db().clone()),
        QualityStore::new(env.db.db().clone()),
        None,
    );
    let target: super::import::Target = serde_json::from_value(target).unwrap();
    let imported = importer
        .import(
            Some(&target),
            job.to_str().unwrap(),
            RELEASE,
            moss_release::Protocol::Usenet,
        )
        .await
        .unwrap();
    assert_eq!(imported.files.len(), 1);
    let rel = imported.files[0]
        .strip_prefix(&shows.root_path)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(rel.contains("S02E01"), "{rel}");
    let owner = moss_scan::shows::ShowIndex::new(Arc::clone(&env.catalog), &shows.id)
        .owner_for(&rel)
        .await
        .unwrap()
        .expect("an episode");
    assert_eq!(owner.id, eps["1.3"].id, "the file lands on the moved row");
    let row = Episode {
        id: owner.id.clone(),
        ..Episode::default()
    };
    moss_catalog::testing::episode_file(&env.catalog, &shows, &row, &rel).await;
    settle(&env, &grab, "imported").await;
    env.exec("UPDATE episodes SET searched_at = NULL", &[])
        .await;
    let result = env.missing().await;
    assert_eq!(result.wanted, 0, "Wanted no longer lists it: {result:?}");
    assert_eq!(result.skipped_in_flight, 0, "{result:?}");
}

#[tokio::test]
async fn a_merged_request_hands_its_grabs_to_the_request_that_stays() {
    let mut env = env().await;
    let (shows, eps, _) = request_env(&mut env).await;
    let series_id = eps["1.1"].series_id.clone();
    let request = season_request(&env, &shows).await;
    let ids: Vec<String> = ["1.1", "1.2", "1.3"]
        .iter()
        .map(|k| eps[*k].id.clone())
        .collect();
    let store = RequestStore::new(env.db.db().clone());
    let split = moves(
        &[((1, 1), (1, 1)), ((1, 2), (2, 1)), ((1, 3), (2, 2))],
        &ids,
    );
    store
        .remap_series(&series_id, &split, Timestamp::now())
        .await
        .unwrap();
    let open = open_requests(&env).await;
    let copy = open[1].2.clone();
    assert_ne!(copy, request.id);
    // The season 2 copy grabs a pack, and an issue names it.
    env.exec(
        "INSERT INTO grabs (id, client_name, client_item_id, protocol, release_title, guid, \
         state, created_at, updated_at, request_id) \
         VALUES ('g2', 'SAB', 'x', 'usenet', 'Show.S02.1080p', 'guid', 'downloading', 0, 0, ?)",
        &[&copy],
    )
    .await;
    env.exec(
        "UPDATE requests SET grab_id = 'g2', state = 'grabbed' WHERE id = ?",
        &[&copy],
    )
    .await;
    env.exec(
        "INSERT INTO issues (id, created_at, updated_at, reporter_name, request_id, code, \
         status, title, note, report) \
         VALUES ('is1', 0, 0, 'viewer', ?, 'other', 'open', 'Stuck', '', '{}')",
        &[&copy],
    )
    .await;
    // Join: the copy merges into the request and is cancelled.
    let join = moves(
        &[((1, 1), (1, 1)), ((2, 1), (1, 2)), ((2, 2), (1, 3))],
        &ids,
    );
    store
        .remap_series(&series_id, &join, Timestamp::now())
        .await
        .unwrap();
    let open = open_requests(&env).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].2, request.id);
    let grab = GrabStore::new(env.db.db().clone())
        .get("g2")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grab.request_id.as_deref(), Some(request.id.as_str()));
    let kept = store.get(&request.id).await.unwrap().unwrap();
    assert_eq!(kept.grab_id.as_deref(), Some("g2"), "it holds the grab now");
    let issue: String = env
        .db
        .db()
        .query("SELECT request_id FROM issues WHERE id = 'is1'")
        .fetch_one(env.db.db())
        .await
        .unwrap()
        .get("request_id")
        .unwrap();
    assert_eq!(issue, request.id);
}

// --- timed runs (question 29 (a)) --------------------------------------------

impl Env {
    /// Runs the scheduler until the token is cancelled.
    fn run(
        &self,
    ) -> (
        tokio_util::sync::CancellationToken,
        tokio::task::JoinHandle<()>,
    ) {
        let token = tokio_util::sync::CancellationToken::new();
        let scheduler = Arc::clone(&self.scheduler);
        let t = token.clone();
        let run = tokio::spawn(async move { scheduler.run(t).await.unwrap() });
        (token, run)
    }

    /// The timer's start of `kind`, run until it ends: the job when one was
    /// created, and whether it is still stored.
    async fn timed(&self, kind: &'static str) -> Option<(String, bool)> {
        match wanted::start(&self.scheduler, kind).await.unwrap() {
            wanted::Start::Started(id) => {
                tokio::time::timeout(
                    std::time::Duration::from_secs(10),
                    self.scheduler.until_job_done(&id),
                )
                .await
                .expect("the job ends");
                let kept = self.tasks.get_job(&id).await.is_ok();
                Some((id, kept))
            }
            wanted::Start::Idle => None,
            wanted::Start::Running => panic!("no job was active"),
        }
    }

    async fn job_count(&self) -> usize {
        self.tasks.list_jobs(&[]).await.unwrap().len()
    }
}

#[tokio::test]
async fn a_timed_rss_sync_that_grabbed_nothing_leaves_no_job_and_one_that_grabbed_is_kept() {
    let mut env = env().await;
    let (token, run) = env.run();
    let films = env.library(KIND_MOVIES, "hd").await;
    env.movie(&films).await;
    env.list_dated(&[(
        "Other.Movie.2021.1080p.WEB-DL.H.264-GRP",
        "Tue, 14 Nov 2023 22:00:00 +0000",
    )]);
    let (_, kept) = env.timed(wanted::JOB_RSS).await.expect("a job ran");
    assert!(!kept, "an RSS sync that grabbed nothing leaves no history");
    assert_eq!(env.job_count().await, 0);

    env.list_dated(&[(
        "The.Movie.2021.1080p.WEB-DL.H.264-GRP",
        "Tue, 14 Nov 2023 22:13:20 +0000",
    )]);
    let (_, kept) = env.timed(wanted::JOB_RSS).await.expect("a job ran");
    assert!(kept, "a sync that grabbed is kept");
    assert_eq!(env.grabs_sent(), 1);
    token.cancel();
    run.await.unwrap();
}

/// The RSS sync follows its setting without a restart, and 0 turns it off.
#[tokio::test]
async fn the_rss_interval_changes_at_once_and_zero_is_off() {
    let env = env().await;
    let background = moss_platform::background::Background::new();
    let schedules = Arc::new(moss_jobs::schedules::Registry::new());
    let timer = wanted::start_timers(
        Arc::clone(&env.scheduler),
        Arc::clone(&schedules),
        0,
        &background,
    );
    let row = || {
        schedules
            .snapshot()
            .into_iter()
            .find(|s| s.id == wanted::RSS_SCHEDULE)
            .expect("the RSS sync is listed")
    };
    assert_eq!(row().schedule, "manual");
    assert!(row().next_run.is_none());
    assert_eq!(row().setting.as_deref(), Some(wanted::RSS_SETTING));

    timer.set_minutes(20);
    assert_eq!(row().cadence_s, Some(20 * 60));
    assert!(row().next_run.is_some());
    timer.set_minutes(0);
    assert!(row().next_run.is_none());
    background.close(std::time::Duration::from_secs(1)).await;
}

// --- a request's quality profile -------------------------------------------

/// A library of `kind` with no default profile of its own.
async fn library_without_profile(env: &mut Env, kind: &str) -> Library {
    let root = tempfile::tempdir().unwrap();
    let mut library = Library {
        name: kind.to_string(),
        kind: kind.to_string(),
        root_path: root.path().to_str().unwrap().to_string(),
        ..Library::default()
    };
    env.catalog.create_library(&mut library).await.unwrap();
    env.roots.push(root);
    library
}

/// The guide row `tm-film` of "The Movie" (2021, TMDB 603).
async fn film_guide_row(env: &Env) {
    env.exec(
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, year, fetched_at) \
         VALUES ('tm-film', 'movie', 'tmdb', '603', 'The Movie', 2021, 0)",
        &[],
    )
    .await;
}

fn request_service(env: &Env) -> Requests {
    Requests::from_db(
        env.db.db().clone(),
        Arc::clone(&env.catalog),
        moss_platform::background::Background::new(),
        crate::poll::PollWaker::default(),
    )
}

const ADMIN: super::requests::Actor = super::requests::Actor {
    id: String::new(),
    is_admin: true,
};

/// A request for `tm-film` in `library` with the profile `profile_id`.
fn film_request(library: &Library, profile_id: &str) -> super::requests::NewRequest {
    super::requests::NewRequest {
        metadata_id: "tm-film".into(),
        library_id: library.id.clone(),
        profile_id: Some(profile_id.into()),
        ..Default::default()
    }
}

/// The id of the film row of `tm-film` in `library`.
async fn film_row(env: &Env, library: &Library) -> String {
    env.db
        .db()
        .query("SELECT id FROM movies WHERE metadata_id = 'tm-film' AND library_id = ?")
        .bind(library.id.as_str())
        .fetch_one(env.db.db())
        .await
        .unwrap()
        .get("id")
        .unwrap()
}

/// The `profile_id` column of the title row `id` in `table`.
async fn profile_column(env: &Env, table: &str, id: &str) -> Option<String> {
    env.db
        .db()
        .query(&format!("SELECT profile_id FROM {table} WHERE id = ?"))
        .bind(id)
        .fetch_one(env.db.db())
        .await
        .unwrap()
        .get("profile_id")
        .unwrap()
}

#[tokio::test]
async fn a_film_requested_in_a_profile_is_searched_and_kept_in_that_profile() {
    // As on the server of the report: the film, its library and the server
    // name no profile, so the request's profile is the only one there is.
    let mut env = env().await;
    env.exec("UPDATE acquisition_defaults SET profile_id = NULL", &[])
        .await;
    let films = library_without_profile(&mut env, KIND_MOVIES).await;
    film_guide_row(&env).await;
    let requests = request_service(&env);
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);

    let r = requests
        .create(&ADMIN, film_request(&films, "hd"))
        .await
        .unwrap();
    assert_eq!(r.state, "grabbed", "{:?}", r.reason);
    assert_eq!(env.grabs_sent(), 1);

    // The film the request added takes the request's profile, so the wanted
    // sweep searches and upgrades it in that profile.
    let movie = film_row(&env, &films).await;
    assert_eq!(
        profile_column(&env, "movies", &movie).await.as_deref(),
        Some("hd")
    );
    let title = env
        .search
        .title(super::titles::TitleKind::Movie, &movie)
        .await
        .unwrap();
    assert_eq!(title.profile_id, "hd");
}

#[tokio::test]
async fn a_request_into_a_library_with_a_default_still_sets_its_own_profile() {
    // The library's default ("A 720p") would refuse the 1080p release; the
    // film was asked for in "HD", and stays in it after the request.
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "pa").await;
    film_guide_row(&env).await;
    let requests = request_service(&env);
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);

    let r = requests
        .create(&ADMIN, film_request(&films, "hd"))
        .await
        .unwrap();
    assert_eq!(r.state, "grabbed", "{:?}", r.reason);
    let movie = film_row(&env, &films).await;
    assert_eq!(
        profile_column(&env, "movies", &movie).await.as_deref(),
        Some("hd")
    );
}

#[tokio::test]
async fn a_request_leaves_a_titles_own_profile() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES, "pa").await;
    let movie = env.movie(&films).await;
    film_guide_row(&env).await;
    env.exec(
        "UPDATE movies SET metadata_id = 'tm-film', profile_id = 'nu' WHERE id = ?",
        &[&movie.id],
    )
    .await;
    let requests = request_service(&env);
    env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);

    let r = requests
        .create(&ADMIN, film_request(&films, "hd"))
        .await
        .unwrap();
    // The request is searched in its own profile; the title keeps the
    // profile an administrator gave it.
    assert_eq!(r.state, "grabbed", "{:?}", r.reason);
    assert_eq!(
        profile_column(&env, "movies", &movie.id).await.as_deref(),
        Some("nu")
    );
}

#[tokio::test]
async fn a_series_requested_in_a_profile_takes_it() {
    let mut env = env().await;
    let (shows, _, _) = request_env(&mut env).await;
    let r = RequestRecord {
        profile_id: "hd".into(),
        ..season_request(&env, &shows).await
    };
    RequestStore::new(env.db.db().clone())
        .save(&r)
        .await
        .unwrap();
    super::requests::Titles::monitor(env.catalog.as_ref(), &r)
        .await
        .unwrap();
    let series: String = env
        .db
        .db()
        .query("SELECT id FROM series WHERE metadata_id = 'tm-show'")
        .fetch_one(env.db.db())
        .await
        .unwrap()
        .get("id")
        .unwrap();
    assert_eq!(
        profile_column(&env, "series", &series).await.as_deref(),
        Some("hd")
    );
}

#[tokio::test]
async fn a_request_is_searched_in_its_profile_when_its_title_has_none() {
    // The series, its library and the server name no profile, and the
    // request's settings are not on the series yet: the search judges by
    // the request's profile alone.
    let mut env = env().await;
    let (shows, _, requests) = request_env(&mut env).await;
    env.exec(
        "DELETE FROM library_profiles WHERE library_id = ?",
        &[&shows.id],
    )
    .await;
    env.exec("UPDATE acquisition_defaults SET profile_id = NULL", &[])
        .await;
    env.list(&SINGLES);
    let r = season_request(&env, &shows).await;
    let r = requests.run_search(r).await;
    assert_eq!(r.state, "grabbed", "{:?}", r.reason);
    assert_eq!(env.grabs_sent(), 3);
}

/// Cancels `r` while `work` is at `step`; nothing is downloaded and the
/// request stays cancelled.
async fn cancelled_during<T>(
    env: &Env,
    requests: &Requests,
    r: &RequestRecord,
    step: &'static str,
    work: impl std::future::Future<Output = T>,
) -> T {
    env.pause.at(step);
    let cancel = async { requests.cancel(&ADMIN, &r.id).await.unwrap() };
    let done = env.pause.during(work, cancel).await;
    assert_eq!(env.grabs_sent(), 0, "cancelled at {step}");
    let store = RequestStore::new(env.db.db().clone());
    let stored = store.get(&r.id).await.unwrap().unwrap();
    assert_eq!(stored.state, "cancelled", "cancelled at {step}");
    done
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_cancelled_while_its_search_runs_downloads_nothing() {
    for step in [Pause::LIST, Pause::FILE] {
        let mut env = env().await;
        let (shows, _, requests) = request_env(&mut env).await;
        env.list(&SINGLES);
        let r = season_request(&env, &shows).await;
        let searched = requests.run_search(r.clone());
        let after = cancelled_during(&env, &requests, &r, step, searched).await;
        assert_eq!(after.state, "cancelled");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_for_a_title_in_no_library_cancelled_in_its_search_downloads_nothing() {
    for step in [Pause::LIST, Pause::FILE] {
        let mut env = env().await;
        let films = env.library(KIND_MOVIES, "hd").await;
        film_guide_row(&env).await;
        let requests = request_service(&env);
        let new = super::requests::NewRequest {
            options: super::requests::TitleOptions {
                search: false,
                ..Default::default()
            },
            ..film_request(&films, "hd")
        };
        let r = requests.create(&ADMIN, new).await.unwrap();
        env.exec("DELETE FROM movies", &[]).await;
        env.list(&["The.Movie.2021.1080p.WEB-DL.H.264-GRP"]);
        let searched = requests.run_search(r.clone());
        let after = cancelled_during(&env, &requests, &r, step, searched).await;
        assert_eq!(after.state, "cancelled");
    }
}

/// A metadata provider that is so slow that the request is cancelled before it
/// answers.
struct CancelledMeanwhile(moss_platform::db::Db);

#[async_trait::async_trait]
impl super::requests::TitleDetails for CancelledMeanwhile {
    async fn fetch_details(&self, _: &str) -> Result<(), String> {
        self.0
            .query("UPDATE requests SET state = 'cancelled'")
            .execute(&self.0)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[tokio::test]
async fn a_request_for_a_whole_show_cancelled_before_its_split_is_not_split() {
    let mut env = env().await;
    let (shows, _, requests) = request_env(&mut env).await;
    let requests = requests.with_title_details(Arc::new(CancelledMeanwhile(env.db.db().clone())));
    env.list(&SINGLES);
    let r = RequestRecord {
        season: None,
        ..season_request(&env, &shows).await
    };
    env.exec("UPDATE requests SET season = NULL", &[]).await;
    let after = requests
        .follow_up(std::slice::from_ref(&r.id), false, false)
        .await;
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(
        (after[0].state.as_str(), after[0].season),
        ("cancelled", None)
    );
    assert_eq!(env.grabs_sent(), 0);
}

/// Held releases, on the same fake indexer and client.
#[path = "holds_tests.rs"]
mod holds_tests;

/// The title's own language goes first, then the one of the guide it matches.
#[tokio::test]
async fn the_search_for_a_film_knows_its_original_language() {
    let mut env = env().await;
    let library = env.library("movies", "hd").await;
    let movie = env.movie(&library).await;
    let language = || async { env.search.movie_input(&movie.id).await.unwrap() };
    assert_eq!(language().await.original_language, None);

    film_guide_row(&env).await;
    env.exec(
        "UPDATE titles_metadata SET original_language = 'ko' WHERE id = 'tm-film'",
        &[],
    )
    .await;
    env.exec(
        "UPDATE movies SET metadata_id = 'tm-film' WHERE id = ?",
        &[&movie.id],
    )
    .await;
    assert_eq!(
        language().await.original_language.as_deref(),
        Some("Korean")
    );
    env.exec(
        "UPDATE movies SET original_language = 'ja' WHERE id = ?",
        &[&movie.id],
    )
    .await;
    assert_eq!(
        language().await.original_language.as_deref(),
        Some("Japanese")
    );
}
