//! The serialised contract of the public DTOs.
use super::types::*;
use std::collections::BTreeMap;

fn object<T: serde::Serialize>(value: &T) -> BTreeMap<String, serde_json::Value> {
    let text = serde_json::to_string(value).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn keys<T: serde::Serialize>(value: &T) -> Vec<String> {
    object(value).into_keys().collect()
}

fn want_keys<T: serde::Serialize>(value: &T, want: &[&str]) {
    let mut want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(
        keys(value),
        want,
        "{} JSON keys",
        std::any::type_name::<T>()
    );
}

fn full_media_info() -> MediaInfo {
    MediaInfo {
        id: "9f3a".into(),
        container: "matroska".into(),
        version: "etag:abc123".into(),
        size_bytes: 1234567,
        duration_ms: 5000,
        bitrate_bps: 800000,
        tracks: vec![
            Track {
                index: 0,
                number: 1,
                track_type: TRACK_VIDEO.into(),
                codec: "avc1.640028".into(),
                codec_name: "h264".into(),
                language: "eng".into(),
                title: "Main".into(),
                default: true,
                duration_ms: 5000,
                bitrate_bps: 700000,
                video: Some(VideoInfo {
                    width: 1920,
                    height: 1080,
                    frame_rate: 23.976,
                    hdr: "hdr10".into(),
                    dolby_vision: None,
                }),
                ..Default::default()
            },
            Track {
                index: 1,
                number: 1,
                track_type: TRACK_AUDIO.into(),
                codec: "mp4a.40.2".into(),
                codec_name: "aac".into(),
                language: "eng".into(),
                default: true,
                duration_ms: 5000,
                bitrate_bps: 128000,
                audio: Some(AudioInfo {
                    channels: 6,
                    sample_rate: 48000,
                    layout: "5.1".into(),
                }),
                ..Default::default()
            },
            Track {
                index: 2,
                number: 1,
                track_type: TRACK_SUBTITLE.into(),
                codec_name: "subrip".into(),
                subtitle_format: "srt".into(),
                language: "eng".into(),
                forced: true,
                ..Default::default()
            },
        ],
        extra: Some(Extra::default()),
    }
}

/// `last_frame_start` is absent when not measured, `"none"` for a track with
/// no frame, and exact ticks with their timescale otherwise; a probe stored
/// before the field existed reads back without it.
#[test]
fn last_frame_start_json() {
    let mut track = Track::default();
    assert!(!object(&track).contains_key("last_frame_start"));
    track.last_frame_start = Some(LastFrameStart::NoFrames);
    assert_eq!(
        object(&track)["last_frame_start"],
        serde_json::json!("none")
    );
    track.last_frame_start = Some(LastFrameStart::At {
        ticks: 15917,
        timescale: 1000,
    });
    assert_eq!(
        object(&track)["last_frame_start"],
        serde_json::json!({"at": {"ticks": 15917, "timescale": 1000}})
    );
    let back: Track = serde_json::from_str(&serde_json::to_string(&track).unwrap()).unwrap();
    assert_eq!(back, track);
    let old: Track = serde_json::from_str(r#"{"type": "video", "duration_ms": 6000}"#).unwrap();
    assert_eq!(old.last_frame_start, None);
}
