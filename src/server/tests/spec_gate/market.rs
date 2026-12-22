//! One fake server that is an indexer (`/api?t=`), the place its releases are
//! fetched from (`/get/`) and a SABnzbd (`/api?mode=`).

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

use super::world::World;
use super::{post, Gate};
use kownip_mocks::http::{ok, FakeHttp, Reply, Seen};

const CAPS: &str = r#"<caps><limits max="100"/><searching>
  <search available="yes" supportedParams="q"/>
  <movie-search available="yes" supportedParams="q,imdbid,tmdbid"/>
  <tv-search available="yes" supportedParams="q,tvdbid,season,ep"/>
</searching><categories><category id="2000" name="Movies"><subcat id="2040" name="HD"/></category></categories></caps>"#;

const RELEASES: &[(&str, &str)] = &[
    ("batman", "Batman.1989.1080p.WEB-DL.H.264-GRP"),
    ("batman-cam", "Batman.1989.CAM-GRP"),
    ("batman-de", "Batman.1989.German.1080p.WEB-DL.H.264-GRP"),
    ("pilot", "Breaking.Bad.S01E01.1080p.WEB-DL.H.264-GRP"),
    ("third", "Breaking.Bad.S01E03.1080p.WEB-DL.H.264-GRP"),
    ("dune", "Dune.2021.1080p.WEB-DL.H.264-GRP"),
];

fn feed(host: &str) -> String {
    let items: String = RELEASES
        .iter()
        .map(|(guid, title)| {
            format!(
                r#"<item><title>{title}</title><guid>{guid}</guid>
                <link>http://{host}/get/{guid}</link><comments>http://{host}/about/{guid}</comments>
                <pubDate>Mon, 01 Jun 2026 10:00:00 +0000</pubDate>
                <newznab:attr name="size" value="4294967296"/>
                <newznab:attr name="category" value="2040"/>
                <newznab:attr name="grabs" value="7"/><newznab:attr name="tag" value="internal"/>
                <newznab:attr name="language" value="English"/></item>"#
            )
        })
        .collect();
    format!(
        r#"<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>{items}</channel></rss>"#
    )
}

pub(super) async fn start() -> FakeHttp {
    let added = AtomicUsize::new(0);
    FakeHttp::start(move |seen: &Seen| -> Reply {
        if seen.path == "/get/broken" {
            return ok("<html>no</html>");
        }
        if seen.path.starts_with("/get/") {
            return ok(r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"></nzb>"#);
        }
        let host = seen.headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
        match (seen.q("mode"), seen.q("name")) {
            ("", _) if seen.q("t") == "caps" => ok(CAPS),
            ("", _) => ok(feed(host)),
            ("version", _) => ok(r#"{"version": "4.5.1"}"#),
            ("get_config", _) => ok(r#"{"config": {"misc": {"complete_dir": "/downloads"},
                "categories": [{"name": "kownip", "dir": ""}]}}"#),
            ("addfile", _) => {
                let n = added.fetch_add(1, Ordering::SeqCst) + 1;
                ok(format!(r#"{{"status": true, "nzo_ids": ["nzo_{n}"]}}"#))
            }
            ("queue", "") => {
                let slots: Vec<Value> = (1..=added.load(Ordering::SeqCst))
                    .map(|n| json!({"nzo_id": format!("nzo_{n}"), "filename": format!("Release {n}"),
                        "cat": "kownip", "status": "Downloading", "mb": "2048", "mbleft": "512",
                        "timeleft": "0:02:00"}))
                    .collect();
                ok(json!({"queue": {"paused": false, "slots": slots}}).to_string())
            }
            ("history", "") => ok(r#"{"history": {"slots": [
                {"nzo_id": "old", "name": "Old", "category": "kownip", "status": "Failed",
                 "fail_message": "missing articles", "bytes": 10, "storage": "/downloads/Old"}]}}"#),
            _ => ok(r#"{"status": true}"#),
        }
    })
    .await
}

pub(super) fn indexer(name: &str, market: &FakeHttp) -> Value {
    json!({"name": name, "kind": "newznab", "base_url": market.url(), "api_key": "k",
           "categories": [2000, 5000], "cache_minutes": 0, "search_pages": 1, "query_limit": 1000,
           "grab_limit": 100, "limit_period": "hour", "tags": ["fast"],
           "multi_languages": ["French", "Original"]})
}

pub(super) fn sabnzbd(name: &str, port: u16) -> Value {
    json!({"name": name, "kind": "sabnzbd", "host": "127.0.0.1", "port": port, "secret": "k"})
}

/// The world with a profile, an indexer and a download client.
pub(super) struct Shop {
    pub w: World,
    pub market: FakeHttp,
    pub profile: String,
    pub client: String,
    /// The indexer "Feed", whose base URL is the fake market.
    pub indexer: String,
}

impl Shop {
    pub(super) async fn open() -> Shop {
        let (w, market) = (World::build().await, start().await);
        let made = async |g: &Gate, template: &'static str, body: Value| {
            g.send(post(template).json(body), 201).await.s("id")
        };
        let g = &w.g;
        let profile = made(
            g,
            "/api/v1/admin/quality-profiles",
            super::quality::profile("HD"),
        )
        .await;
        let mut plain = indexer("Feed", &market);
        plain["tags"] = json!([]);
        let indexer = made(g, "/api/v1/admin/indexers", plain).await;
        let client = made(
            g,
            "/api/v1/admin/download-clients",
            sabnzbd("SAB", market.port),
        )
        .await;
        Shop {
            w,
            market,
            profile,
            client,
            indexer,
        }
    }

    /// A grab of the release `guid` that the fake indexer lists. Its link is
    /// on the indexer's base URL, which may be on loopback.
    pub(super) fn release(&self, guid: &str, title: &str) -> Value {
        json!({"indexer_id": self.indexer, "title": title, "guid": guid, "protocol": "usenet", "size": 4_294_967_296_u64,
               "download_url": format!("{}/get/{guid}", self.market.url()), "quality": "webdl-1080p",
               "languages": ["English"], "custom_formats": [{"name": "x264", "score": 5}]})
    }
}
