//! The track and target selection tests, ported from
//! `internal/playback/selection/*_test.go`.

use super::*;
use moss_vodengine::{AudioInfo, CapabilityEntry, TrackVerdict, VideoInfo, REASON_HDR_UNSUPPORTED};

fn test_profile() -> ClientProfile {
    ClientProfile {
        protocols: vec![PROTOCOL_HLS.to_string(), PROTOCOL_DASH.to_string()],
        packagers: vec![
            PACKAGER_FMP4.to_string(),
            PACKAGER_MPEGTS.to_string(),
            PACKAGER_WEBM.to_string(),
        ],
        video_codecs: vec![
            "h264".to_string(),
            "hevc".to_string(),
            "vp9".to_string(),
            "av1".to_string(),
        ],
        audio_codecs: vec!["aac".to_string(), "opus".to_string()],
        ..ClientProfile::default()
    }
}

fn test_caps() -> Capabilities {
    let mut caps = Capabilities {
        version: 1,
        ..Capabilities::default()
    };
    for (protocol, packager) in TARGET_ORDER {
        caps.entries.push(CapabilityEntry {
            target: Target::new(protocol, packager),
            codec: "h264".to_string(),
            mode: MODE_REMUX.to_string(),
        });
    }
    caps
}

fn playable() -> impl Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> {
    |_info, _target| {
        Ok(Verdict {
            ok: true,
            mode: MODE_REMUX.to_string(),
            ..Verdict::default()
        })
    }
}

fn track(index: i64, number: i64, track_type: &str, codec: &str, language: &str) -> Track {
    Track {
        index,
        number,
        track_type: track_type.to_string(),
        codec_name: codec.to_string(),
        language: language.to_string(),
        ..Track::default()
    }
}

fn test_info(tracks: Vec<Track>) -> MediaInfo {
    MediaInfo {
        id: moss_vodengine::Id::new("test"),
        container: "matroska".to_string(),
        tracks,
        ..MediaInfo::default()
    }
}

fn transcode_caps() -> Capabilities {
    let mut caps = test_caps();
    caps.transcode = Some(moss_vodengine::TranscodeCapabilities {
        targets: vec![
            Target::new(PROTOCOL_HLS, PACKAGER_FMP4),
            Target::new(PROTOCOL_HLS, PACKAGER_MPEGTS),
        ],
        video_codecs: vec!["h264".to_string()],
        audio_codecs: vec!["aac".to_string()],
        max_height: 2160,
        ..moss_vodengine::TranscodeCapabilities::default()
    });
    caps
}

// --- codec spellings ---------------------------------------------------

struct Probed {
    name: &'static str,
    full: &'static str,
}

const P_AVC: Probed = Probed {
    name: "h264",
    full: "avc1.640028",
};
const P_HEVC: Probed = Probed {
    name: "hevc",
    full: "hvc1.2.4.L153.90",
};
const P_AV1: Probed = Probed {
    name: "av1",
    full: "av01.0.08M.10",
};
const P_VP9: Probed = Probed {
    name: "vp9",
    full: "vp9",
};
const P_AAC: Probed = Probed {
    name: "aac",
    full: "mp4a.40.2",
};
const P_AC3: Probed = Probed {
    name: "ac3",
    full: "ac-3",
};
const P_EAC3: Probed = Probed {
    name: "eac3",
    full: "ec-3",
};
const P_MP3: Probed = Probed {
    name: "mp3",
    full: "mp4a.6b",
};
const P_DTS: Probed = Probed {
    name: "dts",
    full: "dtsc",
};
const P_FLAC: Probed = Probed {
    name: "flac",
    full: "fLaC",
};
const P_OPUS: Probed = Probed {
    name: "opus",
    full: "opus",
};
const P_VORBIS: Probed = Probed {
    name: "vorbis",
    full: "vorbis",
};

/// Each spelling a real client sends for a codec must admit that codec; a
/// spelling of another codec must not.
#[test]
fn codec_allowed_spellings() {
    let cases: Vec<(&Probed, Vec<&str>, Vec<&str>)> = vec![
        (
            &P_AVC,
            vec!["h264", "H264", "avc", "avc1", "avc3", "avc1.640028"],
            vec!["hevc", "av1"],
        ),
        (
            &P_HEVC,
            vec!["hevc", "h265", "H.265", "hvc1", "hev1", "hvc1.2.4.L153.90"],
            vec!["h264", "av1"],
        ),
        (
            &P_AV1,
            vec!["av1", "av01", "av01.0.08M.10"],
            vec!["vp9", "hevc"],
        ),
        (
            &P_VP9,
            vec!["vp9", "vp09", "vp09.00.10.08", "vp09.02.10.10"],
            vec!["vp8", "av1"],
        ),
        (
            &P_AAC,
            vec!["aac", "mp4a.40.2", "mp4a.40", "mp4a"],
            vec!["mp3", "ac3"],
        ),
        (&P_AC3, vec!["ac3", "ac-3", "AC-3"], vec!["eac3", "ec-3"]),
        (
            &P_EAC3,
            vec!["eac3", "ec-3", "ec3", "e-ac-3"],
            vec!["ac3", "ac-3"],
        ),
        (
            &P_MP3,
            vec!["mp3", "mp4a.6B", "mp4a.6b", "mp4a.69", "mp4a.40.34"],
            vec!["aac", "mp4a.40.2"],
        ),
        (
            &P_DTS,
            vec!["dts", "dtsc", "dtse", "dtsh", "dtsl", "dca"],
            vec!["ac3", "truehd"],
        ),
        (&P_FLAC, vec!["flac", "fLaC", "FLAC"], vec!["opus", "alac"]),
        (&P_OPUS, vec!["opus", "Opus"], vec!["vorbis", "flac"]),
        (&P_VORBIS, vec!["vorbis", "Vorbis"], vec!["opus"]),
    ];
    for (probed, accept, reject) in cases {
        let track = Track {
            codec_name: probed.name.to_string(),
            codec: probed.full.to_string(),
            ..Track::default()
        };
        for spelling in accept {
            assert!(
                codec_allowed(&track, &[spelling.to_string()]),
                "{} ({}): profile {spelling:?} should admit it",
                probed.name,
                probed.full
            );
        }
        for spelling in reject {
            assert!(
                !codec_allowed(&track, &[spelling.to_string()]),
                "{} ({}): profile {spelling:?} should not admit it",
                probed.name,
                probed.full
            );
        }
    }
}

// --- resolution ---------------------------------------------------------

fn sized_info(width: i64, height: i64) -> MediaInfo {
    let mut video = track(0, 1, TRACK_VIDEO, "h264", "und");
    video.video = Some(VideoInfo {
        width,
        height,
        ..VideoInfo::default()
    });
    test_info(vec![video, track(1, 1, TRACK_AUDIO, "aac", "eng")])
}

fn limited(max_width: i64, max_height: i64) -> ClientProfile {
    ClientProfile {
        max_width,
        max_height,
        ..test_profile()
    }
}

/// A phone film is upright. A client that plays 1920x1080 plays 1080x1920, and
/// a larger one is made to fit that.
#[test]
fn an_upright_picture_has_the_limits_of_one_that_lies_down() {
    let fits = |size: (i64, i64), limits: (i64, i64)| {
        let profile = limited(limits.0, limits.1);
        let tracks = sized_info(size.0, size.1).tracks;
        let cap = transcode_profile(&profile, &tracks, 1).max_height;
        (video_within_limits(&tracks[0], &profile), cap)
    };
    for (size, limits, want) in [
        ((1920, 1080), (1920, 1080), (true, 1080)),
        ((1080, 1920), (1920, 1080), (true, 1920)),
        ((3840, 2160), (1920, 1080), (false, 1080)),
        ((2160, 3840), (1920, 1080), (false, 1920)),
        ((3840, 1600), (1920, 0), (false, 800)),
        ((1600, 3840), (1920, 0), (false, 1920)),
        ((1600, 3840), (0, 1080), (false, 2592)),
        ((1600, 3840), (0, 0), (true, 0)),
    ] {
        assert_eq!(fits(size, limits), want, "{size:?} in {limits:?}");
    }
}

#[tokio::test]
async fn select_refuses_oversize_without_transcode() {
    let judge = playable();
    let err = select(
        &sized_info(3840, 2160),
        &test_caps(),
        &limited(1920, 1080),
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect_err("cannot play");
    let Error::CannotPlay(cannot) = err else {
        panic!("err = {err:?}, want CannotPlay");
    };
    for want in ["3840x2160", "1920x1080", "transcoding is turned off"] {
        assert!(
            cannot.message.contains(want),
            "message {:?}",
            cannot.message
        );
    }
    assert!(!cannot.message.contains("codec"), "{}", cannot.message);
}

// --- defaults -----------------------------------------------------------

/// Has English and German audio (German is the container default) and English
/// and Japanese text subtitles.
fn defaults_info() -> MediaInfo {
    let mut info = test_info(vec![
        track(0, 1, TRACK_VIDEO, "h264", "und"),
        track(1, 1, TRACK_AUDIO, "aac", "eng"),
        track(2, 2, TRACK_AUDIO, "aac", "deu"),
        track(3, 1, TRACK_SUBTITLE, "subrip", "eng"),
        track(4, 2, TRACK_SUBTITLE, "subrip", "jpn"),
    ]);
    info.tracks[2].default = true;
    info.tracks[3].subtitle_format = "srt".to_string();
    info.tracks[4].subtitle_format = "srt".to_string();
    info
}

fn select_with_defaults_ok(info: &MediaInfo, prefs: Preferences, defaults: &Defaults) -> Selection {
    let judge = playable();
    select_with_defaults(
        info,
        &test_caps(),
        &test_profile(),
        prefs,
        QUALITY_ORIGINAL,
        0,
        &judge,
        defaults,
    )
    .expect("select")
}

#[tokio::test]
async fn defaults_subtitles() {
    let info = defaults_info();
    // English audio: foreign_only shows the Japanese subtitle, and nothing when
    // the audio is itself Japanese.
    let mut jpn_audio = test_info(vec![
        track(0, 1, TRACK_VIDEO, "h264", "und"),
        track(1, 1, TRACK_AUDIO, "aac", "eng"),
        track(2, 2, TRACK_AUDIO, "aac", "jpn"),
        track(3, 1, TRACK_SUBTITLE, "subrip", "eng"),
        track(4, 2, TRACK_SUBTITLE, "subrip", "jpn"),
    ]);
    jpn_audio.tracks[2].default = true;
    jpn_audio.tracks[3].subtitle_format = "srt".to_string();
    jpn_audio.tracks[4].subtitle_format = "srt".to_string();
    jpn_audio.tracks[4].forced = true;

    let cases: Vec<(&str, MediaInfo, Preferences, Defaults, i64)> = vec![
        (
            "built-in is off",
            info.clone(),
            Preferences::default(),
            Defaults::default(),
            0,
        ),
        (
            "always with language",
            info.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "always".to_string(),
                subtitle_language: "jpn".to_string(),
                ..Defaults::default()
            },
            2,
        ),
        (
            "always with no language takes any",
            info.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "always".to_string(),
                subtitle_language: "none".to_string(),
                ..Defaults::default()
            },
            1,
        ),
        (
            "request mode wins over default",
            info.clone(),
            Preferences {
                subtitle_mode: "off".to_string(),
                ..Preferences::default()
            },
            Defaults {
                subtitle_mode: "always".to_string(),
                subtitle_language: "jpn".to_string(),
                ..Defaults::default()
            },
            0,
        ),
        (
            "request languages win over default language",
            info.clone(),
            Preferences {
                subtitle_languages: vec!["eng".to_string()],
                ..Preferences::default()
            },
            Defaults {
                subtitle_mode: "always".to_string(),
                subtitle_language: "jpn".to_string(),
                ..Defaults::default()
            },
            1,
        ),
        (
            "foreign_only shows when audio is not the subtitle language",
            info.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "foreign_only".to_string(),
                subtitle_language: "jpn".to_string(),
                ..Defaults::default()
            },
            2,
        ),
        (
            "foreign_only stays off when audio is the subtitle language",
            jpn_audio.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "foreign_only".to_string(),
                subtitle_language: "jpn".to_string(),
                ..Defaults::default()
            },
            0,
        ),
        (
            "foreign_only without a language stays off",
            info.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "foreign_only".to_string(),
                ..Defaults::default()
            },
            0,
        ),
        (
            "forced_only shows forced subtitles in the audio language",
            jpn_audio.clone(),
            Preferences::default(),
            Defaults {
                subtitle_mode: "forced_only".to_string(),
                ..Defaults::default()
            },
            2,
        ),
    ];
    for (name, media, prefs, defaults, want) in cases {
        let selection = select_with_defaults_ok(&media, prefs, &defaults);
        assert_eq!(selection.subtitle, want, "{name}");
    }
}

// --- profile exclusion --------------------------------------------------

/// The triggering file of vod's B7 follow-up: HEVC with E-AC-3 5.1.
fn eac3_info() -> MediaInfo {
    let mut audio = track(1, 1, TRACK_AUDIO, "eac3", "eng");
    audio.audio = Some(AudioInfo {
        channels: 6,
        ..AudioInfo::default()
    });
    test_info(vec![track(0, 1, TRACK_VIDEO, "hevc", "und"), audio])
}

/// A client that decodes HEVC but excludes E-AC-3.
fn chromium_profile() -> ClientProfile {
    let mut profile = test_profile();
    profile.protocols = vec![PROTOCOL_HLS.to_string()];
    profile.packagers = vec![PACKAGER_FMP4.to_string()];
    profile.audio_codecs = vec!["aac".to_string(), "opus".to_string()];
    profile
}

fn audio_only_caps() -> Capabilities {
    let mut caps = transcode_caps();
    caps.transcode.as_mut().expect("transcode").audio_only = vec!["aac".to_string()];
    caps
}

/// Answers as vod does: the E-AC-3 remux is accepted, the full video transcode
/// is refused (the HDR case), and an audio-only target is served.
fn vod_like(
    video: bool,
    audio_only: bool,
) -> impl Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> {
    move |_info, target| {
        let audio_only_target = target.audio_transcode.is_some();
        let video_target = target.transcode.is_some();
        if audio_only_target {
            if !audio_only {
                return Ok(Verdict {
                    tracks: vec![TrackVerdict {
                        index: 1,
                        reason: REASON_TRANSCODE_UNAVAILABLE.to_string(),
                        ..TrackVerdict::default()
                    }],
                    ..Verdict::default()
                });
            }
            return Ok(Verdict {
                ok: true,
                mode: MODE_TRANSCODE.to_string(),
                ..Verdict::default()
            });
        }
        if video_target {
            if !video {
                return Ok(Verdict {
                    tracks: vec![TrackVerdict {
                        index: 0,
                        reason: REASON_HDR_UNSUPPORTED.to_string(),
                        ..TrackVerdict::default()
                    }],
                    ..Verdict::default()
                });
            }
            return Ok(Verdict {
                ok: true,
                mode: MODE_TRANSCODE.to_string(),
                ..Verdict::default()
            });
        }
        Ok(Verdict {
            ok: true,
            mode: MODE_REMUX.to_string(),
            ..Verdict::default()
        })
    }
}

/// A refused or unavailable conversion is cannot_play: the E-AC-3 remux the
/// client excluded is never returned in its place, whichever part was refused.
#[tokio::test]
async fn select_excluded_audio_never_falls_back_to_remux() {
    #[allow(clippy::type_complexity)]
    let cases: Vec<(
        &str,
        Capabilities,
        fn() -> Box<dyn Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> + Send + Sync>,
        &str,
    )> = vec![
        (
            "audio-only refused, video transcode refused",
            audio_only_caps(),
            || Box::new(vod_like(false, false)),
            REASON_HDR_UNSUPPORTED,
        ),
        (
            "engine lists no audio-only",
            transcode_caps(),
            || Box::new(vod_like(false, true)),
            REASON_HDR_UNSUPPORTED,
        ),
        (
            "transcoding off",
            test_caps(),
            || Box::new(vod_like(true, true)),
            "transcode_unavailable",
        ),
    ];
    for (name, caps, judge_factory, want_reason) in cases {
        let judge = judge_factory();
        let err = select(
            &eac3_info(),
            &caps,
            &chromium_profile(),
            Preferences::default(),
            QUALITY_ORIGINAL,
            0,
            &judge,
        )
        .expect_err(name);
        let Error::CannotPlay(cannot) = err else {
            panic!("{name}: err = {err:?}, want CannotPlay");
        };
        assert!(!cannot.reasons.is_empty(), "{name}: no per-track reasons");
        assert_eq!(cannot.reasons[0].reason, want_reason, "{name}");
    }
}

/// An HDR refusal names the video, not the audio codec the client also lacks.
#[tokio::test]
async fn select_hdr_refusal_message_names_the_video() {
    let judge = vod_like(false, false);
    let err = select(
        &eac3_info(),
        &audio_only_caps(),
        &chromium_profile(),
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect_err("cannot play");
    let Error::CannotPlay(cannot) = err else {
        panic!("err = {err:?}, want CannotPlay");
    };
    assert_eq!(
        cannot.message,
        "This file's video is HDR, and the server can't tone-map it to SDR for this client."
    );
}

// --- direct play --------------------------------------------------------

/// A profile that plays Matroska files directly and streams HLS otherwise.
fn direct_profile() -> ClientProfile {
    ClientProfile {
        direct_containers: vec!["mkv".to_string()],
        ..test_profile()
    }
}

/// The engine must not be asked anything for a direct play.
fn never_asked() -> impl Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> {
    |_info, target| panic!("can-serve asked about {target:?} for a direct play")
}

fn h264_aac_with_pgs() -> MediaInfo {
    let mut pgs = track(2, 1, TRACK_SUBTITLE, "hdmv_pgs_subtitle", "eng");
    pgs.subtitle_format = "pgs".to_string();
    test_info(vec![
        track(0, 1, TRACK_VIDEO, "h264", "und"),
        track(1, 1, TRACK_AUDIO, "aac", "eng"),
        pgs,
    ])
}

#[tokio::test]
async fn select_direct_when_container_and_tracks_fit() {
    let judge = never_asked();
    let got = select(
        &h264_aac_with_pgs(),
        &transcode_caps(),
        &direct_profile(),
        Preferences {
            subtitle_mode: "on".to_string(),
            ..Preferences::default()
        },
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("direct play");
    assert_eq!(got.mode, MODE_DIRECT);
    assert_eq!(got.target.protocol, PROTOCOL_FILE);
    assert_eq!(got.target.packager, "");
    assert!(got.target.transcode.is_none());
    assert_eq!((got.video, got.audio, got.subtitle), (1, 1, 1));
    assert!(got.transcode_reason.is_empty());
    // The PGS track is in the file the client reads, so it is not unavailable.
    assert!(got.unavailable.is_empty(), "{:?}", got.unavailable);
}

/// The automatic choice takes only a track that the client says it shows, in
/// its language or not at all. A client with no list shows every format, and a
/// track that is asked for by number is never taken away.
#[tokio::test]
async fn the_subtitle_choice_follows_the_formats_of_the_client() {
    let judge = |_: &MediaInfo, _: &Target| {
        Ok(Verdict {
            ok: true,
            ..Verdict::default()
        })
    };
    let pgs = h264_aac_with_pgs();
    let mut both = h264_aac_with_pgs();
    let mut text = track(3, 2, TRACK_SUBTITLE, "ass", "eng");
    text.subtitle_format = "ass".to_string();
    both.tracks.push(text);
    // (the file, the client's formats, the track asked for, the track chosen)
    for (info, formats, asked, want) in [
        (&pgs, &[][..], 0, 1),
        (&pgs, &["vtt", "ass", "pgs"], 0, 1),
        (&pgs, &["webvtt"], 0, 0),
        (&pgs, &["webvtt"], 1, 1),
        (&both, &["webvtt"], 0, 2),
        (&both, &["ASS"], 0, 2),
        (&both, &["pgs"], 0, 1),
    ] {
        let got = select(
            info,
            &transcode_caps(),
            &ClientProfile {
                subtitle_formats: formats.iter().map(|f| f.to_string()).collect(),
                ..test_profile()
            },
            Preferences {
                subtitle_mode: "on".to_string(),
                subtitle_languages: vec!["en".to_string()],
                subtitle_track: asked,
                ..Preferences::default()
            },
            QUALITY_ORIGINAL,
            0,
            &judge,
        )
        .expect("a stream");
        assert_eq!(got.subtitle, want, "{formats:?}, asked for {asked}");
    }
}

/// vod serves PGS from Matroska and WebM. A probe stored while a whole `.sup`
/// document was named (`raw_subtitle`) says the same as a new one.
#[test]
fn pgs_is_served_from_matroska_and_webm() {
    let stored = r#"{"number": 1, "type": "subtitle", "codec_name": "hdmv_pgs_subtitle",
        "subtitle_format": "pgs", "raw_subtitle": "sub-t1.sup"}"#;
    let stored: Track = serde_json::from_str(stored).expect("an older probe");
    let info = h264_aac_with_pgs();
    for track in [&stored, &info.tracks[2]] {
        for (container, served) in [
            ("matroska", true),
            ("webm", true),
            ("mpegts", true),
            ("mp4", false),
        ] {
            assert_eq!(is_served_pgs(container, track), served, "{container}");
        }
    }
    assert!(!is_served_pgs("matroska", &info.tracks[1]));
}

/// Each case misses direct play for one reason and falls through to what the
/// profile streams instead.
#[tokio::test]
async fn select_direct_refusals_fall_through() {
    let mut dts = h264_aac_with_pgs();
    dts.tracks[1] = track(1, 1, TRACK_AUDIO, "dts", "eng");
    let mut mp4 = h264_aac_with_pgs();
    mp4.container = "mp4".to_string();
    let mut big = sized_info(3840, 2160);
    big.container = "matroska".to_string();
    let cases: Vec<(&str, MediaInfo, ClientProfile, &str, i64, &str)> = vec![
        (
            "container not listed",
            mp4,
            direct_profile(),
            QUALITY_ORIGINAL,
            0,
            MODE_REMUX,
        ),
        (
            "audio outside the codecs",
            dts,
            direct_profile(),
            QUALITY_ORIGINAL,
            0,
            MODE_TRANSCODE,
        ),
        (
            "video over the size limit",
            big,
            ClientProfile {
                max_width: 1920,
                max_height: 1080,
                ..direct_profile()
            },
            QUALITY_ORIGINAL,
            0,
            MODE_TRANSCODE,
        ),
        (
            "a quality preset",
            h264_aac_with_pgs(),
            direct_profile(),
            QUALITY_720P,
            0,
            MODE_TRANSCODE,
        ),
        (
            "a burn-in",
            h264_aac_with_pgs(),
            direct_profile(),
            QUALITY_ORIGINAL,
            1,
            MODE_TRANSCODE,
        ),
        (
            "no direct containers",
            h264_aac_with_pgs(),
            test_profile(),
            QUALITY_ORIGINAL,
            0,
            MODE_REMUX,
        ),
    ];
    for (name, info, profile, quality, burn, want_mode) in cases {
        let judge = |_info: &MediaInfo, target: &Target| {
            Ok(Verdict {
                ok: true,
                mode: if target.transcode.is_some() || target.audio_transcode.is_some() {
                    MODE_TRANSCODE.to_string()
                } else {
                    MODE_REMUX.to_string()
                },
                ..Verdict::default()
            })
        };
        let got = select(
            &info,
            &transcode_caps(),
            &profile,
            Preferences::default(),
            quality,
            burn,
            &judge,
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(got.mode, want_mode, "{name}");
        assert_ne!(got.target.protocol, PROTOCOL_FILE, "{name}");
    }
}

/// A client that only plays files gets cannot_play for a file it cannot read,
/// never a stream it did not ask for.
#[tokio::test]
async fn select_direct_only_profile_refuses_what_does_not_fit() {
    let profile = ClientProfile {
        protocols: Vec::new(),
        packagers: Vec::new(),
        ..direct_profile()
    };
    let mut dts = h264_aac_with_pgs();
    dts.tracks[1] = track(1, 1, TRACK_AUDIO, "dts", "eng");
    let judge = playable();
    let err = select(
        &dts,
        &transcode_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect_err("cannot play");
    assert!(matches!(err, Error::CannotPlay(_)), "{err:?}");

    let judge = never_asked();
    let got = select(
        &h264_aac_with_pgs(),
        &transcode_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("direct play");
    assert_eq!(got.mode, MODE_DIRECT);
}

#[test]
fn profile_direct_containers_validation() {
    let direct_only = ClientProfile {
        direct_containers: vec![
            "mp4".to_string(),
            "matroska".to_string(),
            "webm".to_string(),
        ],
        ..ClientProfile::default()
    };
    direct_only
        .validate()
        .expect("direct containers alone are a profile");

    let neither = ClientProfile::default();
    assert!(
        neither.validate().is_err(),
        "no protocol and no direct container"
    );

    let unknown = ClientProfile {
        direct_containers: vec!["avi".to_string()],
        ..test_profile()
    };
    let err = unknown.validate().expect_err("unknown container");
    assert!(err.to_string().contains("avi"), "{err}");
}

// --- device limits ------------------------------------------------------

/// A 4K HEVC Main 10 file at level 5.1 in HDR10 with E-AC-3 5.1 at 40 Mb/s.
fn uhd_info() -> MediaInfo {
    let mut video = track(0, 1, TRACK_VIDEO, "hevc", "und");
    video.codec = "hvc1.2.4.L153.90".to_string();
    video.video = Some(VideoInfo {
        width: 3840,
        height: 2160,
        hdr: "hdr10".to_string(),
        ..VideoInfo::default()
    });
    let mut audio = track(1, 1, TRACK_AUDIO, "eac3", "eng");
    audio.audio = Some(AudioInfo {
        channels: 6,
        ..AudioInfo::default()
    });
    MediaInfo {
        bitrate_bps: 40_000_000,
        ..test_info(vec![video, audio])
    }
}

/// A client that names HEVC and E-AC-3 with no limits, before any are added.
fn uhd_profile() -> ClientProfile {
    ClientProfile {
        protocols: vec![PROTOCOL_HLS.to_string()],
        packagers: vec![PACKAGER_FMP4.to_string()],
        video_codecs: vec!["hevc".to_string(), "h264".to_string()],
        audio_codecs: vec!["eac3".to_string(), "aac".to_string()],
        ..ClientProfile::default()
    }
}

fn hevc_limit() -> VideoLimit {
    VideoLimit {
        codec: "hevc".to_string(),
        ..VideoLimit::default()
    }
}

/// Each limit, set so the file fits, then so it exceeds it: a fit is a remux,
/// an excess is a transcode whose reason names the limit. No limit at all is a
/// remux too.
#[tokio::test]
async fn select_applies_each_device_limit() {
    type Edit = fn(&mut ClientProfile, bool);
    let cases: [(&str, Edit, &str); 6] = [
        (
            TRANSCODE_REASON_CODEC_PROFILE,
            |p, exceed| {
                let profiles = if exceed {
                    vec!["main"]
                } else {
                    vec!["main", "main10"]
                };
                p.video_limits = vec![VideoLimit {
                    profiles: profiles.into_iter().map(String::from).collect(),
                    ..hevc_limit()
                }];
            },
            MODE_TRANSCODE,
        ),
        (
            TRANSCODE_REASON_CODEC_LEVEL,
            |p, exceed| {
                p.video_limits = vec![VideoLimit {
                    max_level: if exceed { 41 } else { 51 },
                    ..hevc_limit()
                }];
            },
            MODE_TRANSCODE,
        ),
        (
            TRANSCODE_REASON_BIT_DEPTH,
            |p, exceed| {
                p.video_limits = vec![VideoLimit {
                    max_bit_depth: if exceed { 8 } else { 10 },
                    ..hevc_limit()
                }];
            },
            MODE_TRANSCODE,
        ),
        (
            TRANSCODE_REASON_HDR,
            |p, exceed| {
                let hdr = if exceed {
                    vec!["hlg"]
                } else {
                    vec!["hdr10", "hlg"]
                };
                p.video_limits = vec![VideoLimit {
                    hdr: Some(hdr.into_iter().map(String::from).collect()),
                    ..hevc_limit()
                }];
            },
            MODE_TRANSCODE,
        ),
        (
            TRANSCODE_REASON_BITRATE,
            |p, exceed| p.max_bitrate_bps = if exceed { 20_000_000 } else { 60_000_000 },
            MODE_TRANSCODE,
        ),
        (
            TRANSCODE_REASON_AUDIO_CHANNELS,
            |p, exceed| {
                p.audio_limits = vec![AudioLimit {
                    codec: "eac3".to_string(),
                    max_channels: if exceed { 2 } else { 6 },
                }];
            },
            MODE_TRANSCODE,
        ),
    ];
    let judge = vod_like(true, true);
    let none = select(
        &uhd_info(),
        &audio_only_caps(),
        &uhd_profile(),
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("no limits");
    assert_eq!(none.mode, MODE_REMUX, "no limit stated");
    for (reason, edit, want_mode) in cases {
        for exceed in [false, true] {
            let mut profile = uhd_profile();
            edit(&mut profile, exceed);
            let got = select(
                &uhd_info(),
                &audio_only_caps(),
                &profile,
                Preferences::default(),
                QUALITY_ORIGINAL,
                0,
                &judge,
            )
            .unwrap_or_else(|e| panic!("{reason} exceed={exceed}: {e:?}"));
            if exceed {
                assert_eq!(got.mode, want_mode, "{reason}");
                assert_eq!(got.transcode_reason, reason, "{reason}");
            } else {
                assert_eq!(got.mode, MODE_REMUX, "{reason} fits");
                assert!(got.transcode_reason.is_empty(), "{reason} fits");
            }
        }
    }
}

/// Too many channels converts only the audio, down to the AAC limit; a bitrate
/// cap re-encodes the video under it.
#[tokio::test]
async fn select_limits_shape_the_conversion() {
    let judge = vod_like(true, true);
    let mut profile = uhd_profile();
    profile.audio_limits = vec![
        AudioLimit {
            codec: "eac3".to_string(),
            max_channels: 2,
        },
        AudioLimit {
            codec: "aac".to_string(),
            max_channels: 2,
        },
    ];
    let got = select(
        &uhd_info(),
        &audio_only_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("audio only");
    assert!(got.target.transcode.is_none(), "the video stays a remux");
    let audio = got.target.audio_transcode.expect("audio conversion");
    assert_eq!(audio.channels, 2);

    let mut profile = uhd_profile();
    profile.max_bitrate_bps = 20_000_000;
    let got = select(
        &uhd_info(),
        &audio_only_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("bitrate transcode");
    let spec = got.target.transcode.expect("video transcode");
    assert_eq!(spec.max_bitrate_bps, 18_000_000, "nine tenths of the cap");

    let got = select(
        &uhd_info(),
        &audio_only_caps(),
        &profile,
        Preferences::default(),
        QUALITY_720P,
        0,
        &judge,
    )
    .expect("preset under the cap");
    let spec = got.target.transcode.expect("video transcode");
    assert_eq!(
        spec.max_bitrate_bps, 4_000_000,
        "the preset is already lower"
    );
}

/// A limit the server cannot convert around is cannot_play, and the message
/// names the limit, not the codec.
#[tokio::test]
async fn select_limit_refusal_names_the_limit() {
    let judge = playable();
    let mut profile = uhd_profile();
    profile.video_limits = vec![VideoLimit {
        max_level: 41,
        ..hevc_limit()
    }];
    let err = select(
        &uhd_info(),
        &test_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect_err("cannot play");
    let Error::CannotPlay(cannot) = err else {
        panic!("err = {err:?}, want CannotPlay");
    };
    assert_eq!(
        cannot.message,
        "This file's video is hevc codec at level 5.1, above what this client decodes, and transcoding is turned off on the server."
    );

    let mut profile = uhd_profile();
    profile.max_bitrate_bps = 20_000_000;
    let err = select(
        &uhd_info(),
        &test_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect_err("cannot play");
    let Error::CannotPlay(cannot) = err else {
        panic!("err = {err:?}, want CannotPlay");
    };
    assert!(
        cannot
            .message
            .contains("bitrate is 40.0 Mbps, over this client's limit of 20.0 Mbps"),
        "{}",
        cannot.message
    );
}

/// Limits apply to direct play too: a file over one is not played as it is.
#[tokio::test]
async fn select_limits_rule_out_direct_play() {
    let judge = vod_like(true, true);
    let mut profile = uhd_profile();
    profile.direct_containers = vec!["matroska".to_string()];
    let fits = select(
        &uhd_info(),
        &audio_only_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("direct");
    assert_eq!(fits.mode, MODE_DIRECT);
    profile.max_bitrate_bps = 20_000_000;
    let over = select(
        &uhd_info(),
        &audio_only_caps(),
        &profile,
        Preferences::default(),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("transcode");
    assert_eq!(over.mode, MODE_TRANSCODE);
    assert_eq!(over.transcode_reason, TRANSCODE_REASON_BITRATE);
}

mod negotiation;

// --- an explicit audio track ---------------------------------------------

/// Two English tracks (E-AC-3 5.1, the default, and AC-3 2.0) and a French
/// AAC track.
fn two_english_tracks() -> MediaInfo {
    let audio = |index, number, codec, language, channels, default| {
        let mut track = track(index, number, TRACK_AUDIO, codec, language);
        track.default = default;
        track.audio = Some(AudioInfo {
            channels,
            ..AudioInfo::default()
        });
        track
    };
    test_info(vec![
        track(0, 1, TRACK_VIDEO, "h264", "und"),
        audio(1, 1, "eac3", "eng", 6, true),
        audio(2, 2, "ac3", "eng", 2, false),
        audio(3, 3, "aac", "fra", 2, false),
        track(4, 1, TRACK_SUBTITLE, "subrip", "eng"),
    ])
}

/// A client that decodes all three audio codecs of [`two_english_tracks`].
fn surround_profile() -> ClientProfile {
    ClientProfile {
        audio_codecs: vec!["aac".to_string(), "ac3".to_string(), "eac3".to_string()],
        ..test_profile()
    }
}

/// Answers every target with its own mode.
fn mode_aware() -> impl Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> {
    |_info, target| {
        let mode = if target.transcode.is_some() || target.audio_transcode.is_some() {
            MODE_TRANSCODE
        } else {
            MODE_REMUX
        };
        Ok(Verdict {
            ok: true,
            mode: mode.to_string(),
            ..Verdict::default()
        })
    }
}

fn pick_audio(track: i64, languages: &[&str]) -> Preferences {
    Preferences {
        audio_languages: languages.iter().map(|l| l.to_string()).collect(),
        audio_track: track,
        ..Preferences::default()
    }
}

/// The track a request names is the one every kind of stream carries, over
/// the request's languages and the server's default language.
#[test]
fn explicit_audio_track_wins_in_every_mode() {
    let defaults = Defaults {
        audio_language: "fra".to_string(),
        ..Defaults::default()
    };
    let judge = mode_aware();
    let cases: Vec<(&str, ClientProfile, &str, &str)> = vec![
        (
            "direct",
            ClientProfile {
                direct_containers: vec!["mkv".to_string()],
                ..surround_profile()
            },
            QUALITY_ORIGINAL,
            MODE_DIRECT,
        ),
        ("remux", surround_profile(), QUALITY_ORIGINAL, MODE_REMUX),
        (
            "transcode",
            surround_profile(),
            QUALITY_720P,
            MODE_TRANSCODE,
        ),
    ];
    for (name, profile, quality, mode) in cases {
        for languages in [&[][..], &["eng"][..], &["fra"][..]] {
            let got = select_with_defaults(
                &two_english_tracks(),
                &transcode_caps(),
                &profile,
                pick_audio(2, languages),
                quality,
                0,
                &judge,
                &defaults,
            )
            .unwrap_or_else(|e| panic!("{name} {languages:?}: {e}"));
            assert_eq!(got.mode, mode, "{name} {languages:?}");
            assert_eq!(got.audio, 2, "{name} {languages:?}");
            assert_eq!(got.target.audio, 2, "{name} {languages:?}");
        }
    }
}

/// The answer for a 4K HEVC file on a client that plays H.264 only, on a server
/// that converts at `speeds` (height, multiple of real time).
fn convert_4k(speeds: &[(i64, f64)], quality: &str, below_height: i64) -> (i64, bool, String) {
    let speed = |height: i64| {
        (speeds.iter().find(|(at, _)| *at == height))
            .map_or(Speed::Unknown, |(_, speed)| Speed::Times(*speed))
    };
    convert_4k_with(&speed, quality, below_height)
}

fn convert_4k_at(speed: &(dyn Fn(i64) -> Speed + Sync)) -> (i64, bool) {
    let (height, lowered, _) = convert_4k_with(speed, "auto", 0);
    (height, lowered)
}

fn convert_4k_with(
    speed: &(dyn Fn(i64) -> Speed + Sync),
    quality: &str,
    below_height: i64,
) -> (i64, bool, String) {
    let mut video = track(0, 1, TRACK_VIDEO, "hevc", "");
    video.video = Some(VideoInfo {
        width: 3840,
        height: 2160,
        ..VideoInfo::default()
    });
    let info = test_info(vec![video, track(1, 2, TRACK_AUDIO, "aac", "eng")]);
    let mut profile = test_profile();
    profile.video_codecs = vec!["h264".to_string()];
    let judge = |_: &MediaInfo, target: &Target| {
        let height = target.transcode.as_ref().map(|t| match t.max_height {
            0 => 2160,
            height => height,
        });
        Ok(Verdict {
            ok: true,
            speed: height.map_or(Speed::Unknown, speed),
            ..Verdict::default()
        })
    };
    let prefs = Preferences {
        below_height,
        ..Preferences::default()
    };
    let quality = parse_quality(quality).expect("a quality");
    let got = select(
        &info,
        &transcode_caps(),
        &profile,
        prefs,
        &quality,
        0,
        &judge,
    )
    .expect("a conversion");
    let height = got.target.transcode.expect("a transcode").max_height;
    (height, got.lowered_for_speed, got.transcode_reason)
}

/// `auto`, the default, takes the largest height the server makes in time. The
/// reason of the conversion stays the client's.
#[test]
fn auto_converts_at_a_height_the_server_makes_in_time() {
    let slow = [(2160, 0.67), (1080, 1.44), (720, 1.7), (480, 1.9)];
    let got = |speeds: &[(i64, f64)], quality: &str, below: i64| {
        let (height, lowered, reason) = convert_4k(speeds, quality, below);
        let preset = quality_presets(quality).is_some();
        let why = if preset {
            "quality"
        } else {
            "codec_unsupported"
        };
        assert_eq!(reason, why);
        (height, lowered)
    };
    assert_eq!(got(&slow, "", 0), (1080, true));
    assert_eq!(got(&slow, "auto", 0), (1080, true));
    // Real time alone leaves nothing for a scene that takes longer.
    assert_eq!(got(&[(2160, 1.1), (1080, 1.9)], "auto", 0), (1080, true));
    assert_eq!(got(&[(2160, 3.0), (1080, 9.0)], "auto", 0), (0, false));
    // A host that is too slow to be timed is slow; one that is only no faster
    // than a speed above the need is unknown.
    let limit = |at_most: f64| {
        convert_4k_at(&|h| match h {
            2160 => Speed::AtMost(at_most),
            _ => Speed::Times(2.0),
        })
    };
    assert_eq!(limit(0.3), (1080, true));
    assert_eq!(limit(1.5), (0, false));
    // Not known, as with a hardware encoder.
    assert_eq!(got(&[], "auto", 0), (0, false));
    // A conversion in software that nothing measured stays at 1080p, and goes
    // down from there when it does not keep up. A pick by hand does not change.
    let not_measured = |quality: &str, below: i64| {
        let (height, lowered, _) = convert_4k_with(&|_| Speed::NotMeasured, quality, below);
        (height, lowered)
    };
    assert_eq!(not_measured("auto", 0), (1080, true));
    assert_eq!(not_measured("auto", 1080), (720, true));
    assert_eq!(not_measured("auto", 720), (480, true));
    assert_eq!(not_measured("original", 0), (0, false));
    let all_slow = [(2160, 0.1), (1080, 0.2), (720, 0.3), (480, 0.4)];
    assert_eq!(got(&all_slow, "auto", 0), (480, true));
    // A pick by hand is what the viewer gets.
    assert_eq!(got(&slow, "original", 0), (0, false));
    assert_eq!(got(&all_slow, "1080p", 0), (1080, false));
}

/// A conversion that did not keep up is followed by a lower one, whatever the
/// server expected.
#[test]
fn auto_goes_below_a_height_that_did_not_keep_up() {
    let below = |quality: &str, height: i64| {
        let (height, lowered, _) = convert_4k(&[], quality, height);
        (height, lowered)
    };
    assert_eq!(below("auto", 2160), (1080, true));
    assert_eq!(below("auto", 1080), (720, true));
    assert_eq!(below("auto", 480), (480, true));
    assert_eq!(below("original", 2160), (0, false));
}

/// Without a track, the language picks the first English track, so the second
/// one is reachable only by its number.
#[test]
fn language_alone_picks_the_first_track_of_it() {
    let got = select(
        &two_english_tracks(),
        &test_caps(),
        &surround_profile(),
        pick_audio(0, &["eng"]),
        QUALITY_ORIGINAL,
        0,
        &playable(),
    )
    .expect("remux");
    assert_eq!((got.audio, got.target.audio), (1, 1));
}

/// The track that plays as it is must do so beside the video. VP8 goes to this
/// client in WebM only, which carries Opus and not AAC.
#[test]
fn the_audio_goes_where_the_video_goes() {
    let caps = moss_vodengine::real::capability_matrix();
    let profile = ClientProfile {
        protocols: vec![PROTOCOL_HLS.to_string(), PROTOCOL_DASH.to_string()],
        packagers: vec![PACKAGER_FMP4.to_string(), PACKAGER_WEBM.to_string()],
        ..ClientProfile::default()
    };
    let surround = |number, codec| Track {
        audio: Some(AudioInfo {
            channels: 6,
            ..AudioInfo::default()
        }),
        ..track(number, number, TRACK_AUDIO, codec, "eng")
    };
    let pick = |video: &str, quality: &str| {
        let info = test_info(vec![
            track(0, 1, TRACK_VIDEO, video, "und"),
            surround(1, "aac"),
            surround(2, "opus"),
        ]);
        let prefs = Preferences::default();
        let judge = vod_like(true, true);
        let got = select(&info, &caps, &profile, prefs, quality, 0, &judge);
        got.map(|selection| selection.audio)
    };
    assert_eq!(pick("vp8", QUALITY_ORIGINAL), Ok(2));
    // H.264 goes into fMP4, where the first track plays.
    assert_eq!(pick("h264", QUALITY_ORIGINAL), Ok(1));
}

/// A film with TrueHD first plays its AC-3 track of the same language as it is,
/// and never its commentary. The languages and the request come first.
#[test]
fn a_track_that_plays_stands_in_for_one_that_does_not() {
    let audio = |number, codec, language, channels, title: &str| {
        let mut track = track(number, number, TRACK_AUDIO, codec, language);
        track.title = title.to_string();
        track.default = number == 1;
        track.audio = Some(AudioInfo {
            channels,
            ..AudioInfo::default()
        });
        track
    };
    let mut caps = transcode_caps();
    for codec in ["aac", "ac3", "eac3"] {
        caps.entries.push(CapabilityEntry {
            target: Target::new(PROTOCOL_HLS, PACKAGER_FMP4),
            codec: codec.to_string(),
            mode: MODE_REMUX.to_string(),
        });
    }
    let picked = |tracks: &[Track], prefs, profile: &ClientProfile| {
        let mut all = vec![track(0, 1, TRACK_VIDEO, "h264", "und")];
        all.extend(tracks.to_vec());
        let quality = QUALITY_ORIGINAL;
        select(
            &test_info(all),
            &caps,
            profile,
            prefs,
            quality,
            0,
            &mode_aware(),
        )
        .expect("a stream")
        .audio
    };
    let film = [
        audio(1, "truehd", "eng", 8, "TrueHD Atmos 7.1"),
        audio(2, "ac3", "eng", 2, "Commentary with the director"),
        audio(3, "aac", "eng", 2, "Stereo"),
        audio(4, "ac3", "eng", 6, "Surround 5.1"),
        audio(5, "eac3", "fra", 6, ""),
    ];
    let profile = surround_profile();
    assert_eq!(picked(&film, pick_audio(0, &[]), &profile), 4);
    assert_eq!(picked(&film, pick_audio(0, &["eng"]), &profile), 4);
    assert_eq!(picked(&film, pick_audio(0, &["fra"]), &profile), 5);
    // The one the request names, and one the client decodes itself.
    assert_eq!(picked(&film, pick_audio(1, &[]), &profile), 1);
    let direct = ClientProfile {
        audio_codecs: vec!["truehd".to_string(), "ac3".to_string()],
        direct_containers: vec!["mkv".to_string()],
        ..surround_profile()
    };
    assert_eq!(picked(&film, pick_audio(0, &[]), &direct), 1);
    // No track of the language plays, or only a commentary does.
    assert_eq!(picked(&film[..2], pick_audio(0, &[]), &profile), 1);
    // A stereo track without a clear title can be the commentary: the film's
    // own sound is converted.
    for (main, title) in [(6, ""), (6, "Kommentar"), (2, "Comentario"), (1, "")] {
        let film = [
            audio(1, "dts", "eng", main, ""),
            audio(2, "ac3", "eng", 2, title),
        ];
        assert_eq!(picked(&film, pick_audio(0, &[]), &profile), 1, "{title}");
    }
    // Two tracks without a language can be two languages.
    let unknown = [audio(1, "dts", "und", 6, ""), audio(2, "ac3", "und", 6, "")];
    assert_eq!(picked(&unknown, pick_audio(0, &[]), &profile), 1);
}

/// The profile is checked against the track the request names, not the one
/// the language would pick: an AC-3 track for an AAC-only client is converted
/// alone, though the default track is AAC.
#[test]
fn explicit_audio_track_is_checked_against_the_profile() {
    let mut info = two_english_tracks();
    info.tracks.retain(|t| t.codec_name != "eac3");
    info.tracks
        .iter_mut()
        .filter(|t| t.track_type == TRACK_AUDIO)
        .for_each(|t| t.number -= 1);
    // Now: 1 = AC-3 2.0 English, 2 = AAC French. Make the AAC track the default.
    info.tracks
        .iter_mut()
        .for_each(|t| t.default = t.codec_name == "aac");
    let profile = ClientProfile {
        protocols: vec![PROTOCOL_HLS.to_string()],
        packagers: vec![PACKAGER_FMP4.to_string()],
        audio_codecs: vec!["aac".to_string()],
        ..test_profile()
    };
    let judge = mode_aware();
    let plain = select(
        &info,
        &audio_only_caps(),
        &profile,
        pick_audio(0, &[]),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("remux");
    assert_eq!((plain.mode.as_str(), plain.audio), (MODE_REMUX, 2));
    let got = select(
        &info,
        &audio_only_caps(),
        &profile,
        pick_audio(1, &[]),
        QUALITY_ORIGINAL,
        0,
        &judge,
    )
    .expect("audio-only transcode");
    assert_eq!(got.mode, MODE_TRANSCODE);
    assert_eq!((got.audio, got.target.audio), (1, 1));
    assert!(got.target.transcode.is_none(), "the video stays a remux");
    assert_eq!(
        got.target
            .audio_transcode
            .as_ref()
            .map(|a| a.codec.as_str()),
        Some("aac")
    );
}

/// A number that is not an audio track of the file is a request error, also
/// when another kind of track has that number.
#[test]
fn unknown_audio_track_is_invalid_audio() {
    let mut info = two_english_tracks();
    info.tracks
        .push(track(5, 4, TRACK_SUBTITLE, "subrip", "fra"));
    for number in [4, 9] {
        let err = select(
            &info,
            &test_caps(),
            &surround_profile(),
            pick_audio(number, &[]),
            QUALITY_ORIGINAL,
            0,
            &playable(),
        )
        .expect_err("invalid");
        assert!(matches!(err, Error::InvalidAudio(_)), "{number}: {err:?}");
    }
}

/// A new picture is no reason to convert a sound the client plays.
#[test]
fn a_video_transcode_keeps_the_audio_the_client_plays() {
    let mut caps = transcode_caps();
    caps.entries.push(CapabilityEntry {
        target: Target::new(PROTOCOL_HLS, PACKAGER_FMP4),
        codec: "eac3".to_string(),
        mode: MODE_REMUX.to_string(),
    });
    let choose = |codec: &str, bitrate_bps, quality: &str, profile: &ClientProfile| {
        let mut audio = track(1, 1, TRACK_AUDIO, codec, "eng");
        audio.bitrate_bps = bitrate_bps;
        let info = test_info(vec![track(0, 1, TRACK_VIDEO, "h264", "und"), audio]);
        let prefs = Preferences::default();
        let target = select(&info, &caps, profile, prefs, quality, 0, &mode_aware())
            .expect("a stream")
            .target;
        let spec = target.transcode.as_ref().expect("a transcode").clone();
        (
            target.audio_transcode.map(|a| a.codec),
            spec.max_bitrate_bps,
        )
    };
    let copy = Some("copy".to_string());
    let profile = surround_profile();
    let caps_at = |max_bitrate_bps| ClientProfile {
        max_bitrate_bps,
        ..surround_profile()
    };
    assert_eq!(
        choose("eac3", 640_000, QUALITY_720P, &profile),
        (copy.clone(), 4_000_000)
    );
    // More than a quarter of the preset, a codec outside the profile, and a
    // bitrate nobody knows.
    assert_eq!(choose("eac3", 640_000, QUALITY_480P, &profile).0, None);
    assert_eq!(choose("dts", 640_000, QUALITY_720P, &profile).0, None);
    assert_eq!(choose("eac3", 0, QUALITY_720P, &profile).0, None);
    // The client's cap is for the whole stream: the video makes room.
    assert_eq!(
        choose("eac3", 640_000, QUALITY_720P, &caps_at(4_000_000)),
        (copy, 3_024_000)
    );
    // MPEG-TS has the audio in the video's segments.
    let mut mpegts = surround_profile();
    mpegts.packagers = vec![PACKAGER_MPEGTS.to_string()];
    assert_eq!(choose("eac3", 640_000, QUALITY_720P, &mpegts).0, None);
}

/// Surround audio that must be converted becomes E-AC-3 for a client that names
/// it, with and without a new picture. Every other client gets what it got.
#[test]
fn surround_is_converted_to_eac3_for_a_client_that_names_it() {
    let mut caps = transcode_caps();
    caps.transcode.as_mut().expect("transcode").audio_only =
        vec!["aac".to_string(), "eac3".to_string()];
    let choose = |caps: &Capabilities, channels, quality: &str, profile: &ClientProfile| {
        let mut audio = track(1, 1, TRACK_AUDIO, "dts", "eng");
        audio.audio = Some(AudioInfo {
            channels,
            ..AudioInfo::default()
        });
        let info = test_info(vec![track(0, 1, TRACK_VIDEO, "h264", "und"), audio]);
        let prefs = Preferences::default();
        let judge = vod_like(true, true);
        let got = select(&info, caps, profile, prefs, quality, 0, &judge).expect("a stream");
        got.target
            .audio_transcode
            .map(|a| (a.codec, a.channels, a.bitrate_bps))
    };
    let eac3 = |channels, bitrate| Some(("eac3".to_string(), channels, bitrate));
    let aac = |channels, bitrate| Some(("aac".to_string(), channels, bitrate));
    let surround = uhd_profile();
    for quality in [QUALITY_ORIGINAL, QUALITY_720P] {
        assert_eq!(choose(&caps, 8, quality, &surround), eac3(6, 640_000));
        assert_eq!(choose(&caps, 5, quality, &surround), eac3(5, 448_000));
    }
    // Stereo gains nothing from it.
    assert_eq!(
        choose(&caps, 2, QUALITY_ORIGINAL, &surround),
        aac(2, 128_000)
    );
    assert_eq!(choose(&caps, 2, QUALITY_720P, &surround), None);
    // More than a quarter of the preset.
    assert_eq!(choose(&caps, 6, QUALITY_480P, &surround), None);
    // A client with only AAC, one that names nothing, one with a stereo limit,
    // and a server without the encoder.
    let named = |codecs: &[&str]| ClientProfile {
        audio_codecs: codecs.iter().map(|c| c.to_string()).collect(),
        ..uhd_profile()
    };
    let mut stereo = uhd_profile();
    stereo.audio_limits = vec![AudioLimit {
        codec: "eac3".to_string(),
        max_channels: 2,
    }];
    let without = audio_only_caps();
    for (caps, profile) in [
        (&caps, named(&["aac"])),
        (&caps, stereo),
        (&without, uhd_profile()),
    ] {
        assert_eq!(choose(caps, 6, QUALITY_ORIGINAL, &profile), aac(6, 384_000));
        assert_eq!(choose(caps, 6, QUALITY_720P, &profile), None);
    }
    assert_eq!(choose(&caps, 6, QUALITY_720P, &named(&[])), None);
    // E-AC-3 needs no AAC beside it.
    assert_eq!(
        choose(&caps, 6, QUALITY_ORIGINAL, &named(&["eac3"])),
        eac3(6, 640_000)
    );
}

/// Apple's players show no picture for a file whose HEVC entry is `hev1`. A
/// profile says so by listing `hvc1` alone, and gets a remux, which vod names
/// `hvc1`.
#[test]
fn an_hev1_file_is_not_a_direct_play_for_an_hvc1_client() {
    let mode = |codec: &str, listed: &[&str]| {
        let mut video = track(0, 1, TRACK_VIDEO, "hevc", "und");
        video.codec = codec.to_string();
        let mut info = test_info(vec![video, track(1, 1, TRACK_AUDIO, "aac", "und")]);
        info.container = "mp4".to_string();
        let profile = ClientProfile {
            video_codecs: listed.iter().map(|s| s.to_string()).collect(),
            direct_containers: vec!["mp4".to_string()],
            ..surround_profile()
        };
        let mut caps = transcode_caps();
        for codec in ["hevc", "aac"] {
            caps.entries.push(CapabilityEntry {
                target: Target::new(PROTOCOL_HLS, PACKAGER_FMP4),
                codec: codec.to_string(),
                mode: MODE_REMUX.to_string(),
            });
        }
        select(
            &info,
            &caps,
            &profile,
            Preferences::default(),
            QUALITY_ORIGINAL,
            0,
            &mode_aware(),
        )
        .expect("a stream")
        .mode
    };
    assert_eq!(mode("hev1.1.6.L93.B0", &["h264", "hvc1"]), MODE_REMUX);
    assert_eq!(mode("hvc1.1.6.L93.B0", &["h264", "hvc1"]), MODE_DIRECT);
    for listed in [&["hevc"][..], &["hvc1", "hev1"], &[]] {
        assert_eq!(mode("hev1.1.6.L93.B0", listed), MODE_DIRECT, "{listed:?}");
    }
}

/// Apple's players have MP3 in MPEG-TS and not in fMP4, which their profile says
/// with its MPEG-TS name. HEVC needs fMP4, so there the MP3 is converted and the
/// video is not.
#[test]
fn mp3_goes_in_mpegts_to_a_client_that_has_it_only_there() {
    let mut caps = transcode_caps();
    caps.transcode.as_mut().expect("transcoding").audio_only = vec!["aac".to_string()];
    let ts = ["h264", "mp3"].map(|c| (PACKAGER_MPEGTS, c));
    let fmp4 = ["h264", "hevc", "mp3"].map(|c| (PACKAGER_FMP4, c));
    for (packager, codec) in ts.into_iter().chain(fmp4) {
        caps.entries.push(CapabilityEntry {
            target: Target::new(PROTOCOL_HLS, packager),
            codec: codec.to_string(),
            mode: MODE_REMUX.to_string(),
        });
    }
    let target = |video: &str, mp3: &str| {
        let info = test_info(vec![
            track(0, 1, TRACK_VIDEO, video, "und"),
            track(1, 1, TRACK_AUDIO, "mp3", "und"),
        ]);
        let profile = ClientProfile {
            packagers: vec![PACKAGER_MPEGTS.to_string(), PACKAGER_FMP4.to_string()],
            video_codecs: vec!["h264".to_string(), "hevc".to_string()],
            audio_codecs: vec!["aac".to_string(), mp3.to_string()],
            ..surround_profile()
        };
        let serves = |info: &MediaInfo, target: &Target| {
            let known = |t: &Track| {
                target.audio_transcode.is_some() && t.track_type == TRACK_AUDIO
                    || caps.entries.iter().any(|entry| {
                        entry.target.packager == target.packager && entry.codec == t.codec_name
                    })
            };
            Ok(Verdict {
                ok: info.tracks.iter().all(known),
                ..Verdict::default()
            })
        };
        let target = select(
            &info,
            &caps,
            &profile,
            Preferences::default(),
            QUALITY_ORIGINAL,
            0,
            &serves,
        )
        .expect("a stream")
        .target;
        assert!(target.transcode.is_none(), "{video} is converted");
        (target.packager, target.audio_transcode.is_some())
    };
    let (ts, fmp4) = (PACKAGER_MPEGTS.to_string(), PACKAGER_FMP4.to_string());
    assert_eq!(target("h264", "mp4a.40.34"), (ts, false));
    assert_eq!(target("hevc", "mp4a.40.34"), (fmp4.clone(), true));
    assert_eq!(target("hevc", "mp3"), (fmp4.clone(), false));
    assert_eq!(target("h264", "mp3"), (fmp4, false));
}

/// Apple's players are silent with MP3 in a file too, not only in fMP4. A profile
/// that lists MP3 under its MPEG-TS name alone gets the MP3 in MPEG-TS.
#[test]
fn mp3_in_a_file_is_not_a_direct_play_for_a_client_that_has_it_in_mpegts_only() {
    let mut caps = transcode_caps();
    for codec in ["h264", "mp3", "aac"] {
        caps.entries.push(CapabilityEntry {
            target: Target::new(PROTOCOL_HLS, PACKAGER_MPEGTS),
            codec: codec.to_string(),
            mode: MODE_REMUX.to_string(),
        });
    }
    let answer = |container: &str, codec: &str, listed: &[&str]| {
        let mut info = test_info(vec![
            track(0, 1, TRACK_VIDEO, "h264", "und"),
            track(1, 1, TRACK_AUDIO, codec, "und"),
        ]);
        info.container = container.to_string();
        let profile = ClientProfile {
            packagers: vec![PACKAGER_MPEGTS.to_string()],
            audio_codecs: listed.iter().map(|s| s.to_string()).collect(),
            direct_containers: vec!["mp4".to_string(), "matroska".to_string()],
            ..surround_profile()
        };
        let got = select(
            &info,
            &caps,
            &profile,
            Preferences::default(),
            QUALITY_ORIGINAL,
            0,
            &mode_aware(),
        )
        .expect("a stream");
        (got.mode, got.target.packager)
    };
    let direct = (MODE_DIRECT.to_string(), String::new());
    let mpegts = (MODE_REMUX.to_string(), PACKAGER_MPEGTS.to_string());
    for container in ["mp4", "matroska"] {
        let answer = |codec, listed| answer(container, codec, listed);
        assert_eq!(answer("mp3", &["aac", "mp4a.40.34"]), mpegts, "{container}");
        assert_eq!(answer("aac", &["aac", "mp4a.40.34"]), direct, "{container}");
        for listed in [&["aac", "mp3"][..], &["mp4a.6b", "mp4a.40.34"], &[]] {
            assert_eq!(answer("mp3", listed), direct, "{container} {listed:?}");
        }
    }
}

/// A smaller HDR picture stays HDR for a client that shows it, when the server
/// has the encoder. Every other case is the H.264 it was.
#[test]
fn a_converted_hdr_picture_stays_hdr() {
    let mut caps = transcode_caps();
    let section = caps.transcode.as_mut().expect("transcode");
    section.video_codecs.push("hevc10".to_string());
    let info = |hdr: &str| {
        let mut video = track(0, 1, TRACK_VIDEO, "hevc", "und");
        video.codec = "hvc1.2.4.L153.B0".to_string();
        video.video = Some(VideoInfo {
            width: 3840,
            height: 2160,
            hdr: hdr.to_string(),
            ..VideoInfo::default()
        });
        test_info(vec![video, track(1, 1, TRACK_AUDIO, "aac", "eng")])
    };
    let choose = |caps: &Capabilities, hdr: &str, burn: i64, profile: &ClientProfile| {
        let mut info = info(hdr);
        let mut subtitle = track(2, 1, TRACK_SUBTITLE, "hdmv_pgs_subtitle", "eng");
        subtitle.subtitle_format = "pgs".to_string();
        info.tracks.push(subtitle);
        let prefs = Preferences::default();
        let judge = vod_like(true, true);
        let got = select(&info, caps, profile, prefs, QUALITY_1080P, burn, &judge);
        let target = got.expect("a stream").target;
        let codec = target.transcode.expect("a transcode").video_codec;
        (target.packager, codec)
    };
    let kept = (PACKAGER_FMP4.to_string(), "hevc10".to_string());
    let mapped = (PACKAGER_FMP4.to_string(), "h264".to_string());
    let limited = |limit: VideoLimit| ClientProfile {
        video_limits: vec![limit],
        ..uhd_profile()
    };
    assert_eq!(choose(&caps, "hdr10", 0, &uhd_profile()), kept);
    assert_eq!(choose(&caps, "hlg", 0, &uhd_profile()), kept);
    let sdr = "";
    for hdr in [sdr, "dolby_vision"] {
        assert_eq!(choose(&caps, hdr, 0, &uhd_profile()), mapped, "{hdr:?}");
    }
    assert_eq!(choose(&caps, "hdr10", 1, &uhd_profile()), mapped, "burn-in");
    assert_eq!(
        choose(&transcode_caps(), "hdr10", 0, &uhd_profile()),
        mapped,
        "no encoder"
    );
    // The size of the output counts, not that of the source: 1080p is level 4.1.
    let level = |max_level| VideoLimit {
        max_level,
        ..hevc_limit()
    };
    assert_eq!(choose(&caps, "hdr10", 0, &limited(level(41))), kept);
    assert_eq!(choose(&caps, "hdr10", 0, &limited(level(40))), mapped);
    let sdr_only = VideoLimit {
        hdr: Some(Vec::new()),
        ..hevc_limit()
    };
    assert_eq!(choose(&caps, "hdr10", 0, &limited(sdr_only)), mapped);
    let no_hevc = ClientProfile {
        video_codecs: vec!["h264".to_string()],
        ..uhd_profile()
    };
    assert_eq!(choose(&caps, "hdr10", 0, &no_hevc), mapped);
}

/// The answer names what is wrong with each track, not only the first thing
/// found. `transcode_reason` stays the one it was.
#[test]
fn every_reason_for_a_transcode_is_named() {
    let mut video = track(0, 1, TRACK_VIDEO, "hevc", "und");
    video.codec = "hvc1.2.4.L153.B0".to_string();
    video.video = Some(VideoInfo {
        width: 3840,
        height: 2160,
        hdr: "hdr10".to_string(),
        ..VideoInfo::default()
    });
    let with_audio = |codec: &str| {
        let audio = track(1, 1, TRACK_AUDIO, codec, "eng");
        test_info(vec![video.clone(), audio])
    };
    let caps = audio_only_caps();
    let reasons = |info: &MediaInfo, profile: &ClientProfile, quality: &str| {
        let judge = vod_like(true, true);
        let prefs = Preferences::default();
        let got = select(info, &caps, profile, prefs, quality, 0, &judge).expect("a stream");
        let all: Vec<String> = got
            .transcode_reasons
            .iter()
            .map(|r| format!("{} {}", r.track_type, r.reason))
            .collect();
        (got.transcode_reason, all.join(", "))
    };
    let sdr = ClientProfile {
        video_limits: vec![VideoLimit {
            hdr: Some(Vec::new()),
            ..hevc_limit()
        }],
        ..uhd_profile()
    };
    let small = ClientProfile {
        max_width: 1920,
        max_height: 1080,
        ..sdr.clone()
    };
    let (dts, aac) = (with_audio("dts"), with_audio("aac"));
    let codec = "audio codec_unsupported";
    for (info, profile, quality, first, all) in [
        (
            &dts,
            &sdr,
            QUALITY_ORIGINAL,
            "codec_unsupported",
            format!("video hdr, {codec}"),
        ),
        (&aac, &sdr, QUALITY_ORIGINAL, "hdr", "video hdr".to_string()),
        (
            &aac,
            &small,
            QUALITY_ORIGINAL,
            "resolution",
            "video resolution, video hdr".to_string(),
        ),
        (
            &dts,
            &uhd_profile(),
            QUALITY_ORIGINAL,
            "codec_unsupported",
            codec.to_string(),
        ),
        (
            &dts,
            &uhd_profile(),
            QUALITY_720P,
            "quality",
            format!("video quality, {codec}"),
        ),
        (&aac, &uhd_profile(), QUALITY_ORIGINAL, "", String::new()),
    ] {
        assert_eq!(reasons(info, profile, quality), (first.to_string(), all));
    }
}

// --- the original language ----------------------------------------------

/// The sound that `tracks` (language, title, marked as default) start with.
fn sound_of(original: &str, wanted: &str, tracks: &[(&str, &str, bool)]) -> i64 {
    let tracks: Vec<Track> = tracks
        .iter()
        .zip(1..)
        .map(|(&(language, title, default), number)| Track {
            title: title.to_string(),
            default,
            ..track(number, number, TRACK_AUDIO, "aac", language)
        })
        .collect();
    let wanted: Vec<String> = wanted.split_whitespace().map(str::to_string).collect();
    super::choose_audio(&tracks, &wanted, original, true)
}

#[test]
fn the_original_language_comes_before_the_files_own_mark() {
    // Casablanca as it lies on a disc: the Turkish dub is first and marked.
    let casablanca = [("tur", "", true), ("eng", "", false)];
    assert_eq!(sound_of("en", "", &casablanca), 2);
    assert_eq!(
        sound_of("en", "tr", &casablanca),
        1,
        "a chosen language wins"
    );
    assert_eq!(
        sound_of("en", "de", &casablanca),
        2,
        "a chosen one it lacks"
    );
    assert_eq!(sound_of("fr", "", &casablanca), 1, "not in the file");
    assert_eq!(sound_of("", "", &casablanca), 1, "not known");
    assert_eq!(
        sound_of("en", "", &[("tur", "", false), ("und", "", true)]),
        2
    );
}

#[test]
fn a_language_counts_with_its_regions_and_other_codes() {
    for (original, language) in [
        ("pt", "pt-BR"),
        ("es", "es-419"),
        ("de", "ger"),
        ("cn", "chi"),
        ("cn", "yue"),
        ("zh", "cmn"),
        ("no", "nob"),
    ] {
        let tracks = [("eng", "", true), (language, "", false)];
        assert_eq!(sound_of(original, "", &tracks), 2, "{original} {language}");
    }
    // Cantonese before Mandarin when the file has both.
    assert_eq!(
        sound_of("cn", "", &[("chi", "", true), ("yue", "", false)]),
        2
    );
    // Of two in the language, the marked one.
    let two = [
        ("jpn", "Stereo", false),
        ("eng", "", false),
        ("jpn", "5.1", true),
    ];
    assert_eq!(sound_of("ja", "", &two), 3);
}

#[test]
fn a_special_track_never_wins() {
    for title in [
        "Commentary by the director",
        "Audiokommentar",
        "Comentarios",
        "Audio Description",
        "Audiodeskription",
        "English AD",
        "Isolated Score",
        "Music and Effects",
        "For the visually impaired",
        "Karaoke",
    ] {
        let marked = [("eng", title, true), ("eng", "Surround", false)];
        assert_eq!(sound_of("en", "", &marked), 2, "{title}: original");
        assert_eq!(sound_of("", "en", &marked), 2, "{title}: chosen");
        assert_eq!(sound_of("", "", &marked), 2, "{title}: the file's mark");
        // The only one in that language is not the film's sound.
        let dub = [("eng", title, false), ("ger", "", true)];
        assert_eq!(sound_of("en", "", &dub), 2, "{title}: only a special one");
        assert_eq!(
            sound_of("en", "", &[("eng", title, false)]),
            1,
            "{title}: alone"
        );
    }
    // Ordinary titles are not special.
    for title in ["DTS-HD MA 5.1", "Loaded Weapon", "Surround"] {
        let tracks = [("tur", "", true), ("eng", title, false)];
        assert_eq!(sound_of("en", "", &tracks), 2, "{title}");
    }
}

#[test]
fn foreign_only_follows_the_sound_that_was_chosen() {
    let info = {
        let mut info = defaults_info();
        info.tracks.retain(|t| t.track_type != TRACK_AUDIO);
        let mut dub = track(1, 1, TRACK_AUDIO, "aac", "eng");
        dub.default = true;
        info.tracks.push(dub);
        info.tracks.push(track(2, 2, TRACK_AUDIO, "aac", "jpn"));
        info
    };
    let defaults = |original: &str| Defaults {
        original_language: original.to_string(),
        subtitle_mode: "foreign_only".to_string(),
        subtitle_language: "eng".to_string(),
        ..Defaults::default()
    };
    let japanese = select_with_defaults_ok(&info, Preferences::default(), &defaults("ja"));
    assert_eq!(
        (japanese.audio, japanese.subtitle),
        (2, 1),
        "a Japanese film"
    );
    let english = select_with_defaults_ok(&info, Preferences::default(), &defaults("en"));
    assert_eq!((english.audio, english.subtitle), (1, 0), "an English film");
}
