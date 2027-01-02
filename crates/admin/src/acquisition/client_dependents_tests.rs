//! The admin download-client routes over the dependents fixture of
//! moss-acquisition: the dependents counts, the `dependents` rules of a
//! delete and a change, the redownload job they start, and what a delete
//! does to the deleted client's downloader, its stream files and the other
//! downloaders.

use std::ops::Deref;
use std::sync::Arc;

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use moss_acquisition::client_redownload::Plan;
use moss_acquisition::clients::model::ClientSettings;
use moss_acquisition::clients::store::Store as ClientStore;
use moss_acquisition::grab::{state as grab_state, GrabRecord, GrabStore};
use moss_acquisition::testing::client_dependents::{
    self as fixture, settings, torrent_stream, usenet_stream, NOW,
};
use moss_acquisition::usenet_health::Owner;
use moss_catalog::{history, OWNER_MOVIE};
use moss_download::engine_usenet::UsenetRuntimes;
use moss_platform::api;
use moss_platform::identity::{with_user, User};
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;
use moss_vodengine::storage::stream::OnDemand;

/// The fixture with the admin download-client routes and the Usenet downloaders.
struct Env {
    env: fixture::Env,
    _folder: tempfile::TempDir,
    usenet: Arc<UsenetRuntimes>,
    app: axum::Router,
}

impl Deref for Env {
    type Target = fixture::Env;

    fn deref(&self) -> &fixture::Env {
        &self.env
    }
}

async fn env() -> Env {
    let env = fixture::env().await;
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let mut mux = api::Mux::new();
    super::Handler::new(
        ClientStore::new(env.db.db().clone()),
        moss_acquisition::quality::Store::new(env.db.db().clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .with_scheduler(Arc::clone(&env.scheduler))
    .with_usenet(Arc::clone(&usenet))
    .routes(&mut mux);
    Env {
        env,
        _folder: folder,
        usenet,
        app: mux.router(),
    }
}

impl Env {
    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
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
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, value)
    }

    async fn create_client(&self, s: &ClientSettings) -> String {
        let (status, created) = self
            .call(
                Method::POST,
                "/api/v1/admin/download-clients",
                Some(input_body(s)),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["id"].as_str().unwrap().to_string()
    }
}

/// `s` with no connection kept open, so no provider is ever reached.
fn no_idle(mut s: ClientSettings) -> ClientSettings {
    for account in &mut s.accounts {
        account.idle_connections = Some(0);
    }
    s
}

/// The create or replace body of `s`; every password is `p`. Accounts are sent
/// without an id, as new ones.
fn input_body(s: &ClientSettings) -> Value {
    let mut body = json!({
        "name": s.name,
        "kind": s.kind,
        "category": s.category,
        "priority": s.priority,
        "enabled": s.enabled,
    });
    match s.builtin_mode() {
        Some(mode) => body["mode"] = json!(mode),
        None => {
            body["host"] = json!(s.host);
            body["port"] = json!(s.port);
            body["username"] = json!(s.username);
            body["secret"] = json!("p");
        }
    }
    if !s.accounts.is_empty() {
        body["accounts"] = s
            .accounts
            .iter()
            .map(|a| {
                json!({
                    "name": a.name,
                    "host": a.host,
                    "port": a.port,
                    "username": a.username,
                    "password": "p",
                    "connections": a.connections,
                    "idle_connections": a.idle_connections,
                    "priority": a.priority,
                    "enabled": a.enabled,
                })
            })
            .collect();
    }
    body
}

/// The ids of the Usenet downloaders that run, sorted.
async fn running(usenet: &UsenetRuntimes) -> Vec<String> {
    let mut ids = usenet.ids().await;
    ids.sort();
    ids
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

fn grab(id: &str, client: &str, protocol: Protocol) -> GrabRecord {
    GrabRecord {
        title_check: None,
        custom_formats: Vec::new(),
        languages: Vec::new(),
        id: id.into(),
        client_id: Some(client.into()),
        client_name: "Client".into(),
        client_item_id: id.into(),
        protocol,
        indexer_id: None,
        release_title: "Release".into(),
        guid: id.into(),
        info_hash: None,
        info_url: None,
        size: None,
        quality: None,
        target: None,
        state: grab_state::DOWNLOADING.into(),
        message: None,
        created_at: Timestamp(NOW),
        updated_at: Timestamp(NOW),
        request_id: None,
        category: None,
    }
}

// ---- the admin routes ----

#[tokio::test]
async fn redownload_removes_the_files_writes_history_and_searches() {
    let env = env().await;
    let a = no_idle(settings("A", "usenet", "news-a.invalid", "ua"));
    env.client("a", &a).await;
    let watched = env.movie("Watched", true).await;
    let ignored = env.movie("Ignored", false).await;
    let one = env
        .file(OWNER_MOVIE, &watched.id, "w1", Some(usenet_stream("1.mkv")))
        .await;
    let two = env
        .file(OWNER_MOVIE, &watched.id, "w2", Some(usenet_stream("2.mkv")))
        .await;
    let three = env
        .file(OWNER_MOVIE, &ignored.id, "i1", Some(usenet_stream("3.mkv")))
        .await;

    let (status, body) = env
        .call(
            Method::DELETE,
            "/api/v1/admin/download-clients/a?dependents=redownload",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(env.clients.get_client("a").await.is_err());
    // The job got the files listed before the delete.
    let plan = env.plan().await.expect("a redownload job");
    let mut want = vec![one.clone(), two.clone(), three.clone()];
    want.sort();
    assert_eq!(
        plan,
        Plan {
            client_id: "a".into(),
            files: want
        }
    );

    let report = env.redownload.run(&plan).await.unwrap();
    assert_eq!(
        (report.files, report.removed, report.failed, report.searched),
        (3, 3, 0, 1)
    );
    for id in [&one, &two, &three] {
        assert!(!env.live(id).await, "{id}");
    }
    assert!(env.sources().await.is_empty());
    // One search for the monitored film; none for the other.
    assert_eq!(
        *env.searches.0.lock().unwrap(),
        vec![Owner::Movie(watched.id.clone())]
    );
    // One history event per file.
    let events = history::page(env.db.db(), "movie", &watched.id, None, None, 100)
        .await
        .unwrap();
    let removed: Vec<_> = events
        .iter()
        .filter(|r| r.event == history::event::SOURCE_REMOVED)
        .collect();
    assert_eq!(removed.len(), 2);
    assert_eq!(removed[0].data["removed"], true);
    // No blocklist: the release was fine.
    assert!(
        moss_acquisition::blocklist::Blocklist::new(env.db.db().clone())
            .list()
            .await
            .unwrap()
            .is_empty()
    );

    // A second run finds nothing live and does nothing.
    let again = env.redownload.run(&plan).await.unwrap();
    assert_eq!((again.removed, again.searched), (0, 0));
}

#[tokio::test]
async fn deleting_one_of_two_usenet_clients_with_different_providers_needs_no_dependents() {
    let env = env().await;
    let a = no_idle(settings("A", "usenet", "news-a.invalid", "ua"));
    let b = no_idle(settings("B", "usenet", "news-b.invalid", "ub"));
    let id_a = env.create_client(&a).await;
    let id_b = env.create_client(&b).await;
    let mut both = vec![id_a.clone(), id_b.clone()];
    both.sort();
    assert_eq!(running(&env.usenet).await, both);

    let movie = env.movie("Film", true).await;
    let file = env
        .file(OWNER_MOVIE, &movie.id, "f1", Some(usenet_stream("1.mkv")))
        .await;
    GrabStore::new(env.db.db().clone())
        .insert(&grab("g1", &id_a, Protocol::Usenet))
        .await
        .unwrap();

    // Deleting A while B exists counts 0 dependents (including open_grabs) and succeeds without `?dependents=`.
    let (status, counts) = env
        .call(
            Method::GET,
            &format!("/api/v1/admin/download-clients/{id_a}/dependents"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{counts}");
    assert_eq!(
        counts,
        json!({ "files": 0, "episodes": 0, "movies": 0, "open_grabs": 0 })
    );

    let (status, body) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/download-clients/{id_a}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(env.live(&file).await);
    assert!(env.plan().await.is_none());

    // B's downloader alone runs.
    assert_eq!(running(&env.usenet).await, vec![id_b.clone()]);

    // Now B is the last Usenet client: deleting it reports the file and requires `?dependents=`.
    let (status, counts) = env
        .call(
            Method::GET,
            &format!("/api/v1/admin/download-clients/{id_b}/dependents"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{counts}");
    assert_eq!(
        counts,
        json!({ "files": 1, "episodes": 0, "movies": 1, "open_grabs": 0 })
    );
    let (status, conflict) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/download-clients/{id_b}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(code(&conflict), "client_has_dependents");
    assert_eq!(conflict["error"]["details"]["files"], 1);
    assert!(env.clients.get_client(&id_b).await.is_ok());

    let (status, body) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/download-clients/{id_b}?dependents=keep"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(running(&env.usenet).await.is_empty());
    assert!(env.live(&file).await);
}

#[tokio::test]
async fn changing_the_only_usenet_clients_account_needs_no_choice_but_disabling_it_does() {
    let env = env().await;
    let a = no_idle(settings("A", "usenet", "news-a.invalid", "ua"));
    let id = env.create_client(&a).await;
    let movie = env.movie("Film", true).await;
    let file = env
        .file(OWNER_MOVIE, &movie.id, "f1", Some(usenet_stream("1.mkv")))
        .await;
    let uri = format!("/api/v1/admin/download-clients/{id}");

    // Moving the only Usenet client's account (host, port, username,
    // connections) needs no `?dependents=`; its downloader takes the new one.
    let mut moved = a.clone();
    let account = &mut moved.accounts[0];
    account.host = "news-b.invalid".into();
    account.port = 119;
    account.username = "ub".into();
    account.connections = 12;
    let (status, answer) = env.call(Method::PUT, &uri, Some(input_body(&moved))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accounts"][0]["host"], "news-b.invalid");
    let runtime = env.usenet.get(&id).await.expect("the downloader runs");
    let servers: Vec<_> = runtime
        .snapshot()
        .await
        .servers
        .into_iter()
        .map(|s| (s.host, s.port, s.username, s.connections.limit))
        .collect();
    assert_eq!(
        servers,
        [("news-b.invalid".to_string(), 119, "ub".to_string(), 12)]
    );

    // Disabling the only enabled Usenet client removes the Usenet source and requires `?dependents=`.
    let mut disabled = moved.clone();
    disabled.enabled = false;
    let (status, answer) = env
        .call(Method::PUT, &uri, Some(input_body(&disabled)))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(code(&answer), "client_has_dependents");
    assert_eq!(answer["error"]["details"]["files"], 1);
    assert!(env.clients.get_client(&id).await.unwrap().settings.enabled);

    // A built-in client cannot become another kind, whatever its files.
    let sab = settings("S", "sabnzbd", "sab.invalid", "");
    let (status, answer) = env.call(Method::PUT, &uri, Some(input_body(&sab))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(code(&answer), "mode_fixed");
    assert_eq!(
        env.clients.get_client(&id).await.unwrap().settings.kind,
        "usenet"
    );

    // Disabled with a redownload, its downloader stops.
    let (status, answer) = env
        .call(
            Method::PUT,
            &format!("{uri}?dependents=redownload"),
            Some(input_body(&disabled)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["enabled"], false);
    assert!(env.usenet.get(&id).await.is_none());
    assert_eq!(env.plan().await.map(|p| p.files), Some(vec![file]));
}

#[tokio::test]
async fn deleting_an_on_demand_usenet_client_moves_its_stream_files_and_removes_its_downloader() {
    let env = env().await;
    let a = no_idle(settings("A", "usenet", "news-a.invalid", "ua"));
    let mut b = no_idle(settings("B", "usenet", "news-b.invalid", "ub"));
    b.priority = 2;
    let id_a = env.create_client(&a).await;
    let id_b = env.create_client(&b).await;
    let movie = env.movie("Film", true).await;
    let stream = OnDemand::Usenet {
        file_id: String::new(),
        layout_key: "0123456789abcdef01234567".into(),
        size: 10,
        name: "1.mkv".into(),
        job: None,
        client: Some(id_a.clone()),
    };
    let file = env.file(OWNER_MOVIE, &movie.id, "f1", Some(stream)).await;
    assert!(env.usenet.get(&id_a).await.is_some(), "A's downloader runs");
    // A job A saved: its folder goes with A.
    let jobs = env
        .usenet
        .folder()
        .join(".jobs")
        .join(moss_download::engine_usenet::safe(&id_a));
    std::fs::create_dir_all(&jobs).unwrap();
    std::fs::write(jobs.join("job.json"), b"{}").unwrap();

    let (status, body) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/download-clients/{id_a}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let served = moss_vodengine::storage::stream_sources::get(env.db.db(), &file)
        .await
        .unwrap()
        .expect("the file stays on demand");
    assert_eq!(served.client(), Some(id_b.as_str()));
    assert!(env.live(&file).await);
    assert!(env.usenet.get(&id_a).await.is_none());
    assert_eq!(running(&env.usenet).await, vec![id_b]);
    assert!(!jobs.exists(), "{jobs:?}");
    assert!(env.plan().await.is_none());
}

#[tokio::test]
async fn torrent_client_dependents_rule_stays_unchanged() {
    let env = env().await;
    let t = settings("Torrent", "torrent", "", "");
    let id = env.create_client(&t).await;
    let movie = env.movie("Film", true).await;
    let torrent_file = env
        .file(OWNER_MOVIE, &movie.id, "t1", Some(torrent_stream("1.mkv")))
        .await;
    // Usenet files do not count toward a torrent client's dependents.
    env.file(OWNER_MOVIE, &movie.id, "u1", Some(usenet_stream("2.mkv")))
        .await;
    let uri = format!("/api/v1/admin/download-clients/{id}");

    let (status, counts) = env
        .call(Method::GET, &format!("{uri}/dependents"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{counts}");
    assert_eq!(
        counts,
        json!({ "files": 1, "episodes": 0, "movies": 1, "open_grabs": 0 })
    );

    let (status, conflict) = env.call(Method::DELETE, &uri, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(code(&conflict), "client_has_dependents");

    // A built-in client cannot become another kind.
    let mut qbit = settings("Q", "qbittorrent", "qbit.invalid", "u");
    qbit.port = 8080;
    let (status, refused) = env.call(Method::PUT, &uri, Some(input_body(&qbit))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "mode_fixed");

    let (status, body) = env
        .call(
            Method::DELETE,
            &format!("{uri}?dependents=redownload"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(env.plan().await.map(|p| p.files), Some(vec![torrent_file]));
}
