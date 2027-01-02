//! Indexers, download clients, path mappings, release searches, grabs, the
//! download queue and the blocklist.

use serde_json::{json, Value};

use super::market::{self, Shop};
use super::{delete, get, post, put, Report};
use moss_acquisition::health::Health;
use moss_download::indexer::client::FetchError;
use moss_download::usenet_testkit::{mkv, nzb_of, posted};
use moss_download::Verify;
use moss_platform::timestamp::Timestamp;

fn without(mut body: Value, field: &str) -> Value {
    body.as_object_mut().expect("an object").remove(field);
    body
}

pub(super) async fn indexers() -> Report {
    let s = Shop::open().await;
    let g = &s.w.g;
    let template = "/api/v1/admin/indexers/{id}";
    let mut full = market::indexer("Full", &s.market);
    full["download_client_id"] = json!(s.client);
    let id = g
        .send(post("/api/v1/admin/indexers").json(full.clone()), 201)
        .await
        .s("id");
    g.send(post("/api/v1/admin/indexers").json(full.clone()), 409)
        .await;
    g.send(
        post("/api/v1/admin/indexers").json(without(full.clone(), "kind")),
        400,
    )
    .await;
    g.send(post("/api/v1/admin/indexer-tests").json(full.clone()), 200)
        .await;
    let mut saved = without(full.clone(), "api_key");
    saved["id"] = json!(id);
    g.send(post("/api/v1/admin/indexer-tests").json(saved.clone()), 200)
        .await;
    saved["id"] = json!("nope");
    g.send(post("/api/v1/admin/indexer-tests").json(saved), 404)
        .await;
    let mut dead = full.clone();
    dead["base_url"] = json!(format!(
        "http://127.0.0.1:{}",
        kownip_mocks::http::closed_port().await
    ));
    g.send(post("/api/v1/admin/indexer-tests").json(dead), 200)
        .await;
    g.send(
        post("/api/v1/admin/indexer-tests").json(json!({"name": "x"})),
        400,
    )
    .await;
    Health::new(g.env.app.db.clone())
        .failed(&id, &FetchError::Http(503), Timestamp::now())
        .await
        .expect("a failure");
    // With its capabilities and a pause.
    g.send(get("/api/v1/admin/indexers"), 200).await;
    g.send(get(template).p("id", &id), 200).await;
    g.send(post("/api/v1/admin/indexers/{id}/resume").p("id", &id), 200)
        .await;
    full["priority"] = json!(3);
    g.send(put(template).p("id", &id).json(full.clone()), 200)
        .await;
    g.send(
        put(template)
            .p("id", &id)
            .json(market::indexer("Feed", &s.market)),
        409,
    )
    .await;
    g.send(put(template).p("id", &id).json(json!({"name": "x"})), 400)
        .await;
    g.send(delete(template).p("id", &id), 204).await;

    let search = post("/api/v1/admin/release-searches");
    let movie = json!({"kind": "movie", "title": "Batman", "year": 1989, "imdb_id": "tt0096895",
                       "tmdb_id": 268, "runtime_minutes": 126, "profile_id": s.profile});
    // One indexer answers from its cache, one is paused after a failure, and
    // one has no requests left. Each release has a custom format.
    let closed = kownip_mocks::http::closed_port().await;
    let mut cache = market::indexer("Cache", &s.market);
    cache["cache_minutes"] = json!(30);
    let mut used_up = market::indexer("Used up", &s.market);
    used_up["query_limit"] = json!(1);
    let mut dead = market::indexer("Dead", &s.market);
    dead["base_url"] = json!(format!("http://127.0.0.1:{closed}"));
    for indexer in [cache, used_up, dead] {
        let made = post("/api/v1/admin/indexers").json(indexer);
        g.send(made, 201).await;
    }
    let format = json!({"name": "Web", "conditions": [{"type": "source", "value": "web-dl"}]});
    let format = post("/api/v1/admin/custom-formats").json(format);
    g.send(format, 201).await;
    g.send(search.clone().json(movie.clone()), 200).await;
    let found = g.send(search.clone().json(movie.clone()), 200).await;
    assert!(
        found.json["releases"]
            .as_array()
            .is_some_and(|r| r.len() > 1),
        "{}",
        found.json
    );
    g.send(
        search.clone().json(
            json!({"kind": "episode", "title": "Breaking Bad", "season": 1,
            "episode": 1, "tvdb_id": 81189, "refresh": true, "profile_id": s.profile}),
        ),
        200,
    )
    .await;
    let mut unknown = movie.clone();
    unknown["profile_id"] = json!("nope");
    g.send(search.clone().json(unknown), 404).await;
    g.send(search.json(json!({"kind": "song"})), 400).await;
    s.w.g.report()
}

pub(super) async fn download_clients() -> Report {
    let s = Shop::open().await;
    let g = &s.w.g;
    let template = "/api/v1/admin/download-clients/{id}";
    // A built-in on-demand Usenet client whose account nothing answers for.
    let port = kownip_mocks::http::closed_port().await;
    let account = json!({"name": "Main", "host": "127.0.0.1", "port": port, "username": "u",
        "password": "p", "connections": 2, "idle_connections": 1});
    let usenet = json!({"name": "News", "kind": "usenet", "mode": "on_demand", "priority": 50,
        "tags": ["fast"], "accounts": [account.clone()]});
    let created = g
        .send(
            post("/api/v1/admin/download-clients").json(usenet.clone()),
            201,
        )
        .await;
    let news = created.s("id");
    assert_eq!(
        created.json["accounts"][0]["password_set"],
        json!(true),
        "{}",
        created.json
    );
    assert_eq!(created.json["secret_set"], json!(false), "{}", created.json);
    g.send(
        post("/api/v1/admin/download-clients").json(usenet.clone()),
        409,
    )
    .await;
    g.send(
        post("/api/v1/admin/download-clients").json(json!({"name": "x"})),
        400,
    )
    .await;
    // The mode is fixed, and a field of the other mode is refused.
    let mut fixed = usenet.clone();
    fixed["mode"] = json!("download");
    fixed["accounts"][0]["id"] = created.json["accounts"][0]["id"].clone();
    g.send(put(template).p("id", &news).json(fixed), 422).await;
    let mut wrong = usenet.clone();
    wrong["name"] = json!("Wrong");
    wrong["speed_limit_bytes_per_second"] = json!(1_000_000);
    g.send(post("/api/v1/admin/download-clients").json(wrong), 422)
        .await;

    // A download-mode Usenet client, and a job that fails for its account at once
    // (no wait between tries).
    let mut grabber = json!({"name": "Grabber", "kind": "usenet", "mode": "download",
        "accounts": [account.clone()]});
    grabber["accounts"][0]
        .as_object_mut()
        .expect("an account")
        .remove("idle_connections");
    let grabber = g
        .send(post("/api/v1/admin/download-clients").json(grabber), 201)
        .await
        .s("id");
    let runtime = g
        .env
        .app
        .usenet_runtime
        .get(&grabber)
        .await
        .expect("the downloader runs");
    let settled = std::sync::Arc::new(tokio::sync::Notify::new());
    let hook = std::sync::Arc::clone(&settled);
    g.env
        .app
        .usenet_runtime
        .on_settled(move || hook.notify_one());
    let engine = runtime.engine();
    engine.set_retry_delays(Vec::new());
    let nzb = nzb_of(&[posted("gate", "movie.mkv", &mkv(20_000), 1_700_000_000)]);
    engine
        .add(&nzb, "Gate.Movie", "kownip", false, Verify::Header)
        .expect("a job");
    settled.notified().await;
    let live = "/api/v1/admin/download-clients/{id}/live";
    let queue = g.send(get(live).p("id", &grabber), 200).await.json;
    assert_eq!(queue["kind"], "usenet", "{queue}");
    assert_eq!(queue["accounts"][0]["name"], "Main", "{queue}");
    assert_eq!(queue["jobs"][0]["state"], "failed", "{queue}");
    assert_eq!(queue["warnings"][0]["level"], "error", "{queue}");
    assert!(
        queue["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["account"] == queue["accounts"][0]["id"]),
        "a warning names its account by id: {queue}"
    );
    g.send(get(live).p("id", &news), 200).await;
    g.send(get(live).p("id", "nope"), 404).await;

    // A job another app added is removed here, one of kownip's own is not.
    let outside = engine
        .add(&nzb, "Gate.Show", "tv", false, Verify::Header)
        .expect("a job");
    let own = queue["jobs"][0]["id"].as_str().expect("id");
    let job = "/api/v1/admin/download-clients/{id}/jobs/{job}";
    let remove = |id: &str, name: &str| delete(job).p("id", id).p("job", name);
    g.send(remove(&grabber, own), 409).await;
    g.send(remove(&grabber, &outside), 204).await;
    g.send(remove(&grabber, &outside), 404).await;
    let list = g.send(get("/api/v1/admin/downloaders"), 200).await.json;
    let ids: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|d| d["client_id"].as_str())
        .collect();
    // As the client list orders them: by priority (Grabber 1, News 50).
    assert_eq!(ids, [grabber.as_str(), news.as_str()], "{list}");

    // Only a download-mode downloader pauses, and only it.
    let pause = "/api/v1/admin/download-clients/{id}/pause";
    let paused = g
        .send(
            put(pause).p("id", &grabber).json(json!({"minutes": 15})),
            200,
        )
        .await;
    assert_eq!(paused.json["paused"], json!(true), "{}", paused.json);
    assert!(paused.json["resume_at"].is_string(), "{}", paused.json);
    let held = g.send(get(live).p("id", &grabber), 200).await.json;
    assert_eq!(held["paused"], json!(true), "{held}");
    assert!(runtime.pause().is_some());
    g.send(
        put(pause).p("id", &grabber).json(json!({"minutes": 0})),
        400,
    )
    .await;
    g.send(put(pause).p("id", &news).json(json!({"minutes": 15})), 409)
        .await;
    g.send(put(pause).p("id", "nope").json(json!({})), 404)
        .await;
    let resumed = g.send(delete(pause).p("id", &grabber), 200).await;
    assert_eq!(resumed.json, json!({"paused": false, "resume_at": null}));
    assert!(runtime.pause().is_none());
    g.send(delete(pause).p("id", &news), 409).await;
    g.send(delete(pause).p("id", "nope"), 404).await;

    // One built-in torrent client at most.
    let builtin_torrent = json!({"name": "Engine", "kind": "torrent", "mode": "on_demand"});
    let engine_client = g
        .send(
            post("/api/v1/admin/download-clients").json(builtin_torrent.clone()),
            201,
        )
        .await
        .s("id");
    let mut second = builtin_torrent.clone();
    second["name"] = json!("Second");
    g.send(post("/api/v1/admin/download-clients").json(second), 409)
        .await;
    let torrent_live = g.send(get(live).p("id", &engine_client), 200).await.json;
    assert_eq!(torrent_live["kind"], "torrent", "{torrent_live}");
    assert_eq!(torrent_live.get("paused"), None, "{torrent_live}");

    let torrent = json!({"name": "Q", "kind": "qbittorrent", "host": "127.0.0.1", "port": port,
                         "seed_ratio": 1.5, "seed_minutes": 60});
    let qbit = g
        .send(
            post("/api/v1/admin/download-clients").json(torrent.clone()),
            201,
        )
        .await
        .s("id");
    g.send(get("/api/v1/admin/download-clients"), 200).await;
    g.send(get(template).p("id", &news), 200).await;
    g.send(put(template).p("id", &qbit).json(torrent.clone()), 200)
        .await;
    let mut taken = torrent.clone();
    taken["name"] = json!("News");
    g.send(put(template).p("id", &qbit).json(taken), 409).await;
    // An external client cannot become a built-in one.
    g.send(put(template).p("id", &qbit).json(usenet.clone()), 422)
        .await;
    g.send(put(template).p("id", &qbit).json(json!({"name": "x"})), 400)
        .await;
    g.send(get(live).p("id", &qbit), 409).await;
    g.send(put(pause).p("id", &qbit).json(json!({})), 409).await;
    g.send(delete(pause).p("id", &qbit), 409).await;

    // An outside client keeps its own path mappings.
    let folder = g.env.scratch_dir("downloads");
    let mut sab = market::sabnzbd("SAB with a mapping", s.market.port);
    sab["path_mappings"] = json!([{"remote_path": "/downloads", "local_path": folder}]);
    let mapped = g
        .send(
            post("/api/v1/admin/download-clients").json(sab.clone()),
            201,
        )
        .await;
    assert_eq!(
        mapped.json["path_mappings"], sab["path_mappings"],
        "{}",
        mapped.json
    );
    let mapped = mapped.s("id");
    let mut bad = sab.clone();
    bad["name"] = json!("Bad mapping");
    bad["path_mappings"] = json!([{"remote_path": "", "local_path": ""}]);
    g.send(post("/api/v1/admin/download-clients").json(bad), 400)
        .await;

    let test = post("/api/v1/admin/download-client-tests");
    let ok = g.send(test.clone().json(sab.clone()), 200).await;
    assert_eq!(ok.json["ok"], json!(true), "{}", ok.json);
    let failed = g.send(test.clone().json(torrent), 200).await;
    assert_eq!(failed.json["ok"], json!(false), "{}", failed.json);
    g.send(test.clone().json(json!({"name": "x"})), 400).await;
    let mut gone = without(sab, "secret");
    gone["id"] = json!("nope");
    g.send(test.json(gone), 404).await;
    g.send(delete(template).p("id", &mapped), 204).await;

    g.send(
        post("/api/v1/admin/grabs").json(s.release("batman", "Batman.1989.1080p.WEB-DL")),
        201,
    )
    .await;
    let items = g
        .send(
            get("/api/v1/admin/download-clients/{id}/items").p("id", &s.client),
            200,
        )
        .await;
    assert!(
        items.json["items"].as_array().is_some_and(|i| i.len() > 1),
        "{}",
        items.json
    );
    g.send(
        get("/api/v1/admin/download-clients/{id}/items").p("id", &qbit),
        502,
    )
    .await;

    // Dune from World::boot streams from the built-in Usenet source, so deleting the sole
    // on-demand Usenet client leaves it without a provider.
    let lost = g
        .send(
            get("/api/v1/admin/download-clients/{id}/dependents").p("id", &news),
            200,
        )
        .await;
    assert_eq!(lost.json["files"], json!(1), "{}", lost.json);
    g.send(delete(template).p("id", &news), 409).await;
    g.send(delete(template).p("id", &news).q("dependents=later"), 400)
        .await;
    g.send(delete(template).p("id", &news).q("dependents=keep"), 204)
        .await;
    s.w.g.report()
}

pub(super) async fn grabs() -> Report {
    let s = Shop::open().await;
    let (w, g) = (&s.w, &s.w.g);
    let grabs = "/api/v1/admin/grabs";
    let grab = "/api/v1/admin/grabs/{id}";
    let mut release = s.release("pilot", "Breaking.Bad.S01E01.1080p.WEB-DL-GRP");
    release["target"] = json!({"kind": "episode", "library_id": w.shows, "title": "Breaking Bad",
        "year": 2008, "tmdb_id": 1396, "tvdb_id": 81189, "imdb_id": "tt0903747", "title_id": w.series,
        "season": 1, "episodes": [{"number": 1, "id": w.episode, "title": "Pilot", "absolute": 1}]});
    let first = g.send(post(grabs).json(release.clone()), 201).await.s("id");
    g.send(post(grabs).json(release), 409).await;
    g.send(
        post(grabs).json(json!({"title": "x", "protocol": "usenet"})),
        400,
    )
    .await;
    g.send(
        post(grabs).json(s.release("broken", "Broken.2020.1080p.WEB-DL")),
        502,
    )
    .await;
    let film = s.release("batman", "Batman.1989.1080p.WEB-DL-GRP");
    let second = g.send(post(grabs).json(film), 201).await.s("id");

    let page = g.send(get(grabs).q("limit=1"), 200).await;
    g.send(
        get(grabs).q(&format!("limit=1&cursor={}", page.s("next_cursor"))),
        200,
    )
    .await;
    g.send(get(grabs).q("state=grabbed"), 200).await;
    g.send(get(grabs).q("limit=0"), 400).await;
    g.send(get(grab).p("id", &first), 200).await;
    let title = get("/api/v1/titles/{id}/acquisition").p("id", &w.series);
    g.send(title, 200).await;
    let queue = g.send(get("/api/v1/admin/download-queue"), 200).await;
    assert!(
        queue.json["items"].as_array().is_some_and(|i| i.len() == 2),
        "{}",
        queue.json
    );
    for verb in [
        "/api/v1/admin/grabs/{id}/pause",
        "/api/v1/admin/grabs/{id}/resume",
    ] {
        g.send(post(verb).p("id", &first), 204).await;
    }

    // A failed import can be tried again; a removed grab is closed.
    let set = async |id: &str, state: &str| {
        moss_acquisition::grab::GrabStore::new(g.env.app.db.clone())
            .put_state(id, state, Some("no video file"), Timestamp::now())
            .await
            .expect("state");
    };
    set(&second, "import_failed").await;
    g.send(get(grab).p("id", &second), 200).await;
    g.send(
        post("/api/v1/admin/grabs/{id}/import")
            .p("id", &second)
            .q("anyway=perhaps"),
        400,
    )
    .await;
    g.send(
        post("/api/v1/admin/grabs/{id}/import").p("id", &second),
        202,
    )
    .await;
    g.send(delete(grab).p("id", &first).q("blocklist=true"), 400)
        .await;
    g.send(
        delete(grab)
            .p("id", &first)
            .q("blocklist=search&removal=remove"),
        204,
    )
    .await;
    g.send(delete(grab).p("id", &first), 409).await;
    for verb in [
        "/api/v1/admin/grabs/{id}/import",
        "/api/v1/admin/grabs/{id}/pause",
        "/api/v1/admin/grabs/{id}/resume",
    ] {
        g.send(post(verb).p("id", &first), 409).await;
    }
    let blocked = g.send(get("/api/v1/admin/blocklist"), 200).await;
    let entry = blocked.json["items"][0]["id"]
        .as_str()
        .expect("a blocked release")
        .to_string();
    g.send(delete("/api/v1/admin/blocklist/{id}").p("id", &entry), 204)
        .await;
    let added = moss_acquisition::blocklist::Blocklist::new(g.env.app.db.clone())
        .add(
            "Batman.1989.1080p.WEB-DL-GRP",
            None,
            moss_release::Protocol::Usenet,
            None,
            Some("https://indexer.example/details/batman"),
            None,
            "added by hand",
            Timestamp::now(),
        )
        .await
        .expect("a blocklist entry");
    let bulk = "/api/v1/admin/blocklist/delete";
    let gone = g
        .send(post(bulk).json(json!({"ids": [added.id, entry]})), 200)
        .await;
    assert_eq!(gone.json["deleted"], json!([added.id]), "{}", gone.json);
    g.send(post(bulk).json(json!({"ids": []})), 400).await;
    delays_and_held(&s).await;
    s.w.g.report()
}

/// A hold of `title_id` with the release `guid` of the fake indexer. It waits
/// for its next try, so the job leaves it alone.
async fn hold(s: &Shop, id: &str, title_id: &str, item: &str, guid: &str) {
    let now = Timestamp::now().0;
    let target = json!({"kind": "episode", "library_id": s.w.shows, "title": "Breaking Bad",
        "year": 2008, "tmdb_id": 1396, "tvdb_id": 81189, "imdb_id": "tt0903747", "title_id": title_id,
        "season": 1, "episodes": [{"number": 3, "id": item, "title": "Third", "absolute": 3}]});
    let release = moss_download::indexer::IndexerRelease {
        title: "Breaking.Bad.S01E03.1080p.WEB-DL.H.264-GRP".into(),
        guid: guid.into(),
        download_url: Some(format!("{}/get/{guid}", s.market.url())),
        size: Some(4_294_967_296),
        ..Default::default()
    };
    let releases = json!([{"indexer_id": s.indexer, "indexer_name": "Feed", "protocol": "usenet",
        "found_at": now, "quality": "webdl-1080p", "languages": ["English"],
        "custom_formats": [{"name": "x264", "score": 5}], "release": release}]);
    let db = &s.w.g.env.app.db;
    db.query(
        "INSERT INTO held_releases (id, wanted_key, title_kind, title_id, item_ids, by_hand, \
         monitored, target, releases, due_at, reason, attempts, message, created_at, updated_at) \
         VALUES (?, ?, 'series', ?, ?, FALSE, FALSE, ?, ?, ?, 'retry', 1, 'no client', ?, ?)",
    )
    .bind(id)
    .bind(format!("series:{title_id}:episodes:{item}"))
    .bind(title_id)
    .bind(json!([item]).to_string())
    .bind(target.to_string())
    .bind(releases.to_string())
    .bind(now + 3_600_000)
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .expect("a hold");
}

/// The delay profile, and the releases that wait.
async fn delays_and_held(s: &Shop) {
    let (w, g) = (&s.w, &s.w.g);
    g.send(get("/api/v1/admin/delay-profiles"), 200).await;
    let profile = put("/api/v1/admin/delay-profiles/{id}");
    let body = json!({"enable_usenet": true, "enable_torrent": true, "preferred_protocol": "usenet",
        "usenet_delay": 0, "torrent_delay": 60, "bypass_if_highest_quality": true,
        "bypass_if_above_score": false, "minimum_score": 0});
    g.send(profile.clone().p("id", "default").json(body.clone()), 200)
        .await;
    g.send(profile.clone().p("id", "other").json(body.clone()), 404)
        .await;
    g.send(
        profile
            .p("id", "default")
            .json(without(body, "usenet_delay")),
        400,
    )
    .await;

    // The guide's third episode has no file.
    let episodes = g
        .send(get("/api/v1/series/{id}/episodes").p("id", &w.series), 200)
        .await;
    let missing = episodes.json["items"]
        .as_array()
        .and_then(|items| items.iter().find(|e| e["number"] == 3))
        .and_then(|e| e["id"].as_str())
        .expect("an episode without a file")
        .to_string();
    hold(s, "h1", &w.series, &missing, "third").await;
    hold(s, "h2", "gone", "gone", "third-again").await;
    hold(s, "h3", "gone", "gone-too", "third-too").await;
    let queue = g.send(get("/api/v1/admin/download-queue"), 200).await;
    assert_eq!(
        queue.json["held"].as_array().map(Vec::len),
        Some(3),
        "{}",
        queue.json
    );
    let now = post("/api/v1/admin/held-releases/{id}/grab");
    g.send(now.clone().p("id", "h1"), 201).await;
    g.send(now.clone().p("id", "h2"), 409).await;
    g.send(now.p("id", "h1"), 404).await;
    let remove = delete("/api/v1/admin/held-releases/{id}").p("id", "h3");
    g.send(remove.clone().q("blocklist=later"), 400).await;
    g.send(remove.clone(), 204).await;
    g.send(remove, 404).await;
}
