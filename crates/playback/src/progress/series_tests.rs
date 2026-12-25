//! The series-progress tests, ported from
//! `internal/playback/progress/series_test.go`.

use http::HeaderMap;

use crate::progress::items::Summary;
use crate::progress::testenv::{decode, request_full, Env};
use crate::progress::{Entry, KIND_EPISODE};
use moss_platform::timestamp::{Duration, SECOND};

async fn series_env() -> Env {
    let env = Env::new().await;
    env.items.set_series("s1", vec!["e1", "e2", "e3"]);
    env.items.set_series("s2", Vec::new());
    env
}

#[tokio::test]
async fn series_progress_revision() {
    let env = series_env().await;
    let get = |user: &'static str, tag: Option<String>| {
        let router = env.router.clone();
        async move {
            let mut headers = HeaderMap::new();
            if let Some(tag) = tag {
                headers.insert("if-none-match", tag.parse().expect("header"));
            }
            let (status, response_headers, body) = request_full(
                &router,
                "GET",
                "/api/v1/series/s1/progress",
                "",
                &headers,
                user,
            )
            .await;
            let tag = response_headers
                .get("etag")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string();
            (status, tag, body)
        }
    };

    let (status, tag, _) = get("local", None).await;
    assert_eq!(status, 200);
    assert!(!tag.is_empty(), "no ETag");

    let (status, _, body) = get("local", Some(tag.clone())).await;
    assert_eq!(status, 304, "unchanged: {}", String::from_utf8_lossy(&body));
    assert!(body.is_empty());

    let (status, _, _) = get("other", Some(tag.clone())).await;
    assert_eq!(status, 200, "another user must not share the tag");

    env.store
        .upsert(Entry {
            user_id: "local".to_string(),
            owner_kind: KIND_EPISODE.to_string(),
            owner_id: "e1".to_string(),
            position_ms: 20,
            duration_ms: 100,
            ..Entry::default()
        })
        .await
        .expect("upsert");
    let (status, updated_tag, body) = get("local", Some(tag)).await;
    assert_eq!(status, 200, "updated: {}", String::from_utf8_lossy(&body));
    assert!(String::from_utf8_lossy(&body).contains(r#""position_ms":20"#));

    env.store
        .delete("local", KIND_EPISODE, "e1")
        .await
        .expect("delete");
    let (status, deleted_tag, body) = get("local", Some(updated_tag)).await;
    assert_eq!(status, 200, "deleted: {}", String::from_utf8_lossy(&body));
    assert!(!String::from_utf8_lossy(&body).contains(r#""position_ms":20"#));

    env.items.set_series("s1", vec!["e2", "e1"]);
    let (status, _, _) = get("local", Some(deleted_tag)).await;
    assert_eq!(status, 200, "reordered episodes must change the tag");
}

/// What the page of a series offers is what Home offers, and season 1 comes
/// before the specials.
#[tokio::test]
async fn the_episode_to_go_on_with() {
    /// One save: (episode, position of 100, watched), a second after the one before.
    type Saves = &'static [(&'static str, i64, bool)];
    type Ids = &'static [&'static str];
    // (what, saves, episodes without a file, next, skipped)
    let cases: [(&str, Saves, Ids, &str, Ids); 13] = [
        ("nothing watched", &[], &[], "e1", &[]),
        ("the first has no file", &[], &["e1"], "e2", &["e1"]),
        ("one watched", &[("e1", 95, true)], &[], "e2", &[]),
        (
            "started, none finished",
            &[("e3", 40, false), ("e2", 20, false)],
            &[],
            "e2",
            &[],
        ),
        (
            "started after a gap",
            &[("e1", 95, true), ("e3", 40, false)],
            &[],
            "e3",
            &[],
        ),
        (
            "the started one has no file",
            &[("e1", 95, true), ("e3", 40, false)],
            &["e3"],
            "e2",
            &[],
        ),
        (
            "an old episode played again",
            &[("e1", 95, true), ("e2", 95, true), ("e1", 40, false)],
            &[],
            "e3",
            &[],
        ),
        (
            "a special watched after episode 1",
            &[("e1", 95, true), ("x1", 95, true)],
            &[],
            "e2",
            &[],
        ),
        ("a special started", &[("x2", 40, false)], &[], "x2", &[]),
        (
            "every numbered episode watched",
            &[("e1", 95, true), ("e2", 95, true), ("e3", 95, true)],
            &[],
            "x1",
            &[],
        ),
        (
            "only specials have a file",
            &[],
            &["e1", "e2", "e3", "x1"],
            "x2",
            &["x1"],
        ),
        (
            "the next one is not here yet",
            &[
                ("x1", 95, true),
                ("x2", 95, true),
                ("e1", 95, true),
                ("e2", 95, true),
            ],
            &["e3"],
            "",
            &["e3"],
        ),
        (
            "all watched",
            &[
                ("x1", 95, true),
                ("x2", 95, true),
                ("e1", 95, true),
                ("e2", 95, true),
                ("e3", 95, true),
            ],
            &[],
            "",
            &[],
        ),
    ];
    for (what, saves, gone, next, skipped) in cases {
        let env = Env::new().await;
        for id in ["x1", "x2"] {
            env.add_episode(Summary {
                id: id.to_string(),
                series_id: "s1".to_string(),
                ..Summary::default()
            })
            .await;
        }
        env.items
            .set_series_with_specials("s1", vec!["x1", "x2"], vec!["e1", "e2", "e3"]);
        *env.items.gone.lock().expect("gone") = gone.iter().map(|id| id.to_string()).collect();
        for (id, position, watched) in saves {
            let entry = Entry {
                user_id: "local".to_string(),
                owner_kind: KIND_EPISODE.to_string(),
                owner_id: id.to_string(),
                position_ms: *position,
                duration_ms: 100,
                watched: *watched,
                ..Entry::default()
            };
            let saved = env.store.save_playback(entry, None, Duration::ZERO).await;
            saved.expect("save");
            env.advance(SECOND);
        }
        let (status, raw) = env
            .do_request("GET", "/api/v1/series/s1/progress", "")
            .await;
        assert_eq!(status, 200, "{what}");
        let answer = decode(&raw);
        let missing: Vec<&str> = answer["skipped"]
            .as_array()
            .expect("skipped")
            .iter()
            .map(|e| e["id"].as_str().expect("id"))
            .collect();
        assert_eq!(
            answer["next_episode_id"].as_str().unwrap_or(""),
            next,
            "{what}"
        );
        assert_eq!(missing, skipped, "{what}");

        // Home's card of the series, when it has one that is not a replay.
        let (_, raw) = env.do_request("GET", "/api/v1/continue-watching", "").await;
        if let Some(card) = decode(&raw)["items"].get(0) {
            let id = card["item_id"].as_str().expect("id");
            let again = saves
                .iter()
                .any(|(saved, _, watched)| *saved == id && *watched);
            assert!(again || id == next, "{what}: Home shows {id}");
        }
    }
}
