use super::{frames::*, reader::*, *};
use crate::media::{self};
fn params() -> media::ParseParams {
    media::ParseParams {
        codecs_mask: u64::MAX,
        max_frame_count: 1 << 20,
        max_frames_size: 1 << 60,
        ..Default::default()
    }
}
fn corpus(name: &str) -> Vec<u8> {
    let root = std::env::var_os("VOD_TEST_CORPUS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/files")
        });
    std::fs::read(root.join(name)).unwrap()
}
fn window(data: &[u8], full: &BaseMetadata, start: u64, end: u64) -> (ReadRequest, BaseMetadata) {
    let req = get_read_frames_request(full, start, end).unwrap();
    assert!(req.has_frames);
    let layout = get_file_layout(data).unwrap();
    let parts = metadata_parts(data, &layout, u64::MAX).unwrap();
    let mut md = parse_metadata(&params(), &parts, &SourceTags::default()).unwrap();
    md.layout = full.layout.clone();
    md.start_time = req.start_time;
    md.end_time = req.end_time;
    md.max_frame_count = u32::MAX;
    let end = (req.offset + req.size).min(data.len() as u64);
    parse_frame_window_in(
        &data[req.offset as usize..end as usize],
        &mut md,
        req.offset,
        Some(data),
    )
    .unwrap();
    (req, md)
}
fn real_fixture() -> Option<Vec<u8>> {
    let path = std::env::var_os("VOD_TEST_REAL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus/real/real_world_1min.mkv")
        });
    std::fs::read(path).ok()
}
fn select(track: &media::Track, start: u64, end: u64) -> Vec<media::Frame> {
    let mut dts = track.first_frame_time_offset;
    track
        .frames
        .iter()
        .filter_map(|f| {
            let at = dts;
            dts += f.duration as u64;
            if at >= start && at < end {
                Some(*f)
            } else {
                None
            }
        })
        .collect()
}
// TestC1RealFixtureOffsetsAbsolute, TestC1WindowedRetimeNeedsSuccessorPastWindow,
// and TestC1TailPastLastCueReadsLastCluster.
#[test]
fn real_fixture_offsets_and_windows() {
    let synth = BaseMetadata {
        tracks: vec![media::Track {
            media_info: media::MediaInfo {
                track_id: 1,
                ..Default::default()
            },
            ..Default::default()
        }],
        duration: 2000,
        layout: FileLayout {
            segment_size: 200,
            ..Default::default()
        },
        cues: vec![
            CueEntry {
                track: 1,
                time: 0,
                cluster_pos: 0,
                ..Default::default()
            },
            CueEntry {
                track: 1,
                time: 1000,
                cluster_pos: 100,
                ..Default::default()
            },
        ],
        timescale: 1000,
        duration_unknown: false,
        default_durs: vec![],
        start_time: 0,
        end_time: 0,
        max_frame_count: 0,
        parse_frames: false,
        read_offset: 0,
        frame_window: vec![],
    };
    let req = get_read_frames_request(&synth, 1500, 1800).unwrap();
    assert!(req.has_frames);
    assert_eq!(req.offset, 100);
    let Some(data) = real_fixture() else { return };
    let full = parse_all_impl(&data, &params(), &SourceTags::default()).unwrap();
    for track in &full.tracks {
        for f in &track.frames {
            assert!(
                f.offset >= full.read_offset
                    && f.offset + f.size as u64
                        <= full.read_offset + full.frame_window.len() as u64
            );
        }
    }
    let (req, partial) = window(&data, &full, 8000, 12000);
    let a = select(&full.tracks[0], req.start_time, req.end_time);
    let b = select(&partial.tracks[0], req.start_time, req.end_time);
    assert_eq!((a.len(), b.len()), (87, 85));
    assert_eq!(
        a.iter().find(|f| f.offset == 56952295).unwrap().duration,
        42
    );
    // The window ends at a cue (key), less that key's open-GOP lead
    // (`place_frames`), so its last frame keeps the full parse's duration.
    assert_eq!(
        b.iter().find(|f| f.offset == 56952295).unwrap().duration,
        42
    );
    assert_ne!(a, b);
    let req = get_read_frames_request(&full, 60143, 64000).unwrap();
    assert!(req.has_frames);
    assert_eq!(req.offset, 289714090);
    assert!(req.offset + req.size >= data.len() as u64);
}

/// Presentation time and offset of every frame (dts from the track's first
/// frame offset plus the durations before it, plus its delay).
fn presentations(track: &media::Track) -> Vec<(u64, i64)> {
    let mut dts = track.first_frame_time_offset;
    track
        .frames
        .iter()
        .map(|f| {
            let at = dts as i64 + f.pts_delay as i32 as i64;
            dts = dts.wrapping_add(f.duration as u64);
            (f.offset, at)
        })
        .collect()
}
/// A window that starts later in the file puts its frames on the whole-file
/// timeline: same presentation time per frame, same `timeline_late`, and its
/// video ends where the whole-file parse decodes the end key. Windows may
/// start at a closed-GOP (IDR) or an open-GOP (CRA) key: the latter's decode
/// origin is where its leading pictures begin, and the end key's lead, read
/// past the window, comes off the end (`place_frames`). Returns
/// each window's first video key lead.
fn assert_windows_on_file_timeline(data: &[u8], windows: &[(u64, u64)]) -> Vec<i64> {
    let full = parse_all_impl(data, &params(), &SourceTags::default()).unwrap();
    let audio = full
        .tracks
        .iter()
        .position(|t| t.media_info.media_type == media::MediaType::Audio)
        .unwrap();
    let mut leads = Vec::new();
    for &(start, end) in windows {
        let (req, partial) = window(data, &full, start, end);
        assert!(req.start_time > full.cues[0].time);
        for i in [0, audio] {
            let want: std::collections::HashMap<u64, i64> =
                presentations(&full.tracks[i]).into_iter().collect();
            let got = presentations(&partial.tracks[i]);
            assert!(got.len() > 8, "window {start}-{end} track {i}");
            for &(offset, at) in &got {
                assert_eq!(
                    want.get(&offset),
                    Some(&at),
                    "window {start}-{end} track {i} offset {offset}"
                );
            }
            assert_eq!(
                partial.tracks[i].timeline_late, full.tracks[i].timeline_late,
                "window {start}-{end} track {i}"
            );
        }
        let (whole, part) = (&full.tracks[0], &partial.tracks[0]);
        let dts = |t: &media::Track| {
            let mut at = t.first_frame_time_offset;
            t.frames
                .iter()
                .map(|f| {
                    let d = at;
                    at += f.duration as u64;
                    (f.offset, d)
                })
                .collect::<Vec<_>>()
        };
        let all = dts(whole);
        let first = part.frames[0].offset;
        let k = all.iter().position(|f| f.0 == first).unwrap();
        // The file starts on an IDR (lead 0): a key's delay over the first.
        leads.push(
            whole.frames[k].pts_delay as i32 as i64 - whole.frames[0].pts_delay as i32 as i64,
        );
        let last = part.frames.last().unwrap().offset;
        let next = all.iter().position(|f| f.0 == last).unwrap() + 1;
        let end_dts = part.first_frame_time_offset
            + part.frames.iter().map(|f| f.duration as u64).sum::<u64>();
        assert_eq!(
            Some(end_dts),
            all.get(next).map(|f| f.1),
            "window {start}-{end} end"
        );
    }
    leads
}
/// Windows of 4 s from 8 s to 48 s. 8, 20 and 36 s start on IDR keys, the
/// others (12, 24 and 40 s among them) on CRA keys with a lead of 83 or 84 ms
/// (the 1 ms timecodes round): before the fix those windows presented one
/// lead later than the whole-file parse.
#[test]
fn real_fixture_windows_on_file_timeline() {
    let Some(data) = real_fixture() else { return };
    let windows: Vec<(u64, u64)> = (2..=11).map(|i| (i * 4000, i * 4000 + 4000)).collect();
    let leads = assert_windows_on_file_timeline(&data, &windows);
    let open: Vec<bool> = leads.iter().map(|&l| l > 0).collect();
    assert_eq!(
        open,
        [false, true, true, false, true, true, true, false, true, true],
        "{leads:?}"
    );
}
fn find_bin(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}
/// Two HEVC encodes joined in one stream (keys: an IDR at 0, a CRA at 4 s,
/// an IDR at 8 s, a CRA at 12 s), muxed twice as two video tracks with FLAC.
/// `None` without ffmpeg (with libx265) or mkvmerge.
fn mixed_gop_two_video(dir: &std::path::Path) -> Option<Vec<u8>> {
    let (ffmpeg, mkvmerge) = (find_bin("ffmpeg")?, find_bin("mkvmerge")?);
    let mut stream = Vec::new();
    for seconds in ["8", "6"] {
        let out = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=320x180:rate=24:duration={seconds}"))
            .args([
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-x265-params",
                "open-gop=1:keyint=96:min-keyint=96:scenecut=0:bframes=2:b-adapt=0:log-level=error",
                "-f",
                "hevc",
                "-",
            ])
            .output()
            .unwrap();
        if !out.status.success() {
            return None;
        }
        stream.extend_from_slice(&out.stdout);
    }
    std::fs::write(dir.join("v.hevc"), stream).unwrap();
    let out = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("sine=frequency=440:sample_rate=48000:duration=14")
        .arg(dir.join("a.flac"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = std::process::Command::new(&mkvmerge)
        .current_dir(dir)
        .args(["-q", "-o", "m.mkv"])
        .args(["--default-duration", "0:24fps", "v.hevc"])
        .args(["--default-duration", "0:24fps", "v.hevc", "a.flac"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    Some(std::fs::read(dir.join("m.mkv")).unwrap())
}
/// A ranged window ends each video track on its own next key, and each
/// key's lead is read past the window. Before, only the first track's was,
/// and the second video track took the estimate: the lead of its window's
/// own key, the CRA's 83 ms against the end IDR's 0, so it ended 83 ms early.
#[test]
fn second_video_track_window_ends_where_the_file_decodes_the_end_key() {
    let dir = tempfile::tempdir().unwrap();
    let Some(data) = mixed_gop_two_video(dir.path()) else {
        return;
    };
    let full = parse_all_impl(&data, &params(), &SourceTags::default()).unwrap();
    let video = |i: usize| full.tracks[i].media_info.media_type == media::MediaType::Video;
    assert!(video(0) && video(1));
    let dts = |t: &media::Track| {
        let mut at = t.first_frame_time_offset;
        t.frames
            .iter()
            .map(|f| {
                let d = at;
                at += f.duration as u64;
                (f.offset, d)
            })
            .collect::<Vec<_>>()
    };
    for (start, end) in [(4000, 8000), (8000, 12000)] {
        let (_, partial) = window(&data, &full, start, end);
        for v in [0, 1] {
            let all = dts(&full.tracks[v]);
            let part = &partial.tracks[v];
            let last = part.frames.last().unwrap().offset;
            let next = all.iter().position(|f| f.0 == last).unwrap() + 1;
            let end_dts = part.first_frame_time_offset
                + part.frames.iter().map(|f| f.duration as u64).sum::<u64>();
            assert_eq!(
                Some(end_dts),
                all.get(next).map(|f| f.1),
                "window {start}-{end} track {v} end"
            );
        }
    }
}
