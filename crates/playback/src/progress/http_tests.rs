use http::HeaderMap;

use super::super::items::Summary;
use super::super::testenv::{decode, error_code, request_as, Env, START};
use super::super::{Entry, KIND_EPISODE, KIND_MOVIE};
use moss_platform::timestamp::{MILLISECOND, MINUTE};

#[tokio::test]
async fn heartbeat_validation() {
    let env = Env::new().await;
    let cases: [(&str, &str, &str, &str, u16, &str); 10] = [
        (
            "negative age",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":1,"duration_ms":10,"age_ms":-1}"#,
            400,
            "invalid_position",
        ),
        (
            "negative position",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":-1,"duration_ms":10}"#,
            400,
            "invalid_position",
        ),
        (
            "zero duration",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":0,"duration_ms":0}"#,
            400,
            "invalid_position",
        ),
        (
            "position past duration",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":11,"duration_ms":10}"#,
            400,
            "invalid_position",
        ),
        (
            "missing fields",
            "PUT",
            "/api/v1/items/m1/progress",
            "{}",
            400,
            "invalid_position",
        ),
        (
            "unknown field",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":1,"duration_ms":10,"bogus":1}"#,
            400,
            "invalid_json",
        ),
        (
            "unknown item",
            "PUT",
            "/api/v1/items/nope/progress",
            r#"{"position_ms":1,"duration_ms":10}"#,
            404,
            "not_found",
        ),
        (
            "unknown file",
            "PUT",
            "/api/v1/items/m1/progress",
            r#"{"position_ms":1,"duration_ms":10,"file_id":"nope"}"#,
            404,
            "file_not_found",
        ),
        (
            "delete unknown item",
            "DELETE",
            "/api/v1/items/nope/progress",
            "",
            404,
            "not_found",
        ),
        (
            "bad limit",
            "GET",
            "/api/v1/continue-watching?limit=0",
            "",
            400,
            "invalid_limit",
        ),
    ];
    for (name, method, target, body, status, code) in cases {
        let (got_status, raw) = env.do_request(method, target, body).await;
        assert_eq!(
            got_status,
            status,
            "{name}: body = {}",
            String::from_utf8_lossy(&raw)
        );
        assert_eq!(error_code(&raw), code, "{name}");
    }
}

#[tokio::test]
async fn continue_watching_groups_series_before_limit() {
    let env = Env::new().await;
    env.add_episode(Summary {
        id: "other".to_string(),
        series_id: "s2".to_string(),
        title: "The Show".to_string(),
        year: 2010,
        ..Default::default()
    })
    .await;
    env.items.set_series("s1", vec!["e1", "e2"]);
    env.items.set_series("s2", vec!["other"]);
    for id in ["other", "e2", "e1"] {
        env.upsert(Entry {
            user_id: "local".to_string(),
            owner_kind: KIND_EPISODE.to_string(),
            owner_id: id.to_string(),
            position_ms: 1000,
            duration_ms: 10_000,
            ..Entry::default()
        })
        .await;
    }
    let (status, raw) = env
        .do_request("GET", "/api/v1/continue-watching?limit=2", "")
        .await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    let got = decode(&raw);
    let items = got["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0]["item_id"], "e1");
    assert_eq!(items[1]["item_id"], "other");
    assert_eq!(items[0]["next_episode"]["id"], "e2");
}

#[tokio::test]
async fn continue_watching_leaves_out_an_item_until_its_file_is_back() {
    let env = Env::new().await;
    env.items.set_series("s1", vec!["e1", "e2"]);
    for (kind, id) in [
        (KIND_MOVIE, "m2"),
        (KIND_EPISODE, "e1"),
        (KIND_EPISODE, "e2"),
        (KIND_MOVIE, "m1"),
    ] {
        env.upsert(Entry {
            user_id: "local".to_string(),
            owner_kind: kind.to_string(),
            owner_id: id.to_string(),
            position_ms: 1000,
            duration_ms: 10_000,
            ..Entry::default()
        })
        .await;
    }
    // (items without a file, the row)
    for (gone, want) in [
        (vec![], vec!["m1", "e2", "m2"]),
        (vec!["m1"], vec!["e2", "m2"]),
        // The older started episode of the series, which still plays.
        (vec!["m1", "e2"], vec!["e1", "m2"]),
        (vec!["m1", "e1", "e2"], vec!["m2"]),
        (vec![], vec!["m1", "e2", "m2"]),
    ] {
        *env.items.gone.lock().expect("gone") = gone.iter().map(|id| id.to_string()).collect();
        let (status, raw) = env.do_request("GET", "/api/v1/continue-watching", "").await;
        assert_eq!(status, 200);
        let got = decode(&raw);
        let ids: Vec<&str> = got["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|i| i["item_id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids, want, "without a file: {gone:?}");
    }
}

/// A finished episode leaves its place to the next one, which was not started.
/// The card is the item to name in the route that takes the series off.
#[tokio::test]
async fn continue_watching_has_the_next_episode_until_the_series_is_removed() {
    let env = Env::new().await;
    env.items.set_series("s1", vec!["e1", "e2"]);
    let done = r#"{"position_ms":100,"duration_ms":100}"#;
    let (status, _) = env
        .do_request("PUT", "/api/v1/items/e1/progress", done)
        .await;
    assert_eq!(status, 200);
    let items = async || {
        let (_, raw) = env.do_request("GET", "/api/v1/continue-watching", "").await;
        decode(&raw)["items"].as_array().expect("items").clone()
    };
    let shown = items().await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["item_id"], "e2");
    assert_eq!(shown[0]["position_ms"], 0);
    assert_eq!(shown[0]["series_id"], "s1");

    for (method, id, status, left) in [
        ("DELETE", "nope", 404, 1),
        ("DELETE", "e2", 204, 0),
        ("DELETE", "e2", 204, 0),
        ("PUT", "nope", 404, 0),
        ("PUT", "e2", 204, 1),
        ("PUT", "e2", 204, 1),
    ] {
        let target = format!("/api/v1/continue-watching/{id}");
        let (got, _) = env.do_request(method, &target, "").await;
        assert_eq!((got, items().await.len()), (status, left), "{method} {id}");
    }
}

/// `KIND_EPISODE`/`KIND_MOVIE` are used by the series tests too.
#[allow(dead_code)]
fn kinds() -> (&'static str, &'static str) {
    (KIND_MOVIE, KIND_EPISODE)
}

#[tokio::test]
async fn a_late_save_does_not_replace_a_newer_one_from_the_same_player() {
    let env = Env::new().await;
    // (name, position, player, stored position after it)
    for (name, position, player, stored) in [
        ("first", 2000, r#","player":{"id":"a","seq":2}"#, 2000),
        ("late", 4000, r#","player":{"id":"a","seq":1}"#, 2000),
        ("repeated", 4000, r#","player":{"id":"a","seq":2}"#, 2000),
        (
            "newer, seeked back",
            1000,
            r#","player":{"id":"a","seq":3}"#,
            1000,
        ),
        (
            "another player",
            5000,
            r#","player":{"id":"b","seq":1}"#,
            5000,
        ),
        ("no order", 6000, "", 6000),
        (
            "after no order",
            3000,
            r#","player":{"id":"b","seq":2}"#,
            3000,
        ),
    ] {
        let body = format!(r#"{{"position_ms":{position},"duration_ms":10000{player}}}"#);
        let (status, raw) = env
            .do_request("PUT", "/api/v1/items/m1/progress", &body)
            .await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(decode(&raw)["position_ms"], stored, "{name}: answer");
        let (_, raw) = env.do_request("GET", "/api/v1/items/m1/progress", "").await;
        assert_eq!(decode(&raw)["position_ms"], stored, "{name}: stored");
    }
}

#[tokio::test]
async fn a_save_with_half_an_order_or_a_bad_player_id_is_rejected() {
    let env = Env::new().await;
    let long = format!(r#"{{"id":"{}","seq":1}}"#, "a".repeat(65));
    for player in [
        r#"{"id":"a"}"#,
        r#"{"seq":1}"#,
        r#"{"id":"","seq":1}"#,
        &long,
    ] {
        let body = format!(r#"{{"position_ms":1,"duration_ms":10,"player":{player}}}"#);
        let (status, raw) = env
            .do_request("PUT", "/api/v1/items/m1/progress", &body)
            .await;
        assert_eq!(status, 400, "{player}");
        assert_eq!(error_code(&raw), "invalid_json", "{player}");
    }
}

#[tokio::test]
async fn a_place_with_an_age_does_not_replace_a_newer_one() {
    let env = Env::new().await;
    let target = "/api/v1/items/m1/progress";
    for (position, age, stored) in [
        (2_000, "", 2_000),
        (4_000, r#","age_ms":5000"#, 2_000),
        (1_000, r#","age_ms":0"#, 1_000),
    ] {
        let body = format!(r#"{{"position_ms":{position},"duration_ms":10000{age}}}"#);
        let (status, raw) = env.do_request("PUT", target, &body).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(decode(&raw)["position_ms"], stored, "{body}");
    }
}

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The ages a place can have, and one from before 1970, in milliseconds.
const AGES: [i64; 5] = [0, 2_000, HOUR_MS, 3 * DAY_MS, START.0 + DAY_MS];

#[tokio::test]
async fn a_place_has_the_time_at_which_it_was_watched() {
    for (age, watched_at) in AGES.into_iter().zip([
        "2027-01-15T08:00:00Z",
        "2027-01-15T07:59:58Z",
        "2027-01-15T07:00:00Z",
        "2027-01-12T08:00:00Z",
        "1970-01-01T00:00:00Z",
    ]) {
        let env = Env::new().await;
        let body = format!(r#"{{"position_ms":2000,"duration_ms":10000,"age_ms":{age}}}"#);
        let target = "/api/v1/items/m1/progress";
        for (method, body) in [("PUT", body.as_str()), ("GET", "")] {
            let (status, raw) = env.do_request(method, target, body).await;
            assert_eq!(status, 200, "{method}, age {age}");
            let got = decode(&raw);
            assert_eq!(got["updated_at"], watched_at, "{method}, age {age}");
        }
    }
}

/// Two players of one user come back online at the same time. The place that was
/// watched last stays, whichever save arrives last.
#[tokio::test]
async fn the_place_watched_last_stays_whatever_the_order_of_two_players() {
    let target = "/api/v1/items/m1/progress";
    // Watched 3 s apart: the earlier place at 6 s, the later one at 2 s.
    for age in [0, 2_000, HOUR_MS, 3 * DAY_MS] {
        let earlier = ("tv", 6_000, age + 3_000);
        let later = ("phone", 2_000, age);
        for order in [[earlier, later], [later, earlier]] {
            let env = Env::new().await;
            for (player, position, age) in order {
                let body = format!(
                    r#"{{"position_ms":{position},"duration_ms":10000,"age_ms":{age},"player":{{"id":"{player}","seq":1}}}}"#
                );
                let (status, _) = env.do_request("PUT", target, &body).await;
                assert_eq!(status, 200, "{body}");
            }
            let (_, raw) = env.do_request("GET", target, "").await;
            assert_eq!(decode(&raw)["position_ms"], 2_000, "{order:?}");
        }
    }
}

/// A TV that lost the network sends its place late: the phone's save was
/// stored while the TV was offline, before or after the TV's place was watched.
#[tokio::test]
async fn a_late_place_wins_over_a_save_from_before_it_was_watched() {
    let target = "/api/v1/items/m1/progress";
    // (time since the phone's save, age of the TV's place, stored position)
    for (since, age, stored) in [
        (5_000, 2_000, 8_000),
        (2_000, 5_000, 4_000),
        (2 * HOUR_MS, HOUR_MS, 8_000),
        (HOUR_MS, 2 * HOUR_MS, 4_000),
        (4 * DAY_MS, 3 * DAY_MS, 8_000),
        (3 * DAY_MS, 4 * DAY_MS, 4_000),
        (3 * DAY_MS, START.0 + DAY_MS, 4_000),
    ] {
        let env = Env::new().await;
        let phone = r#"{"position_ms":4000,"duration_ms":10000,"player":{"id":"phone","seq":1}}"#;
        env.do_request("PUT", target, phone).await;
        env.advance(since * MILLISECOND);
        let tv = format!(
            r#"{{"position_ms":8000,"duration_ms":10000,"age_ms":{age},"player":{{"id":"tv","seq":1}}}}"#
        );
        for (method, body) in [("PUT", tv.as_str()), ("GET", "")] {
            let (status, raw) = env.do_request(method, target, body).await;
            assert_eq!(status, 200, "{method}, {since} {age}");
            let position = &decode(&raw)["position_ms"];
            assert_eq!(*position, stored, "{method}, {since} {age}");
        }
    }
}

/// What was watched last comes first in Continue watching, when its save came
/// late too.
#[tokio::test]
async fn continue_watching_goes_by_when_a_late_place_was_watched() {
    let env = Env::new().await;
    let put = async |id: &str, age: i64| {
        let body = format!(r#"{{"position_ms":2000,"duration_ms":10000,"age_ms":{age}}}"#);
        let target = format!("/api/v1/items/{id}/progress");
        let (status, _) = env.do_request("PUT", &target, &body).await;
        assert_eq!(status, 200, "{id}");
    };
    put("m1", 0).await;
    env.advance(MINUTE);
    put("m2", 14_388).await;
    put("m3", 2 * HOUR_MS).await;
    let (_, raw) = env.do_request("GET", "/api/v1/continue-watching", "").await;
    let answer = decode(&raw);
    let ids: Vec<&str> = answer["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|card| card["item_id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, ["m2", "m1", "m3"]);
}

/// The sign-in comes before the parameter and the body, and the body before the
/// item.
#[tokio::test]
async fn the_checks_run_in_order() {
    let env = Env::new().await;
    let good = r#"{"position_ms":1,"duration_ms":10}"#;
    for (method, id, body, user, status, code) in [
        ("PUT", "%ff", "{", "", 401, "unauthenticated"),
        ("PUT", "nope", "{", "", 401, "unauthenticated"),
        ("DELETE", "nope", "", "", 401, "unauthenticated"),
        ("GET", "nope", "", "", 401, "unauthenticated"),
        ("PUT", "%ff", "{", "local", 404, "not_found"),
        ("DELETE", "%ff", "", "local", 404, "not_found"),
        ("GET", "%ff", "", "local", 404, "not_found"),
        ("PUT", "nope", "{", "local", 400, "invalid_json"),
        ("PUT", "nope", "", "local", 400, "invalid_json"),
        ("PUT", "nope", "{}", "local", 400, "invalid_position"),
        ("PUT", "nope", good, "local", 404, "not_found"),
        ("POST", "m1", good, "local", 404, "not_found"),
    ] {
        let target = format!("/api/v1/items/{id}/progress");
        let headers = HeaderMap::new();
        let (got, raw) = request_as(&env.router, method, &target, body, &headers, user).await;
        let name = format!("{method} {id} {body:?} as {user:?}");
        assert_eq!((got, error_code(&raw).as_str()), (status, code), "{name}");
    }
}

#[tokio::test]
async fn a_heartbeat_not_sent_as_json_is_refused() {
    // A browser sends a text body to another site without asking it first,
    // so only a JSON body can be trusted to come from moss's own pages.
    let env = Env::new().await;
    let mut headers = HeaderMap::new();
    headers.insert("content-type", "text/plain".parse().expect("header"));
    let body = r#"{"position_ms":1,"duration_ms":10}"#;
    let target = "/api/v1/items/m1/progress";
    let (status, raw) = request_as(&env.router, "PUT", target, body, &headers, "local").await;
    assert_eq!(
        (status, error_code(&raw).as_str()),
        (415, "unsupported_media_type")
    );
}

#[tokio::test]
async fn list_recent_spans_users_newest_first() {
    let env = Env::new().await;
    let entry = |user: &str, id: &str, position_ms: i64, watched: bool| Entry {
        user_id: user.to_string(),
        owner_kind: KIND_MOVIE.to_string(),
        owner_id: id.to_string(),
        position_ms,
        duration_ms: 100_000,
        watched,
        ..Entry::default()
    };
    env.upsert(entry("ada", "m1", 5_000, false)).await;
    env.upsert(entry("bo", "m2", 0, false)).await; // opened, never played: not listed
    env.upsert(entry("bo", "m3", 0, true)).await; // marked watched: listed
    env.upsert(entry("ada", "m4", 9_000, false)).await;

    let recent = env.store.list_recent(10).await.expect("list_recent");
    let got: Vec<(&str, &str)> = recent
        .iter()
        .map(|e| (e.user_id.as_str(), e.owner_id.as_str()))
        .collect();
    assert_eq!(got, vec![("ada", "m4"), ("bo", "m3"), ("ada", "m1")]);

    let first = env.store.list_recent(1).await.expect("list_recent");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].owner_id, "m4");
}
