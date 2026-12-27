use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::plan::{self, Proposal, Status};
use super::*;
use moss_acquisition::naming::Store;
use moss_catalog::testing as fixtures;
use moss_catalog::{Library, Store as Catalog};
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};

const ADMIN: Option<bool> = Some(true);

struct Env {
    app: axum::Router,
    catalog: Arc<Catalog>,
    quality: moss_acquisition::quality::Store,
    root: tempfile::TempDir,
    _db: dbtest::TestDb,
}

async fn env() -> Env {
    let (catalog, db) = fixtures::store().await;
    let quality = moss_acquisition::quality::Store::new(db.db().clone());
    let handler = Handler::new(
        Store::new(db.db().clone()),
        quality.clone(),
        Arc::clone(&catalog),
    );
    let mut mux = api::Mux::new();
    handler.routes(&mut mux);
    Env {
        app: mux.router(),
        catalog,
        quality,
        root: tempfile::tempdir().unwrap(),
        _db: db,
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

fn write(root: &Path, rel: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, [b'x'; 100]).unwrap();
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel).exists()
}

impl Env {
    /// A library of `kind` whose root is the temp folder.
    async fn library(&self, kind: &str) -> Library {
        let mut library = Library {
            name: "Lib".into(),
            kind: kind.into(),
            root_path: self.root.path().to_string_lossy().into_owned(),
            ..Library::default()
        };
        self.catalog.create_library(&mut library).await.unwrap();
        library
    }

    /// A movie with one file on disk and in the catalog.
    async fn film(
        &self,
        library: &Library,
        title: &str,
        year: i64,
        rel: &str,
    ) -> moss_catalog::VideoFile {
        write(self.root.path(), rel);
        let movie = fixtures::movie(&self.catalog, library, title, year).await;
        fixtures::file(&self.catalog, library, &movie, rel).await
    }
}

fn preview_uri(library: &Library) -> String {
    format!("/api/v1/admin/libraries/{}/rename-preview", library.id)
}

fn rename_uri(library: &Library) -> String {
    format!("/api/v1/admin/libraries/{}/rename", library.id)
}

#[tokio::test]
async fn the_test_route_makes_sample_names_without_touching_anything() {
    let env = env().await;
    let (status, body) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/naming/test",
        Some(json!({})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["movie_file"],
        "The Movie Title (2010) Bluray-1080p Proper"
    );
    assert_eq!(body["movie_folder"], "The Movie Title (2010)");
    assert_eq!(body["series_folder"], "The Series Title! (2010)");
    assert_eq!(body["season_folder"], "Season 1");
    assert_eq!(
        body["episode_file"],
        "The Series Title! (2010) - S01E01 - Episode Title (1) HDTV-720p Proper"
    );

    // A config in the body is tried without being saved.
    let mut config = moss_release::naming::Config {
        movie_file: "{Movie Title} ({Release Year}) {MediaInfo Full} {Release Group}".into(),
        ..moss_release::naming::Config::default()
    };
    let (_, body) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/naming/test",
        Some(json!({"config": config})),
        ADMIN,
    )
    .await;
    assert_eq!(
        body["movie_file"],
        "The Movie Title (2010) x264 DTS-HD MA [EN+ES] RlsGrp"
    );
    let (_, saved) = call(&env.app, Method::GET, "/api/v1/admin/naming", None, ADMIN).await;
    assert_eq!(
        saved["movie_file"],
        "{Movie Title} ({Release Year}) {Quality Full}"
    );

    // A config that breaks a rule is refused here too.
    config.movie_file = "{Quality Full}".into();
    let (status, _) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/naming/test",
        Some(json!({"config": config})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_quality_title_and_an_included_format_reach_the_name() {
    let env = env().await;
    env.quality
        .set_title(moss_release::Quality::Bluray1080p, "Blu-ray 1080p")
        .await
        .unwrap();
    for (id, name, include) in [("f1", "Group Tag", true), ("f2", "Hidden", false)] {
        let format: moss_release::CustomFormat = serde_json::from_value(json!({
            "name": name,
            "conditions": [{"type": "group", "pattern": "^GRP$"}],
            "include_in_name": include,
        }))
        .unwrap();
        env.quality
            .create_format(id, &format, Timestamp::now())
            .await
            .unwrap();
    }
    let (_, mut config) = call(&env.app, Method::GET, "/api/v1/admin/naming", None, ADMIN).await;
    config.as_object_mut().unwrap().remove("tokens");
    config["movie_file"] = json!("{Movie Title} ({Release Year}) {Quality Title} {Custom Formats}");
    call(
        &env.app,
        Method::PUT,
        "/api/v1/admin/naming",
        Some(config),
        ADMIN,
    )
    .await;
    let films = env.library("movies").await;
    let file = env
        .film(&films, "Heat", 1995, "Heat.1995.1080p.BluRay.x264-GRP.mkv")
        .await;
    let (_, body) = call(
        &env.app,
        Method::POST,
        "/api/v1/admin/naming/test",
        Some(json!({"movie_id": file.owner_id})),
        ADMIN,
    )
    .await;
    // The title is the one set for the quality; only the flagged format shows.
    assert_eq!(body["movie_file"], "Heat (1995) Blu-ray 1080p Group Tag");
}

// --- rename ------------------------------------------------------------

#[tokio::test]
async fn a_preview_refuses_a_body_it_does_not_know() {
    let env = env().await;
    let films = env.library("movies").await;
    let uri = preview_uri(&films);
    let (status, _) = call(&env.app, Method::POST, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK);
    let typo = Some(json!({"folder": true}));
    let (status, _) = call(&env.app, Method::POST, &uri, typo, ADMIN).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn episodes_are_renamed_and_the_season_folder_is_used_on_request() {
    let env = env().await;
    let shows = env.library("shows").await;
    let series = fixtures::series(&env.catalog, &shows, "Fargo", 2014).await;
    let season = fixtures::season(&env.catalog, &series, 2).await;
    let one = fixtures::episode(&env.catalog, &season, 1, "Waiting for Dutch").await;
    let two = fixtures::episode(&env.catalog, &season, 2, "Before the Law").await;
    for (episode, rel) in [
        (&one, "Fargo/S02E01.720p.HDTV.x264-GRP.mkv"),
        (&two, "Fargo/S02E02.720p.HDTV.x264-GRP.mkv"),
    ] {
        write(env.root.path(), rel);
        fixtures::episode_file(&env.catalog, &shows, episode, rel).await;
    }
    let (_, preview) = call(
        &env.app,
        Method::POST,
        &preview_uri(&shows),
        Some(json!({})),
        ADMIN,
    )
    .await;
    let mut targets: Vec<_> = preview["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["to"].as_str().unwrap().to_string())
        .collect();
    targets.sort();
    assert_eq!(
        targets,
        [
            "Fargo/Fargo - S02E01 - Waiting for Dutch HDTV-720p.mkv",
            "Fargo/Fargo - S02E02 - Before the Law HDTV-720p.mkv",
        ]
    );
    let (_, preview) = call(
        &env.app,
        Method::POST,
        &preview_uri(&shows),
        Some(json!({"folders": true})),
        ADMIN,
    )
    .await;
    assert!(preview["items"].as_array().unwrap().iter().all(|i| i["to"]
        .as_str()
        .unwrap()
        .starts_with("Fargo/Season 2/Fargo - S02E0")));
}

#[tokio::test]
async fn a_file_that_changed_after_the_preview_is_left_alone() {
    let env = env().await;
    let films = env.library("movies").await;
    let file = env
        .film(&films, "Heat", 1995, "Heat.1995.1080p.BluRay.x264-GRP.mkv")
        .await;
    let (_, preview) = call(
        &env.app,
        Method::POST,
        &preview_uri(&films),
        Some(json!({})),
        ADMIN,
    )
    .await;
    std::fs::remove_file(env.root.path().join("Heat.1995.1080p.BluRay.x264-GRP.mkv")).unwrap();
    let plan_id = preview["plan_id"].as_str().unwrap();
    let (_, done) = call(
        &env.app,
        Method::POST,
        &rename_uri(&films),
        Some(json!({"plan_id": plan_id})),
        ADMIN,
    )
    .await;
    assert_eq!(done["moved"], 0);
    assert_eq!(done["changed"], 1);
    let row = env.catalog.get_video_file(&file.id).await.unwrap();
    assert_eq!(row.rel_path, "Heat.1995.1080p.BluRay.x264-GRP.mkv");
}

#[tokio::test]
async fn a_file_whose_size_changed_after_the_preview_is_left_alone() {
    let env = env().await;
    let films = env.library("movies").await;
    let file = env
        .film(&films, "Heat", 1995, "Heat.1995.1080p.BluRay.x264-GRP.mkv")
        .await;
    let (_, preview) = call(
        &env.app,
        Method::POST,
        &preview_uri(&films),
        Some(json!({})),
        ADMIN,
    )
    .await;
    let path = env.root.path().join("Heat.1995.1080p.BluRay.x264-GRP.mkv");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(b"more");
    std::fs::write(&path, bytes).unwrap();
    let plan_id = preview["plan_id"].as_str().unwrap();
    let (_, done) = call(
        &env.app,
        Method::POST,
        &rename_uri(&films),
        Some(json!({"plan_id": plan_id})),
        ADMIN,
    )
    .await;
    assert_eq!(done["moved"], 0);
    assert_eq!(done["changed"], 1);
    assert!(path.exists());
    let row = env.catalog.get_video_file(&file.id).await.unwrap();
    assert_eq!(row.rel_path, "Heat.1995.1080p.BluRay.x264-GRP.mkv");
}

// --- the plan rules ----------------------------------------------------

fn proposal(id: &str, from: &str, to: Option<&str>) -> Proposal {
    Proposal {
        file_id: id.into(),
        from: from.into(),
        to: to.map(str::to_string),
    }
}

#[test]
fn a_change_of_case_alone_is_a_move() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "heat.mkv");
    let items = plan::classify(
        dir.path(),
        vec![proposal("1", "heat.mkv", Some("Heat.mkv"))],
        &Limits::default(),
    );
    assert_eq!(items[0].status, Status::Move);
    plan::move_file(dir.path(), "heat.mkv", "Heat.mkv").unwrap();
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["Heat.mkv"]);
}

/// An on-demand file has nothing on disk: the apply moves its row only, and
/// it stays on-demand.
#[tokio::test]
async fn an_on_demand_file_is_renamed_in_the_catalog_only() {
    let env = env().await;
    let films = env.library("movies").await;
    let rel = "Heat.1995.1080p.BluRay.x264-GRP.mkv";
    let size: u64 = 58_900_000_000;
    let stream = moss_vodengine::storage::stream::OnDemand::Torrent {
        hash: "abc".into(),
        file: 0,
        size,
        name: "Heat.1995.1080p.BluRay.x264-GRP.mkv".into(),
        client: None,
    };
    let movie = fixtures::movie(&env.catalog, &films, "Heat", 1995).await;
    let mut file = fixtures::file(&env.catalog, &films, &movie, rel).await;
    file.size = size as i64;
    env.catalog
        .save_video_file(&mut file, &mut [])
        .await
        .unwrap();
    std::fs::remove_file(env.root.path().join(rel)).ok();
    moss_vodengine::storage::stream_sources::record(env.catalog.db(), &file.id, &stream, 1)
        .await
        .unwrap();

    let (_, preview) = call(
        &env.app,
        Method::POST,
        &preview_uri(&films),
        Some(json!({})),
        ADMIN,
    )
    .await;
    assert_eq!(preview["counts"]["move"], 1, "{preview}");
    let plan_id = preview["plan_id"].as_str().unwrap();
    let (_, done) = call(
        &env.app,
        Method::POST,
        &rename_uri(&films),
        Some(json!({"plan_id": plan_id})),
        ADMIN,
    )
    .await;
    assert_eq!(done["changed"], 0, "{done}");
    assert_eq!(done["moved"], 1, "{done}");
    let renamed = env.catalog.get_video_file(&file.id).await.unwrap();
    assert_ne!(renamed.rel_path, rel);
    assert!(!exists(env.root.path(), &renamed.rel_path));
    assert_eq!(
        moss_vodengine::storage::stream_sources::get(env.catalog.db(), &file.id)
            .await
            .unwrap(),
        Some(stream)
    );
}

/// A file with two episodes is renamed once, and keeps both numbers.
#[tokio::test]
async fn a_double_file_is_renamed_once_with_both_numbers() {
    let env = env().await;
    let library = env.library(moss_catalog::KIND_SHOWS).await;
    let show = fixtures::series(&env.catalog, &library, "Show", 2020).await;
    let season = fixtures::season(&env.catalog, &show, 1).await;
    let one = fixtures::episode(&env.catalog, &season, 1, "First").await;
    let two = fixtures::episode(&env.catalog, &season, 2, "Second").await;
    let rel = "Show/double.mkv";
    write(env.root.path(), rel);
    let mut file = fixtures::episode_file(&env.catalog, &library, &one, rel).await;
    file.later = Some(vec![two.id]);
    env.catalog
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");
    let (status, body) = call(
        &env.app,
        Method::POST,
        &preview_uri(&library),
        Some(json!({})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{body}");
    let to = items[0]["to"].as_str().expect("to");
    assert!(to.contains("S01E01-E02"), "{to}");
}
