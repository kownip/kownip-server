//! NZBGet, Transmission, Deluge and blackhole adapter tests against fake
//! servers and temporary folders.

use std::time::Duration;

use base64::Engine as _;
use http::StatusCode;
use serde_json::{json, Value};

use super::*;
use kownip_mocks::http::{ok, FakeHttp, Reply, Seen};

const HASH: &str = "0123456789abcdef0123456789abcdef01234567";
const TORRENT: &[u8] = b"d8:announce3:url4:infod4:name4:file6:lengthi5eee";

fn connection(port: u16, username: &str, secret: &str) -> Connection {
    Connection {
        host: "127.0.0.1".into(),
        port,
        tls: false,
        url_base: String::new(),
        username: username.into(),
        secret: secret.into(),
        category: String::new(),
        ..Connection::default()
    }
}

fn body(seen: &Seen) -> Value {
    serde_json::from_slice(&seen.body).unwrap_or(Value::Null)
}

fn rpc(result: Value) -> Reply {
    ok(json!({ "result": result, "error": null, "id": 1 }).to_string())
}

fn file_grab() -> Grab {
    Grab {
        name: "The.Movie.2021".into(),
        source: GrabSource::File {
            file_name: "The.Movie.2021.nzb".into(),
            bytes: b"<nzb/>".to_vec(),
        },
        info_hash: None,
    }
}

// --- NZBGet ----------------------------------------------------------------

fn nzbget(seen: &Seen) -> Reply {
    let auth = seen
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let want = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("nzbget:secret")
    );
    if auth != want {
        return (StatusCode::UNAUTHORIZED, vec![], String::new());
    }
    let b = body(seen);
    match b["method"].as_str().unwrap_or("") {
        "version" => rpc(json!("21.1")),
        "config" => rpc(json!([
            {"Name": "MainDir", "Value": "/data"},
            {"Name": "DestDir", "Value": "${MainDir}/complete"},
            {"Name": "Category1.Name", "Value": "tv"},
            {"Name": "Category1.DestDir", "Value": "/tv"},
            {"Name": "Category2.Name", "Value": "kownip"},
            {"Name": "Category2.DestDir", "Value": ""},
        ])),
        "append" => {
            if b["params"][2] == "kownip" {
                rpc(json!(42))
            } else {
                rpc(json!(0))
            }
        }
        "listgroups" => rpc(json!([
            {"NZBID": 1, "NZBName": "Active", "Category": "kownip", "Status": "DOWNLOADING",
             "FileSizeLo": 1000, "FileSizeHi": 0, "RemainingSizeLo": 400, "RemainingSizeHi": 0},
            {"NZBID": 5, "NZBName": "Waiting", "Category": "kownip", "Status": "QUEUED", "FileSizeMB": 1},
            {"NZBID": 9, "NZBName": "Other", "Category": "tv", "Status": "DOWNLOADING"},
        ])),
        "history" => rpc(json!([
            {"NZBID": 2, "Name": "Done", "Category": "kownip", "Status": "SUCCESS/ALL",
             "FileSizeLo": 2000, "FileSizeHi": 0, "DestDir": "/data/inter/Done", "FinalDir": "/data/complete/Done"},
            {"NZBID": 3, "Name": "Broken", "Category": "kownip", "Status": "FAILURE/PAR", "DestDir": "/x"},
        ])),
        "editqueue" => match b["params"][2][0].as_i64() {
            // Group 404 is not in the queue: NZBGet answers false.
            Some(404) => rpc(json!(false)),
            _ => rpc(json!(true)),
        },
        _ => ok(json!({"error": {"code": 1, "message": "Invalid procedure"}}).to_string()),
    }
}

#[tokio::test]
async fn nzbget_test_add_items_and_remove() {
    let fake = FakeHttp::start(nzbget).await;
    let client = build(
        ClientKind::Nzbget,
        connection(fake.port, "nzbget", "secret"),
        http_client(),
    );
    let status = client.test().await.unwrap();
    assert_eq!(status.version, "21.1");
    assert_eq!(
        status.output_dirs,
        ["/data/complete"],
        "no category folder: the main one"
    );

    assert_eq!(client.add(&file_grab()).await.unwrap(), "42");
    let append = fake
        .seen()
        .into_iter()
        .find(|s| body(s)["method"] == "append")
        .unwrap();
    let params = &body(&append)["params"];
    assert_eq!(params[0], "The.Movie.2021.nzb");
    assert_eq!(
        params[1],
        base64::engine::general_purpose::STANDARD.encode(b"<nzb/>")
    );

    let items = client.items().await.unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["1", "5", "2", "3"]);
    assert_eq!(items[0].status, ItemStatus::Downloading);
    assert_eq!(items[0].total_bytes, Some(1000));
    assert_eq!(items[0].remaining_bytes, Some(400));
    assert_eq!(items[1].status, ItemStatus::Queued);
    assert_eq!(items[1].total_bytes, Some(1024 * 1024));
    assert_eq!(items[2].status, ItemStatus::Completed);
    assert_eq!(items[2].output_path.as_deref(), Some("/data/complete/Done"));
    assert_eq!(items[3].status, ItemStatus::Failed);
    assert!(items[3].message.as_deref().unwrap().contains("FAILURE/PAR"));

    client.remove("2", true).await.unwrap();
    let edits: Vec<Value> = fake
        .seen()
        .iter()
        .map(body)
        .filter(|b| b["method"] == "editqueue")
        .collect();
    assert_eq!(edits[0]["params"], json!(["GroupFinalDelete", "", [2]]));
    assert_eq!(edits[1]["params"], json!(["HistoryFinalDelete", "", [2]]));

    let wrong = build(
        ClientKind::Nzbget,
        connection(fake.port, "nzbget", "nope"),
        http_client(),
    );
    assert_eq!(wrong.test().await, Err(Error::Auth));
}

// --- Transmission ------------------------------------------------------------

fn transmission(seen: &Seen) -> Reply {
    if seen.path != "/transmission/rpc" {
        return (StatusCode::NOT_FOUND, vec![], String::new());
    }
    if seen
        .headers
        .get("x-transmission-session-id")
        .and_then(|v| v.to_str().ok())
        != Some("s1")
    {
        return (
            StatusCode::CONFLICT,
            vec![("X-Transmission-Session-Id", "s1".into())],
            String::new(),
        );
    }
    let b = body(seen);
    let reply =
        |arguments: Value| ok(json!({"result": "success", "arguments": arguments}).to_string());
    match b["method"].as_str().unwrap_or("") {
        "session-get" => {
            reply(json!({"version": "4.0.5 (a6fe2a64aa)", "download-dir": "/downloads/"}))
        }
        "torrent-add" => {
            if b["arguments"]["download-dir"] != "/downloads/kownip" {
                return ok(json!({"result": "wrong folder"}).to_string());
            }
            reply(
                json!({"torrent-added": {"hashString": HASH.to_uppercase(), "id": 1, "name": "x"}}),
            )
        }
        "torrent-get" => reply(json!({"torrents": [
            {"hashString": HASH, "name": "Active", "downloadDir": "/downloads/kownip", "status": 4,
             "totalSize": 100, "leftUntilDone": 40, "eta": 30, "error": 0, "percentDone": 0.6},
            {"hashString": "b", "name": "Seeding", "downloadDir": "/downloads/kownip", "status": 6,
             "totalSize": 100, "leftUntilDone": 0, "eta": -1, "error": 0, "percentDone": 1.0},
            {"hashString": "c", "name": "Stopped", "downloadDir": "/downloads/kownip/", "status": 0,
             "percentDone": 1.0, "error": 0},
            {"hashString": "d", "name": "Held", "downloadDir": "/downloads/kownip", "status": 0,
             "percentDone": 0.2, "error": 0},
            {"hashString": "e", "name": "Broken", "downloadDir": "/downloads/kownip", "status": 4,
             "percentDone": 0.2, "error": 3, "errorString": "No data found"},
            {"hashString": "f", "name": "Other", "downloadDir": "/downloads/tv", "status": 4},
        ]})),
        "torrent-remove" => reply(json!({})),
        "torrent-stop" | "torrent-start" => reply(json!({})),
        _ => ok(json!({"result": "method name not recognized"}).to_string()),
    }
}

#[tokio::test]
async fn transmission_handshake_add_items_and_remove() {
    let fake = FakeHttp::start(transmission).await;
    let client = build(
        ClientKind::Transmission,
        connection(fake.port, "", ""),
        http_client(),
    );
    let status = client.test().await.unwrap();
    assert_eq!(status.version, "4.0.5 (a6fe2a64aa)");
    assert_eq!(status.output_dirs, ["/downloads/kownip"]);
    assert_eq!(fake.seen()[0].method, http::Method::POST);
    assert!(
        fake.seen()[0]
            .headers
            .get("x-transmission-session-id")
            .is_none(),
        "the first call has no session id"
    );

    let grab = Grab {
        name: "x".into(),
        source: GrabSource::File {
            file_name: "x.torrent".into(),
            bytes: TORRENT.to_vec(),
        },
        info_hash: None,
    };
    assert_eq!(client.add(&grab).await.unwrap(), HASH);
    let add = fake
        .seen()
        .into_iter()
        .find(|s| body(s)["method"] == "torrent-add")
        .unwrap();
    assert_eq!(
        body(&add)["arguments"]["metainfo"],
        base64::engine::general_purpose::STANDARD.encode(TORRENT)
    );

    let items = client.items().await.unwrap();
    assert_eq!(items.len(), 5, "the other folder is left out");
    let by = |id: &str| items.iter().find(|i| i.id == id).unwrap().clone();
    assert_eq!(by(HASH).status, ItemStatus::Downloading);
    assert_eq!(by(HASH).eta, Some(Duration::from_secs(30)));
    assert_eq!(
        by(HASH).output_path.as_deref(),
        Some("/downloads/kownip/Active")
    );
    assert_eq!(by("b").status, ItemStatus::Completed);
    assert!(by("b").seeding);
    assert_eq!(by("c").status, ItemStatus::Completed);
    assert!(!by("c").seeding);
    assert_eq!(by("d").status, ItemStatus::Paused);
    assert_eq!(by("e").status, ItemStatus::Warning);
    assert_eq!(by("e").message.as_deref(), Some("No data found"));

    client.remove(HASH, true).await.unwrap();
    let remove = fake
        .seen()
        .into_iter()
        .find(|s| body(s)["method"] == "torrent-remove")
        .unwrap();
    assert_eq!(
        body(&remove)["arguments"],
        json!({"ids": [HASH], "delete-local-data": true})
    );
}

// --- Deluge --------------------------------------------------------------------

fn deluge(seen: &Seen) -> Reply {
    let b = body(seen);
    let method = b["method"].as_str().unwrap_or("");
    if method == "auth.login" {
        return if b["params"][0] == "deluge" {
            (
                StatusCode::OK,
                vec![("set-cookie", "_session_id=abc; Path=/json".into())],
                json!({"result": true, "error": null, "id": 1}).to_string(),
            )
        } else {
            rpc(json!(false))
        };
    }
    if seen.headers.get("cookie").and_then(|v| v.to_str().ok()) != Some("_session_id=abc") {
        return ok(
            json!({"result": null, "error": {"code": 1, "message": "Not authenticated"}, "id": 1})
                .to_string(),
        );
    }
    match method {
        "web.connected" => rpc(json!(true)),
        "daemon.info" => rpc(json!("2.1.1")),
        "core.get_enabled_plugins" => rpc(json!(["Label"])),
        "label.get_labels" => rpc(json!(["tv"])),
        "label.add" | "label.set_torrent" => rpc(Value::Null),
        "core.get_config_value" => rpc(json!("/downloads")),
        "core.add_torrent_magnet" => rpc(json!(HASH)),
        "web.update_ui" => rpc(json!({"torrents": {
            HASH: {"name": "Active", "state": "Downloading", "total_size": 100, "total_done": 25,
                   "eta": 60, "save_path": "/downloads", "label": "kownip", "is_finished": false},
            "b": {"name": "Seeding", "state": "Seeding", "total_size": 10, "total_done": 10,
                  "save_path": "/downloads", "label": "kownip", "is_finished": true},
            "c": {"name": "Broken", "state": "Error", "message": "disk full", "label": "kownip"},
        }})),
        "core.remove_torrent" => rpc(json!(true)),
        "core.pause_torrent" | "core.resume_torrent" if b["params"] == json!([HASH]) => {
            rpc(Value::Null)
        }
        "core.pause_torrent" | "core.resume_torrent" => ok(json!({"result": null,
            "error": {"code": 4, "message": "torrent_id not in session"}, "id": 1})
        .to_string()),
        _ => ok(
            json!({"result": null, "error": {"code": 2, "message": "Unknown method"}, "id": 1})
                .to_string(),
        ),
    }
}

#[tokio::test]
async fn deluge_signs_in_labels_and_lists() {
    let fake = FakeHttp::start(deluge).await;
    let client = build(
        ClientKind::Deluge,
        connection(fake.port, "", "deluge"),
        http_client(),
    );
    let status = client.test().await.unwrap();
    assert_eq!(status.version, "2.1.1");
    assert_eq!(status.output_dirs, ["/downloads"]);
    assert!(
        fake.seen()
            .iter()
            .any(|s| body(s)["method"] == "label.add" && body(s)["params"] == json!(["kownip"])),
        "the label is created"
    );

    let grab = Grab {
        name: "x".into(),
        source: GrabSource::Magnet(format!("magnet:?xt=urn:btih:{HASH}")),
        info_hash: None,
    };
    assert_eq!(client.add(&grab).await.unwrap(), HASH);
    assert!(fake
        .seen()
        .iter()
        .any(|s| body(s)["method"] == "label.set_torrent"
            && body(s)["params"] == json!([HASH, "kownip"])));

    let items = client.items().await.unwrap();
    assert_eq!(items.len(), 3);
    let by = |id: &str| items.iter().find(|i| i.id == id).unwrap().clone();
    assert_eq!(by(HASH).status, ItemStatus::Downloading);
    assert_eq!(by(HASH).remaining_bytes, Some(75));
    assert_eq!(by(HASH).output_path.as_deref(), Some("/downloads/Active"));
    assert_eq!(by("b").status, ItemStatus::Completed);
    assert!(by("b").seeding);
    assert_eq!(by("c").status, ItemStatus::Warning);
    assert_eq!(by("c").message.as_deref(), Some("disk full"));

    client.remove(HASH, false).await.unwrap();

    let wrong = build(
        ClientKind::Deluge,
        connection(fake.port, "", "nope"),
        http_client(),
    );
    assert_eq!(wrong.test().await, Err(Error::Auth));
}

// --- blackholes ------------------------------------------------------------

#[tokio::test]
async fn a_blackhole_writes_the_file_and_finds_the_download() {
    let watch = tempfile::tempdir().unwrap();
    let completed = tempfile::tempdir().unwrap();
    let mut conn = connection(0, "", "");
    conn.watch_folder = watch.path().to_str().unwrap().into();
    conn.completed_folder = completed.path().to_str().unwrap().into();
    let client = build(ClientKind::UsenetBlackhole, conn.clone(), http_client());

    let status = client.test().await.unwrap();
    assert_eq!(status.output_dirs, [completed.path().display().to_string()]);

    let id = client.add(&file_grab()).await.unwrap();
    assert_eq!(id, "The.Movie.2021");
    assert_eq!(
        std::fs::read(watch.path().join("The.Movie.2021.nzb")).unwrap(),
        b"<nzb/>"
    );
    let items = client.items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, ItemStatus::Queued);

    // The client picked it up and finished.
    std::fs::remove_file(watch.path().join("The.Movie.2021.nzb")).unwrap();
    std::fs::create_dir(completed.path().join("The.Movie.2021")).unwrap();
    std::fs::write(completed.path().join("The.Movie.2021").join("a.mkv"), b"x").unwrap();
    let items = client.items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "The.Movie.2021");
    assert_eq!(items[0].status, ItemStatus::Completed);
    assert_eq!(
        items[0].output_path.as_deref(),
        Some(completed.path().join("The.Movie.2021").to_str().unwrap())
    );

    client.remove("The.Movie.2021", true).await.unwrap();
    assert!(!completed.path().join("The.Movie.2021").exists());
    assert!(client.items().await.unwrap().is_empty());

    // A torrent blackhole keeps a magnet link as a .magnet file.
    let torrents = build(ClientKind::TorrentBlackhole, conn.clone(), http_client());
    let magnet = format!("magnet:?xt=urn:btih:{HASH}");
    let id = torrents
        .add(&Grab {
            name: "Magnet.Release".into(),
            source: GrabSource::Magnet(magnet.clone()),
            info_hash: None,
        })
        .await
        .unwrap();
    assert_eq!(id, "Magnet.Release");
    assert_eq!(
        std::fs::read_to_string(watch.path().join("Magnet.Release.magnet")).unwrap(),
        magnet
    );
    let err = client
        .add(&Grab {
            name: "x".into(),
            source: GrabSource::Url("https://x/y.nzb".into()),
            info_hash: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));

    conn.watch_folder = completed.path().join("missing").to_str().unwrap().into();
    let broken = build(ClientKind::UsenetBlackhole, conn, http_client());
    assert!(matches!(broken.test().await, Err(Error::Refused(_))));
}
