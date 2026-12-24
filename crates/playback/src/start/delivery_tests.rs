//! What a start records about the delivery, the client and the refusals.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::tests::{
    audio_only_engine, decode_error, eac3_file, engine_with_transcode, handler, mode_aware,
    probed_file, rich_media_info, server, FakeItems, FakeSessions, Harness,
};
use super::*;

/// Keeps each refusal the handler records.
#[derive(Default)]
struct FakeRefusals {
    seen: Mutex<Vec<crate::history::refusals::Refusal>>,
}

#[async_trait]
impl Refusals for FakeRefusals {
    async fn refused(&self, refusal: crate::history::refusals::Refusal) {
        self.seen.lock().expect("seen").push(refusal);
    }
}

#[tokio::test]
async fn a_transcode_session_records_its_delivery() {
    let sessions = Arc::new(FakeSessions::default());
    let mut file = probed_file("f2", "", "a.mp4");
    file.media_info = rich_media_info();
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([("m1".to_string(), vec![file])]),
            ..FakeItems::default()
        },
        engine_with_transcode(mode_aware()),
    )
    .with_sessions(sessions.clone());
    let harness = Harness::new(Arc::new(handler));
    let body = r#"{
        "profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"]},
        "quality": "720p", "client_name": "Kitchen", "client_version": " 2.3.1 "
    }"#;
    let (status, _, raw) = harness.post("m1", body).await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    let opened = sessions.opened.lock().expect("opened");
    let got = &opened[0];
    assert_eq!(got.client_version, "2.3.1");
    let delivery = &got.delivery;
    assert_eq!(delivery.play_method, "transcode");
    assert_eq!(delivery.encoder_kind, "software");
    assert_eq!(delivery.encoder, "libx264");
    assert_eq!(delivery.video_codec, "h264");
    assert_eq!((delivery.width, delivery.height), (1280, 720));
    assert!(!delivery.tone_mapped);
    assert_eq!(delivery.subtitle_delivery, "none");
    assert_eq!(delivery.audio_action, "convert");
    assert_eq!(delivery.audio_channels, 2);
}

#[tokio::test]
async fn an_audio_only_conversion_is_a_direct_stream() {
    let sessions = Arc::new(FakeSessions::default());
    let harness = Harness::new(Arc::new(
        handler(
            FakeItems {
                files: BTreeMap::from([("m1".to_string(), vec![eac3_file()])]),
                ..FakeItems::default()
            },
            audio_only_engine(true, None),
        )
        .with_sessions(sessions.clone()),
    ));
    let (status, _, raw) = harness
        .post(
            "m1",
            r#"{"profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["hevc"], "audio_codecs": ["aac"]}}"#,
        )
        .await;
    assert_eq!(status, 200, "body = {}", String::from_utf8_lossy(&raw));
    let opened = sessions.opened.lock().expect("opened");
    let delivery = &opened[0].delivery;
    assert_eq!(delivery.play_method, "direct_stream");
    assert_eq!(delivery.encoder, "");
    assert_eq!(delivery.video_codec, "hevc");
    assert_eq!(delivery.audio_action, "convert");
    assert_eq!(delivery.audio_channels, 6);
}

#[test]
fn the_play_method_follows_the_session_mode() {
    let info = |container: &str| MediaInfo {
        container: container.to_string(),
        tracks: vec![moss_vodengine::Track {
            number: 1,
            track_type: "video".to_string(),
            codec_name: "h264".to_string(),
            ..moss_vodengine::Track::default()
        }],
        ..MediaInfo::default()
    };
    let selection = |packager: &str| selection::Selection {
        target: Target::new(moss_vodengine::PROTOCOL_HLS, packager),
        video: 1,
        ..selection::Selection::default()
    };
    let method = |container: &str, packager: &str| {
        delivery::delivery(&info(container), &selection(packager), "", false).play_method
    };
    // Only direct play sends the file as it is; a remux is a direct stream
    // even when the packager writes the source's own container.
    let mut direct = selection(moss_vodengine::PACKAGER_FMP4);
    direct.mode = selection::MODE_DIRECT.to_string();
    assert_eq!(
        delivery::delivery(&info("mp4"), &direct, "", false).play_method,
        "direct_play"
    );
    assert_eq!(
        method("mp4", moss_vodengine::PACKAGER_FMP4),
        "direct_stream"
    );
    assert_eq!(
        method("webm", moss_vodengine::PACKAGER_WEBM),
        "direct_stream"
    );
    assert_eq!(
        method("matroska", moss_vodengine::PACKAGER_FMP4),
        "direct_stream"
    );
    assert_eq!(
        method("mp4", moss_vodengine::PACKAGER_MPEGTS),
        "direct_stream"
    );
    // A hardware backend names its encoder.
    let mut transcoding = selection(moss_vodengine::PACKAGER_FMP4);
    transcoding.target.transcode = Some(moss_vodengine::TranscodeSpec {
        video_codec: "h264".to_string(),
        ..moss_vodengine::TranscodeSpec::default()
    });
    let hardware = delivery::delivery(&info("mp4"), &transcoding, "videotoolbox", false);
    assert_eq!(
        (hardware.encoder_kind.as_str(), hardware.encoder.as_str()),
        ("hardware", "h264_videotoolbox")
    );
    // An output that keeps HDR is HEVC to the viewer, and not tone-mapped.
    let mut hdr = info("mp4");
    hdr.tracks[0].video = Some(moss_vodengine::VideoInfo {
        hdr: "hdr10".to_string(),
        ..moss_vodengine::VideoInfo::default()
    });
    for (codec, encoder, shown, tone_mapped) in [
        ("h264", "h264_videotoolbox", "h264", true),
        ("hevc10", "hevc_videotoolbox", "hevc", false),
    ] {
        let spec = transcoding.target.transcode.as_mut().expect("transcode");
        spec.video_codec = codec.to_string();
        let got = delivery::delivery(&hdr, &transcoding, "videotoolbox", false);
        assert_eq!(
            (
                got.encoder.as_str(),
                got.video_codec.as_str(),
                got.tone_mapped
            ),
            (encoder, shown, tone_mapped)
        );
    }
}

#[tokio::test]
async fn a_refused_start_is_recorded_and_a_bad_request_is_not() {
    let refusals = Arc::new(FakeRefusals::default());
    let harness = Harness::new(Arc::new(
        handler(
            FakeItems {
                files: BTreeMap::from([("m1".to_string(), vec![eac3_file()])]),
                ..FakeItems::default()
            },
            audio_only_engine(true, None),
        )
        .with_refusals(refusals.clone()),
    ));
    let (status, _, _) = harness
        .post(
            "m1",
            r#"{"client_name": "Den TV", "profile": {"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac", "eac3"]}}"#,
        )
        .await;
    assert_eq!(status, 422);
    // A malformed profile and an unknown item are not refusals.
    let (status, _, _) = harness
        .post("m1", r#"{"profile": {"protocols": []}}"#)
        .await;
    assert_eq!(status, 400);
    let (status, _, _) = harness
        .post("nope", r#"{"profile": {"protocols": ["hls"]}}"#)
        .await;
    assert_eq!(status, 404);
    let seen = refusals.seen.lock().expect("seen");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].title_id, "m1");
    assert_eq!(seen[0].reason, "cannot_play");
    assert_eq!(seen[0].client_name, "Den TV");
}

#[tokio::test]
async fn a_client_version_that_is_too_long_is_refused() {
    let harness = server(FakeItems::default(), engine_with_transcode(mode_aware()));
    let body = format!(
        r#"{{"profile": {{"protocols": ["hls"]}}, "client_version": "{}"}}"#,
        "v".repeat(MAX_CLIENT_VERSION + 1)
    );
    let (status, _, raw) = harness.post("m1", &body).await;
    assert_eq!(status, 400);
    assert_eq!(
        decode_error(&raw)["error"]["code"],
        "invalid_client_version"
    );
}

/// Opens each session in a registry, as the server does.
struct InRegistry(Arc<crate::sessions::Registry>);

#[async_trait]
impl Sessions for InRegistry {
    async fn open(&self, opened: OpenedSession, now: Timestamp) -> Result<String, String> {
        if opened.client_name == "broken" {
            return Err("no session".to_string());
        }
        let mut session = crate::sessions::Session::default();
        session.user.id = opened.user_id;
        session.play_method = opened.delivery.play_method;
        session.expires_at = opened.expires_at;
        Ok(self.0.start(session, now))
    }
}

/// The films `m1` (file `f1`) and `m2` (`f2`) on a server that converts one video at
/// a time, and its sessions.
fn one_at_a_time() -> (Harness, Arc<crate::sessions::Registry>) {
    let film = |id: &str, file: &str| (id.to_string(), vec![probed_file(file, "", "a.mp4")]);
    let registry = Arc::new(crate::sessions::Registry::new(
        Duration(30 * 1_000_000_000),
        Duration(300 * 1_000_000_000),
    ));
    let handler = handler(
        FakeItems {
            files: BTreeMap::from([film("m1", "f1"), film("m2", "f2")]),
            ..FakeItems::default()
        },
        engine_with_transcode(mode_aware()),
    )
    .with_admission(Arc::new(Limiter::new(Some(1), Arc::clone(&registry))))
    .with_sessions(Arc::new(InRegistry(Arc::clone(&registry))));
    (Harness::new(Arc::new(handler)), registry)
}

/// The status of a start by the player `player` at `quality`.
async fn start(harness: &Harness, item: &str, player: &str, quality: &str) -> u16 {
    let body = format!(
        r#"{{"profile": {{"protocols": ["hls"], "packagers": ["fmp4"], "video_codecs": ["h264"], "audio_codecs": ["aac"]}},
        "quality": "{quality}", "client_name": "{player}", "player_id": "{player}"}}"#
    );
    let (status, headers, raw) = harness.post(item, &body).await;
    let json: serde_json::Value = serde_json::from_slice(&raw).expect("json");
    if status == 503 {
        assert_eq!(json["error"]["code"], "transcode_busy");
        assert_eq!(json["error"]["details"]["retry_after_s"], 5);
        assert_eq!(headers.get("retry-after").expect("Retry-After"), "5");
    }
    status
}

#[tokio::test]
async fn a_conversion_over_the_limit_is_refused_until_one_ends() {
    let (harness, registry) = one_at_a_time();
    assert_eq!(start(&harness, "m1", "tv", "720p").await, 200);

    assert_eq!(start(&harness, "m2", "tablet", "720p").await, 503);
    let now = Timestamp::now();
    assert_eq!(registry.counts(now), (1, 1), "a refusal opens no session");

    assert_eq!(start(&harness, "m2", "tablet", "original").await, 200);
    assert_eq!(start(&harness, "m1", "tablet", "720p").await, 200, "shared");
    assert_eq!(
        start(&harness, "m1", "tv", "480p").await,
        503,
        "shared by two"
    );

    for view in registry.snapshot(now) {
        registry
            .stop(&view.session.id, &view.session.user.id, now)
            .expect("stopped");
    }
    assert_eq!(start(&harness, "m2", "tablet", "720p").await, 200);
}

#[tokio::test]
async fn a_player_changes_its_quality_at_the_limit() {
    let (harness, _) = one_at_a_time();
    for quality in ["1080p", "720p", "480p"] {
        assert_eq!(start(&harness, "m1", "tv", quality).await, 200);
    }
    assert_eq!(start(&harness, "m2", "tv", "720p").await, 200, "next film");
}

#[tokio::test]
async fn a_start_that_cannot_open_its_session_takes_no_slot() {
    let (harness, _) = one_at_a_time();
    assert_eq!(start(&harness, "m1", "broken", "720p").await, 500);
    assert_eq!(start(&harness, "m2", "tv", "720p").await, 200);
}

#[tokio::test]
async fn a_player_id_that_is_too_long_is_refused() {
    let harness = server(FakeItems::default(), engine_with_transcode(mode_aware()));
    let body = format!(
        r#"{{"profile": {{"protocols": ["hls"]}}, "player_id": "{}"}}"#,
        "p".repeat(MAX_PLAYER_ID + 1)
    );
    let (status, _, raw) = harness.post("m1", &body).await;
    assert_eq!(status, 400);
    assert_eq!(decode_error(&raw)["error"]["code"], "invalid_player_id");
}
