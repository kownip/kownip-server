//! Ports audio_transcode_test.go.
use super::*;
use crate::api::capability::can_serve_with;
use crate::transcode::ffargs;

fn dts_file() -> MediaInfo {
    MediaInfo {
        container: "matroska".into(),
        tracks: vec![
            Track {
                index: 0,
                number: 1,
                track_type: TRACK_VIDEO.into(),
                codec_name: "h264".into(),
                default: true,
                video: Some(VideoInfo {
                    width: 1920,
                    height: 1080,
                    ..Default::default()
                }),
                ..Default::default()
            },
            Track {
                index: 1,
                number: 1,
                track_type: TRACK_AUDIO.into(),
                codec_name: "dts".into(),
                default: true,
                ..Default::default()
            },
            Track {
                index: 2,
                number: 2,
                track_type: TRACK_AUDIO.into(),
                codec_name: "truehd".into(),
                ..Default::default()
            },
            Track {
                index: 3,
                number: 1,
                track_type: TRACK_SUBTITLE.into(),
                codec_name: "subrip".into(),
                subtitle_format: "srt".into(),
                ..Default::default()
            },
            Track {
                index: 4,
                number: 2,
                track_type: TRACK_SUBTITLE.into(),
                codec_name: "hdmv_pgs_subtitle".into(),
                subtitle_format: "pgs".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn audio_target(audio: i64, subtitle: i64) -> Target {
    Target {
        protocol: PROTOCOL_HLS.into(),
        packager: PACKAGER_FMP4.into(),
        video: 1,
        audio,
        subtitle,
        audio_transcode: Some(AudioTranscodeSpec {
            codec: "aac".into(),
            channels: 6,
            bitrate_bps: 384_000,
        }),
        ..Default::default()
    }
}

#[test]
fn can_serve_audio_transcode_refusals() {
    let info = dts_file();
    let mut bad = dts_file();
    bad.tracks[0].codec_name = "mpeg4".into();
    assert!(!can_serve(&bad, &audio_target(1, 0)).unwrap().ok);

    let mut odd = dts_file();
    odd.tracks[1].codec_name = "wmapro".into();
    let v = can_serve(&odd, &audio_target(1, 0)).unwrap();
    assert!(!v.ok);
    assert_eq!(v.tracks[1].reason, REASON_CODEC_UNSUPPORTED_FOR_TARGET);

    let v = can_serve_with(&info, &audio_target(1, 0), false, Default::default(), None).unwrap();
    assert!(!v.ok);
    assert_eq!(v.tracks[1].reason, REASON_TRANSCODE_UNAVAILABLE);
    assert_eq!(v.tracks[0].mode, MODE_REMUX);

    let mut dash = audio_target(1, 0);
    dash.protocol = PROTOCOL_DASH.into();
    let mut mpegts = audio_target(1, 0);
    mpegts.packager = PACKAGER_MPEGTS.into();
    let mut bad_spec = audio_target(1, 0);
    bad_spec.audio_transcode.as_mut().unwrap().channels = 9;
    let mut copy_only = audio_target(1, 0);
    copy_only.audio_transcode = Some(audio_copy());
    for (name, tg, in_info) in [
        ("dash", dash, info.clone()),
        ("mpegts", mpegts.clone(), info.clone()),
        ("bad spec", bad_spec, info.clone()),
        ("a copy without a video conversion", copy_only, info.clone()),
        (
            "no audio",
            audio_target(1, 0),
            MediaInfo {
                container: "matroska".into(),
                tracks: vec![info.tracks[0].clone()],
                ..Default::default()
            },
        ),
    ] {
        assert!(
            can_serve(&in_info, &tg).is_err(),
            "{name}: error = nil, want an input error"
        );
    }
    let err = can_serve(&info, &mpegts).unwrap_err();
    assert!(err.is(&crate::verr::ERR_UNSUPPORTED_FORMAT));
}

fn audio_copy() -> AudioTranscodeSpec {
    AudioTranscodeSpec {
        codec: "copy".into(),
        ..Default::default()
    }
}

/// A converted video with the audio beside it, copied or converted.
#[test]
fn can_serve_a_video_transcode_with_its_own_audio() {
    let with = |spec: AudioTranscodeSpec| Target {
        transcode: Some(TranscodeSpec {
            video_codec: "h264".into(),
            ..Default::default()
        }),
        audio_transcode: Some(spec),
        ..audio_target(1, 0)
    };
    let converted = audio_target(1, 0).audio_transcode.unwrap();
    let ask = |codec: &str, target: &Target| {
        let mut info = dts_file();
        info.tracks[1].codec_name = codec.into();
        let verdict = can_serve(&info, target).unwrap();
        assert_eq!(verdict.ok, verdict.tracks[1].served, "{codec}");
        (verdict.ok, verdict.tracks[1].mode.clone())
    };
    assert_eq!(ask("eac3", &with(audio_copy())), (true, MODE_REMUX.into()));
    assert_eq!(ask("dts", &with(converted)), (true, MODE_TRANSCODE.into()));
    // A copy goes where the remux of the track goes, so not for TrueHD.
    assert!(!ask("truehd", &with(audio_copy())).0);
    let mut mpegts = with(audio_copy());
    mpegts.packager = PACKAGER_MPEGTS.into();
    assert!(can_serve(&dts_file(), &mpegts).is_err());
}

fn eac3_file() -> MediaInfo {
    MediaInfo {
        container: "matroska".into(),
        tracks: vec![
            Track {
                index: 0,
                number: 1,
                track_type: TRACK_VIDEO.into(),
                codec_name: "hevc".into(),
                default: true,
                video: Some(VideoInfo {
                    width: 3840,
                    height: 2160,
                    ..Default::default()
                }),
                ..Default::default()
            },
            Track {
                index: 1,
                number: 1,
                track_type: TRACK_AUDIO.into(),
                codec_name: "eac3".into(),
                default: true,
                audio: Some(AudioInfo {
                    channels: 6,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn fake_ffmpeg_info(decoders: &[&str], encoders: &[&str]) -> ffargs::Info {
    ffargs::Info {
        decoders: decoders.iter().map(|s| s.to_string()).collect(),
        encoders: encoders.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}
