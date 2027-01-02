//! `GET /api/v1/titles/{id}/acquisition`: a title's open requests and
//! downloads, against the real catalog and a fake SABnzbd.

use std::sync::Arc;

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::grab::{GrabRecord, GrabStore};
use super::http::Handler;
use super::requests::{RequestRecord, RequestStore, Requests, TitleOptions};
use crate::clients::model::{ClientSettings, IndexerSettings};
use crate::clients::store::Store as ClientStore;
use kownip_mocks::http::{closed_port, ok, FakeHttp, Seen};
use moss_platform::api;
use moss_platform::db::{dbtest, Db};
use moss_platform::identity::{with_user, User};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

/// A SABnzbd that downloads `nzo_1` and lists nothing else.
fn sab(seen: &Seen) -> kownip_mocks::http::Reply {
    match seen.q("mode") {
        "queue" => ok(r#"{"queue": {"paused": false, "slots": [
            {"nzo_id": "nzo_1", "filename": "Show.S02", "cat": "kownip", "status": "Downloading",
             "mb": "2048", "mbleft": "512", "timeleft": "0:02:00"}]}}"#),
        "history" => ok(r#"{"history": {"slots": []}}"#),
        _ => ok("{}"),
    }
}

async fn exec(db: &Db, sql: &str) {
    db.query(sql).execute(db).await.unwrap();
}

struct Setup {
    app: axum::Router,
    db: dbtest::TestDb,
    /// The data directory the request art is served from.
    data: tempfile::TempDir,
    _fake: FakeHttp,
}

fn client(name: &str, port: u16) -> ClientSettings {
    ClientSettings {
        name: name.into(),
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

/// A film (catalog `mv1`, guide `tm-film`, TMDB 603) and a show (catalog
/// `sr1`, guide `tm-show`, TVDB 121361 on the catalog row), three users,
/// an indexer and two clients: `c1` answers, `c2` cannot be reached.
async fn setup() -> Setup {
    let db = dbtest::open_test_db().await;
    let d = db.db().clone();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lm', 'Films', 'movies', '/films', 0)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('ls', 'Shows', 'shows', '/shows', 0)",
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) VALUES ('tm-film', 'movie', 'tmdb', '603', 'The Matrix', 0)",
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) VALUES ('tm-show', 'series', 'tmdb', '1399', 'The Show', 0)",
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at, metadata_id) VALUES ('mv1', 'lm', 'The Matrix', 'matrix', 1, 1, 'tm-film')",
        "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at, metadata_id) VALUES ('sr1', 'ls', 'The Show', 'show', 1, 1, 'tm-show')",
        "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES ('series', 'sr1', 'tvdb', '121361')",
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u-admin', 'admin', 'Admin', 0, 0)",
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u-bob', 'bob', 'Bob', 0, 0)",
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u-eve', 'eve', 'Eve', 0, 0)",
    ] {
        exec(&d, sql).await;
    }
    let fake = FakeHttp::start(sab).await;
    let clients = ClientStore::new(d.clone());
    let indexer: IndexerSettings = IndexerSettings {
        name: "Feed".into(),
        kind: "newznab".into(),
        base_url: fake.url(),
        api_path: "/api".into(),
        categories: vec![5000],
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
    };
    clients
        .create_indexer(
            "i1",
            &indexer,
            &Secret::new("k"),
            Some(true),
            Timestamp::now(),
        )
        .await
        .unwrap();
    clients
        .create_client(
            "c1",
            &client("SAB", fake.port),
            &Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    clients
        .create_client(
            "c2",
            &client("Down", closed_port().await),
            &Secret::new("k"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let catalog = Arc::new(moss_catalog::Store::new(d.clone()));
    let data = tempfile::tempdir().unwrap();
    let images = Arc::new(moss_catalog::browse::Handler::new(
        Arc::clone(&catalog),
        data.path().to_str().unwrap(),
    ));
    let requests = Arc::new(Requests::from_db(
        d,
        catalog,
        moss_platform::background::Background::new(),
        crate::poll::PollWaker::default(),
    ));
    let mut mux = api::Mux::new();
    Handler::new(requests).with_images(images).routes(&mut mux);
    Setup {
        app: mux.router(),
        db,
        data,
        _fake: fake,
    }
}

async fn get(app: &axum::Router, uri: &str, user: &str, is_admin: bool) -> (StatusCode, Value) {
    let (status, bytes) = get_raw(app, uri, user, is_admin).await;
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn get_raw(
    app: &axum::Router,
    uri: &str,
    user: &str,
    is_admin: bool,
) -> (StatusCode, axum::body::Bytes) {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    with_user(
        request.extensions_mut(),
        User {
            id: user.into(),
            username: user.into(),
            display_name: user.into(),
            is_admin,
        },
    );
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (
        status,
        response.into_body().collect().await.unwrap().to_bytes(),
    )
}

pub(super) fn request(
    id: &str,
    user: &str,
    metadata_id: &str,
    season: Option<u32>,
) -> RequestRecord {
    RequestRecord {
        id: id.into(),
        user_id: user.into(),
        metadata_id: metadata_id.into(),
        kind: if season.is_some() { "episode" } else { "movie" }.into(),
        library_id: if season.is_some() { "ls" } else { "lm" }.into(),
        profile_id: "p1".into(),
        season,
        episodes: Vec::new(),
        state: "wanted".into(),
        reason: None,
        grab_id: None,
        approved_by: None,
        searched_at: None,
        created_at: Timestamp(1_700_000_000_000),
        updated_at: Timestamp(1_700_000_000_000),
        options: TitleOptions::default(),
        job_id: None,
        retry_at: None,
        retry_count: 0,
    }
}

pub(super) fn grab(id: &str, client: &str, item: &str, target: Value) -> GrabRecord {
    GrabRecord {
        title_check: None,
        custom_formats: Vec::new(),
        languages: Vec::new(),
        id: id.into(),
        client_id: Some(client.into()),
        client_name: if client == "c1" { "SAB" } else { "Down" }.into(),
        client_item_id: item.into(),
        protocol: Protocol::Usenet,
        indexer_id: Some("i1".into()),
        release_title: format!("Release.{id}"),
        guid: format!("guid-{id}"),
        info_hash: None,
        info_url: None,
        size: Some(1000),
        quality: Some("webdl-1080p".into()),
        target: Some(target),
        state: "downloading".into(),
        message: None,
        created_at: Timestamp(1_700_000_100_000),
        updated_at: Timestamp(1_700_000_100_000),
        request_id: None,
        category: None,
    }
}

fn episode_target(tvdb_id: u32, season: u32, episodes: &[u32]) -> Value {
    let episodes: Vec<Value> = episodes.iter().map(|n| json!({"number": n})).collect();
    json!({"kind": "episode", "library_id": "ls", "title": "The Show",
           "tvdb_id": tvdb_id, "season": season, "episodes": episodes})
}

/// The `(season, episodes, request id, grab id)` of each item.
fn shape(body: &Value) -> Vec<(Value, Value, Value, Value)> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["season"].clone(),
                i["episodes"].clone(),
                i["request"]["id"].clone(),
                i["grab"]["id"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_show_lists_requests_and_downloads_in_order() {
    let s = setup().await;
    let requests = RequestStore::new(s.db.db().clone());
    let grabs = GrabStore::new(s.db.db().clone());

    // Season 2: Bob's request with its open download.
    grabs
        .insert(&grab("g1", "c1", "NZO_1", episode_target(121361, 2, &[])))
        .await
        .unwrap();
    let mut r = request("r1", "u-bob", "tm-show", Some(2));
    r.state = "grabbed".into();
    r.grab_id = Some("g1".into());
    r.searched_at = Some(Timestamp(1_700_000_050_000));
    requests.insert(&r).await.unwrap();
    // Season 1: Eve asks for episodes 3 and 1. Season 3: Bob, still pending
    // (one open request per season).
    let mut r = request("r2", "u-eve", "tm-show", Some(1));
    r.episodes = vec![3, 1];
    requests.insert(&r).await.unwrap();
    let mut r = request("r3", "u-bob", "tm-show", Some(3));
    r.state = "pending".into();
    requests.insert(&r).await.unwrap();
    // A closed request is not listed.
    let mut r = request("r4", "u-bob", "tm-show", Some(3));
    r.state = "available".into();
    requests.insert(&r).await.unwrap();
    // A download with no request, matched by the TVDB id.
    grabs
        .insert(&grab(
            "g2",
            "c1",
            "nzo_2",
            episode_target(121361, 1, &[6, 5]),
        ))
        .await
        .unwrap();
    // Not listed: another show, a film with the same id, a closed download.
    grabs
        .insert(&grab("g3", "c1", "nzo_3", episode_target(999, 1, &[1])))
        .await
        .unwrap();
    grabs
        .insert(&grab(
            "g4",
            "c1",
            "nzo_4",
            json!({"kind": "movie", "library_id": "lm", "title": "X", "tmdb_id": 1399}),
        ))
        .await
        .unwrap();
    let mut closed = grab("g5", "c1", "nzo_5", episode_target(121361, 1, &[2]));
    closed.state = "imported".into();
    grabs.insert(&closed).await.unwrap();

    let (status, body) = get(&s.app, "/api/v1/titles/sr1/acquisition", "u-admin", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        shape(&body),
        vec![
            (json!(1), json!([1, 3]), json!("r2"), Value::Null),
            (json!(1), json!([5, 6]), Value::Null, json!("g2")),
            (json!(2), json!([]), json!("r1"), json!("g1")),
            (json!(3), json!([]), json!("r3"), Value::Null),
        ],
        "{body}"
    );
    let season_2 = &body["items"][2];
    assert_eq!(
        season_2["request"],
        json!({"id": "r1", "state": "grabbed", "user_id": "u-bob", "requested_by": "Bob",
               "mine": false, "created_at": Timestamp(1_700_000_000_000),
               "searched_at": Timestamp(1_700_000_050_000), "searching": false,
               "reason": null, "next_search_at": null, "job_id": null,
               "episodes_total": null, "episodes_covered": null})
    );
    let g1 = &season_2["grab"];
    assert_eq!(g1["state"], "downloading");
    assert_eq!(g1["imported_at"], Value::Null);
    assert_eq!(g1["release_title"], "Release.g1");
    assert_eq!(g1["indexer_name"], "Feed");
    assert_eq!(g1["client_name"], "SAB");
    assert_eq!(g1["protocol"], "usenet");
    assert_eq!(g1["size"], 1000);
    assert_eq!(g1["quality"], "webdl-1080p");
    assert_eq!(g1["quality_name"], "WEBDL-1080p", "the name beside the key");
    assert_eq!(g1["client_error"], Value::Null);
    assert_eq!(g1["can_pause"], true);
    assert_eq!(
        g1["live"],
        json!({"status": "downloading", "total_bytes": 2048u64 * 1024 * 1024,
               "remaining_bytes": 512u64 * 1024 * 1024, "eta_seconds": 120,
               "message": null, "seeding": false, "step": null, "step_percent": null}),
        "the client's id matches in any case"
    );
    // The client does not list g2.
    let g2 = &body["items"][1]["grab"];
    assert_eq!(g2["live"], Value::Null);
    assert_eq!(g2["client_error"], Value::Null);
    assert_eq!(body["items"][1]["request"], Value::Null);

    // The guide id gives the same items.
    let (_, by_metadata) = get(
        &s.app,
        "/api/v1/titles/tm-show/acquisition",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(shape(&by_metadata), shape(&body));

    // Bob sees only his own requests, and no download without a request.
    let (status, body) = get(&s.app, "/api/v1/titles/sr1/acquisition", "u-bob", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        shape(&body),
        vec![
            (json!(2), json!([]), json!("r1"), json!("g1")),
            (json!(3), json!([]), json!("r3"), Value::Null),
        ]
    );
    assert_eq!(body["items"][1]["request"]["mine"], true);
    assert_eq!(body["items"][1]["request"]["requested_by"], "Bob");
    assert!(!body.to_string().contains("Eve"), "{body}");

    // A user with no request sees nothing.
    let (_, body) = get(&s.app, "/api/v1/titles/sr1/acquisition", "u-zoe", false).await;
    assert_eq!(body, json!({"items": []}));
}

/// A just-imported download stays on its title, with its now `available`
/// request, until the catalog has its file; then both go.
#[tokio::test]
async fn an_imported_download_stays_until_the_catalog_has_its_file() {
    let s = setup().await;
    let d = s.db.db().clone();
    let requests = RequestStore::new(d.clone());
    let grabs = GrabStore::new(d.clone());
    let now = Timestamp::now();
    let mut r = request("rf", "u-eve", "tm-film", None);
    r.state = "available".into();
    r.grab_id = Some("gl".into());
    requests.insert(&r).await.unwrap();
    let mut g = grab(
        "gl",
        "c1",
        "nzo_8",
        json!({"kind": "movie", "library_id": "lm", "title": "The Matrix", "tmdb_id": 603}),
    );
    g.state = "imported".into();
    g.updated_at = now;
    grabs.insert(&g).await.unwrap();
    // An imported grab long ago, its file never scanned: gone already.
    let mut old = grab(
        "gold",
        "c1",
        "nzo_7",
        json!({"kind": "movie", "library_id": "lm", "title": "The Matrix", "tmdb_id": 603}),
    );
    old.state = "imported".into();
    grabs.insert(&old).await.unwrap();
    for (path, grab_id) in [("The Matrix/a.mkv", "gl"), ("The Matrix/old.mkv", "gold")] {
        d.query(
            "INSERT INTO import_marks (library_id, rel_path, release_title, grab_id, created_at) \
             VALUES ('lm', ?, 'Release', ?, 0)",
        )
        .bind(path)
        .bind(grab_id)
        .execute(&d)
        .await
        .unwrap();
    }

    let (status, body) = get(&s.app, "/api/v1/titles/mv1/acquisition", "u-eve", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        shape(&body),
        vec![(Value::Null, json!([]), json!("rf"), json!("gl"))]
    );
    let item = &body["items"][0];
    assert_eq!(item["request"]["state"], "available");
    assert_eq!(item["request"]["searching"], false);
    assert_eq!(item["request"]["next_search_at"], Value::Null);
    assert_eq!(item["grab"]["state"], "imported");
    assert_eq!(
        item["grab"]["imported_at"],
        serde_json::to_value(now).unwrap()
    );
    assert_eq!(item["grab"]["live"], Value::Null);
    assert_eq!(item["grab"]["client_error"], Value::Null);
    // Another user does not see Eve's request, nor the download.
    let (_, body) = get(&s.app, "/api/v1/titles/mv1/acquisition", "u-bob", false).await;
    assert_eq!(body, json!({"items": []}));

    // The scan saves the file: the download and its request go.
    exec(
        &d,
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) \
         VALUES ('vf', 'movie', 'mv1', 'lm', 'The Matrix/a.mkv', 1, 1, 'v1', 1)",
    )
    .await;
    let (_, body) = get(&s.app, "/api/v1/titles/mv1/acquisition", "u-admin", true).await;
    assert_eq!(body, json!({"items": []}));
}

// --- request art and the request list -------------------------------------

const POSTER: &[u8] = b"poster-bytes";

/// Stores a poster for `tm-film` on its metadata row, as the art task does.
async fn store_film_poster(s: &Setup) {
    let rel = "images/metadata/tm-film/poster.jpg";
    let path = s.data.path().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, POSTER).unwrap();
    exec(
        s.db.db(),
        &format!(
            "INSERT INTO images (id, owner_kind, owner_id, kind, file_path, source_url, created_at) \
             VALUES ('img-p', 'metadata', 'tm-film', 'poster', '{rel}', 'https://img/poster.jpg', 0)"
        ),
    )
    .await;
}

#[tokio::test]
async fn a_request_shows_its_art_once_stored() {
    let s = setup().await;
    RequestStore::new(s.db.db().clone())
        .insert(&request("rf", "u-bob", "tm-film", None))
        .await
        .unwrap();
    let (status, body) = get(&s.app, "/api/v1/requests/rf", "u-bob", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for field in ["poster_url", "backdrop_url", "logo_url"] {
        assert!(body.get(field).is_none(), "{field}: {body}");
    }

    store_film_poster(&s).await;
    let (_, body) = get(&s.app, "/api/v1/requests/rf", "u-bob", false).await;
    assert_eq!(body["poster_url"], "/images/requests/rf/poster", "{body}");
    assert!(body.get("backdrop_url").is_none(), "{body}");
    let (_, list) = get(&s.app, "/api/v1/requests", "u-bob", false).await;
    assert_eq!(list["items"][0]["poster_url"], "/images/requests/rf/poster");
}

/// Five season requests of the show: `(id, user, state, created, updated)`.
async fn list_fixture(s: &Setup) {
    let store = RequestStore::new(s.db.db().clone());
    for (season, (id, user, state, created, updated)) in [
        ("p-new", "u-bob", "pending", 3, 3),
        ("p-old", "u-eve", "pending", 1, 9),
        ("p-mid", "u-bob", "pending", 2, 2),
        ("w-1", "u-bob", "wanted", 4, 8),
        ("d-1", "u-eve", "declined", 5, 5),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = request(id, user, "tm-show", Some(season as u32 + 1));
        r.state = state.into();
        r.created_at = Timestamp(1_700_000_000_000 + created);
        r.updated_at = Timestamp(1_700_000_000_000 + updated);
        store.insert(&r).await.unwrap();
    }
}

fn ids(body: &Value) -> Vec<&str> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn the_request_list_filters_by_state_and_counts_the_total() {
    let s = setup().await;
    list_fixture(&s).await;

    // Pending alone is the oldest first.
    let (status, body) = get(
        &s.app,
        "/api/v1/requests?all=true&state=pending",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["p-old", "p-mid", "p-new"]);
    assert_eq!(body["total"], 3);

    // Any other filter is the last changed first.
    let (_, body) = get(&s.app, "/api/v1/requests?all=true", "u-admin", true).await;
    assert_eq!(ids(&body), vec!["p-old", "w-1", "d-1", "p-new", "p-mid"]);
    assert_eq!(body["total"], 5);
    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&state=wanted,declined&state=pending",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(ids(&body), vec!["p-old", "w-1", "d-1", "p-new", "p-mid"]);

    // The limit cuts the page, not the total.
    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&state=pending&limit=2",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(ids(&body), vec!["p-old", "p-mid"]);
    assert_eq!(body["total"], 3);

    // Without `all`, an administrator sees their own requests, as a user does.
    let (_, body) = get(&s.app, "/api/v1/requests?state=pending", "u-bob", false).await;
    assert_eq!(ids(&body), vec!["p-mid", "p-new"]);
    assert_eq!(body["total"], 2);
    let (_, body) = get(&s.app, "/api/v1/requests?state=pending", "u-admin", true).await;
    assert_eq!(body["total"], 0);
}

#[tokio::test]
async fn an_administrator_filters_the_request_list_to_one_user() {
    let s = setup().await;
    list_fixture(&s).await;

    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&user_id=u-bob",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(ids(&body), vec!["w-1", "p-new", "p-mid"]);
    assert_eq!(body["total"], 3);

    // It combines with `state` and `limit`; the total is before the limit.
    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&user_id=u-bob&state=pending&limit=1",
        "u-admin",
        true,
    )
    .await;
    assert_eq!(ids(&body), vec!["p-mid"]);
    assert_eq!(body["total"], 2);

    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&user_id=nobody",
        "u-admin",
        true,
    )
    .await;
    assert!(ids(&body).is_empty());
    assert_eq!(body["total"], 0);

    // Without `all=true` it is ignored: the administrator's own list.
    let (_, body) = get(&s.app, "/api/v1/requests?user_id=u-bob", "u-admin", true).await;
    assert_eq!(body["total"], 0);

    // A user who is not an administrator keeps to their own requests.
    let (_, body) = get(
        &s.app,
        "/api/v1/requests?all=true&user_id=u-eve",
        "u-bob",
        false,
    )
    .await;
    assert_eq!(ids(&body), vec!["w-1", "p-new", "p-mid"]);
}

/// A film request into `library` of the title `metadata_id`.
fn film_request(id: &str, metadata_id: &str, library: &str, state: &str) -> RequestRecord {
    let mut r = request(id, "u-bob", metadata_id, None);
    r.library_id = library.into();
    r.state = state.into();
    r
}

/// `POST uri` as the administrator.
async fn post_as_admin(app: &axum::Router, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    with_user(
        request.extensions_mut(),
        User {
            id: "u-admin".into(),
            username: "admin".into(),
            display_name: "Admin".into(),
            is_admin: true,
        },
    );
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn a_request_names_the_library_title_that_holds_it() {
    let s = setup().await;
    let d = s.db.db().clone();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lm2', 'More films', 'movies', '/films2', 0)",
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) VALUES ('tm-new', 'movie', 'tmdb', '604', 'New Film', 0)",
    ] {
        exec(&d, sql).await;
    }
    let store = RequestStore::new(d.clone());
    // The film and the show are in the requests' libraries; the film is not
    // in `lm2`, and no library has `tm-new`.
    let mut show = request("rs", "u-bob", "tm-show", Some(1));
    show.updated_at = Timestamp(1_700_000_000_004);
    for (r, at) in [
        (film_request("rf", "tm-film", "lm", "wanted"), 3),
        (film_request("r-other", "tm-film", "lm2", "pending"), 2),
        (film_request("r-new", "tm-new", "lm", "pending"), 1),
    ] {
        let mut r = r;
        r.updated_at = Timestamp(1_700_000_000_000 + at);
        store.insert(&r).await.unwrap();
    }
    store.insert(&show).await.unwrap();

    let (status, body) = get(&s.app, "/api/v1/requests", "u-bob", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let titles: Vec<(&str, &Value)> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["id"].as_str().unwrap(), &i["title_id"]))
        .collect();
    assert_eq!(
        titles,
        vec![
            ("rs", &json!("sr1")),
            ("rf", &json!("mv1")),
            ("r-other", &Value::Null),
            ("r-new", &Value::Null),
        ]
    );

    // One request answers the same.
    let (_, body) = get(&s.app, "/api/v1/requests/rf", "u-bob", false).await;
    assert_eq!(body["title_id"], "mv1", "{body}");
    let (_, body) = get(&s.app, "/api/v1/requests/r-new", "u-bob", false).await;
    assert_eq!(body["title_id"], Value::Null, "{body}");

    // Approving adds the film to `lm2`: the answer and the list name the new
    // row, not the film of `lm`.
    let (status, body) =
        post_as_admin(&s.app, "/api/v1/admin/requests/r-other/approve", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let added: String = d
        .query("SELECT id FROM movies WHERE metadata_id = 'tm-film' AND library_id = 'lm2'")
        .fetch_one(&d)
        .await
        .unwrap()
        .get("id")
        .unwrap();
    assert_ne!(added, "mv1");
    assert_eq!(body["title_id"], added.as_str(), "{body}");
    let (_, body) = get(&s.app, "/api/v1/requests/r-other", "u-bob", false).await;
    assert_eq!(body["title_id"], added.as_str(), "{body}");
}

#[tokio::test]
async fn a_taken_folder_names_the_field_of_the_form() {
    let s = setup().await;
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("Taken")).unwrap();
    std::fs::write(root.path().join("Taken/old.mkv"), b"x").unwrap();
    let d = s.db.db().clone();
    d.query("UPDATE libraries SET root_path = ? WHERE id = 'lm'")
        .bind(root.path().to_str().unwrap())
        .execute(&d)
        .await
        .unwrap();
    exec(&d, "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) VALUES ('tm-new', 'movie', 'tmdb', '604', 'New Film', 0)").await;
    let body =
        json!({ "metadata_id": "tm-new", "library_id": "lm", "folder": "Taken", "search": false });
    let (status, body) = post_as_admin(&s.app, "/api/v1/requests", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "folder_taken", "{body}");
    assert_eq!(
        body["error"]["details"],
        json!({ "field": "folder", "path": "Taken" }),
        "{body}"
    );
}

struct AllowFilmsOnly;

#[async_trait::async_trait]
impl moss_platform::identity::Access for AllowFilmsOnly {
    async fn libraries(
        &self,
        _user_id: &str,
    ) -> Result<Vec<String>, moss_platform::identity::Error> {
        Ok(vec!["lm".to_string()])
    }

    async fn libraries_on(
        &self,
        _db: &mut moss_platform::db::DbRef<'_>,
        _user_id: &str,
    ) -> Result<Vec<String>, moss_platform::identity::Error> {
        Ok(vec!["lm".to_string()])
    }
}

#[tokio::test]
async fn title_acquisition_hides_ungranted_catalog_titles() {
    let s = setup().await;
    let d = s.db.db().clone();
    let catalog = Arc::new(moss_catalog::Store::new(d.clone()));
    let requests = Arc::new(Requests::from_db(
        d,
        catalog,
        moss_platform::background::Background::new(),
        crate::poll::PollWaker::default(),
    ));
    let mut mux = api::Mux::new();
    Handler::new(requests)
        .with_access(Some(Arc::new(AllowFilmsOnly)))
        .routes(&mut mux);
    let app = mux.router();

    // `mv1` is in `lm` (allowed), `sr1` is in `ls` (denied).
    let (status, _) = get(&app, "/api/v1/titles/mv1/acquisition", "u-bob", false).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = get(&app, "/api/v1/titles/sr1/acquisition", "u-bob", false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // An admin still resolves any catalog title.
    let (status, _) = get(&app, "/api/v1/titles/sr1/acquisition", "u-admin", true).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_download_shows_its_client_by_the_name_the_client_has_now() {
    let s = setup().await;
    let grabs = GrabStore::new(s.db.db().clone());
    // The grab kept the name its client had then; the client is "SAB" now.
    let mut g = grab("g1", "c1", "NZO_1", episode_target(121361, 2, &[]));
    g.client_name = "Old name".into();
    grabs.insert(&g).await.unwrap();
    let (status, body) = get(&s.app, "/api/v1/titles/sr1/acquisition", "u-admin", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["grab"]["client_name"], "SAB", "{body}");
}
