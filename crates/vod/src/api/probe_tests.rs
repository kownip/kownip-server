//! The corpus facts, goldens and ownership contract of the probe.
use super::probe::*;
use super::types::*;
use crate::context::Context;
use crate::httpx;
use crate::media;
use crate::source::DirSource;
use crate::test_support::json_numbers_as_f64;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;

fn corpus_dir() -> Option<String> {
    std::env::var_os("VOD_TEST_CORPUS").map(|path| path.to_string_lossy().into_owned())
}

fn golden_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/probe")
}

#[test]
fn probe_corpus_goldens() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let mut checked = 0;
    let mut entries: Vec<_> = std::fs::read_dir(golden_dir())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(file) = name.strip_suffix(".json") else {
            continue;
        };
        if !std::path::Path::new(&dir).join(file).exists() {
            continue;
        }
        let engine = httpx::Engine::new(Arc::new(DirSource::new(dir.clone())), 4000).unwrap();
        let (asset, version) = engine
            .probe_asset(&Context::background(), file)
            .unwrap_or_else(|error| panic!("ProbeAsset({file}): {error}"));
        let mut info = media_info_from_asset(&asset, &version);
        // Version is the File's (size, mtime, inode) fingerprint; a golden must
        // not depend on checkout metadata.
        info.version = "normalised".into();
        let want = std::fs::read_to_string(golden_dir().join(&name)).unwrap();
        assert_eq!(
            json_numbers_as_f64(serde_json::to_value(&info).unwrap()),
            json_numbers_as_f64(serde_json::from_str(&want).unwrap()),
            "golden {name} differs"
        );
        checked += 1;
    }
    assert!(checked > 0, "VOD_TEST_CORPUS set but no golden matched");
}

/// TestProbeContainerNameWebM: the EBML DocType is retained.
#[test]
fn probe_container_name_webm() {
    let mut asset = httpx::Asset {
        id: crate::source::Id::default(),
        version: String::new(),
        file_size: 0,
        mod_time: crate::gotime::Time::zero(),
        data: Vec::new(),
        frame_window: Vec::new(),
        has_stss: false,
        format: media::FormatId::MKV,
        doc_type: Vec::new(),
        tracks: Vec::new(),
        duration_millis: 0,
        subtitle: None,
        subtitle_docs: Default::default(),
        index_presence: Default::default(),
        mkv_lazy: None,
        frame_marks: Default::default(),
    };
    for (format, doc, want) in [
        (media::FormatId::MP4, "", "mp4"),
        (media::FormatId::MKV, "matroska", "matroska"),
        (media::FormatId::MKV, "webm", "webm"),
        (media::FormatId::WebVTT, "", "webvtt"),
    ] {
        asset.format = format;
        asset.doc_type = doc.as_bytes().to_vec();
        assert_eq!(container_name(&asset), want);
    }
}

/// The pinned corpus facts; the goldens above cover the same fields.
#[test]
fn probe_public_engine_matches_goldens() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let engine = super::engine::new(super::engine::Options {
        root: dir,
        segment_duration_ms: 4000,
        ..Default::default()
    })
    .unwrap();
    let info = engine.probe(&Context::background(), "avc_aac.mp4").unwrap();
    assert_eq!(info.id, "avc_aac.mp4");
    assert_eq!(info.container, "mp4");
    assert_eq!(info.duration_ms, 12021);
    assert_eq!(info.bitrate_bps, 2133700);
    assert!(info.extra.is_none(), "MP4 must not carry Extra");
    assert_eq!(info.tracks.len(), 2);
    let video = &info.tracks[0];
    assert_eq!(
        (
            video.track_type.as_str(),
            video.codec_name.as_str(),
            video.number
        ),
        (TRACK_VIDEO, "h264", 1)
    );
    assert_eq!(video.codec, "avc1.42c01e");
    assert_eq!(
        video
            .video
            .as_ref()
            .map(|v| (v.width, v.height, v.frame_rate)),
        Some((640, 360, 30.0))
    );
    // MKV carries Extra, never None there.
    let mkv = engine.probe(&Context::background(), "avc_aac.mkv").unwrap();
    assert_eq!(mkv.container, "matroska");
    assert!(mkv.extra.is_some());
}

/// The remaining pinned corpus rows; the goldens pin the full JSON.
#[test]
fn probe_corpus_pins() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let engine = httpx::Engine::new(Arc::new(DirSource::new(dir.clone())), 4000).unwrap();
    struct Want {
        name: &'static str,
        container: &'static str,
        duration_ms: u64,
        bitrate_bps: u64,
        tracks: usize,
    }
    for want in [
        Want {
            name: "avc_aac.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 2133700,
            tracks: 2,
        },
        Want {
            name: "avc_aac_2audio.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 2230791,
            tracks: 3,
        },
        Want {
            name: "avc_aac_allkey.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 3231494,
            tracks: 2,
        },
        Want {
            name: "avc_aac_faststart.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 2133700,
            tracks: 2,
        },
        Want {
            name: "avc_aac_negcts.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 911528,
            tracks: 2,
        },
        Want {
            name: "avc_aac_vfr.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 1965836,
            tracks: 2,
        },
        Want {
            name: "avc_ac3.mp4",
            container: "mp4",
            duration_ms: 12000,
            bitrate_bps: 2197263,
            tracks: 2,
        },
        Want {
            name: "hevc_aac.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 690131,
            tracks: 2,
        },
        Want {
            name: "tiny_3s.mp4",
            container: "mp4",
            duration_ms: 3021,
            bitrate_bps: 711962,
            tracks: 2,
        },
        Want {
            name: "vp9_opus.mp4",
            container: "mp4",
            duration_ms: 12007,
            bitrate_bps: 462200,
            tracks: 2,
        },
        Want {
            name: "bunny_qt.mov",
            container: "mp4",
            duration_ms: 10069,
            bitrate_bps: 2365517,
            tracks: 2,
        },
        Want {
            name: "avc_aac.mkv",
            container: "matroska",
            duration_ms: 12021,
            bitrate_bps: 2130951,
            tracks: 2,
        },
        Want {
            name: "avc_flac.mkv",
            container: "matroska",
            duration_ms: 12000,
            bitrate_bps: 2109197,
            tracks: 2,
        },
        Want {
            name: "vp9_opus.mkv",
            container: "matroska",
            duration_ms: 12008,
            bitrate_bps: 444428,
            tracks: 2,
        },
        Want {
            name: "avc_aac_nocues.mkv",
            container: "matroska",
            duration_ms: 12031,
            bitrate_bps: 2129893,
            tracks: 2,
        },
        Want {
            name: "avc_aac_subs.mkv",
            container: "matroska",
            duration_ms: 12021,
            bitrate_bps: 2131879,
            tracks: 5,
        },
        Want {
            name: "avc_aac_movtext.mp4",
            container: "mp4",
            duration_ms: 12021,
            bitrate_bps: 2134692,
            tracks: 4,
        },
        Want {
            name: "subs_en.vtt",
            container: "webvtt",
            duration_ms: 11000,
            bitrate_bps: 169,
            tracks: 1,
        },
    ] {
        let (asset, version, extra) = engine
            .probe_asset_extra(&Context::background(), want.name, true)
            .unwrap_or_else(|error| panic!("ProbeAsset({}): {error}", want.name));
        let info = media_info_from_asset_extra(&asset, &version, extra.as_ref());
        assert_eq!(info.container, want.container, "{}", want.name);
        assert_eq!(info.duration_ms, want.duration_ms, "{}", want.name);
        assert_eq!(info.bitrate_bps, want.bitrate_bps, "{}", want.name);
        assert_eq!(info.tracks.len(), want.tracks, "{}", want.name);
        assert!(!info.version.is_empty(), "{}", want.name);
        // The vfr fixture reports 0, never the min-frame rate (audit §4.2 #4).
        if want.name == "avc_aac_vfr.mp4" {
            assert_eq!(info.tracks[0].video.as_ref().unwrap().frame_rate, 0.0);
        }
        // MKV keeps one tick of tolerance (audit §4.2 #3), and its rate is
        // DefaultDuration's, not 1000/33 of the rounded ticks (V-S2).
        if want.name == "avc_aac.mkv" {
            let rate = info.tracks[0].video.as_ref().unwrap().frame_rate;
            assert_eq!(rate, 30.0);
        }
    }
}

/// ffprobe's JSON subset used by the two oracles below.
#[derive(Debug, Default, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    format: FfprobeFormat,
}
#[derive(Debug, Default, Deserialize)]
struct FfprobeFormat {
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}
#[derive(Debug, Default, Deserialize)]
struct FfprobeStream {
    #[serde(default)]
    index: i64,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    #[serde(default)]
    channels: i64,
    #[serde(default)]
    sample_rate: Option<String>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}
#[derive(Debug, Default, Deserialize)]
struct FfprobeMeta {
    #[serde(default)]
    format: FfprobeMetaFormat,
    #[serde(default)]
    chapters: Vec<FfprobeChapter>,
    #[serde(default)]
    streams: Vec<FfprobeStream>,
}
#[derive(Debug, Default, Deserialize)]
struct FfprobeMetaFormat {
    #[serde(default)]
    tags: BTreeMap<String, String>,
}
#[derive(Debug, Default, Deserialize)]
struct FfprobeChapter {
    #[serde(default)]
    start: i64,
    #[serde(default)]
    end: i64,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

fn find_bin(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn ffprobe_json(ffprobe: &str, args: &[&str], path: &std::path::Path) -> String {
    let output = Command::new(ffprobe)
        .args(args)
        .arg(path)
        .output()
        .unwrap_or_else(|error| panic!("ffprobe {}: {error}", path.display()));
    assert!(
        output.status.success(),
        "ffprobe {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("ffprobe JSON is UTF-8")
}

fn ffprobe_seconds(value: Option<&String>) -> Option<f64> {
    let value = value?;
    if value.is_empty() || value == "N/A" {
        return None;
    }
    value.parse().ok()
}

fn abs_millis(a: f64, b: f64) -> f64 {
    (a - b).abs()
}

fn edit_list_file(name: &str) -> bool {
    matches!(
        name,
        "avc_aac.mp4"
            | "avc_aac_2audio.mp4"
            | "avc_aac_allkey.mp4"
            | "avc_aac_faststart.mp4"
            | "avc_aac_negcts.mp4"
            | "avc_aac_vfr.mp4"
            | "hevc_aac.mp4"
            | "tiny_3s.mp4"
            | "vp9_opus.mp4"
            | "bunny_qt.mov"
    )
}

fn meta_pairs(tags: &BTreeMap<String, String>, skip: &[&str]) -> Vec<String> {
    tags.iter()
        .filter(|(name, _)| !skip.contains(&name.as_str()))
        .map(|(name, value)| format!("{name}={value}"))
        .collect()
}

fn meta_item_pairs(tags: &[Tag], track: i64) -> Vec<String> {
    let mut out = Vec::new();
    for tag in tags {
        if tag.track_number != track {
            continue;
        }
        for item in &tag.items {
            out.push(format!("{}={}", item.name, item.value));
        }
    }
    out.sort();
    out
}

/// The B1 metadata oracle, including the
/// other corpus Matroska/WebM files.
#[test]
fn probe_meta_matches_ffprobe() {
    let Some(ffprobe) = find_bin("ffprobe") else {
        return;
    };
    let Some(dir) = corpus_dir() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let src = dir.parent().unwrap().join("src");
    const NAME: &str = "avc_aac_meta.mkv";
    if !dir.join(NAME).exists() {
        return;
    }
    let engine = super::engine::new(super::engine::Options {
        root: dir.to_string_lossy().into_owned(),
        ..Default::default()
    })
    .unwrap();
    let ctx = Context::background();
    let info = engine.probe(&ctx, NAME).unwrap();
    let extra = info.extra.as_ref().expect("Extra is None for Matroska");
    let text = ffprobe_json(
        &ffprobe,
        &[
            "-v",
            "error",
            "-show_format",
            "-show_chapters",
            "-show_streams",
            "-of",
            "json",
        ],
        &dir.join(NAME),
    );
    let want: FfprobeMeta = serde_json::from_str(&text).unwrap();

    assert_eq!(
        extra.title,
        want.format.tags.get("title").cloned().unwrap_or_default(),
        "Title"
    );
    assert_eq!(
        extra.writing_app,
        want.format.tags.get("encoder").cloned().unwrap_or_default(),
        "WritingApp"
    );
    assert_eq!(
        meta_item_pairs(&extra.tags, 0),
        meta_pairs(&want.format.tags, &["title", "encoder"]),
        "global tags"
    );
    for stream in &want.streams {
        if stream.tags.contains_key("filename") {
            continue;
        }
        assert_eq!(
            meta_item_pairs(&extra.tags, stream.index + 1),
            meta_pairs(&stream.tags, &["language", "title"]),
            "stream {} ({}) tags",
            stream.index,
            stream.codec_type
        );
    }
    assert!(
        meta_item_pairs(&extra.tags, 2).contains(&"COMMENT=per-stream tag".to_string()),
        "audio track tags: {:?}",
        meta_item_pairs(&extra.tags, 2)
    );

    assert_eq!(extra.chapters.len(), want.chapters.len(), "chapter count");
    for (i, chapter) in want.chapters.iter().enumerate() {
        let got = &extra.chapters[i];
        assert_eq!(
            (got.start_ms, got.end_ms),
            (
                (chapter.start / 1_000_000) as u64,
                (chapter.end / 1_000_000) as u64
            ),
            "chapter {i} times"
        );
        assert_eq!(
            got.title,
            chapter.tags.get("title").cloned().unwrap_or_default(),
            "chapter {i} title"
        );
        assert_eq!(got.edition, 1, "chapter {i} edition");
    }

    let mut want_attachments: Vec<&String> = Vec::new();
    for stream in &want.streams {
        if let Some(filename) = stream.tags.get("filename") {
            want_attachments.push(filename);
        }
    }
    assert_eq!(
        extra.attachments.len(),
        want_attachments.len(),
        "attachment count"
    );
    for (i, filename) in want_attachments.iter().enumerate() {
        let got = &extra.attachments[i];
        let mime = want
            .streams
            .iter()
            .find(|s| s.tags.get("filename") == Some(*filename))
            .and_then(|s| s.tags.get("mimetype"))
            .cloned()
            .unwrap_or_default();
        let size = std::fs::metadata(dir.parent().unwrap().join("src").join(filename))
            .unwrap()
            .len() as i64;
        assert_eq!(
            (
                got.index,
                got.name.as_str(),
                got.mime_type.as_str(),
                got.size_bytes
            ),
            (i as i64, filename.as_str(), mime.as_str(), size),
            "attachment {i}"
        );
    }

    for (i, filename) in want_attachments.iter().enumerate() {
        let mut reader = engine.read_attachment(&ctx, NAME, i as i64).unwrap();
        let got = reader.read_to_end().unwrap();
        let want_bytes = std::fs::read(src.join(filename)).unwrap();
        assert_eq!(got, want_bytes, "attachment {i} ({filename}) bytes");
    }
    for bad in [want_attachments.len() as i64, -1] {
        let error = match engine.read_attachment(&ctx, NAME, bad) {
            Ok(_) => panic!("ReadAttachment({bad}) succeeded"),
            Err(error) => error,
        };
        assert!(
            error.is(&crate::source::ERR_NOT_FOUND),
            "ReadAttachment({bad}) error {error} is not ErrNotFound"
        );
    }

    check_other_corpus_meta(&ffprobe, &engine, &dir, NAME);
}

/// Every other Matroska/WebM fixture probes and agrees with ffprobe on title,
/// chapter count and attachment count. An MP4 fixture has an Extra for its
/// chapters only, a WebVTT one has none.
fn check_other_corpus_meta(
    ffprobe: &str,
    engine: &super::engine::Engine,
    dir: &std::path::Path,
    skip: &str,
) {
    let ctx = Context::background();
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    for name in entries {
        if name == skip || std::path::Path::new(&name).is_dir() {
            continue;
        }
        let ext = std::path::Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "mkv" | "webm" | "mp4" | "vtt") {
            continue;
        }
        let info = engine
            .probe(&ctx, &name)
            .unwrap_or_else(|error| panic!("Probe({name}): {error}"));
        if ext == "vtt" {
            assert!(info.extra.is_none(), "{name}: Extra for a {ext} file");
            continue;
        }
        let text = ffprobe_json(
            ffprobe,
            &[
                "-v",
                "error",
                "-show_format",
                "-show_chapters",
                "-show_streams",
                "-of",
                "json",
            ],
            &dir.join(&name),
        );
        let want: FfprobeMeta = serde_json::from_str(&text).unwrap();
        if ext == "mp4" {
            let chapters = info.extra.as_ref().map(|extra| extra.chapters.len());
            let count = want.chapters.len();
            assert_eq!(chapters, (count > 0).then_some(count), "{name}: chapters");
            continue;
        }
        let extra = info
            .extra
            .as_ref()
            .unwrap_or_else(|| panic!("{name}: Extra is None for Matroska/WebM"));
        assert_eq!(
            extra.title,
            want.format.tags.get("title").cloned().unwrap_or_default(),
            "{name}: title"
        );
        assert_eq!(
            extra.chapters.len(),
            want.chapters.len(),
            "{name}: chapters"
        );
        let attachments = want
            .streams
            .iter()
            .filter(|s| s.tags.contains_key("filename"))
            .count();
        assert_eq!(extra.attachments.len(), attachments, "{name}: attachments");
    }
}

/// ffmpeg writes both forms of chapters into an MP4 file, and with
/// `disable_chpl` the text track alone.
#[test]
fn mp4_chapters_match_ffprobe() {
    let (Some(ffmpeg), Some(ffprobe)) = (find_bin("ffmpeg"), find_bin("ffprobe")) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let titles = ["Opening", "Épisode 二", "Credits"];
    let mut meta = ";FFMETADATA1\n".to_string();
    for (i, title) in titles.iter().enumerate() {
        let (start, end) = (i * 1500, (i + 1) * 1500);
        meta += &format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={title}\n");
    }
    let meta_path = dir.path().join("meta.txt");
    std::fs::write(&meta_path, meta).unwrap();
    let engine = super::engine::new(super::engine::Options {
        root: dir.path().to_string_lossy().into_owned(),
        ..Default::default()
    })
    .unwrap();
    for (name, flags) in [("both.mp4", "+faststart"), ("track.mp4", "+disable_chpl")] {
        let path = dir.path().join(name);
        let done = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "sine=d=4.5", "-i"])
            .arg(&meta_path)
            .args(["-map", "0", "-map_chapters", "1", "-c:a", "aac"])
            .args(["-movflags", flags])
            .arg(&path)
            .status();
        assert!(done.unwrap().success(), "{name}");
        let args = ["-v", "error", "-show_chapters", "-of", "json"];
        let want: serde_json::Value =
            serde_json::from_str(&ffprobe_json(&ffprobe, &args, &path)).unwrap();
        let want: Vec<_> = want["chapters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let start: f64 = c["start_time"].as_str().unwrap().parse().unwrap();
                let title = c["tags"]["title"].as_str().unwrap().to_string();
                ((start * 1000.0).round() as u64, title)
            })
            .collect();
        assert_eq!(want.len(), titles.len(), "{name}");
        let info = engine.probe(&Context::background(), name).unwrap();
        let chapters = info.extra.expect("chapters").chapters;
        let got: Vec<_> = chapters
            .into_iter()
            .map(|c| (c.start_ms, c.title))
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

/// Matroska DateUTC counts nanoseconds from 2001-01-01T00:00:00Z.
#[test]
fn extra_from_mkv_date_utc_uses_2001_epoch() {
    let table: [(i64, &str); 10] = [
        (0, "2001-01-01T00:00:00Z"),
        (1, "2001-01-01T00:00:00Z"),
        (-1, "2000-12-31T23:59:59Z"),
        (999_999_999, "2001-01-01T00:00:00Z"),
        (86_400_000_000_000, "2001-01-02T00:00:00Z"),
        (-86_400_000_000_000, "2000-12-31T00:00:00Z"),
        (774_000_000_000_000_000, "2025-07-12T08:00:00Z"),
        (743_640_960_000_000_000, "2024-07-25T22:56:00Z"),
        (i64::MAX, "2293-04-11T23:47:16Z"),
        (i64::MIN, "1708-09-22T00:12:43Z"),
    ];
    for (nanos, want) in table {
        let extra = crate::mkv::Extra {
            date_utc_nanos: Some(nanos),
            ..Default::default()
        };
        assert_eq!(extra_from_mkv(&extra).date_utc, want, "nanos {nanos}");
    }
    let none = crate::mkv::Extra::default();
    assert_eq!(extra_from_mkv(&none).date_utc, "");
}

/// The engine reads the last frames of the stored probe of the version it
/// loads, by track position, for video and audio tracks only; a probe of
/// another version, or none, gives nothing.
#[test]
fn stored_probes_give_the_last_frames_of_the_loaded_version() {
    use crate::httpx::{StoredLastFrame, StoredProbe};
    struct One(MediaInfo);
    impl ProbeStore for One {
        fn get(&self, id: &crate::source::Id) -> crate::error::Result<Option<MediaInfo>> {
            Ok((id.as_str() == Some("film.mkv")).then(|| self.0.clone()))
        }
    }
    let track = |index: i64, kind: &str, last: Option<LastFrameStart>| Track {
        index,
        track_type: kind.into(),
        last_frame_start: last,
        ..Track::default()
    };
    let stored = StoredProbes(Arc::new(One(MediaInfo {
        version: "v1".into(),
        tracks: vec![
            track(
                0,
                TRACK_VIDEO,
                Some(LastFrameStart::At {
                    ticks: 5958,
                    timescale: 1000,
                }),
            ),
            track(1, TRACK_SUBTITLE, Some(LastFrameStart::NoFrames)),
            track(2, TRACK_AUDIO, Some(LastFrameStart::NoFrames)),
            track(3, TRACK_AUDIO, None),
        ],
        ..MediaInfo::default()
    })));
    let film = crate::source::Id::new("film.mkv");
    assert_eq!(
        stored.last_frames(&film, "v1").unwrap(),
        Some(vec![
            StoredLastFrame {
                track: 0,
                media_type: media::MediaType::Video,
                timescale: 1000,
                frame: media::LastFrame::Starts(5958),
            },
            StoredLastFrame {
                track: 2,
                media_type: media::MediaType::Audio,
                timescale: 0,
                frame: media::LastFrame::NoFrames,
            },
        ])
    );
    assert_eq!(stored.last_frames(&film, "v2").unwrap(), None);
    assert_eq!(
        stored
            .last_frames(&crate::source::Id::new("other.mkv"), "v1")
            .unwrap(),
        None
    );
}
