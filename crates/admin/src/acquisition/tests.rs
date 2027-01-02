use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::*;
use kownip_mocks::http::{closed_port, ok, FakeHttp, Seen};
use moss_acquisition::clients::store::Store;
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};

const ADMIN: Option<bool> = Some(true);

fn router(db: &moss_platform::db::Db) -> axum::Router {
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.clone()),
        moss_acquisition::quality::Store::new(db.clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .routes(&mut mux);
    mux.router()
}

async fn app() -> (axum::Router, dbtest::TestDb) {
    let db = dbtest::open_test_db().await;
    (router(db.db()), db)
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

fn indexer(name: &str, base_url: &str) -> Value {
    json!({
        "name": name,
        "kind": "newznab",
        "base_url": base_url,
        "api_key": "k3y",
        "categories": [2000, 2040, 2000],
    })
}

/// Adds the indexer whose base URL is `fake`, so grab links on the fake may
/// reach it on loopback (`indexer::outbound`), and returns its id.
async fn fake_indexer(app: &axum::Router, fake: &FakeHttp) -> String {
    let (status, made) = call(
        app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(indexer("Fake", &fake.url())),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made["id"].as_str().unwrap().to_string()
}

fn sab(name: &str, port: u16) -> Value {
    json!({
        "name": name,
        "kind": "sabnzbd",
        "host": "127.0.0.1",
        "port": port,
        "secret": "sabkey",
    })
}

const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid"/>
</searching></caps>"#;

fn indexer_responder(seen: &Seen) -> kownip_mocks::http::Reply {
    if seen.q("apikey") != "k3y" {
        return ok(r#"<error code="100" description="Incorrect user credentials"/>"#);
    }
    match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok("<rss><channel></channel></rss>"),
    }
}

#[tokio::test]
async fn indexer_refusals() {
    let (app, _db) = app().await;
    let post = |body: Value| {
        let app = app.clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/admin/indexers",
                Some(body),
                ADMIN,
            )
            .await
        }
    };
    let (status, _) = post(indexer("Taken", "https://a.example")).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = post(indexer(" taken ", "https://b.example")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(code(&body), "indexer_name_taken");
    assert_eq!(body["error"]["details"]["field"], "name");

    let cases: Vec<(Value, &str, &str)> = vec![
        (
            json!({"name": "", "kind": "newznab", "base_url": "https://x"}),
            "invalid_indexer",
            "name",
        ),
        (
            json!({"name": "a".repeat(101), "kind": "newznab", "base_url": "https://x"}),
            "invalid_indexer",
            "name",
        ),
        (
            json!({"name": "A", "kind": "rss", "base_url": "https://x"}),
            "invalid_kind",
            "kind",
        ),
        (
            json!({"name": "A", "base_url": "https://x"}),
            "invalid_kind",
            "kind",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "indexer.example"}),
            "invalid_indexer",
            "base_url",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x/?apikey=1"}),
            "invalid_indexer",
            "base_url",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "priority": 0}),
            "invalid_indexer",
            "priority",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "priority": 51}),
            "invalid_indexer",
            "priority",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "categories": [-1]}),
            "invalid_indexer",
            "categories",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "multi_languages": ["Klingon"]}),
            "invalid_indexer",
            "multi_languages",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "minimum_seeders": -1}),
            "invalid_indexer",
            "minimum_seeders",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "api_path": "/api?x"}),
            "invalid_indexer",
            "api_path",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "query_limit": 0}),
            "invalid_indexer",
            "query_limit",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "grab_limit": 1_000_001}),
            "invalid_indexer",
            "grab_limit",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "limit_period": "week"}),
            "invalid_indexer",
            "limit_period",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "search_pages": 11}),
            "invalid_indexer",
            "search_pages",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "cache_minutes": 1441}),
            "invalid_indexer",
            "cache_minutes",
        ),
        (
            json!({"name": "A", "kind": "newznab", "base_url": "https://x", "download_client_id": "nope"}),
            "invalid_indexer",
            "download_client_id",
        ),
    ];
    for (body, want_code, field) in cases {
        let (status, answer) = post(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(code(&answer), want_code, "{body}");
        assert_eq!(answer["error"]["details"]["field"], field, "{body}");
    }
    let (status, answer) =
        post(json!({"name": "A", "kind": "newznab", "base_url": "https://x", "bogus": 1})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&answer), "invalid_json");
}

/// An outside client keeps its own path mappings: they are saved and shown
/// with the client, a client on the same host has its own (none here), a bad
/// mapping is refused with its field, and a replace sets the whole list.
#[tokio::test]
async fn a_client_keeps_its_own_path_mappings() {
    let (app, _db) = app().await;
    let uri = "/api/v1/admin/download-clients";
    let mut body = sab("Mapped", 8080);
    body["path_mappings"] = json!([
        {"remote_path": " /downloads/ ", "local_path": "/mnt/dl"},
        {"remote_path": "/downloads/tv", "local_path": "/mnt/tv"},
    ]);
    let (status, made) = call(&app, Method::POST, uri, Some(body.clone()), ADMIN).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let want = json!([
        {"remote_path": "/downloads/", "local_path": "/mnt/dl"},
        {"remote_path": "/downloads/tv", "local_path": "/mnt/tv"},
    ]);
    assert_eq!(made["path_mappings"], want, "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    let item = format!("{uri}/{id}");
    let (_, read) = call(&app, Method::GET, &item, None, ADMIN).await;
    assert_eq!(read["path_mappings"], want, "{read}");

    let (status, plain) = call(&app, Method::POST, uri, Some(sab("Plain", 8080)), ADMIN).await;
    assert_eq!(status, StatusCode::CREATED, "{plain}");
    assert_eq!(plain["path_mappings"], json!([]), "same host, its own list");

    let hole = tempfile::tempdir().unwrap();
    let folder = hole.path().to_str().unwrap();
    let (status, blackhole) = call(
        &app,
        Method::POST,
        uri,
        Some(json!({"name": "Hole", "kind": "usenet_blackhole",
                    "watch_folder": folder, "completed_folder": folder})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{blackhole}");
    assert!(
        blackhole.get("path_mappings").is_none(),
        "a blackhole has none: {blackhole}"
    );

    for (mappings, field) in [
        (
            json!([{"remote_path": "", "local_path": "/b"}]),
            "path_mappings.0.remote_path",
        ),
        (
            json!([{"remote_path": "/a", "local_path": "relative/b"}]),
            "path_mappings.0.local_path",
        ),
        (
            json!([
                {"remote_path": "/a", "local_path": "/b"},
                {"remote_path": "/a/", "local_path": "/c"},
            ]),
            "path_mappings.1.remote_path",
        ),
    ] {
        let mut bad = sab("Bad", 8080);
        bad["path_mappings"] = mappings.clone();
        let (status, answer) = call(&app, Method::POST, uri, Some(bad), ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{mappings}");
        assert_eq!(code(&answer), "invalid_path_mapping", "{answer}");
        assert_eq!(answer["error"]["details"]["field"], field, "{answer}");
    }

    body["path_mappings"] = json!([]);
    let (status, changed) = call(&app, Method::PUT, &item, Some(body), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(
        changed["path_mappings"],
        json!([]),
        "a replace sets the list"
    );
}

/// The test of an outside client maps the folders it reports through the
/// mappings in the body, saved or not.
#[tokio::test]
async fn a_client_test_maps_the_output_folders_through_the_sent_mappings() {
    let fake = FakeHttp::start(|seen: &Seen| match seen.q("mode") {
        "version" => ok(r#"{"version": "4.3.0"}"#),
        _ => ok(
            r#"{"config": {"misc": {"complete_dir": "/downloads/complete"},
                     "categories": [{"name": "kownip", "dir": "movies"}]}}"#,
        ),
    })
    .await;
    let (app, _db) = app().await;
    let local = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(local.path().join("complete/movies")).unwrap();
    let mut body = sab("SAB", fake.port);
    body["path_mappings"] =
        json!([{"remote_path": "/downloads", "local_path": local.path().to_str().unwrap()}]);
    let (status, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(body),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true, "{result}");
    let dirs = result["output_dirs"].as_array().unwrap();
    assert_eq!(dirs.len(), 1, "{result}");
    assert_eq!(dirs[0]["remote"], "/downloads/complete/movies", "{result}");
    assert_eq!(
        dirs[0]["local"],
        format!("{}/complete/movies", local.path().to_str().unwrap()),
        "{result}"
    );
    assert_eq!(dirs[0]["readable"], true, "{result}");

    let (_, unmapped) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    assert_eq!(
        unmapped["output_dirs"][0]["local"], "/downloads/complete/movies",
        "{unmapped}"
    );
}

#[tokio::test]
async fn a_release_search_shows_every_release_with_its_verdict() {
    let fake = FakeHttp::start(|seen: &Seen| match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok(r#"<rss><channel>
            <item><title>The.Movie.2021.1080p.WEB-DL.H.264-GRP</title><guid>g1</guid>
              <link>https://feed.example/get/1</link>
              <enclosure url="https://feed.example/get/1" length="4294967296"/></item>
            <item><title>The.Movie.2021.CAM-GRP</title><guid>g2</guid>
              <link>https://feed.example/get/2</link></item>
            </channel></rss>"#),
    })
    .await;
    let (app, db) = app().await;
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    moss_acquisition::quality::Store::new(db.db().clone())
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    call(
        &app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(indexer("Feed", &fake.url())),
        ADMIN,
    )
    .await;

    let uri = "/api/v1/admin/release-searches";
    let (status, body) = call(
        &app,
        Method::POST,
        uri,
        Some(
            json!({"kind": "movie", "title": "The Movie", "year": 2021, "imdb_id": "tt0133093",
                    "runtime_minutes": 100, "profile_id": "p1"}),
        ),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["indexers_asked"], 1);
    assert_eq!(body["indexer_errors"], json!([]));
    let releases = body["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 2);
    assert_eq!(
        releases[0]["title"],
        "The.Movie.2021.1080p.WEB-DL.H.264-GRP"
    );
    assert_eq!(releases[0]["accepted"], true);
    assert_eq!(releases[0]["rank"], 1);
    assert_eq!(releases[0]["quality"], "webdl-1080p");
    assert_eq!(releases[0]["protocol"], "usenet");
    assert_eq!(releases[0]["download_url"], "https://feed.example/get/1");
    assert_eq!(releases[0]["rejections"], json!([]));
    assert_eq!(releases[1]["accepted"], false);
    assert_eq!(releases[1]["rank"], Value::Null);
    assert_eq!(releases[1]["rejections"][0]["code"], "quality_not_allowed");

    let (status, body) = call(
        &app,
        Method::POST,
        uri,
        Some(json!({"kind": "movie", "title": "X", "profile_id": "nope"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["details"]["resource"], "profile");

    for (body, want_code, field) in [
        (
            json!({"kind": "film", "title": "X", "profile_id": "p1"}),
            "invalid_kind",
            "kind",
        ),
        (
            json!({"title": "X", "profile_id": "p1"}),
            "invalid_kind",
            "kind",
        ),
        (
            json!({"kind": "movie", "title": "X"}),
            "invalid_query",
            "profile_id",
        ),
        (
            json!({"kind": "movie", "profile_id": "p1"}),
            "invalid_query",
            "title",
        ),
        (
            json!({"kind": "text", "profile_id": "p1"}),
            "invalid_query",
            "title",
        ),
        (
            json!({"kind": "movie", "title": "X", "imdb_id": "nm123", "profile_id": "p1"}),
            "invalid_query",
            "imdb_id",
        ),
        (
            json!({"kind": "episode", "title": "X", "episode": 2, "profile_id": "p1"}),
            "invalid_query",
            "season",
        ),
        (
            json!({"kind": "movie", "title": "X", "runtime_minutes": 0, "profile_id": "p1"}),
            "invalid_query",
            "runtime_minutes",
        ),
    ] {
        let (status, answer) = call(&app, Method::POST, uri, Some(body.clone()), ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(code(&answer), want_code, "{body}");
        assert_eq!(answer["error"]["details"]["field"], field, "{body}");
    }
}

#[tokio::test]
async fn grabs_are_sent_listed_and_refused() {
    let fake = FakeHttp::start(|seen: &Seen| match seen.path.as_str() {
        "/get/1" => ok(r#"<?xml version="1.0"?><nzb></nzb>"#),
        "/get/broken" => ok("<html>nope</html>"),
        _ => match seen.q("mode") {
            "addfile" => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_9"]}"#),
            _ => ok("{}"),
        },
    })
    .await;
    let (app, _db) = app().await;
    let uri = "/api/v1/admin/grabs";
    // The indexer that listed the releases: its base URL is the fake, so its
    // links may reach it on loopback (`indexer::outbound`).
    let (status, made) = call(
        &app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(indexer("Fake", &fake.url())),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let indexer_id = made["id"].as_str().unwrap().to_string();
    let release = |path: &str| {
        json!({"indexer_id": indexer_id, "title": "The.Movie.2021.1080p.WEB-DL-GRP", "guid": format!("g1{path}"),
               "protocol": "usenet", "download_url": format!("{}{path}", fake.url()),
               "size": 4294967296u64, "quality": "webdl-1080p"})
    };

    // No client yet.
    let (status, body) = call(&app, Method::POST, uri, Some(release("/get/1")), ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "no_download_client");
    assert_eq!(body["error"]["details"]["protocol"], "usenet");

    call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    let (status, grab) = call(&app, Method::POST, uri, Some(release("/get/1")), ADMIN).await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    assert_eq!(grab["client_name"], "SAB");
    assert_eq!(grab["client_item_id"], "SABnzbd_nzo_9");
    assert_eq!(grab["state"], "grabbed");
    assert_eq!(grab["protocol"], "usenet");
    assert_eq!(grab["size"], 4294967296u64);
    assert_eq!(grab["quality"], "webdl-1080p");
    assert_eq!(
        grab["quality_name"], "WEBDL-1080p",
        "the name beside the key"
    );
    assert_eq!(grab["info_url"], Value::Null, "the release gave no page");

    let (status, list) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"][0]["id"], grab["id"]);
    assert_eq!(list["items"][0]["info_url"], Value::Null);

    // The release's page on its indexer is kept with the grab; a link that
    // is not http or https is dropped, and the grab is still made.
    for (guid, info_url, kept) in [
        (
            "g-page",
            "https://indexer.example/details/1#comments",
            json!("https://indexer.example/details/1#comments"),
        ),
        ("g-script", "javascript:alert(document.cookie)", Value::Null),
    ] {
        let mut with_page = release("/get/1");
        with_page["guid"] = json!(guid);
        with_page["info_url"] = json!(info_url);
        let (status, grab) = call(&app, Method::POST, uri, Some(with_page), ADMIN).await;
        assert_eq!(status, StatusCode::CREATED, "{grab}");
        assert_eq!(grab["info_url"], kept, "{info_url}");
        let (status, got) = call(
            &app,
            Method::GET,
            &format!("{uri}/{}", grab["id"].as_str().unwrap()),
            None,
            ADMIN,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{got}");
        assert_eq!(got["info_url"], kept, "{info_url}");
    }
    assert_eq!(grab["custom_formats"], json!([]));
    assert_eq!(grab["languages"], json!([]));

    // The formats and languages a release was grabbed with are kept.
    let mut with_formats = release("/get/1");
    with_formats["guid"] = json!("g-formats");
    with_formats["custom_formats"] =
        json!([{"name": "x265", "score": -10}, {"name": "Remux", "score": 50}]);
    with_formats["languages"] = json!(["english", "French", "English"]);
    let (status, grab) = call(&app, Method::POST, uri, Some(with_formats), ADMIN).await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    let formats = json!([{"name": "x265", "score": -10}, {"name": "Remux", "score": 50}]);
    assert_eq!(grab["custom_formats"], formats);
    assert_eq!(grab["languages"], json!(["English", "French"]));
    let (_, list) = call(&app, Method::GET, uri, None, ADMIN).await;
    let listed = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == grab["id"])
        .unwrap();
    assert_eq!(listed["custom_formats"], formats);
    assert_eq!(listed["languages"], json!(["English", "French"]));

    let (status, body) = call(&app, Method::POST, uri, Some(release("/get/broken")), ADMIN).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(code(&body), "indexer_error");

    for (body, field) in [
        (
            json!({"protocol": "usenet", "download_url": "https://x"}),
            "title",
        ),
        (
            json!({"title": "X", "protocol": "ftp", "download_url": "https://x"}),
            "protocol",
        ),
        (json!({"title": "X", "protocol": "usenet"}), "download_url"),
        (
            json!({"title": "X", "protocol": "usenet", "download_url": "ftp://x"}),
            "download_url",
        ),
        (
            json!({"title": "X", "protocol": "usenet", "magnet_url": "magnet:?xt=1"}),
            "magnet_url",
        ),
        (
            json!({"title": "X", "protocol": "usenet", "download_url": "https://x",
                   "languages": ["Klingon"]}),
            "languages",
        ),
        (
            json!({"title": "X", "protocol": "usenet", "download_url": "https://x",
                   "languages": vec!["English"; 21]}),
            "languages",
        ),
        (
            json!({"title": "X", "protocol": "usenet", "download_url": "https://x",
                   "custom_formats": [{"name": "", "score": 1}]}),
            "custom_formats",
        ),
        (
            json!({"title": "X", "protocol": "usenet", "download_url": "https://x",
                   "custom_formats": vec![json!({"name": "F", "score": 1}); 51]}),
            "custom_formats",
        ),
    ] {
        let (status, answer) = call(&app, Method::POST, uri, Some(body.clone()), ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(code(&answer), "invalid_grab", "{body}");
        assert_eq!(answer["error"]["details"]["field"], field, "{body}");
    }
}

/// A fake SABnzbd that takes grabs and lists them as downloading until
/// they are deleted; it records every `mode=queue&name=delete`.
fn queue_sab() -> impl Fn(&Seen) -> kownip_mocks::http::Reply + Send + Sync + 'static {
    let deleted = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    move |seen: &Seen| {
        if seen.path.starts_with("/get/") {
            return ok(r#"<?xml version="1.0"?><nzb></nzb>"#);
        }
        match (seen.q("mode"), seen.q("name")) {
            ("addfile", _) => {
                let n = seen.body_text().matches("Release").count();
                ok(format!(
                    r#"{{"status": true, "nzo_ids": ["nzo_{}"]}}"#,
                    n.max(1)
                ))
            }
            ("queue", "delete") | ("history", "delete") => {
                deleted.lock().unwrap().push(seen.q("value").to_string());
                ok(r#"{"status": true}"#)
            }
            ("queue", _) => {
                let gone = deleted.lock().unwrap().clone();
                let slots: Vec<String> = ["nzo_1"]
                    .iter()
                    .filter(|id| !gone.iter().any(|g| g == *id))
                    .map(|id| {
                        format!(
                            r#"{{"nzo_id": "{id}", "filename": "Release", "cat": "kownip", "status": "Downloading",
                               "mb": "2048", "mbleft": "1024", "timeleft": "0:01:00"}}"#
                        )
                    })
                    .collect();
                ok(format!(
                    r#"{{"queue": {{"paused": false, "slots": [{}]}}}}"#,
                    slots.join(",")
                ))
            }
            ("history", _) => ok(r#"{"history": {"slots": []}}"#),
            _ => ok("{}"),
        }
    }
}

#[tokio::test]
async fn the_queue_shows_live_progress_and_a_download_can_be_removed() {
    let fake = FakeHttp::start(queue_sab()).await;
    let (app, db) = app().await;
    let (_, client) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url()),
                         "info_url": "https://indexer.example/details/g1"});
    let (status, grab) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        Some(release),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    assert_eq!(grab["client_item_id"], "nzo_1");

    let (status, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    let entry = &queue["items"][0];
    assert_eq!(entry["id"], grab["id"]);
    assert_eq!(entry["client_error"], Value::Null);
    assert_eq!(entry["live"]["status"], "downloading");
    assert_eq!(entry["info_url"], "https://indexer.example/details/g1");
    assert_eq!(entry["live"]["total_bytes"], 2048u64 * 1024 * 1024);
    assert_eq!(entry["live"]["remaining_bytes"], 1024u64 * 1024 * 1024);
    assert_eq!(entry["live"]["eta_seconds"], 60);
    assert_eq!(entry["can_pause"], true);

    // A grab whose import failed stays in the queue, with its message.
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    grabs
        .put_state(
            grab["id"].as_str().unwrap(),
            "import_failed",
            Some("import: no video file"),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let (_, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(queue["items"][0]["state"], "import_failed", "{queue}");
    assert_eq!(queue["items"][0]["message"], "import: no video file");
    grabs
        .put_state(
            grab["id"].as_str().unwrap(),
            "downloading",
            None,
            Timestamp::now(),
        )
        .await
        .unwrap();

    // Remove it and block the release.
    let uri = format!(
        "/api/v1/admin/grabs/{}?blocklist=search",
        grab["id"].as_str().unwrap()
    );
    let (status, body) = call(&app, Method::DELETE, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(fake
        .seen()
        .iter()
        .any(|s| s.q("name") == "delete" && s.q("value") == "nzo_1" && s.q("del_files") == "1"));
    let (_, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(queue["items"], json!([]));
    let (_, blocked) = call(&app, Method::GET, "/api/v1/admin/blocklist", None, ADMIN).await;
    assert_eq!(blocked["items"][0]["release_title"], "Release");
    assert_eq!(blocked["items"][0]["reason"], "removed by an administrator");
    assert_eq!(
        blocked["items"][0]["info_url"], "https://indexer.example/details/g1",
        "the entry keeps the grab's page"
    );
    let (_, history) = call(
        &app,
        Method::GET,
        "/api/v1/admin/grabs?state=removed",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(history["items"][0]["state"], "removed");

    // A download that is over cannot be removed again.
    let (status, body) = call(&app, Method::DELETE, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(code(&body), "grab_closed");
    let (status, _) = call(
        &app,
        Method::DELETE,
        "/api/v1/admin/grabs/nope",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A client that cannot be reached shows on its grabs.
    let store = Store::new(db.db().clone());
    // Moved to a closed port; a move sends the secret again.
    let stored = store
        .get_client(client["id"].as_str().unwrap())
        .await
        .unwrap();
    let mut settings = stored.settings;
    settings.port = closed_port().await;
    store
        .update_client(
            client["id"].as_str().unwrap(),
            &settings,
            Some(&stored.secret),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    let mut open = grabs
        .get(grab["id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    open.id = "g-open".into();
    open.state = "downloading".into();
    grabs.insert(&open).await.unwrap();
    let (_, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(queue["items"][0]["live"], Value::Null);
    assert!(queue["items"][0]["client_error"].is_string(), "{queue}");
}

#[tokio::test]
async fn a_release_already_being_downloaded_is_refused() {
    let queue = queue_sab();
    let fake = FakeHttp::start(move |seen: &Seen| queue(seen)).await;
    let (app, db) = app().await;
    call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url())});
    let post = || {
        call(
            &app,
            Method::POST,
            "/api/v1/admin/grabs",
            Some(release.clone()),
            ADMIN,
        )
    };
    let (status, first) = post().await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (status, body) = post().await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "grab_exists");
    assert_eq!(body["error"]["details"]["grab_id"], first["id"]);

    // Once the first is over, the release can be grabbed again.
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    grabs
        .put_state(
            first["id"].as_str().unwrap(),
            "imported",
            None,
            Timestamp::now(),
        )
        .await
        .unwrap();
    let (status, body) = post().await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[tokio::test]
async fn a_download_pauses_and_resumes() {
    let queue = queue_sab();
    let fake = FakeHttp::start(move |seen: &Seen| match (seen.q("mode"), seen.q("name")) {
        ("queue", "pause") | ("queue", "resume") => ok(r#"{"status": true}"#),
        _ => queue(seen),
    })
    .await;
    let (app, db) = app().await;
    let (_, client) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url())});
    let (status, grab) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        Some(release),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    let id = grab["id"].as_str().unwrap().to_string();

    for verb in ["pause", "resume"] {
        let uri = format!("/api/v1/admin/grabs/{id}/{verb}");
        let (status, body) = call(&app, Method::POST, &uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{verb}: {body}");
        assert!(
            fake.seen()
                .iter()
                .any(|s| s.q("name") == verb && s.q("value") == "nzo_1"),
            "{verb}"
        );
        let (status, _) = call(&app, Method::POST, &uri, None, Some(false)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{verb} needs an administrator"
        );
    }
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/nope/pause",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // A blackhole cannot pause, and neither can a grab whose client was
    // deleted (its client id is gone).
    let watch = tempfile::tempdir().unwrap();
    let done = tempfile::tempdir().unwrap();
    let (_, hole) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(json!({"name": "Hole", "kind": "torrent_blackhole",
                    "watch_folder": watch.path().to_str().unwrap(),
                    "completed_folder": done.path().to_str().unwrap()})),
        ADMIN,
    )
    .await;
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    let record = grabs.get(&id).await.unwrap().unwrap();
    for (grab_id, client_id) in [
        ("g-hole", Some(hole["id"].as_str().unwrap().to_string())),
        ("g-none", None),
    ] {
        let mut other = record.clone();
        other.id = grab_id.into();
        other.client_id = client_id;
        grabs.insert(&other).await.unwrap();
        let uri = format!("/api/v1/admin/grabs/{grab_id}/pause");
        let (status, body) = call(&app, Method::POST, &uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::CONFLICT, "{grab_id}: {body}");
        assert_eq!(code(&body), "pause_unsupported", "{grab_id}");
    }
    let (_, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    for entry in queue["items"].as_array().unwrap() {
        let expect = entry["id"] == id.as_str();
        assert_eq!(entry["can_pause"], expect, "{entry}");
    }

    // A client that cannot be reached is a client error.
    let store = Store::new(db.db().clone());
    let client_id = client["id"].as_str().unwrap();
    // Moved to a closed port; a move sends the secret again.
    let stored = store.get_client(client_id).await.unwrap();
    let mut settings = stored.settings;
    settings.port = closed_port().await;
    store
        .update_client(client_id, &settings, Some(&stored.secret), Timestamp::now())
        .await
        .unwrap();
    let uri = format!("/api/v1/admin/grabs/{id}/resume");
    let (status, body) = call(&app, Method::POST, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(code(&body), "download_client_error");
    assert_eq!(body["error"]["details"]["reason"], "connect", "{body}");

    // A download that is over is closed.
    grabs
        .put_state(&id, "removed", None, Timestamp::now())
        .await
        .unwrap();
    let uri = format!("/api/v1/admin/grabs/{id}/pause");
    let (status, body) = call(&app, Method::POST, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "grab_closed");
    assert_eq!(body["error"]["details"]["state"], "removed");
}

#[tokio::test]
async fn a_failed_import_can_be_retried_or_removed() {
    let (app, db) = app().await;
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    for (id, state) in [("g-failed", "import_failed"), ("g-done", "imported")] {
        let now = Timestamp::now();
        grabs
            .insert(&moss_acquisition::grab::GrabRecord {
                title_check: None,
                custom_formats: Vec::new(),
                languages: Vec::new(),
                id: id.into(),
                client_id: None,
                client_name: "SAB".into(),
                client_item_id: format!("nzo_{id}"),
                protocol: moss_release::Protocol::Usenet,
                indexer_id: None,
                release_title: format!("Release.{id}"),
                guid: format!("guid-{id}"),
                info_hash: None,
                info_url: None,
                size: None,
                quality: None,
                target: None,
                state: state.to_string(),
                message: Some("import: no video file".into()),
                created_at: now,
                updated_at: now,
                request_id: None,
                category: None,
            })
            .await
            .unwrap();
    }
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/g-done/import",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "grab_closed");
    assert_eq!(body["error"]["details"]["state"], "imported");
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/nope/import",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/g-failed/import",
        None,
        Some(false),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/g-failed/import",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["state"], "completed");
    assert_eq!(body["message"], Value::Null);
    let stored = grabs.get("g-failed").await.unwrap().unwrap();
    assert_eq!(stored.state, "completed");

    // One whose files name another film is imported only when told so.
    use moss_acquisition::grab::TitleCheck;
    grabs
        .put_state("g-failed", "import_failed", Some("x"), Timestamp::now())
        .await
        .unwrap();
    grabs
        .set_title_check("g-failed", Some(TitleCheck::OtherTitle))
        .await
        .unwrap();
    let (_, body) = call(
        &app,
        Method::GET,
        "/api/v1/admin/grabs/g-failed",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(body["other_title"], true, "{body}");
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs/g-failed/import?anyway=true",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["other_title"], false, "{body}");
    let stored = grabs.get("g-failed").await.unwrap().unwrap();
    assert_eq!(stored.title_check, Some(TitleCheck::Trusted));

    // A grab whose import failed can be removed.
    grabs
        .put_state("g-failed", "import_failed", Some("x"), Timestamp::now())
        .await
        .unwrap();
    let (status, body) = call(
        &app,
        Method::DELETE,
        "/api/v1/admin/grabs/g-failed",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let stored = grabs.get("g-failed").await.unwrap().unwrap();
    assert_eq!(stored.state, "removed");
}

/// Records the `removed` events the handler sends.
#[derive(Default)]
struct Removals(std::sync::Mutex<Vec<(String, moss_acquisition::poll::Removed)>>);

#[async_trait::async_trait]
impl moss_acquisition::poll::GrabEvents for Removals {
    async fn imported(&self, _grab_id: &str) {}
    async fn failed(&self, _grab_id: &str, _reason: &str, _research: bool, _transient: bool) {}
    async fn removed(&self, grab_id: &str, how: moss_acquisition::poll::Removed) {
        self.0.lock().unwrap().push((grab_id.to_string(), how));
    }
}

#[tokio::test]
async fn deleting_a_grab_tells_the_listeners_whether_it_was_blocked() {
    let db = dbtest::open_test_db().await;
    let events = std::sync::Arc::new(Removals::default());
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.db().clone()),
        moss_acquisition::quality::Store::new(db.db().clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .with_events(events.clone())
    .routes(&mut mux);
    let app = mux.router();
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    for id in ["g1", "g2", "g3", "g4"] {
        let now = Timestamp::now();
        grabs
            .insert(&moss_acquisition::grab::GrabRecord {
                title_check: None,
                custom_formats: Vec::new(),
                languages: Vec::new(),
                id: id.into(),
                client_id: None,
                client_name: "SAB".into(),
                client_item_id: format!("nzo_{id}"),
                protocol: moss_release::Protocol::Usenet,
                indexer_id: None,
                release_title: format!("Release.{id}"),
                guid: format!("guid-{id}"),
                info_hash: None,
                info_url: None,
                size: None,
                quality: None,
                target: None,
                state: "downloading".into(),
                message: None,
                created_at: now,
                updated_at: now,
                request_id: None,
                category: None,
            })
            .await
            .unwrap();
    }
    for uri in [
        "/api/v1/admin/grabs/g1?blocklist=search",
        "/api/v1/admin/grabs/g2",
        "/api/v1/admin/grabs/g3?blocklist=only",
    ] {
        let (status, body) = call(&app, Method::DELETE, uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    use moss_acquisition::poll::Removed;
    assert_eq!(
        *events.0.lock().unwrap(),
        [
            ("g1".to_string(), Removed::BlockAndSearch),
            ("g2".to_string(), Removed::Cancel),
            ("g3".to_string(), Removed::BlockOnly),
        ]
    );
    // A value the route does not know is refused, and the grab stays open.
    for uri in [
        "/api/v1/admin/grabs/g4?blocklist=true",
        "/api/v1/admin/grabs/g4?removal=keep",
    ] {
        let (status, body) = call(&app, Method::DELETE, uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code(&body), "invalid_removal");
    }
    assert_eq!(grabs.get("g4").await.unwrap().unwrap().state, "downloading");
}

#[tokio::test]
async fn an_ignored_download_is_removed_from_moss_but_stays_in_its_client() {
    let fake = FakeHttp::start(queue_sab()).await;
    let (app, db) = app().await;
    let (status, client) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{client}");
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url())});
    let (status, grab) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        Some(release),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    let id = grab["id"].as_str().unwrap();
    let uri = format!("/api/v1/admin/grabs/{id}?removal=ignore");
    let (status, body) = call(&app, Method::DELETE, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(
        !fake.seen().iter().any(|s| s.q("name") == "delete"),
        "the client is not asked"
    );
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    assert_eq!(grabs.get(id).await.unwrap().unwrap().state, "removed");
}

/// A remove that the client cannot do now stays owed to it, and the answer
/// says so.
#[tokio::test]
async fn a_remove_that_the_client_cannot_do_stays_owed() {
    let fake = FakeHttp::start(queue_sab()).await;
    let (app, db) = app().await;
    let (_, client) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url())});
    let (status, grab) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        Some(release),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    let store = Store::new(db.db().clone());
    let client_id = client["id"].as_str().unwrap();
    let stored = store.get_client(client_id).await.unwrap();
    let mut settings = stored.settings;
    settings.port = closed_port().await;
    store
        .update_client(client_id, &settings, Some(&stored.secret), Timestamp::now())
        .await
        .unwrap();
    let id = grab["id"].as_str().unwrap();
    let uri = format!("/api/v1/admin/grabs/{id}");
    let (status, body) = call(&app, Method::DELETE, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(code(&body), "download_client_error");
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    assert_eq!(grabs.get(id).await.unwrap().unwrap().state, "removed");
    let owed = grabs.removals_owed().await.unwrap();
    assert_eq!(owed.len(), 1);
    assert_eq!(owed[0].id, id);
}

#[tokio::test]
async fn client_on_import_failure() {
    let (app, _db) = app().await;
    let post = |body: Value| {
        let app = app.clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/admin/download-clients",
                Some(body),
                ADMIN,
            )
            .await
        }
    };
    let qb = json!({"name": "Q", "kind": "qbittorrent", "host": "127.0.0.1"});
    let (status, created) = post(qb.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["on_import_failure"], "wait");
    assert_eq!(created["redownload_failed"], true);

    let mut body = qb.clone();
    body["name"] = json!("Q2");
    body["on_import_failure"] = json!("research");
    let (status, created) = post(body).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["on_import_failure"], "research");

    let mut body = qb;
    body["name"] = json!("Q3");
    body["on_import_failure"] = json!("bogus");
    let (status, answer) = post(body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(code(&answer), "invalid_download_client");
    assert_eq!(answer["error"]["details"]["field"], "on_import_failure");
    assert_eq!(
        answer["error"]["details"]["allowed"],
        json!(["wait", "research"])
    );

    let mut body = json!({"name": "Q4", "kind": "qbittorrent", "host": "127.0.0.1"});
    body["redownload_failed"] = json!(false);
    let (status, created) = post(body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["redownload_failed"], false);
    body["name"] = json!("Q5");
    body["redownload_failed"] = json!("yes");
    let (status, answer) = post(body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}

#[tokio::test]
async fn the_grab_history_pages_and_filters() {
    let (app, db) = app().await;
    let grabs = moss_acquisition::grab::GrabStore::new(db.db().clone());
    let states = ["imported", "failed", "downloading", "imported", "lost"];
    for (n, state) in states.iter().enumerate() {
        let at = Timestamp(1_700_000_000_000 + n as i64 * 1000);
        grabs
            .insert(&moss_acquisition::grab::GrabRecord {
                title_check: None,
                custom_formats: Vec::new(),
                languages: Vec::new(),
                id: format!("g{n}"),
                client_id: None,
                client_name: "SAB".into(),
                client_item_id: format!("nzo_{n}"),
                protocol: moss_release::Protocol::Usenet,
                indexer_id: None,
                release_title: format!("Release.{n}"),
                guid: format!("guid-{n}"),
                info_hash: None,
                info_url: None,
                size: None,
                quality: None,
                target: None,
                state: state.to_string(),
                message: None,
                created_at: at,
                updated_at: at,
                // g0, g2 and g3 are request r1's.
                request_id: [0, 2, 3].contains(&n).then(|| "r1".to_string()),
                category: None,
            })
            .await
            .unwrap();
    }
    let uri = "/api/v1/admin/grabs?state=imported,failed,lost&limit=2";
    let (status, first) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let ids = |v: &Value| -> Vec<String> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(&first), ["g4", "g3"]);
    let cursor = first["next_cursor"].as_str().unwrap();
    let (_, second) = call(
        &app,
        Method::GET,
        &format!("{uri}&cursor={cursor}"),
        None,
        ADMIN,
    )
    .await;
    assert_eq!(ids(&second), ["g1", "g0"]);
    assert_eq!(second["next_cursor"], Value::Null);

    let (_, all) = call(&app, Method::GET, "/api/v1/admin/grabs", None, ADMIN).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 5);
    assert_eq!(all["items"][0]["request_id"], Value::Null);
    assert_eq!(all["items"][1]["request_id"], "r1");

    // One request's grabs: every state without `state`, else those states.
    let (status, of_request) = call(
        &app,
        Method::GET,
        "/api/v1/admin/grabs?request=r1",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{of_request}");
    assert_eq!(ids(&of_request), ["g3", "g2", "g0"]);
    let (_, imported) = call(
        &app,
        Method::GET,
        "/api/v1/admin/grabs?request=r1&state=imported",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(ids(&imported), ["g3", "g0"]);
    let (_, none) = call(
        &app,
        Method::GET,
        "/api/v1/admin/grabs?request=other",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(ids(&none), Vec::<String>::new());

    // One grab by its id, in any state.
    let (status, one) = call(&app, Method::GET, "/api/v1/admin/grabs/g0", None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["id"], "g0");
    assert_eq!(one["state"], "imported");
    assert_eq!(one["request_id"], "r1");
    let (status, _) = call(&app, Method::GET, "/api/v1/admin/grabs/nope", None, ADMIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (query, want) in [
        ("state=done", "invalid_state"),
        ("limit=0", "invalid_limit"),
        ("limit=501", "invalid_limit"),
        ("cursor=not-a-cursor", "invalid_cursor"),
    ] {
        let (status, body) = call(
            &app,
            Method::GET,
            &format!("/api/v1/admin/grabs?{query}"),
            None,
            ADMIN,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(code(&body), want, "{query}");
    }
}

#[tokio::test]
async fn a_library_default_profile_is_kept() {
    let (app, db) = app().await;
    db.db()
        .query(
            "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("lib1")
        .bind("Films")
        .bind("movies")
        .bind("/films")
        .bind(0i64)
        .execute(db.db())
        .await
        .unwrap();
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    moss_acquisition::quality::Store::new(db.db().clone())
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    let uri = "/api/v1/admin/libraries/lib1/quality-profile";
    let (status, body) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["profile_id"], Value::Null);

    let (status, body) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"profile_id": "p1"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(body["profile_id"], "p1");
    let (status, all) = call(
        &app,
        Method::GET,
        "/api/v1/admin/library-profiles",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        all["items"],
        json!([{"library_id": "lib1", "profile_id": "p1"}])
    );

    let (status, _) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"profile_id": "nope"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        Method::PUT,
        "/api/v1/admin/libraries/nope/quality-profile",
        Some(json!({"profile_id": "p1"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for method in [Method::GET, Method::DELETE] {
        let uri = "/api/v1/admin/libraries/nope/quality-profile";
        let (status, body) = call(&app, method, uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, body) = call(&app, Method::PUT, uri, Some(json!({})), ADMIN).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, _) = call(&app, Method::DELETE, uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(body["profile_id"], Value::Null);
}

#[tokio::test]
async fn a_usenet_provider_change_resets_suspect_and_inconclusive_files() {
    let (app, db) = app().await;
    let usenet = |host: &str| {
        json!({"name": "U", "kind": "usenet", "mode": "on_demand",
               "accounts": [{"name": "News", "host": host, "port": 563,
                             "use_tls": true, "username": "u", "password": "p"}]})
    };
    let (status, created) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(usenet("news.example")),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let uri = format!(
        "/api/v1/admin/download-clients/{}",
        created["id"].as_str().unwrap()
    );
    // Health rows need live files; foreign keys are not the point here.
    db.db()
        .query("INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('l', 'F', 'movies', '/m', 1)")
        .execute(db.db())
        .await
        .unwrap();
    let far = Timestamp::now().0 + 86_400_000;
    for (id, state) in [("f1", "suspect"), ("f2", "inconclusive"), ("f3", "healthy")] {
        db.db()
            .query(
                "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) \
                 VALUES (?, 'movie', 'm', 'l', ?, 1, 1, 'v1', 1)",
            )
            .bind(id)
            .bind(format!("{id}.kownip-stream"))
            .execute(db.db())
            .await
            .unwrap();
        db.db()
            .query(
                "INSERT INTO usenet_health (file_id, next_check_at, state, misses, updated_at) \
                 VALUES (?, ?, ?, 1, 1)",
            )
            .bind(id)
            .bind(far)
            .bind(state)
            .execute(db.db())
            .await
            .unwrap();
    }
    let rows = |db: &dbtest::TestDb| {
        let db = db.db().clone();
        async move {
            let mut out = Vec::new();
            for r in db
                .query("SELECT file_id, state, next_check_at FROM usenet_health ORDER BY file_id")
                .fetch_all(&db)
                .await
                .unwrap()
            {
                out.push((
                    r.get::<String>("file_id").unwrap(),
                    r.get::<String>("state").unwrap(),
                    r.get::<i64>("next_check_at").unwrap() < far,
                ));
            }
            out
        }
    };

    // Same provider (a name change only): nothing moves.
    let mut body = usenet("news.example");
    body["name"] = json!("U renamed");
    let (status, answer) = call(&app, Method::PUT, &uri, Some(body), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(rows(&db).await.iter().all(|r| !r.2));

    // A new host: suspect and inconclusive are due now and start over.
    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(usenet("other.example")),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rows(&db).await,
        [
            ("f1".to_string(), "unknown".to_string(), true),
            ("f2".to_string(), "unknown".to_string(), true),
            ("f3".to_string(), "healthy".to_string(), false),
        ]
    );
}

#[tokio::test]
async fn indexer_and_client_tags_round_trip() {
    let (app, _db) = app().await;
    for (collection, mut body, code_want) in [
        (
            "/api/v1/admin/indexers",
            indexer("Tagged", "https://indexer.example"),
            "invalid_indexer",
        ),
        (
            "/api/v1/admin/download-clients",
            sab("Tagged", 8080),
            "invalid_download_client",
        ),
    ] {
        // No tags: an empty list.
        let (status, created) =
            call(&app, Method::POST, collection, Some(body.clone()), ADMIN).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["tags"], json!([]), "{collection}");
        let id = created["id"].as_str().unwrap().to_string();
        let uri = format!("{collection}/{id}");

        // Normalized on write, returned on read.
        body["tags"] = json!([" Anime", "4K", "anime"]);
        let (status, changed) = call(&app, Method::PUT, &uri, Some(body.clone()), ADMIN).await;
        assert_eq!(status, StatusCode::OK, "{changed}");
        assert_eq!(changed["tags"], json!(["4k", "anime"]), "{collection}");
        let (_, read) = call(&app, Method::GET, &uri, None, ADMIN).await;
        assert_eq!(read["tags"], json!(["4k", "anime"]), "{collection}");
        let (_, list) = call(&app, Method::GET, collection, None, ADMIN).await;
        assert_eq!(
            list["items"][0]["tags"],
            json!(["4k", "anime"]),
            "{collection}"
        );

        // A bad tag is refused on create and update, and nothing changes.
        for bad in [json!(["a b"]), json!([""]), json!(["x".repeat(41)])] {
            body["tags"] = bad.clone();
            for (method, path) in [
                (Method::POST, collection.to_string()),
                (Method::PUT, uri.clone()),
            ] {
                let (status, refused) =
                    call(&app, method.clone(), &path, Some(body.clone()), ADMIN).await;
                assert_eq!(
                    status,
                    StatusCode::BAD_REQUEST,
                    "{method} {path} {bad}: {refused}"
                );
                assert_eq!(code(&refused), code_want);
                assert_eq!(refused["error"]["details"]["field"], "tags");
            }
        }
        let (_, read) = call(&app, Method::GET, &uri, None, ADMIN).await;
        assert_eq!(read["tags"], json!(["4k", "anime"]), "{collection}");
    }
}

/// A built-in engine client body for the test endpoint; `kind` is `usenet`
/// (one account on the loopback server at `port`) or `torrent`.
fn builtin(kind: &str, port: u16, category: &str, on_demand: bool) -> Value {
    let mode = if on_demand { "on_demand" } else { "download" };
    let mut body = json!({
        "name": "Engine",
        "kind": kind,
        "mode": mode,
        "category": category,
    });
    if kind == "usenet" {
        body["accounts"] = json!([{"name": "Loopback", "host": "127.0.0.1", "port": port}]);
    }
    body
}

/// An app wired with a fresh temporary Usenet runtime folder.
async fn usenet_app() -> (axum::Router, dbtest::TestDb, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(moss_download::engine_usenet::UsenetRuntimes::new(
        folder.path().to_path_buf(),
    ));
    let db = dbtest::open_test_db().await;
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.db().clone()),
        moss_acquisition::quality::Store::new(db.db().clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .with_usenet(usenet)
    .routes(&mut mux);
    (mux.router(), db, folder)
}

#[tokio::test]
async fn a_builtin_usenet_test_creates_the_folder_it_reports() {
    let nntp = moss_download::usenet_testkit::LoopbackServer::start(Vec::new())
        .await
        .unwrap();
    let (app, _db, _folder) = usenet_app().await;
    let (status, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(builtin(
            "usenet",
            nntp.addr().port(),
            "fresh-test-folder",
            false,
        )),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true, "{result}");
    let dirs = result["output_dirs"].as_array().unwrap();
    assert_eq!(dirs.len(), 1, "{result}");
    assert_eq!(dirs[0]["readable"], true, "{result}");
    assert!(
        std::path::Path::new(dirs[0]["local"].as_str().unwrap()).is_dir(),
        "{result}"
    );
}

#[tokio::test]
async fn an_on_demand_builtin_usenet_test_reports_no_folder() {
    let nntp = moss_download::usenet_testkit::LoopbackServer::start(Vec::new())
        .await
        .unwrap();
    let (app, _db, _folder) = usenet_app().await;
    let (status, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(builtin(
            "usenet",
            nntp.addr().port(),
            "on-demand-test",
            true,
        )),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["output_dirs"], json!([]), "{result}");
}

/// Configures the torrent engine (once per process) with no DHT, trackers
/// or persistence, so it starts without a network.
fn torrent_engine() {
    let folder: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    moss_download::engine_torrent::configure(moss_download::engine_torrent::EngineOptions {
        folder: folder.path().to_path_buf(),
        ..Default::default()
    });
}

#[tokio::test]
async fn a_builtin_torrent_test_creates_the_folder_it_reports() {
    torrent_engine();
    let (app, _db) = app().await;
    let (status, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(builtin("torrent", 1, "fresh-torrent-folder", false)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true, "{result}");
    let dirs = result["output_dirs"].as_array().unwrap();
    assert_eq!(dirs.len(), 1, "{result}");
    assert_eq!(dirs[0]["readable"], true, "{result}");
    assert!(
        std::path::Path::new(dirs[0]["local"].as_str().unwrap()).is_dir(),
        "{result}"
    );
}

#[tokio::test]
async fn an_on_demand_builtin_torrent_test_reports_no_folder() {
    torrent_engine();
    let (app, _db) = app().await;
    let (status, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-client-tests",
        Some(builtin("torrent", 1, "on-demand-torrent", true)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["output_dirs"], json!([]), "{result}");
}

#[tokio::test]
async fn saving_or_testing_an_indexer_decides_whether_its_base_is_local() {
    let fake = FakeHttp::start(indexer_responder).await;
    let (app, db) = app().await;
    let store = Store::new(db.db().clone());

    // Saved on a loopback address: a local base.
    let id = fake_indexer(&app, &fake).await;
    assert_eq!(store.get_indexer(&id).await.unwrap().base_local, Some(true));

    // Moved to a name that does not resolve: undecided (treated as public).
    // A move to another host sends the key again.
    let uri = format!("/api/v1/admin/indexers/{id}");
    let moved = indexer("Fake", "https://nowhere.invalid");
    let (status, _) = call(&app, Method::PUT, &uri, Some(moved), ADMIN).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(store.get_indexer(&id).await.unwrap().base_local, None);

    // A test of the saved indexer decides it again and stores it.
    store.set_base_local(&id, Some(false)).await.unwrap();
    let mut back = indexer("Fake", &fake.url());
    let (status, _) = call(&app, Method::PUT, &uri, Some(back.clone()), ADMIN).await;
    assert_eq!(status, StatusCode::OK);
    store.set_base_local(&id, Some(false)).await.unwrap();
    back.as_object_mut().unwrap().remove("api_key");
    back["id"] = json!(id);
    let (_, result) = call(
        &app,
        Method::POST,
        "/api/v1/admin/indexer-tests",
        Some(back),
        ADMIN,
    )
    .await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(store.get_indexer(&id).await.unwrap().base_local, Some(true));
}

#[tokio::test]
async fn indexers_from_an_older_moss_are_decided_once_at_start() {
    let (_app, db) = app().await;
    let store = Store::new(db.db().clone());
    let input: IndexerInput =
        serde_json::from_value(indexer("Old", "http://127.0.0.1:9696")).unwrap();
    let (mut settings, _) = input.check().unwrap();
    store
        .create_indexer("i1", &settings, &Default::default(), None, Timestamp::now())
        .await
        .unwrap();
    settings.name = "Gone".into();
    settings.base_url = "https://nowhere.invalid".into();
    store
        .create_indexer("i2", &settings, &Default::default(), None, Timestamp::now())
        .await
        .unwrap();
    store
        .settle_base_local(&moss_download::indexer::Outbound::new())
        .await
        .unwrap();
    assert_eq!(
        store.get_indexer("i1").await.unwrap().base_local,
        Some(true)
    );
    // Still undecided: tried again at the next start.
    assert_eq!(store.get_indexer("i2").await.unwrap().base_local, None);
}

#[tokio::test]
async fn a_secret_that_does_not_open_shows_as_needing_input() {
    let fake = FakeHttp::start(indexer_responder).await;
    let (app, db) = app().await;
    let id = fake_indexer(&app, &fake).await;
    let uri = format!("/api/v1/admin/indexers/{id}");
    let (_, got) = call(&app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(got["secret_problem"], Value::Null);

    db.db()
        .query("UPDATE indexers SET secret = ? WHERE id = ?")
        .bind("sealed:v1:AAAA")
        .bind(id.as_str())
        .execute(db.db())
        .await
        .unwrap();
    let (status, got) = call(&app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["secret_problem"], "secret_unreadable");
    assert_eq!(got["api_key_set"], false);
    let (status, list) = call(&app, Method::GET, "/api/v1/admin/indexers", None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "the list still reads: {list}");

    // Entering the key again clears it.
    let (_, got) = call(
        &app,
        Method::PUT,
        &uri,
        Some(indexer("Fake", &fake.url())),
        ADMIN,
    )
    .await;
    assert_eq!(got["secret_problem"], Value::Null);
    assert_eq!(got["api_key_set"], true);
}

/// An indexer that answers any key; [`keys_sent`] tells which keys reached it.
async fn key_recorder() -> FakeHttp {
    FakeHttp::start(|seen: &Seen| match seen.q("t") {
        "caps" => ok(CAPS),
        _ => ok("<rss><channel></channel></rss>"),
    })
    .await
}

/// A SABnzbd that answers any key; [`keys_sent`] tells which keys reached it.
async fn sab_recorder() -> FakeHttp {
    FakeHttp::start(|seen: &Seen| match seen.q("mode") {
        "version" => ok(r#"{"version": "4.3.0"}"#),
        "queue" => ok(r#"{"queue": {"slots": []}}"#),
        "history" => ok(r#"{"history": {"slots": []}}"#),
        _ => ok(
            r#"{"config": {"misc": {"complete_dir": "/downloads/complete"},
                     "categories": [{"name": "kownip", "dir": "movies"}]}}"#,
        ),
    })
    .await
}

/// The `apikey` of every request `fake` got, in order.
fn keys_sent(fake: &FakeHttp) -> Vec<String> {
    fake.seen()
        .iter()
        .map(|s| s.q("apikey").to_string())
        .collect()
}

/// An indexer body on `base_url` with `api_key` (`None`: left out) and no
/// result cache, so each search asks it.
fn indexer_at(base_url: &str, api_key: Option<&str>) -> Value {
    let mut body = indexer("Bound", base_url);
    body["cache_minutes"] = json!(0);
    match api_key {
        Some(key) => body["api_key"] = json!(key),
        None => drop(body.as_object_mut().unwrap().remove("api_key")),
    }
    body
}

/// A SABnzbd body on `127.0.0.1:port` with `secret` (`None`: left out).
fn sab_at(port: u16, secret: Option<&str>) -> Value {
    let mut body = sab("Bound", port);
    match secret {
        Some(secret) => body["secret"] = json!(secret),
        None => drop(body.as_object_mut().unwrap().remove("secret")),
    }
    body
}

/// Asserts `answer` is the 400 that asks for the secret `field` again.
fn assert_secret_required(status: StatusCode, answer: &Value, field: &str) {
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(code(answer), "secret_required", "{answer}");
    assert_eq!(answer["error"]["details"]["field"], field, "{answer}");
}

/// The saved key of an indexer goes only to the scheme, host and port it was
/// saved with: a test of the saved indexer at another address needs the key
/// sent again, a path does not count, and a key that is sent goes anywhere.
#[tokio::test]
async fn an_indexer_test_sends_the_saved_key_only_to_its_address() {
    let home = key_recorder().await;
    let elsewhere = key_recorder().await;
    let (app, _db) = app().await;
    let (status, made) = call(
        &app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(indexer_at(&home.url(), Some("k3y"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let test = |base_url: String, api_key: Option<&'static str>| {
        let app = app.clone();
        let mut body = indexer_at(&base_url, api_key);
        body["id"] = made["id"].clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/admin/indexer-tests",
                Some(body),
                ADMIN,
            )
            .await
        }
    };

    let (status, answer) = test(elsewhere.url(), None).await;
    assert!(
        !keys_sent(&elsewhere).contains(&"k3y".to_string()),
        "the key saved for {} went to {}: {answer}",
        home.url(),
        elsewhere.url()
    );
    assert_secret_required(status, &answer, "api_key");

    let (status, answer) = test(format!("{}/feed", home.url()), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["ok"], true, "{answer}");
    // A test asks twice: the caps, then the newest page.
    assert_eq!(keys_sent(&home), ["k3y", "k3y"]);

    let (status, answer) = test(elsewhere.url(), Some("fresh")).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(keys_sent(&elsewhere), ["fresh", "fresh"]);
}

/// A replace that moves an indexer to another scheme, host or port with its
/// key left out is refused and changes nothing: the next search still asks
/// the saved address. On the same address the key is kept; with a key sent,
/// the move is saved and only the new key goes to the new address.
#[tokio::test]
async fn an_indexer_moved_to_another_address_needs_its_key_again() {
    let home = key_recorder().await;
    let elsewhere = key_recorder().await;
    let (app, db) = app().await;
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    moss_acquisition::quality::Store::new(db.db().clone())
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    let search = || async {
        let (status, body) = call(
            &app,
            Method::POST,
            "/api/v1/admin/release-searches",
            Some(json!({"kind": "movie", "title": "The Movie", "year": 2021, "profile_id": "p1"})),
            ADMIN,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    };
    let (status, made) = call(
        &app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(indexer_at(&home.url(), Some("k3y"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let uri = format!("/api/v1/admin/indexers/{}", made["id"].as_str().unwrap());

    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(indexer_at(&elsewhere.url(), None)),
        ADMIN,
    )
    .await;
    search().await;
    assert!(
        !keys_sent(&elsewhere).contains(&"k3y".to_string()),
        "the key saved for {} went to {}: {answer}",
        home.url(),
        elsewhere.url()
    );
    assert_secret_required(status, &answer, "api_key");
    let (_, read) = call(&app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(read["base_url"], home.url(), "{read}");
    assert_eq!(read["api_key_set"], true, "{read}");
    assert!(keys_sent(&home).iter().all(|k| k == "k3y"));

    let feed = format!("{}/feed", home.url());
    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(indexer_at(&feed, None)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["api_key_set"], true, "{answer}");

    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(indexer_at(&elsewhere.url(), Some("fresh"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    search().await;
    let sent = keys_sent(&elsewhere);
    assert!(
        !sent.is_empty() && sent.iter().all(|k| k == "fresh"),
        "{sent:?}"
    );
}

/// The saved secret of a download client goes only to the scheme, host and
/// port it was saved with: a test of the saved client at another address
/// needs the secret sent again, a URL base does not count, and a secret that
/// is sent goes anywhere.
#[tokio::test]
async fn a_client_test_sends_the_saved_secret_only_to_its_address() {
    let home = sab_recorder().await;
    let elsewhere = sab_recorder().await;
    let (app, _db) = app().await;
    let (status, made) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab_at(home.port, Some("sabkey"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let test = |mut body: Value| {
        let app = app.clone();
        body["id"] = made["id"].clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/admin/download-client-tests",
                Some(body),
                ADMIN,
            )
            .await
        }
    };

    let (status, answer) = test(sab_at(elsewhere.port, None)).await;
    assert!(
        !keys_sent(&elsewhere).contains(&"sabkey".to_string()),
        "the secret saved for port {} went to port {}: {answer}",
        home.port,
        elsewhere.port
    );
    assert_secret_required(status, &answer, "secret");

    let mut tls = sab_at(home.port, None);
    tls["use_tls"] = json!(true);
    let (status, answer) = test(tls).await;
    assert_secret_required(status, &answer, "secret");

    let mut based = sab_at(home.port, None);
    based["url_base"] = json!("/sab");
    let (status, answer) = test(based).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["ok"], true, "{answer}");
    let sent = keys_sent(&home);
    assert!(
        !sent.is_empty() && sent.iter().all(|k| k == "sabkey"),
        "{sent:?}"
    );

    let (status, answer) = test(sab_at(elsewhere.port, Some("fresh"))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let sent = keys_sent(&elsewhere);
    assert!(
        !sent.is_empty() && sent.iter().all(|k| k == "fresh"),
        "{sent:?}"
    );
}

/// A replace that moves a download client to another scheme, host or port
/// with its secret left out is refused and changes nothing: the client is
/// still reached at the saved address. On the same address the secret is
/// kept; with a secret sent, the move is saved.
#[tokio::test]
async fn a_client_moved_to_another_address_needs_its_secret_again() {
    let home = sab_recorder().await;
    let elsewhere = sab_recorder().await;
    let (app, _db) = app().await;
    let (status, made) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab_at(home.port, Some("sabkey"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["id"].as_str().unwrap();
    let uri = format!("/api/v1/admin/download-clients/{id}");
    let items = format!("{uri}/items");

    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(sab_at(elsewhere.port, None)),
        ADMIN,
    )
    .await;
    call(&app, Method::GET, &items, None, ADMIN).await;
    assert!(
        !keys_sent(&elsewhere).contains(&"sabkey".to_string()),
        "the secret saved for port {} went to port {}: {answer}",
        home.port,
        elsewhere.port
    );
    assert_secret_required(status, &answer, "secret");
    let (_, read) = call(&app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(read["port"], home.port, "{read}");
    assert_eq!(read["secret_set"], true, "{read}");

    let mut based = sab_at(home.port, None);
    based["url_base"] = json!("/sab");
    let (status, answer) = call(&app, Method::PUT, &uri, Some(based), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["secret_set"], true, "{answer}");

    let (status, answer) = call(
        &app,
        Method::PUT,
        &uri,
        Some(sab_at(elsewhere.port, Some("fresh"))),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    call(&app, Method::GET, &items, None, ADMIN).await;
    let sent = keys_sent(&elsewhere);
    assert!(
        !sent.is_empty() && sent.iter().all(|k| k == "fresh"),
        "{sent:?}"
    );
}

#[tokio::test]
async fn a_grab_shows_its_client_by_the_name_the_client_has_now() {
    let fake = FakeHttp::start(queue_sab()).await;
    let (app, _db) = app().await;
    let (status, client) = call(
        &app,
        Method::POST,
        "/api/v1/admin/download-clients",
        Some(sab("SAB", fake.port)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{client}");
    let indexer_id = fake_indexer(&app, &fake).await;
    let release = json!({"indexer_id": indexer_id, "title": "Release", "guid": "g1",
                         "protocol": "usenet", "download_url": format!("{}/get/1", fake.url())});
    let (status, grab) = call(
        &app,
        Method::POST,
        "/api/v1/admin/grabs",
        Some(release),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{grab}");
    assert_eq!(grab["client_name"], "SAB");
    let grab_uri = format!("/api/v1/admin/grabs/{}", grab["id"].as_str().unwrap());
    let client_uri = format!(
        "/api/v1/admin/download-clients/{}",
        client["id"].as_str().unwrap()
    );

    // Renamed: every route that shows the grab says the new name.
    let (status, body) = call(
        &app,
        Method::PUT,
        &client_uri,
        Some(sab("Renamed", fake.port)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, queue) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(queue["items"][0]["client_name"], "Renamed", "{queue}");
    let (_, page) = call(&app, Method::GET, "/api/v1/admin/grabs", None, ADMIN).await;
    assert_eq!(page["items"][0]["client_name"], "Renamed", "{page}");
    let (_, one) = call(&app, Method::GET, &grab_uri, None, ADMIN).await;
    assert_eq!(one["client_name"], "Renamed", "{one}");

    // Deleted: the grab shows the name it kept.
    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("{client_uri}?dependents=keep"),
        None,
        ADMIN,
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    let (_, one) = call(&app, Method::GET, &grab_uri, None, ADMIN).await;
    assert_eq!(one["client_name"], "SAB", "{one}");
}

/// A download client that indexers or open requests pin is not deleted, and
/// does not change protocol, while they pin it: their grabs would fail.
#[tokio::test]
async fn a_pinned_download_client_is_not_deleted() {
    let (app, db) = app().await;
    let clients = "/api/v1/admin/download-clients";
    let (_, client) = call(&app, Method::POST, clients, Some(sab("SAB", 8080)), ADMIN).await;
    let client_id = client["id"].as_str().unwrap().to_string();
    let client_uri = format!("{clients}/{client_id}");
    let mut pinned = indexer("Pinned", "https://indexer.example");
    pinned["download_client_id"] = json!(client_id);
    let (status, created) = call(
        &app,
        Method::POST,
        "/api/v1/admin/indexers",
        Some(pinned.clone()),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let indexer_uri = format!("/api/v1/admin/indexers/{}", created["id"].as_str().unwrap());
    db.db()
        .query(
            "INSERT INTO requests (id, user_id, metadata_id, kind, library_id, profile_id, state, \
             created_at, updated_at, options) VALUES ('r1', 'u1', 'm1', 'movie', 'l1', 'p1', 'wanted', 1, 1, ?)",
        )
        .bind(json!({ "client_id": client_id }).to_string())
        .execute(db.db())
        .await
        .unwrap();

    let (status, err) = call(&app, Method::DELETE, &client_uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{err}");
    assert_eq!(code(&err), "client_in_use");
    assert_eq!(err["error"]["details"]["indexers"][0]["name"], "Pinned");
    assert_eq!(err["error"]["details"]["requests"], json!(["r1"]));

    // A change of protocol is refused too; a rename is not.
    let torrent = json!({"name": "SAB", "kind": "qbittorrent", "host": "127.0.0.1", "port": 8080, "secret": "x"});
    let (status, err) = call(&app, Method::PUT, &client_uri, Some(torrent), ADMIN).await;
    assert_eq!(status, StatusCode::CONFLICT, "{err}");
    let (status, body) = call(
        &app,
        Method::PUT,
        &client_uri,
        Some(sab("SAB 2", 8080)),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Once nothing pins it, it goes.
    pinned["download_client_id"] = Value::Null;
    let (status, body) = call(&app, Method::PUT, &indexer_uri, Some(pinned), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    db.db()
        .execute("UPDATE requests SET state = 'available'")
        .await
        .unwrap();
    let (status, body) = call(&app, Method::DELETE, &client_uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// The acquisition defaults are stored ids: a profile or library rename does
/// not move them, a default library must be of its kind, and the default
/// profile cannot be cleared.
#[tokio::test]
async fn the_acquisition_defaults_are_stored_by_id() {
    let (app, db) = app().await;
    for (id, name, kind) in [("m1", "Films", "movies"), ("s1", "Shows", "shows")] {
        db.db()
            .query("INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES (?, ?, ?, '/x', 0)")
            .bind(id)
            .bind(name)
            .bind(kind)
            .execute(db.db())
            .await
            .unwrap();
    }
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    let quality = moss_acquisition::quality::Store::new(db.db().clone());
    quality
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    quality
        .create_profile(
            "p2",
            &moss_release::Profile {
                name: "SD".into(),
                ..profile
            },
            Timestamp::now(),
        )
        .await
        .unwrap();

    let uri = "/api/v1/admin/acquisition-defaults";
    let (status, got) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(
        got,
        json!({"profile_id": "p1", "movies_library_id": null, "shows_library_id": null})
    );

    let (status, got) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"profile_id": "p2", "movies_library_id": "m1", "shows_library_id": "s1"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(
        got,
        json!({"profile_id": "p2", "movies_library_id": "m1", "shows_library_id": "s1"})
    );

    // A library of the other kind, or none, is refused; null clears.
    let (status, err) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"movies_library_id": "s1"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
    let (status, _) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"shows_library_id": "nope"})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, err) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"profile_id": null})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{err}");
    let (status, got) = call(
        &app,
        Method::PUT,
        uri,
        Some(json!({"shows_library_id": null})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(
        got,
        json!({"profile_id": "p2", "movies_library_id": "m1", "shows_library_id": null})
    );

    // Renames move nothing.
    db.db()
        .execute("UPDATE libraries SET name = 'AAA' WHERE id = 's1'")
        .await
        .unwrap();
    db.db()
        .execute("UPDATE libraries SET name = 'ZZZ' WHERE id = 'm1'")
        .await
        .unwrap();
    let (_, got) = call(&app, Method::GET, uri, None, ADMIN).await;
    assert_eq!(got["movies_library_id"], "m1");
    assert_eq!(got["profile_id"], "p2");
}

#[tokio::test]
async fn several_blocklist_entries_are_removed_in_one_call() {
    let (app, db) = app().await;
    let blocklist = moss_acquisition::blocklist::Blocklist::new(db.db().clone());
    let mut ids = Vec::new();
    for title in ["One", "Two", "Three"] {
        let entry = blocklist
            .add(
                title,
                None,
                moss_release::Protocol::Usenet,
                None,
                None,
                None,
                "added by hand",
                Timestamp::now(),
            )
            .await
            .unwrap();
        ids.push(entry.id);
    }
    let uri = "/api/v1/admin/blocklist/delete";

    // The listed entries go, an unknown id and a repeat are skipped.
    let (status, body) = call(
        &app,
        Method::POST,
        uri,
        Some(json!({"ids": [ids[0], "nope", ids[2], ids[0]]})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut deleted: Vec<String> = serde_json::from_value(body["deleted"].clone()).unwrap();
    deleted.sort();
    let mut want = vec![ids[0].clone(), ids[2].clone()];
    want.sort();
    assert_eq!(deleted, want);
    let (_, left) = call(&app, Method::GET, "/api/v1/admin/blocklist", None, ADMIN).await;
    let left: Vec<&str> = left["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(left, [ids[1].as_str()]);

    // Only unknown ids: nothing goes, and that is not an error.
    let (status, body) = call(
        &app,
        Method::POST,
        uri,
        Some(json!({"ids": ["nope"]})),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], json!([]));

    // An empty list, a list of blanks, a missing list and one over 500 ids
    // are refused, and nothing goes.
    let too_many: Vec<String> = (0..501).map(|n| format!("id{n}")).collect();
    for body in [
        json!({"ids": []}),
        json!({"ids": ["", "  "]}),
        json!({}),
        json!({"ids": too_many}),
    ] {
        let (status, answer) = call(&app, Method::POST, uri, Some(body.clone()), ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(code(&answer), "invalid_request", "{body}");
        assert_eq!(answer["error"]["details"]["field"], "ids", "{body}");
    }
    assert_eq!(blocklist.list().await.unwrap().len(), 1);

    // Administrators only.
    let (status, _) = call(
        &app,
        Method::POST,
        uri,
        Some(json!({"ids": [ids[1]]})),
        Some(false),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(blocklist.list().await.unwrap().len(), 1);
}

// --- the delay profile and held releases ---------------------------------------

const DELAYS: &str = "/api/v1/admin/delay-profiles";

fn delay_profile() -> Value {
    json!({
        "enable_usenet": true,
        "enable_torrent": true,
        "preferred_protocol": "usenet",
        "usenet_delay": 60,
        "torrent_delay": 90,
        "bypass_if_highest_quality": true,
        "bypass_if_above_score": true,
        "minimum_score": 500,
    })
}

#[tokio::test]
async fn the_delay_profile_is_read_and_replaced() {
    let (app, _db) = app().await;
    let (status, body) = call(&app, Method::GET, DELAYS, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let mut want = json!({
        "id": "default",
        "enable_usenet": true,
        "enable_torrent": true,
        "preferred_protocol": null,
        "usenet_delay": 0,
        "torrent_delay": 0,
        "bypass_if_highest_quality": false,
        "bypass_if_above_score": false,
        "minimum_score": 0,
        "tags": [],
        "order": 0,
    });
    assert_eq!(items[0], want, "a new server waits for nothing");

    let uri = format!("{DELAYS}/default");
    let (status, body) = call(&app, Method::PUT, &uri, Some(delay_profile()), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (key, value) in delay_profile().as_object().unwrap() {
        want[key] = value.clone();
    }
    assert_eq!(body, want);
    let (_, body) = call(&app, Method::GET, DELAYS, None, ADMIN).await;
    assert_eq!(body["items"][0], want, "it is stored");

    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("{DELAYS}/other"),
        Some(delay_profile()),
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, Method::GET, DELAYS, None, Some(false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_bad_delay_profile_is_refused_and_changes_nothing() {
    let (app, _db) = app().await;
    let uri = format!("{DELAYS}/default");
    for (changes, field) in [
        (
            json!({"enable_usenet": false, "enable_torrent": false, "preferred_protocol": null}),
            "enable_usenet",
        ),
        (json!({"enable_usenet": false}), "preferred_protocol"),
        (json!({"preferred_protocol": "ftp"}), "preferred_protocol"),
        (json!({"usenet_delay": -1}), "usenet_delay"),
        (json!({"usenet_delay": 43_201}), "usenet_delay"),
        (json!({"torrent_delay": 5_000_000_000_i64}), "torrent_delay"),
        (json!({"minimum_score": 1_000_001}), "minimum_score"),
        (json!({"minimum_score": -1_000_001}), "minimum_score"),
    ] {
        let mut body = delay_profile();
        for (key, value) in changes.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (status, body) = call(&app, Method::PUT, &uri, Some(body), ADMIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{changes}: {body}");
        assert_eq!(code(&body), "invalid_delay_profile", "{changes}");
        assert_eq!(body["error"]["details"]["field"], field, "{changes}");
    }
    let mut missing = delay_profile();
    missing.as_object_mut().unwrap().remove("usenet_delay");
    let (status, body) = call(&app, Method::PUT, &uri, Some(missing), ADMIN).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (_, body) = call(&app, Method::GET, DELAYS, None, ADMIN).await;
    assert_eq!(body["items"][0]["usenet_delay"], 0);
}

/// A hold for film `movie` with one Usenet release on `indexer`, due in an
/// hour.
async fn insert_hold(db: &moss_platform::db::Db, movie: &str, indexer: &str, link: &str) {
    let now = Timestamp::now().0;
    let releases = json!([{
        "indexer_id": indexer,
        "indexer_name": "Fake",
        "protocol": "usenet",
        "found_at": now,
        "quality": "webdl-1080p",
        "custom_formats": [{"name": "Good group", "score": 100}],
        "languages": ["English"],
        "release": moss_download::indexer::IndexerRelease {
            title: "Dune.2021.1080p.WEB-DL.H.264-GRP".into(),
            guid: "g1".into(),
            download_url: Some(link.into()),
            size: Some(1 << 30),
            ..Default::default()
        },
    }]);
    let target = json!({"kind": "movie", "library_id": "lib", "title": "Dune", "year": 2021, "imdb_id": null, "tmdb_id": 1});
    db.query(
        "INSERT INTO held_releases (id, wanted_key, title_kind, title_id, item_ids, by_hand, \
         monitored, target, releases, due_at, reason, created_at, updated_at) \
         VALUES ('h1', ?, 'movie', ?, ?, FALSE, FALSE, ?, ?, ?, 'delay', ?, ?)",
    )
    .bind(format!("movie:{movie}"))
    .bind(movie)
    .bind(json!([movie]).to_string())
    .bind(target.to_string())
    .bind(releases.to_string())
    .bind(now + 3_600_000)
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
}

fn held_router(db: &moss_platform::db::Db) -> axum::Router {
    let waker = moss_acquisition::poll::PollWaker::default();
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.clone()),
        moss_acquisition::quality::Store::new(db.clone()),
        waker.clone(),
    )
    .with_holds(moss_acquisition::holds::Holds::new(
        Arc::new(moss_acquisition::titles::TitleSearch::from_db(
            db.clone(),
            waker.clone(),
        )),
        Arc::new(moss_acquisition::requests::Requests::from_db(
            db.clone(),
            Arc::new(moss_catalog::Store::new(db.clone())),
            moss_platform::background::Background::new(),
            waker,
        )),
    ))
    .routes(&mut mux);
    mux.router()
}

#[tokio::test]
async fn the_queue_shows_a_held_release_without_its_link_and_lets_it_go() {
    let db = dbtest::open_test_db().await;
    let app = held_router(db.db());
    insert_hold(db.db(), "m1", "i1", "https://x.example/get?apikey=s3cret").await;
    let queue = "/api/v1/admin/download-queue";
    let (status, body) = call(&app, Method::GET, queue, None, ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"], json!([]));
    let held = &body["held"][0];
    assert_eq!(held["id"], "h1");
    assert_eq!(held["release_title"], "Dune.2021.1080p.WEB-DL.H.264-GRP");
    assert_eq!(held["reason"], "delay");
    assert_eq!(held["releases"], 1);
    assert_eq!(held["quality_name"], "WEBDL-1080p");
    assert_eq!(held["target"]["title"], "Dune");
    assert!(held["due_at"].is_string(), "{held}");
    assert!(!body.to_string().contains("s3cret"), "the link is secret");

    let held = "/api/v1/admin/held-releases/h1";
    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("{held}?blocklist=search"),
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&body), "invalid_removal");
    let (status, _) = call(&app, Method::DELETE, held, None, Some(false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&app, Method::DELETE, held, None, ADMIN).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, body) = call(&app, Method::GET, queue, None, ADMIN).await;
    assert_eq!(body["held"], json!([]));
    for (method, uri) in [
        (Method::DELETE, held.to_string()),
        (Method::POST, format!("{held}/grab")),
    ] {
        let (status, _) = call(&app, method, &uri, None, ADMIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn a_held_release_of_a_title_that_is_gone_answers_gone() {
    let db = dbtest::open_test_db().await;
    let app = held_router(db.db());
    insert_hold(db.db(), "m1", "i1", "https://x.example/get").await;
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/admin/held-releases/h1/grab",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "held_release_gone");
    let (_, body) = call(
        &app,
        Method::GET,
        "/api/v1/admin/download-queue",
        None,
        ADMIN,
    )
    .await;
    assert_eq!(body["held"], json!([]), "the hold is gone too");
}

#[tokio::test]
async fn an_indexer_keeps_the_languages_of_its_multi_releases() {
    let (app, _db) = app().await;
    let url = "/api/v1/admin/indexers";
    let mut body = indexer("Feed", "https://a.example");
    let (_, plain) = call(&app, Method::POST, url, Some(body.clone()), ADMIN).await;
    assert_eq!(plain["multi_languages"], json!([]));
    body["multi_languages"] = json!(["french", " Original ", "French"]);
    let uri = format!("{url}/{}", plain["id"].as_str().unwrap());
    let (status, put) = call(&app, Method::PUT, &uri, Some(body), ADMIN).await;
    assert_eq!(status, StatusCode::OK, "{put}");
    assert_eq!(put["multi_languages"], json!(["French", "Original"]));
    let (_, read) = call(&app, Method::GET, &uri, None, ADMIN).await;
    assert_eq!(read["multi_languages"], json!(["French", "Original"]));
}
