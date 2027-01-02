//! Tests for a title's files and history routes and the history writers.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::store::Store;
use super::*;
use moss_acquisition::blocklist::Blocklist;
use moss_acquisition::grab::{state as grab_state, GrabRecord, GrabStore};
use moss_catalog::file_quality::put_import_mark;
use moss_catalog::history;
use moss_catalog::{
    Episode, Library, Movie, Season, Series, VideoFile, KIND_MOVIES, KIND_SHOWS, OWNER_EPISODE,
    OWNER_MOVIE, TITLE_MOVIE, TITLE_SERIES,
};
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};
use moss_release::Protocol;

const ADMIN: Option<bool> = Some(true);

/// Records the grab events the routes send.
#[derive(Default)]
struct Events(Mutex<Vec<(String, String)>>);

#[async_trait::async_trait]
impl moss_acquisition::poll::GrabEvents for Events {
    async fn imported(&self, _grab_id: &str) {}
    async fn failed(&self, grab_id: &str, reason: &str, _research: bool, _transient: bool) {
        self.0
            .lock()
            .unwrap()
            .push((grab_id.to_string(), reason.to_string()));
    }
}

struct Env {
    app: axum::Router,
    catalog: Arc<moss_catalog::Store>,
    events: Arc<Events>,
    db: dbtest::TestDb,
    /// The library roots; kept so the folders live as long as the test.
    roots: Vec<tempfile::TempDir>,
}

async fn env() -> Env {
    let db = dbtest::open_test_db().await;
    let catalog = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let events = Arc::new(Events::default());
    let mut mux = api::Mux::new();
    Handler::new(Store::new(db.db().clone()))
        .with_catalog(Arc::clone(&catalog))
        .with_events(Arc::clone(&events) as Arc<dyn moss_acquisition::poll::GrabEvents>)
        .routes(&mut mux);
    Env {
        app: mux.router(),
        catalog,
        events,
        db,
        roots: Vec::new(),
    }
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    admin: Option<bool>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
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
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

impl Env {
    /// A library with a real, empty root folder.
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

    async fn movie(&self, library: &Library, title: &str) -> Movie {
        let mut movie = Movie {
            library_id: library.id.clone(),
            title: title.into(),
            sort_title: title.into(),
            year: 2021,
            ..Movie::default()
        };
        self.catalog.create_movie(&mut movie).await.unwrap();
        movie
    }

    /// A series with `episodes` as `(season, number)`, by `"s.e"`.
    async fn series(
        &self,
        library: &Library,
        episodes: &[(i64, i64)],
    ) -> (Series, std::collections::BTreeMap<String, Episode>) {
        let mut series = Series {
            library_id: library.id.clone(),
            title: "Show".into(),
            sort_title: "Show".into(),
            ..Series::default()
        };
        self.catalog.create_series(&mut series).await.unwrap();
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
                title: format!("E{e}"),
                ..Episode::default()
            };
            self.catalog.save_episode(&mut episode).await.unwrap();
            out.insert(format!("{s}.{e}"), episode);
        }
        (series, out)
    }

    /// A file row; with `on_disk` the file is written below the root too.
    async fn file(
        &self,
        library: &Library,
        owner_kind: &str,
        owner_id: &str,
        rel: &str,
        on_disk: bool,
    ) -> VideoFile {
        if on_disk {
            let path = std::path::Path::new(&library.root_path).join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"video").unwrap();
        }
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
        file
    }

    async fn profile(&self, id: &str, name: &str, scores: Value) {
        let profile: moss_release::Profile = serde_json::from_value(json!({
            "name": name,
            "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
            "cutoff": 0,
            "upgrade_allowed": false,
            "formats": {"min": -1000, "cutoff": 0, "min_upgrade": 1},
            "scores": scores,
        }))
        .unwrap();
        moss_acquisition::quality::Store::new(self.db.db().clone())
            .create_profile(id, &profile, Timestamp::now())
            .await
            .unwrap();
    }

    async fn format(&self, id: &str, name: &str, group: &str) {
        let format: moss_release::CustomFormat = serde_json::from_value(json!({
            "name": name,
            "conditions": [{"type": "group", "pattern": group}],
        }))
        .unwrap();
        moss_acquisition::quality::Store::new(self.db.db().clone())
            .create_format(id, &format, Timestamp::now())
            .await
            .unwrap();
    }

    async fn history(&self, kind: &str, id: &str) -> Vec<history::Record> {
        history::page(self.db.db(), kind, id, None, None, 100)
            .await
            .unwrap()
    }

    /// Says the title row `owner_id` has the TMDB id `tmdb`.
    async fn tmdb(&self, owner_kind: &str, owner_id: &str, tmdb: &str) {
        self.db
            .query(
                "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES (?, ?, 'tmdb', ?)",
            )
            .bind(owner_kind)
            .bind(owner_id)
            .bind(tmdb)
            .execute(self.db.db())
            .await
            .unwrap();
    }

    /// A grab stored as sent, for `target`.
    async fn grab(&self, id: &str, target: Option<Value>) -> GrabRecord {
        let now = Timestamp::now();
        let grab = GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: id.to_string(),
            client_id: None,
            client_name: "SAB".into(),
            client_item_id: format!("item-{id}"),
            protocol: Protocol::Usenet,
            indexer_id: Some("ix1".into()),
            release_title: "The.Movie.2021.1080p.WEB-DL-GRP".into(),
            guid: format!("guid-{id}"),
            info_hash: None,
            info_url: None,
            size: Some(4000),
            quality: Some("webdl-1080p".into()),
            target,
            state: grab_state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: None,
        };
        GrabStore::new(self.db.db().clone())
            .insert(&grab)
            .await
            .unwrap();
        grab
    }
}

fn movie_target(library: &Library, tmdb: u32) -> Value {
    json!({"kind": "movie", "library_id": library.id, "title": "The Movie", "tmdb_id": tmdb})
}

fn quality_source(db: &dbtest::TestDb, id: &str) -> impl std::future::Future<Output = String> {
    let db = db.db().clone();
    let id = id.to_string();
    async move {
        db.query("SELECT quality_source FROM video_files WHERE id = ?")
            .bind(id.as_str())
            .fetch_one(&db)
            .await
            .unwrap()
            .get::<String>("quality_source")
            .unwrap()
    }
}

// --- access --------------------------------------------------------------

// --- files -----------------------------------------------------------------

#[tokio::test]
async fn file_scores_use_the_title_then_library_then_server_default_profile() {
    let mut env = env().await;
    let library = env.library(KIND_MOVIES).await;
    let movie = env.movie(&library, "Film").await;
    env.file(
        &library,
        OWNER_MOVIE,
        &movie.id,
        "Film (2021)/Film.2021.1080p.WEB-DL-GRP.mkv",
        false,
    )
    .await;
    env.format("f1", "Good group", "^GRP$").await;
    env.profile("pb", "B", json!([{"format": "f1", "score": 10}]))
        .await;
    env.profile("pa", "A", json!([{"format": "f1", "score": 5}]))
        .await;
    env.profile("pc", "C", json!([{"format": "f1", "score": 100}]))
        .await;
    let uri = format!("/api/v1/admin/movies/{}/files", movie.id);
    let score = |body: &Value| body["items"][0]["custom_format_score"].clone();

    // The server default: the first profile made ("B"), not the first by
    // name ("A").
    let (status, body) = call(&env.app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(score(&body), 10);
    assert_eq!(body["items"][0]["custom_formats"], json!(["Good group"]));
    assert_eq!(body["items"][0]["episodes"], json!([]));

    // The library default.
    moss_acquisition::clients::store::Store::new(env.db.db().clone())
        .set_library_profile(&library.id, "pa")
        .await
        .unwrap();
    let (_, body) = call(&env.app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(score(&body), 5);

    // The title's own profile.
    let (status, body) = call(
        &env.app,
        Method::PATCH,
        &format!("/api/v1/admin/movies/{}/settings", movie.id),
        Some(json!({"profile_id": "pc"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = call(&env.app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(score(&body), 100);
}

#[tokio::test]
async fn a_file_patch_sets_manual_values() {
    let mut env = env().await;
    let library = env.library(KIND_MOVIES).await;
    let movie = env.movie(&library, "Film").await;
    let file = env
        .file(
            &library,
            OWNER_MOVIE,
            &movie.id,
            "Film (2021)/Film.2021.720p.HDTV-GRP.mkv",
            false,
        )
        .await;
    let uri = format!("/api/v1/admin/files/{}", file.id);
    let (status, body) = call(
        &env.app,
        Method::PATCH,
        &uri,
        Some(json!({
            "quality": "remux-1080p",
            "languages": ["french", "French ", "German"],
            "release_group": null,
        })),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], file.id.as_str());
    assert_eq!(
        body["quality"],
        json!({"key": "remux-1080p", "name": "Remux-1080p"})
    );
    assert_eq!(body["languages"], json!(["French", "German"]));
    assert_eq!(body["release_group"], Value::Null);
    assert_eq!(body["quality_source"], "manual");

    // Only the fields sent change.
    let (status, body) = call(
        &env.app,
        Method::PATCH,
        &uri,
        Some(json!({"release_group": " NEW "})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["release_group"], "NEW");
    assert_eq!(body["quality"]["key"], "remux-1080p");
    assert_eq!(body["languages"], json!(["French", "German"]));
}

#[tokio::test]
async fn deleting_files_removes_them_from_disk_and_the_catalog() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let shows = env.library(KIND_SHOWS).await;
    let movie = env.movie(&films, "Film").await;
    let (series, eps) = env.series(&shows, &[(1, 1)]).await;
    let a = env
        .file(&films, OWNER_MOVIE, &movie.id, "Film (2021)/a.mkv", true)
        .await;
    let gone = env
        .file(
            &films,
            OWNER_MOVIE,
            &movie.id,
            "Film (2021)/gone.mkv",
            false,
        )
        .await;
    let ep = env
        .file(
            &shows,
            OWNER_EPISODE,
            &eps["1.1"].id,
            "Show/Season 1/e1.mkv",
            true,
        )
        .await;
    let has_file = |id: String| {
        let db = env.db.db().clone();
        async move {
            db.query("SELECT has_file FROM episodes WHERE id = ?")
                .bind(id.as_str())
                .fetch_one(&db)
                .await
                .unwrap()
                .get::<bool>("has_file")
                .unwrap()
        }
    };
    assert!(has_file(eps["1.1"].id.clone()).await);
    let monitored = |table: &'static str, id: &str| {
        let (db, id) = (env.db.db().clone(), id.to_string());
        async move {
            db.query(&format!("SELECT monitored FROM {table} WHERE id = ?"))
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
                .get::<bool>("monitored")
                .unwrap()
        }
    };
    for table in ["movies", "episodes"] {
        let sql = format!("UPDATE {table} SET monitored = TRUE");
        env.db.db().query(&sql).execute(env.db.db()).await.unwrap();
    }

    let (status, body) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/files/delete",
        Some(json!({"ids": [a.id, gone.id, ep.id, a.id], "unmonitor": true})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"deleted": [a.id, ep.id], "missing": [gone.id], "failed": []})
    );
    assert!(!std::path::Path::new(&films.root_path)
        .join("Film (2021)/a.mkv")
        .exists());
    assert!(!std::path::Path::new(&shows.root_path)
        .join("Show/Season 1/e1.mkv")
        .exists());
    for id in [&a.id, &gone.id, &ep.id] {
        assert!(
            env.catalog.get_video_file(id).await.unwrap().removed(),
            "{id}"
        );
    }
    assert!(!has_file(eps["1.1"].id.clone()).await, "has_file follows");
    assert!(!monitored("episodes", &eps["1.1"].id).await);
    assert!(!monitored("movies", &movie.id).await);

    let rows = env.history(TITLE_MOVIE, &movie.id).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|r| r.event == history::event::FILE_DELETED));
    let rows = env.history(TITLE_SERIES, &series.id).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].event, history::event::FILE_DELETED);
    assert_eq!(rows[0].data["path"], "Show/Season 1/e1.mkv");
    assert_eq!(
        rows[0].episode.as_ref().map(|e| e.id.as_str()),
        Some(eps["1.1"].id.as_str())
    );

    // A removed file is no longer known.
    let (status, body) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/files/delete",
        Some(json!({"ids": [a.id]})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

// --- history ---------------------------------------------------------------

#[tokio::test]
async fn history_filters_by_episode_and_refuses_bad_queries() {
    let mut env = env().await;
    let shows = env.library(KIND_SHOWS).await;
    let (series, eps) = env.series(&shows, &[(1, 1), (1, 2)]).await;
    for key in ["1.1", "1.2"] {
        let file = env
            .file(
                &shows,
                OWNER_EPISODE,
                &eps[key].id,
                &format!("{key}.mkv"),
                false,
            )
            .await;
        history::file_renamed_by_id(env.db.db(), &file.id, "old.mkv", &format!("{key}.mkv")).await;
    }
    let base = format!("/api/v1/admin/series/{}/history", series.id);
    let (status, body) = call(
        &env.app,
        Method::GET,
        &format!("{base}?episode_id={}", eps["1.2"].id),
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0]["episode"],
        json!({"id": eps["1.2"].id, "season": 1, "number": 2})
    );

    for (query, want_code) in [
        ("limit=0", "invalid_limit"),
        ("limit=201", "invalid_limit"),
        ("limit=x", "invalid_limit"),
        ("cursor=!!", "invalid_cursor"),
        ("cursor=bm9jb2xvbg", "invalid_cursor"),
    ] {
        let (status, body) = call(
            &env.app,
            Method::GET,
            &format!("{base}?{query}"),
            None,
            ADMIN,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(code(&body), want_code, "{query}");
    }
    let (status, _) = call(
        &env.app,
        Method::GET,
        &format!("{base}?limit=200"),
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // A series id on the movie route is not found.
    let (status, _) = call(
        &env.app,
        Method::GET,
        &format!("/api/v1/admin/movies/{}/history", series.id),
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A SABnzbd download client on `port`, set to remove failed downloads.
fn removing_client(port: u16) -> moss_acquisition::clients::model::ClientSettings {
    moss_acquisition::clients::model::ClientSettings {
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

/// A grab marked failed while it downloads: the poller no longer follows a
/// failed grab, so the mark removes the download from a client set to remove
/// failed downloads. While its import runs a grab cannot be marked.
#[tokio::test]
async fn marking_a_download_failed_removes_it_from_the_client_but_not_while_it_imports() {
    use kownip_mocks::http::{ok, FakeHttp, Seen};
    let fake = FakeHttp::start(|seen: &Seen| match seen.q("name") {
        "delete" => ok(r#"{"status": true}"#),
        _ => ok(r#"{"queue": {"slots": []}}"#),
    })
    .await;
    let mut env = env().await;
    moss_acquisition::clients::store::Store::new(env.db.db().clone())
        .create_client(
            "c1",
            &removing_client(fake.port),
            &moss_platform::secrets::Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films, "Film").await;
    env.tmdb("movie", &movie.id, "603").await;
    let mut grab = env.grab("g1", Some(movie_target(&films, 603))).await;
    grab.client_id = Some("c1".into());
    env.db
        .query("UPDATE grabs SET client_id = 'c1' WHERE id = 'g1'")
        .execute(env.db.db())
        .await
        .unwrap();
    moss_acquisition::grab_history::grabbed(env.db.db(), &grab, Some("Indexer"), false).await;
    let rows = env.history(TITLE_MOVIE, &movie.id).await;
    let uri = format!("/api/v1/admin/history/{}/failed", rows[0].id);
    let grabs = GrabStore::new(env.db.db().clone());

    // The poller claimed the import.
    grabs
        .put_state("g1", grab_state::IMPORTING, None, Timestamp::now())
        .await
        .unwrap();
    let (status, body) = call(&env.app, Method::POST, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "history_not_failable");
    assert_eq!(body["error"]["details"]["state"], "importing");
    assert_eq!(
        grabs.get("g1").await.unwrap().unwrap().state,
        grab_state::IMPORTING
    );
    assert!(Blocklist::new(env.db.db().clone())
        .list()
        .await
        .unwrap()
        .is_empty());
    assert!(env.events.0.lock().unwrap().is_empty());

    // Back to downloading: the mark takes it and removes the download.
    grabs
        .put_state("g1", grab_state::DOWNLOADING, None, Timestamp::now())
        .await
        .unwrap();
    let (status, body) = call(&env.app, Method::POST, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        grabs.get("g1").await.unwrap().unwrap().state,
        grab_state::FAILED
    );
    let deletes: Vec<String> = fake
        .seen()
        .iter()
        .filter(|s| s.q("name") == "delete")
        .map(|s| format!("{}:{}:{}", s.q("mode"), s.q("value"), s.q("del_files")))
        .collect();
    assert!(!deletes.is_empty(), "the download was not removed");
    assert!(
        deletes.iter().all(|d| d.ends_with(":item-g1:1")),
        "{deletes:?}"
    );
}

#[tokio::test]
async fn only_rows_of_a_known_download_can_be_marked_failed() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films, "Film").await;
    env.tmdb("movie", &movie.id, "603").await;
    // An imported row without a grab.
    put_import_mark(
        env.db.db(),
        &films.id,
        "a.mkv",
        "Film.2021.1080p.WEB-DL-GRP",
        None,
        None,
    )
    .await
    .unwrap();
    env.file(&films, OWNER_MOVIE, &movie.id, "a.mkv", false)
        .await;
    // A grabbed row whose grab is gone.
    let grab = env.grab("g2", Some(movie_target(&films, 603))).await;
    moss_acquisition::grab_history::grabbed(env.db.db(), &grab, None, false).await;
    env.db
        .query("DELETE FROM grabs WHERE id = 'g2'")
        .execute(env.db.db())
        .await
        .unwrap();
    let rows = env.history(TITLE_MOVIE, &movie.id).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    for row in &rows {
        let (status, body) = call(
            &env.app,
            Method::POST,
            &format!("/api/v1/admin/history/{}/failed", row.id),
            None,
            ADMIN,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{}: {body}", row.event);
        assert_eq!(code(&body), "history_not_failable");
        assert_eq!(body["error"]["details"]["event"], row.event.as_str());
    }
    assert!(env.events.0.lock().unwrap().is_empty());
}

// --- history writers -------------------------------------------------------

#[tokio::test]
async fn an_import_over_a_file_writes_imported_and_upgraded() {
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films, "Film").await;
    let old = env
        .file(
            &films,
            OWNER_MOVIE,
            &movie.id,
            "Film.2021.720p.HDTV-OLD.mkv",
            false,
        )
        .await;
    put_import_mark(
        env.db.db(),
        &films.id,
        "Film (2021) WEBDL-1080p.mkv",
        "Film.2021.1080p.WEB-DL-NEW",
        Some("g1"),
        None,
    )
    .await
    .unwrap();
    let new = env
        .file(
            &films,
            OWNER_MOVIE,
            &movie.id,
            "Film (2021) WEBDL-1080p.mkv",
            false,
        )
        .await;
    let rows = env.history(TITLE_MOVIE, &movie.id).await;
    let imported: Vec<_> = rows
        .iter()
        .filter(|r| r.event == history::event::IMPORTED)
        .collect();
    let upgraded: Vec<_> = rows
        .iter()
        .filter(|r| r.event == history::event::UPGRADED)
        .collect();
    assert_eq!((imported.len(), upgraded.len()), (1, 1), "{rows:?}");
    assert_eq!(
        imported[0].data,
        json!({"path": "Film (2021) WEBDL-1080p.mkv", "file_id": new.id})
    );
    assert_eq!(
        imported[0].source_title.as_deref(),
        Some("Film.2021.1080p.WEB-DL-NEW")
    );
    assert_eq!(upgraded[0].grab_id.as_deref(), Some("g1"));
    assert_eq!(upgraded[0].quality.as_deref(), Some("webdl-1080p"));
    assert_eq!(
        upgraded[0].data,
        json!({
            "old_quality": "hdtv-720p",
            "old_path": "Film.2021.720p.HDTV-OLD.mkv",
            "old_file_id": old.id,
            "path": "Film (2021) WEBDL-1080p.mkv",
            "old_deleted": true,
        })
    );
    assert_eq!(quality_source(&env.db, &new.id).await, "release");
}

#[tokio::test]
async fn an_upgrade_import_keeps_the_file_on_a_read_only_library() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = env().await;
    let films = env.library(KIND_MOVIES).await;
    let movie = env.movie(&films, "Film").await;
    let old_rel = "Film.2021.720p.HDTV-OLD.mkv";
    let old = env
        .file(&films, OWNER_MOVIE, &movie.id, old_rel, true)
        .await;
    let new_rel = "Film (2021) WEBDL-1080p.mkv";
    // The new file is written before the root turns read-only, as an import
    // through another path (a mount the server cannot write) would leave it.
    let root = std::path::PathBuf::from(&films.root_path);
    std::fs::write(root.join(new_rel), b"video").unwrap();
    let mode = |m| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    put_import_mark(
        env.db.db(),
        &films.id,
        new_rel,
        "Film.2021.1080p.WEB-DL-NEW",
        Some("g1"),
        None,
    )
    .await
    .unwrap();
    env.file(&films, OWNER_MOVIE, &movie.id, new_rel, false)
        .await;
    mode(0o755);
    let rows = env.history(TITLE_MOVIE, &movie.id).await;
    let upgraded = rows
        .iter()
        .find(|r| r.event == history::event::UPGRADED)
        .expect("an upgraded row");
    assert_eq!(upgraded.data["old_deleted"], json!(false));
    assert!(
        rows.iter().any(|r| r.event == history::event::IMPORTED),
        "the import still happens"
    );
    assert!(root.join(old_rel).exists(), "the old file stays");
    let removed: Option<i64> = env
        .db
        .db()
        .query("SELECT removed_at FROM video_files WHERE id = ?")
        .bind(old.id.as_str())
        .fetch_one(env.db.db())
        .await
        .unwrap()
        .get("removed_at")
        .unwrap();
    assert_eq!(removed, None, "the old file stays live");
}

/// A file whose name says no language is in the original language of its title.
#[tokio::test]
async fn a_file_is_scored_with_the_original_language_of_its_title() {
    let mut env = env().await;
    let library = env.library(KIND_MOVIES).await;
    let movie = env.movie(&library, "Film").await;
    let path = "Film (2021)/Film.2021.1080p.WEB-DL-GRP.mkv";
    env.file(&library, OWNER_MOVIE, &movie.id, path, false)
        .await;
    let format = serde_json::from_value(json!({
        "name": "Japanese",
        "conditions": [{"type": "language", "value": "Japanese"}],
    }))
    .unwrap();
    moss_acquisition::quality::Store::new(env.db.db().clone())
        .create_format("ja", &format, Timestamp::now())
        .await
        .unwrap();
    env.profile("p", "P", json!([{"format": "ja", "score": 7}]))
        .await;
    let uri = format!("/api/v1/admin/movies/{}/files", movie.id);
    let (_, body) = call(&env.app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(body["items"][0]["custom_format_score"], 0);
    env.db
        .db()
        .query("UPDATE movies SET original_language = 'ja' WHERE id = ?")
        .bind(movie.id.as_str())
        .execute(env.db.db())
        .await
        .unwrap();
    let (_, body) = call(&env.app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(body["items"][0]["custom_format_score"], 7);
    assert_eq!(body["items"][0]["custom_formats"], json!(["Japanese"]));
}
