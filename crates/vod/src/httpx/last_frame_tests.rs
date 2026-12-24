//! The probe measures where each video and audio track's last frame starts
//! (`api::Track::last_frame_start`), the value a transcode of a Cues-loaded
//! Matroska file counts its segments from (`transcode_total_millis`).
//!
//! A Cues load reads the end of the file for it
//! (`MkvLazy::measure_last_frames`); a whole-file parse takes it from the
//! frame tables. The two must agree, and a Cues load that cannot read the end
//! fails the probe.
use super::*;
use crate::api::{media_info_from_asset, LastFrameStart, MediaInfo};
use crate::context::Context;
use crate::error::Error;
use crate::gotime::Time;
use crate::source::{DirSource, File, Id, Source};
use std::process::Command;
use std::sync::Arc;

fn find_bin(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Runs ffmpeg in `dir` with `args`, writing `name`.
fn ffmpeg(ffmpeg: &str, dir: &std::path::Path, name: &str, args: &[&str]) {
    let out = Command::new(ffmpeg)
        .current_dir(dir)
        .args(["-v", "error", "-y"])
        .args(args)
        .arg(name)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "make {name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// H.264 with B-frames and a key frame every `gop` frames (each a cue), and
/// an AAC track of its own length.
fn av_args(video_s: &str, audio_s: &str, gop: &str, filter: &str) -> Vec<String> {
    [
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc2=size=160x90:rate=24:duration={video_s}"),
        "-f",
        "lavfi",
        "-i",
        &format!("sine=duration={audio_s}{filter}"),
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-bf",
        "2",
        "-g",
        gop,
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn make(bin: &str, dir: &std::path::Path, name: &str, args: &[String]) {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    ffmpeg(bin, dir, name, &args);
}

/// An engine whose Matroska files load through their Cues (as a file of
/// 256 MB or more does), or by a whole-file parse.
fn engine(source: Arc<dyn Source>, cues: bool) -> Engine {
    let mut engine = Engine::new(source, 4000).unwrap();
    if cues {
        engine.set_mkv_cues_min_size(0);
    } else {
        engine.set_mkv_cues_min_size(u64::MAX);
    }
    engine
}

fn probe(engine: &Engine, name: &str) -> crate::error::Result<MediaInfo> {
    let (asset, version) = engine.probe_asset(&Context::background(), name)?;
    Ok(media_info_from_asset(&asset, &version))
}

/// `(type, last_frame_start)` of each track.
fn last_frames(info: &MediaInfo) -> Vec<(String, Option<LastFrameStart>)> {
    info.tracks
        .iter()
        .map(|t| (t.track_type.clone(), t.last_frame_start))
        .collect()
}

/// The Cues load reads the end of the file and finds the same last frames
/// as the whole-file parse: a short file, the verify-kownip shape (audio past
/// the video), and audio that ends 8 s before the video, which takes the
/// measurement back across many cues.
#[test]
fn a_cues_load_measures_the_last_frames_a_whole_file_parse_has() {
    let Some(bin) = find_bin("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let files = [
        ("short.mkv", av_args("2", "2.02", "250", "")),
        ("late_audio.mkv", av_args("6", "6.03", "24", "")),
        ("early_audio.mkv", av_args("10", "1.5", "12", "")),
    ];
    for (name, args) in &files {
        make(&bin, dir.path(), name, args);
    }
    let source: Arc<dyn Source> = Arc::new(DirSource::new(dir.path().to_str().unwrap()));
    let (cues, whole) = (engine(source.clone(), true), engine(source, false));
    for (name, _) in &files {
        let lazy = probe(&cues, name).unwrap();
        let full = probe(&whole, name).unwrap();
        assert_eq!(last_frames(&lazy), last_frames(&full), "{name}");
        for (kind, frame) in last_frames(&full) {
            assert!(
                matches!(frame, Some(LastFrameStart::At { .. })),
                "{name} {kind}: {frame:?}"
            );
        }
    }
    // The audio of early_audio.mkv ends about 8.5 s before its video.
    let info = probe(&cues, "early_audio.mkv").unwrap();
    let at = |kind: &str| match info.tracks.iter().find(|t| t.track_type == kind) {
        Some(t) => match t.last_frame_start {
            Some(LastFrameStart::At { ticks, timescale }) => ticks * 1000 / i64::from(timescale),
            other => panic!("{kind}: {other:?}"),
        },
        None => panic!("no {kind} track"),
    };
    assert!((1400..1600).contains(&at("audio")), "audio {}", at("audio"));
    assert!(
        (9900..10000).contains(&at("video")),
        "video {}",
        at("video")
    );
}

/// A video or audio track with no frame stores `none`, on both load paths; a
/// subtitle track stores nothing.
#[test]
fn a_track_with_no_frames_has_none() {
    let Some(bin) = find_bin("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    make(
        &bin,
        dir.path(),
        "silent.mkv",
        &av_args("3", "3", "24", ",atrim=end=0"),
    );
    let source: Arc<dyn Source> = Arc::new(DirSource::new(dir.path().to_str().unwrap()));
    for cues in [true, false] {
        let info = probe(&engine(source.clone(), cues), "silent.mkv").unwrap();
        let frames = last_frames(&info);
        assert_eq!(frames.len(), 2, "cues {cues}: {frames:?}");
        assert!(
            matches!(frames[0], (ref kind, Some(LastFrameStart::At { .. })) if kind == "video"),
            "cues {cues}: {frames:?}"
        );
        assert_eq!(
            frames[1],
            ("audio".to_string(), Some(LastFrameStart::NoFrames)),
            "cues {cues}"
        );
    }
    let json = serde_json::to_value(probe(&engine(source, true), "silent.mkv").unwrap()).unwrap();
    assert_eq!(json["tracks"][1]["last_frame_start"], "none");
}

/// A source whose files fail every read that reaches the last `tail` bytes,
/// as an on-demand file whose last articles are missing does.
struct FailingTail {
    dir: DirSource,
    tail: i64,
}

struct FailingFile {
    file: Box<dyn File>,
    from: i64,
}

impl Source for FailingTail {
    fn open(&self, ctx: &Context, id: &Id) -> crate::error::Result<Box<dyn File>> {
        let file = self.dir.open(ctx, id)?;
        let from = file.size() - self.tail;
        Ok(Box::new(FailingFile { file, from }))
    }
}

impl File for FailingFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if off + buf.len() as i64 > self.from {
            return (0, Some(Error::new("the end of the file is missing")));
        }
        self.file.read_at(buf, off)
    }
    fn close(&self) -> crate::error::Result<()> {
        self.file.close()
    }
    fn size(&self) -> i64 {
        self.file.size()
    }
    fn mod_time(&self) -> Time {
        self.file.mod_time()
    }
    fn version(&self) -> String {
        self.file.version()
    }
}

/// The Cues at the front of the file, so that a Cues load reads nothing near
/// the end until the probe measures it.
fn front_cues(bin: &str, dir: &std::path::Path, name: &str) {
    let mut args = av_args("6", "6", "24", "");
    args.extend(["-reserve_index_space", "8192"].map(String::from));
    make(bin, dir, name, &args);
}

/// A read of the end of the file that fails fails the probe: no last frame
/// is stored, and the probe is tried again later. The same file still loads
/// to be served, which does not read the end.
#[test]
fn an_end_read_that_fails_fails_the_probe() {
    let Some(bin) = find_bin("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    front_cues(&bin, dir.path(), "film.mkv");
    let root = dir.path().to_str().unwrap();
    let intact = engine(Arc::new(DirSource::new(root)), true);
    assert!(probe(&intact, "film.mkv").is_ok());

    let failing = Arc::new(engine(
        Arc::new(FailingTail {
            dir: DirSource::new(root),
            tail: 1024,
        }),
        true,
    ));
    let error = probe(&failing, "film.mkv").unwrap_err();
    assert!(
        error.to_string().contains("the end of the file is missing"),
        "{error}"
    );
    let master = failing.handle_request(&Request {
        method: "GET".into(),
        path: "/hls/film.mkv/master.m3u8".into(),
        ..Default::default()
    });
    assert_eq!(
        master.status,
        200,
        "{}",
        String::from_utf8_lossy(&master.body)
    );
}

/// A file shorter than its Matroska Segment (cut off, or still being
/// copied) fails the probe: its last cluster is not there to measure.
#[test]
fn a_cut_off_file_fails_the_probe() {
    let Some(bin) = find_bin("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    front_cues(&bin, dir.path(), "whole.mkv");
    let bytes = std::fs::read(dir.path().join("whole.mkv")).unwrap();
    std::fs::write(dir.path().join("cut.mkv"), &bytes[..bytes.len() - 4096]).unwrap();
    let cues = engine(Arc::new(DirSource::new(dir.path().to_str().unwrap())), true);
    assert!(probe(&cues, "whole.mkv").is_ok());
    let error = probe(&cues, "cut.mkv").unwrap_err();
    assert!(error.to_string().contains("cut off"), "{error}");
    assert_eq!(status_code(&error), 404);
}

/// A file of one video and one audio track of its own length, and what makes
/// the file longer than both.
struct Film {
    name: &'static str,
    video_s: &'static str,
    audio_s: &'static str,
    /// A subtitle cue from here, for 2 s.
    subtitle_s: Option<u32>,
    /// A second audio track of this length.
    second_audio_s: Option<&'static str>,
    /// Frames from one key frame to the next, 24 a second.
    gop: &'static str,
}

fn make_film(bin: &str, dir: &std::path::Path, film: &Film) {
    let sine = |s: &str| format!("sine=duration={s}");
    let mut args: Vec<String> = Vec::new();
    let mut input = |lavfi: bool, value: &str| {
        if lavfi {
            args.extend(["-f", "lavfi"].map(String::from));
        }
        args.extend(["-i".to_string(), value.to_string()]);
    };
    input(
        true,
        &format!("testsrc2=size=160x90:rate=24:duration={}", film.video_s),
    );
    input(true, &sine(film.audio_s));
    if let Some(s) = film.second_audio_s {
        input(true, &sine(s));
    }
    if let Some(at) = film.subtitle_s {
        let srt = format!("{}.srt", film.name);
        let body = format!(
            "1\n00:00:01,000 --> 00:00:02,000\none\n\n2\n00:00:{at:02},000 --> 00:00:{:02},000\ntwo\n\n",
            at + 2
        );
        std::fs::write(dir.join(&srt), body).unwrap();
        input(false, &srt);
    }
    let inputs =
        2 + usize::from(film.second_audio_s.is_some()) + usize::from(film.subtitle_s.is_some());
    for i in 0..inputs {
        args.extend(["-map".to_string(), i.to_string()]);
    }
    args.extend(
        [
            "-c:v", "libx264", "-preset", "veryfast", "-bf", "2", "-g", film.gop, "-pix_fmt",
            "yuv420p", "-c:a", "aac", "-c:s", "srt",
        ]
        .map(String::from),
    );
    make(bin, dir, film.name, &args);
}

fn get(engine: &Arc<Engine>, path: &str) -> (u16, Vec<u8>) {
    let r = engine.handle_request(&Request {
        method: "GET".into(),
        path: path.into(),
        ..Default::default()
    });
    (r.status, r.body.to_vec())
}

/// The frames of an fMP4 fragment, of all its tracks: the sum of its `trun`
/// sample counts.
fn frames_in(fragment: &[u8]) -> u32 {
    (4..fragment.len().saturating_sub(12))
        .filter(|&at| &fragment[at..at + 4] == b"trun")
        .map(|at| u32::from_be_bytes(fragment[at + 8..at + 12].try_into().unwrap()))
        .sum()
}

/// Whether a fragment has frames of its first track.
fn has_first_track(fragment: &[u8]) -> bool {
    fragment
        .windows(12)
        .any(|w| &w[..4] == b"tfhd" && w[8..12] == 1u32.to_be_bytes())
}

/// The segments of an HLS playlist: name and length in ms.
fn hls_segments(playlist: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut ms = 0;
    for line in playlist.lines() {
        if let Some(s) = line.strip_prefix("#EXTINF:") {
            ms = (s.trim_end_matches(',').parse::<f64>().unwrap() * 1000.0).round() as u64;
        } else if !line.is_empty() && !line.starts_with('#') {
            out.push((line.to_string(), ms));
        }
    }
    out
}

/// The segments of each representation of a DASH manifest: name and length in
/// ms.
fn dash_segments(mpd: &str) -> Vec<(String, u64)> {
    let attr = |line: &str, name: &str| -> Option<String> {
        let at = line.find(&format!("{name}=\""))? + name.len() + 2;
        Some(line[at..].split('"').next().unwrap().to_string())
    };
    let mut out = Vec::new();
    let mut lengths: Vec<u64> = Vec::new();
    let mut representation = false;
    for line in mpd.lines().map(str::trim) {
        if line.starts_with("<AdaptationSet") {
            lengths.clear();
        } else if line.starts_with("<S ") {
            let d: u64 = attr(line, "d").unwrap().parse().unwrap();
            let r: usize = attr(line, "r").map_or(0, |r| r.parse().unwrap());
            lengths.extend(std::iter::repeat_n(d, r + 1));
        } else if line.starts_with("<Representation") {
            representation = true;
        } else if representation && line.starts_with("id=") {
            let id = attr(line, "id").unwrap();
            for (i, ms) in lengths.iter().enumerate() {
                out.push((format!("fragment-{}-{id}.m4s", i + 1), *ms));
            }
            representation = false;
        }
    }
    out
}

/// A stream ends with its own last frame. The Info duration of a Matroska
/// file is its longest track's: here a subtitle past the end of the film, or
/// an audio track that is not served. A Cues load listed segments up to there,
/// and the last held no frame: a player waited for it at the end of the film
/// and never ended. With the stored probe it lists the segments the
/// whole-file parse does, each with frames, and nothing after them answers.
/// Audio that ends before or after the video keeps every frame, and every
/// fragment with video has a picture.
#[test]
fn a_cues_load_ends_with_the_last_frame_of_the_served_tracks() {
    let Some(bin) = find_bin("ffmpeg") else {
        return;
    };
    let film = |name, video_s, audio_s, subtitle_s, second_audio_s| Film {
        name,
        video_s,
        audio_s,
        subtitle_s,
        second_audio_s,
        gop: "24",
    };
    // A key frame every 3 s: the segments end on them, not each 4 s.
    let sparse = |name, video_s, audio_s| Film {
        gop: "72",
        ..film(name, video_s, audio_s, None, None)
    };
    let films = [
        film("subtitle.mkv", "10", "9.9", Some(11), None),
        film("second_audio.mkv", "10", "10.02", None, Some("14")),
        film("short_audio.mkv", "10", "7.5", Some(11), None),
        film("long_audio.mkv", "7.5", "10", Some(13), None),
        film("boundary.mkv", "8", "7.99", Some(9), None),
        film("plain.mkv", "10", "10", None, None),
        // The end of an audio frame past the video, and a last key frame (at
        // 9 s) past the start of the last audio frame: no segment of their own.
        sparse("audio_past_1.mkv", "8.5", "8.42"),
        sparse("audio_past_2.mkv", "8.5", "8.44"),
        sparse("audio_past_3.mkv", "8.5", "8.46"),
        sparse("last_key_1.mkv", "9.1", "8.92"),
        sparse("last_key_2.mkv", "9.1", "8.94"),
        sparse("last_key_3.mkv", "9.1", "8.96"),
        sparse("last_key_4.mkv", "9.1", "8.98"),
    ];
    let dir = tempfile::tempdir().unwrap();
    for film in &films {
        make_film(&bin, dir.path(), film);
    }
    let source: Arc<dyn Source> = Arc::new(DirSource::new(dir.path().to_str().unwrap()));
    let prober = engine(source.clone(), true);
    let probes = Arc::new(super::transcode_grid_tests::JsonProbes::default());
    for film in &films {
        let info = probe(&prober, film.name).unwrap();
        probes
            .0
            .lock()
            .unwrap()
            .insert(film.name.to_string(), serde_json::to_string(&info).unwrap());
    }
    let mut cues = engine(source.clone(), true);
    cues.set_stored_probe(Arc::new(crate::api::StoredProbes(probes)));
    let cues = Arc::new(cues);
    let unprobed = Arc::new(engine(source.clone(), true));
    let whole = Arc::new(engine(source, false));

    let lists = [
        ("hls", "index-v1-a1.m3u8"),
        ("hlsfmp4", "index-v1-a1.m3u8"),
        ("hlsfmp4", "index-v1.m3u8"),
        ("hlsfmp4", "index-a1.m3u8"),
        ("dash", "manifest-v1-a1.mpd"),
    ];
    let mut over = 0;
    for film in &films {
        for (proto, list) in lists {
            let of = format!("{} {proto} {list}", film.name);
            let base = format!("/{proto}/{}/", film.name);
            let segments = |engine: &Arc<Engine>| {
                let (status, body) = get(engine, &format!("{base}{list}"));
                let text = String::from_utf8(body).unwrap();
                assert_eq!(status, 200, "{of}: {text}");
                if proto == "dash" {
                    dash_segments(&text)
                } else {
                    hls_segments(&text)
                }
            };
            let (got, want) = (segments(&cues), segments(&whole));
            assert!(!want.is_empty(), "{of}");
            let names = |s: &[(String, u64)]| s.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
            assert_eq!(names(&got), names(&want), "{of}");
            // A Cues load knows a last frame without a DefaultDuration by the
            // mean of the first ones.
            for ((name, a), (_, b)) in got.iter().zip(&want) {
                assert!(a.abs_diff(*b) <= 2, "{of} {name}: {a} ms, {b} ms");
            }
            // The video alone ends with its own last picture.
            if list == "index-v1.m3u8" {
                let ms: u64 = got.iter().map(|(_, ms)| ms).sum();
                let video = (film.video_s.parse::<f64>().unwrap() * 1000.0) as u64;
                assert!(ms.abs_diff(video) <= 100, "{of}: {ms} ms");
            }
            over += usize::from(segments(&unprobed).len() > want.len());
            for (name, _) in &got {
                let (status, body) = get(&cues, &format!("{base}{name}"));
                assert_eq!(status, 200, "{of} {name}");
                assert!(
                    body == get(&whole, &format!("{base}{name}")).1,
                    "{of} {name} differs from the whole-file parse's"
                );
                if name.ends_with(".ts") {
                    assert!(body.len() > 188 * 3, "{of} {name}: {} bytes", body.len());
                } else {
                    assert!(frames_in(&body) > 0, "{of} {name} has no frames");
                    // One without a picture does not grow a player's buffer
                    // for both tracks, and the stream never ends.
                    assert!(has_first_track(&body), "{of} {name} has no picture");
                }
            }
        }
    }
    // The films reproduce what the stored probe removes.
    assert!(
        over >= 10,
        "only {over} lists were too long without a probe"
    );
}
