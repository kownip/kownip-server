//! Adapter tests against a local fake HTTP server, plus the path mapping and
//! info hash helpers.

use std::collections::HashMap;
use std::time::Duration;

use http::StatusCode;

use super::*;
use kownip_mocks::http::{ok, FakeHttp as Fake, Reply, Seen};

trait Connect {
    fn connection(&self, secret: &str) -> Connection;
}

impl Connect for Fake {
    fn connection(&self, secret: &str) -> Connection {
        Connection {
            host: "127.0.0.1".into(),
            port: self.port,
            tls: false,
            url_base: String::new(),
            username: "admin".into(),
            secret: secret.into(),
            category: String::new(),
            ..Connection::default()
        }
    }
}

// --- SABnzbd ---------------------------------------------------------------

const SAB_KEY: &str = "sabkey";

fn sab_responder(seen: &Seen) -> Reply {
    if seen.path != "/api" {
        return (StatusCode::NOT_FOUND, vec![], "no".into());
    }
    if seen.q("mode") != "version" && seen.q("apikey") != SAB_KEY {
        return ok(r#"{"status": false, "error": "API Key Incorrect"}"#);
    }
    match (seen.q("mode"), seen.q("name")) {
        ("version", _) => ok(r#"{"version": "4.5.1"}"#),
        ("get_config", _) => ok(r#"{"config": {
            "misc": {"complete_dir": "/downloads/complete", "download_dir": "/downloads/incomplete"},
            "categories": [{"name": "*", "dir": ""}, {"name": "kownip", "dir": "kownip"}]
        }}"#),
        ("addurl", _) | ("addfile", _) => ok(r#"{"status": true, "nzo_ids": ["SABnzbd_nzo_abc"]}"#),
        ("queue", "delete") | ("history", "delete") => ok(r#"{"status": true}"#),
        ("queue", _) => ok(r#"{"queue": {"paused": false, "slots": [
            {"nzo_id": "SABnzbd_nzo_1", "filename": "The.Movie.2021.1080p.WEB-DL-GRP", "cat": "kownip",
             "status": "Downloading", "mb": "1024.00", "mbleft": "512.00", "timeleft": "0:10:00"},
            {"nzo_id": "SABnzbd_nzo_2", "filename": "Waiting", "cat": "kownip",
             "status": "Queued", "mb": "100", "mbleft": "100", "timeleft": "0:00:00"},
            {"nzo_id": "SABnzbd_nzo_3", "filename": "Held", "cat": "kownip",
             "status": "Paused", "mb": 10, "mbleft": 10},
            {"nzo_id": "SABnzbd_nzo_x", "filename": "Not ours", "cat": "tv",
             "status": "Downloading", "mb": "1", "mbleft": "1"}
        ]}}"#),
        ("history", _) => ok(r#"{"history": {"slots": [
            {"nzo_id": "SABnzbd_nzo_4", "name": "Done.Movie", "category": "kownip", "status": "Completed",
             "bytes": 2147483648, "storage": "/downloads/complete/kownip/Done.Movie", "fail_message": ""},
            {"nzo_id": "SABnzbd_nzo_5", "name": "Broken.Movie", "category": "kownip", "status": "Failed",
             "bytes": 1000, "storage": null, "fail_message": "Unpacking failed, archive requires a password"},
            {"nzo_id": "SABnzbd_nzo_6", "name": "Unpacking.Movie", "category": "kownip",
             "status": "Extracting", "bytes": 5000, "storage": ""}
        ]}}"#),
        _ => ok(r#"{"status": false, "error": "not implemented"}"#),
    }
}

#[tokio::test]
async fn sabnzbd_items_map_queue_and_history() {
    let fake = Fake::start(sab_responder).await;
    let sab = build(ClientKind::Sabnzbd, fake.connection(SAB_KEY), http_client());
    let items = sab.items().await.unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "SABnzbd_nzo_1",
            "SABnzbd_nzo_2",
            "SABnzbd_nzo_3",
            "SABnzbd_nzo_4",
            "SABnzbd_nzo_5",
            "SABnzbd_nzo_6"
        ],
        "the item in another category is left out"
    );
    let active = &items[0];
    assert_eq!(active.status, ItemStatus::Downloading);
    assert_eq!(active.total_bytes, Some(1024 * 1024 * 1024));
    assert_eq!(active.remaining_bytes, Some(512 * 1024 * 1024));
    assert_eq!(active.eta, Some(Duration::from_secs(600)));
    assert_eq!(items[1].status, ItemStatus::Queued);
    assert_eq!(items[1].eta, None);
    assert_eq!(items[2].status, ItemStatus::Paused);
    let done = &items[3];
    assert_eq!(done.status, ItemStatus::Completed);
    assert_eq!(
        done.output_path.as_deref(),
        Some("/downloads/complete/kownip/Done.Movie")
    );
    assert_eq!(done.total_bytes, Some(2_147_483_648));
    assert_eq!(done.remaining_bytes, Some(0));
    let failed = &items[4];
    assert_eq!(failed.status, ItemStatus::Failed);
    assert_eq!(
        failed.message.as_deref(),
        Some("Unpacking failed, archive requires a password")
    );
    assert_eq!(failed.output_path, None);
    assert_eq!(items[5].status, ItemStatus::Downloading, "post-processing");
    assert_eq!(items[5].output_path, None, "an empty storage is no path");

    let seen = fake.seen();
    assert_eq!(seen[0].q("mode"), "queue");
    assert_eq!(seen[0].q("cat"), "kownip");
    assert_eq!(seen[1].q("mode"), "history");
    assert_eq!(seen[1].q("cat"), "kownip");
}

// --- qBittorrent -----------------------------------------------------------

const QB_PASS: &str = "qbpass";
const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

fn qb_responder(sid: &'static str) -> impl Fn(&Seen) -> Reply + Send + Sync {
    move |seen: &Seen| {
        if seen.path == "/api/v2/auth/login" {
            let body = seen.body_text();
            return if body.contains(&format!("password={QB_PASS}"))
                && body.contains("username=admin")
            {
                (
                    StatusCode::OK,
                    vec![("set-cookie", format!("SID={sid}; HttpOnly; path=/"))],
                    "Ok.".into(),
                )
            } else {
                ok("Fails.")
            };
        }
        let cookie = seen
            .headers
            .get("cookie")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if cookie != format!("SID={sid}") {
            return (StatusCode::FORBIDDEN, vec![], "Forbidden".into());
        }
        match seen.path.as_str() {
            "/api/v2/app/version" => ok("v5.0.2"),
            "/api/v2/app/preferences" => ok(r#"{"save_path": "/downloads/"}"#),
            "/api/v2/torrents/categories" => ok(r#"{"tv": {"name": "tv", "savePath": "/tv"}}"#),
            "/api/v2/torrents/createCategory" => ok(""),
            "/api/v2/torrents/add" => ok("Ok."),
            "/api/v2/torrents/delete" => ok(""),
            // qBittorrent 5 names; version 4 answers 404 to them.
            "/api/v2/torrents/stop" | "/api/v2/torrents/start" => ok(""),
            "/api/v2/torrents/info" => ok(format!(
                r#"[
                {{"hash": "{}", "name": "The.Movie.2021.2160p", "category": "kownip", "state": "downloading",
                  "total_size": 1000, "amount_left": 400, "eta": 120, "save_path": "/downloads/",
                  "content_path": "/downloads/The.Movie.2021.2160p"}},
                {{"hash": "b", "name": "Seeding", "category": "kownip", "state": "stalledUP",
                  "size": 50, "amount_left": 0, "eta": 8640000, "save_path": "/downloads"}},
                {{"hash": "c", "name": "Stopped", "category": "kownip", "state": "stoppedUP",
                  "total_size": 5, "amount_left": 0, "eta": 0, "content_path": "/downloads/Stopped"}},
                {{"hash": "d", "name": "Stalled", "category": "kownip", "state": "stalledDL"}},
                {{"hash": "e", "name": "Meta", "category": "kownip", "state": "metaDL"}},
                {{"hash": "f", "name": "Held", "category": "kownip", "state": "pausedDL"}},
                {{"hash": "g", "name": "Broken", "category": "kownip", "state": "error"}},
                {{"hash": "h", "name": "Other", "category": "kownip-tv", "state": "downloading"}}
                ]"#,
                HASH.to_uppercase()
            )),
            _ => (StatusCode::NOT_FOUND, vec![], String::new()),
        }
    }
}

#[tokio::test]
async fn qbittorrent_items_map_states() {
    let fake = Fake::start(qb_responder("s1")).await;
    let qb = build(
        ClientKind::Qbittorrent,
        fake.connection(QB_PASS),
        http_client(),
    );
    let items = qb.items().await.unwrap();
    assert_eq!(items.len(), 7, "the other category is left out");
    let by_id: HashMap<&str, &DownloadItem> = items.iter().map(|i| (i.id.as_str(), i)).collect();

    let active = by_id[HASH];
    assert_eq!(active.status, ItemStatus::Downloading);
    assert_eq!(active.total_bytes, Some(1000));
    assert_eq!(active.remaining_bytes, Some(400));
    assert_eq!(active.eta, Some(Duration::from_secs(120)));
    assert_eq!(
        active.output_path.as_deref(),
        Some("/downloads/The.Movie.2021.2160p")
    );

    let seeding = by_id["b"];
    assert_eq!(seeding.status, ItemStatus::Completed);
    assert!(seeding.seeding);
    assert_eq!(seeding.eta, None, "8640000 means unknown");
    assert_eq!(seeding.total_bytes, Some(50));
    assert_eq!(seeding.output_path.as_deref(), Some("/downloads/Seeding"));

    assert_eq!(by_id["c"].status, ItemStatus::Completed);
    assert!(!by_id["c"].seeding);
    assert_eq!(by_id["d"].status, ItemStatus::Warning);
    assert!(by_id["d"].message.is_some());
    assert_eq!(by_id["e"].status, ItemStatus::Queued);
    assert_eq!(by_id["f"].status, ItemStatus::Paused);
    assert_eq!(by_id["g"].status, ItemStatus::Warning);

    let info = fake
        .seen()
        .into_iter()
        .find(|s| s.path == "/api/v2/torrents/info")
        .unwrap();
    assert_eq!(info.q("category"), "kownip");
}

// --- helpers ---------------------------------------------------------------

#[test]
fn kinds_round_trip() {
    for kind in ClientKind::ALL {
        assert_eq!(ClientKind::from_key(kind.key()), Some(kind));
    }
    assert_eq!(ClientKind::from_key("rtorrent"), None);
    assert_eq!(
        ClientKind::Sabnzbd.protocol(),
        moss_release::Protocol::Usenet
    );
    assert_eq!(
        ClientKind::Qbittorrent.protocol(),
        moss_release::Protocol::Torrent
    );
}

fn mapping(remote: &str, local: &str) -> PathMapping {
    PathMapping {
        remote_path: remote.into(),
        local_path: local.into(),
    }
}

#[test]
fn path_mapping_picks_the_longest_folder() {
    let maps = [
        mapping("/downloads", "/mnt/dl"),
        mapping("/downloads/complete/", "/mnt/done/"),
    ];
    assert_eq!(
        map_path(&maps, "/downloads/complete/Movie/a.mkv"),
        "/mnt/done/Movie/a.mkv"
    );
    assert_eq!(
        map_path(&maps, "/downloads/incomplete/x"),
        "/mnt/dl/incomplete/x"
    );
    assert_eq!(map_path(&maps, "/downloads/complete"), "/mnt/done");
    assert_eq!(map_path(&maps, "/downloads/complete/"), "/mnt/done");
    assert_eq!(
        map_path(&maps, "/downloadsX/a"),
        "/downloadsX/a",
        "whole folder names only"
    );
    assert_eq!(map_path(&[], "/a"), "/a");
}
