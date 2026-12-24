//! Diagnostics tests: the report built from a real log pipeline, the filters
//! and the size limit.

use std::path::Path;
use std::sync::Arc;

use tracing::Instrument as _;

use super::*;
use moss_platform::api::requestid::{self, RequestId};
use moss_platform::db::dbtest;
use moss_platform::logging::{Handle, Level};
use moss_platform::logs::{
    build, Options, CHANNEL_ROWS, DB_FILE, FILE_COUNT, FILE_MAX_BYTES, REQUEST_TARGET,
};

const SECRET: &str = "s3cr3tVALUE42";

fn options(dir: &Path) -> Options {
    Options {
        level: Level::Info,
        stderr: false,
        db_path: Some(dir.join(DB_FILE)),
        log_dir: Some(dir.join("logs")),
        file_max_bytes: FILE_MAX_BYTES,
        file_count: FILE_COUNT,
        channel_rows: CHANNEL_ROWS,
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

/// Logs one failed request `req-1` by `user-7`, with a secret in the error,
/// and one row of another request.
fn log_requests(dir: &Path) -> Arc<dyn Handle> {
    let built = build(options(dir));
    let guard = built.guard.expect("writer");
    moss_platform::testlog::with(built.subscriber, || {
        runtime().block_on(async {
            let ids = RequestId {
                id: "req-1".to_string(),
                client: None,
                addr: None,
            };
            requestid::scope(ids.clone(), async {
                let span = tracing::info_span!(
                    target: REQUEST_TARGET,
                    "request",
                    request_id = %ids.id,
                    client_request_id = tracing::field::Empty,
                    user_id = tracing::field::Empty,
                );
                async {
                    tracing::Span::current().record("user_id", "user-7");
                    tracing::error!(
                        target: "moss::server",
                        error = %format!("tmdb: GET /3/movie?api_key={SECRET} failed in /home/tester/media"),
                        "api: internal error"
                    );
                    tracing::warn!(
                        target: "moss::server",
                        method = "GET",
                        path = "/api/v1/items/42",
                        status = 500u64,
                        duration_ms = 12u64,
                        "api request"
                    );
                }
                .instrument(span)
                .await;
            })
            .await;
            requestid::scope(
                RequestId {
                    id: "req-2".to_string(),
                    client: None,
                    addr: None,
                },
                async { tracing::warn!(target: "moss::server", "other request") },
            )
            .await;
        });
    });
    guard.flush();
    // Keep the writer's files; the guard stops the thread.
    guard.shutdown();
    built.levels
}

async fn service(dir: &Path, handle: Arc<dyn Handle>) -> (Diagnostics, dbtest::TestDb) {
    let _ = dir;
    let db = dbtest::open_test_db().await;
    let svc = Diagnostics::new(
        handle,
        db.db().clone(),
        "test".to_string(),
        Timestamp::now(),
    )
    .with_home(Some("/home/tester".to_string()));
    (svc, db)
}

struct Reply {
    status: ::http::StatusCode,
    headers: ::http::HeaderMap,
    raw: String,
    body: serde_json::Value,
}

async fn call(router: &axum::Router, target: &str) -> Reply {
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;
    let request = ::http::Request::builder()
        .uri(target)
        .header("X-User", "root")
        .header("X-Admin", "1")
        .body(axum::body::Body::empty())
        .expect("request");
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    Reply {
        status,
        headers,
        raw: String::from_utf8_lossy(&bytes).into_owned(),
        body: serde_json::from_slice(&bytes).unwrap_or_default(),
    }
}

#[test]
fn routes_serve_logs_files_and_reports() {
    let dir = tempfile::tempdir().expect("temp dir");
    let handle = log_requests(dir.path());
    runtime().block_on(async {
        let (svc, _db) = service(dir.path(), handle).await;
        let mut mux = moss_platform::api::Mux::new();
        super::http::Handler::new(Arc::new(svc)).routes(&mut mux);
        let router = moss_catalog::testing::with_users(mux.router());

        let page = call(&router, "/api/v1/admin/logs?limit=1").await;
        assert_eq!(page.status, ::http::StatusCode::OK, "{}", page.raw);
        assert_eq!(page.body["items"].as_array().map(Vec::len), Some(1));
        let cursor = page.body["next_cursor"]
            .as_str()
            .expect("cursor")
            .to_string();
        let next = call(
            &router,
            &format!("/api/v1/admin/logs?limit=500&cursor={cursor}"),
        )
        .await;
        assert!(!next.body["items"].as_array().expect("items").is_empty());
        assert!(next.body["next_cursor"].is_null());
        // The same page by its number. Both count every row, not only the page's.
        let skipped = call(&router, "/api/v1/admin/logs?limit=500&offset=1").await;
        assert_eq!(skipped.body["items"], next.body["items"]);
        let total = 1 + next.body["items"].as_array().unwrap().len();
        assert_eq!(page.body["total"], total);
        assert_eq!(next.body["total"], total);
        let filtered = call(&router, "/api/v1/admin/logs?request_id=nothing").await;
        assert_eq!(filtered.body["total"], 0);
        for query in ["offset=-1".to_string(), format!("offset=1&cursor={cursor}")] {
            let refused = call(&router, &format!("/api/v1/admin/logs?{query}")).await;
            assert_eq!(refused.status, ::http::StatusCode::BAD_REQUEST);
            assert_eq!(refused.body["error"]["code"], "invalid_offset");
        }

        let by_request = call(&router, "/api/v1/admin/logs?request_id=req-1&level=error").await;
        let items = by_request.body["items"].as_array().expect("items");
        assert_eq!(items.len(), 1, "{}", by_request.raw);
        assert_eq!(items[0]["user_id"], "user-7");
        assert_eq!(items[0]["priority"], "high");

        let status = call(&router, "/api/v1/admin/logs/status").await;
        assert_eq!(status.body["stored"], true, "{}", status.raw);
        assert!(status.body["used_bytes"].as_u64().unwrap_or(0) > 0);

        let files = call(&router, "/api/v1/admin/logs/files").await;
        assert_eq!(files.body["items"][0]["name"], "moss.log", "{}", files.raw);
        let file = call(
            &router,
            "/api/v1/admin/logs/files/moss.log?tail=1&download=1",
        )
        .await;
        assert_eq!(file.status, ::http::StatusCode::OK);
        assert_eq!(file.raw.lines().count(), 1, "{}", file.raw);
        assert!(file.headers[::http::header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap_or("")
            .contains("moss.log"));
        let missing = call(&router, "/api/v1/admin/logs/files/logs.db").await;
        assert_eq!(missing.status, ::http::StatusCode::NOT_FOUND);
        assert_eq!(missing.body["error"]["details"]["resource"], "log_file");

        let report = call(&router, "/api/v1/admin/diagnostics/report?request_id=req-1").await;
        assert_eq!(report.status, ::http::StatusCode::OK, "{}", report.raw);
        assert_eq!(report.body["sections"][0]["id"], "summary");
        assert!(!report.raw.contains(SECRET));
        assert!(report.body["text"]
            .as_str()
            .unwrap_or("")
            .starts_with("# kownip troubleshooting report"));
        let download = call(
            &router,
            "/api/v1/admin/diagnostics/report?request_id=req-1&download=1",
        )
        .await;
        assert!(download.headers[::http::header::CONTENT_TYPE]
            .to_str()
            .unwrap_or("")
            .starts_with("text/plain"));
        assert!(download.raw.contains("## Summary"));
        let none = call(&router, "/api/v1/admin/diagnostics/report").await;
        assert_eq!(none.status, ::http::StatusCode::BAD_REQUEST);
        assert_eq!(none.body["error"]["code"], "invalid_report");
    });
}
