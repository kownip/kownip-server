//! `TestOnlineSearchPolicy` from `internal/server/search_test.go`: the admin
//! config route changes the running online-search policy.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use http::Method;
use serde_json::{json, Value};

use super::app_tests::{new_env_with, num_at, str_at};

/// A TMDB stand-in answering mixed searches with a series followed by a film,
/// and how many searches it answered.
pub(crate) async fn tmdb_stub() -> (String, Arc<AtomicUsize>) {
    use axum::routing::get;
    use axum::Json;

    let searches = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&searches);
    let app = axum::Router::new()
        .route(
            "/search/multi",
            get(move || async move {
                count.fetch_add(1, Ordering::Relaxed);
                Json(json!({"results": [
                    {"media_type": "tv", "id": 2, "name": "A Show", "first_air_date": "2020-01-01", "popularity": 1.0},
                    {"media_type": "movie", "id": 1, "title": "A Film", "release_date": "2020-01-01", "popularity": 2.0}
                ]}))
            }),
        )
        .route("/configuration", get(|| async {
            Json(json!({"images": {"secure_base_url": "http://127.0.0.1/", "poster_sizes": ["w185"], "backdrop_sizes": ["w780"], "still_sizes": ["w300"]}}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind stub");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), searches)
}

/// `TestOnlineSearchPolicy`.
#[tokio::test]
async fn online_search_policy() {
    let (base, _) = tmdb_stub().await;
    let mut env = new_env_with(|cfg| {
        cfg.tmdb_api_key = moss_platform::secrets::Secret::new("stub-key");
        cfg.tmdb_base_url = base;
    })
    .await;
    let user = env.sign_in("bob", false).await;

    // The per-user limit counts provider requests, not cached answers.
    let (status, body, _) = env
        .call(
            Method::PATCH,
            "/api/v1/admin/config",
            Some(json!({"KOWNIP_SEARCH_ONLINE_PER_MINUTE": 2})),
        )
        .await;
    assert_eq!(status, 200, "set limit: {body}");

    for q in ["batman", "amelie", "batman"] {
        let (status, body, _) = env
            .call_with(
                Some(&user),
                Method::GET,
                &format!("/api/v1/search/online?q={q}"),
                None,
            )
            .await;
        assert_eq!(status, 200, "online {q}: {body}");
        assert_eq!(body["items"][0]["title"], "A Show");
        assert_eq!(body["items"][1]["title"], "A Film");
    }
    let (status, body, headers) = env
        .call_with(
            Some(&user),
            Method::GET,
            "/api/v1/search/online?q=heat",
            None,
        )
        .await;
    assert_eq!(status, 429, "over the limit: {body}");
    assert_eq!(str_at(&body, &["error", "code"]), "rate_limited");
    assert!(
        headers
            .get(http::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| !v.is_empty()),
        "no Retry-After"
    );

    // Turning online search off for users leaves administrators allowed.
    let (status, _, _) = env
        .call(
            Method::PATCH,
            "/api/v1/admin/config",
            Some(json!({"KOWNIP_SEARCH_ONLINE_FOR_USERS": "false"})),
        )
        .await;
    assert_eq!(status, 200, "disable online search");
    let (status, body, _) = env
        .call_with(
            Some(&user),
            Method::GET,
            "/api/v1/search/online?q=dune",
            None,
        )
        .await;
    assert_eq!(status, 403, "disabled for users: {body}");
    assert_eq!(str_at(&body, &["error", "code"]), "online_search_disabled");
    let (status, _, _) = env
        .call(Method::GET, "/api/v1/search/online?q=dune", None)
        .await;
    assert_eq!(status, 200, "the administrator while disabled");

    // The settings list shows the search settings by name.
    let (_, cfg, _) = env.call(Method::GET, "/api/v1/admin/config", None).await;
    let found = cfg["items"]
        .as_array()
        .map(|items| {
            items.iter().any(|item| {
                item["name"] == json!("admin.settings.search.online_for_users")
                    && item["value"] == json!("false")
                    && item["page"] == json!("search")
                    && item["label"]
                        .as_str()
                        .is_some_and(|label| !label.is_empty())
            })
        })
        .unwrap_or(false);
    assert!(
        found,
        "admin config lacks the online search setting by name"
    );
    let _ = num_at(&cfg, &["items"]);
}

/// Keeps the `Value` import honest for the stub's JSON literals.
#[allow(dead_code)]
fn keep(value: Value) -> Value {
    value
}
