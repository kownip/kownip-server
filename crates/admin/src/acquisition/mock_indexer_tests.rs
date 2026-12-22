//! Adding, testing and searching an indexer through the admin API, against
//! the mock indexer (`kownip_mocks::indexer`) in each way it can answer.
//! (A timeout is covered where the client can be given a short wait:
//! `moss_acquisition`'s mock indexer tests and `moss_download`'s.)

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::*;
use kownip_mocks::indexer::{
    CallLimit, IndexerBehaviour, IndexerTitle, MockIndexer, RunningIndexer,
};
use moss_acquisition::clients::store::Store;
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};

const KEY: &str = "mock-key";

struct App {
    router: axum::Router,
    mock: RunningIndexer,
    _db: dbtest::TestDb,
}

async fn app() -> App {
    let db = dbtest::open_test_db().await;
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.db().clone()),
        moss_acquisition::quality::Store::new(db.db().clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .routes(&mut mux);
    let profile: moss_release::Profile = serde_json::from_value(json!({
        "name": "HD",
        "items": [
            {"qualities": ["webdl-720p"], "allowed": true},
            {"qualities": ["webdl-1080p"], "allowed": true},
            {"qualities": ["bluray-1080p"], "allowed": true},
        ],
        "cutoff": 2,
        "upgrade_allowed": true,
        "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
    }))
    .unwrap();
    moss_acquisition::quality::Store::new(db.db().clone())
        .create_profile("p1", &profile, Timestamp::now())
        .await
        .unwrap();
    let mock = MockIndexer::new(
        KEY,
        vec![
            IndexerTitle::movie("Batman", 1989, 268)
                .with_imdb("tt0096895")
                .with_runtime(126),
            IndexerTitle::show("Breaking Bad", 2008, 81189, &[(1, 7)]).with_tmdb(1396),
        ],
        3,
    )
    .start()
    .await;
    App {
        router: mux.router(),
        mock,
        _db: db,
    }
}

impl App {
    async fn call(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        with_user(
            request.extensions_mut(),
            User {
                id: "u1".into(),
                username: "u".into(),
                display_name: "U".into(),
                is_admin: true,
            },
        );
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn indexer(&self, kind: &str, key: &str) -> Value {
        let base = match kind {
            "torznab" => self.mock.torznab_url(),
            _ => self.mock.newznab_url(),
        };
        json!({"name": format!("Mock {kind}"), "kind": kind, "base_url": base,
               "api_key": key, "categories": [2000, 5000]})
    }

    /// Adds the indexer; its id.
    async fn add(&self, kind: &str) -> String {
        let (status, made) = self
            .call(
                Method::POST,
                "/api/v1/admin/indexers",
                self.indexer(kind, KEY),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().unwrap().to_string()
    }

    async fn test(&self, kind: &str, key: &str) -> Value {
        let (status, result) = self
            .call(
                Method::POST,
                "/api/v1/admin/indexer-tests",
                self.indexer(kind, key),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    }

    async fn search(&self) -> Value {
        let (status, body) = self
            .call(
                Method::POST,
                "/api/v1/admin/release-searches",
                json!({"kind": "movie", "title": "Batman", "year": 1989, "imdb_id": "tt0096895",
                       "tmdb_id": 268, "runtime_minutes": 126, "profile_id": "p1"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    fn behave(&self, behaviour: IndexerBehaviour) {
        self.mock.set_behaviour(behaviour);
    }
}

fn error_code(result: &Value) -> &str {
    result["error"]["code"].as_str().unwrap_or("")
}

#[tokio::test]
async fn a_newznab_indexer_is_added_tested_and_searched() {
    let app = app().await;
    app.add("newznab").await;
    let result = app.test("newznab", KEY).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["caps"]["server_title"], "kownip mock newznab");
    assert_eq!(result["caps"]["categories"][0]["id"], 2000);
    // caps, then the newest page.
    let c = app.mock.counters();
    assert_eq!((c.requests_for("caps"), c.requests_for("search")), (1, 1));

    let body = app.search().await;
    assert_eq!(body["indexer_errors"], json!([]));
    let releases = body["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 13);
    for r in releases {
        let mock = app.mock.release(r["guid"].as_str().unwrap()).unwrap();
        assert_eq!(r["title"], mock.name.as_str());
        assert_eq!(r["size"], mock.size);
        assert_eq!(r["grabs"], mock.grabs);
        assert_eq!(r["protocol"], "usenet");
        assert_eq!(r["categories"], json!([2000, mock.category]));
        assert!(r["download_url"]
            .as_str()
            .unwrap()
            .starts_with(&app.mock.newznab_url()));
    }
    let accepted: Vec<&Value> = releases.iter().filter(|r| r["accepted"] == true).collect();
    assert!(!accepted.is_empty());
    assert_eq!(accepted[0]["rank"], 1);
    // The sample is refused by its size, the 2160p and 480p by quality.
    let by_edge = |edge: kownip_mocks::indexer::Edge| {
        releases
            .iter()
            .find(|r| app.mock.release(r["guid"].as_str().unwrap()).unwrap().edge == Some(edge))
            .unwrap()
    };
    let sample = by_edge(kownip_mocks::indexer::Edge::SampleOnly);
    assert_eq!(sample["accepted"], false);
    assert!(
        sample["rejections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"].as_str().unwrap().contains("size")),
        "{sample}"
    );
    let outside: Vec<&Value> = releases
        .iter()
        .filter(|r| {
            let mock = app.mock.release(r["guid"].as_str().unwrap()).unwrap();
            mock.resolution == 2160 || mock.resolution == 480
        })
        .collect();
    assert_eq!(outside.len(), 3, "two 2160p, one 480p");
    assert!(outside.iter().all(|r| r["accepted"] == false));
}

#[tokio::test]
async fn a_torznab_indexer_is_added_tested_and_searched() {
    let app = app().await;
    app.add("torznab").await;
    assert_eq!(app.test("torznab", KEY).await["ok"], true);
    let body = app.search().await;
    let releases = body["releases"].as_array().unwrap();
    assert_eq!(releases.len(), 13);
    for r in releases {
        let mock = app.mock.release(r["guid"].as_str().unwrap()).unwrap();
        assert_eq!(r["protocol"], "torrent");
        assert_eq!(r["seeders"], mock.seeders);
        assert_eq!(r["peers"], mock.seeders + mock.leechers);
        assert_eq!(r["info_hash"], mock.info_hash.as_str());
        assert!(r["magnet_url"]
            .as_str()
            .unwrap()
            .starts_with("magnet:?xt=urn:btih:"));
    }
}

/// A test with the wrong key fails, though caps need no key: the test also
/// reads the newest page, which does.
#[tokio::test]
async fn a_test_with_a_wrong_or_missing_key_fails() {
    let app = app().await;
    for kind in ["newznab", "torznab"] {
        let result = app.test(kind, "wrong").await;
        assert_eq!(result["ok"], false, "{result}");
        assert_eq!(error_code(&result), "auth", "{result}");
    }
    let result = app.test("newznab", "").await;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(error_code(&result), "bad_answer", "{result}");
    assert!(result["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Missing parameter (apikey)"));
}

#[tokio::test]
async fn a_slow_indexer_still_answers() {
    let app = app().await;
    app.add("newznab").await;
    app.behave(IndexerBehaviour {
        latency_ms: 30,
        jitter_ms: 20,
        ..IndexerBehaviour::default()
    });
    assert_eq!(app.test("newznab", KEY).await["ok"], true);
    assert_eq!(app.search().await["releases"].as_array().unwrap().len(), 13);
}

#[tokio::test]
async fn server_errors_fail_the_test_and_the_search() {
    let app = app().await;
    let id = app.add("newznab").await;
    app.behave(IndexerBehaviour {
        server_error_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let result = app.test("newznab", KEY).await;
    assert_eq!(error_code(&result), "http", "{result}");
    let body = app.search().await;
    assert_eq!(body["releases"], json!([]));
    assert_eq!(body["indexer_errors"][0]["indexer_id"], id.as_str());
    assert_eq!(body["indexer_errors"][0]["code"], "http");
}

#[tokio::test]
async fn a_rate_limit_fails_the_test_and_pauses_the_indexer() {
    let app = app().await;
    let id = app.add("newznab").await;
    app.behave(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 1,
            window_secs: 7200,
        }),
        ..IndexerBehaviour::default()
    });
    let result = app.test("newznab", KEY).await;
    assert_eq!(error_code(&result), "limited", "{result}");
    app.behave(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 1,
            window_secs: 7200,
        }),
        ..IndexerBehaviour::default()
    });
    // The search reads caps (the one call allowed), then is refused.
    let body = app.search().await;
    assert_eq!(body["indexer_errors"][0]["code"], "limited", "{body}");
    let calls = app.mock.counters().api_calls();
    let body = app.search().await;
    assert_eq!(body["indexer_errors"], json!([]));
    let skipped = &body["indexers_skipped"][0];
    assert_eq!(skipped["indexer_id"], id.as_str());
    assert_eq!(skipped["reason"], "indexer_limit");
    let until = Timestamp::parse_rfc3339(skipped["until"].as_str().unwrap()).unwrap();
    let expected = Timestamp::now().add(moss_platform::timestamp::Duration(7200 * 1_000_000_000));
    assert!(
        (until.0 - expected.0).abs() < 10_000,
        "the Retry-After is kept: {until:?}"
    );
    assert_eq!(
        app.mock.counters().api_calls(),
        calls,
        "not asked while paused"
    );
}

#[tokio::test]
async fn a_request_limit_fails_the_test_and_pauses_the_indexer() {
    let app = app().await;
    app.add("newznab").await;
    app.behave(IndexerBehaviour {
        request_limit: Some(CallLimit {
            calls: 0,
            window_secs: 3600,
        }),
        ..IndexerBehaviour::default()
    });
    let result = app.test("newznab", KEY).await;
    assert_eq!(error_code(&result), "limited", "{result}");
    let body = app.search().await;
    assert_eq!(body["indexer_errors"][0]["code"], "limited", "{body}");
    let calls = app.mock.counters().api_calls();
    let body = app.search().await;
    assert_eq!(body["indexers_skipped"][0]["reason"], "indexer_limit");
    assert_eq!(app.mock.counters().api_calls(), calls);
}

#[tokio::test]
async fn an_empty_indexer_passes_the_test_and_lists_nothing() {
    let app = app().await;
    app.add("newznab").await;
    app.behave(IndexerBehaviour {
        empty: true,
        ..IndexerBehaviour::default()
    });
    assert_eq!(app.test("newznab", KEY).await["ok"], true);
    let body = app.search().await;
    assert_eq!(body["releases"], json!([]));
    assert_eq!(body["indexer_errors"], json!([]));
}

#[tokio::test]
async fn malformed_answers_fail_as_bad_answers() {
    let app = app().await;
    app.add("newznab").await;
    app.behave(IndexerBehaviour {
        malformed_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let result = app.test("newznab", KEY).await;
    assert_eq!(error_code(&result), "bad_answer", "{result}");
    let body = app.search().await;
    assert_eq!(body["indexer_errors"][0]["code"], "bad_answer", "{body}");
}

#[tokio::test]
async fn a_paged_indexer_is_read_page_by_page() {
    let app = app().await;
    app.add("newznab").await;
    app.behave(IndexerBehaviour {
        page_size: Some(5),
        ..IndexerBehaviour::default()
    });
    assert_eq!(app.test("newznab", KEY).await["ok"], true);
    let before = app.mock.counters().requests_for("movie");
    let body = app.search().await;
    assert_eq!(body["releases"].as_array().unwrap().len(), 13);
    assert_eq!(app.mock.counters().requests_for("movie") - before, 3);
}
