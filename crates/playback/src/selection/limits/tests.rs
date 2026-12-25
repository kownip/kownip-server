//! Reading decoder facts from RFC 6381 strings, and the limit checks.

use super::*;
use moss_vodengine::{AudioInfo, VideoInfo};

fn detail(profile: Option<&str>, level: Option<i64>, bit_depth: Option<i64>) -> VideoDetail {
    VideoDetail {
        profile: profile.map(str::to_string),
        level,
        bit_depth,
    }
}

#[test]
fn reads_profile_level_and_depth() {
    let cases = [
        ("avc1.640028", detail(Some("high"), Some(40), Some(8))),
        ("avc1.42E01E", detail(Some("baseline"), Some(30), Some(8))),
        ("avc1.6E0033", detail(Some("high10"), Some(51), Some(10))),
        (
            "hvc1.2.4.L153.90",
            detail(Some("main10"), Some(51), Some(10)),
        ),
        ("hev1.1.6.L93.B0", detail(Some("main"), Some(31), Some(8))),
        (
            "hvc1.A2.4.H150.90",
            detail(Some("main10"), Some(50), Some(10)),
        ),
        ("av01.0.08M.10", detail(Some("main"), Some(40), Some(10))),
        ("av01.0.13M.08", detail(Some("main"), Some(51), Some(8))),
        ("vp09.02.10.10", detail(Some("2"), Some(10), Some(10))),
        ("vp9", detail(None, None, None)),
        ("", detail(None, None, None)),
        ("avc1", detail(None, None, None)),
        ("hvc1.x.4.Lzz", detail(None, None, None)),
    ];
    for (codec, want) in cases {
        assert_eq!(video_detail(codec), want, "{codec}");
    }
}

fn video_track(codec_name: &str, codec: &str, hdr: &str) -> Track {
    Track {
        number: 1,
        track_type: TRACK_VIDEO.to_string(),
        codec_name: codec_name.to_string(),
        codec: codec.to_string(),
        video: Some(VideoInfo {
            width: 3840,
            height: 2160,
            hdr: hdr.to_string(),
            ..VideoInfo::default()
        }),
        ..Track::default()
    }
}

fn hevc_limit() -> VideoLimit {
    VideoLimit {
        codec: "hvc1".to_string(),
        profiles: vec!["main".to_string(), "main10".to_string()],
        max_level: 51,
        max_bit_depth: 10,
        hdr: Some(vec!["hdr10".to_string()]),
    }
}

#[test]
fn video_misfit_names_the_first_limit() {
    let limits = [hevc_limit()];
    let cases = [
        (
            "fits",
            video_track("hevc", "hvc1.2.4.L153.90", "hdr10"),
            None,
        ),
        (
            "sdr fits",
            video_track("hevc", "hvc1.1.6.L120.90", ""),
            None,
        ),
        (
            "rext",
            video_track("hevc", "hvc1.4.10.L153.90", ""),
            Some(TRANSCODE_REASON_CODEC_PROFILE),
        ),
        (
            "level 6.1",
            video_track("hevc", "hvc1.2.4.L183.90", ""),
            Some(TRANSCODE_REASON_CODEC_LEVEL),
        ),
        (
            "dolby vision",
            video_track("hevc", "hvc1.2.4.L153.90", "dolby_vision"),
            Some(TRANSCODE_REASON_HDR),
        ),
        // No limit is stated for H.264, so only the codec lists count.
        (
            "other codec",
            video_track("h264", "avc1.6E0033", "hlg"),
            None,
        ),
        // The probe gave no detail: nothing to compare, so it fits.
        ("no detail", video_track("hevc", "", "hdr10"), None),
    ];
    for (name, track, want) in cases {
        assert_eq!(video_misfit(&track, &limits), want, "{name}");
    }

    let shallow = [VideoLimit {
        codec: "h264".to_string(),
        max_bit_depth: 8,
        ..VideoLimit::default()
    }];
    let high10 = video_track("h264", "avc1.6E0033", "");
    assert_eq!(
        video_misfit(&high10, &shallow),
        Some(TRANSCODE_REASON_BIT_DEPTH)
    );

    let sdr_only = [VideoLimit {
        codec: "hevc".to_string(),
        hdr: Some(Vec::new()),
        ..VideoLimit::default()
    }];
    let hlg = video_track("hevc", "hvc1.2.4.L153.90", "hlg");
    assert_eq!(video_misfit(&hlg, &sdr_only), Some(TRANSCODE_REASON_HDR));
    let any_hdr = [VideoLimit {
        codec: "hevc".to_string(),
        ..VideoLimit::default()
    }];
    assert_eq!(video_misfit(&hlg, &any_hdr), None, "hdr absent is any");
}

/// A picture without a compatible base layer is purple and green on every
/// decoder but a Dolby Vision one, so only a profile that lists it gets it.
#[test]
fn dolby_vision_has_to_be_claimed() {
    let limit = |codec: &str, hdr: Option<&[&str]>| VideoLimit {
        codec: codec.to_string(),
        hdr: hdr.map(|list| list.iter().map(|f| f.to_string()).collect()),
        ..VideoLimit::default()
    };
    let profile5 = video_track("hevc", "dvh1.05.06", "dolby_vision");
    let profile8 = video_track("hevc", "hvc1.2.4.L153.B0", "hdr10");
    for (limits, takes) in [
        (vec![], false),
        (vec![limit("hevc", None)], false),
        (vec![limit("hevc", Some(&[]))], false),
        (vec![limit("hevc", Some(&["hdr10", "hlg"]))], false),
        (vec![limit("av1", Some(&["dolby_vision"]))], false),
        (vec![limit("hevc", Some(&["dolby_vision"]))], true),
        (vec![limit("dvh1", Some(&["hdr10", "Dolby_Vision"]))], true),
    ] {
        let want = (!takes).then_some(TRANSCODE_REASON_HDR);
        assert_eq!(video_misfit(&profile5, &limits), want, "{limits:?}");
    }
    assert_eq!(video_misfit(&profile8, &[]), None, "it plays as HDR10");
}

#[test]
fn audio_misfit_counts_channels() {
    let track = |codec: &str, channels: i64| Track {
        number: 1,
        track_type: TRACK_AUDIO.to_string(),
        codec_name: codec.to_string(),
        audio: Some(AudioInfo {
            channels,
            ..AudioInfo::default()
        }),
        ..Track::default()
    };
    let limits = [AudioLimit {
        codec: "ec-3".to_string(),
        max_channels: 6,
    }];
    assert_eq!(audio_misfit(&track("eac3", 6), &limits), None);
    assert_eq!(
        audio_misfit(&track("eac3", 8), &limits),
        Some(TRANSCODE_REASON_AUDIO_CHANNELS)
    );
    assert_eq!(
        audio_misfit(&track("aac", 8), &limits),
        None,
        "no limit for aac"
    );
    assert_eq!(max_channels(&limits, "eac3"), 6);
    assert_eq!(max_channels(&limits, "aac"), 0);
}

#[test]
fn validate_refuses_what_no_client_sends() {
    let ok = validate(&[hevc_limit()], &[], 20_000_000);
    assert!(ok.is_ok(), "{ok:?}");
    let bad: Vec<(&str, Vec<VideoLimit>, Vec<AudioLimit>, i64)> = vec![
        (
            "unknown codec",
            vec![VideoLimit {
                codec: "theora".to_string(),
                ..VideoLimit::default()
            }],
            vec![],
            0,
        ),
        (
            "level as hevc's L value",
            vec![VideoLimit {
                max_level: 153,
                ..hevc_limit()
            }],
            vec![],
            0,
        ),
        (
            "unknown hdr",
            vec![VideoLimit {
                hdr: Some(vec!["hdr10+".to_string()]),
                ..hevc_limit()
            }],
            vec![],
            0,
        ),
        (
            "channels",
            vec![],
            vec![AudioLimit {
                codec: "aac".to_string(),
                max_channels: 64,
            }],
            0,
        ),
        ("negative bitrate", vec![], vec![], -1),
    ];
    for (name, video, audio, bitrate) in bad {
        assert!(validate(&video, &audio, bitrate).is_err(), "{name}");
    }
}
