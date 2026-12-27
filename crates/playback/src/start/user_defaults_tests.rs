//! The user-defaults tests, ported from
//! `internal/playback/start/user_defaults_test.go`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::tests::{handler, FakeEngine, FakeItems, Harness, TEST_TOKEN, VALID_BODY};
use super::*;
use crate::selection::{Defaults, DefaultsHolder};

/// Serves stored documents by key for the one test user.
struct FakePrefs(Mutex<BTreeMap<String, String>>);

#[async_trait]
impl UserPreferences for FakePrefs {
    async fn get(&self, _user_id: &str, key: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .0
            .lock()
            .expect("prefs")
            .get(key)
            .map(|value| value.as_bytes().to_vec()))
    }
}

fn prefs(pairs: &[(&str, &str)]) -> Arc<FakePrefs> {
    let mut map = BTreeMap::new();
    for (key, value) in pairs {
        map.insert((*key).to_string(), (*value).to_string());
    }
    Arc::new(FakePrefs(Mutex::new(map)))
}

/// A matroska file with English audio (track 1, not default), Japanese audio
/// (track 2, the default), and English and Japanese ASS subtitles (tracks 1 and
/// 2).
fn two_language_media_info() -> String {
    serde_json::json!({
        "id": "f1",
        "container": "matroska",
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec": "avc1.640028", "codec_name": "h264",
             "video": {"width": 1920, "height": 1080}},
            {"index": 1, "number": 1, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
             "language": "eng", "audio": {"channels": 2}},
            {"index": 2, "number": 2, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
             "language": "jpn", "default": true, "audio": {"channels": 2}},
            {"index": 3, "number": 1, "type": "subtitle", "codec_name": "ass",
             "subtitle_format": "ass", "language": "eng"},
            {"index": 4, "number": 2, "type": "subtitle", "codec_name": "ass",
             "subtitle_format": "ass", "language": "jpn"}
        ]
    })
    .to_string()
}

fn two_language_file() -> moss_catalog::VideoFile {
    let mut file = crate::start::tests::probed_file("f1", "", "a.mkv");
    file.media_info = two_language_media_info();
    file
}

/// What a playback start answer says about the track choice.
#[derive(Debug, Default, serde::Deserialize)]
struct ChosenTracks {
    #[serde(default)]
    tracks: ChosenSelection,
}

#[derive(Debug, Default, serde::Deserialize)]
struct ChosenSelection {
    #[serde(default)]
    audio: i64,
    #[serde(default)]
    subtitle: i64,
}

const NO_PREFS: &str = "{}";
const PLAYBACK_KEY: &str = "playback";

fn eng_defaults() -> Defaults {
    Defaults {
        audio_language: "eng".to_string(),
        ..Defaults::default()
    }
}

fn start_handler(
    items: FakeItems,
    user_prefs: Arc<dyn UserPreferences>,
    defaults: Defaults,
) -> Arc<Handler> {
    Arc::new(
        handler(items, FakeEngine::default())
            .with_user_preferences(user_prefs)
            .with_defaults(Arc::new(DefaultsHolder::new(defaults))),
    )
}

async fn play_with(harness: &Harness, request: &str) -> ChosenTracks {
    let body = format!(
        r#"{{"profile": {{"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"]}}, "preferences": {request}}}"#
    );
    let (status, _, raw) = harness.post("m1", &body).await;
    assert_eq!(
        status,
        200,
        "status = {status}, body = {}",
        String::from_utf8_lossy(&raw)
    );
    serde_json::from_slice(&raw)
        .unwrap_or_else(|e| panic!("decode {}: {e}", String::from_utf8_lossy(&raw)))
}

#[tokio::test]
async fn series_language_defaults_and_request_precedence() {
    let items = FakeItems {
        episodes: BTreeMap::from([("m1".to_string(), vec![two_language_file()])]),
        series: BTreeMap::from([("m1".to_string(), "s1".to_string())]),
        ..FakeItems::default()
    };
    let prefs = prefs(&[
        (
            PLAYBACK_KEY,
            r#"{"version":1,"audio":{"language":"en"},"subtitles":{"mode":"off"}}"#,
        ),
        (
            "series-playback-s1",
            r#"{"version":1,"audioLanguage":"ja","subtitleLanguage":"en"}"#,
        ),
    ]);
    let handler = start_handler(items, prefs.clone(), eng_defaults());
    let harness = Harness::new(handler);

    let got = play_with(&harness, NO_PREFS).await;
    assert_eq!(
        (got.tracks.audio, got.tracks.subtitle),
        (2, 1),
        "series defaults"
    );
    let got = play_with(
        &harness,
        r#"{"audio_languages":["en"],"subtitle_mode":"off"}"#,
    )
    .await;
    assert_eq!(
        (got.tracks.audio, got.tracks.subtitle),
        (1, 0),
        "explicit choices"
    );
    prefs.0.lock().expect("prefs").remove("series-playback-s1");
    let got = play_with(&harness, NO_PREFS).await;
    assert_eq!(
        (got.tracks.audio, got.tracks.subtitle),
        (1, 0),
        "account defaults"
    );
    let _ = TEST_TOKEN;
    let _ = VALID_BODY;
}

// --- one statement for the three stored documents (profile P7) ----------

/// The start's choices are unchanged by the merged read: each key present, each
/// key absent, and the whole set.
#[tokio::test]
async fn merged_read_keeps_the_same_choices() {
    use moss_accounts::preferences::{self, keys};
    use moss_platform::db::dbtest;

    let db = dbtest::open_test_db().await;
    let store = Arc::new(preferences::Store::new(db.db().clone(), None));
    let info: moss_vodengine::MediaInfo =
        serde_json::from_str(&two_language_media_info()).expect("media info");

    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str, &'a str);
    let cases: [Case; 4] = [
        ("nothing stored", &[], "eng", ""),
        (
            "only the playback document",
            &[(
                keys::PLAYBACK,
                r#"{"version":1,"audio":{"language":"jpn"}}"#,
            )],
            "jpn",
            "",
        ),
        (
            "only the legacy audio key",
            &[(keys::AUDIO_LANGUAGE, r#"{"version":1,"language":"jpn"}"#)],
            "jpn",
            "",
        ),
        (
            "all three",
            &[
                (
                    keys::PLAYBACK,
                    r#"{"version":1,"audio":{"language":"jpn"}}"#,
                ),
                (keys::AUDIO_LANGUAGE, r#"{"version":1,"language":"eng"}"#),
                (keys::SUBTITLE_LANGUAGE, r#"{"version":1,"language":"jpn"}"#),
            ],
            "jpn",
            "jpn",
        ),
    ];
    for (name, documents, want_audio, want_subtitle) in cases {
        let user = format!("u-{}", want_audio);
        for (key, document) in documents {
            store.put(&user, key, document).await.expect("store");
        }
        let handler = start_handler(
            FakeItems::default(),
            Arc::new(StoredPreferences::new(Arc::clone(&store))),
            eng_defaults(),
        );
        let choices = handler.user_choices(&mut super::Held::None, &user).await;
        let got = choices.overlay(eng_defaults(), &info);
        assert_eq!(got.audio_language, want_audio, "{name}: audio");
        assert_eq!(got.subtitle_language, want_subtitle, "{name}: subtitles");
    }
}

/// Sound 1 is English, 2 is Japanese and marked as the default. Every source of
/// the choice, in its order.
#[tokio::test]
async fn a_title_starts_in_its_original_language_unless_one_is_chosen() {
    const EN: &str = r#"{"version":1,"audio":{"language":"en"}}"#;
    const JA: &str = r#"{"version":1,"audio":{"language":"ja"}}"#;
    const ORIGINAL: &str = r#"{"version":1,"audio":{"language":"original"},"subtitles":{"mode":"always","language":"original"}}"#;
    let server_ja = Defaults {
        audio_language: "ja".to_string(),
        ..Defaults::default()
    };
    // (name, original language, the account's document, server, request, sound, subtitle)
    let cases = [
        ("no choice", "en", "", Defaults::default(), NO_PREFS, 1, 0),
        (
            "not in the file",
            "ko",
            "",
            Defaults::default(),
            NO_PREFS,
            2,
            0,
        ),
        ("not known", "", "", Defaults::default(), NO_PREFS, 2, 0),
        ("the account", "en", JA, Defaults::default(), NO_PREFS, 2, 0),
        ("the server", "en", "", server_ja.clone(), NO_PREFS, 2, 0),
        (
            "the request",
            "ja",
            JA,
            server_ja.clone(),
            r#"{"audio_languages":["en"]}"#,
            1,
            0,
        ),
        (
            "Original over the server",
            "en",
            ORIGINAL,
            server_ja,
            NO_PREFS,
            1,
            1,
        ),
        (
            "Original, not known",
            "",
            ORIGINAL,
            eng_defaults(),
            NO_PREFS,
            2,
            2,
        ),
        (
            "an account's language",
            "ja",
            EN,
            Defaults::default(),
            NO_PREFS,
            1,
            0,
        ),
    ];
    for (name, original, document, server, request, sound, subtitle) in cases {
        let items = FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![two_language_file()])]),
            original_language: original.to_string(),
            ..FakeItems::default()
        };
        let stored: &[(&str, &str)] = match document {
            "" => &[],
            document => &[(PLAYBACK_KEY, document)],
        };
        let harness = Harness::new(start_handler(items, prefs(stored), server));
        let got = play_with(&harness, request).await;
        assert_eq!(
            (got.tracks.audio, got.tracks.subtitle),
            (sound, subtitle),
            "{name}"
        );
    }
}
