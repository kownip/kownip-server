//! A request for some seasons of a series, from the API to the monitored
//! flags: the seasons that were picked are monitored, the others are not.

use std::collections::BTreeMap;

use http::Method;
use kownip_mocks::tmdb::{Episode, Server, Title};
use serde_json::json;

use super::app_tests::{new_env_with, sign_in, str_at, Env};

/// A series of three seasons of two episodes and one special, all aired.
fn long_show() -> Title {
    let season = |year: i64, episodes: i64| {
        (1..=episodes)
            .map(|number| Episode {
                number,
                name: format!("Part {number}"),
                air_date: format!("{year}-01-0{number}"),
                ..Episode::default()
            })
            .collect::<Vec<_>>()
    };
    Title {
        id: 1434,
        kind: "tv".into(),
        title: "Long Show".into(),
        date: "1999-01-31".into(),
        language: "en".into(),
        seasons: BTreeMap::from([
            (0, season(1999, 1)),
            (1, season(1999, 2)),
            (2, season(2000, 2)),
            (3, season(2001, 2)),
        ]),
        ..Title::default()
    }
}

/// Each season's own flag and the flags of its episodes, by number.
type Flags = BTreeMap<i64, (bool, Vec<bool>)>;

async fn flags(env: &Env, series: &str) -> Flags {
    let path = format!("/api/v1/admin/series/{series}/monitoring");
    let (status, body, _) = env.call(Method::GET, &path, None).await;
    assert_eq!(status, 200, "{body}");
    let rows = |key: &str| body[key].as_array().cloned().unwrap_or_default();
    let mut out = Flags::new();
    for s in rows("seasons") {
        out.insert(
            s["number"].as_i64().expect("number"),
            (s["monitored"] == json!(true), Vec::new()),
        );
    }
    for e in rows("episodes") {
        let season = e["season"].as_i64().expect("season");
        out.get_mut(&season)
            .expect("the season of an episode")
            .1
            .push(e["monitored"] == json!(true));
    }
    out
}

/// Requests `seasons` and gives the series row, once the rows of the whole
/// guide are in the library.
async fn request(env: &Env, metadata_id: &str, library: &str, seasons: &[i64]) -> String {
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/requests",
            Some(json!({"metadata_id": metadata_id, "library_id": library, "seasons": seasons})),
        )
        .await;
    assert!(status == 201 || status == 200, "{status} {body}");
    let series = str_at(&body, &["title_id"]).to_string();
    assert!(!series.is_empty(), "{body}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while flags(env, &series)
        .await
        .values()
        .map(|s| s.1.len())
        .sum::<usize>()
        < 7
    {
        assert!(std::time::Instant::now() < deadline, "no guide rows");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    series
}

#[tokio::test]
async fn a_request_monitors_only_the_seasons_it_names() {
    let stub = Server::start(vec![long_show()]).await;
    let base = stub.url().to_string();
    let env = new_env_with(|cfg| {
        cfg.tmdb_api_key = moss_platform::secrets::Secret::new("stub-key");
        cfg.tmdb_base_url = base;
    })
    .await;
    let library = env.create_library("Shows", moss_catalog::KIND_SHOWS).await;
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/admin/quality-profiles",
            Some(json!({
                "name": "HD",
                "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
                "cutoff": 0,
                "upgrade_allowed": false,
                "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let (status, found, _) = env
        .call(Method::GET, "/api/v1/search/online?q=long+show", None)
        .await;
    assert_eq!(status, 200, "{found}");
    let metadata_id = found["items"][0]["id"].as_str().expect("a hit").to_string();

    let on = |n: usize| (true, vec![true; n]);
    let off = |n: usize| (false, vec![false; n]);
    let series = request(&env, &metadata_id, &library, &[1]).await;
    let want = Flags::from([(0, off(1)), (1, on(2)), (2, off(2)), (3, off(2))]);
    assert_eq!(flags(&env, &series).await, want, "season 1");

    // A second request, for a series the library holds already.
    assert_eq!(request(&env, &metadata_id, &library, &[3]).await, series);
    let want = Flags::from([(0, off(1)), (1, on(2)), (2, off(2)), (3, on(2))]);
    assert_eq!(flags(&env, &series).await, want, "then season 3");

    // The guide read again keeps them.
    let refresh = format!("/api/v1/libraries/{library}/metadata/refresh");
    let (status, job, _) = env.call(Method::POST, &refresh, None).await;
    assert_eq!(status, 202, "{job}");
    env.wait_state(&refresh, "completed").await;
    assert_eq!(flags(&env, &series).await, want, "after a refresh");
}

async fn request_as(env: &Env, token: &str, body: serde_json::Value) {
    let (status, answer, _) = env
        .call_with(Some(token), Method::POST, "/api/v1/requests", Some(body))
        .await;
    assert_eq!(status, 201, "{answer}");
}

/// What `GET /requests` says others asked for, as (library, season).
async fn others(env: &Env, token: &str) -> Vec<(String, Option<i64>)> {
    let (status, body, _) = env
        .call_with(Some(token), Method::GET, "/api/v1/requests", None)
        .await;
    assert_eq!(status, 200, "{body}");
    let mut out: Vec<_> = body["others"]
        .as_array()
        .expect("others")
        .iter()
        .map(|o| {
            // The fact alone: no user and no request.
            let keys: Vec<&String> = o.as_object().expect("an entry").keys().collect();
            assert_eq!(keys, ["library_id", "metadata_id", "season"], "{o}");
            (str_at(o, &["library_id"]).to_string(), o["season"].as_i64())
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn another_users_open_requests_are_told_without_who_made_them() {
    let stub = Server::start(vec![long_show()]).await;
    let base = stub.url().to_string();
    let env = new_env_with(|cfg| {
        cfg.tmdb_api_key = moss_platform::secrets::Secret::new("stub-key");
        cfg.tmdb_base_url = base;
    })
    .await;
    let shared = env.create_library("Shows", moss_catalog::KIND_SHOWS).await;
    let private = env
        .create_library("Private", moss_catalog::KIND_SHOWS)
        .await;
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/admin/quality-profiles",
            Some(json!({
                "name": "HD",
                "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
                "cutoff": 0,
                "upgrade_allowed": false,
                "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let (_, found, _) = env
        .call(Method::GET, "/api/v1/search/online?q=long+show", None)
        .await;
    let show = found["items"][0]["id"].as_str().expect("a hit").to_string();

    let asker = sign_in(&env, "asker", false).await;
    let other = sign_in(&env, "other", false).await;
    for (user, libraries) in [("asker", vec![&shared, &private]), ("other", vec![&shared])] {
        let id = env.user_id(user).await;
        let (status, body, _) = env
            .call(
                Method::PUT,
                &format!("/api/v1/admin/users/{id}/libraries"),
                Some(json!({ "library_ids": libraries })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
    }

    let ask = |library: &str, extra: serde_json::Value| {
        let mut body = json!({"metadata_id": show, "library_id": library});
        for (key, value) in extra.as_object().expect("an object") {
            body[key] = value.clone();
        }
        body
    };
    request_as(&env, &asker, ask(&shared, json!({"seasons": [1]}))).await;
    // Some episodes leave the season open to ask for.
    request_as(
        &env,
        &asker,
        ask(&shared, json!({"season": 2, "episodes": [1]})),
    )
    .await;
    // A library the other user cannot see.
    request_as(&env, &asker, ask(&private, json!({"seasons": [3]}))).await;

    assert_eq!(others(&env, &other).await, [(shared.clone(), Some(1))]);
    assert_eq!(others(&env, &asker).await, [], "one's own are in items");

    // With no season: every season but the specials.
    request_as(&env, &asker, ask(&private, json!({}))).await;
    assert_eq!(others(&env, &other).await, [(shared, Some(1))]);
}

/// [`long_show`] with season 4 announced: the guide lists it, undated far
/// ahead of today.
fn announced_show() -> Title {
    let mut show = long_show();
    show.seasons.insert(
        4,
        vec![Episode {
            number: 1,
            name: "Part 1".into(),
            air_date: "2099-01-01".into(),
            ..Episode::default()
        }],
    );
    show
}

/// The seasons of `series` that are monitored, but the specials.
async fn monitored(env: &Env, series: &str) -> Vec<i64> {
    flags(env, series)
        .await
        .into_iter()
        .filter(|(number, (on, _))| *number > 0 && *on)
        .map(|(number, _)| number)
        .collect()
}

/// Requests `extra` of the show as the admin and gives the series row, once
/// the guide's seasons are in the library.
async fn ask_announced(extra: serde_json::Value) -> (Env, Server, String, String) {
    let stub = Server::start(vec![announced_show()]).await;
    let base = stub.url().to_string();
    let env = new_env_with(|cfg| {
        cfg.tmdb_api_key = moss_platform::secrets::Secret::new("stub-key");
        cfg.tmdb_base_url = base;
    })
    .await;
    let library = env.create_library("Shows", moss_catalog::KIND_SHOWS).await;
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/admin/quality-profiles",
            Some(json!({
                "name": "HD",
                "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
                "cutoff": 0,
                "upgrade_allowed": false,
                "formats": {"min": 0, "cutoff": 0, "min_upgrade": 1},
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let (_, found, _) = env
        .call(Method::GET, "/api/v1/search/online?q=long+show", None)
        .await;
    let show = found["items"][0]["id"].as_str().expect("a hit").to_string();
    // No options read before: the request itself learns the guide.
    let mut ask = json!({"metadata_id": show, "library_id": library});
    for (key, value) in extra.as_object().expect("an object") {
        ask[key] = value.clone();
    }
    let (status, body, _) = env.call(Method::POST, "/api/v1/requests", Some(ask)).await;
    assert_eq!(status, 201, "{body}");
    let series = str_at(&body, &["title_id"]).to_string();
    let options = format!("/api/v1/requests/options?metadata_id={show}");
    let (status, body, _) = env.call(Method::GET, &options, None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["defaults"]["monitor_new_seasons"], json!(null));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while flags(&env, &series).await.get(&4).map_or(0, |s| s.1.len()) == 0 {
        assert!(std::time::Instant::now() < deadline, "no guide rows");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    (env, stub, series, show)
}

/// Adds a season the guide did not have when the request was made.
async fn add_season(env: &Env, series: &str, number: i64) {
    let mut season = moss_catalog::Season {
        series_id: series.to_string(),
        number,
        ..moss_catalog::Season::default()
    };
    env.app
        .store
        .create_season(&mut season)
        .await
        .expect("season");
}

async fn new_seasons_setting(env: &Env, series: &str) -> String {
    let path = format!("/api/v1/admin/series/{series}/settings");
    let (status, body, _) = env.call(Method::GET, &path, None).await;
    assert_eq!(status, 200, "{body}");
    str_at(&body, &["monitor_new_seasons"]).to_string()
}

#[tokio::test]
async fn some_seasons_monitor_no_other_announced_or_later_one() {
    let (env, _stub, series, show) = ask_announced(json!({"seasons": [1]})).await;
    assert_eq!(monitored(&env, &series).await, [1]);
    assert_eq!(new_seasons_setting(&env, &series).await, "none");
    add_season(&env, &series, 5).await;
    assert_eq!(monitored(&env, &series).await, [1]);

    // A later request adds its season and nothing else.
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/requests",
            Some(json!({"metadata_id": show, "seasons": [2]})),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(monitored(&env, &series).await, [1, 2]);
    assert_eq!(new_seasons_setting(&env, &series).await, "none");
}

#[tokio::test]
async fn every_season_monitors_the_announced_and_later_ones() {
    let (env, _stub, series, _) = ask_announced(json!({"seasons": [1, 2, 3, 4]})).await;
    assert_eq!(new_seasons_setting(&env, &series).await, "all");
    add_season(&env, &series, 5).await;
    assert_eq!(monitored(&env, &series).await, [1, 2, 3, 4, 5]);
}

#[tokio::test]
async fn chosen_new_seasons_take_only_the_ones_the_guide_did_not_list() {
    let extra = json!({"seasons": [1], "monitor_new_seasons": "all"});
    let (env, _stub, series, _) = ask_announced(extra).await;
    // Season 4 was listed and not picked.
    assert_eq!(monitored(&env, &series).await, [1]);
    assert_eq!(new_seasons_setting(&env, &series).await, "all");
    add_season(&env, &series, 5).await;
    assert_eq!(monitored(&env, &series).await, [1, 5]);
}
