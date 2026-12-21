//! Title search route tests against a fake indexer and SABnzbd.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::store::Store;
use super::*;
use kownip_mocks::http::{ok, FakeHttp, Seen};
use moss_acquisition::clients::model::{ClientSettings, IndexerSettings};
use moss_acquisition::clients::store::Store as AcqStore;
use moss_acquisition::quality::Store as QualityStore;
use moss_acquisition::titles::{Starter, TitleSearch};
use moss_catalog::{
    Episode, Library, Movie, Season, Series, KIND_MOVIES, KIND_SHOWS, TITLE_MOVIE, TITLE_SERIES,
};
use moss_jobs::tasks::{Options, Scheduler, Store as TaskStore};
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Profile;

const ADMIN: Option<bool> = Some(true);
const GIB: u64 = 1 << 30;

const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid,tmdbid"/>
  <tv-search available="yes" supportedParams="q,tvdbid,season,ep"/>
</searching></caps>"#;

const TEXT_CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
</searching></caps>"#;

const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#;

/// What the fake indexer lists for every search, and whether it only does
/// text search.
#[derive(Default)]
struct Feed {
    titles: Vec<String>,
    text_only: bool,
}

fn responder(feed: Arc<Mutex<Feed>>) -> impl Fn(&Seen) -> kownip_mocks::http::Reply {
    move |seen: &Seen| {
        if seen.path.starts_with("/get/") {
            return ok(NZB);
        }
        if seen.path == "/api" && !seen.q("mode").is_empty() {
            return match seen.q("mode") {
                "addfile" | "addurl" => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_1"]}"#),
                _ => ok("{}"),
            };
        }
        let feed = feed.lock().unwrap();
        if seen.q("t") == "caps" {
            return ok(if feed.text_only { TEXT_CAPS } else { CAPS });
        }
        let host = seen
            .headers
            .get("host")
            .map(|h| h.to_str().unwrap().to_string())
            .unwrap_or_default();
        let items: String = feed
            .titles
            .iter()
            .enumerate()
            .map(|(n, t)| {
                format!(
                    r#"<item><title>{t}</title><guid>g{n}-{t}</guid>
                    <link>http://{host}/get/{n}</link>
                    <newznab:attr name="size" value="{}"/></item>"#,
                    GIB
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

struct Env {
    app: axum::Router,
    catalog: Arc<moss_catalog::Store>,
    quality: QualityStore,
    acq: AcqStore,
    feed: Arc<Mutex<Feed>>,
    fake: FakeHttp,
    db: dbtest::TestDb,
    roots: Vec<tempfile::TempDir>,
}

async fn env() -> Env {
    let db = dbtest::open_test_db().await;
    let feed: Arc<Mutex<Feed>> = Arc::default();
    let fake = FakeHttp::start(responder(Arc::clone(&feed))).await;
    let catalog = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let quality = QualityStore::new(db.db().clone());
    // "A 720p" is made first, so it is the server default profile; "HD" is the
    // one a test makes the library default.
    quality
        .create_profile(
            "pa",
            &profile("A 720p", &["webdl-720p"], 0, false),
            Timestamp::now(),
        )
        .await
        .unwrap();
    quality
        .create_profile(
            "hd",
            &profile("HD", &["webdl-720p", "webdl-1080p"], 1, true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let acq = AcqStore::new(db.db().clone());
    acq.create_indexer(
        "i1",
        &IndexerSettings {
            name: "Feed".into(),
            kind: "newznab".into(),
            base_url: fake.url(),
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
            rss: true,
            multi_languages: Vec::new(),
        },
        &Secret::new("k"),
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
        moss_acquisition::poll::PollWaker::default(),
    ));
    moss_acquisition::titles::register(&scheduler, &search).unwrap();
    let mut mux = api::Mux::new();
    Handler::new(Store::new(db.db().clone()))
        .with_catalog(Arc::clone(&catalog))
        .with_search(
            Arc::clone(&search),
            Some(Starter::new(Arc::clone(&scheduler))),
        )
        .routes(&mut mux);
    Env {
        app: mux.router(),
        catalog,

        quality,
        acq,
        feed,
        fake,
        db,
        roots: Vec::new(),
    }
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    admin: Option<bool>,
) -> (StatusCode, Value) {
    call_with(app, method, uri, admin, "").await
}

async fn call_with(
    app: &axum::Router,
    method: Method,
    uri: &str,
    admin: Option<bool>,
    body: &str,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    if let Some(is_admin) = admin {
        with_user(
            request.extensions_mut(),
            User {
                id: "u1".into(),
                username: "u".into(),
                display_name: "U".into(),
                is_admin,
            },
        );
    }
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

impl Env {
    fn list(&self, titles: &[&str]) {
        self.feed.lock().unwrap().titles = titles.iter().map(|t| t.to_string()).collect();
    }

    /// The searches the indexer saw (not caps, not grabs).
    fn searches(&self) -> Vec<Seen> {
        self.fake
            .seen()
            .into_iter()
            .filter(|s| s.path == "/api" && s.q("mode").is_empty() && s.q("t") != "caps")
            .collect()
    }

    async fn exec(&self, sql: &str, args: &[&str]) {
        let mut q = self.db.db().query(sql);
        for a in args {
            q = q.bind(*a);
        }
        q.execute(self.db.db()).await.unwrap();
    }

    async fn library(&mut self, kind: &str) -> Library {
        let root = tempfile::tempdir().unwrap();
        let mut library = Library {
            name: kind.to_string(),
            kind: kind.to_string(),
            root_path: root.path().to_str().unwrap().to_string(),
            ..Library::default()
        };
        self.catalog.create_library(&mut library).await.unwrap();
        self.roots.push(root);
        library
    }

    /// A monitored film with TMDB 603 and IMDb tt0133093.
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
        self.ids(
            TITLE_MOVIE,
            &movie.id,
            &[("tmdb", "603"), ("imdb", "tt0133093")],
        )
        .await;
        self.db
            .db()
            .query("UPDATE movies SET monitored = ? WHERE id = ?")
            .bind(true)
            .bind(movie.id.as_str())
            .execute(self.db.db())
            .await
            .unwrap();
        movie
    }

    async fn ids(&self, kind: &str, id: &str, ids: &[(&str, &str)]) {
        for (provider, value) in ids {
            self.exec(
                "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, ?, ?)",
                &[kind, id, provider, value],
            )
            .await;
        }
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
        self.ids(TITLE_SERIES, &series.id, &[("tvdb", "81189")])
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
}

// --- episode search: the three outcomes ------------------------------------

// --- filled input --------------------------------------------------------

// --- release search routes -------------------------------------------------

#[tokio::test]
async fn a_release_search_refresh_asks_the_indexer_again() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films).await;
    let mut settings = env.acq.get_indexer("i1").await.unwrap().row.settings;
    settings.cache_minutes = 30;
    env.acq
        .update_indexer("i1", &settings, None, Some(true), Timestamp::now())
        .await
        .unwrap();
    env.list(&["The.Movie.2021.720p.WEB-DL.H.264-GRP"]);
    let uri = format!("/api/v1/admin/movies/{}/release-search", movie.id);
    let (status, body) = call(&env.app, Method::POST, &uri, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(env.searches().len(), 1);

    // No body (and an empty object): the cached answer is used.
    let (status, body) = call(&env.app, Method::POST, &uri, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["indexers_cached"].as_array().unwrap().len(),
        1,
        "{body}"
    );
    let (status, body) = call_with(&env.app, Method::POST, &uri, ADMIN, "{}").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(env.searches().len(), 1, "inside the cache window");

    // refresh: true asks every indexer again.
    let (status, body) =
        call_with(&env.app, Method::POST, &uri, ADMIN, r#"{"refresh":true}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["indexers_asked"], 1, "{body}");
    assert_eq!(env.searches().len(), 2);

    // The episode route takes the same body.
    let shows = env.library(KIND_SHOWS).await;
    let (_, eps) = env.series(&shows, &[(1, 2)]).await;
    let uri = format!("/api/v1/admin/episodes/{}/release-search", eps["1.2"].id);
    call(&env.app, Method::POST, &uri, ADMIN).await;
    let before = env.searches().len();
    call_with(&env.app, Method::POST, &uri, ADMIN, r#"{"refresh":true}"#).await;
    assert_eq!(env.searches().len(), before + 1);

    // An unknown field or a wrong type is refused.
    for bad in [r#"{"refresh":true,"x":1}"#, r#"{"refresh":"yes"}"#] {
        let (status, body) = call_with(&env.app, Method::POST, &uri, ADMIN, bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
}

// --- the job ---------------------------------------------------------------

// --- manual grabs, errors, access -------------------------------------------

#[tokio::test]
async fn unknown_titles_are_404_and_non_admins_get_403() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films).await;
    for uri in [
        "/api/v1/admin/series/nope/search",
        "/api/v1/admin/movies/nope/search",
        "/api/v1/admin/episodes/nope/search",
        "/api/v1/admin/episodes/nope/release-search",
        "/api/v1/admin/movies/nope/release-search",
    ] {
        let (status, body) = call(&env.app, Method::POST, uri, ADMIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        assert_eq!(body["error"]["code"], "not_found", "{uri}");
    }
    for uri in [
        format!("/api/v1/admin/movies/{}/search", movie.id),
        format!("/api/v1/admin/movies/{}/release-search", movie.id),
        "/api/v1/admin/episodes/x/search".to_string(),
    ] {
        let (status, _) = call(&env.app, Method::POST, &uri, Some(false)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
}

// --- tags (T5) ---------------------------------------------------------------

impl Env {
    async fn tag_client(&self, id: &str, tags: &[&str]) {
        let mut s = self.acq.get_client(id).await.unwrap().settings;
        s.tags = tags.iter().map(|t| t.to_string()).collect();
        self.acq
            .update_client(id, &s, None, Timestamp::now())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_manual_grab_for_a_title_needs_a_client_its_tags_allow() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    env.movie(&films).await;
    env.tag_client("c1", &["kids"]).await;
    let mut mux = api::Mux::new();
    crate::acquisition::Handler::new(
        env.acq.clone(),
        env.quality.clone(),
        moss_acquisition::poll::PollWaker::default(),
    )
    .routes(&mut mux);
    let app = mux.router();
    let grab = |target: Option<Value>| {
        let mut body = json!({
            "indexer_id": "i1",
            "title": "The.Movie.2021.1080p.WEB-DL.H.264-GRP",
            "guid": "g-manual",
            "protocol": "usenet",
            "download_url": format!("{}/get/0", env.fake.url()),
        });
        if let Some(t) = target {
            body["target"] = t;
        }
        body.to_string()
    };
    let target = json!({"kind": "movie", "library_id": films.id, "title": "The Movie", "year": 2021, "tmdb_id": 603});
    // For the untagged film: the only client is tagged.
    let (status, body) = call_with(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        ADMIN,
        &grab(Some(target.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "no_download_client");

    // The indexer pins the client: still refused for the untagged film.
    let mut s = env.acq.get_indexer("i1").await.unwrap().row.settings;
    s.download_client_id = Some("c1".into());
    env.acq
        .update_indexer("i1", &s, None, Some(true), Timestamp::now())
        .await
        .unwrap();
    let (status, body) = call_with(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        ADMIN,
        &grab(Some(target)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "no_download_client");
    assert_eq!(body["error"]["details"]["reason"], "indexer_client");

    // With no target the grab is for no title: tags do not apply.
    let (status, body) = call_with(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        ADMIN,
        &grab(None),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["client_name"], "SAB");
}
