//! What the HTTP API offers with acquisition off, the default: a media server
//! without the routes that find and download.

use http::Method;
use serde_json::{json, Value};

use super::app_tests::{new_env, new_env_with, str_at, Env};

async fn off() -> Env {
    new_env_with(|cfg| cfg.acquisition_enabled = None).await
}

/// `acquisition` of `GET /api/v1/server`, without signing in.
async fn says_on(env: &Env) -> Value {
    let (status, body, _) = env
        .call_with(None, Method::GET, "/api/v1/server", None)
        .await;
    assert_eq!(status, 200, "{body}");
    body["acquisition"].clone()
}

#[tokio::test]
async fn the_server_info_says_whether_acquisition_runs() {
    assert_eq!(says_on(&new_env().await).await, json!(true));
    assert_eq!(says_on(&off().await).await, json!(false));
}

#[tokio::test]
async fn a_change_of_the_switch_waits_for_a_restart() {
    for (env, before) in [(off().await, "false"), (new_env().await, "true")] {
        let running = says_on(&env).await;
        let after = if before == "false" { "true" } else { "false" };
        let (status, body, _) = env
            .call(
                Method::PATCH,
                "/api/v1/admin/config",
                Some(json!({"KOWNIP_ACQUISITION_ENABLED": after})),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let item = body["items"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|i| i["key"] == "KOWNIP_ACQUISITION_ENABLED")
            })
            .cloned()
            .unwrap_or_default();
        assert_eq!(item["value"], json!(after), "{item}");
        assert_eq!(item["restart_required"], json!(true), "{item}");
        assert_eq!(says_on(&env).await, running);
    }
}

#[tokio::test]
async fn off_has_none_of_the_acquisition_routes() {
    let env = off().await;
    for route in [
        "GET /api/v1/requests",
        "POST /api/v1/requests",
        "GET /api/v1/requests/options",
        "GET /api/v1/requests/x",
        "DELETE /api/v1/requests/x",
        "GET /api/v1/titles/x/acquisition",
        "POST /api/v1/admin/requests/x/approve",
        "GET /api/v1/admin/indexers",
        "POST /api/v1/admin/indexer-tests",
        "GET /api/v1/admin/download-clients",
        "POST /api/v1/admin/download-clients",
        "POST /api/v1/admin/release-searches",
        "GET /api/v1/admin/grabs",
        "POST /api/v1/admin/grabs",
        "GET /api/v1/admin/download-queue",
        "POST /api/v1/admin/held-releases/x/grab",
        "GET /api/v1/admin/delay-profiles",
        "PUT /api/v1/admin/delay-profiles/default",
        "GET /api/v1/admin/blocklist",
        "GET /api/v1/admin/library-profiles",
        "GET /api/v1/admin/libraries/x/quality-profile",
        "GET /api/v1/admin/quality-profiles",
        "GET /api/v1/admin/custom-formats",
        "POST /api/v1/admin/custom-format-tests",
        "GET /api/v1/admin/rule-files/custom-formats",
        "GET /api/v1/admin/rule-presets",
        "GET /api/v1/admin/rule-presets/x",
        "POST /api/v1/admin/rule-file-readings",
        "POST /api/v1/admin/rule-file-imports",
        "PUT /api/v1/admin/qualities/webdl-1080p",
        "DELETE /api/v1/admin/qualities/webdl-1080p",
        "GET /api/v1/admin/series/x/monitoring",
        "POST /api/v1/admin/series/x/monitoring",
        "PATCH /api/v1/admin/seasons/x",
        "PATCH /api/v1/admin/episodes/x",
        "PUT /api/v1/admin/episodes/monitored",
        "GET /api/v1/admin/tags",
        "POST /api/v1/admin/series/x/search",
        "POST /api/v1/admin/movies/x/search",
        "POST /api/v1/admin/episodes/x/search",
        "POST /api/v1/admin/movies/x/release-search",
        "POST /api/v1/admin/history/x/failed",
        "POST /api/v1/admin/files/x/health-check",
        "GET /api/v1/search/online?q=x",
    ] {
        let (method, path) = route.split_once(' ').expect("route");
        let (status, body, _) = env.call(method.parse().unwrap(), path, None).await;
        assert_eq!(status, 404, "{route}: {body}");
        // Not the 404 of a route that did not find `x`.
        assert_eq!(
            str_at(&body, &["error", "details", "resource"]),
            "endpoint",
            "{route}: {body}"
        );
    }
    let (status, _, _) = env
        .call(Method::GET, "/images/requests/x/poster", None)
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn off_still_manages_the_library() {
    let env = off().await;
    let (library, _) = env.new_library(&["Tiny Film (2020).mkv"]).await;
    let scan = format!("/api/v1/libraries/{library}/scan");
    let (status, body, _) = env.call(Method::POST, &scan, None).await;
    assert_eq!(status, 202, "{body}");
    env.wait_state(&scan, "completed").await;
    let movie = env.app.store.list_movies(&library).await.expect("movies")[0]
        .id
        .clone();

    let get = async |path: &str| {
        let (status, body, _) = env.call(Method::GET, path, None).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    };
    let settings = format!("/api/v1/admin/movies/{movie}/settings");
    get(&settings).await;
    get(&format!("/api/v1/admin/movies/{movie}/history")).await;
    let files = get(&format!("/api/v1/admin/movies/{movie}/files")).await;
    let file = str_at(&files["items"][0], &["id"]).to_string();
    get("/api/v1/admin/naming").await;
    let qualities = get("/api/v1/admin/qualities").await;
    assert!(qualities["items"][0]["key"].is_string(), "{qualities}");

    for (method, path, body) in [
        (Method::PATCH, settings, json!({"monitored": false})),
        (
            Method::PUT,
            "/api/v1/admin/qualities/webdl-1080p/title".to_string(),
            json!({"title": "Web"}),
        ),
        (
            Method::PATCH,
            format!("/api/v1/admin/files/{file}"),
            json!({"quality": "webdl-1080p"}),
        ),
    ] {
        let (status, body, _) = env.call(method, &path, Some(body)).await;
        assert!((200..300).contains(&status), "{path}: {status} {body}");
    }

    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/admin/files/delete",
            Some(json!({"ids": [file]})),
        )
        .await;
    assert!((200..300).contains(&status), "delete: {status} {body}");
}

/// The admin search finds the switch, so an admin can turn acquisition on,
/// and no other acquisition setting.
#[tokio::test]
async fn off_shows_only_the_switch_in_the_settings_search() {
    let found = async |env: &Env| -> Vec<String> {
        let (status, body, _) = env
            .call(
                Method::GET,
                "/api/v1/admin/search?kind=setting&limit=50&q=acquisition",
                None,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let mut ids: Vec<String> = body["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|hit| hit["page"] == "acquisition")
            .map(|hit| str_at(hit, &["id"]).to_string())
            .collect();
        ids.sort();
        ids
    };
    let switch = "admin.settings.acquisition.enabled";
    assert_eq!(found(&off().await).await, [switch]);
    assert_eq!(
        found(&new_env().await).await,
        [
            switch,
            "admin.settings.acquisition.maximum_size_mb",
            "admin.settings.acquisition.minimum_age_minutes",
            "admin.settings.acquisition.require_approval",
            "admin.settings.acquisition.retention_days",
            "admin.settings.acquisition.rss_interval_minutes",
            "admin.settings.acquisition.usenet_cache_bytes",
        ]
    );
}

/// The settings that only acquisition uses are not found, whatever their page.
#[tokio::test]
async fn off_hides_the_settings_of_other_pages_that_only_acquisition_uses() {
    let found = async |env: &Env, name: &str| -> bool {
        let path = format!("/api/v1/admin/search?kind=setting&limit=50&q={name}");
        let (status, body, _) = env.call(Method::GET, &path, None).await;
        assert_eq!(status, 200, "{body}");
        body["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|hit| str_at(hit, &["id"]) == name)
    };
    let (on, off) = (new_env().await, off().await);
    for name in [
        "admin.settings.search.online_for_users",
        "admin.settings.search.online_per_minute",
        "admin.settings.search.metadata_max_size",
        "admin.settings.metadata.episodes_without_files",
        "admin.settings.export.strm.files",
    ] {
        assert!(found(&on, name).await, "{name}");
        assert!(!found(&off, name).await, "{name}");
    }
    assert!(found(&off, "admin.settings.search.alias_languages").await);
}

/// A title that no library holds cannot be requested, so search leaves it out.
#[tokio::test]
async fn off_finds_only_the_titles_a_library_holds() {
    for (env, want) in [(new_env().await, 1), (off().await, 0)] {
        env.app
            .store
            .db()
            .query(
                "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at)
                 VALUES ('d1', 'movie', 'tmdb', '1', 'Faraway Film', 0)",
            )
            .execute(env.app.store.db())
            .await
            .expect("a stored title");
        env.app.search.rebuild(None).await.expect("index");
        let (status, body, _) = env
            .call(Method::GET, "/api/v1/search?q=faraway", None)
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            body["items"].as_array().expect("items").len(),
            want,
            "{body}"
        );
    }
}

/// A job that acquisition left behind does not show.
#[tokio::test]
async fn off_lists_no_acquisition_jobs() {
    use moss_jobs::tasks::{NewJob, NewTask};

    for (env, want) in [(new_env().await, 1), (off().await, 0)] {
        let store = env.app.tasks.store();
        let job = NewJob {
            kind: "usenet-health".to_string(),
            key: "left".to_string(),
            ..NewJob::default()
        };
        // Its task is of a kind that nothing runs, so the job stays.
        let (job, _, _) = store
            .insert_job(&job, &[NewTask::new("test.none", "x")])
            .await
            .expect("insert job");
        store.cancel_job(&job.id).await.expect("cancel");
        for (path, list) in [
            ("/api/v1/jobs", "/items"),
            ("/api/v1/admin/dashboard?jobs=50", "/jobs/recent"),
        ] {
            let (status, body, _) = env.call(Method::GET, path, None).await;
            assert_eq!(status, 200, "{body}");
            let left = body
                .pointer(list)
                .and_then(Value::as_array)
                .expect("jobs")
                .iter()
                .filter(|job| job["kind"] == "usenet-health")
                .count();
            assert_eq!(left, want, "{path}: {body}");
        }
    }
}

/// The disk space for what plays from Usenet: a change of the
/// setting takes effect without a restart.
#[tokio::test]
async fn the_usenet_cache_follows_its_setting_at_once() {
    use moss_download::engine_usenet::DiskState;

    let env = new_env().await;
    let state = async || {
        env.app
            .usenet_runtime
            .idle_snapshot()
            .await
            .cache
            .disk
            .state
    };
    let set = async |bytes: Value| {
        let change = json!({"KOWNIP_ACQUISITION_USENET_CACHE_BYTES": bytes});
        env.call(Method::PATCH, "/api/v1/admin/config", Some(change))
            .await
            .0
    };
    assert_eq!(state().await, DiskState::Off);
    assert_eq!(set(json!(1 << 30)).await, 200);
    // `NoSpace` on a machine whose disk is nearly full.
    assert_ne!(state().await, DiskState::Off);
    // On the data folder's own disk: `usenet` in it may be a link to a share.
    let folder = std::path::Path::new(&env.app.config.data_dir).join("cache/usenet-articles");
    for _ in 0..200 {
        if folder.is_dir() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(folder.is_dir());
    assert_eq!(set(json!(-1)).await, 400);
    assert_ne!(state().await, DiskState::Off);
    assert_eq!(set(json!(0)).await, 200);
    assert_eq!(state().await, DiskState::Off);
}
