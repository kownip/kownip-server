//! The `internal/server/search_test.go` tests, ported: online search through
//! the real server against the TMDB stand-in, admin search, and the user
//! settings registry in the in-app search.

use std::sync::Arc;

use serde_json::Value;

use moss_accounts::access;
use moss_accounts::auth;
use moss_accounts::preferences;
use moss_accounts::users;
use moss_admin::adminsearch;
use moss_catalog::Store;
use moss_platform::config;
use moss_platform::db::dbtest;
use moss_platform::metrics::Registry;
use moss_platform::registry;
use moss_search::{Online, OnlineProvider};

use super::tests::{from_deps, TestServer};
use super::Deps;

/// The user settings registry as search entries, as `internal/server`'s
/// `userSettingEntries` built them.
fn user_setting_entries() -> Vec<registry::Entry> {
    preferences::REGISTRY
        .iter()
        .map(|s| registry::Entry {
            kind: "setting".to_string(),
            name: s.name.to_string(),
            label: s.label.to_string(),
            description: s.description.to_string(),
            page: s.page.to_string(),
        })
        .collect()
}

/// The admin settings registry as search entries.
fn admin_setting_entries() -> Vec<registry::Entry> {
    moss_config::settings()
        .into_iter()
        .map(|s| registry::Entry {
            kind: "setting".to_string(),
            name: s.name,
            label: s.label,
            description: s.description,
            page: s.page,
        })
        .collect()
}

/// A server with a search index, the admin search box, and an online search
/// over `providers` when they are given (an empty list serves the route with no
/// provider configured), as the app composition mounts them.
async fn search_server(providers: Option<Vec<Arc<dyn OnlineProvider>>>) -> TestServer {
    let db = dbtest::open_test_db().await;
    let users = Arc::new(users::Service::new(users::Store::new(db.db().clone())));
    let access_service = Arc::new(access::Service::new(
        access::Store::new(db.db().clone()),
        Arc::clone(&users),
    ));
    let auth_service = Arc::new(auth::Service::new(
        Arc::clone(&users),
        auth::Config::new(
            config::DEFAULT_AUTH_SESSION_TTL,
            config::DEFAULT_AUTH_SESSION_MAX_AGE,
            false,
        ),
    ));
    let prefs = Arc::new(preferences::Handler::new(preferences::Store::new(
        db.db().clone(),
        None,
    )));
    let mut catalog = Store::new(db.db().clone());
    let index = Arc::new(moss_search::Index::new(db.db().clone()));
    index.ensure_schema().await.expect("search schema");
    catalog.set_indexer(Some(Arc::clone(&index) as Arc<dyn moss_catalog::Indexer>));
    let store = Arc::new(catalog);
    let scheduler = Arc::new(moss_jobs::tasks::Scheduler::new(
        Arc::new(moss_jobs::tasks::Store::new(db.db().clone())),
        moss_jobs::tasks::Options::default(),
    ));
    moss_search::tasks::register(&scheduler, &index).expect("register reindex");
    let access_trait = Arc::clone(&access_service) as Arc<dyn moss_platform::identity::Access>;
    let mut handler = moss_search::Handler::new(Arc::clone(&index))
        .with_access(Some(Arc::clone(&access_trait)))
        .with_titles(Arc::clone(&store) as Arc<dyn moss_search::Titles>)
        .with_settings(user_setting_entries())
        .with_admin_settings(admin_setting_entries());
    if let Some(providers) = providers {
        let online = Arc::new(Online::new(
            Arc::clone(&index),
            Arc::clone(&store) as Arc<dyn moss_search::OnlineStore>,
            providers,
            None,
        ));
        handler = handler.with_online(online);
    }
    let admin = adminsearch::Handler::new(moss_admin::adminsearch::Sources {
        settings: admin_setting_entries(),
        pages: adminsearch::pages(),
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
                        .map(|m| adminsearch::File {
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
                    as adminsearch::BoxFuture<'_, Result<Vec<adminsearch::File>, String>>
            }
        })),
        users: Some(Arc::new({
            let users = Arc::clone(&users);
            move || {
                let users = Arc::clone(&users);
                Box::pin(async move {
                    let list = users.list().await.map_err(|e| e.to_string())?;
                    Ok(list
                        .into_iter()
                        .map(|u| adminsearch::User {
                            id: u.id,
                            username: u.username,
                            display_name: u.display_name,
                            is_admin: u.is_admin,
                            disabled: u.disabled,
                        })
                        .collect())
                })
                    as adminsearch::BoxFuture<'static, Result<Vec<adminsearch::User>, String>>
            }
        })),
        jobs: None,
        library_name: Some(Arc::new({
            let store = Arc::clone(&store);
            move |id: &str| {
                let store = Arc::clone(&store);
                let id = id.to_string();
                Box::pin(async move {
                    match store.get_library(&id).await {
                        Ok(library) => library.name,
                        Err(_) => String::new(),
                    }
                }) as adminsearch::BoxFuture<'_, String>
            }
        })),
    });
    let passkeys_service = Arc::new(moss_accounts::passkeys::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::new(moss_accounts::signin::SignIn::fixed(&users, None, None)),
        Arc::new(moss_platform::timestamp::Timestamp::now),
    ));
    let login_codes_service = Arc::new(moss_accounts::logincodes::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::new(moss_platform::timestamp::Timestamp::now),
    ));
    let device_signin = Arc::new(moss_accounts::devicesignin::Service::new(
        db.db().clone(),
        Arc::clone(&users),
        Arc::clone(&auth_service),
        Arc::new(moss_platform::timestamp::Timestamp::now),
    ));
    let deps = Deps {
        passkeys: passkeys_service,
        login_codes: login_codes_service,
        device_signin,
        signin: Arc::new(moss_accounts::signin::SignIn::fixed(&users, None, None)),
        oidc_clients: Arc::new(moss_accounts::oidc::clients::Clients::new(
            db.db().clone(),
            Arc::new(moss_platform::timestamp::Timestamp::now),
        )),
        external: Arc::new(moss_accounts::external::Service::new(
            db.db().clone(),
            Arc::new(moss_accounts::signin::SignIn::fixed(&users, None, None)),
            Arc::clone(&users),
            Arc::new(moss_platform::timestamp::Timestamp::now),
        )),
        db: db.db().clone(),
        users: Arc::clone(&users),
        auth: auth_service,
        preferences: prefs,
        catalog: Some(Arc::clone(&store)),
        still_fetcher: None,
        scheduler: Some(Arc::clone(&scheduler)),
        metadata: None,
        search: Some(Arc::new(handler)),
        admin_search: Some(Arc::new(admin)),
        reindex: Some(Arc::new(crate::app::starters::Reindex(Arc::new(
            moss_search::Starter::new(scheduler),
        )))),
        strm: None,
        playback: None,
        playback_sessions: None,
        progress: None,
        activity: None,
        video: None,
        downloads: None,
        saves: None,
        exports: None,
        sabnzbd: None,
        access: Some(access_service),
        data_dir: String::new(),
        web_dir: String::new(),
        server_name: Arc::new(String::new) as Arc<dyn Fn() -> String + Send + Sync>,
        server_id: "0123456789abcdef0123456789abcdef".to_string(),
        server_key: Arc::new(
            moss_platform::server_key::ServerKey::from_seed(&moss_platform::secrets::Secret::new(
                "00".repeat(32),
            ))
            .expect("server key"),
        ),
        local_urls: Arc::new(|| vec!["http://192.168.1.10:23976".to_string()]),
        started_at: moss_platform::timestamp::Timestamp::now(),
        metadata_providers: Arc::new(Vec::new),
        memory: None,
        settings: None,
        restart: None,
        metrics_history: None,
        fs: false,
        schedules: None,
        hardware_source: None,
        streams_source: None,
        streams_positions: None,
        watching_source: None,
        insights_live: None,
        useradmin: false,
        watch_party: None,
        accessadmin: false,
        libraries_busy: None,
        libraries_invalidator: None,
        library_scan_schedule: None,
        diagnostics: None,
        segments: None,
        attributions: Vec::new(),
        acquisition: None,
        background: moss_platform::background::Background::new(),
        issues: None,
        version: "test".to_string(),
        metrics: Arc::new(Registry::new()),
        tls: Arc::default(),
        trusted_proxies: Arc::new(moss_platform::http::client_addr::TrustedProxies::from_text(
            moss_platform::http::client_addr::DEFAULT_TRUSTED_PROXIES,
        )),
        scrape_access: Arc::new(moss_platform::metrics::scrape::ScrapeAccess::new(
            moss_platform::secrets::Secret::default(),
        )),
    };
    from_deps(deps, users, db)
}

fn items(body: &Value) -> Vec<Value> {
    body["items"].as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn app_search_finds_server_settings_for_an_admin_only() {
    let server = search_server(None).await;
    server.create_user("bob", false).await;
    let root = server.create_user("root", true).await;
    let admin = server.token(&root.username).await;
    let bob = server.token("bob").await;

    let ids = |body: &serde_json::Value| -> Vec<String> {
        items(body)
            .iter()
            .filter(|h| h["kind"] == "setting")
            .map(|h| h["id"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let find = |token: &str, q: &str| {
        let path = format!("/api/v1/search?kind=setting&limit=50&q={q}");
        let server = &server;
        let token = token.to_string();
        async move { server.get(&path, Some(&token)).await.json() }
    };

    // One query finds a user key and a server key for an admin.
    let body = find(&admin, "playback").await;
    let got = ids(&body);
    assert!(
        got.iter()
            .any(|id| id.starts_with("user.settings.playback.")),
        "admin playback = {got:?}"
    );
    assert!(
        got.iter()
            .any(|id| id.starts_with("admin.settings.playback.")),
        "admin playback = {got:?}"
    );
    let hit = items(&body)
        .into_iter()
        .find(|h| h["id"].as_str().is_some_and(|id| id.starts_with("admin.")))
        .expect("a server hit");
    assert!(
        hit["subtitle"]
            .as_str()
            .unwrap_or("")
            .starts_with("Server settings"),
        "scope in the subtitle: {hit}"
    );

    // A non-admin gets no server key, for any form of the query.
    for q in [
        "playback",
        "playback.",
        "admin.",
        "KOWNIP_PLAYBACK_LINK_TTL",
    ] {
        let got = ids(&find(&bob, q).await);
        assert!(
            got.iter().all(|id| id.starts_with("user.")),
            "bob {q:?} = {got:?}"
        );
    }

    // Area, trailing dot, scope and the product prefix.
    let got = ids(&find(&admin, "playback.").await);
    assert!(
        got.iter().all(|id| registry::area_of(id) == "playback") && got.len() > 1,
        "playback. = {got:?}"
    );
    let got = ids(&find(&admin, "user.").await);
    assert!(
        !got.is_empty() && got.iter().all(|id| id.starts_with("user.")),
        "user. = {got:?}"
    );
    let a = ids(&find(&admin, "KOWNIP_PLAYBACK_LINK_TTL").await);
    let b = ids(&find(&admin, "playback%20link%20ttl").await);
    assert!(a == b && !a.is_empty(), "env form {a:?} vs words {b:?}");
    // A typo is allowed after the area, not in it.
    let got = ids(&find(&admin, "playback.langauge").await);
    assert!(
        got.contains(&"user.settings.playback.audio_language".to_string()),
        "typo after the area = {got:?}"
    );
    assert!(ids(&find(&admin, "playbak.language").await).is_empty());
}
