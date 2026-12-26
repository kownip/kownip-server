//! Playback: start, the signed links, progress and downloads.

use serde_json::{json, Value};

use super::world::World;
use super::{delete, get, post, put, Gate, Report, Req};

pub(super) fn profile() -> Value {
    json!({"protocols": ["hls"], "packagers": ["fmp4", "mpegts"],
           "video_codecs": ["h264"], "audio_codecs": ["aac", "eac3"],
           "subtitle_formats": ["vtt"], "max_width": 3840, "max_height": 2160})
}

/// The request for a signed link `/video/<token>/<path>`.
pub(super) fn link(url: &str) -> Req {
    let rest = url
        .strip_prefix("/video/")
        .unwrap_or_else(|| panic!("link {url}"));
    let (token, path) = rest.split_once('/').expect("token and path");
    get("/video/{token}/{path}")
        .anon()
        .p("token", token)
        .p("path", path)
}

async fn started(g: &Gate, item: &str, body: Value, status: u16) -> super::Answer {
    g.send(
        post("/api/v1/items/{id}/playback").p("id", item).json(body),
        status,
    )
    .await
}

pub(super) async fn run() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let start = started(
        g,
        &w.batman,
        json!({"profile": profile(), "file_id": w.batman_file, "client_name": "gate",
               "client_version": "1.2.3", "player_id": "tab-1",
               "preferences": {"audio_languages": ["ger"], "subtitle_languages": ["eng"], "subtitle_mode": "on"}}),
        200,
    )
    .await;
    let url = start.s("url");
    g.send(link(&url), 200).await;
    started(
        g,
        &w.episode,
        json!({"profile": profile(), "quality": "original"}),
        200,
    )
    .await;
    started(
        g,
        &w.batman,
        json!({"profile": profile(), "client_version": "v".repeat(65)}),
        400,
    )
    .await;
    session_calls(&w).await;
    // Burning in needs ffmpeg.
    started(
        g,
        &w.episode,
        json!({"profile": profile(), "burn_subtitle": 2}),
        422,
    )
    .await;
    started(g, &w.batman, json!({"profile": {"protocols": []}}), 400).await;
    // Device limits: H.264 High at level 4.0 with stereo AAC fits these; a
    // level 3.1 decoder gets a transcode that names the limit.
    let mut limited = profile();
    limited["video_limits"] = json!([{"codec": "h264", "profiles": ["main", "high"],
        "max_level": 41, "max_bit_depth": 8, "hdr": []}]);
    limited["audio_limits"] = json!([{"codec": "aac", "max_channels": 2}]);
    limited["max_bitrate_bps"] = json!(20_000_000);
    let fits = started(
        g,
        &w.batman,
        json!({"profile": limited.clone(), "file_id": w.batman_file}),
        200,
    )
    .await;
    assert_eq!(fits.json["mode"], "remux", "{}", fits.json);
    limited["video_limits"][0]["max_level"] = json!(31);
    let over = started(
        g,
        &w.batman,
        json!({"profile": limited, "file_id": w.batman_file}),
        200,
    )
    .await;
    assert_eq!(
        over.json["transcode_reason"], "codec_level",
        "{}",
        over.json
    );
    started(
        g,
        &w.batman,
        json!({"profile": profile(), "burn_subtitle": 9}),
        400,
    )
    .await;
    // An explicit audio track wins over the language preference.
    let picked = started(
        g,
        &w.batman,
        json!({"profile": profile(), "file_id": w.batman_file, "audio_track": 1,
               "preferences": {"audio_languages": ["ger"]}}),
        200,
    )
    .await;
    assert_eq!(picked.json["tracks"]["audio"], 1, "{}", picked.json);
    started(
        g,
        &w.batman,
        json!({"profile": profile(), "file_id": w.batman_file, "audio_track": 9}),
        400,
    )
    .await;

    g.send(get("/api/v1/items/{id}/segments").p("id", &w.batman), 200)
        .await;
    let put_progress = |item: &str, item_file: &str, position: i64, watched: bool| {
        put("/api/v1/items/{id}/progress").p("id", item).json(
            json!({"position_ms": position, "duration_ms": 600_000, "watched": watched,
                   "file_id": item_file, "player": {"id": "gate-player", "seq": 1}}),
        )
    };
    g.send(put_progress(&w.batman, &w.batman_file, 120_000, false), 200)
        .await;
    g.send(get("/api/v1/items/{id}/progress").p("id", &w.batman), 200)
        .await;
    g.send(
        put_progress(&w.episode, &w.episode_file, 600_000, true),
        200,
    )
    .await;
    // The dashboard's recently watched names both: a film part-way, an episode finished.
    let dash = g
        .send(get("/api/v1/admin/dashboard").q("watching=5"), 200)
        .await;
    let watching = dash.json["watching"]["items"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(watching.len(), 2, "{}", dash.json["watching"]);
    assert_eq!(
        watching[0]["item"]["kind"], "episode",
        "newest first: {}",
        dash.json["watching"]
    );
    assert_eq!(watching[0]["watched"], true);
    assert_eq!(watching[1]["item"]["id"], json!(w.batman));
    assert_eq!(watching[1]["position_ms"], 120_000);
    g.send(
        put("/api/v1/items/{id}/progress")
            .p("id", &w.batman)
            .json(json!({"position_ms": -1, "duration_ms": 0})),
        400,
    )
    .await;
    // The next episode has no file, then one after it has.
    let play = json!({"profile": profile()});
    let next = started(g, &w.episode2, play.clone(), 200).await;
    assert!(next.json["next_missing"].is_object(), "{}", next.json);
    let half = put("/api/v1/items/{id}/progress").p("id", &w.episode2);
    let half = half.json(json!({"position_ms": 600_000, "duration_ms": 600_000, "watched": true}));
    g.send(half, 200).await;
    let overview = async || {
        g.send(get("/api/v1/continue-watching"), 200).await;
        g.send(get("/api/v1/series/{id}/progress").p("id", &w.series), 200)
            .await;
    };
    overview().await;
    let fourth = "Breaking Bad (2008)/Season 01/Breaking Bad - S01E04.mkv";
    std::fs::write(w.shows_dir.join(fourth), "x").expect("write");
    World::job(g, &format!("/api/v1/libraries/{}/scan", w.shows)).await;
    let next = started(g, &w.episode2, play, 200).await;
    assert!(
        next.json["next_episode"]["skipped"][0].is_object(),
        "{}",
        next.json
    );
    overview().await;
    let card = "/api/v1/continue-watching/{id}";
    g.send(delete(card).p("id", &w.episode), 204).await;
    g.send(put(card).p("id", &w.episode), 204).await;
    g.send(delete(card).p("id", "nope"), 404).await;
    g.send(put(card).p("id", "nope"), 404).await;
    g.send(
        delete("/api/v1/items/{id}/progress").p("id", &w.episode),
        204,
    )
    .await;

    let download = g
        .send(
            post("/api/v1/files/{id}/download").p("id", &w.batman_file),
            200,
        )
        .await;
    let file = download.s("url");
    g.send(link(&file), 200).await;
    g.send(link(&file).header("range", "bytes=0-3"), 206).await;
    g.send(link(&file).header("range", "bytes=999999-"), 416)
        .await;
    // The answers without JSON: no such path, a bad token, another file's.
    let (token, path) = url["/video/".len()..]
        .split_once('/')
        .expect("token and path");
    g.send(link(&url.replace("master.m3u8", "nothing")), 404)
        .await;
    g.send(link(&format!("/video/x{token}/{path}")), 401).await;
    g.send(link(&url.replace(&w.batman_file, &w.episode_file)), 403)
        .await;
    // Direct play: a profile that plays Matroska files gets the file itself,
    // on the same kind of signed link, and the streams list says direct.
    let mut direct_profile = profile();
    direct_profile["direct_containers"] = json!(["mkv"]);
    let direct = started(
        g,
        &w.batman,
        json!({"profile": direct_profile, "file_id": w.batman_file, "client_name": "gate"}),
        200,
    )
    .await;
    assert_eq!(direct.json["mode"], "direct", "{}", direct.json);
    assert_eq!(direct.json["protocol"], "file", "{}", direct.json);
    assert_eq!(direct.json["container"], "matroska", "{}", direct.json);
    let played = direct.s("url");
    let whole = g.send(link(&played), 200).await;
    assert!(
        !whole
            .header("content-disposition")
            .starts_with("attachment"),
        "a player's file is not a download: {:?}",
        whole.header("content-disposition")
    );
    let part = g
        .send(link(&played).header("range", "bytes=0-3"), 206)
        .await;
    assert_eq!(part.bytes.len(), 4);
    g.send(link(&played.replace(&w.batman_file, &w.episode_file)), 403)
        .await;
    let streams = g.send(get("/api/v1/admin/streams"), 200).await;
    let modes: Vec<&Value> = streams.json["items"]
        .as_array()
        .map(|items| items.iter().map(|item| &item["mode"]).collect())
        .unwrap_or_default();
    assert!(modes.contains(&&json!("direct")), "{}", streams.json);
    // The player closes: its session ends, only for its own user; a second
    // stop of a session that ended is not an error.
    let session = direct.s("session_id");
    let stop = || delete("/api/v1/playback/sessions/{id}").p("id", &session);
    g.send(stop().viewer(), 404).await;
    g.send(stop(), 204).await;
    g.send(stop(), 204).await;
    // An on-demand file whose source is gone.
    let gone = g
        .send(
            post("/api/v1/files/{id}/download").p("id", &w.dune_file),
            200,
        )
        .await;
    g.send(link(&gone.s("url")), 503).await;
    w.g.report()
}

/// The answers of `/video/` that only the real engine gives.
pub(super) async fn real_engine() -> Report {
    let (env, library) = crate::server::app_tests_media::scanned().await;
    let g = Gate::over(env).await;
    let movies = g.env.app.store.list_movies(&library).await.expect("movies");
    let start = started(&g, &movies[0].id, json!({"profile": profile()}), 200).await;
    let url = start.s("url");
    g.send(link(&url), 200).await;
    for path in [
        "/api/v1/activity",
        "/api/v1/admin/streams",
        "/api/v1/admin/dashboard",
    ] {
        g.send(get(path), 200).await;
    }
    // The file has no ninth video track.
    let (folder, _) = url.rsplit_once('/').expect("a path");
    g.send(link(&format!("{folder}/index-v9.m3u8")), 400).await;
    g.report()
}

/// Saving titles on a device. The episode has parts to skip.
pub(super) async fn saves(w: &World) {
    let g = &w.g;
    let ask = |items: Value, accept: Value| {
        post("/api/v1/saves").json(json!({
            "items": items, "accept": accept, "profile": profile(), "device_id": "gate-phone",
            "preferences": {"subtitle_languages": ["eng"], "subtitle_mode": "on"}}))
    };
    let made = g
        .send(
            ask(
                json!([{"item_id": w.episode}, {"item_id": "nope"}]),
                json!(["hls"]),
            ),
            200,
        )
        .await;
    let save = &made.json["items"][0]["save"];
    assert_eq!(save["kind"], "hls", "{}", made.json);
    assert_eq!(made.json["items"][1]["refusal"]["reason"], "not_found");
    g.send(ask(json!([]), json!(["hls"])), 400).await;
    let id = save["id"].as_str().expect("id").to_string();
    let url = save["url"].as_str().expect("url").to_string();
    g.send(link(&url), 200).await;

    let check = |body: Value| post("/api/v1/saves/check").json(body);
    let checked = g.send(check(json!({"ids": [id, "nope"]})), 200).await;
    assert_eq!(checked.json["saves"][0]["status"], "ok", "{}", checked.json);
    assert_eq!(checked.json["saves"][1]["status"], "denied");
    g.send(check(json!({"ids": []})), 400).await;

    // The file is out of reach, and then another one.
    let path = w
        .shows_dir
        .join("Breaking Bad (2008)/Season 01/Breaking Bad - S01E01 - Pilot.mkv");
    let bytes = std::fs::read(&path).expect("the episode");
    let fresh = async |device: &str| {
        let mut ask = ask(json!([{"item_id": w.episode}]), json!(["hls"]));
        if let super::Payload::Json(body) = &mut ask.payload {
            body["device_id"] = json!(device);
        }
        let made = g.send(ask, 200).await;
        let save = &made.json["items"][0]["save"];
        save["url"].as_str().expect("url").to_string()
    };
    let (away, changed) = (fresh("away").await, fresh("changed").await);
    let modified = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .expect("time");
    std::fs::remove_file(&path).expect("remove");
    g.send(link(&away), 503).await;
    std::fs::write(&path, "another file").expect("write");
    g.send(link(&changed), 410).await;
    std::fs::write(&path, bytes).expect("write");
    let file = std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("open");
    file.set_modified(modified).expect("time");

    let gone = delete("/api/v1/saves/{id}").p("id", &id);
    g.send(gone, 204).await;
    g.send(link(&url), 403).await;
}

/// The calls a player makes about its own session: a report, and stop.
async fn session_calls(w: &World) {
    let g = &w.g;
    let views = g
        .env
        .app
        .sessions
        .snapshot(moss_platform::timestamp::Timestamp::now());
    let id = views.first().expect("a session").session.id.clone();
    let report = |id: &str, body: Value| {
        post("/api/v1/playback/sessions/{id}/report")
            .p("id", id)
            .json(body)
    };
    g.send(
        report(
            &id,
            json!({"first_frame": true, "first_frame_ms": 640, "stall_count": 1,
                   "stall_ms": 900, "played_ms": 120_000,
                   "error": {"code": "MEDIA_ERR_NETWORK", "message": "segment failed"}}),
        ),
        204,
    )
    .await;
    g.send(report(&id, json!({"first_frame": false})), 204)
        .await;
    g.send(report(&id, json!({"first_frame_ms": 5})), 400).await;
    g.send(
        report(&id, json!({"first_frame": true, "stall_count": -1})),
        400,
    )
    .await;
    g.send(report("no-such-session", json!({"first_frame": true})), 404)
        .await;
    g.send(
        delete("/api/v1/playback/sessions/{id}").p("id", "no-such-session"),
        404,
    )
    .await;
    g.send(delete("/api/v1/playback/sessions/{id}").p("id", &id), 204)
        .await;
    g.send(delete("/api/v1/playback/sessions/{id}").p("id", &id), 204)
        .await;
}
