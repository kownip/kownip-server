//! Titles saved on a device: who gets a link, what it serves, and when it
//! ends. The files are real and the engine is real.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use http::{header, HeaderMap, Method, Request};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::app_tests::{sign_in, str_at, Env};
use super::app_tests_media::scanned;
use moss_download::engine_usenet::{LayoutHeader, StoredLayout, SAVE_CONNECTIONS};
use moss_download::usenet_testkit::{plain_layout, post, Impairment, LoopbackServer};
use moss_files::saves::{turns::Turns, Right, Saves, Switches, RIGHT_TTL_MS};
use moss_platform::timestamp::Timestamp;

struct Fixture {
    env: Env,
    library: String,
    /// The Matroska film with three subtitle tracks.
    movie: String,
    /// Its folder and file.
    path: std::path::PathBuf,
    viewer: String,
    viewer_id: String,
}

async fn fixture() -> Fixture {
    let (env, library) = scanned().await;
    let mut found = None;
    for movie in env.app.store.list_movies(&library).await.expect("movies") {
        let files = env.app.store.list_movie_files(&movie.id).await;
        let file = files.expect("files").remove(0);
        if file.rel_path.ends_with(".mkv") {
            found = Some((movie.id, file.rel_path));
        }
    }
    let (movie, rel) = found.expect("the Matroska film");
    let root = env
        .app
        .store
        .get_library(&library)
        .await
        .expect("library")
        .root_path;
    let viewer = sign_in(&env, "carol", false).await;
    let viewer_id = env.user_id("carol").await;
    let fixture = Fixture {
        path: std::path::Path::new(&root).join(rel),
        env,
        library,
        movie,
        viewer,
        viewer_id,
    };
    fixture.grant(true).await;
    fixture
}

fn profile(containers: &[&str]) -> Value {
    json!({"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"],
           "audio_codecs": ["aac"], "direct_containers": containers})
}

impl Fixture {
    async fn grant(&self, granted: bool) {
        let ids: Vec<&str> = granted
            .then_some(self.library.as_str())
            .into_iter()
            .collect();
        let path = format!("/api/v1/admin/users/{}/libraries", self.viewer_id);
        let body = json!({"library_ids": ids});
        let (status, answer, _) = self.env.call(Method::PUT, &path, Some(body)).await;
        assert_eq!(status, 200, "{answer}");
    }

    async fn setting(&self, key: &str, value: Value) {
        let body = json!({key: value});
        let (status, answer, _) = self
            .env
            .call(Method::PATCH, "/api/v1/admin/config", Some(body))
            .await;
        assert_eq!(status, 200, "{answer}");
    }

    /// The one answer of a request for the film, with `extra` over the body.
    async fn ask(&self, token: &str, extra: Value) -> Value {
        let mut body = json!({"items": [{"item_id": self.movie}], "accept": ["hls"],
                              "profile": profile(&["mkv"]), "device_id": "phone"});
        for (key, value) in extra.as_object().expect("an object") {
            body[key] = value.clone();
        }
        let (status, answer, _) = self
            .env
            .call_with(Some(token), Method::POST, "/api/v1/saves", Some(body))
            .await;
        assert_eq!(status, 200, "{answer}");
        answer["items"][0].clone()
    }

    async fn save(&self, token: &str, device: &str, kind: &str) -> Value {
        let answer = self
            .ask(token, json!({"device_id": device, "accept": [kind]}))
            .await;
        assert_eq!(answer["save"]["kind"], kind, "{answer}");
        answer["save"].clone()
    }

    async fn refusal(&self, token: &str, extra: Value) -> String {
        let answer = self.ask(token, extra).await;
        assert!(answer["save"].is_null(), "{answer}");
        str_at(&answer, &["refusal", "reason"]).to_string()
    }

    async fn check(&self, token: &str, id: &str) -> Value {
        let body = json!({"ids": [id]});
        let (status, answer, _) = self
            .env
            .call_with(Some(token), Method::POST, "/api/v1/saves/check", Some(body))
            .await;
        assert_eq!(status, 200, "{answer}");
        answer["saves"][0].clone()
    }

    async fn get(&self, url: &str, headers: &[(&str, &str)]) -> (u16, HeaderMap, Vec<u8>) {
        let mut request = Request::get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(axum::body::Body::empty()).expect("request");
        let answer = self.env.router().oneshot(request).await.expect("answer");
        let (head, body) = answer.into_parts();
        let body = body.collect().await.expect("body").to_bytes().to_vec();
        (head.status.as_u16(), head.headers, body)
    }

    async fn status(&self, url: &str) -> u16 {
        self.get(url, &[]).await.0
    }
}

fn url(save: &Value) -> &str {
    str_at(save, &["url"])
}

fn id(save: &Value) -> &str {
    str_at(save, &["id"])
}

/// The lines of a playlist that are addresses, also those in `URI="..."`.
fn addresses(playlist: &[u8]) -> Vec<String> {
    let text = String::from_utf8(playlist.to_vec()).expect("text");
    let mut out = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        if !line.starts_with('#') {
            out.push(line.to_string());
        } else if let Some((_, rest)) = line.split_once("URI=\"") {
            out.push(rest.split('"').next().expect("a quote").to_string());
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_file_is_the_original_byte_for_byte() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "file").await;
    let original = std::fs::read(&f.path).expect("the film");
    assert_eq!(save["size_bytes"], original.len(), "{save}");
    assert_eq!(save["size_exact"], true);

    let (status, headers, body) = f.get(url(&save), &[]).await;
    assert_eq!(status, 200);
    assert!(body == original, "other bytes than the file's");
    let etag = headers[header::ETAG].to_str().expect("text");
    let rest = [("range", "bytes=1000-"), ("if-range", etag)];
    let (status, _, body) = f.get(url(&save), &rest).await;
    assert_eq!(status, 206);
    assert!(body == original[1000..], "the rest of the file");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_stream_has_one_track_of_each_kind_and_whole_subtitle_files() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "tablet", "hls").await;
    assert_eq!(save["audio"]["converted"], false, "{save}");
    let folder = url(&save).rsplit_once('/').expect("a folder").0;
    let (status, _, master) = f.get(url(&save), &[]).await;
    assert_eq!(status, 200);
    let mut parts = 0;
    for list in addresses(&master) {
        assert!(!list.contains("-t"), "a subtitle nobody chose: {list}");
        let (status, _, list) = f.get(&format!("{folder}/{list}"), &[]).await;
        assert_eq!(status, 200);
        for part in addresses(&list) {
            assert_eq!(f.status(&format!("{folder}/{part}")).await, 200, "{part}");
            parts += 1;
        }
    }
    assert!(parts > 1, "no parts");

    let subtitles = save["subtitles"].as_array().expect("subtitles");
    let formats: Vec<&str> = subtitles.iter().map(|s| str_at(s, &["format"])).collect();
    assert_eq!(formats, ["vtt", "vtt", "ass"], "{save}");
    for subtitle in subtitles {
        let (status, _, body) = f.get(url(subtitle), &[]).await;
        let body = String::from_utf8(body).expect("text");
        assert_eq!(status, 200, "{subtitle}: {body}");
        let cue = if subtitle["format"] == "ass" {
            "Dialogue:"
        } else {
            "-->"
        };
        assert!(body.contains(cue), "{subtitle}: {body}");
    }
    // An app whose player shows the chosen subtitle itself gets it in the stream.
    let chosen = f
        .ask(
            &f.viewer,
            json!({"preferences": {"subtitle_languages": ["en"], "subtitle_mode": "on"}}),
        )
        .await;
    assert!(url(&chosen["save"]).ends_with("-t1.m3u8"), "{chosen}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_request_gives_the_same_link_and_a_dry_run_gives_none() {
    let f = fixture().await;
    let first = f.save(&f.viewer, "phone", "hls").await;
    let again = f.save(&f.viewer, "phone", "hls").await;
    assert_eq!(first["url"], again["url"]);
    let other = f.save(&f.viewer, "tablet", "hls").await;
    assert_ne!(first["url"], other["url"]);

    let dry = f
        .ask(&f.viewer, json!({"dry_run": true, "device_id": "dry"}))
        .await;
    assert_eq!((id(&dry["save"]), url(&dry["save"])), ("", ""), "{dry}");
    assert_eq!(dry["save"]["subtitles"][0]["url"], "");
    let rows = f.env.app.db.fetch_all("SELECT id FROM saves").await;
    assert_eq!(rows.expect("rows").len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_serves_its_own_save_and_nothing_else() {
    let f = fixture().await;
    let stream = f.save(&f.viewer, "phone", "hls").await;
    let file = f.save(&f.viewer, "phone", "file").await;
    let token = |save: &Value| url(save).split('/').nth(2).expect("token").to_string();
    let (of_stream, of_file) = (token(&stream), token(&file));
    let file_id = str_at(&file, &["file_id"]);
    let path = |token: &str, rest: &str| format!("/video/{token}/{rest}");

    // A stream's link is not one of the original, and the other way round.
    let original = url(&file).splitn(4, '/').nth(3).expect("path");
    assert_eq!(f.status(&path(&of_stream, original)).await, 404);
    let master = url(&stream).splitn(4, '/').nth(3).expect("path");
    assert_eq!(f.status(&path(&of_file, master)).await, 404);
    // No download, no direct play and no conversion through a save.
    for rest in [
        format!("download/{file_id}/x.mkv"),
        format!("file/{file_id}/x.mkv"),
        format!("dash/{file_id}/manifest.mpd"),
        format!("hlsfmp4/{file_id}/master-v1-a1-qh264_360_1000000.m3u8"),
        format!("save/{file_id}/sub-t1/../file/x.mkv"),
    ] {
        assert_eq!(f.status(&path(&of_stream, &rest)).await, 404, "{rest}");
    }
    // Another file, a changed token, and the id alone.
    let other = path(&of_stream, "hlsfmp4/other/master.m3u8");
    assert_eq!(f.status(&other).await, 403);
    let mut forged = of_stream.clone();
    let last = if forged.pop() == Some('A') { 'E' } else { 'A' };
    forged.insert(0, last);
    assert_eq!(f.status(&path(&forged, master)).await, 401);
    assert_eq!(f.status(&path(id(&stream), master)).await, 401);
    // A link made with the key of playback links is no save.
    let claim = format!("save.{}", id(&stream));
    let hour = moss_platform::timestamp::HOUR;
    let token = f
        .env
        .app
        .signer
        .issue_session(file_id, &claim, hour, Timestamp::now());
    assert_ne!(f.status(&path(&token, original)).await, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_saves_only_what_they_may_watch() {
    let f = fixture().await;
    // The second link was never used, so no kept answer lets it through.
    let used = f.save(&f.viewer, "phone", "hls").await;
    let fresh = f.save(&f.viewer, "tablet", "hls").await;
    assert_eq!(f.status(url(&used)).await, 200);
    f.grant(false).await;
    assert_eq!(f.status(url(&fresh)).await, 403);
    assert_eq!(f.refusal(&f.viewer, json!({})).await, "not_found");
    assert_eq!(f.check(&f.viewer, id(&fresh)).await["status"], "denied");
    // Nobody checks or removes the save of somebody else, not even an admin.
    f.grant(true).await;
    assert_eq!(f.check(&f.env.token, id(&fresh)).await["status"], "denied");
    let path = format!("/api/v1/saves/{}", id(&fresh));
    assert_eq!(f.env.call(Method::DELETE, &path, None).await.0, 204);
    assert_eq!(f.check(&f.viewer, id(&fresh)).await["status"], "ok");
    assert_eq!(f.status(url(&fresh)).await, 200);
    let (status, _, _) = f
        .env
        .call_with(Some(&f.viewer), Method::DELETE, &path, None)
        .await;
    assert_eq!(status, 204);
    assert_eq!(
        f.status(url(&fresh)).await,
        403,
        "a removed save ends at once"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disabled_user_loses_the_links() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "file").await;
    let users = &f.env.app.users;
    users
        .set_disabled(&f.viewer_id, true)
        .await
        .expect("disable");
    assert_eq!(f.status(url(&save)).await, 403);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_out_removes_the_saves_of_its_sign_in_at_once() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "file").await;
    let admins = f.save(&f.env.token, "phone", "file").await;
    assert_eq!(f.status(url(&save)).await, 200);
    let (status, _, _) = f
        .env
        .call_with(Some(&f.viewer), Method::POST, "/api/v1/auth/logout", None)
        .await;
    assert_eq!(status, 204);
    assert_eq!(f.status(url(&save)).await, 403);
    assert_eq!(f.status(url(&admins)).await, 200);
    // The person comes back: the app removed the copy, and so did the server.
    let again = sign_in_again(&f).await;
    assert_eq!(f.check(&again, id(&save)).await["status"], "denied");
}

async fn sign_in_again(f: &Fixture) -> String {
    let hour = moss_platform::timestamp::HOUR;
    let session = f.env.app.users.create_session(&f.viewer_id, hour).await;
    session.expect("session").token
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_sign_in_takes_the_links_over_when_the_old_one_ended() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "file").await;
    let db = &f.env.app.db;
    db.query("UPDATE auth_sessions SET revoked_at = 1 WHERE user_id = ?")
        .bind(f.viewer_id.as_str())
        .execute(db)
        .await
        .expect("revoke");
    assert_eq!(f.status(url(&save)).await, 403);
    let again = sign_in_again(&f).await;
    assert_eq!(f.check(&again, id(&save)).await["status"], "ok");
    assert_eq!(f.status(url(&save)).await, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_administrator_turns_saving_off_and_on() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "hls").await;
    assert_eq!(f.status(url(&save)).await, 200);
    let saving = async || {
        let (_, info, _) = f.env.call(Method::GET, "/api/v1/server", None).await;
        info["saving"].clone()
    };
    assert_eq!(saving().await["titles"], true);

    f.setting("KOWNIP_PLAYBACK_SAVE_TITLES", json!("false"))
        .await;
    let off = json!({"titles": false, "on_demand": false, "smaller": false});
    assert_eq!(saving().await, off);
    assert_eq!(f.status(url(&save)).await, 403, "the switch counts at once");
    assert_eq!(f.refusal(&f.viewer, json!({})).await, "not_allowed");
    assert_eq!(f.check(&f.viewer, id(&save)).await["status"], "stopped");

    f.setting("KOWNIP_PLAYBACK_SAVE_TITLES", Value::Null).await;
    assert_eq!(f.status(url(&save)).await, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_file_never_ends_up_in_a_save() {
    let f = fixture().await;
    let stream = f.save(&f.viewer, "phone", "hls").await;
    let file = f.save(&f.viewer, "phone", "file").await;
    // The right of both was just read, and the catalog knows nothing yet.
    assert_eq!(f.status(url(&stream)).await, 200);
    assert_eq!(f.status(url(&file)).await, 200);
    let mut bytes = std::fs::read(&f.path).expect("the film");
    bytes.extend_from_slice(b"another version");
    std::fs::write(&f.path, bytes).expect("write");
    assert_eq!(f.status(url(&stream)).await, 410);
    assert_eq!(f.status(url(&file)).await, 410);
    assert_eq!(f.check(&f.viewer, id(&file)).await["status"], "replaced");

    std::fs::remove_file(&f.path).expect("remove");
    assert_eq!(f.refusal(&f.viewer, json!({})).await, "file_missing");
    let db = &f.env.app.db;
    db.execute("UPDATE video_files SET removed_at = 1")
        .await
        .expect("a scan found nothing");
    assert_eq!(f.check(&f.viewer, id(&file)).await["status"], "gone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_device_cannot_play_is_refused_and_not_converted() {
    let f = fixture().await;
    let hevc = json!({"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["hevc"],
                      "audio_codecs": ["aac"]});
    let refusal = f.refusal(&f.viewer, json!({"profile": hevc})).await;
    assert_eq!(refusal, "needs_conversion");
    let only_file = json!({"accept": ["file"], "profile": profile(&["mp4"])});
    assert_eq!(f.refusal(&f.viewer, only_file).await, "needs_conversion");
    let smaller = f.refusal(&f.viewer, json!({"quality": "smaller"})).await;
    assert_eq!(smaller, "smaller_not_allowed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_save_is_not_a_play() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "hls").await;
    assert_eq!(f.status(url(&save)).await, 200);
    assert!(f.env.app.sessions.snapshot(Timestamp::now()).is_empty());
    let rows = f
        .env
        .app
        .db
        .fetch_all("SELECT * FROM playback_history")
        .await;
    assert!(rows.expect("history").is_empty());
}

impl Fixture {
    /// The saves of the server, with rights, turns and starts of their own.
    fn saves(&self) -> Saves {
        let app = &self.env.app;
        Saves::new(
            Arc::clone(&app.store),
            Arc::clone(&app.access) as Arc<dyn moss_platform::identity::Access>,
            Arc::new(super::playback::start_service(app.start_parts())),
            Arc::clone(&app.save_signer),
            Arc::new(Switches::new(true, true)),
            Arc::new(Turns::default()),
        )
    }

    /// Moves the film to a provider of its own: from now on it streams from there.
    async fn post_the_film(&self, file_id: &str) -> LoopbackServer {
        let data = std::fs::read(&self.path).expect("the film");
        let article = data.len().div_ceil(200);
        let articles = post("f", "film.mkv", &data, article);
        let far = Impairment {
            response_delay: std::time::Duration::from_millis(10),
            ..Impairment::default()
        };
        let provider = LoopbackServer::start_impaired(articles.clone(), far)
            .await
            .expect("a provider");
        let account = json!({"name": "Main", "host": "127.0.0.1", "username": "u", "password": "p",
                             "port": provider.addr().port(), "connections": 40});
        let client = json!({"name": "News", "kind": "usenet", "mode": "on_demand",
                            "accounts": [account]});
        let path = "/api/v1/admin/download-clients";
        let (status, answer, _) = self.env.call(Method::POST, path, Some(client)).await;
        assert_eq!(status, 201, "{answer}");

        let app = &self.env.app;
        let layout = plain_layout(&articles, data.len(), article);
        let layout = StoredLayout::from_json(&layout).expect("a post list");
        let header = LayoutHeader {
            database: moss_acquisition::database_id::get(&app.db)
                .await
                .expect("an id"),
            file_id: file_id.to_string(),
            library_id: self.library.clone(),
            library_root: String::new(),
            rel_path: "film.mkv".to_string(),
            name: "film.mkv".to_string(),
            size: data.len() as u64,
            job: None,
            layout_key: layout.key().to_string(),
            target: None,
        };
        app.usenet_runtime
            .store_layout(&header, &layout)
            .expect("stored");
        app.db
            .query(
                "INSERT INTO stream_sources (file_id, kind, source_key, name, size, layout_key, \
                 updated_at) VALUES (?, 'usenet', 'f', 'film.mkv', ?, ?, 1)",
            )
            .bind(file_id)
            .bind(data.len() as i64)
            .bind(layout.key())
            .execute(&app.db)
            .await
            .expect("a source");
        std::fs::remove_file(&self.path).expect("remove");
        provider
    }

    /// Every part of the stream `save`, fetched as a phone does: some at once.
    async fn parts(&self, save: &Value) -> Vec<Vec<u8>> {
        let folder = url(save).rsplit_once('/').expect("a folder").0;
        let (status, _, master) = self.get(url(save), &[]).await;
        assert_eq!(status, 200);
        let mut all = Vec::new();
        for list in addresses(&master) {
            let (status, _, list) = self.get(&format!("{folder}/{list}"), &[]).await;
            assert_eq!(status, 200);
            all.extend(addresses(&list));
        }
        let parts = all.iter().map(async |part| {
            let (status, _, body) = self.get(&format!("{folder}/{part}"), &[]).await;
            assert_eq!(status, 200, "{part}");
            body
        });
        futures_util::future::join_all(parts).await
    }
}

/// A title that streams from Usenet is saved whole, on few connections, one title
/// at a time, and only while its switch is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_usenet_title_is_saved_on_few_connections_one_at_a_time() {
    let f = fixture().await;
    let on_disk = f.save(&f.viewer, "disk", "hls").await;
    let original = std::fs::read(&f.path).expect("the film");
    let parts = f.parts(&on_disk).await;
    let provider = f.post_the_film(str_at(&on_disk, &["file_id"])).await;

    let stream = f.save(&f.viewer, "phone", "hls").await;
    let file = f.save(&f.viewer, "tablet", "file").await;
    assert_eq!(stream["on_demand"], true, "{stream}");
    let (status, _, body) = f.get(url(&file), &[]).await;
    assert_eq!(status, 200);
    assert!(body == original, "other bytes than the file's");
    // The next title waits until this one is over or its save is removed.
    let (status, headers, _) = f.get(url(&stream), &[]).await;
    assert_eq!(
        (status, headers["retry-after"].to_str().ok()),
        (503, Some("30"))
    );
    let path = format!("/api/v1/saves/{}", id(&file));
    let gone = f
        .env
        .call_with(Some(&f.viewer), Method::DELETE, &path, None);
    assert_eq!(gone.await.0, 204);
    assert!(
        f.parts(&stream).await == parts,
        "other parts than the file's"
    );
    let peak = provider.peak_connections();
    assert!((1..=SAVE_CONNECTIONS).contains(&peak), "{peak} connections");

    // The reads of two titles take turns.
    let file = f.save(&f.viewer, "tablet", "file").await;
    let saves = f.saves();
    let right = async |save: &Value| match saves.right(id(save)).await {
        Ok(Right::Allowed(allowed)) => allowed,
        right => panic!("{right:?}"),
    };
    let (first, second) = (right(&stream).await, right(&file).await);
    let turn = saves.turn(&first).await;
    let waits = std::time::Duration::from_millis(50);
    let beside = tokio::time::timeout(waits, saves.turn(&second)).await;
    assert!(beside.is_err(), "two titles read at once");
    drop(turn);
    saves.turn(&second).await;

    // The switch of its own.
    f.setting("KOWNIP_PLAYBACK_SAVE_ON_DEMAND", json!("false"))
        .await;
    assert_eq!(f.status(url(&stream)).await, 403);
    let refused = f.refusal(&f.viewer, json!({})).await;
    assert_eq!(refused, "on_demand_not_allowed");
    f.setting("KOWNIP_PLAYBACK_SAVE_ON_DEMAND", Value::Null)
        .await;
}

/// A link in use stops within [`RIGHT_TTL_MS`] after the right is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_right_is_read_again_after_its_time() {
    let f = fixture().await;
    let save = f.save(&f.viewer, "phone", "file").await;
    let clock = Arc::new(AtomicI64::new(Timestamp::now().0));
    let saves = f.saves().with_clock({
        let clock = Arc::clone(&clock);
        Arc::new(move || Timestamp(clock.load(Ordering::SeqCst)))
    });
    let allowed = async || matches!(saves.right(id(&save)).await, Ok(Right::Allowed(_)));
    assert!(allowed().await);
    f.grant(false).await;
    clock.fetch_add(RIGHT_TTL_MS - 1, Ordering::SeqCst);
    assert!(allowed().await, "the kept answer");
    clock.fetch_add(1, Ordering::SeqCst);
    assert!(!allowed().await, "read again");
}
