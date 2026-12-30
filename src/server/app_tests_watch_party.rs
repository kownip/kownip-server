//! Room passes in `/playback`: a Watch Party room member without library access
//! plays the room's current item, and nothing else.

use http::Method;
use serde_json::{json, Value};

use moss_platform::timestamp::Timestamp;
use moss_playback::watch_party::actor::{ConnectRequest, Connection};
use moss_playback::watch_party::room::{Caps, Command};

use super::app_tests::{new_env, Env};

struct Fx {
    lib: String,
    movie: String,
    other: String,
    room: String,
    /// Holds the host's connection so the room stays open.
    _host: Connection,
    _guest: Connection,
}

pub(super) async fn movie(env: &Env, lib: &str, title: &str) -> String {
    let store = &env.app.store;
    let mut movie = moss_catalog::Movie {
        library_id: lib.to_string(),
        title: title.to_string(),
        sort_title: title.to_lowercase(),
        ..moss_catalog::Movie::default()
    };
    store.create_movie(&mut movie).await.expect("movie");
    let mut file = moss_catalog::VideoFile {
        owner_kind: moss_catalog::OWNER_MOVIE.to_string(),
        owner_id: movie.id.clone(),
        library_id: lib.to_string(),
        rel_path: format!("{title}.mkv"),
        size: 1,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        duration_ms: 600_000,
        media_info: "{}".to_string(),
        probed_at: Timestamp(2_000),
        ..moss_catalog::VideoFile::default()
    };
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");
    movie.id
}

pub(super) fn connect(member: &str, user: &str) -> ConnectRequest {
    ConnectRequest {
        member_id: member.to_string(),
        user_id: user.to_string(),
        name: member.to_string(),
        caps: Caps { rate: true },
        has_code: false,
    }
}

/// A room of the admin "host" playing `movie`; "guest" holds a pass and is a
/// member; "invitee" holds a pass but never joins.
async fn fixture(env: &mut Env) -> (Fx, String, String, String) {
    let lib = env.create_library("Films", moss_catalog::KIND_MOVIES).await;
    let movie_id = movie(env, &lib, "Heat").await;
    let other = movie(env, &lib, "Ronin").await;
    let host = env.user_id("admin").await;
    let guest_token = env.sign_in("guest", false).await;
    let guest = env.user_id("guest").await;
    let invitee_token = env.sign_in("invitee", false).await;
    let invitee = env.user_id("invitee").await;
    let handle = env
        .app
        .watch_party
        .create(
            host.clone(),
            "admin".into(),
            Some(movie_id.clone()),
            None,
            0,
            None,
        )
        .await
        .expect("room");
    let host_conn = env
        .app
        .watch_party
        .connect(&handle, connect("h", &host))
        .await
        .expect("host");
    host_conn
        .send(Command::Share {
            user_ids: vec![guest.clone(), invitee.clone()],
        })
        .await;
    let guest_conn = env
        .app
        .watch_party
        .connect(&handle, connect("g", &guest))
        .await
        .expect("guest");
    (
        Fx {
            lib,
            movie: movie_id,
            other,
            room: handle.id().to_string(),
            _host: host_conn,
            _guest: guest_conn,
        },
        guest_token,
        invitee_token,
        guest,
    )
}

fn body(room: &str) -> Value {
    json!({
        "profile": {"protocols": ["hls"], "packagers": ["fmp4", "mpegts"]},
        "watch_party": room,
    })
}

async fn play(env: &Env, token: &str, item: &str, room: &str) -> u16 {
    let (status, _, _) = env
        .call_with(
            Some(token),
            Method::POST,
            &format!("/api/v1/items/{item}/playback"),
            Some(body(room)),
        )
        .await;
    status
}

#[tokio::test]
async fn a_pass_only_member_plays_the_rooms_item() {
    let mut env = new_env().await;
    let (fx, guest, invitee, _) = fixture(&mut env).await;

    // The room's item: the pass opens it (the fixture file has no probed
    // tracks, so it is not a 200; what matters is that it is not a 404).
    let status = play(&env, &guest, &fx.movie, &fx.room).await;
    assert_ne!(status, 404, "a member with a pass");
    // Without the room, a different item, an unknown room, or a pass holder
    // who never joined: nothing.
    let (status, _, _) = env
        .call_with(
            Some(&guest),
            Method::POST,
            &format!("/api/v1/items/{}/playback", fx.movie),
            Some(json!({"profile": {"protocols": ["hls"], "packagers": ["fmp4"]}})),
        )
        .await;
    assert_eq!(status, 404, "no room named");
    assert_eq!(
        play(&env, &guest, &fx.other, &fx.room).await,
        404,
        "wrong item"
    );
    assert_eq!(play(&env, &guest, &fx.movie, "nope").await, 404, "no room");
    assert_eq!(
        play(&env, &invitee, &fx.movie, &fx.room).await,
        404,
        "a pass holder who is not a member"
    );

    // The pass does not reach watch state.
    let (status, _, _) = env
        .call_with(
            Some(&guest),
            Method::PUT,
            &format!("/api/v1/items/{}/progress", fx.movie),
            Some(json!({"position_ms": 1000, "duration_ms": 10000})),
        )
        .await;
    assert_eq!(status, 404, "progress needs own access");

    // Turning sharing off closes the pass.
    env.app
        .store
        .update_library(
            &fx.lib,
            &moss_catalog::LibraryPatch {
                watch_party_sharing: Some(false),
                ..moss_catalog::LibraryPatch::default()
            },
        )
        .await
        .expect("patch");
    assert_eq!(
        play(&env, &guest, &fx.movie, &fx.room).await,
        404,
        "sharing off"
    );
}
