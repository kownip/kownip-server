//! The enforcement tests of `internal/server/enforce_test.go`: what an
//! ungranted library looks like, and that a grant makes it visible.

use http::Method;
use serde_json::{json, Value};

use moss_platform::timestamp::Timestamp;

use super::app_tests::{new_env, strs, Env};

/// One movie library and one shows library, each with an item that has a file
/// and an image, as Go's `catalogFixture` built them.
pub(crate) struct Fixture {
    pub movie_lib: String,
    pub show_lib: String,
    pub movie: String,
    pub movie_file: String,
    pub series: String,
    pub episode: String,
    pub episode_file: String,
}

pub(crate) async fn fixture(env: &Env) -> Fixture {
    let store = &env.app.store;
    let movie_lib = env.create_library("Films", moss_catalog::KIND_MOVIES).await;
    let show_lib = env.create_library("Shows", moss_catalog::KIND_SHOWS).await;

    let mut movie = moss_catalog::Movie {
        library_id: movie_lib.clone(),
        title: "Heat".to_string(),
        sort_title: "heat".to_string(),
        ..moss_catalog::Movie::default()
    };
    store.create_movie(&mut movie).await.expect("movie");
    let mut file = moss_catalog::VideoFile {
        owner_kind: moss_catalog::OWNER_MOVIE.to_string(),
        owner_id: movie.id.clone(),
        library_id: movie_lib.clone(),
        rel_path: "heat.mkv".to_string(),
        size: 1,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        probed_at: Timestamp(2_000),
        ..moss_catalog::VideoFile::default()
    };
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");

    let mut series = moss_catalog::Series {
        library_id: show_lib.clone(),
        title: "Show".to_string(),
        sort_title: "show".to_string(),
        ..moss_catalog::Series::default()
    };
    store.create_series(&mut series).await.expect("series");
    let mut season = moss_catalog::Season {
        series_id: series.id.clone(),
        number: 1,
        ..moss_catalog::Season::default()
    };
    store.create_season(&mut season).await.expect("season");
    let mut episode = moss_catalog::Episode {
        series_id: series.id.clone(),
        season_id: season.id.clone(),
        number: 1,
        title: "Pilot".to_string(),
        ..moss_catalog::Episode::default()
    };
    store.save_episode(&mut episode).await.expect("episode");
    let mut episode_file = moss_catalog::VideoFile {
        owner_kind: moss_catalog::OWNER_EPISODE.to_string(),
        owner_id: episode.id.clone(),
        library_id: show_lib.clone(),
        rel_path: "s01e01.mkv".to_string(),
        size: 1,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        probed_at: Timestamp(2_000),
        ..moss_catalog::VideoFile::default()
    };
    store
        .save_video_file(&mut episode_file, &mut [])
        .await
        .expect("episode file");

    let images = std::path::Path::new(&env.app.config.data_dir).join("img");
    std::fs::create_dir_all(&images).expect("image dir");
    std::fs::write(images.join("p.jpg"), b"jpeg").expect("image");
    store
        .replace_images(
            moss_catalog::OWNER_MOVIE,
            &movie.id,
            moss_catalog::IMAGE_POSTER,
            &[moss_catalog::Image {
                file_path: "img/p.jpg".to_string(),
                ..moss_catalog::Image::default()
            }],
        )
        .await
        .expect("movie image");
    store
        .replace_images(
            moss_catalog::OWNER_EPISODE,
            &episode.id,
            moss_catalog::IMAGE_THUMB,
            &[moss_catalog::Image {
                file_path: "img/p.jpg".to_string(),
                ..moss_catalog::Image::default()
            }],
        )
        .await
        .expect("episode image");

    let movie_file_id = file.id.clone();
    let episode_file_id = episode_file.id.clone();
    Fixture {
        movie_lib,
        show_lib,
        movie: movie.id,
        movie_file: movie_file_id,
        series: series.id,
        episode: episode.id,
        episode_file: episode_file_id,
    }
}

/// The playback request body the fixture uses.
fn playback_body() -> Value {
    json!({"profile": {"protocols": ["hls"], "packagers": ["fmp4", "mpegts"]}})
}

async fn grant(env: &Env, library: &str, users: Vec<String>) {
    let (status, body, _) = env
        .call(
            Method::PUT,
            &format!("/api/v1/admin/libraries/{library}/access"),
            Some(json!({"user_ids": users})),
        )
        .await;
    assert_eq!(status, 200, "grant: {body}");
}

/// `TestGrantsMakeLibrariesVisibleAndPlayable`.
#[tokio::test]
async fn grants_make_libraries_visible_and_playable() {
    let mut env = new_env().await;
    let f = fixture(&env).await;
    let token = env.sign_in("viewer", false).await;
    let viewer = env.user_id("viewer").await;

    async fn visible(env: &Env, token: &str) -> Vec<String> {
        let (_, list, _) = env
            .call_with(Some(token), Method::GET, "/api/v1/libraries", None)
            .await;
        list["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    // A user grant shows the library and everything in it.
    grant(&env, &f.movie_lib, vec![viewer.clone()]).await;
    assert_eq!(
        visible(&env, &token).await,
        vec![f.movie_lib.clone()],
        "a user grant did not show the library"
    );
    for path in [
        format!("/api/v1/libraries/{}", f.movie_lib),
        format!("/api/v1/libraries/{}/titles", f.movie_lib),
        format!("/api/v1/movies/{}", f.movie),
        format!("/images/movies/{}/poster", f.movie),
    ] {
        let (status, body, _) = env.call_with(Some(&token), Method::GET, &path, None).await;
        assert_eq!(status, 200, "GET {path} = {body}");
    }
    // The fixture file has no probed tracks, so playback answers 409; what
    // matters is that it is no longer 404.
    let (status, body, _) = env
        .call_with(
            Some(&token),
            Method::POST,
            &format!("/api/v1/items/{}/playback", f.movie),
            Some(playback_body()),
        )
        .await;
    assert_ne!(status, 404, "playback = {status} {body}");
    let (status, _, _) = env
        .call_with(
            Some(&token),
            Method::PUT,
            &format!("/api/v1/items/{}/progress", f.movie),
            Some(json!({"position_ms": 1000, "duration_ms": 10000})),
        )
        .await;
    assert_eq!(status, 200);
    // The other library is still hidden.
    let (status, _, _) = env
        .call_with(
            Some(&token),
            Method::GET,
            &format!("/api/v1/series/{}", f.series),
            None,
        )
        .await;
    assert_eq!(status, 404, "the un-granted series");

    // A per-user grant adds the shows library; the union is both.
    let (status, body, _) = env
        .call(
            Method::PUT,
            &format!("/api/v1/admin/users/{viewer}/libraries"),
            Some(json!({"library_ids": [f.movie_lib, f.show_lib]})),
        )
        .await;
    assert_eq!(status, 200, "user libraries: {body}");
    let mut both = visible(&env, &token).await;
    both.sort();
    let mut want = vec![f.movie_lib.clone(), f.show_lib.clone()];
    want.sort();
    assert_eq!(both, want, "the union of the grants");
    let (status, _, _) = env
        .call_with(
            Some(&token),
            Method::GET,
            &format!("/api/v1/episodes/{}", f.episode),
            None,
        )
        .await;
    assert_eq!(status, 200);

    // Removing the grants hides them again.
    grant(&env, &f.movie_lib, vec![]).await;
    grant(&env, &f.show_lib, vec![]).await;
    assert!(visible(&env, &token).await.is_empty());
    let (status, _, _) = env
        .call_with(
            Some(&token),
            Method::GET,
            &format!("/api/v1/movies/{}", f.movie),
            None,
        )
        .await;
    assert_eq!(status, 404, "the movie after removal");
}

/// Rigorous permission matrix: verifies an ungranted user and a single-library
/// user (`movie_lib` only) cannot see or probe `show_lib` or its items via any
/// catalog, search, metadata, image, playback, download, progress, acquisition,
/// or Watch Party endpoint, and that revoking a grant hides prior progress too.
#[tokio::test]
async fn exhaustive_library_access_upheld_across_all_surfaces() {
    let mut env = new_env().await;
    let f = fixture(&env).await;
    let collection_id = "hidden-col";
    env.app
        .db
        .query(
            "INSERT INTO collections (id, library_id, provider, provider_id, name, overview, created_at) \
             VALUES (?, ?, 'tmdb', '99', 'Hidden Saga', '', 1)",
        )
        .bind(collection_id)
        .bind(&f.show_lib)
        .execute(&env.app.db)
        .await
        .expect("collection");
    env.app.search.rebuild(None).await.expect("reindex");

    let empty_token = env.sign_in("nobody", false).await;
    let films_token = env.sign_in("family", false).await;
    let family_id = env.user_id("family").await;

    grant(&env, &f.movie_lib, vec![family_id.clone()]).await;

    // 1. User with ZERO library grants sees no libraries, titles, rows,
    //    collections, search hits for hidden titles, or items.
    for (method, path, body) in [
        (
            Method::GET,
            format!("/api/v1/libraries/{}", f.movie_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/titles", f.movie_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/collections", f.movie_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/genres", f.movie_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/years", f.movie_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/collections/{collection_id}"),
            None,
        ),
        (Method::GET, format!("/api/v1/movies/{}", f.movie), None),
        (Method::GET, format!("/api/v1/series/{}", f.series), None),
        (
            Method::GET,
            format!("/api/v1/series/{}/seasons/1", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/episodes", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/languages", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/progress", f.series),
            None,
        ),
        (Method::GET, format!("/api/v1/episodes/{}", f.episode), None),
        (
            Method::GET,
            format!("/api/v1/items/{}/progress", f.movie),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/items/{}/progress", f.movie),
            Some(json!({"position_ms": 1000, "duration_ms": 10000})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/continue-watching/{}", f.movie),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/continue-watching/{}", f.movie),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/items/{}/segments", f.movie),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/items/{}/playback", f.movie),
            Some(playback_body()),
        ),
        (
            Method::POST,
            format!("/api/v1/files/{}/download", f.movie_file),
            None,
        ),
        (
            Method::GET,
            format!("/images/movies/{}/poster", f.movie),
            None,
        ),
        (
            Method::GET,
            format!("/images/episodes/{}/thumb", f.episode),
            None,
        ),
        (
            Method::GET,
            format!("/images/series/{}/episodes/1/1/thumb", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/titles/{}/acquisition", f.movie),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/titles/{}/acquisition", f.series),
            None,
        ),
        (
            Method::POST,
            "/api/v1/watch-party/rooms".to_string(),
            Some(json!({"item_id": f.movie})),
        ),
    ] {
        let (status, resp, _) = env
            .call_with(Some(&empty_token), method.clone(), &path, body)
            .await;
        assert_eq!(
            status, 404,
            "empty user should get 404 for {method} {path}, got {status}: {resp}"
        );
    }

    for list_path in [
        "/api/v1/libraries".to_string(),
        "/api/v1/titles".to_string(),
        format!("/api/v1/titles?library_id={}", f.movie_lib),
        "/api/v1/rows/just_added".to_string(),
        "/api/v1/collections".to_string(),
        "/api/v1/continue-watching".to_string(),
    ] {
        let (status, resp, _) = env
            .call_with(Some(&empty_token), Method::GET, &list_path, None)
            .await;
        assert_eq!(status, 200, "{list_path}: {resp}");
        assert!(
            resp["items"].as_array().is_some_and(Vec::is_empty),
            "empty user leaked items on {list_path}: {resp}"
        );
    }

    for q in ["Heat", "Show", "Pilot", "Films", "Shows"] {
        for path in [
            format!("/api/v1/search?q={q}"),
            format!("/api/v1/search?q={q}&library_id={}", f.show_lib),
        ] {
            let (status, resp, _) = env
                .call_with(Some(&empty_token), Method::GET, &path, None)
                .await;
            assert_eq!(status, 200, "search {path}: {resp}");
            let items = resp["items"].as_array().expect("items array");
            assert!(
                items
                    .iter()
                    .all(|h| h["discovery"].as_bool() == Some(true) || h["kind"] == "setting"),
                "empty user saw owned/library search hit on {path}: {resp}"
            );
        }
    }

    // 2. User granted ONLY `movie_lib` sees `movie_lib` items, NEVER `show_lib` items.
    for (method, path, body) in [
        (
            Method::GET,
            format!("/api/v1/libraries/{}", f.show_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/titles", f.show_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/collections", f.show_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/genres", f.show_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/libraries/{}/years", f.show_lib),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/collections/{collection_id}"),
            None,
        ),
        (Method::GET, format!("/api/v1/series/{}", f.series), None),
        (
            Method::GET,
            format!("/api/v1/series/{}/seasons/1", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/episodes", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/languages", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/series/{}/progress", f.series),
            None,
        ),
        (Method::GET, format!("/api/v1/episodes/{}", f.episode), None),
        (
            Method::GET,
            format!("/api/v1/items/{}/progress", f.episode),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/items/{}/progress", f.episode),
            Some(json!({"position_ms": 500, "duration_ms": 5000})),
        ),
        (
            Method::DELETE,
            format!("/api/v1/continue-watching/{}", f.episode),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/continue-watching/{}", f.episode),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/items/{}/segments", f.episode),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/items/{}/playback", f.episode),
            Some(playback_body()),
        ),
        (
            Method::POST,
            format!("/api/v1/files/{}/download", f.episode_file),
            None,
        ),
        (
            Method::GET,
            format!("/images/episodes/{}/thumb", f.episode),
            None,
        ),
        (
            Method::GET,
            format!("/images/series/{}/episodes/1/1/thumb", f.series),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/titles/{}/acquisition", f.series),
            None,
        ),
        (
            Method::POST,
            "/api/v1/watch-party/rooms".to_string(),
            Some(json!({"item_id": f.episode})),
        ),
    ] {
        let (status, resp, _) = env
            .call_with(Some(&films_token), method.clone(), &path, body)
            .await;
        assert_eq!(
            status, 404,
            "family user leaked {method} {path}, got {status}: {resp}"
        );
    }

    // Search for `Show` / `Pilot` / `Shows` / `Heat&library_id=<show_lib>` never reveals `show_lib`.
    for path in [
        "/api/v1/search?q=Show".to_string(),
        "/api/v1/search?q=Pilot".to_string(),
        "/api/v1/search?q=Shows".to_string(),
        format!("/api/v1/search?q=Heat&library_id={}", f.show_lib),
        format!("/api/v1/search?q=Show&library_id={}", f.show_lib),
    ] {
        let (status, resp, _) = env
            .call_with(Some(&films_token), Method::GET, &path, None)
            .await;
        assert_eq!(status, 200, "search {path}: {resp}");
        let items = resp["items"].as_array().expect("items");
        assert!(
            items
                .iter()
                .all(|h| h["library_id"].as_str() != Some(f.show_lib.as_str())
                    && h["id"].as_str() != Some(f.show_lib.as_str())
                    && h["id"].as_str() != Some(f.series.as_str())
                    && h["id"].as_str() != Some(f.episode.as_str())),
            "family user saw show_lib item in search {path}: {resp}"
        );
    }

    // `titles` filter mentioning ungranted `show_lib` returns empty.
    let (status, titles_filtered, _) = env
        .call_with(
            Some(&films_token),
            Method::GET,
            &format!("/api/v1/titles?library_id={}", f.show_lib),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(titles_filtered["items"]
        .as_array()
        .is_some_and(Vec::is_empty));

    // Write progress on granted `movie`, then revoke `movie_lib`: progress & continue-watching hide immediately.
    let (status, _, _) = env
        .call_with(
            Some(&films_token),
            Method::PUT,
            &format!("/api/v1/items/{}/progress", f.movie),
            Some(json!({"position_ms": 1000, "duration_ms": 10000})),
        )
        .await;
    assert_eq!(status, 200);

    let (status, _, _) = env
        .call(
            Method::PUT,
            &format!("/api/v1/admin/users/{family_id}/libraries"),
            Some(json!({"library_ids": []})),
        )
        .await;
    assert_eq!(status, 200);

    let (status, cw, _) = env
        .call_with(
            Some(&films_token),
            Method::GET,
            "/api/v1/continue-watching",
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(
        cw["items"].as_array().is_some_and(Vec::is_empty),
        "continue-watching leaked revoked movie: {cw}"
    );
    let (status, _, _) = env
        .call_with(
            Some(&films_token),
            Method::GET,
            &format!("/api/v1/items/{}/progress", f.movie),
            None,
        )
        .await;
    assert_eq!(status, 404);
}

/// `strs` is re-exported for a caller that needs it.
#[allow(dead_code)]
fn keep(body: &Value, key: &str) -> Vec<String> {
    strs(body, key)
}
