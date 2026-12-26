//! Ports subtitle_serve_test.go: embedded Matroska and MP4 text subtitles
//! served as HLS renditions and DASH text representations through the real
//! handler. The fixtures are generated with ffmpeg in a temp dir.
use super::*;
use crate::api::engine::Engine;
use crate::context::Context;
use std::path::Path;
use std::process::Command;

const SRT_ENGLISH: &str = "1\n00:00:00,500 --> 00:00:02,000\nHello <i>world</i> & friends\n\n2\n00:00:02,500 --> 00:00:04,000\nBoundary cue\n\n3\n00:00:05,000 --> 00:00:06,500\nSecond cue\n";
const SRT_JAPANESE: &str =
    "1\n00:00:01,000 --> 00:00:02,500\nKonnichiwa\n\n2\n00:00:05,500 --> 00:00:06,000\nSayonara\n";
const ASS_FIXTURE: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,16,&Hffffff,&Hffffff,&H0,&H0,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,0\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:03.00,0:00:04.50,Default,,0,0,0,,{\\i1}Italic{\\i0}\\Nnext line\n";
const VTT_FIXTURE: &str = "WEBVTT\n\n00:00:06.000 --> 00:00:07.000\nWebVTT cue one\n\n00:00:08.000 --> 00:00:08.500\nWebVTT cue two\n";
const SRT_ENGLISH_EARLY: &str =
    "1\n00:00:00,500 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:04,000\nLast cue\n";
const SRT_JAPANESE_EARLY: &str = "1\n00:00:03,000 --> 00:00:04,000\nKonnichiwa\n";
const MOVTEXT_ENGLISH: &str = "1\n00:00:00,500 --> 00:00:02,000\nHello world\n\n2\n00:00:02,500 --> 00:00:04,000\nSecond cue\n";
const MOVTEXT_JAPANESE: &str = "1\n00:00:01,000 --> 00:00:02,500\nKonnichiwa\n";

fn ffmpeg() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join("ffmpeg");
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

fn ffprobe() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join("ffprobe");
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

fn write(dir: &Path, name: &str, content: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path.to_string_lossy().into_owned()
}

fn subtitle_mkv() -> Option<(&'static str, tempfile::TempDir)> {
    let ffmpeg = ffmpeg()?;
    let dir = tempfile::tempdir().unwrap();
    let en = write(dir.path(), "en.srt", SRT_ENGLISH);
    let jp = write(dir.path(), "jp.srt", SRT_JAPANESE);
    let ass = write(dir.path(), "a.ass", ASS_FIXTURE);
    let vtt = write(dir.path(), "w.vtt", VTT_FIXTURE);
    let out = dir.path().join("subs.mkv");
    let output = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=25:duration=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=10",
            "-i",
            &en,
            "-i",
            &jp,
            "-i",
            &ass,
            "-i",
            &vtt,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:s",
            "-map",
            "3:s",
            "-map",
            "4:s",
            "-map",
            "5:s",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "25",
            "-keyint_min",
            "25",
            "-sc_threshold",
            "0",
            "-c:a",
            "aac",
            "-c:s:0",
            "srt",
            "-c:s:1",
            "srt",
            "-c:s:2",
            "ass",
            "-c:s:3",
            "webvtt",
            "-disposition:s:0",
            "0",
            "-metadata:s:s:0",
            "language=eng",
            "-metadata:s:s:0",
            "title=English",
            "-disposition:s:1",
            "forced",
            "-metadata:s:s:1",
            "language=jpn",
            "-metadata:s:s:1",
            "title=Japanese",
            "-disposition:s:2",
            "0",
            "-metadata:s:s:2",
            "language=eng",
            "-metadata:s:s:2",
            "title=Styled",
            "-disposition:s:3",
            "0",
            "-metadata:s:s:3",
            "language=eng",
            "-metadata:s:s:3",
            "title=Web",
        ])
        .arg(&out)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(("subs.mkv", dir))
}

/// subtitle_mkv_early_cues is the lead's reproduction shape: an 8 s file
/// whose cue table stops at 4.0 s.
fn subtitle_mkv_early_cues() -> Option<(&'static str, tempfile::TempDir)> {
    let ffmpeg = ffmpeg()?;
    let dir = tempfile::tempdir().unwrap();
    let en = write(dir.path(), "en.srt", SRT_ENGLISH_EARLY);
    let jp = write(dir.path(), "jp.srt", SRT_JAPANESE_EARLY);
    let out = dir.path().join("early.mkv");
    let output = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=25:duration=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=8",
            "-i",
            &en,
            "-i",
            &jp,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:s",
            "-map",
            "3:s",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "25",
            "-keyint_min",
            "25",
            "-sc_threshold",
            "0",
            "-c:a",
            "aac",
            "-c:s",
            "srt",
            "-disposition:s:0",
            "0",
            "-metadata:s:s:0",
            "language=eng",
            "-disposition:s:1",
            "forced",
            "-metadata:s:s:1",
            "language=jpn",
        ])
        .arg(&out)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(("early.mkv", dir))
}

fn mov_text_pair() -> Option<(tempfile::TempDir, &'static str, &'static str)> {
    let ffmpeg = ffmpeg()?;
    let dir = tempfile::tempdir().unwrap();
    let en = write(dir.path(), "en.srt", MOVTEXT_ENGLISH);
    let jp = write(dir.path(), "jp.srt", MOVTEXT_JAPANESE);
    let base = [
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180:rate=25:duration=4",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=4",
        "-i",
        &en,
        "-i",
        &jp,
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:s",
        "-map",
        "3:s",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a",
        "aac",
        "-metadata:s:s:0",
        "language=eng",
        "-metadata:s:s:1",
        "language=jpn",
    ];
    let mp4 = dir.path().join("subs.mp4");
    let output = Command::new(&ffmpeg)
        .args(base)
        .args([
            "-c:s",
            "mov_text",
            "-disposition:s:0",
            "default",
            "-disposition:s:1",
            "forced",
        ])
        .arg(&mp4)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mkv = dir.path().join("subs.mkv");
    let output = Command::new(&ffmpeg)
        .args(base)
        .args([
            "-c:s",
            "srt",
            "-disposition:s:0",
            "default",
            "-disposition:s:1",
            "forced",
        ])
        .arg(&mkv)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some((dir, "subs.mp4", "subs.mkv"))
}

fn engine_for(dir: &Path) -> Engine {
    new(Options {
        root: dir.to_string_lossy().into_owned(),
        ..Default::default()
    })
    .unwrap()
}

/// For tests that compare an MP4's cues with the same cues in MKV: the MP4's
/// edit list would move its set by the audio priming.
fn engine_ignoring_edit_lists(dir: &Path) -> Engine {
    new(Options {
        root: dir.to_string_lossy().into_owned(),
        ignore_edit_list: true,
        ..Default::default()
    })
    .unwrap()
}

fn get(engine: &Engine, path: &str) -> (u16, String, Vec<u8>) {
    let req = crate::httpx::Request {
        method: "GET".into(),
        path: path.into(),
        ..Default::default()
    };
    let response = engine.handler().handle(&req);
    let content_type = response
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    (response.status, content_type, response.body)
}

fn text(body: &[u8]) -> String {
    String::from_utf8_lossy(body).into_owned()
}

struct ParsedPlaylist {
    target: String,
    extinf: Vec<String>,
    segments: Vec<String>,
}

fn parse_playlist(body: &[u8]) -> ParsedPlaylist {
    let mut p = ParsedPlaylist {
        target: String::new(),
        extinf: Vec::new(),
        segments: Vec::new(),
    };
    for line in text(body).lines() {
        if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            p.target = rest.into();
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            p.extinf.push(rest.trim_end_matches(',').into());
        } else if !line.is_empty() && !line.starts_with('#') {
            p.segments.push(line.into());
        }
    }
    p
}

fn mpd_duration(mpd: &str) -> String {
    let marker = "mediaPresentationDuration=\"";
    let Some(i) = mpd.find(marker) else {
        return String::new();
    };
    let rest = &mpd[i + marker.len()..];
    match rest.find('"') {
        Some(j) => rest[..j].into(),
        None => String::new(),
    }
}

fn vtt_cue_lines(body: &[u8]) -> Vec<String> {
    text(body)
        .lines()
        .map(|l| l.trim())
        .filter(|l| {
            !l.is_empty()
                && *l != "WEBVTT"
                && !l.starts_with("WEBVTT")
                && !l.starts_with("X-TIMESTAMP-MAP")
        })
        .map(|l| l.into())
        .collect()
}

fn resolve(base: &str, reference: &str) -> String {
    if reference.starts_with("http://") || reference.starts_with("https://") {
        return reference.into();
    }
    match base.rfind('/') {
        Some(i) => format!("{}{}", &base[..=i], reference),
        None => reference.into(),
    }
}

const HOST: &str = "http://vod.test";

fn hls_uris(engine: &Engine, master_url: &str, body: &[u8]) -> (Vec<String>, Vec<String>) {
    let mut listed = Vec::new();
    let mut probes = Vec::new();
    let master = text(body);
    for line in master.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(start) = line.find("URI=\"") {
            let rest = &line[start + 5..];
            if let Some(end) = rest.find('"') {
                listed.push(resolve(master_url, &rest[..end]));
            }
            continue;
        }
        if !line.starts_with('#') {
            listed.push(resolve(master_url, line));
        }
    }
    let listed_copy = listed.clone();
    for url in listed_copy {
        let (status, body) = {
            let (s, _, b) = get(engine, &url.replace(HOST, ""));
            (s, b)
        };
        if status != 200 || body.is_empty() || !body.starts_with(b"#EXTM3U") {
            continue;
        }
        for line in text(&body).lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with("#EXT-X-MAP:") {
                if let Some(start) = line.find("URI=\"") {
                    let rest = &line[start + 5..];
                    if let Some(end) = rest.find('"') {
                        probes.push(resolve(&url, &rest[..end]));
                    }
                }
                continue;
            }
            if !line.starts_with('#') {
                probes.push(resolve(&url, line));
                break;
            }
        }
    }
    (listed, probes)
}

fn dash_uris(mpd_url: &str, body: &[u8]) -> (Vec<String>, Vec<String>) {
    let mut listed = Vec::new();
    let mut probes = Vec::new();
    let xml = text(body);
    let mut rest = xml.as_str();
    while let Some(index) = rest.find("<AdaptationSet") {
        let from = &rest[index..];
        let end = from.find("</AdaptationSet>").unwrap_or(from.len());
        let set = &from[..end];
        rest = &from[end..];
        let mut cursor = set;
        while let Some(base_start) = cursor.find("<BaseURL>") {
            cursor = &cursor[base_start + 9..];
            if let Some(base_end) = cursor.find("</BaseURL>") {
                listed.push(resolve(mpd_url, &cursor[..base_end]));
                cursor = &cursor[base_end..];
            }
        }
        let (template_media, template_init) = match set.find("SegmentTemplate") {
            Some(start) => {
                let tag = &set[start..];
                (
                    attribute(tag, "media=").unwrap_or(""),
                    attribute(tag, "initialization=").unwrap_or(""),
                )
            }
            None => ("", ""),
        };
        let mut rep_ids: Vec<&str> = Vec::new();
        let mut reps = set;
        while let Some(rep_start) = reps.find("<Representation") {
            let from = &reps[rep_start..];
            let tag_end = from.find('>').unwrap_or(from.len());
            if let Some(id) = attribute(&from[..tag_end], "id=") {
                rep_ids.push(id);
            }
            reps = &from["<Representation".len()..];
        }
        if rep_ids.is_empty() {
            rep_ids.push("");
        }
        if template_media.is_empty() {
            continue;
        }
        for rep_id in &rep_ids {
            if !template_init.is_empty() {
                probes.push(resolve(
                    mpd_url,
                    &template_init.replace("$RepresentationID$", rep_id),
                ));
            }
            probes.push(resolve(
                mpd_url,
                &template_media
                    .replace("$RepresentationID$", rep_id)
                    .replace("$Number$", "1"),
            ));
        }
    }
    (listed, probes)
}

fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = text.find(name)? + name.len();
    let rest = text[start..].strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn probe(engine: &Engine, name: &str) -> MediaInfo {
    engine.probe(&Context::background(), name).unwrap()
}

#[test]
fn mov_text_renditions() {
    // A real encoder: one at a time across the whole suite, so the machine is
    // never running several ffmpeg encodes beside everything else.
    let _encoder = crate::test_support::serial_slot("real-encoder");
    // Spawns a child process (Go oracle, helper or ffmpeg): one slot from
    // the shared child pool for the test's whole body.
    let _slot = crate::test_support::child_slot();
    let Some((dir, mp4_name, mkv_name)) = mov_text_pair() else {
        return;
    };
    let engine = engine_ignoring_edit_lists(dir.path());

    let info = probe(&engine, mp4_name);
    assert_eq!(info.container, "mp4");
    assert_eq!(info.tracks.len(), 4);
    let want_subs = [(1, "eng", true), (2, "jpn", false)];
    let mut sub = 0;
    for t in &info.tracks {
        if t.track_type != TRACK_SUBTITLE {
            continue;
        }
        let (number, lang, def) = want_subs[sub];
        sub += 1;
        assert_eq!((t.number, t.language.as_str()), (number, lang));
        assert_eq!(
            (t.subtitle_format.as_str(), t.codec_name.as_str()),
            ("mov_text", "mov_text")
        );
        assert_eq!(t.default, def);
        assert!(!t.forced);
    }
    assert_eq!(sub, 2);

    let (status, _, body) = get(&engine, &format!("/hls/{mp4_name}/master.m3u8"));
    assert_eq!(status, 200, "{}", text(&body));
    let master = text(&body);
    for want in [
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"eng\",LANGUAGE=\"eng\"",
        "URI=\"index-t1.m3u8\"",
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"jpn\",LANGUAGE=\"jpn\"",
        "URI=\"index-t2.m3u8\"",
        ",SUBTITLES=\"subs\"",
    ] {
        assert!(master.contains(want), "master missing {want:?}:\n{master}");
    }
    assert!(!master.contains("DEFAULT=YES"));

    let (_, _, dt2) = get(&engine, &format!("/hls/{mp4_name}/master-dt2.m3u8"));
    let dt2 = text(&dt2);
    assert!(dt2.contains("NAME=\"jpn\",LANGUAGE=\"jpn\",AUTOSELECT=YES,DEFAULT=YES"));
    assert!(dt2.contains("NAME=\"eng\",LANGUAGE=\"eng\",AUTOSELECT=NO,DEFAULT=NO"));
    let (_, _, only) = get(&engine, &format!("/hls/{mp4_name}/master-v1-a1-t2.m3u8"));
    let only = text(&only);
    assert!(only.contains("URI=\"index-t2.m3u8\""));
    assert!(!only.contains("URI=\"index-t1.m3u8\""));

    for n in 1..=2 {
        let path = format!("/hls/{mp4_name}/index-t{n}.m3u8");
        let (status, _, body) = get(&engine, &path);
        assert_eq!(status, 200, "{path}: {}", text(&body));
        assert!(text(&body).contains(&format!("seg-1-t{n}.vtt")));
        assert!(!text(&body).contains("#EXT-X-MAP"));
    }

    let (status, ct, seg) = get(&engine, &format!("/hls/{mp4_name}/seg-1-t1.vtt"));
    assert_eq!(status, 200);
    assert_eq!(ct, "text/vtt");
    for want in [
        "00:00:00.500 --> 00:00:02.000",
        "Hello world",
        "00:00:02.500 --> 00:00:04.000",
        "Second cue",
    ] {
        assert!(text(&seg).contains(want), "missing {want:?}");
    }

    let (status, _, mpd) = get(&engine, &format!("/dash/{mp4_name}/manifest.mpd"));
    assert_eq!(status, 200);
    for want in [
        "contentType=\"text\"",
        "lang=\"eng\"",
        "lang=\"jpn\"",
        "<BaseURL>sub-t1.vtt</BaseURL>",
        "<BaseURL>sub-t2.vtt</BaseURL>",
    ] {
        assert!(text(&mpd).contains(want), "manifest missing {want:?}");
    }
    let (status, _, whole) = get(&engine, &format!("/dash/{mp4_name}/sub-t1.vtt"));
    assert_eq!(status, 200);
    assert!(text(&whole).contains("Second cue"));

    if let Some(ffprobe) = ffprobe() {
        for (fname, body) in [("seg-1-t1.vtt", &seg), ("sub-t1.vtt", &whole)] {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join(fname);
            std::fs::write(&path, body).unwrap();
            let out = Command::new(&ffprobe)
                .args(["-v", "error", "-f", "webvtt"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "ffprobe {fname}: {}",
                text(&out.stderr)
            );
        }
    }

    for template in ["/hls/{}/seg-1-t1.vtt", "/dash/{}/sub-t1.vtt"] {
        let mp4_path = template.replace("{}", mp4_name);
        let mkv_path = template.replace("{}", mkv_name);
        let (ms, _, mb) = get(&engine, &mp4_path);
        let (ks, _, kb) = get(&engine, &mkv_path);
        assert_eq!((ms, ks), (200, 200));
        assert_eq!(
            vtt_cue_lines(&mb).join("\n"),
            vtt_cue_lines(&kb).join("\n"),
            "{template}: MP4 and MKV cue sets differ"
        );
    }
}

fn replace_all(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}

/// Remuxes `name` in `dir` into `out` with ffmpeg, mapping `maps` and adding
/// `extra` inputs before them. No re-encode.
fn remux_copy(dir: &Path, name: &str, extra: &[&str], maps: &[&str], out: &str) -> Option<()> {
    let ffmpeg = ffmpeg()?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-y", "-i"]).arg(dir.join(name));
    for input in extra {
        cmd.args(["-i", input]);
    }
    for map in maps {
        cmd.args(["-map", map]);
    }
    let output = cmd.args(["-c", "copy"]).arg(dir.join(out)).output().ok()?;
    output.status.success().then_some(())
}

/// The SUBTITLES renditions of an HLS master, as (URI, DEFAULT value) pairs
/// in master order.
fn subtitle_renditions(master: &str) -> Vec<(String, String)> {
    master
        .lines()
        .filter(|l| l.starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES"))
        .map(|l| {
            let default = l.split(',').find_map(|a| a.strip_prefix("DEFAULT="));
            (
                attribute(l, "URI=").unwrap_or_default().to_string(),
                default.unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// The start of a film names the default subtitle track in its link, from what
/// the probe knows. A track without a line is not in the playlist, and in a
/// large film the server learns that only later. The film plays all the same.
#[test]
fn a_default_subtitle_track_without_a_line_is_no_default() {
    let _encoder = crate::test_support::serial_slot("real-encoder");
    let _slot = crate::test_support::child_slot();
    let Some(ffmpeg) = ffmpeg() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    // The film is cut before the first line of its first subtitle track.
    let late = "1\n00:00:50,000 --> 00:00:52,000\nToo late\n";
    write(dir.path(), "late.srt", late);
    write(dir.path(), "en.srt", SRT_ENGLISH_EARLY);
    let args = "-v error -y -f lavfi -i testsrc=size=320x180:rate=25:duration=6 \
                -i late.srt -i en.srt -map 0 -map 1 -map 2 -t 6 \
                -c:v libx264 -preset ultrafast -c:s srt -disposition:s:0 default \
                -metadata:s:s:0 language=jpn -metadata:s:s:1 language=eng film.mkv";
    let made = Command::new(&ffmpeg)
        .current_dir(dir.path())
        .args(args.split_whitespace())
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", text(&made.stderr));

    for cues_min_size in [0, 1] {
        let engine = new(Options {
            root: dir.path().to_string_lossy().into_owned(),
            mkv_cues_min_size: cues_min_size,
            transcode: TranscodeOptions {
                ffmpeg_path: ffmpeg.clone(),
                work_dir: dir.path().join("work").to_string_lossy().into_owned(),
                hw_accel: HW_ACCEL_NONE.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let probed = probe(&engine, "film.mkv");
        let subtitles = probed
            .tracks
            .iter()
            .filter(|t| t.track_type == TRACK_SUBTITLE);
        assert_eq!(
            subtitles.map(|t| t.default).collect::<Vec<_>>(),
            [true, false]
        );
        // A large film answers before its subtitles are read. This reads them.
        let (status, _, master) = get(&engine, "/hlsfmp4/film.mkv/master-v1-t-dt1.m3u8");
        assert_eq!(status, 200, "{}", text(&master));
        let (status, _, lines) = get(&engine, "/dash/film.mkv/sub-t2.vtt");
        assert_eq!((status, text(&lines).contains("Hello")), (200, true));

        for path in [
            "hlsfmp4/film.mkv/master-v1-t-dt1.m3u8",
            "hlsfmp4/film.mkv/master-v1-t-dt1-qh0r0.m3u8",
            "dash/film.mkv/manifest-v1-t-dt1.mpd",
        ] {
            let (status, _, body) = get(&engine, &format!("/{path}"));
            let body = text(&body);
            assert_eq!(status, 200, "{path}: {body}");
            let listed = |language: &str| body.contains(&format!("\"{language}\""));
            assert!(listed("eng") || listed("en"), "{path}: {body}");
            assert!(!listed("jpn") && !listed("ja"), "{path}: {body}");
            assert!(!body.contains("DEFAULT=YES"), "{path}: {body}");
        }
        // A track that the film does not have is still an error.
        for path in ["master-v1-t-dt3.m3u8", "master-v1-t-dt3-qh0r0.m3u8"] {
            let (status, _, body) = get(&engine, &format!("/hlsfmp4/film.mkv/{path}"));
            assert_eq!(status, 400, "{path}: {}", text(&body));
        }
        engine.close().unwrap();
    }
}
