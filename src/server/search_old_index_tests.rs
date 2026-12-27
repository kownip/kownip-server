//! Search after upgrading the index of an older server, with the admin
//! site's search box beside it (moss-admin sits below moss-search, so the
//! test lives here).
//!
//! `tests/fixtures/go-index/moss.db` was created by the Go server that moss
//! replaced. The test copies it, lets moss rebuild the search index from the
//! catalog, and compares the answers with `tests/fixtures/search-answers.json`.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use http::Method;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use moss_platform::api;
use moss_platform::db;
use moss_search::{Handler, Index};

const FIXTURE_DB: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/go-index/moss.db"
);

const QUERIES: [&str; 8] = [
    "/api/v1/search?q=batman",
    "/api/v1/search?q=am%C3%A9lie",
    "/api/v1/search?q=amelie",
    "/api/v1/search?q=ocean%27s",
    "/api/v1/search?q=dune&limit=1",
    "/api/v1/search?q=zzz-no-such-title",
    "/api/v1/search?q=%E6%9D%B1%E4%BA%AC",
    "/api/v1/admin/search?q=batman",
];

#[derive(serde::Serialize)]
struct Answer {
    path: &'static str,
    status: u16,
    body: String,
}

/// Puts an administrator into every request.
async fn as_admin(mut request: Request, next: Next) -> Response {
    moss_platform::identity::with_user(
        request.extensions_mut(),
        moss_platform::identity::User {
            id: "admin".to_string(),
            username: "admin".to_string(),
            display_name: "admin".to_string(),
            is_admin: true,
        },
    );
    next.run(request).await
}

async fn get(router: axum::routing::Router, path: &'static str) -> Answer {
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    let response = router.oneshot(request).await.expect("response");
    let status = response.status().as_u16();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    Answer {
        path,
        status,
        body: String::from_utf8(body.to_vec()).expect("UTF-8"),
    }
}

/// The search routes over the rebuilt index.
fn router(db: &db::Db) -> axum::routing::Router {
    let index = Arc::new(Index::new(db.clone()));
    let store = Arc::new(moss_catalog::Store::new(db.clone()));
    let settings: Vec<moss_platform::registry::Entry> = moss_accounts::preferences::REGISTRY
        .iter()
        .map(|s| moss_platform::registry::Entry {
            kind: "setting".to_string(),
            name: s.name.to_string(),
            label: s.label.to_string(),
            description: s.description.to_string(),
            page: s.page.to_string(),
        })
        .collect();
    // Without the stored titles: their badges read the catalog's columns of
    // today, and only the index of this old database is upgraded.
    let handler = Arc::new(Handler::new(Arc::clone(&index)).with_settings(settings));
    let mut mux = api::Mux::new();
    handler.routes(&mut mux);
    // The admin site's search box, over the same store's files.
    let admin = Arc::new(moss_admin::adminsearch::Handler::new(
        moss_admin::adminsearch::Sources {
            settings: Vec::new(),
            pages: moss_admin::adminsearch::pages(),
            files: Some(Arc::new({
                let store = Arc::clone(&store);
                move |query: &str, limit: i64| {
                    let store = Arc::clone(&store);
                    let query = query.to_string();
                    Box::pin(async move {
                        let matches = store
                            .search_files(&query, limit)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(matches
                            .into_iter()
                            .map(|m| moss_admin::adminsearch::File {
                                id: m.id,
                                library_id: m.library_id,
                                library_name: m.library_name,
                                path: m.rel_path,
                                owner_kind: m.owner_kind,
                                owner_id: m.owner_id,
                                removed: m.removed,
                            })
                            .collect())
                    })
                        as moss_admin::adminsearch::BoxFuture<
                            '_,
                            Result<Vec<moss_admin::adminsearch::File>, String>,
                        >
                }
            })),
            ..moss_admin::adminsearch::Sources::default()
        },
    ));
    admin.routes(&mut mux);
    mux.router().layer(axum::middleware::from_fn(as_admin))
}

#[tokio::test]
async fn answers_after_an_index_upgrade_match_the_checked_in_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let copy = dir.path().join("moss.db");
    std::fs::copy(FIXTURE_DB, &copy).expect("copy fixture");
    let db = db::open_sqlite(&copy.to_string_lossy())
        .await
        .expect("open");
    // moss migrates a database before it reads it. This one is from before the
    // migrations, so it gets the one table that the index reads and it lacks.
    let (_, double_episodes) = db::MIGRATIONS
        .iter()
        .find(|(version, _)| *version == "0022_double_episodes")
        .expect("the migration");
    db.execute(double_episodes).await.expect("migrate");

    let index = Index::new(db.clone());
    let rebuilt = index.ensure_schema().await.expect("ensure schema");
    assert!(rebuilt, "the old search index must be rebuilt");

    let router = router(&db);
    let mut answers = Vec::new();
    for path in QUERIES {
        answers.push(get(router.clone(), path).await);
    }
    let text = serde_json::to_string_pretty(&answers).expect("json");
    moss_platform::golden::check(
        env!("CARGO_MANIFEST_DIR"),
        "search-answers.json",
        &format!("{text}\n"),
    );
    db.close().await;
}
