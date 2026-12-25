//! Ports of capabilities_test.go (stage 5): the matrix, CanServe's table rules
//! and the handler conformance crawl.
use super::capability::*;
use super::types::*;
use crate::verr;

/// documentedMatrix is audit §5.2, sorted the way `capability_matrix` renders it.
/// Transcribed by hand from the confirmed Packager mapping, not generated from
/// the code, so a table edit has to be argued in two places.
fn documented_matrix() -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    vec![
        (
            PROTOCOL_DASH,
            PACKAGER_FMP4,
            vec![
                "aac", "ac3", "ass", "dts", "eac3", "flac", "h264", "hevc", "mov_text", "mp3",
                "srt", "ssa", "webvtt",
            ],
        ),
        (
            PROTOCOL_DASH,
            PACKAGER_WEBM,
            vec![
                "ass", "av1", "mov_text", "opus", "srt", "ssa", "vorbis", "vp8", "vp9", "webvtt",
            ],
        ),
        (
            PROTOCOL_HLS,
            PACKAGER_FMP4,
            vec![
                "aac", "ac3", "alac", "ass", "av1", "dts", "eac3", "flac", "h264", "hevc",
                "mov_text", "mp3", "opus", "srt", "ssa", "vp9", "webvtt",
            ],
        ),
        (
            PROTOCOL_HLS,
            PACKAGER_MPEGTS,
            vec![
                "aac", "ac3", "ass", "dts", "eac3", "h264", "mov_text", "mp3", "srt", "ssa",
                "webvtt",
            ],
        ),
    ]
}

#[test]
fn capabilities_golden() {
    let mut text = serde_json::to_string_pretty(&capability_matrix()).unwrap();
    text.push('\n');
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/capabilities.json");
    let want = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!("golden {} missing: {error}", path.display());
    });
    assert_eq!(text, want, "golden {} differs", path.display());
}

fn track(index: i64, number: i64, typ: &str, codec: &str) -> Track {
    Track {
        index,
        number,
        track_type: typ.into(),
        codec_name: codec.into(),
        ..Default::default()
    }
}

fn webvtt_track(index: i64, number: i64, codec: &str, format: &str) -> Track {
    Track {
        subtitle_format: format.into(),
        ..track(index, number, TRACK_SUBTITLE, codec)
    }
}

// Transcode verdicts (plan §4.4). The corpus rows use the real Probe output;
// the synthetic rows build the cases the corpus does not have.

#[derive(Clone, Copy)]
struct WantTrackVerdict {
    served: bool,
    reason: &'static str,
    mode: &'static str,
    burn_in: bool,
}

struct TranscodeCase {
    name: &'static str,
    info: MediaInfo,
    target: Target,
    /// Some(want): CanServe fails with an error wrapping `want` ("" = any).
    err: Option<&'static str>,
    ok: bool,
    tracks: Vec<WantTrackVerdict>,
}

const fn v(
    served: bool,
    reason: &'static str,
    mode: &'static str,
    burn_in: bool,
) -> WantTrackVerdict {
    WantTrackVerdict {
        served,
        reason,
        mode,
        burn_in,
    }
}

fn transcode_target(spec: TranscodeSpec) -> Target {
    Target {
        protocol: PROTOCOL_HLS.into(),
        packager: PACKAGER_MPEGTS.into(),
        transcode: Some(spec),
        ..Default::default()
    }
}

fn with_selection(mut target: Target, video: i64, audio: i64, subtitle: i64, only: bool) -> Target {
    target.video = video;
    target.audio = audio;
    target.subtitle = subtitle;
    target.only_selected = only;
    target
}

fn synthetic_pgs() -> MediaInfo {
    MediaInfo {
        container: "matroska".into(),
        tracks: vec![
            Track {
                video: Some(VideoInfo {
                    width: 1920,
                    height: 1080,
                    ..Default::default()
                }),
                default: true,
                ..track(0, 1, TRACK_VIDEO, "h264")
            },
            Track {
                default: true,
                ..track(1, 1, TRACK_AUDIO, "aac")
            },
            webvtt_track(2, 1, "hdmv_pgs_subtitle", "pgs"),
            webvtt_track(3, 2, "webvtt", "webvtt"),
            webvtt_track(4, 3, "hdmv_pgs_subtitle", "pgs"),
        ],
        ..Default::default()
    }
}

fn synthetic_hdr() -> MediaInfo {
    MediaInfo {
        container: "matroska".into(),
        tracks: vec![
            Track {
                video: Some(VideoInfo {
                    width: 3840,
                    height: 2160,
                    hdr: "hdr10".into(),
                    ..Default::default()
                }),
                default: true,
                ..track(0, 1, TRACK_VIDEO, "hevc")
            },
            Track {
                default: true,
                ..track(1, 1, TRACK_AUDIO, "aac")
            },
        ],
        ..Default::default()
    }
}

/// The picture a Dolby Vision decoder alone shows right needs a chain that
/// applies its RPU: one that converts HDR10 only is not enough, and one that
/// does is not needed for a compatible base layer.
#[test]
fn dolby_vision_needs_its_own_tone_mapping() {
    let mut info = synthetic_hdr();
    let target = with_selection(
        transcode_target(TranscodeSpec {
            video_codec: "h264".into(),
            ..Default::default()
        }),
        1,
        1,
        0,
        true,
    );
    for (format, hdr, dolby_vision, want) in [
        ("hdr10", true, false, true),
        ("hdr10", false, true, false),
        ("dolby_vision", true, false, false),
        ("dolby_vision", false, true, true),
        ("", false, false, true),
    ] {
        info.tracks[0].video.as_mut().unwrap().hdr = format.into();
        let tone_map = ToneMapping { hdr, dolby_vision };
        let verdict = can_serve_with(&info, &target, true, tone_map, None).unwrap();
        assert_eq!(verdict.ok, want, "{format:?} with {tone_map:?}");
    }
}

/// 10-bit HEVC keeps HDR10 and HLG, so it needs no tone-map chain for them. A
/// Dolby Vision picture alone has neither to keep.
#[test]
fn an_output_that_keeps_hdr_needs_no_tone_mapping() {
    let mut info = synthetic_hdr();
    let mut target = with_selection(
        transcode_target(TranscodeSpec {
            video_codec: "hevc10".into(),
            ..Default::default()
        }),
        1,
        1,
        0,
        true,
    );
    target.packager = PACKAGER_FMP4.into();
    for (format, chains, want) in [
        ("hdr10", false, true),
        ("hlg", false, true),
        ("dolby_vision", true, false),
    ] {
        info.tracks[0].video.as_mut().unwrap().hdr = format.into();
        let tone_map = ToneMapping {
            hdr: chains,
            dolby_vision: chains,
        };
        let verdict = can_serve_with(&info, &target, true, tone_map, None).unwrap();
        assert_eq!(verdict.ok, want, "{format:?}");
    }
}

fn synthetic_video(codec: &str) -> MediaInfo {
    MediaInfo {
        container: "matroska".into(),
        tracks: vec![
            Track {
                video: Some(VideoInfo {
                    width: 640,
                    height: 480,
                    ..Default::default()
                }),
                default: true,
                ..track(0, 1, TRACK_VIDEO, codec)
            },
            Track {
                default: true,
                ..track(1, 1, TRACK_AUDIO, "aac")
            },
        ],
        ..Default::default()
    }
}

/// Unlike the newer codecs, the older ones are not required of an ffmpeg: one
/// without the decoder refuses just those files.
#[test]
fn an_old_codec_needs_its_decoder() {
    let spec = TranscodeSpec {
        video_codec: "h264".into(),
        ..Default::default()
    };
    let target = with_selection(transcode_target(spec), 1, 1, 0, true);
    let converts = |codec: &str, decoders: &[&str]| {
        let ff = crate::transcode::ffargs::Info {
            decoders: decoders.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        };
        let info = synthetic_video(codec);
        can_serve_with(&info, &target, true, ToneMapping::default(), Some(&ff))
            .unwrap()
            .ok
    };
    for codec in ["mpeg2video", "mpeg4", "vc1"] {
        assert!(converts(codec, &[codec, "aac"]), "{codec}");
        assert!(!converts(codec, &["aac"]), "{codec}");
    }
}

/// The corpus files the transcode rows pin. They are skipped without a corpus.
fn corpus_info(name: &str) -> Option<MediaInfo> {
    let corpus = std::env::var_os("VOD_TEST_CORPUS")?;
    let engine = crate::httpx::Engine::new(
        std::sync::Arc::new(crate::source::DirSource::new(
            corpus.to_string_lossy().into_owned(),
        )),
        4000,
    )
    .unwrap();
    let (asset, version) = engine
        .probe_asset(&crate::context::Context::background(), name)
        .unwrap_or_else(|error| panic!("ProbeAsset({name}): {error}"));
    Some(super::probe::media_info_from_asset(&asset, &version))
}

fn transcode_cases() -> Vec<TranscodeCase> {
    let h264 = TranscodeSpec {
        video_codec: "h264".into(),
        max_height: 720,
        max_bitrate_bps: 3_000_000,
        burn_subtitle: 0,
    };
    let (Some(avc_aac), Some(hevc_aac), Some(avc_ac3), Some(vp9_opus), Some(subs)) = (
        corpus_info("avc_aac.mp4"),
        corpus_info("hevc_aac.mp4"),
        corpus_info("avc_ac3.mp4"),
        corpus_info("vp9_opus.mp4"),
        corpus_info("avc_aac_subs.mkv"),
    ) else {
        return Vec::new();
    };
    let ok = v(true, "", MODE_TRANSCODE, false);
    let remux = v(true, "", MODE_REMUX, false);
    let image_out = v(false, REASON_SUBTITLE_IMAGE_BASED, "", false);
    let burn = v(true, "", MODE_TRANSCODE, true);
    let burn_refused = v(false, REASON_BURN_IN_UNSUPPORTED, "", false);

    vec![
        TranscodeCase {
            name: "avc_aac video and audio",
            info: avc_aac.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "avc_aac no audio is an explicit choice",
            info: avc_aac.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 0, 0, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(false, REASON_NOT_SELECTED, "", false),
            ],
        },
        TranscodeCase {
            name: "avc_aac OnlySelected false keeps the selection and the rest is not in scope",
            info: avc_aac.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, false),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "hevc_aac: hevc input is decodable",
            info: hevc_aac.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "avc_ac3: ac3 audio is transcoded to aac",
            info: avc_ac3.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "vp9_opus: vp9 input is decodable",
            info: vp9_opus.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "avc_aac_subs text subtitle keeps the remux rule",
            info: subs.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 3, true),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_REMUX, false),
                v(true, "", MODE_REMUX, false),
                v(true, "", MODE_REMUX, false),
            ],
        },
        TranscodeCase {
            name: "avc_aac_subs OnlySelected false keeps every text subtitle in scope",
            info: subs.clone(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, false),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_REMUX, false),
                v(true, "", MODE_REMUX, false),
                v(true, "", MODE_REMUX, false),
            ],
        },
        TranscodeCase {
            name: "avc_aac_subs burning a text subtitle is refused",
            info: subs,
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    burn_subtitle: 2,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: None,
            ok: false,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_REMUX, false),
                burn_refused,
                v(true, "", MODE_REMUX, false),
            ],
        },
        TranscodeCase {
            name: "pgs burn-in with OnlySelected: other image subtitle is not in scope",
            info: synthetic_pgs(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    max_height: 720,
                    burn_subtitle: 1,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                burn,
                remux,
                image_out,
            ],
        },
        TranscodeCase {
            name: "pgs burn-in with OnlySelected false: the webvtt track is in scope and served",
            info: synthetic_pgs(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    burn_subtitle: 3,
                    ..Default::default()
                }),
                1,
                1,
                0,
                false,
            ),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                image_out,
                remux,
                burn,
            ],
        },
        TranscodeCase {
            name: "burn-in of a webvtt track is burn_in_unsupported",
            info: synthetic_pgs(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    burn_subtitle: 2,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: None,
            ok: false,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
                image_out,
                burn_refused,
                image_out,
            ],
        },
        TranscodeCase {
            name: "burn-in and a selected subtitle must be different tracks",
            info: synthetic_pgs(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    burn_subtitle: 1,
                    ..Default::default()
                }),
                1,
                1,
                1,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "burn-in naming no subtitle track is an error",
            info: synthetic_pgs(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    burn_subtitle: 9,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "hdr source is refused: no tone mapping",
            info: synthetic_hdr(),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: false,
            tracks: vec![v(false, REASON_HDR_UNSUPPORTED, "", false), ok],
        },
        TranscodeCase {
            name: "undecodable video codec is refused for the target",
            info: synthetic_video("theora"),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: false,
            tracks: vec![v(false, REASON_CODEC_UNSUPPORTED_FOR_TARGET, "", false), ok],
        },
        TranscodeCase {
            name: "a codec that no target packages can be converted",
            info: synthetic_video("mpeg4"),
            target: with_selection(transcode_target(h264.clone()), 1, 1, 0, true),
            err: None,
            ok: true,
            tracks: vec![ok, ok],
        },
        TranscodeCase {
            name: "video codec other than h264 is an error",
            info: avc_aac.clone(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "hevc".into(),
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "video 0 is an error: transcode names its video",
            info: avc_aac.clone(),
            target: with_selection(transcode_target(h264.clone()), 0, 1, 0, true),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "max height above 2160 is an error",
            info: avc_aac.clone(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    max_height: 4322,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "max height that is odd is an error",
            info: avc_aac.clone(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    max_height: 721,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "bitrate that is not a multiple of 1000 is an error",
            info: avc_aac.clone(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    max_bitrate_bps: 3_000_500,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "bitrate below 100 kbps is an error",
            info: avc_aac.clone(),
            target: with_selection(
                transcode_target(TranscodeSpec {
                    video_codec: "h264".into(),
                    max_bitrate_bps: 99_000,
                    ..Default::default()
                }),
                1,
                1,
                0,
                true,
            ),
            err: Some(""),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "transcode on hls+fmp4 is allowed like hls+mpegts",
            info: avc_aac.clone(),
            target: with_selection(
                Target {
                    transcode: Some(h264.clone()),
                    ..Target::new(PROTOCOL_HLS, PACKAGER_FMP4)
                },
                1,
                1,
                0,
                true,
            ),
            err: None,
            ok: true,
            tracks: vec![
                v(true, "", MODE_TRANSCODE, false),
                v(true, "", MODE_TRANSCODE, false),
            ],
        },
        TranscodeCase {
            name: "hdr on hls+fmp4 is refused: no tone mapping",
            info: synthetic_hdr(),
            target: with_selection(
                Target {
                    transcode: Some(h264.clone()),
                    ..Target::new(PROTOCOL_HLS, PACKAGER_FMP4)
                },
                1,
                1,
                0,
                true,
            ),
            err: None,
            ok: false,
            tracks: vec![v(false, REASON_HDR_UNSUPPORTED, "", false), ok],
        },
        TranscodeCase {
            name: "transcode on dash+fmp4 is unsupported",
            info: avc_aac.clone(),
            target: with_selection(
                Target {
                    transcode: Some(TranscodeSpec {
                        video_codec: "h264".into(),
                        ..Default::default()
                    }),
                    ..Target::new(PROTOCOL_DASH, PACKAGER_FMP4)
                },
                1,
                1,
                0,
                true,
            ),
            err: Some("format"),
            ok: false,
            tracks: vec![],
        },
        TranscodeCase {
            name: "transcode on dash+webm is unsupported",
            info: avc_aac,
            target: with_selection(
                Target {
                    transcode: Some(TranscodeSpec {
                        video_codec: "h264".into(),
                        ..Default::default()
                    }),
                    ..Target::new(PROTOCOL_DASH, PACKAGER_WEBM)
                },
                1,
                1,
                0,
                true,
            ),
            err: Some("format"),
            ok: false,
            tracks: vec![],
        },
    ]
}

#[test]
fn can_serve_transcode_rules() {
    let cases = transcode_cases();
    if cases.is_empty() {
        eprintln!("VOD_TEST_CORPUS not set; corpus transcode rows skipped");
        return;
    }
    for case in cases {
        match (can_serve(&case.info, &case.target), case.err) {
            (Err(error), Some(want)) => {
                if want == "format" {
                    assert!(
                        error.is(&verr::ERR_UNSUPPORTED_FORMAT),
                        "{}: CanServe error = {error}, want ErrUnsupportedFormat",
                        case.name
                    );
                }
            }
            (Err(error), None) => panic!("{}: CanServe: {error}", case.name),
            (Ok(verdict), Some(_)) => panic!("{}: CanServe succeeded: {verdict:?}", case.name),
            (Ok(verdict), None) => {
                assert_eq!(verdict.mode, MODE_TRANSCODE, "{}", case.name);
                assert_eq!(verdict.ok, case.ok, "{}: {:?}", case.name, verdict.tracks);
                assert_eq!(verdict.tracks.len(), case.tracks.len(), "{}", case.name);
                for (i, want) in case.tracks.iter().enumerate() {
                    let got = &verdict.tracks[i];
                    assert_eq!(
                        (
                            got.served,
                            got.reason.as_str(),
                            got.mode.as_str(),
                            got.burn_in
                        ),
                        (want.served, want.reason, want.mode, want.burn_in),
                        "{}: track {i}",
                        case.name
                    );
                }
            }
        }
    }
}
