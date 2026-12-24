//! [`Service::start`] called directly, without HTTP.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;

use super::tests::{
    handler, probed_file, FakeEngine, FakeItems, FakeSessions, TEST_TOKEN, TEST_USER_ID,
};
use super::*;

fn user() -> identity::User {
    identity::User {
        id: TEST_USER_ID.to_string(),
        ..identity::User::default()
    }
}

/// A profile that plays HLS in fMP4 with H.264 and AAC, and MP4 files directly
/// when `direct` is set.
fn profile(direct: bool) -> ClientProfile {
    let mut profile = serde_json::json!({
        "protocols": ["hls"],
        "packagers": ["fmp4"],
        "video_codecs": ["h264"],
        "audio_codecs": ["aac"],
    });
    if direct {
        profile["direct_containers"] = serde_json::json!(["mp4"]);
    }
    serde_json::from_value(profile).expect("profile")
}

fn request(profile: ClientProfile) -> StartRequest {
    StartRequest {
        profile,
        ..StartRequest::default()
    }
}

/// One movie `m1` with one probed H.264 and AAC MP4 file `f1`.
fn one_movie() -> FakeItems {
    FakeItems {
        files: BTreeMap::from([(
            "m1".to_string(),
            vec![probed_file("f1", "", "Films/A (2020).mp4")],
        )]),
        ..FakeItems::default()
    }
}

/// Lets every user see only the libraries listed for them.
struct Grants(BTreeMap<String, Vec<String>>);

#[async_trait]
impl identity::Access for Grants {
    async fn libraries(&self, user_id: &str) -> Result<Vec<String>, identity::Error> {
        Ok(self.0.get(user_id).cloned().unwrap_or_default())
    }
}

/// Puts every item in the library `lib-films`.
struct AllInFilms;

#[async_trait]
impl OwnerLibraries for AllInFilms {
    async fn owner_library_id(&self, _: &str, _: &str) -> moss_catalog::Result<String> {
        Ok("lib-films".to_string())
    }
}

#[tokio::test]
async fn a_direct_play_answers_the_file_and_opens_a_direct_session() {
    let sessions = Arc::new(FakeSessions::default());
    let service = handler(one_movie(), FakeEngine::default()).with_sessions(sessions.clone());

    let got = service
        .start(Some(&user()), "m1", request(profile(true)))
        .await
        .expect("start");

    assert_eq!(got.mode, "direct");
    assert_eq!(got.protocol, "file");
    assert_eq!(got.packager, "");
    assert_eq!(got.container, "mp4");
    assert_eq!(got.url, format!("/video/{TEST_TOKEN}/file/f1/stream.mp4"));
    assert_eq!(got.session_id, "sess-1");
    let opened = sessions.opened.lock().expect("opened");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].mode, "direct");
    assert_eq!(opened[0].user_id, TEST_USER_ID);
}

#[tokio::test]
async fn a_remux_answers_the_manifest() {
    let service = handler(one_movie(), FakeEngine::default());

    let got = service
        .start(Some(&user()), "m1", request(profile(false)))
        .await
        .expect("start");

    assert_eq!(got.mode, "remux");
    assert_eq!(got.protocol, "hls");
    assert_eq!(got.packager, "fmp4");
    assert_eq!(got.container, "");
    assert_eq!(got.url, format!("/video/{TEST_TOKEN}/hls/f1/master.m3u8"));
    assert_eq!(got.processing.video, "remux");
}

#[tokio::test]
async fn a_profile_nothing_fits_is_refused() {
    let service = handler(one_movie(), FakeEngine::default());
    let mut hevc_only = profile(false);
    hevc_only.video_codecs = vec!["hevc".to_string()];

    let got = service
        .start(Some(&user()), "m1", request(hevc_only))
        .await
        .expect_err("refused");

    assert!(matches!(got, StartError::CannotPlay(_)), "{got:?}");
}

#[tokio::test]
async fn an_invalid_request_is_refused_before_the_item_is_read() {
    let service = handler(FakeItems::default(), FakeEngine::default());
    let mut long_name = request(profile(false));
    long_name.client_name = "x".repeat(MAX_CLIENT_NAME + 1);

    let got = service
        .start(Some(&user()), "nope", long_name)
        .await
        .expect_err("refused");

    assert!(
        matches!(got, StartError::Invalid(InvalidRequest::ClientName)),
        "{got:?}"
    );
}

#[tokio::test]
async fn an_unknown_item_is_not_found() {
    let sessions = Arc::new(FakeSessions::default());
    let service = handler(one_movie(), FakeEngine::default()).with_sessions(sessions.clone());

    let got = service
        .start(Some(&user()), "nope", request(profile(false)))
        .await
        .expect_err("refused");

    assert!(
        matches!(&got, StartError::ItemNotFound(id) if id == "nope"),
        "{got:?}"
    );
    assert!(sessions.opened.lock().expect("opened").is_empty());
}

#[tokio::test]
async fn an_item_in_a_library_the_user_may_not_see_is_not_found() {
    let sessions = Arc::new(FakeSessions::default());
    let grants = Grants(BTreeMap::from([
        ("viewer".to_string(), vec!["lib-films".to_string()]),
        ("other".to_string(), vec!["lib-shows".to_string()]),
    ]));
    let service = handler(one_movie(), FakeEngine::default())
        .with_sessions(sessions.clone())
        .with_access(Arc::new(grants), Arc::new(AllInFilms));
    let as_user = |id: &str| identity::User {
        id: id.to_string(),
        ..identity::User::default()
    };

    let got = service
        .start(Some(&as_user("other")), "m1", request(profile(false)))
        .await
        .expect_err("refused");
    assert!(
        matches!(&got, StartError::ItemNotFound(id) if id == "m1"),
        "{got:?}"
    );
    assert!(sessions.opened.lock().expect("opened").is_empty());

    let got = service
        .start(Some(&as_user("viewer")), "m1", request(profile(false)))
        .await
        .expect("a user who sees the library plays it");
    assert_eq!(got.file_id, "f1");
}

#[test]
fn every_refusal_is_in_the_list_of_codes() {
    let file = || "f1".to_string();
    let refused = [
        StartError::CannotPlay(Box::default()),
        StartError::NoPlayableFile("movie"),
        StartError::FileNotInItem(file()),
        StartError::NotProbed(None),
        StartError::ProbeFailed(file()),
        StartError::SourceUnavailable {
            file_id: file(),
            why: moss_vodengine::storage::stream::Unavailable::EngineStopped,
        },
        StartError::InvalidStreamLayout,
        StartError::TranscodeBusy(Duration(0)),
    ];
    let codes = refused.map(|e| e.refusal_code().expect("a refusal").as_str());
    assert_eq!(codes, REFUSAL_CODES.map(|c| c.as_str()));
}
