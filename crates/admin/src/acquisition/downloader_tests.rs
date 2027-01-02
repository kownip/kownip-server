//! The built-in downloaders, one per built-in client: the Clients list
//! (`GET /api/v1/admin/downloaders`), one downloader's live state
//! (`GET .../download-clients/{id}/live`) and its pause (`PUT`, `DELETE
//! .../download-clients/{id}/pause`), and the rules the client routes keep for
//! built-in clients (the mode is fixed, each mode takes its own fields, one
//! torrent client, account passwords kept). Usenet accounts are on a loopback
//! server or on hosts that end in `.invalid` with no connection kept open, so
//! nothing reaches outside.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

use super::downloader::{usenet_body, Followed};
use super::Handler;
use moss_acquisition::clients::model::Mode;
use moss_acquisition::clients::store::{Store, Stored};
use moss_acquisition::grab::{state as grab_state, GrabRecord, GrabStore};
use moss_acquisition::testing::{account as stored_account, keep_layout, usenet_client};
use moss_download::engine_torrent::{self, EngineOptions};
use moss_download::engine_usenet::{
    ArticleCounts, CacheSnapshot, DiskState, DiskStats, JobSnapshot, JobState, Level, Pause,
    ServerConnections, ServerSnapshot, ServerState, StoredLayout, UsenetRuntime, UsenetRuntimes,
    UsenetSnapshot, Warning,
};
use moss_download::usenet_testkit::{mkv, nzb_of, plain_layout, posted, LoopbackServer, ARTICLE};
use moss_download::{GrabSource, Verify};
use moss_platform::api;
use moss_platform::db::dbtest;
use moss_platform::identity::{with_user, User};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

const CLIENTS: &str = "/api/v1/admin/download-clients";
const DOWNLOADERS: &str = "/api/v1/admin/downloaders";
/// The longest a test waits for a downloader to do what it was asked.
const WITHIN: Duration = Duration::from_secs(30);

struct Env {
    db: dbtest::TestDb,
    folder: tempfile::TempDir,
    usenet: Arc<UsenetRuntimes>,
    grabs: GrabStore,
    app: axum::Router,
}

async fn env() -> Env {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let db = dbtest::open_test_db().await;
    let mut mux = api::Mux::new();
    Handler::new(
        Store::new(db.db().clone()),
        moss_acquisition::quality::Store::new(db.db().clone()),
        moss_acquisition::poll::PollWaker::default(),
    )
    .with_usenet(Arc::clone(&usenet))
    .routes(&mut mux);
    Env {
        grabs: GrabStore::new(db.db().clone()),
        app: mux.router(),
        usenet,
        folder,
        db,
    }
}

impl Env {
    /// `admin`: `None` is signed out, `Some(false)` a user who is not an
    /// administrator.
    async fn call(
        &self,
        method: Method,
        uri: &str,
        admin: Option<bool>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let mut request = request
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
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

    async fn admin(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call(method, uri, Some(true), body).await
    }

    /// Creates a client through the route; returns its body.
    async fn create(&self, body: Value) -> Value {
        let (status, created) = self.admin(Method::POST, CLIENTS, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created
    }

    /// Creates a client through the route; returns its id.
    async fn create_id(&self, body: Value) -> String {
        self.create(body).await["id"].as_str().unwrap().to_string()
    }

    async fn live(&self, id: &str) -> Value {
        let (status, body) = self.admin(Method::GET, &live_uri(id), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn downloaders(&self) -> Vec<Value> {
        let (status, body) = self.admin(Method::GET, DOWNLOADERS, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["items"].as_array().unwrap().clone()
    }

    /// The running downloader of client `id`.
    async fn runtime(&self, id: &str) -> Arc<UsenetRuntime> {
        self.usenet
            .get(id)
            .await
            .unwrap_or_else(|| panic!("the downloader of {id} runs"))
    }

    async fn grab(&self, id: &str, client: &str, item: &str, protocol: Protocol) {
        self.grabs
            .insert(&GrabRecord {
                title_check: None,
                custom_formats: Vec::new(),
                languages: Vec::new(),
                id: id.into(),
                client_id: Some(client.into()),
                client_name: "Client".into(),
                client_item_id: item.into(),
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
                created_at: Timestamp(1_700_000_000_000),
                updated_at: Timestamp(1_700_000_000_000),
                request_id: None,
                category: None,
            })
            .await
            .unwrap();
    }

    /// Fires each time a job of any downloader completes or fails.
    fn settled(&self) -> Arc<tokio::sync::Notify> {
        let settled = Arc::new(tokio::sync::Notify::new());
        let hook = Arc::clone(&settled);
        self.usenet.on_settled(move || hook.notify_one());
        settled
    }
}

fn client_uri(id: &str) -> String {
    format!("{CLIENTS}/{id}")
}

fn live_uri(id: &str) -> String {
    format!("{CLIENTS}/{id}/live")
}

fn pause_uri(id: &str) -> String {
    format!("{CLIENTS}/{id}/pause")
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

/// An account `name` on `host:port`, opening 4 connections.
fn account(name: &str, host: &str, port: u16) -> Value {
    json!({ "name": name, "host": host, "port": port, "connections": 4 })
}

/// [`account`] for an on-demand client: no connection kept open.
fn cold_account(name: &str, host: &str, port: u16) -> Value {
    let mut a = account(name, host, port);
    a["idle_connections"] = json!(0);
    a
}

/// A built-in Usenet client `name` in `mode` over `accounts`.
fn usenet(name: &str, mode: &str, accounts: Vec<Value>) -> Value {
    json!({ "name": name, "kind": "usenet", "mode": mode, "accounts": accounts })
}

/// A built-in Usenet client in download mode with one account that is never
/// reached (nothing downloads, and download mode keeps no connection open).
fn idle_usenet(name: &str) -> Value {
    usenet(name, "download", vec![account("Main", "news.invalid", 563)])
}

fn torrent(name: &str, mode: &str) -> Value {
    json!({ "name": name, "kind": "torrent", "mode": mode })
}

fn external(name: &str) -> Value {
    json!({ "name": name, "kind": "sabnzbd", "host": "sab.invalid", "port": 8080, "secret": "k" })
}

#[tokio::test]
async fn only_an_administrator_asks() {
    let env = env().await;
    let id = env.create_id(idle_usenet("News")).await;
    for (method, uri) in [
        (Method::GET, DOWNLOADERS.to_string()),
        (Method::GET, live_uri(&id)),
        (Method::PUT, pause_uri(&id)),
        (Method::DELETE, pause_uri(&id)),
    ] {
        let body = (method == Method::PUT).then(|| json!({}));
        let (status, _) = env.call(method.clone(), &uri, None, body.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let (status, _) = env.call(method.clone(), &uri, Some(false), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert!(env.runtime(&id).await.pause().is_none());
}

#[tokio::test]
async fn the_list_holds_the_built_in_clients_in_list_order_a_paused_one_paused_and_a_disabled_one_idle(
) {
    let env = env().await;
    env.create(external("Alpha")).await;
    let bravo = env.create_id(idle_usenet("Bravo")).await;
    let mut charlie = usenet(
        "Charlie",
        "on_demand",
        vec![cold_account("Main", "news.invalid", 563)],
    );
    charlie["enabled"] = json!(false);
    let charlie = env.create_id(charlie).await;
    let delta = env.create_id(torrent("Delta", "download")).await;
    let (status, body) = env
        .admin(Method::PUT, &pause_uri(&bravo), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let items = env.downloaders().await;
    let ids: Vec<&str> = items
        .iter()
        .map(|i| i["client_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [bravo.as_str(), charlie.as_str(), delta.as_str()]);
    let [bravo, charlie, delta] = items.as_slice() else {
        unreachable!()
    };
    assert_eq!(bravo["kind"], "usenet");
    assert_eq!(bravo["mode"], "download");
    assert_eq!(bravo["state"], "paused");
    assert_eq!(bravo["queue"], 0);
    assert_eq!(bravo["streams"], 0);
    assert_eq!(
        bravo["connections"],
        json!({"open": 0, "busy": 0, "limit": 4})
    );
    assert_eq!(bravo["error"], Value::Null);
    assert_eq!(charlie["kind"], "usenet");
    assert_eq!(charlie["mode"], "on_demand");
    assert_eq!(charlie["state"], "idle");
    assert_eq!(delta["kind"], "torrent");
    assert_eq!(delta["mode"], "download");
    assert_eq!(delta["connections"], Value::Null);
}

#[tokio::test]
async fn pausing_one_downloader_holds_it_and_leaves_the_other_running() {
    let env = env().await;
    let a = env.create_id(idle_usenet("A")).await;
    let b = env.create_id(idle_usenet("B")).await;

    let (status, body) = env
        .admin(Method::PUT, &pause_uri(&a), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"paused": true, "resume_at": null}));
    assert_eq!(env.runtime(&a).await.pause(), Some(Pause::Indefinite));
    assert_eq!(env.runtime(&b).await.pause(), None);
    let (_, client_a) = env.admin(Method::GET, &client_uri(&a), None).await;
    let (_, client_b) = env.admin(Method::GET, &client_uri(&b), None).await;
    assert_eq!(client_a["paused"], true);
    assert_eq!(client_b["paused"], false);

    let (status, body) = env.admin(Method::DELETE, &pause_uri(&a), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"paused": false, "resume_at": null}));
    assert_eq!(env.runtime(&a).await.pause(), None);
    assert_eq!(env.runtime(&b).await.pause(), None);
}

#[tokio::test]
async fn a_timed_pause_ends_when_it_says_and_is_reported() {
    let env = env().await;
    let id = env.create_id(idle_usenet("News")).await;
    let before = Timestamp::now().0;
    let (status, body) = env
        .admin(Method::PUT, &pause_uri(&id), Some(json!({"minutes": 60})))
        .await;
    let after = Timestamp::now().0;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], true);
    let resume = Timestamp::parse_rfc3339(body["resume_at"].as_str().unwrap()).unwrap();
    let hour = 3_600_000;
    assert!((before + hour..=after + hour).contains(&resume.0), "{body}");

    let Some(Pause::Until(at)) = env.runtime(&id).await.pause() else {
        panic!("a timed pause")
    };
    let at_ms = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert_eq!(at_ms, resume.0);
    let live = env.live(&id).await;
    assert_eq!(live["paused"], true);
    assert_eq!(live["resume_at"], body["resume_at"]);
}

#[tokio::test]
async fn a_speed_limit_saved_on_one_downloader_limits_it_alone() {
    let env = env().await;
    let a = env.create(idle_usenet("A")).await;
    let b = env.create_id(idle_usenet("B")).await;
    let id = a["id"].as_str().unwrap();

    let mut limited = idle_usenet("A");
    limited["accounts"][0]["id"] = a["accounts"][0]["id"].clone();
    limited["speed_limit_bytes_per_second"] = json!(5_000_000);
    let (status, body) = env.admin(Method::PUT, &client_uri(id), Some(limited)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["speed_limit_bytes_per_second"], 5_000_000);

    assert_eq!(env.runtime(id).await.speed_limit(), Some(5_000_000));
    assert_eq!(env.runtime(&b).await.speed_limit(), None);
    assert_eq!(
        env.live(id).await["speed_limit_bytes_per_second"],
        5_000_000
    );
    assert_eq!(
        env.live(&b).await["speed_limit_bytes_per_second"],
        Value::Null
    );
}

#[tokio::test]
async fn active_jobs_is_a_setting_of_each_usenet_downloader_in_download_mode() {
    let env = env().await;
    // Left out: 2.
    let created = env.create(idle_usenet("News")).await;
    assert_eq!(created["active_jobs"], "2");
    let id = created["id"].as_str().unwrap();

    let mut changed = idle_usenet("News");
    changed["accounts"][0]["id"] = created["accounts"][0]["id"].clone();
    for value in ["1", "2", "3", "4", "all"] {
        changed["active_jobs"] = json!(value);
        let (status, body) = env
            .admin(Method::PUT, &client_uri(id), Some(changed.clone()))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["active_jobs"], value);
    }
    for bad in ["5", "0", "none", ""] {
        changed["active_jobs"] = json!(bad);
        let (status, body) = env
            .admin(Method::PUT, &client_uri(id), Some(changed.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
        assert_eq!(code(&body), "invalid_download_client");
        assert_eq!(body["error"]["details"]["field"], "active_jobs");
        assert_eq!(
            body["error"]["details"]["allowed"],
            json!(["1", "2", "3", "4", "all"])
        );
    }

    // No other mode or kind has it.
    let accounts = vec![cold_account("Main", "news.invalid", 563)];
    let stream = usenet("Stream", "on_demand", accounts);
    let others = [
        (stream, "field_not_for_mode"),
        (torrent("Torrents", "download"), "invalid_download_client"),
        (external("SAB"), "invalid_download_client"),
    ];
    for (mut other, refusal) in others {
        let created = env.create(other.clone()).await;
        assert!(created.get("active_jobs").is_none(), "{created}");
        other["name"] = json!("Other");
        other["active_jobs"] = json!("2");
        let (_, body) = env.admin(Method::POST, CLIENTS, Some(other)).await;
        assert_eq!(code(&body), refusal, "{body}");
        assert_eq!(body["error"]["details"]["field"], "active_jobs");
    }
}

#[tokio::test]
async fn only_a_built_in_client_in_download_mode_pauses_and_only_a_built_in_one_is_live() {
    let env = env().await;
    let on_demand = env
        .create_id(usenet(
            "Stream",
            "on_demand",
            vec![cold_account("Main", "news.invalid", 563)],
        ))
        .await;
    let streaming_torrent = env.create_id(torrent("Torrents", "on_demand")).await;
    let sab = env.create_id(external("SAB")).await;

    for id in [&on_demand, &streaming_torrent, &sab] {
        let (status, body) = env
            .admin(Method::PUT, &pause_uri(id), Some(json!({})))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(code(&body), "not_pausable");
        let (status, body) = env.admin(Method::DELETE, &pause_uri(id), None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(code(&body), "not_pausable");
    }
    assert!(env.runtime(&on_demand).await.pause().is_none());

    let (status, body) = env.admin(Method::GET, &live_uri(&sab), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "not_builtin_client");

    for (method, uri, body) in [
        (Method::GET, live_uri("nope"), None),
        (Method::PUT, pause_uri("nope"), Some(json!({}))),
        (Method::DELETE, pause_uri("nope"), None),
    ] {
        let (status, answer) = env.admin(method.clone(), &uri, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {answer}");
    }
}

#[tokio::test]
async fn a_built_in_client_keeps_its_mode_and_takes_only_the_fields_of_it() {
    let env = env().await;
    let created = env.create(idle_usenet("News")).await;
    let id = created["id"].as_str().unwrap();
    let uri = client_uri(id);

    let mut changed = idle_usenet("News");
    changed["mode"] = json!("on_demand");
    let (status, body) = env.admin(Method::PUT, &uri, Some(changed)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(code(&body), "mode_fixed");

    // Fields of on-demand mode on a client in download mode, sent on a
    // replace or a create.
    for (field, value) in [("repair", json!("off")), ("on_unhealthy", json!("nothing"))] {
        let mut body = idle_usenet("News");
        body[field] = value;
        for (method, path) in [
            (Method::PUT, uri.clone()),
            (Method::POST, CLIENTS.to_string()),
        ] {
            let (status, refused) = env.admin(method.clone(), &path, Some(body.clone())).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{method} {field}: {refused}"
            );
            assert_eq!(code(&refused), "field_not_for_mode");
            assert_eq!(refused["error"]["details"]["field"], field);
        }
    }
    let mut kept_open = idle_usenet("News");
    kept_open["accounts"][0]["idle_connections"] = json!(1);
    let (status, refused) = env.admin(Method::PUT, &uri, Some(kept_open)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "field_not_for_mode");
    assert_eq!(
        refused["error"]["details"]["field"],
        "accounts.0.idle_connections"
    );

    // A speed limit on a client in on-demand mode.
    let mut limited = usenet(
        "Stream",
        "on_demand",
        vec![cold_account("Main", "news.invalid", 563)],
    );
    limited["speed_limit_bytes_per_second"] = json!(5_000_000);
    let (status, refused) = env.admin(Method::POST, CLIENTS, Some(limited)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "field_not_for_mode");
    assert_eq!(
        refused["error"]["details"]["field"],
        "speed_limit_bytes_per_second"
    );

    // Nothing refused was stored.
    let (_, stored) = env.admin(Method::GET, &uri, None).await;
    assert_eq!(stored, created);
    let (_, list) = env.admin(Method::GET, CLIENTS, None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
}

#[tokio::test]
async fn there_is_one_built_in_torrent_client_and_it_may_stream_on_demand() {
    let env = env().await;
    let created = env.create(torrent("Torrents", "on_demand")).await;
    assert_eq!(created["mode"], "on_demand");
    assert_eq!(created["kind"], "torrent");

    let (status, body) = env
        .admin(Method::POST, CLIENTS, Some(torrent("More", "download")))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "torrent_client_exists");
    let (_, list) = env.admin(Method::GET, CLIENTS, None).await;
    assert_eq!(list["items"], json!([created]));
}

/// An NNTP server that takes any login and sends each password it is given
/// to the receiver.
async fn password_server() -> (u16, mpsc::UnboundedReceiver<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                write.write_all(b"200 ready\r\n").await?;
                while let Some(line) = lines.next_line().await? {
                    let reply: &[u8] = if line.starts_with("AUTHINFO USER ") {
                        b"381 password\r\n"
                    } else if let Some(password) = line.strip_prefix("AUTHINFO PASS ") {
                        let _ = tx.send(password.to_string());
                        b"281 ok\r\n"
                    } else {
                        b"500 unknown\r\n"
                    };
                    write.write_all(reply).await?;
                }
                Ok::<_, std::io::Error>(())
            });
        }
    });
    (port, rx)
}

/// The next password `server` is given.
async fn next_password(server: &mut mpsc::UnboundedReceiver<String>) -> String {
    tokio::time::timeout(WITHIN, server.recv())
        .await
        .expect("a login")
        .expect("the server runs")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replace_keeps_a_password_left_out_and_removes_an_account_left_out() {
    let (port, mut logins) = password_server().await;
    let env = env().await;
    let mut main = account("Main", "127.0.0.1", port);
    main["username"] = json!("u");
    main["password"] = json!("s3cret");
    main["connections"] = json!(2);
    main["idle_connections"] = json!(1);
    let mut spare = cold_account("Spare", "spare.invalid", 563);
    spare["username"] = json!("v");
    spare["password"] = json!("other");
    spare["priority"] = json!(1);
    let created = env
        .create(usenet("News", "on_demand", vec![main.clone(), spare]))
        .await;
    assert_eq!(created["secret_set"], false);
    let accounts = created["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 2);
    assert!(
        accounts.iter().all(|a| a["password_set"] == true),
        "{created}"
    );
    assert!(
        accounts.iter().all(|a| a.get("password").is_none()),
        "{created}"
    );
    let id = created["id"].as_str().unwrap();
    let main_id = accounts[0]["id"].clone();
    // The downloader keeps a connection open to the account, logged in.
    assert_eq!(next_password(&mut logins).await, "s3cret");

    // Sent again with its id and no password, and one more connection; the
    // spare account is left out.
    let mut again = main;
    again.as_object_mut().unwrap().remove("password");
    again["id"] = main_id.clone();
    again["connections"] = json!(3);
    let (status, body) = env
        .admin(
            Method::PUT,
            &client_uri(id),
            Some(usenet("News", "on_demand", vec![again])),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let [kept] = body["accounts"].as_array().unwrap().as_slice() else {
        panic!("one account: {body}")
    };
    assert_eq!(kept["id"], main_id);
    assert_eq!(kept["password_set"], true);
    assert_eq!(kept["connections"], 3);
    let (_, stored) = env.admin(Method::GET, &client_uri(id), None).await;
    assert_eq!(stored["accounts"], body["accounts"]);

    // The downloader connects to the changed account with the kept password.
    assert_eq!(next_password(&mut logins).await, "s3cret");
    let servers = env.runtime(id).await.snapshot().await.servers;
    let ids: Vec<&str> = servers.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [main_id.as_str().unwrap()]);
}

/// The saved password of a Usenet account goes only to the host, port and
/// TLS setting it was saved with: a test or a replace that moves the account
/// needs the password sent again, and a password that is sent goes anywhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_account_password_goes_only_to_its_address() {
    let (home, mut home_logins) = password_server().await;
    let (elsewhere, mut elsewhere_logins) = password_server().await;
    let env = env().await;
    let mut main = cold_account("Main", "127.0.0.1", home);
    main["username"] = json!("u");
    main["password"] = json!("s3cret");
    let created = env
        .create(usenet("News", "on_demand", vec![main.clone()]))
        .await;
    let id = created["id"].as_str().unwrap();
    main["id"] = created["accounts"][0]["id"].clone();
    main.as_object_mut().unwrap().remove("password");
    let mut moved = main.clone();
    moved["port"] = json!(elsewhere);
    let test = |account: &Value| {
        let mut body = usenet("News", "on_demand", vec![account.clone()]);
        body["id"] = json!(id);
        env.admin(
            Method::POST,
            "/api/v1/admin/download-client-tests",
            Some(body),
        )
    };
    let refused = |status: StatusCode, body: &Value| {
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code(body), "secret_required", "{body}");
        assert_eq!(body["error"]["details"]["field"], "accounts.0.password");
    };

    let (status, body) = test(&moved).await;
    assert_eq!(
        elsewhere_logins.try_recv().ok(),
        None,
        "the password saved for port {home} went to port {elsewhere}: {body}"
    );
    refused(status, &body);

    let mut tls = main.clone();
    tls["use_tls"] = json!(true);
    let (status, body) = test(&tls).await;
    refused(status, &body);

    let (status, body) = env
        .admin(
            Method::PUT,
            &client_uri(id),
            Some(usenet("News", "on_demand", vec![moved.clone()])),
        )
        .await;
    refused(status, &body);
    let (_, stored) = env.admin(Method::GET, &client_uri(id), None).await;
    assert_eq!(stored["accounts"][0]["port"], home, "{stored}");
    assert_eq!(stored["accounts"][0]["password_set"], true, "{stored}");

    let (status, body) = test(&main).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(next_password(&mut home_logins).await, "s3cret");

    moved["password"] = json!("fresh");
    let (status, body) = test(&moved).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(next_password(&mut elsewhere_logins).await, "fresh");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_live_state_lists_every_account_in_priority_order_and_the_open_streams() {
    let data = mkv(4 * ARTICLE);
    let post = posted("live", "movie.mkv", &data, 1_700_000_000);
    let nntp = LoopbackServer::start(post.articles.clone()).await.unwrap();
    let port = nntp.addr().port();
    let env = env().await;
    let mut second = cold_account("Second", "127.0.0.1", port);
    second["priority"] = json!(1);
    let first = cold_account("First", "127.0.0.1", port);
    let mut off = cold_account("Off", "off.invalid", 563);
    off["priority"] = json!(2);
    off["enabled"] = json!(false);
    let id = env
        .create_id(usenet("News", "on_demand", vec![second, off, first]))
        .await;

    let live = env.live(&id).await;
    assert_eq!(live["kind"], "usenet");
    assert_eq!(live["client_id"], json!(id));
    assert_eq!(live["mode"], "on_demand");
    // On demand, a downloader has no pause and no speed limit.
    for field in ["paused", "resume_at", "speed_limit_bytes_per_second"] {
        assert!(live.get(field).is_none(), "{field}: {live}");
    }
    let accounts = live["accounts"].as_array().unwrap();
    let names: Vec<&str> = accounts
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["First", "Second", "Off"]);
    let priorities: Vec<u64> = accounts
        .iter()
        .map(|a| a["priority"].as_u64().unwrap())
        .collect();
    assert_eq!(priorities, [0, 1, 2]);
    assert_ne!(accounts[0]["state"], "disabled", "{live}");
    assert_ne!(accounts[1]["state"], "disabled", "{live}");
    assert_eq!(accounts[2]["state"], "disabled");
    assert_eq!(accounts[2]["host"], "off.invalid");
    assert_eq!(accounts[2]["connections"]["open"], 0);
    assert_eq!(live["streams"], json!([]));

    // A stream opened on the downloader is listed while it is open.
    let layout =
        StoredLayout::from_json(&plain_layout(&post.articles, data.len(), ARTICLE)).unwrap();
    keep_layout(
        env.db.db(),
        &env.usenet,
        "file-1",
        &layout,
        "movie.mkv",
        None,
        Some(&id),
    )
    .await;
    // A second reader of the file is the same entry, and the same one stream in
    // `activity`.
    let runtime = env.runtime(&id).await;
    let mut readers = Vec::new();
    for _ in 0..2 {
        readers.push(
            runtime
                .open_stream("file-1", layout.key(), "movie.mkv", None)
                .await
                .unwrap(),
        );
    }
    let live = env.live(&id).await;
    let [open] = live["streams"].as_array().unwrap().as_slice() else {
        panic!("one stream: {live}")
    };
    assert_eq!(open["file_id"], "file-1");
    assert_eq!(open["name"], "movie.mkv");
    assert_eq!(open["readers"], 2);
    assert!(open["opened_at"].is_string(), "{open}");
    assert_eq!(live["activity"]["streams"], 1);
    drop(readers);
    let live = env.live(&id).await;
    assert_eq!(live["streams"], json!([]));
    assert_eq!(live["activity"]["streams"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_usenet_downloader_lists_its_jobs_held_by_its_pause_and_what_it_counted() {
    let data = mkv(16 << 10 << 3);
    let post = posted("adm", "movie.mkv", &data, 1_700_000_000);
    let nntp = LoopbackServer::start(post.articles.clone()).await.unwrap();
    let nzb = nzb_of(&[post]);
    let env = env().await;
    let created = env
        .create(usenet(
            "News",
            "download",
            vec![account("Main", "127.0.0.1", nntp.addr().port())],
        ))
        .await;
    let id = created["id"].as_str().unwrap();
    let account_id = &created["accounts"][0]["id"];
    let runtime = env.runtime(id).await;
    let settled = env.settled();

    // Held by its pause, the job waits and asks the server nothing.
    let (status, body) = env
        .admin(Method::PUT, &pause_uri(id), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let job_id = runtime
        .engine()
        .add(&nzb, "The.Movie.2021", "kownip", false, Verify::Full)
        .unwrap();
    env.grab("grab-1", id, &job_id, Protocol::Usenet).await;
    runtime.wait_parked(1).await;

    let held = env.live(id).await;
    assert_eq!(held["paused"], true);
    assert_eq!(held["resume_at"], Value::Null);
    assert_eq!(held["speed_limit_bytes_per_second"], Value::Null);
    assert_eq!(held["rate_history"].as_array().unwrap().len(), 300);
    assert_eq!(held["working_folder"], json!(env.folder.path()));
    assert_eq!(held["activity"], json!({"streams": 0, "downloads": 0}));
    assert_eq!(held["cache"]["used_bytes"], 0);

    let [main] = held["accounts"].as_array().unwrap().as_slice() else {
        panic!("one account: {held}")
    };
    assert_eq!(&main["id"], account_id);
    assert_eq!(main["name"], "Main");
    assert_eq!(main["host"], "127.0.0.1");
    assert_eq!(main["port"], nntp.addr().port());
    assert_eq!(main["tls"], false);
    assert_eq!(main["priority"], 0);
    assert_eq!(main["state"], "idle");
    assert_eq!(main["connections"]["limit"], 4);
    assert_eq!(
        main["articles"],
        json!({"ok": 0, "missing": 0, "failed": 0})
    );
    assert_eq!(main["error"], Value::Null);

    let [job] = held["jobs"].as_array().unwrap().as_slice() else {
        panic!("one job: {held}")
    };
    assert_eq!(job["id"], json!(job_id));
    assert_eq!(job["grab_id"], "grab-1");
    assert_eq!(job["client_id"], json!(id));
    assert_eq!(job["name"], "The.Movie.2021");
    assert_eq!(job["category"], "kownip");
    assert_eq!(job["state"], "waiting");
    assert_eq!(job["step"], "Paused");
    assert_eq!(job["articles"], json!({"done": 0, "missing": 0}));
    assert_eq!(job["finished_at"], Value::Null);
    assert!(
        job["added_at"].as_str().is_some_and(|at| at.ends_with('Z')),
        "{job}"
    );
    let summary = env.downloaders().await;
    assert_eq!(summary[0]["state"], "paused");
    assert_eq!(summary[0]["queue"], 1);

    // Resumed, it downloads; the account counts the articles and the bytes.
    let (status, body) = env.admin(Method::DELETE, &pause_uri(id), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    tokio::time::timeout(WITHIN, settled.notified())
        .await
        .unwrap();
    let done = env.live(id).await;
    assert_eq!(done["paused"], false);
    let job = &done["jobs"][0];
    assert_eq!(job["state"], "completed");
    assert_eq!(job["articles"]["done"], 8);
    assert_eq!(job["remaining_bytes"], 0);
    assert_eq!(done["remaining_bytes"], 0);
    assert!(job["finished_at"].is_string(), "{job}");
    let main = &done["accounts"][0];
    assert!(main["articles"]["ok"].as_u64().unwrap() >= 8, "{main}");
    assert!(
        main["bytes"].as_u64().unwrap() >= data.len() as u64,
        "{main}"
    );
    // The history holds every byte the account delivered: the check's and the
    // download's.
    let bytes: u64 = done["rate_history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b.as_u64().unwrap())
        .sum();
    assert_eq!(bytes, main["bytes"].as_u64().unwrap());
    assert!(done["free_bytes"].as_u64().is_some_and(|free| free > 0));
}

/// Sonarr's job (the SABnzbd API) is in the downloader's list, marked, and an
/// administrator removes it there with what it wrote. kownip's own are not removed so:
/// the grab would stay and wait for a job that is gone.
#[tokio::test]
async fn an_administrator_removes_a_job_another_app_added() {
    let post = posted("out", "show.mkv", &mkv(2 * ARTICLE), 1_700_000_000);
    let nntp = LoopbackServer::start(post.articles.clone()).await.unwrap();
    let nzb = nzb_of(&[post]);
    let env = env().await;
    let provider = account("Main", "127.0.0.1", nntp.addr().port());
    let id = env
        .create_id(usenet("News", "download", vec![provider]))
        .await;
    let engine = Arc::clone(env.runtime(&id).await.engine());
    let settled = env.settled();
    let mut jobs = Vec::new();
    for (name, category) in [("Outside", "tv"), ("Own", "kownip"), ("Grabbed", "tv")] {
        let job = engine.add(&nzb, name, category, false, Verify::Full);
        jobs.push(job.unwrap());
        tokio::time::timeout(WITHIN, settled.notified())
            .await
            .unwrap();
    }
    env.grab("grab-1", &id, &jobs[2], Protocol::Usenet).await;
    let listed = |live: &Value| -> HashMap<String, bool> {
        let jobs = live["jobs"].as_array().unwrap().iter();
        jobs.map(|j| (j["name"].as_str().unwrap().into(), j["outside"] == true))
            .collect()
    };
    assert_eq!(
        listed(&env.live(&id).await),
        HashMap::from([
            ("Outside".into(), true),
            ("Own".into(), false),
            ("Grabbed".into(), false)
        ])
    );

    let uri = |client: &str, job: &str| format!("{CLIENTS}/{client}/jobs/{job}");
    let remove = |uri: String| async { env.admin(Method::DELETE, &{ uri }, None).await };
    for own in &jobs[1..] {
        let (status, body) = remove(uri(&id, own)).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::CONFLICT, "not_outside_job")
        );
    }
    let folder = env.folder.path().join("tv/Outside");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    let (status, _) = env
        .call(Method::DELETE, &uri(&id, &jobs[0]), Some(false), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(remove(uri(&id, &jobs[0])).await.0, StatusCode::NO_CONTENT);
    assert!(!folder.exists());
    assert_eq!(listed(&env.live(&id).await).len(), 2);
    for gone in [uri(&id, &jobs[0]), uri("nope", &jobs[1])] {
        assert_eq!(remove(gone).await.0, StatusCode::NOT_FOUND);
    }
}

/// A snapshot as the engine would give it, with one of each kind of thing to
/// map; its one account is `account`.
fn engine_snapshot(account: &str) -> UsenetSnapshot {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    UsenetSnapshot {
        paused: false,
        resume_at: None,
        speed_limit_bytes_per_second: None,
        rate_bytes_per_second: 1_000,
        rate_history: vec![0; 300],
        remaining_bytes: 5_000,
        eta_seconds: Some(5),
        working_folder: "/data/usenet".into(),
        free_bytes: None,
        streams: 2,
        open_streams: Vec::new(),
        downloads: 1,
        cache: CacheSnapshot {
            used_bytes: 1,
            capacity_bytes: 2,
            hits: 3,
            misses: 4,
            disk: DiskStats {
                state: DiskState::NoSpace,
                used_bytes: 5,
                limit_bytes: 6,
                hits: 7,
            },
        },
        servers: vec![ServerSnapshot {
            id: account.into(),
            host: "news.example".into(),
            port: 563,
            tls: true,
            username: "u".into(),
            priority: 0,
            state: ServerState::Error,
            connections: ServerConnections {
                open: 0,
                busy: 0,
                connecting: 1,
                limit: 8,
            },
            rate_bytes_per_second: 0,
            articles: ArticleCounts {
                ok: 5,
                missing: 6,
                failed: 7,
            },
            bytes: 8,
            error: Some("The server rejected the username or password: 481 no".into()),
            error_at: Some(at),
        }],
        jobs: vec![JobSnapshot {
            id: "j1".into(),
            name: "Job".into(),
            category: "kownip".into(),
            state: JobState::Failed,
            step: None,
            step_percent: None,
            total_bytes: Some(10),
            remaining_bytes: None,
            rate_bytes_per_second: None,
            eta_seconds: None,
            articles_done: 3,
            articles_missing: 1,
            message: Some("Missing articles".into()),
            disk_failed: false,
            added_at: at,
            finished_at: Some(at),
        }],
        warnings: vec![
            Warning {
                at,
                level: Level::Error,
                server: Some(account.into()),
                job: None,
                text: "The server rejected the username or password: 481 no".into(),
                repeats: 4,
            },
            Warning {
                at,
                level: Level::Warning,
                server: None,
                job: Some("j1".into()),
                text: "Job: Missing articles".into(),
                repeats: 1,
            },
        ],
    }
}

#[test]
fn the_engine_snapshot_is_shaped_for_the_page() {
    let mut primary = stored_account("acc-1", "news.example", 563, 8);
    primary.name = "Primary".into();
    let mut backup = stored_account("acc-2", "backup.example", 119, 4);
    backup.name = "Backup".into();
    backup.priority = 1;
    let client = Stored {
        id: "a".to_string(),
        settings: usenet_client("News", Mode::Download, vec![backup, primary]),
        secret: Secret::default(),
        secret_unreadable: false,
        created_at: Timestamp(0),
        updated_at: Timestamp(0),
    };
    let grabs = HashMap::from([(
        "j1".to_string(),
        Followed {
            grab_id: "g1".into(),
            client_id: Some("a".into()),
        },
    )]);
    let body = serde_json::to_value(usenet_body(
        &client,
        engine_snapshot("acc-1"),
        &grabs,
        &HashSet::new(),
    ))
    .unwrap();

    assert_eq!(body["kind"], "usenet");
    assert_eq!(body["client_id"], "a");
    assert_eq!(body["mode"], "download");
    assert_eq!(body["paused"], false);
    let [account, backup] = body["accounts"].as_array().unwrap().as_slice() else {
        panic!("{body}")
    };
    assert_eq!(account["id"], "acc-1");
    assert_eq!(account["name"], "Primary");
    assert_eq!(account["state"], "error");
    assert_eq!(account["connections"]["connecting"], 1);
    assert_eq!(
        account["articles"],
        json!({"ok": 5, "missing": 6, "failed": 7})
    );
    assert!(account["error"]
        .as_str()
        .unwrap()
        .starts_with("The server rejected"));
    assert!(account["error_at"]
        .as_str()
        .unwrap()
        .starts_with("2023-11-14T22:13:20"));
    // An enabled account the downloader has not installed yet is idle.
    assert_eq!(backup["id"], "acc-2");
    assert_eq!(backup["state"], "idle");
    assert_eq!(backup["host"], "backup.example");
    assert_eq!(backup["connections"]["limit"], 4);
    assert_eq!(body["activity"], json!({"streams": 2, "downloads": 1}));
    assert_eq!(
        body["cache"],
        json!({
            "used_bytes": 1, "capacity_bytes": 2, "hits": 3, "misses": 4,
            "disk": {"state": "no_space", "used_bytes": 5, "capacity_bytes": 6, "hits": 7},
        })
    );
    assert_eq!(body["free_bytes"], Value::Null);

    let job = &body["jobs"][0];
    assert_eq!(job["state"], "failed");
    assert_eq!(job["grab_id"], "g1");
    assert_eq!(job["message"], "Missing articles");
    assert_eq!(job["articles"], json!({"done": 3, "missing": 1}));

    // A warning names its account by id, and its job by id.
    let [error, warning] = body["warnings"].as_array().unwrap().as_slice() else {
        panic!("{body}")
    };
    assert_eq!(error["level"], "error");
    assert_eq!(error["account"], "acc-1");
    assert_eq!(error["repeats"], 4);
    assert_eq!(warning["level"], "warning");
    assert_eq!(warning["job"], "j1");
    assert_eq!(warning["account"], Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_torrent_downloader_lists_its_torrents_joined_to_their_grabs() {
    let folder: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    engine_torrent::configure(EngineOptions {
        folder: folder.path().to_path_buf(),
        ..Default::default()
    });
    let env = env().await;
    let id = env.create_id(torrent("Torrents", "download")).await;

    // A one-piece torrent with nothing to download it from.
    let mut info = b"d6:lengthi16384e4:name9:movie.mkv12:piece lengthi16384e6:pieces20:".to_vec();
    info.extend_from_slice(&[7; 20]);
    info.push(b'e');
    let mut file = b"d4:info".to_vec();
    file.extend_from_slice(&info);
    file.push(b'e');
    let engine = engine_torrent::engine().await.unwrap();
    let hash = engine
        .add(
            &GrabSource::File {
                file_name: "movie.torrent".into(),
                bytes: file,
            },
            "kownip",
            false,
        )
        .await
        .unwrap();
    env.grab("grab-t", &id, &hash.to_uppercase(), Protocol::Torrent)
        .await;

    let live = env.live(&id).await;
    assert_eq!(live["kind"], "torrent");
    assert_eq!(live["client_id"], json!(id));
    assert_eq!(live["paused"], false);
    let job = live["torrents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == json!(hash))
        .unwrap_or_else(|| panic!("{live}"));
    assert_eq!(job["grab_id"], "grab-t");
    assert_eq!(job["client_id"], json!(id));
    assert_eq!(job["name"], "movie.mkv");
    assert!(
        ["checking", "downloading", "failed"].contains(&job["state"].as_str().unwrap()),
        "{job}"
    );
    assert_eq!(job["total_bytes"], 16384);
    assert_eq!(job["peers"], 0);
    engine.remove(&hash, true).await.unwrap();
}
