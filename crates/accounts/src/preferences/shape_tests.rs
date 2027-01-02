//! One accepted and several refused documents for every preference key, the
//! per-user total, and the announcement of a change to the user's own devices.

use serde_json::json;

use super::*;
use moss_platform::api::Failure;
use moss_platform::db::dbtest;

fn user(id: &str) -> moss_platform::identity::User {
    moss_platform::identity::User {
        id: id.to_string(),
        ..moss_platform::identity::User::default()
    }
}

/// PUTs `value` under `key` for `user` and answers the status and error code.
async fn put(
    handler: &Handler,
    user: &moss_platform::identity::User,
    key: &str,
    value: &serde_json::Value,
) -> (u16, String) {
    let body = json!({ "value": value }).to_string().into_bytes();
    let response = match handler.put(user, key, body).await {
        Ok(response) => response,
        Err(failure) => {
            moss_platform::api::finish(Err::<axum::response::Response, Failure>(failure))
        }
    };
    let status = response.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .expect("body")
        .to_bytes();
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let code = parsed["error"]["code"].as_str().unwrap_or("").to_string();
    (status, code)
}

struct Case {
    key: &'static str,
    good: Vec<serde_json::Value>,
    bad: Vec<serde_json::Value>,
}

/// Every one of `rows` turned off.
fn shown_rows(rows: &[String]) -> serde_json::Value {
    rows.iter()
        .map(|row| (row.clone(), json!(false)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn cases() -> Vec<Case> {
    let long_query = "q".repeat(201);
    let many_queries: Vec<String> = (0..21).map(|n| format!("search {n}")).collect();
    let home_rows: Vec<String> = (0..=shapes::MAX_HOME_ROWS)
        .map(|i| format!("collection:{i:0>128}"))
        .collect();
    let many_widgets = vec![json!({"id": "egress", "size": "large", "option": "24h"}); 61];
    let many_pins: Vec<String> = (0..101).map(|n| format!("lib{n}")).collect();
    vec![
        Case {
            key: "appearance",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "scheme": "ocean", "cardSize": "x-large", "keyboardHelpButton": false, "keyboardTipsDisabled": true}),
            ],
            bad: vec![
                json!({"version": 1, "scheme": "amber"}),
                json!({"version": 1, "scheme": 3}),
                json!({"version": 1, "cardSize": "huge"}),
                json!({"version": 1, "keyboardHelpButton": "yes"}),
                json!({"version": 1, "keyboardTipsDisabled": 1}),
                json!({"version": 1, "reduceTransparency": "on"}),
                json!({"version": 2, "scheme": "moss"}),
            ],
        },
        Case {
            key: "subtitle-style",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "preset": "default", "account": {
                    "size": 5, "font": "dyslexia", "color": "#FFFFFF", "edge": "outline-shadow", "edgeColor": "#000000",
                    "edgeSize": 1.5, "edgeAngle": 90, "position": 12.5, "overrideEmbedded": true,
                    "background": {"color": "#101010", "opacity": 0.5, "padding": 0.25}}}),
            ],
            bad: vec![
                json!({"version": 1, "preset": ""}),
                json!({"version": 1, "preset": "x".repeat(65)}),
                json!({"version": 1, "preset": 4}),
                // One device's layer stays on that device.
                json!({"version": 1, "preset": "default", "account": {}, "device": {"size": 5}}),
                json!({"version": 1, "account": []}),
                json!({"version": 1, "account": {"size": 1.9}}),
                json!({"version": 1, "account": {"size": 12.1}}),
                json!({"version": 1, "account": {"size": "big"}}),
                json!({"version": 1, "account": {"font": "comic"}}),
                json!({"version": 1, "account": {"color": "white"}}),
                json!({"version": 1, "account": {"color": "#fff"}}),
                json!({"version": 1, "account": {"edge": "glow"}}),
                json!({"version": 1, "account": {"edgeColor": "#12345g"}}),
                json!({"version": 1, "account": {"edgeSize": 0.4}}),
                json!({"version": 1, "account": {"edgeAngle": 361}}),
                json!({"version": 1, "account": {"position": -1}}),
                json!({"version": 1, "account": {"overrideEmbedded": "true"}}),
                json!({"version": 1, "account": {"background": {"opacity": 1.1}}}),
                json!({"version": 1, "account": {"background": {"padding": -0.1}}}),
                json!({"version": 1, "account": {"background": {"blur": 3}}}),
                json!({"version": 1, "account": {"shadow": 3}}),
            ],
        },
        Case {
            key: "playback",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "audio": {"language": "ja"}, "subtitles": {"mode": "foreign_only", "language": "en"}, "autoplay_next_episode": true, "seek_seconds": 10}),
                json!({"version": 1, "seek_seconds": 5}),
                json!({"version": 1, "seek_seconds": 15}),
                json!({"version": 1, "seek_seconds": 30}),
                json!({"version": 1, "quality": "720p", "hide_controls_seconds": 0, "skip_buttons": false, "remember_volume": true}),
                json!({"version": 1, "quality": "original", "hide_controls_seconds": 5}),
                json!({"version": 1, "quality": "auto"}),
                json!({"version": 1, "audio": {"language": "original"}, "subtitles": {"mode": "off", "language": "none"}}),
                json!({"version": 1, "subtitles": {"mode": "always", "language": "pt-BR"}}),
            ],
            bad: vec![
                json!({"version": 1, "audio": {"language": ""}}),
                json!({"version": 1, "audio": {"language": "english"}}),
                json!({"version": 1, "audio": {"language": "x".repeat(33)}}),
                json!({"version": 1, "audio": {"language": 5}}),
                json!({"version": 1, "audio": {"volume": 0.5}}),
                json!({"version": 1, "audio": "ja"}),
                json!({"version": 1, "subtitles": {"mode": "forced"}}),
                json!({"version": 1, "subtitles": {"language": "e n"}}),
                json!({"version": 1, "autoplay_next_episode": "true"}),
                json!({"version": 1, "seek_seconds": 7}),
                json!({"version": 1, "seek_seconds": 0}),
                json!({"version": 1, "seek_seconds": "10"}),
                json!({"version": 1, "seek_seconds": 10.5}),
                json!({"version": 1, "quality": "4k"}),
                json!({"version": 1, "quality": 720}),
                json!({"version": 1, "hide_controls_seconds": 4}),
                json!({"version": 1, "hide_controls_seconds": "never"}),
                json!({"version": 1, "skip_buttons": "yes"}),
                json!({"version": 1, "remember_volume": 1}),
                json!({"version": 1, "some_client_field": [1, 2]}),
            ],
        },
        Case {
            key: "audio-language",
            good: vec![
                json!({"version": 1, "language": "fr"}),
                json!({"version": 1, "language": "original"}),
                json!({"version": 1}),
            ],
            bad: vec![
                json!({"version": 1, "language": ""}),
                json!({"version": 1, "language": "French"}),
                json!({"version": 1, "lang": "fr"}),
            ],
        },
        Case {
            key: "subtitle-language",
            good: vec![
                json!({"version": 1, "language": "en"}),
                json!({"version": 1, "language": "none"}),
            ],
            bad: vec![
                json!({"version": 1, "language": 7}),
                json!({"version": 1, "language": "e"}),
                json!({"version": 1, "language": "en", "mode": "off"}),
            ],
        },
        Case {
            key: "item-subtitle-episode_1-a",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "pick": {"off": true}}),
                json!({"version": 1, "pick": {"track": 3}, "fileId": "file-1", "audioLanguage": "ja"}),
                json!({"version": 1, "pick": {"burn": 2}, "fileId": "file_2"}),
                json!({"version": 1, "audioLanguage": "en", "audioTrack": 2, "audioFileId": "file-1"}),
            ],
            bad: vec![
                json!({"version": 1, "pick": {}}),
                json!({"version": 1, "pick": {"off": false}}),
                json!({"version": 1, "pick": {"track": 0}}),
                json!({"version": 1, "pick": {"track": 1.5}}),
                json!({"version": 1, "pick": {"track": 1, "burn": 2}}),
                json!({"version": 1, "pick": {"mute": true}}),
                json!({"version": 1, "pick": 3}),
                json!({"version": 1, "fileId": ""}),
                json!({"version": 1, "fileId": "a b"}),
                json!({"version": 1, "audioLanguage": "japanese"}),
                json!({"version": 1, "note": "x"}),
                json!({"version": 1, "audioTrack": 2}),
                json!({"version": 1, "audioFileId": "file-1"}),
                json!({"version": 1, "audioTrack": 0, "audioFileId": "file-1"}),
                json!({"version": 1, "audioTrack": 1.5, "audioFileId": "file-1"}),
                json!({"version": 1, "audioTrack": 2, "audioFileId": "a b"}),
            ],
        },
        Case {
            key: "series-playback-s1",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "audioLanguage": "ja", "subtitleLanguage": "en"}),
            ],
            bad: vec![
                json!({"version": 1, "audioLanguage": ""}),
                json!({"version": 1, "subtitleLanguage": "English"}),
                json!({"version": 1, "audioLanguage": 3}),
                json!({"version": 1, "language": "ja"}),
            ],
        },
        Case {
            key: "browse",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "pinnedLibraries": [], "searchView": "cards"}),
                json!({"version": 1, "pinnedLibraries": ["lib_1", "5f2c-9"], "searchView": "list"}),
            ],
            bad: vec![
                json!({"version": 1, "searchView": "grid"}),
                json!({"version": 1, "searchView": ["list"]}),
                json!({"version": 1, "pinnedLibraries": "lib_1"}),
                json!({"version": 1, "pinnedLibraries": [7]}),
                json!({"version": 1, "pinnedLibraries": [""]}),
                json!({"version": 1, "pinnedLibraries": ["a b"]}),
                json!({"version": 1, "pinnedLibraries": ["x".repeat(129)]}),
                json!({"version": 1, "pinnedLibraries": many_pins}),
                json!({"version": 1, "pane": 300}),
            ],
        },
        Case {
            key: "swipe-actions",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "leftShort": "watched", "leftLong": "search", "rightShort": "play", "rightLong": "restart"}),
                json!({"version": 1, "leftShort": "none"}),
            ],
            bad: vec![
                json!({"version": 1, "leftShort": "delete"}),
                json!({"version": 1, "rightLong": 1}),
                json!({"version": 1, "left-short": "play"}),
                json!({"version": 1, "middle": "play"}),
            ],
        },
        Case {
            key: "recent-searches",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "items": []}),
                json!({"version": 1, "items": ["dune", "the \"matrix\"", "日本語"]}),
                json!({"version": 1, "items": [ "q".repeat(200)]}),
            ],
            bad: vec![
                json!({"version": 1, "items": "dune"}),
                json!({"version": 1, "items": [1]}),
                json!({"version": 1, "items": [""]}),
                json!({"version": 1, "items": ["   "]}),
                json!({"version": 1, "items": [long_query]}),
                json!({"version": 1, "items": many_queries}),
                json!({"version": 1, "queries": ["dune"]}),
            ],
        },
        Case {
            key: "badges",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "enabled": false, "show": [], "corner": "top-left", "look": "light"}),
                json!({"version": 1, "ratingIn": {}}),
                json!({"version": 1, "ratingIn": {"discover": false, "home": true}}),
                json!({"version": 1, "show": [
                    "new", "unwatched", "status", "content_rating", "rating", "multi_audio", "audio",
                    "hdr", "resolution"
                ]}),
            ],
            bad: vec![
                json!({"version": 1, "enabled": "yes"}),
                json!({"version": 1, "show": "new"}),
                json!({"version": 1, "show": ["year"]}),
                json!({"version": 1, "show": ["new", "hdr", "new"]}),
                json!({"version": 1, "show": [1]}),
                json!({"version": 1, "show": [
                    "new", "unwatched", "status", "content_rating", "rating", "multi_audio", "audio",
                    "hdr", "resolution", "new"
                ]}),
                json!({"version": 1, "corner": "bottom-right"}),
                json!({"version": 1, "look": "glass"}),
                json!({"version": 1, "size": "large"}),
                json!({"version": 1, "ratingIn": {"discover": "yes"}}),
                json!({"version": 1, "ratingIn": {"library": true}}),
                json!({"version": 1, "ratingIn": true}),
                json!({"version": 2, "look": "dark"}),
            ],
        },
        Case {
            key: "discover",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "pinned": []}),
                json!({"version": 1, "view": "shelves"}),
                json!({"version": 1, "pinned": [
                    {"type": "movies", "era": "before-1980"},
                    {"type": "shows", "language": "fr", "era": "2010s", "genre": "noir"},
                    {"type": "movies", "genre": "horror", "studio": "a24"},
                    {"type": "shows", "genre": "anime", "era": "fall-2026"},
                    {"type": "shows", "genre": "anime", "era": "2019"},
                    {"type": "shows", "genre": "anime", "era": "2019-03-01..2020-02-29"},
                    {"type": "shows", "genre": "anime", "era": "2020s"},
                    {"type": "shows", "genre": "anime", "era": "latest", "rating": 7},
                ]}),
            ],
            bad: vec![
                json!({"version": 1, "pinned": "movies"}),
                json!({"version": 1, "view": "table"}),
                json!({"version": 1, "view": "wall"}),
                json!({"version": 1, "pinned": ["movies"]}),
                json!({"version": 1, "pinned": [{"language": "fr"}]}),
                json!({"version": 1, "pinned": [{"type": "anime"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "genre": "Noir"}]}),
                json!({"version": 1, "pinned": [{"type": "movies", "era": "1800s"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "fall"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "1970s"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "2020-03-01..2019-03-01"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "2019-02-30..2019-03-01"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "2015s"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "rating": "8"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "rating": 7.5}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "rating": 11}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "autumn-2026"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "era": "fall-1826"}]}),
                json!({"version": 1, "pinned": [{"type": "movies", "language": "French"}]}),
                json!({"version": 1, "pinned": [{"type": "movies", "genre": " "}]}),
                json!({"version": 1, "pinned": [{"type": "movies", "genre": "horror", "studio": "A24"}]}),
                json!({"version": 1, "pinned": [{"type": "shows", "genre": "anime"}, {"type": "shows", "genre": "anime"}]}),
                json!({"version": 1, "pins": []}),
            ],
        },
        Case {
            key: "calendar",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "enabled": false, "view": "month", "weekStart": "auto", "specials": true}),
                json!({"version": 1, "view": "week", "weekStart": "sunday"}),
                json!({"version": 1, "view": "list", "weekStart": "monday"}),
            ],
            bad: vec![
                json!({"version": 1, "enabled": "yes"}),
                json!({"version": 1, "view": "day"}),
                json!({"version": 1, "weekStart": "saturday"}),
                json!({"version": 1, "weekStart": 0}),
                json!({"version": 1, "specials": 1}),
                json!({"version": 1, "week_start": "monday"}),
                json!({"version": 2, "view": "month"}),
            ],
        },
        Case {
            key: "home",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "heroBanner": false}),
                // moss does not check that the rows exist.
                json!({"version": 1, "customOrder": ["library:gone_1", "row:continue", "collection:5f-2"]}),
                json!({"version": 1, "customOrder": []}),
                json!({"version": 1, "shownRows": {}}),
                json!({"version": 1, "shownRows": {"row:continue": false, "library:gone_1": true}}),
                // The most rows there can be, in both places, fit the size limit of the key.
                json!({
                    "version": 1, "heroBanner": false,
                    "customOrder": home_rows[..shapes::MAX_HOME_ROWS].to_vec(),
                    "shownRows": shown_rows(&home_rows[..shapes::MAX_HOME_ROWS]),
                }),
            ],
            bad: vec![
                json!({"version": 1, "heroBanner": "off"}),
                json!({"version": 1, "shownRows": ["row:continue"]}),
                json!({"version": 1, "shownRows": null}),
                json!({"version": 1, "shownRows": {"row:continue": "off"}}),
                json!({"version": 1, "shownRows": {"row:continue": null}}),
                json!({"version": 1, "shownRows": {"Films": true}}),
                json!({"version": 1, "shownRows": {"shelf:l1": true}}),
                json!({"version": 1, "shownRows": {format!("library:{}", "x".repeat(129)): true}}),
                json!({"version": 1, "shownRows": shown_rows(&home_rows)}),
                // The two fields that shownRows replaced.
                json!({"version": 1, "continueWatching": false}),
                json!({"version": 1, "rowOrder": "custom"}),
                json!({"version": 1, "customOrder": "row:continue"}),
                json!({"version": 1, "customOrder": [7]}),
                json!({"version": 1, "customOrder": ["Films"]}),
                json!({"version": 1, "customOrder": ["library:"]}),
                json!({"version": 1, "customOrder": ["shelf:l1"]}),
                json!({"version": 1, "customOrder": ["library:my films"]}),
                json!({"version": 1, "customOrder": ["library:a:b"]}),
                json!({"version": 1, "customOrder": [format!("library:{}", "x".repeat(129))]}),
                json!({"version": 1, "customOrder": ["library:l1", "library:l1"]}),
                json!({"version": 1, "customOrder": home_rows}),
                json!({"version": 1, "rowLength": "short"}),
                json!({"heroBanner": true}),
            ],
        },
        Case {
            key: "admin-portal",
            good: vec![
                json!({"version": 1}),
                json!({"version": 1, "refreshSeconds": 0, "showAdvancedSettings": true}),
                json!({"version": 1, "refreshSeconds": 60}),
                json!({"version": 1, "dashboard": []}),
                // moss does not know the widgets: a newer portal can name one this build has never heard of
                json!({"version": 1, "refreshSeconds": 5, "dashboard": [
                    {"id": "playback", "size": "large", "option": "24h"},
                    {"id": "from-the-future", "size": "poster"},
                ]}),
                json!({"version": 1, "dashboard": many_widgets[..60].to_vec()}),
            ],
            bad: vec![
                json!({"version": 1, "refreshSeconds": 7}),
                json!({"version": 1, "refreshSeconds": "5"}),
                json!({"version": 1, "refreshSeconds": 5.5}),
                json!({"version": 1, "showAdvancedSettings": "1"}),
                json!({"version": 1, "tableWidths": {}}),
                json!({"version": 1, "dashboard": {}}),
                json!({"version": 1, "dashboard": ["playback"]}),
                json!({"version": 1, "dashboard": [{"id": "playback"}]}),
                json!({"version": 1, "dashboard": [{"size": "large"}]}),
                json!({"version": 1, "dashboard": [{"id": "", "size": "large"}]}),
                json!({"version": 1, "dashboard": [{"id": "play back", "size": "large"}]}),
                json!({"version": 1, "dashboard": [{"id": "playback", "size": 2}]}),
                json!({"version": 1, "dashboard": [{"id": "playback", "size": "large", "option": null}]}),
                json!({"version": 1, "dashboard": [{"id": "playback", "size": "large", "x": 1}]}),
                json!({"version": 1, "dashboard": many_widgets}),
            ],
        },
    ]
}

#[tokio::test]
async fn every_key_accepts_its_shape_and_refuses_the_rest() {
    let db = dbtest::open_test_db().await;
    let handler = Handler::new(Store::new(db.db().clone(), None));
    let u1 = user("u1");
    for case in cases() {
        for value in &case.good {
            assert_eq!(
                put(&handler, &u1, case.key, value).await,
                (200, String::new()),
                "{} should accept {value}",
                case.key
            );
        }
        for value in &case.bad {
            let before = handler
                .store()
                .get("u1", case.key)
                .await
                .map(|e| e.value)
                .ok();
            assert_eq!(
                put(&handler, &u1, case.key, value).await,
                (400, "invalid_preference".to_string()),
                "{} should refuse {value}",
                case.key
            );
            // A refused document leaves what was stored as it was.
            assert_eq!(
                handler
                    .store()
                    .get("u1", case.key)
                    .await
                    .map(|e| e.value)
                    .ok(),
                before,
                "{} kept",
                case.key
            );
        }
    }
}
