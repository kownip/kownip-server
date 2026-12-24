//! The insights endpoints over a real database: a week of made-up history,
//! each answer checked, the filters, and the 400s.

use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use http::{Method, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use moss_platform::api;
use moss_platform::db::{dbtest, Db};
use moss_platform::timestamp::Timestamp;
use moss_playback::history::{self, Row};

use super::Handler;
use crate::metricshistory::{daily::Daily, Sample};

const MIN: i64 = 60_000;

fn at(text: &str) -> Timestamp {
    Timestamp(
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("time")
            .timestamp_millis(),
    )
}

struct Env {
    router: axum::routing::Router,
    _db: dbtest::TestDb,
}

async fn exec(db: &Db, sql: &str) {
    db.execute(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A session: `started` and its length in minutes; watch time and
/// completion as a close left them.
#[allow(clippy::too_many_arguments)]
fn session(
    id: &str,
    user: &str,
    owner: (&str, &str),
    started: &str,
    minutes: i64,
    watch_min: i64,
    completed: bool,
    mode: &str,
) -> Row {
    let started = at(started);
    let (kind, owner_id) = owner;
    Row {
        session_id: id.to_string(),
        user_id: user.to_string(),
        owner_kind: kind.to_string(),
        owner_id: owner_id.to_string(),
        series_id: if kind == "episode" { "s1" } else { "" }.to_string(),
        library_id: if kind == "episode" { "l2" } else { "l1" }.to_string(),
        file_id: "f".to_string(),
        client_name: "TV".to_string(),
        mode: mode.to_string(),
        transcode_reason: String::new(),
        video_codec: "h264".to_string(),
        video_width: 1920,
        video_height: 1080,
        duration_ms: 100 * MIN,
        started_at: started,
        last_seen_at: Timestamp(started.0 + minutes * MIN),
        ended_at: Some(Timestamp(started.0 + minutes * MIN)),
        watch_ms: watch_min * MIN,
        completed,
        bytes: 100,
        ..Row::default()
    }
}

async fn env() -> Env {
    let db = dbtest::open_test_db().await;
    let d = db.db();
    let ms = |text: &str| at(text).0;
    exec(
        d,
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES \
             ('u1', 'ann', 'Ann', 0, 0), ('u2', 'bob', 'Bob', 0, 0)",
    )
    .await;
    exec(
        d,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES \
             ('l1', 'Films', 'movies', '/films', 0), ('l2', 'Shows', 'shows', '/shows', 0)",
    )
    .await;
    exec(d, &format!(
        "INSERT INTO movies (id, library_id, title, sort_title, year, genres, content_rating, added_at, updated_at) VALUES \
         ('m1', 'l1', 'Alien', 'alien', 1979, '[\"Horror\",\"Science Fiction\"]', 'R', {}, 0), \
         ('m2', 'l1', 'Brazil', 'brazil', 1985, '[\"Comedy\"]', 'PG', {}, 0), \
         ('m3', 'l1', 'Casablanca', 'casablanca', 1942, '[\"Drama\"]', NULL, {}, 0)",
        ms("2026-02-01T00:00:00Z"), ms("2026-03-02T10:00:00Z"), ms("2026-03-03T10:00:00Z"))).await;
    exec(d, &format!(
        "INSERT INTO series (id, library_id, title, sort_title, year, genres, content_rating, added_at, updated_at) VALUES \
         ('s1', 'l2', 'Dark', 'dark', 2017, '[\"Drama\",\"Mystery\"]', 'TV-MA', {}, 0)",
        ms("2026-01-01T00:00:00Z"))).await;
    exec(
        d,
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES \
             ('se1', 's1', 1, 0, 0)",
    )
    .await;
    exec(d, &format!(
        "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) VALUES \
         ('e1', 'se1', 's1', 1, 'Secrets', {0}, 0), ('e2', 'se1', 's1', 2, 'Lies', {0}, 0)",
        ms("2026-03-04T10:00:00Z"))).await;
    exec(d, &format!(
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) VALUES \
         ('f2', 'movie', 'm2', 'l1', 'b.mkv', 1000, 0, 'v', {}), \
         ('fe1', 'episode', 'e1', 'l2', 'e1.mkv', 500, 0, 'v', {})",
        ms("2026-03-02T10:00:00Z"), ms("2026-03-04T10:00:00Z"))).await;
    exec(d, &format!(
        "INSERT INTO issues (id, created_at, updated_at, reporter_id, reporter_name, code, status, title, note, report) VALUES \
         ('i0', {}, 0, 'u1', 'Ann', 'probe_failed', 'open', 'Old', '', ''), \
         ('i1', {}, 0, 'u1', 'Ann', 'probe_failed', 'open', 'Alien did not start', '', ''), \
         ('i2', {}, 0, 'u2', 'Bob', 'probe_failed', 'resolved', 'Brazil did not start', '', ''), \
         ('i3', {}, 0, 'u1', 'Ann', 'source_unavailable', 'open', 'Dark is gone', '', '')",
        ms("2026-02-20T00:00:00Z"), ms("2026-03-02T12:00:00Z"),
        ms("2026-03-05T12:00:00Z"), ms("2026-03-06T12:00:00Z"))).await;

    let store = history::Store::new(d.clone());
    let mut rows = vec![
        // Ann watches Alien over two evenings: one viewing, completed.
        session(
            "h1",
            "u1",
            ("movie", "m1"),
            "2026-03-01T20:00:00Z",
            50,
            45,
            false,
            "remux",
        ),
        session(
            "h2",
            "u1",
            ("movie", "m1"),
            "2026-03-02T10:00:00Z",
            45,
            40,
            true,
            "transcode",
        ),
        // Bob opens Alien and gets nothing.
        session(
            "h3",
            "u2",
            ("movie", "m1"),
            "2026-03-03T09:00:00Z",
            0,
            0,
            false,
            "remux",
        ),
        session(
            "h4",
            "u2",
            ("episode", "e1"),
            "2026-03-04T21:00:00Z",
            25,
            20,
            false,
            "remux",
        ),
        session(
            "h5",
            "u1",
            ("movie", "m2"),
            "2026-03-05T08:00:00Z",
            5,
            5,
            false,
            "transcode",
        ),
        session(
            "h6",
            "u2",
            ("movie", "m2"),
            "2026-03-05T09:00:00Z",
            3,
            3,
            true,
            "remux",
        ),
        session(
            "h7",
            "u1",
            ("movie", "m2"),
            "2026-03-06T09:00:00Z",
            1,
            1,
            false,
            "remux",
        ),
    ];
    rows[1].client_name = "Phone".to_string();
    rows[1].transcode_reason = "video_codec".to_string();
    rows[1].video_codec = "hevc".to_string();
    rows[1].video_width = 3840;
    rows[1].video_height = 2160;
    rows[1].bytes = 300;
    rows[2].client_name = String::new();
    rows[2].video_codec = String::new();
    rows[2].video_width = 0;
    rows[2].video_height = 0;
    rows[2].bytes = 0;
    rows[4].client_name = "Phone".to_string();
    // How each session was delivered and how it ended.
    rows[0].play_method = "direct_play".to_string();
    rows[0].end_reason = "stopped".to_string();
    rows[0].client_version = "1.0".to_string();
    rows[0].subtitle_delivery = "none".to_string();
    rows[0].audio_action = "copy".to_string();
    rows[1].play_method = "transcode".to_string();
    rows[1].end_reason = "idle".to_string();
    rows[1].client_version = "2.1".to_string();
    rows[1].remote = true;
    rows[1].encoder_kind = "hardware".to_string();
    rows[1].encoder = "h264_videotoolbox".to_string();
    rows[1].tone_mapped = true;
    rows[1].subtitle_delivery = "burned".to_string();
    rows[1].burned_subtitle_format = "pgs".to_string();
    rows[1].out_width = 1920;
    rows[1].out_height = 1080;
    rows[1].audio_action = "convert".to_string();
    rows[3].play_method = "direct_stream".to_string();
    rows[3].end_reason = "expired".to_string();
    rows[3].client_version = "1.0".to_string();
    rows[3].subtitle_delivery = "stream".to_string();
    rows[3].audio_action = "convert".to_string();
    rows[4].play_method = "transcode".to_string();
    rows[4].end_reason = "idle".to_string();
    rows[4].client_version = "2.0".to_string();
    rows[4].encoder_kind = "software".to_string();
    rows[4].encoder = "libx264".to_string();
    rows[4].subtitle_delivery = "none".to_string();
    rows[4].out_width = 1280;
    rows[4].out_height = 720;
    rows[4].audio_action = "copy".to_string();
    for row in &rows {
        store.save(row).await.expect("history row");
    }

    let refusals = history::refusals::Store::new(d.clone());
    for (user, title, reason, client, time) in [
        ("u1", "m1", "cannot_play", "Phone", "2026-03-02T09:00:00Z"),
        ("u1", "e1", "cannot_play", "Phone", "2026-03-04T09:00:00Z"),
        ("u2", "m2", "no_playable_file", "", "2026-03-05T09:00:00Z"),
        // Before the range: not counted.
        ("u2", "m2", "cannot_play", "TV", "2026-02-20T09:00:00Z"),
    ] {
        refusals
            .add(&history::refusals::Refusal {
                user_id: user.to_string(),
                title_id: title.to_string(),
                reason: reason.to_string(),
                client_name: client.to_string(),
                refused_at: at(time),
            })
            .await
            .expect("refusal");
    }
    let reports = history::reports::Store::new(d.clone());
    for (session, user, time, first, error, stalls) in [
        ("h2", "u1", "2026-03-02T10:30:00Z", true, "", 2),
        ("h3", "u2", "2026-03-03T09:01:00Z", false, "decode_error", 0),
        ("h5", "u1", "2026-03-05T08:04:00Z", false, "decode_error", 1),
    ] {
        reports
            .save(&history::reports::Report {
                session_id: session.to_string(),
                user_id: user.to_string(),
                reported_at: at(time),
                first_frame: first,
                first_frame_ms: first.then_some(1200),
                error_code: error.to_string(),
                error_message: if error.is_empty() {
                    String::new()
                } else {
                    "bad frame".to_string()
                },
                stall_count: stalls,
                stall_ms: stalls * 500,
                played_ms: 60_000,
            })
            .await
            .expect("report");
    }

    let daily = Daily::new(d.clone());
    for (time, streams, rate) in [
        ("2026-03-01T20:10:00Z", 2, 500.0),
        ("2026-03-02T10:05:00Z", 3, 800.0),
        ("2026-03-02T10:15:00Z", 3, 100.0),
    ] {
        daily.record(&Sample {
            time: at(time),
            out_bytes_per_s: rate,
            bytes: Some(1_000),
            streams: Some(streams),
            transcodes: Some(1),
            ..Sample::default()
        });
    }
    daily.flush().await.expect("daily");

    let mut mux = api::Mux::new();
    let live = Arc::new(|_now: Timestamp| HashSet::from(["u2".to_string()])) as super::LiveFn;
    Handler::new(d.clone(), live)
        .with_now(|| at("2026-03-08T00:00:00Z"))
        .routes(&mut mux);
    Env {
        router: moss_catalog::testing::with_users(mux.router()),
        _db: db,
    }
}

const RANGE: &str = "from=2026-03-01T00:00:00Z&to=2026-03-08T00:00:00Z";

impl Env {
    async fn get(&self, path: &str, query: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/admin/insights/{path}?{query}"))
            .header("X-User", "root")
            .header("X-Admin", "1")
            .body(Body::empty())
            .expect("request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn ok(&self, path: &str, query: &str) -> Value {
        let (status, body) = self.get(path, query).await;
        assert_eq!(status, StatusCode::OK, "{path}?{query}: {body}");
        body
    }
}

#[tokio::test]
async fn playback() {
    let env = env().await;
    let body = env.ok("playback", RANGE).await;
    assert_eq!(
        body["range"],
        json!({"from": "2026-03-01T00:00:00Z", "to": "2026-03-08T00:00:00Z", "tz": "UTC",
               "bucket": "day", "history_since": "2026-03-01T20:00:00Z"})
    );
    assert_eq!(
        body["summary"],
        json!({"plays": 5, "movie_plays": 4, "episode_plays": 1, "watch_ms": 114 * MIN,
               "completed": 2, "peak_streams": 3, "peak_at": "2026-03-02T10:05:00Z"})
    );
    let series = body["series"].as_array().expect("series");
    assert_eq!(series.len(), 7);
    // Alien's viewing counts on the 1st, the day it began, with all its time,
    // as a direct play (the longer session was the remux).
    assert_eq!(
        series[0],
        json!({"start": "2026-03-01T00:00:00Z", "movie_plays": 1, "episode_plays": 0,
               "movie_watch_ms": 85 * MIN, "episode_watch_ms": 0, "direct_plays": 1,
               "direct_stream_plays": 0, "transcode_plays": 0, "direct_watch_ms": 85 * MIN,
               "direct_stream_watch_ms": 0, "transcode_watch_ms": 0, "people": 1})
    );
    // The 4th: Bob's episode, sent as a direct stream.
    assert_eq!(series[3]["direct_stream_plays"], 1);
    assert_eq!(series[3]["direct_stream_watch_ms"], 20 * MIN);
    assert_eq!(series[3]["direct_plays"], 0);
    // The 5th: Ann's transcode and Bob's direct play of Brazil.
    assert_eq!(series[4]["movie_plays"], 2);
    assert_eq!(series[4]["people"], 2);
    assert_eq!(series[4]["transcode_plays"], 1);
    // The 2nd and 3rd hold no play (a continued viewing, a failed start).
    assert_eq!(series[1]["movie_plays"], 0);
    assert_eq!(series[2]["movie_plays"], 0);
    let hours = body["hours"].as_array().expect("hours");
    assert_eq!(hours.len(), 168);
    // 2026-03-01 is a Sunday: 20:00 is hour 6 * 24 + 20.
    assert_eq!(hours[164], 1);
    assert_eq!(hours.iter().map(|h| h.as_i64().unwrap()).sum::<i64>(), 5);
    assert_eq!(
        body["peaks"],
        json!([
            {"day": "2026-03-01", "peak_streams": 2, "peak_transcodes": 1, "peak_bytes_per_s": 500, "bytes": 1000},
            {"day": "2026-03-02", "peak_streams": 3, "peak_transcodes": 1, "peak_bytes_per_s": 800, "bytes": 2000}
        ])
    );
}

#[tokio::test]
async fn playback_in_a_zone_and_filtered() {
    let env = env().await;
    let body = env
        .ok("playback", &format!("{RANGE}&tz=Europe/Berlin"))
        .await;
    assert_eq!(body["range"]["tz"], "Europe/Berlin");
    let series = body["series"].as_array().expect("series");
    // 00:00 UTC is 01:00 in Berlin: the first bucket starts before from, and
    // the last one holds the final hour.
    assert_eq!(series.len(), 8);
    assert_eq!(series[0]["start"], "2026-03-01T00:00:00+01:00");
    assert_eq!(series[7]["start"], "2026-03-08T00:00:00+01:00");
    // 20:00 UTC on Sunday is 21:00 in Berlin.
    assert_eq!(body["hours"][6 * 24 + 21], 1);

    let shows = env.ok("playback", &format!("{RANGE}&library_id=l2")).await;
    assert_eq!(shows["summary"]["plays"], 1);
    assert_eq!(shows["summary"]["episode_plays"], 1);
    // The daily peaks are whole-server.
    assert_eq!(shows["peaks"].as_array().unwrap().len(), 2);
    let bob = env.ok("playback", &format!("{RANGE}&user_id=u2")).await;
    assert_eq!(bob["summary"]["plays"], 2);
    let nobody = env
        .ok("playback", &format!("{RANGE}&library_id=nope"))
        .await;
    assert_eq!(nobody["summary"]["plays"], 0);
    assert_eq!(nobody["series"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn titles() {
    let env = env().await;
    let body = env.ok("titles", RANGE).await;
    assert_eq!(body["sort"], "plays");
    assert_eq!(
        body["movies"],
        json!([
            {"title": {"kind": "movie", "id": "m2", "title": "Brazil", "year": 1985},
             "plays": 3, "watch_ms": 9 * MIN, "viewers": 2, "completed": 1},
            {"title": {"kind": "movie", "id": "m1", "title": "Alien", "year": 1979},
             "plays": 1, "watch_ms": 85 * MIN, "viewers": 1, "completed": 1}
        ])
    );
    assert_eq!(
        body["shows"],
        json!([{"title": {"kind": "series", "id": "s1", "title": "Dark", "year": 2017},
                "plays": 1, "watch_ms": 20 * MIN, "viewers": 1, "completed": 0}])
    );
    assert_eq!(
        body["libraries"],
        json!([
            {"id": "l1", "name": "Films", "plays": 4, "watch_ms": 94 * MIN, "viewers": 2},
            {"id": "l2", "name": "Shows", "plays": 1, "watch_ms": 20 * MIN, "viewers": 1}
        ])
    );
    // Only Brazil has three plays; two did not complete.
    assert_eq!(body["unfinished"].as_array().unwrap().len(), 1);
    assert_eq!(body["unfinished"][0]["title"]["id"], "m2");

    let by_watch = env.ok("titles", &format!("{RANGE}&sort=watch")).await;
    assert_eq!(by_watch["sort"], "watch");
    assert_eq!(by_watch["movies"][0]["title"]["id"], "m1");
}

#[tokio::test]
async fn library() {
    let env = env().await;
    let body = env.ok("library", RANGE).await;
    // Brazil was added on the 2nd at 10:00 and first played on the 5th at
    // 08:00: 2 days and 22 hours.
    assert_eq!(
        body["summary"],
        json!({"titles_played": 3, "added": 2, "added_played": 1,
               "median_first_play_ms": (2 * 24 + 22) * 60 * MIN, "never_started": 1})
    );
    let added = body["added"].as_array().expect("added");
    assert_eq!(added.len(), 7);
    assert_eq!(
        added[1],
        json!({"start": "2026-03-02T00:00:00Z", "movies": 1, "shows": 0, "episodes": 0, "bytes": 1000})
    );
    assert_eq!(added[3]["episodes"], 2);
    assert_eq!(added[3]["bytes"], 500);
    assert_eq!(
        body["coverage"],
        json!([
            {"id": "l1", "name": "Films", "titles": 3, "played": 2},
            {"id": "l2", "name": "Shows", "titles": 1, "played": 1}
        ])
    );
    assert_eq!(
        body["unplayed"],
        json!([{"title": {"kind": "movie", "id": "m3", "title": "Casablanca", "year": 1942},
                "added_at": "2026-03-03T10:00:00Z"}])
    );
    assert_eq!(
        body["genres"],
        json!([
            {"name": "Comedy", "count": 3}, {"name": "Drama", "count": 1},
            {"name": "Horror", "count": 1}, {"name": "Mystery", "count": 1},
            {"name": "Science Fiction", "count": 1}
        ])
    );
    // Bob started Alien, Brazil and Dark: only Casablanca is left for him.
    let bob = env.ok("library", &format!("{RANGE}&user_id=u2")).await;
    assert_eq!(bob["summary"]["never_started"], 1);
    let shows = env.ok("library", &format!("{RANGE}&library_id=l2")).await;
    assert_eq!(shows["coverage"].as_array().unwrap().len(), 1);
    assert_eq!(shows["summary"]["added"], 0);
    assert_eq!(shows["added"][3]["episodes"], 2);
}

/// The history keeps a deleted title's plays. Coverage counts only the titles
/// that exist, each in the library that holds it now.
#[tokio::test]
async fn coverage_leaves_out_deleted_titles() {
    let env = env().await;
    let d = env._db.db();
    exec(d, "DELETE FROM movies WHERE id IN ('m2', 'm3')").await;
    let body = env.ok("library", RANGE).await;
    assert_eq!(
        body["coverage"][0],
        json!({"id": "l1", "name": "Films", "titles": 1, "played": 1})
    );

    exec(d, "UPDATE movies SET library_id = 'l2' WHERE id = 'm1'").await;
    let body = env.ok("library", RANGE).await;
    assert_eq!(
        body["coverage"],
        json!([
            {"id": "l1", "name": "Films", "titles": 0, "played": 0},
            {"id": "l2", "name": "Shows", "titles": 2, "played": 2}
        ])
    );
}

#[tokio::test]
async fn people() {
    let env = env().await;
    let body = env.ok("people", RANGE).await;
    assert_eq!(
        body["summary"],
        json!({"active_users": 2, "plays": 5, "watch_ms": 114 * MIN})
    );
    let users = body["users"].as_array().expect("users");
    assert_eq!(users[0]["name"], "Ann");
    assert_eq!(users[0]["plays"], 3);
    assert_eq!(users[0]["watch_ms"], 91 * MIN);
    assert_eq!(users[0]["live"], false);
    assert_eq!(users[0]["top_title"]["id"], "m1");
    assert_eq!(users[0]["last_seen_at"], "2026-03-06T09:01:00Z");
    let direct = users[0]["direct_pct"].as_f64().unwrap();
    assert!((direct - 200.0 / 3.0).abs() < 1e-9, "{direct}");
    assert_eq!(users[1]["name"], "Bob");
    assert_eq!(users[1]["live"], true);
    assert_eq!(users[1]["completed_pct"], 50.0);
    let bob = env.ok("people", &format!("{RANGE}&user_id=u2")).await;
    assert_eq!(bob["users"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn devices() {
    let env = env().await;
    let body = env.ok("devices", RANGE).await;
    assert_eq!(
        body["summary"],
        json!({"sessions": 7, "direct": 5, "direct_play": 4, "direct_stream": 1, "transcode": 2})
    );
    assert_eq!(
        body["clients"],
        json!([
            {"name": "TV", "sessions": 4, "direct_play": 3, "direct_stream": 1, "transcode": 0, "last_seen_at": "2026-03-06T09:01:00Z"},
            {"name": "Phone", "sessions": 2, "direct_play": 0, "direct_stream": 0, "transcode": 2, "last_seen_at": "2026-03-05T08:05:00Z"},
            {"name": "Unknown client", "sessions": 1, "direct_play": 1, "direct_stream": 0, "transcode": 0, "last_seen_at": "2026-03-03T09:00:00Z"}
        ])
    );
    // The same clients by version: a client that sent none has an empty one.
    let versions: Vec<(String, String, i64)> = body["client_versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["name"].as_str().unwrap().to_string(),
                v["version"].as_str().unwrap().to_string(),
                v["sessions"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        versions,
        [
            ("TV".to_string(), String::new(), 2),
            ("TV".to_string(), "1.0".to_string(), 2),
            ("Phone".to_string(), "2.0".to_string(), 1),
            ("Phone".to_string(), "2.1".to_string(), 1),
            ("Unknown client".to_string(), String::new(), 1),
        ]
    );
    // min_sessions leaves out the rows with fewer sessions, not the totals.
    let busy = env.ok("devices", &format!("{RANGE}&min_sessions=2")).await;
    assert_eq!(ids_of(&busy["clients"], "name"), ["TV", "Phone"]);
    assert_eq!(busy["client_versions"].as_array().unwrap().len(), 2);
    assert_eq!(busy["summary"]["sessions"], 7);
    assert_eq!(busy["codecs"].as_array().unwrap().len(), 1);
    assert_eq!(
        body["reasons"],
        json!([{"name": "Unknown", "count": 1}, {"name": "video_codec", "count": 1}])
    );
    assert_eq!(
        body["resolutions"],
        json!([
            {"name": "2160p", "sessions": 1, "direct_play": 0, "direct_stream": 0, "transcode": 1},
            {"name": "1080p", "sessions": 5, "direct_play": 3, "direct_stream": 1, "transcode": 1},
            {"name": "Unknown", "sessions": 1, "direct_play": 1, "direct_stream": 0, "transcode": 0}
        ])
    );
    assert_eq!(
        body["codecs"],
        json!([
            {"name": "h264", "sessions": 5, "direct_play": 3, "direct_stream": 1, "transcode": 1},
            {"name": "Unknown", "sessions": 1, "direct_play": 1, "direct_stream": 0, "transcode": 0},
            {"name": "hevc", "sessions": 1, "direct_play": 0, "direct_stream": 0, "transcode": 1}
        ])
    );
}

#[tokio::test]
async fn bandwidth() {
    let env = env().await;
    let body = env.ok("bandwidth", RANGE).await;
    assert_eq!(
        body["summary"],
        json!({"bytes": 3000, "daily_avg_bytes": 1500, "peak_bytes_per_s": 800, "peak_day": "2026-03-02"})
    );
    assert_eq!(body["days"].as_array().unwrap().len(), 2);
    assert_eq!(
        body["users"],
        json!([{"id": "u1", "name": "Ann", "bytes": 600}, {"id": "u2", "name": "Bob", "bytes": 200}])
    );
    // What the transcodes did: two sessions, one on a hardware encoder.
    let t = &body["transcodes"];
    assert_eq!(t["sessions"], 2);
    assert_eq!(t["tone_mapped"], 1);
    assert_eq!(
        t["encoder_kinds"],
        json!([{"name": "hardware", "count": 1}, {"name": "software", "count": 1}])
    );
    assert_eq!(
        t["encoders"],
        json!([{"name": "h264_videotoolbox", "count": 1}, {"name": "libx264", "count": 1}])
    );
    assert_eq!(
        t["delivered"],
        json!([{"name": "1080p", "count": 1}, {"name": "720p", "count": 1}])
    );
    assert_eq!(
        t["subtitles"],
        json!([{"name": "none", "count": 2}, {"name": "burned", "count": 1}, {"name": "stream", "count": 1}])
    );
    assert_eq!(t["burned_formats"], json!([{"name": "pgs", "count": 1}]));
    assert_eq!(
        t["audio"],
        json!([{"name": "convert", "count": 2}, {"name": "copy", "count": 2}])
    );
    // Only the first transcode came from outside the local networks.
    assert_eq!(
        body["networks"],
        json!([{"name": "remote", "sessions": 1, "bytes": 300}, {"name": "local", "sessions": 6, "bytes": 500}])
    );
    // min_sessions keeps the people with that many sessions.
    let busy = env
        .ok("bandwidth", &format!("{RANGE}&min_sessions=5"))
        .await;
    assert_eq!(busy["users"], json!([]));
    assert_eq!(busy["transcodes"]["encoders"], json!([]));
    // A range with no daily record.
    let empty = env
        .ok(
            "bandwidth",
            "from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z",
        )
        .await;
    assert_eq!(
        empty["summary"],
        json!({"bytes": 0, "daily_avg_bytes": 0, "peak_bytes_per_s": 0, "peak_day": null})
    );
}

#[tokio::test]
async fn problems() {
    let env = env().await;
    let body = env.ok("problems", RANGE).await;
    assert_eq!(
        body["summary"],
        json!({"reported": 3, "open": 2, "failed_starts": 1, "sessions": 7, "refused_starts": 3})
    );
    let series = body["series"].as_array().expect("series");
    assert_eq!(series.len(), 7);
    assert_eq!(
        series[1],
        json!({"start": "2026-03-02T00:00:00Z", "reported": 1, "failed_starts": 0})
    );
    assert_eq!(series[2]["failed_starts"], 1);
    assert_eq!(
        body["codes"],
        json!([{"name": "probe_failed", "count": 2}, {"name": "source_unavailable", "count": 1}])
    );
    let recent: Vec<&str> = body["recent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(recent, ["i3", "i2", "i1"]);
    assert_eq!(
        body["failed_starts"],
        json!([{"user": "Bob", "title": "Alien (1979)", "client_name": "", "mode": "remux", "play_method": "direct_play",
                "started_at": "2026-03-03T09:00:00Z"}])
    );
    // Why sessions closed, and why they transcoded.
    assert_eq!(
        body["end_reasons"],
        json!([{"name": "idle", "count": 2}, {"name": "expired", "count": 1}, {"name": "stopped", "count": 1}])
    );
    assert_eq!(
        body["transcode_reasons"],
        json!([{"name": "Unknown", "count": 1}, {"name": "video_codec", "count": 1}])
    );
    // Refused starts: by reason, then by client and by user; the one before the range is left out.
    assert_eq!(body["refusals"]["group_by"], "reason");
    assert_eq!(
        body["refusals"]["groups"],
        json!([
            {"name": "cannot_play", "count": 2, "last_refused_at": "2026-03-04T09:00:00Z"},
            {"name": "no_playable_file", "count": 1, "last_refused_at": "2026-03-05T09:00:00Z"}
        ])
    );
    assert_eq!(
        body["refusals"]["recent"][0],
        json!({"user": "Bob", "title": "Brazil (1985)", "client_name": "",
               "reason": "no_playable_file", "refused_at": "2026-03-05T09:00:00Z"})
    );
    assert_eq!(body["refusals"]["recent"][1]["title"], "Dark S1E1");
    let by_client = env
        .ok("problems", &format!("{RANGE}&group_by=client"))
        .await;
    assert_eq!(by_client["refusals"]["group_by"], "client");
    assert_eq!(
        ids_of(&by_client["refusals"]["groups"], "name"),
        ["Phone", "Unknown client"]
    );
    let by_user = env.ok("problems", &format!("{RANGE}&group_by=user")).await;
    assert_eq!(by_user["refusals"]["groups"][0]["name"], "Ann");
    assert_eq!(by_user["refusals"]["groups"][0]["count"], 2);
    // What players reported.
    let reports = &body["player_reports"];
    assert_eq!(
        json!([
            reports["reports"],
            reports["without_first_frame"],
            reports["with_error"],
            reports["stalls"],
            reports["stalled_ms"],
            reports["median_first_frame_ms"]
        ]),
        json!([3, 2, 2, 3, 1500, 1200])
    );
    assert_eq!(
        reports["errors"],
        json!([{"name": "decode_error", "count": 2}])
    );
    assert_eq!(reports["recent"][0]["session_id"], "h5");
    assert_eq!(reports["recent"][0]["client_name"], "Phone");
    assert_eq!(reports["recent"][0]["user"], "Ann");
    assert_eq!(reports["recent"][2]["first_frame"], true);
    // The user filter narrows refusals and reports too.
    let bob = env.ok("problems", &format!("{RANGE}&user_id=u2")).await;
    assert_eq!(bob["summary"]["refused_starts"], 1);
    assert_eq!(bob["player_reports"]["reports"], 1);
    // min_sessions leaves out the reasons backed by fewer sessions.
    let few = env.ok("problems", &format!("{RANGE}&min_sessions=2")).await;
    assert_eq!(few["end_reasons"], json!([{"name": "idle", "count": 2}]));
    assert_eq!(few["transcode_reasons"], json!([]));
    // Issues follow the user filter, not the library filter.
    let shows = env.ok("problems", &format!("{RANGE}&library_id=l2")).await;
    assert_eq!(shows["summary"]["reported"], 3);
    assert_eq!(shows["summary"]["sessions"], 1);
    let ann = env.ok("problems", &format!("{RANGE}&user_id=u1")).await;
    assert_eq!(ann["summary"]["reported"], 2);
}

#[tokio::test]
async fn defaults_and_buckets() {
    let env = env().await;
    // No range: the 30 days before now, in days.
    let body = env.ok("playback", "").await;
    assert_eq!(body["range"]["to"], "2026-03-08T00:00:00Z");
    assert_eq!(body["range"]["from"], "2026-02-06T00:00:00Z");
    assert_eq!(body["range"]["bucket"], "day");
    assert_eq!(body["series"].as_array().unwrap().len(), 30);
    // A to past now is cut to now.
    let cut = env
        .ok(
            "playback",
            "from=2026-03-01T00:00:00Z&to=2027-01-01T00:00:00Z",
        )
        .await;
    assert_eq!(cut["range"]["to"], "2026-03-08T00:00:00Z");
    // Ninety days are weeks; a year is months.
    let weeks = env.ok("playback", "from=2025-12-08T00:00:00Z").await;
    assert_eq!(weeks["range"]["bucket"], "week");
    assert_eq!(weeks["series"][0]["start"], "2025-12-08T00:00:00Z");
    let months = env.ok("playback", "from=2025-03-08T00:00:00Z").await;
    assert_eq!(months["range"]["bucket"], "month");
    assert_eq!(months["series"][0]["start"], "2025-03-01T00:00:00Z");
    assert_eq!(months["series"].as_array().unwrap().len(), 13);
    // An offset is read as the instant it names.
    let offset = env
        .ok(
            "playback",
            "from=2026-03-01T01:00:00%2B01:00&to=2026-03-02T00:00:00Z",
        )
        .await;
    assert_eq!(offset["range"]["from"], "2026-03-01T00:00:00Z");
}

#[tokio::test]
async fn bad_parameters_are_400() {
    let env = env().await;
    for path in [
        "history",
        "playback",
        "titles",
        "library",
        "people",
        "devices",
        "bandwidth",
        "problems",
    ] {
        for (query, code) in [
            ("from=yesterday", "invalid_time"),
            ("to=2026-13-01T00:00:00Z", "invalid_time"),
            ("tz=Mars/Olympus", "invalid_time"),
            (
                "from=2026-03-05T00:00:00Z&to=2026-03-05T00:00:00Z",
                "invalid_window",
            ),
            ("from=2000-01-01T00:00:00Z", "invalid_window"),
        ] {
            let (status, body) = env.get(path, query).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}?{query}: {body}");
            assert_eq!(body["error"]["code"], code, "{path}?{query}: {body}");
        }
    }
    let (status, body) = env.get("titles", "sort=rating").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_sort");
    for (path, query, code) in [
        ("devices", "min_sessions=-1", "invalid_limit"),
        ("bandwidth", "min_sessions=many", "invalid_limit"),
        ("problems", "min_sessions=1000001", "invalid_limit"),
        ("problems", "group_by=title", "invalid_kind"),
        ("history", "play_method=remux", "invalid_kind"),
    ] {
        let (status, body) = env.get(path, query).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}?{query}: {body}");
        assert_eq!(body["error"]["code"], code, "{path}?{query}: {body}");
    }
}

#[tokio::test]
async fn an_empty_history() {
    let db = dbtest::open_test_db().await;
    let mut mux = api::Mux::new();
    Handler::new(db.db().clone(), Arc::new(|_| HashSet::new()))
        .with_now(|| at("2026-03-08T00:00:00Z"))
        .routes(&mut mux);
    let env = Env {
        router: moss_catalog::testing::with_users(mux.router()),
        _db: db,
    };
    let body = env.ok("playback", RANGE).await;
    assert_eq!(body["range"]["history_since"], Value::Null);
    assert_eq!(body["summary"]["peak_at"], Value::Null);
    assert_eq!(body["series"].as_array().unwrap().len(), 7);
    let library = env.ok("library", RANGE).await;
    assert_eq!(library["summary"]["median_first_play_ms"], Value::Null);
    let people = env.ok("people", RANGE).await;
    assert_eq!(people["users"], json!([]));
}

fn ids_of(list: &Value, key: &str) -> Vec<String> {
    list.as_array()
        .expect("list")
        .iter()
        .map(|item| item[key].as_str().expect("name").to_string())
        .collect()
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .expect("list")
        .iter()
        .map(|item| item["session_id"].as_str().expect("id").to_string())
        .collect()
}

#[tokio::test]
async fn history_lists_sessions_newest_first() {
    let env = env().await;
    let all = env.ok("history", RANGE).await;
    assert_eq!(
        ids(&all["items"]),
        ["h7", "h6", "h5", "h4", "h3", "h2", "h1"]
    );
    assert_eq!(all["next_cursor"], Value::Null);
    assert_eq!(all["range"]["bucket"], "day");
    assert_eq!(
        all["items"][3],
        json!({
            "session_id": "h4", "user_id": "u2", "user_name": "Bob",
            "title": {"kind": "series", "id": "s1", "title": "Dark", "year": 2017},
            "episode": {"id": "e1", "season": 1, "number": 1, "title": "Secrets"},
            "client_name": "TV", "client_version": "1.0", "mode": "remux",
            "play_method": "direct_stream", "transcode_reason": "", "end_reason": "expired",
            "started_at": "2026-03-04T21:00:00Z", "last_seen_at": "2026-03-04T21:25:00Z",
            "ended_at": "2026-03-04T21:25:00Z", "watch_ms": 20 * MIN, "completed": false,
            "bytes": 100
        })
    );
    assert_eq!(all["items"][0]["play_method"], "direct_play");
    assert_eq!(all["items"][0]["end_reason"], "");
    let streamed = env
        .ok("history", &format!("{RANGE}&play_method=direct_stream"))
        .await;
    assert_eq!(ids(&streamed["items"]), ["h4"]);
    let transcoded = env
        .ok("history", &format!("{RANGE}&play_method=transcode"))
        .await;
    assert_eq!(ids(&transcoded["items"]), ["h5", "h2"]);
    let plain = env
        .ok("history", &format!("{RANGE}&play_method=direct_play"))
        .await;
    assert_eq!(ids(&plain["items"]), ["h7", "h6", "h3", "h1"]);
    assert_eq!(all["items"][0]["episode"], Value::Null);
    assert_eq!(all["items"][0]["title"]["title"], "Brazil");
    assert_eq!(all["items"][5]["transcode_reason"], "video_codec");

    // Pages of three follow the cursor and cover the list once.
    let mut seen = Vec::new();
    let mut cursor = String::new();
    loop {
        let page = env
            .ok("history", &format!("{RANGE}&limit=3&cursor={cursor}"))
            .await;
        assert!(page["items"].as_array().unwrap().len() <= 3);
        seen.extend(ids(&page["items"]));
        match page["next_cursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    assert_eq!(seen, ["h7", "h6", "h5", "h4", "h3", "h2", "h1"]);

    // A page by its number: skip the pages before it. The total is the same on each.
    let second = env
        .ok("history", &format!("{RANGE}&limit=3&offset=3"))
        .await;
    assert_eq!(ids(&second["items"]), ["h4", "h3", "h2"]);
    assert_eq!(second["total"], 7);
    let past = env
        .ok("history", &format!("{RANGE}&limit=3&offset=30"))
        .await;
    assert_eq!(past["items"], json!([]));
    assert_eq!(past["total"], 7);
    assert_eq!(past["next_cursor"], Value::Null);
}

#[tokio::test]
async fn history_filters() {
    let env = env().await;
    for (query, want) in [
        ("user_id=u2", vec!["h6", "h4", "h3"]),
        ("library_id=l2", vec!["h4"]),
        ("title_kind=series&title_id=s1", vec!["h4"]),
        ("title_kind=movie&title_id=m2", vec!["h7", "h6", "h5"]),
        ("title_kind=movie&title_id=nothing", vec![]),
        ("client_name=Phone", vec!["h5", "h2"]),
        ("client_name=Unknown%20client", vec!["h3"]),
        ("mode=transcode", vec!["h5", "h2"]),
        ("failed_start=true", vec!["h3"]),
        (
            "failed_start=false",
            vec!["h7", "h6", "h5", "h4", "h2", "h1"],
        ),
        ("mode=remux&user_id=u1&failed_start=false", vec!["h7", "h1"]),
    ] {
        let body = env.ok("history", &format!("{RANGE}&{query}")).await;
        assert_eq!(ids(&body["items"]), want, "{query}");
    }
    // A narrower range.
    let day = env
        .ok(
            "history",
            "from=2026-03-05T00:00:00Z&to=2026-03-06T00:00:00Z",
        )
        .await;
    assert_eq!(ids(&day["items"]), ["h6", "h5"]);
}

#[tokio::test]
async fn history_bad_parameters_are_400() {
    let env = env().await;
    for (query, code) in [
        ("from=yesterday", "invalid_time"),
        ("tz=Mars/Olympus", "invalid_time"),
        ("from=2000-01-01T00:00:00Z", "invalid_window"),
        ("title_kind=episode&title_id=e1", "invalid_kind"),
        ("title_id=m1", "invalid_kind"),
        ("title_kind=movie", "invalid_query"),
        ("mode=copy", "invalid_kind"),
        ("failed_start=maybe", "invalid_query"),
        ("cursor=!!", "invalid_cursor"),
        ("cursor=YWJj", "invalid_cursor"),
        ("limit=0", "invalid_limit"),
        ("limit=201", "invalid_limit"),
        ("limit=many", "invalid_limit"),
    ] {
        let (status, body) = env.get("history", query).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["error"]["code"], code, "{query}: {body}");
    }
}

#[tokio::test]
async fn title_detail_of_a_movie() {
    let env = env().await;
    let body = env.ok("titles/movie/m2", RANGE).await;
    assert_eq!(
        body["title"],
        json!({"kind": "movie", "id": "m2", "title": "Brazil", "year": 1985})
    );
    // Ann twice (two viewings, 5 and 1 minutes), Bob once (3 minutes, completed).
    assert_eq!(
        body["summary"],
        json!({"plays": 3, "watch_ms": 9 * MIN, "viewers": 2, "completed": 1,
               "completed_pct": 100.0 / 3.0, "direct_pct": 200.0 / 3.0})
    );
    let series = body["series"].as_array().unwrap();
    assert_eq!(series.len(), 7);
    assert_eq!(
        series[4],
        json!({"start": "2026-03-05T00:00:00Z", "plays": 2, "watch_ms": 8 * MIN})
    );
    assert_eq!(series[5]["plays"], 1);
    assert_eq!(series[0]["plays"], 0);
    let viewers = body["viewers"].as_array().unwrap();
    assert_eq!(viewers.len(), 2);
    assert_eq!(viewers[0]["name"], "Ann");
    assert_eq!(viewers[0]["plays"], 2);
    assert_eq!(viewers[0]["watch_ms"], 6 * MIN);
    assert_eq!(viewers[0]["last_seen_at"], "2026-03-06T09:01:00Z");
    assert_eq!(viewers[0]["duration_ms"], 100 * MIN);
    assert_eq!(viewers[0]["last_episode"], Value::Null);
    assert_eq!(viewers[1]["name"], "Bob");
    assert_eq!(body["episodes"], json!([]));

    let ann = env
        .ok("titles/movie/m2", &format!("{RANGE}&user_id=u1"))
        .await;
    assert_eq!(ann["summary"]["plays"], 2);
    assert_eq!(ann["viewers"].as_array().unwrap().len(), 1);
    // A title nobody played has empty lists but exists.
    let quiet = env.ok("titles/movie/m3", RANGE).await;
    assert_eq!(quiet["summary"]["plays"], 0);
    assert_eq!(quiet["summary"]["completed_pct"], 0.0);
    assert_eq!(quiet["viewers"], json!([]));
    assert_eq!(quiet["series"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn title_detail_of_a_show() {
    let env = env().await;
    let body = env.ok("titles/series/s1", RANGE).await;
    assert_eq!(body["title"]["title"], "Dark");
    assert_eq!(body["summary"]["plays"], 1);
    assert_eq!(body["summary"]["viewers"], 1);
    assert_eq!(
        body["episodes"],
        json!([{"episode": {"id": "e1", "season": 1, "number": 1, "title": "Secrets"},
                "plays": 1, "watch_ms": 20 * MIN, "viewers": 1, "completed": 0}])
    );
    assert_eq!(
        body["viewers"][0]["last_episode"],
        json!({"id": "e1", "season": 1, "number": 1, "title": "Secrets"})
    );
    assert_eq!(body["viewers"][0]["name"], "Bob");
}

#[tokio::test]
async fn title_detail_errors() {
    let env = env().await;
    let (status, body) = env.get("titles/movie/nothing", RANGE).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
    // A show id is not a movie.
    let (status, _) = env.get("titles/movie/s1", RANGE).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = env.get("titles/episode/e1", RANGE).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_kind");
    let (status, body) = env.get("titles/movie/m1", "from=yesterday").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_time");
}

#[tokio::test]
async fn person_detail() {
    let env = env().await;
    let body = env.ok("people/u1", RANGE).await;
    assert_eq!(
        body["user"],
        json!({"id": "u1", "name": "Ann", "live": false})
    );
    let summary = &body["summary"];
    assert_eq!(summary["plays"], 3);
    assert_eq!(summary["watch_ms"], 91 * MIN);
    assert_eq!(summary["completed"], 1);
    assert_eq!(summary["sessions"], 4);
    assert_eq!(summary["titles"], 2);
    assert_eq!(summary["last_seen_at"], "2026-03-06T09:01:00Z");
    assert!((summary["direct_pct"].as_f64().unwrap() - 200.0 / 3.0).abs() < 1e-9);
    let series = body["series"].as_array().unwrap();
    assert_eq!(series.len(), 7);
    assert_eq!(
        series
            .iter()
            .map(|p| p["plays"].as_i64().unwrap())
            .sum::<i64>(),
        3
    );
    let top = body["top_titles"].as_array().unwrap();
    assert_eq!(top[0]["title"]["id"], "m1");
    assert_eq!(top[0]["watch_ms"], 85 * MIN);
    assert_eq!(top[1]["title"]["id"], "m2");
    assert_eq!(
        body["clients"],
        json!([{"name": "Phone", "sessions": 2, "direct_pct": 0.0},
               {"name": "TV", "sessions": 2, "direct_pct": 100.0}])
    );
    // The path names the user: a `user_id` query is not read.
    let other = env.ok("people/u1", &format!("{RANGE}&user_id=u2")).await;
    assert_eq!(other["user"]["id"], "u1");
    assert_eq!(other["summary"]["plays"], 3);
    let bob = env.ok("people/u2", RANGE).await;
    assert_eq!(bob["user"]["live"], true);
    assert_eq!(
        bob["clients"][1],
        json!({"name": "Unknown client", "sessions": 1, "direct_pct": 100.0})
    );
    let (status, body) = env.get("people/nobody", RANGE).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "not_found");
    // A user with no history in the range still answers.
    let quiet = env
        .ok(
            "people/u1",
            "from=2026-01-01T00:00:00Z&to=2026-01-08T00:00:00Z",
        )
        .await;
    assert_eq!(quiet["summary"]["last_seen_at"], Value::Null);
    assert_eq!(quiet["top_titles"], json!([]));
    assert_eq!(quiet["clients"], json!([]));
}

#[tokio::test]
async fn people_search_sort_and_paging() {
    let env = env().await;
    let names = |body: &Value| -> Vec<String> {
        body["users"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["name"].as_str().unwrap().to_string())
            .collect()
    };
    let all = env.ok("people", RANGE).await;
    assert_eq!(all["total"], 2);
    assert_eq!(names(&all), ["Ann", "Bob"]);
    let search = env.ok("people", &format!("{RANGE}&q=BO")).await;
    assert_eq!(names(&search), ["Bob"]);
    assert_eq!(search["total"], 1);
    // The summary counts everyone.
    assert_eq!(search["summary"]["active_users"], 2);
    assert_eq!(
        names(&env.ok("people", &format!("{RANGE}&q=zzz")).await),
        Vec::<String>::new()
    );
    assert_eq!(
        names(&env.ok("people", &format!("{RANGE}&sort=name")).await),
        ["Ann", "Bob"]
    );
    assert_eq!(
        names(&env.ok("people", &format!("{RANGE}&sort=plays")).await),
        ["Ann", "Bob"]
    );
    assert_eq!(
        names(&env.ok("people", &format!("{RANGE}&sort=last_seen")).await),
        ["Ann", "Bob"]
    );
    let page = env.ok("people", &format!("{RANGE}&limit=1&offset=1")).await;
    assert_eq!(names(&page), ["Bob"]);
    assert_eq!(page["total"], 2);
    assert_eq!(
        names(&env.ok("people", &format!("{RANGE}&offset=5")).await),
        Vec::<String>::new()
    );
    for (query, code) in [
        ("sort=age", "invalid_sort"),
        ("limit=0", "invalid_limit"),
        ("limit=501", "invalid_limit"),
        ("offset=-1", "invalid_limit"),
        ("offset=x", "invalid_limit"),
    ] {
        let (status, body) = env.get("people", &format!("{RANGE}&{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["error"]["code"], code, "{query}: {body}");
    }
    let long = "a".repeat(201);
    let (status, body) = env.get("people", &format!("{RANGE}&q={long}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_query");
}

#[tokio::test]
async fn library_first_play_ratings_and_decades() {
    let env = env().await;
    let body = env.ok("library", RANGE).await;
    // Brazil (added on the 2nd) was first played 2 days 22 hours later;
    // Casablanca (added on the 3rd) was not played.
    assert_eq!(
        body["first_play"],
        json!([
            {"name": "day", "count": 0}, {"name": "week", "count": 1},
            {"name": "month", "count": 0}, {"name": "longer", "count": 0},
            {"name": "never", "count": 1}
        ])
    );
    assert_eq!(
        body["ratings"],
        json!([{"name": "PG", "count": 3}, {"name": "R", "count": 1}, {"name": "TV-MA", "count": 1}])
    );
    assert_eq!(
        body["decades"],
        json!([
            {"name": "1970s", "count": 1}, {"name": "1980s", "count": 3},
            {"name": "2010s", "count": 1}
        ])
    );
    // A title with no rating is counted as not rated.
    env._db
        .db()
        .execute("UPDATE movies SET content_rating = NULL WHERE id = 'm1'")
        .await
        .expect("update");
    let body = env.ok("library", RANGE).await;
    assert!(body["ratings"]
        .as_array()
        .unwrap()
        .contains(&json!({"name": "Not rated", "count": 1})));
}

#[tokio::test]
async fn playback_by_hour_and_weekday() {
    let env = env().await;
    let body = env.ok("playback", RANGE).await;
    let by_hour = body["by_hour"].as_array().unwrap();
    assert_eq!(by_hour.len(), 24);
    // Plays start at 20:00 Sun, 21:00 Wed, 08:00 Thu, 09:00 Thu and 09:00 Fri.
    let want_hour: Vec<i64> = (0..24)
        .map(|h| match h {
            8 | 20 | 21 => 1,
            9 => 2,
            _ => 0,
        })
        .collect();
    assert_eq!(body["by_hour"], json!(want_hour));
    assert_eq!(body["by_weekday"], json!([0, 0, 1, 2, 1, 0, 1]));
    // In Berlin (UTC+1 in early March) every hour moves one later.
    let berlin = env
        .ok("playback", &format!("{RANGE}&tz=Europe/Berlin"))
        .await;
    assert_eq!(berlin["by_hour"][21], 1);
    assert_eq!(berlin["by_hour"][10], 2);
    assert_eq!(berlin["by_hour"][9], 1);
}

/// The arithmetic on generated inputs.
mod props;
