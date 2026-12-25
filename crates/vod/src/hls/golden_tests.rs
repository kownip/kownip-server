use super::*;
use crate::{codec, mp4, segment};
use std::path::PathBuf;
#[test]
fn reference_goldens() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".");
    let corpus = std::env::var_os("VOD_TEST_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tests/corpus/files"));
    let cases = [
        ("hls", "avc_aac.mp4", "v1-a1", false, true),
        ("hlsfmp4", "avc_aac.mp4", "v1-a1", false, true),
        ("hls", "hevc_aac.mp4", "v1-a1", false, true),
        ("hls", "avc_aac_vfr.mp4", "v1-a1", false, true),
        ("hls", "tiny_3s.mp4", "v1-a1", false, true),
        ("hls", "avc_ac3.mp4", "v1-a1", false, true),
        ("hls", "avc_aac_allkey.mp4", "v1-a1", true, true),
        ("hls", "avc_aac_2audio.mp4", "v1-a1", false, false),
        ("hls", "avc_aac.mp4", "a1", false, true),
        ("hls", "avc_aac.mp4", "v1", false, true),
    ];
    for (loc, file, spec, no_key, index) in cases {
        let Ok(data) = std::fs::read(corpus.join(file)) else {
            continue;
        };
        let parsed = mp4::parse_file(&data, mp4::ParseOptions::default()).unwrap();
        let mut tracks = Vec::new();
        let mut max_ms = 0;
        for t in &parsed.tracks {
            let typ = if t.media_info.media_type == MediaType::Video {
                "v"
            } else if t.media_info.media_type == MediaType::Audio {
                "a"
            } else {
                continue;
            };
            if !spec
                .split('-')
                .any(|s| s == format!("{typ}{}", t.index + 1))
            {
                continue;
            }
            let m = &t.media_info;
            max_ms = max_ms.max(m.duration_millis as u64);
            let mut track = track_from_media_info(m, t.index, &codec::codec_name(m, None), false);
            track.min_frame_duration = t
                .frames
                .iter()
                .map(|f| f.duration)
                .filter(|&n| n != 0)
                .min()
                .unwrap_or(0);
            if !no_key && m.full_duration != 0 {
                let keys = t.frames.iter().filter(|f| f.key_frame != 0).count() as u64;
                let samples: Vec<_> = t
                    .frames
                    .iter()
                    .filter(|f| f.key_frame != 0)
                    .take(1000)
                    .collect();
                if !samples.is_empty() {
                    track.key_frame_bitrate = (samples.iter().map(|f| f.size as u64).sum::<u64>()
                        * keys
                        * m.timescale as u64
                        * 8
                        / (samples.len() as u64 * m.full_duration))
                        as u32;
                }
            }
            tracks.push(Some(track));
        }
        assert!(!tracks.is_empty(), "{file} {spec}");
        let mut sc = segment::Conf {
            segment_duration: 4000,
            ..Default::default()
        };
        sc.init_config().unwrap();
        let timing = media::ClipTiming {
            segment_base_time: media::SEGMENT_BASE_TIME_RELATIVE,
            ..Default::default()
        };
        let durations =
            segment::estimate_for_set(&sc, timing, false, 0, Default::default(), max_ms).unwrap();
        let base = format!("http://127.0.0.1:8001/local/{loc}/content/{file}/");
        let concrete: Vec<_> = tracks.iter().flatten().cloned().collect();
        let container = if loc == "hls" {
            select_container_for_tracks(ContainerFormat::Auto, &concrete, EncryptionMethod::None)
        } else {
            ContainerFormat::Fmp4
        };
        if container == ContainerFormat::Fmp4 {
            // The reference has no I-frame playlist for fMP4. vod's master names
            // one when the server states its rate (`Engine::offer_iframes`).
            for track in tracks.iter_mut().flatten() {
                track.key_frame_bitrate = 0;
            }
        }
        let conf = Config::default();
        let set = PlaylistSet {
            tracks: tracks.clone(),
            media_type_vod: true,
            presentation_end: true,
            ..Default::default()
        };
        let golden = root.join("testdata/hls-reference").join(loc);
        if index {
            let got = build_index_playlist(&IndexParams {
                conf: &conf,
                base_url: &base,
                segments_base_url: &base,
                container,
                set: &set,
                durations: &durations,
                max_segment_duration: sc.max_segment_duration,
                encryption: EncryptionMethod::None,
                iframes_only: false,
            })
            .unwrap();
            let want = std::fs::read(golden.join(format!("{file}-index-{spec}.m3u8"))).unwrap();
            assert_eq!(got, want, "index {loc} {file} {spec}");
            if spec == "v1-a1" {
                let path = root
                    .join("tests/goldens/reference")
                    .join(file)
                    .join(format!("{loc}.json"));
                if let Ok(raw) = std::fs::read(path) {
                    let value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
                    let representations = value["representations"].as_array().unwrap();
                    assert_eq!(representations.len(), 1);
                    let rep = &representations[0];
                    let text = std::str::from_utf8(&got).unwrap();
                    let durations: Vec<f64> = text
                        .lines()
                        .filter_map(|line| {
                            line.strip_prefix("#EXTINF:")
                                .and_then(|s| s.strip_suffix(','))
                                .and_then(|s| s.parse().ok())
                        })
                        .collect();
                    let uris: Vec<&str> = text
                        .lines()
                        .filter(|s| !s.is_empty() && !s.starts_with('#'))
                        .collect();
                    let segments = rep["segments"].as_array().unwrap();
                    assert_eq!(durations.len(), segments.len());
                    for (i, segment) in segments.iter().enumerate() {
                        assert_eq!(durations[i], segment["declared_duration"].as_f64().unwrap());
                        assert_eq!(
                            uris[i].rsplit('/').next().unwrap(),
                            segment["url"].as_str().unwrap()
                        );
                    }
                    let map = text.lines().find_map(|line| {
                        line.strip_prefix("#EXT-X-MAP:URI=\"")
                            .and_then(|s| s.strip_suffix('"'))
                    });
                    match rep["init_url"].as_str() {
                        Some(init) => assert_eq!(map.unwrap().rsplit('/').next().unwrap(), init),
                        None => assert!(map.is_none()),
                    }
                }
            }
        }
        let got = build_master_playlist(&MasterParams {
            conf: &conf,
            base_url: &base,
            media_uri: "",
            tracks: &tracks,
            container,
            sample_aes_cenc: false,
            closed_captions_set: false,
            closed_captions: &[],
            media_type_vod: true,
            is_live_event: false,
            clip_count: 1,
            audio_filtering_needed: false,
            has_multi_sequences: false,
            default_audio: 0,
            default_subtitle: 0,
            segments_ms: &[],
            rate_window_ms: 0,
        })
        .unwrap();
        let want = std::fs::read(golden.join(format!("{file}-master-{spec}.m3u8"))).unwrap();
        assert_eq!(got, want, "master {loc} {file} {spec}");
    }
}
