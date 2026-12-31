//! A signed `/video/` link against what its user may do: a link made to play
//! a file does not download the original, and a link stops when its user is
//! disabled or loses the file's library. The skill
//! `.agents/skills/verify-sign-in` runs these.

use std::sync::Arc;

use http::{header, Method, Request};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::app_tests::{sign_in, str_at, Env};
use super::app_tests_media::scanned;
use super::video::{Gate, GATE_TTL_MS};
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND};

/// The status of a GET of the first bytes of `url` with no session.
async fn get(env: &Env, url: &str) -> u16 {
    let request = Request::get(url)
        .header(header::RANGE, "bytes=0-15")
        .body(axum::body::Body::empty())
        .expect("request");
    let answer = env.router().oneshot(request).await.expect("answer");
    let status = answer.status().as_u16();
    let _ = answer.into_body().collect().await;
    // A part of the file is the file: both count as served.
    if status == 206 {
        200
    } else {
        status
    }
}

/// A scanned library, one of its movies with its file, and a user who is
/// granted the library.
struct Fixture {
    env: Env,
    library: String,
    movie: String,
    file: String,
    viewer: String,
    viewer_id: String,
}

async fn fixture() -> Fixture {
    let (env, library) = scanned().await;
    let movies = env.app.store.list_movies(&library).await.expect("movies");
    let movie = movies.iter().find(|m| m.year == 2021).expect("movie");
    let viewer = sign_in(&env, "carol", false).await;
    let viewer_id = env.user_id("carol").await;
    let fixture = Fixture {
        movie: movie.id.clone(),
        file: String::new(),
        env,
        library,
        viewer,
        viewer_id,
    };
    fixture.grant(true).await;
    let started = fixture.play(&fixture.viewer).await;
    let file = str_at(&started, &["url"])
        .split('/')
        .nth(4)
        .expect("file id")
        .to_string();
    Fixture { file, ..fixture }
}

impl Fixture {
    async fn grant(&self, granted: bool) {
        let ids: Vec<&str> = if granted {
            vec![&self.library]
        } else {
            Vec::new()
        };
        let path = format!("/api/v1/admin/users/{}/libraries", self.viewer_id);
        let body = json!({"library_ids": ids});
        let (status, answer, _) = self.env.call(Method::PUT, &path, Some(body)).await;
        assert_eq!(status, 200, "{answer}");
    }

    /// Starts playback of the movie as `token` and returns the answer.
    async fn play(&self, token: &str) -> Value {
        let body = json!({
            "profile": {"protocols": ["hls"], "packagers": ["fmp4"],
                        "video_codecs": ["h264"], "audio_codecs": ["aac"]},
        });
        let path = format!("/api/v1/items/{}/playback", self.movie);
        let (status, started, _) = self
            .env
            .call_with(Some(token), Method::POST, &path, Some(body))
            .await;
        assert_eq!(status, 200, "{started}");
        started
    }

    /// A new playback link of `token`.
    async fn play_link(&self, token: &str) -> String {
        str_at(&self.play(token).await, &["url"]).to_string()
    }

    /// A new download link of `token`.
    async fn download_link(&self, token: &str) -> String {
        let path = format!("/api/v1/files/{}/download", self.file);
        let (status, answer, _) = self
            .env
            .call_with(Some(token), Method::POST, &path, None)
            .await;
        assert_eq!(status, 200, "{answer}");
        str_at(&answer, &["url"]).to_string()
    }
}

/// The token segment of a `/video/<token>/...` link.
fn token_of(link: &str) -> &str {
    link.split('/').nth(2).expect("token")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_made_to_play_does_not_download_the_original() {
    let f = fixture().await;
    let play = f.play_link(&f.viewer).await;
    let download = f.download_link(&f.viewer).await;
    assert_eq!(get(&f.env, &play).await, 200);
    assert_eq!(get(&f.env, &download).await, 200);

    // The playback token on the download path, and the other way round.
    let crossed = format!("/video/{}/download/{}/x.mkv", token_of(&play), f.file);
    assert_eq!(get(&f.env, &crossed).await, 403);
    let crossed = play.replace(token_of(&play), token_of(&download));
    assert_eq!(get(&f.env, &crossed).await, 403);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_stops_when_its_user_loses_the_library() {
    let f = fixture().await;
    let play = f.play_link(&f.viewer).await;
    let download = f.download_link(&f.viewer).await;
    let admin_play = f.play_link(&f.env.token).await;
    f.grant(false).await;
    assert_eq!(get(&f.env, &play).await, 403);
    assert_eq!(get(&f.env, &download).await, 403);
    assert_eq!(get(&f.env, &admin_play).await, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_stops_when_its_user_is_disabled() {
    let f = fixture().await;
    let play = f.play_link(&f.viewer).await;
    let download = f.download_link(&f.viewer).await;
    f.env
        .app
        .users
        .set_disabled(&f.viewer_id, true)
        .await
        .expect("disable");
    assert_eq!(get(&f.env, &play).await, 403);
    assert_eq!(get(&f.env, &download).await, 403);
}

/// A player stops a session and still reads its subtitles, so only
/// `end_link` ends the link. It does so also for a session that was stopped
/// before, and nobody ends the link of somebody else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_stops_when_its_player_ends_it() {
    let f = fixture().await;
    let started = f.play(&f.viewer).await;
    let link = str_at(&started, &["url"]).to_string();
    let session = str_at(&started, &["session_id"]).to_string();
    let other = f.play_link(&f.viewer).await;
    let stop = async |token: &str, query: &str| {
        let path = format!("/api/v1/playback/sessions/{session}{query}");
        let (status, _, _) = f
            .env
            .call_with(Some(token), Method::DELETE, &path, None)
            .await;
        status
    };
    assert_eq!(stop(&f.env.token, "?end_link=true").await, 404);
    for query in ["", "?end_link=false"] {
        assert_eq!(stop(&f.viewer, query).await, 204);
        assert_eq!(get(&f.env, &link).await, 200, "{query}");
    }
    assert_eq!(stop(&f.viewer, "?end_link=true").await, 204);
    assert_eq!(get(&f.env, &link).await, 401);
    assert_eq!(get(&f.env, &other).await, 200, "another session's");
}

/// The gate keeps an answer for [`GATE_TTL_MS`] and no longer: a link in use
/// stops within that time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_asks_again_after_its_time() {
    let f = fixture().await;
    let gate = Gate::new(
        Arc::clone(&f.env.app.users),
        Arc::clone(&f.env.app.store),
        Arc::clone(&f.env.app.access) as Arc<dyn moss_platform::identity::Access>,
    );
    let start = Timestamp(1_800_000_000_000);
    let at = |ms: i64| start.add(Duration(ms * MILLISECOND.0));
    let ask = async |ms: i64| {
        gate.allows("link", &f.viewer_id, &f.file, false, at(ms))
            .await
    };
    assert!(ask(0).await);
    f.grant(false).await;
    assert!(ask(GATE_TTL_MS - 1).await, "the kept answer");
    assert!(!ask(GATE_TTL_MS).await, "asked again");
    // A Watch Party room pass covers the file without the library.
    assert!(
        gate.allows("pass", &f.viewer_id, &f.file, true, at(0))
            .await
    );
    assert!(
        !gate
            .allows("gone", "no-such-user", &f.file, true, at(0))
            .await
    );
}
