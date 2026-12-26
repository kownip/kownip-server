//! Ports the audio-only transcode tests (backlog B7): the master, the media
//! playlist, the init and segment routes of a `-qa` URL, plus the real-ffmpeg
//! checks over source audio codecs, seek restarts and the E-AC-3 output.
//!
//! The Go suite builds a full server over a session Manager with a fake or real
//! loopback; the port drives `httpx::Engine` with the same Manager wiring
//! (`enable_transcode`), so the routes, the hook windows and the real ffmpeg
//! output are exercised end to end.
use super::*;
use crate::source::DirSource;
use std::process::Command;
use std::sync::Arc;

fn find_bin(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn corpus() -> Option<String> {
    Some(
        std::env::var_os("VOD_TEST_CORPUS")?
            .to_string_lossy()
            .into_owned(),
    )
}

/// Rig is an engine with transcoding wired, and closes the session manager (and
/// with it any ffmpeg run) before it is dropped.
struct Rig {
    engine: Arc<Engine>,
}
impl Drop for Rig {
    fn drop(&mut self) {
        self.engine.close(Some(std::time::Duration::from_secs(5)));
        if let Some(rt) = self.engine.transcode.get() {
            rt.close(&crate::context::Context::background());
        }
    }
}
impl Rig {
    fn build(root: &str, ffmpeg: &str) -> Arc<Engine> {
        Self::build_with(root, ffmpeg, false)
    }
    fn build_with(root: &str, ffmpeg: &str, ignore_edit_list: bool) -> Arc<Engine> {
        let mut engine = Engine::new(Arc::new(DirSource::new(root)), 4000).unwrap();
        engine.set_ignore_edit_list(ignore_edit_list);
        engine
            .enable_transcode(&TranscodeOptions {
                ffmpeg: ffmpeg.into(),
                storage: "memory".into(),
                ..Default::default()
            })
            .unwrap();
        Arc::new(engine)
    }
    fn new(root: &str, ffmpeg: &str) -> Rig {
        Rig {
            engine: Self::build(root, ffmpeg),
        }
    }
    /// An engine that ignores MP4 edit lists, as the Go server and the
    /// reference do, for tests that compare with their bytes.
    fn reference(root: &str, ffmpeg: &str) -> Rig {
        Rig {
            engine: Self::build_with(root, ffmpeg, true),
        }
    }
    fn request(&self, path: &str) -> Response {
        self.engine.handle_request(&Request {
            method: "GET".into(),
            path: path.into(),
            ..Default::default()
        })
    }
    fn get(&self, path: &str) -> (u16, Vec<u8>) {
        let response = self.request(path);
        (response.status, response.body)
    }
    fn get_ok(&self, path: &str) -> Vec<u8> {
        let (status, body) = self.get(path);
        assert_eq!(
            status,
            200,
            "GET {path} = {status}: {}",
            String::from_utf8_lossy(&body)
        );
        body
    }
}

fn text(body: &[u8]) -> String {
    String::from_utf8_lossy(body).into_owned()
}

/// audio_uri returns the URI of the master's AUDIO rendition.
fn audio_uri(master: &str) -> String {
    for line in master.lines() {
        if line.starts_with("#EXT-X-MEDIA:TYPE=AUDIO") {
            let rest = &line[line.find("URI=\"").expect("audio URI") + 5..];
            return rest[..rest.find('"').unwrap()].to_string();
        }
    }
    panic!("master has no audio rendition:\n{master}");
}

/// video_uri returns the URI of the master's one video variant.
fn video_uri(master: &str) -> String {
    let mut lines = master.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("#EXT-X-STREAM-INF:") {
            return lines
                .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
                .expect("variant URI")
                .trim()
                .to_string();
        }
    }
    panic!("master has no video variant:\n{master}");
}

/// playlist_uris returns the init URI and the ordered segment URIs.
fn playlist_uris(playlist: &str) -> (String, Vec<String>) {
    let mut init = String::new();
    let mut segs = Vec::new();
    for line in playlist.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:URI=\"") {
            init = rest.trim_end_matches('"').to_string();
        } else if !line.is_empty() && !line.starts_with('#') {
            segs.push(line.to_string());
        }
    }
    assert!(
        !init.is_empty() && !segs.is_empty(),
        "playlist lacks init or segments:\n{playlist}"
    );
    (init, segs)
}

/// fetch_audio_rendition follows a -qa master to its rendition playlist and
/// returns the playlist's init and segment URIs.
fn fetch_audio_rendition(engine: &Arc<Engine>, id: &str, token: &str) -> (String, Vec<String>) {
    let request = |path: &str| -> Vec<u8> {
        let response = engine.handle_request(&Request {
            method: "GET".into(),
            path: path.into(),
            ..Default::default()
        });
        assert_eq!(
            response.status,
            200,
            "GET {path} = {}: {}",
            response.status,
            String::from_utf8_lossy(&response.body)
        );
        response.body
    };
    let master = text(&request(&format!(
        "/hlsfmp4/{id}/master-v1-a1-{token}.m3u8"
    )));
    let audio = audio_uri(&master);
    let playlist = text(&request(&format!("/hlsfmp4/{id}/{audio}")));
    playlist_uris(&playlist)
}

#[derive(Default, Clone)]
struct Packet {
    size: i64,
    pts: f64,
    duration: f64,
}

#[derive(Default, Clone)]
struct StreamInfo {
    codec_type: String,
    codec_name: String,
    width: u32,
    height: u32,
}

fn run(bin: &str, args: &[&str]) -> std::process::Output {
    Command::new(bin).args(args).output().unwrap()
}

fn run_ok(bin: &str, args: &[&str]) -> std::process::Output {
    let out = Command::new(bin).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{} failed: {}",
        bin,
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn probe_audio(ffprobe: &str, path: &std::path::Path) -> (String, u32) {
    let out = run_ok(
        ffprobe,
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,channels",
            "-of",
            "csv=p=0",
            &path.to_string_lossy(),
        ],
    );
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let fields: Vec<&str> = text.split(',').collect();
    assert!(fields.len() >= 2, "ffprobe audio output {text:?}");
    (fields[0].to_string(), fields[1].parse().unwrap_or_default())
}

fn probe_streams(ffprobe: &str, path: &std::path::Path) -> Vec<StreamInfo> {
    let out = run_ok(
        ffprobe,
        &[
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,profile,level,width,height",
            "-of",
            "json",
            &path.to_string_lossy(),
        ],
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    parsed["streams"]
        .as_array()
        .map(|streams| {
            streams
                .iter()
                .map(|s| StreamInfo {
                    codec_type: s["codec_type"].as_str().unwrap_or_default().into(),
                    codec_name: s["codec_name"].as_str().unwrap_or_default().into(),
                    width: s["width"].as_u64().unwrap_or(0) as u32,
                    height: s["height"].as_u64().unwrap_or(0) as u32,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn probe_packets(ffprobe: &str, path: &std::path::Path, selector: &str) -> Vec<Packet> {
    let out = run_ok(
        ffprobe,
        &[
            "-v",
            "error",
            "-select_streams",
            selector,
            "-show_entries",
            "packet=size,pts_time,duration_time",
            "-of",
            "json",
            &path.to_string_lossy(),
        ],
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    parsed["packets"]
        .as_array()
        .map(|packets| {
            packets
                .iter()
                .map(|p| Packet {
                    size: p["size"].as_str().unwrap_or("0").parse().unwrap_or(0),
                    pts: p["pts_time"].as_str().unwrap_or("").parse().unwrap_or(0.0),
                    duration: p["duration_time"]
                        .as_str()
                        .unwrap_or("")
                        .parse()
                        .unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_parts(dir: &std::path::Path, name: &str, parts: &[&[u8]]) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut data = Vec::new();
    for part in parts {
        data.extend_from_slice(part);
    }
    std::fs::write(&path, data).unwrap();
    path
}

/// decode_cleanly requires ffmpeg to decode the whole file without any output.
fn decode_cleanly(ffmpeg: &str, path: &std::path::Path) {
    let out = run(
        ffmpeg,
        &[
            "-v",
            "error",
            "-i",
            &path.to_string_lossy(),
            "-f",
            "null",
            "-",
        ],
    );
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "decoding {}: {}\n{}",
        path.display(),
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// check_audio_continuity probes init+segment for each segment and requires the
/// boundaries to line up within one audio frame. first_index is the index of
/// segs[0] on the grid, so its expected start is first_index*segment seconds.
fn check_audio_continuity(
    ffprobe: &str,
    dir: &std::path::Path,
    init: &[u8],
    segs: &[Vec<u8>],
    first_index: usize,
    segment_seconds: f64,
    frame_seconds: f64,
) {
    let mut prev_end = f64::NAN;
    for (i, seg) in segs.iter().enumerate() {
        let path = write_parts(dir, &format!("c{}.mp4", first_index + i), &[init, seg]);
        let packets = probe_packets(ffprobe, &path, "a:0");
        assert!(
            !packets.is_empty(),
            "segment {} has no audio packets",
            first_index + i
        );
        let start = packets[0].pts;
        let want = (first_index + i) as f64 * segment_seconds;
        assert!(
            (start - want).abs() <= 2.0 * frame_seconds,
            "segment {} starts at {start:.4} s, want {want:.4} within two frames",
            first_index + i
        );
        if !prev_end.is_nan() {
            let gap = start - prev_end;
            assert!(
                gap.abs() <= frame_seconds + 0.001,
                "gap before segment {}: {gap:+.4} s, want within one frame",
                first_index + i
            );
        }
        let last = packets.last().unwrap();
        prev_end = last.pts + last.duration;
    }
}

const AAC_FRAME_SECONDS: f64 = 1024.0 / 48000.0;
const EAC3_FRAME_SECONDS: f64 = 1536.0 / 48000.0;
const SEGMENT_SECONDS: f64 = 4.0;

/// audioSource is one source audio codec of the conversion matrix.
struct AudioSource {
    name: &'static str,
    encoder: &'static str,
    args: &'static [&'static str],
    channels: u32,
    want: &'static str,
    ext: &'static str,
}

/// The codec matrix of the Go test: every source audio codec an audio
/// rendition accepts, encoded by ffmpeg into an H.264 MKV (plus one ALAC MP4).
const AUDIO_SOURCES: &[AudioSource] = &[
    AudioSource {
        name: "ac3",
        encoder: "ac3",
        args: &["-b:a", "384k"],
        channels: 6,
        want: "ac3",
        ext: "",
    },
    AudioSource {
        name: "eac3",
        encoder: "eac3",
        args: &["-b:a", "448k"],
        channels: 6,
        want: "eac3",
        ext: "",
    },
    AudioSource {
        name: "dts",
        encoder: "dca",
        args: &["-strict", "-2", "-b:a", "768k"],
        channels: 6,
        want: "dts",
        ext: "",
    },
    AudioSource {
        name: "truehd",
        encoder: "truehd",
        args: &["-strict", "-2"],
        channels: 6,
        want: "truehd",
        ext: "",
    },
    AudioSource {
        name: "flac",
        encoder: "flac",
        args: &[],
        channels: 2,
        want: "flac",
        ext: "",
    },
    AudioSource {
        name: "opus",
        encoder: "libopus",
        args: &["-b:a", "128k"],
        channels: 2,
        want: "opus",
        ext: "",
    },
    AudioSource {
        name: "vorbis",
        encoder: "vorbis",
        args: &["-strict", "-2", "-b:a", "128k"],
        channels: 2,
        want: "vorbis",
        ext: "",
    },
    AudioSource {
        name: "mp3",
        encoder: "libmp3lame",
        args: &["-b:a", "192k"],
        channels: 2,
        want: "mp3",
        ext: "",
    },
    AudioSource {
        name: "pcm_s16le",
        encoder: "pcm_s16le",
        args: &[],
        channels: 2,
        want: "pcm_s16le",
        ext: "",
    },
    AudioSource {
        name: "pcm_s24le",
        encoder: "pcm_s24le",
        args: &[],
        channels: 2,
        want: "pcm_s24le",
        ext: "",
    },
    AudioSource {
        name: "alac",
        encoder: "alac",
        args: &[],
        channels: 2,
        want: "alac",
        ext: "",
    },
    AudioSource {
        name: "mp2",
        encoder: "mp2",
        args: &["-b:a", "192k"],
        channels: 2,
        want: "mp2",
        ext: "",
    },
    AudioSource {
        name: "alac_mp4",
        encoder: "alac",
        args: &[],
        channels: 2,
        want: "alac",
        ext: ".mp4",
    },
];

fn has_encoder(ffmpeg: &str, name: &str) -> bool {
    let out = run(ffmpeg, &["-hide_banner", "-encoders"]);
    String::from_utf8_lossy(&out.stdout).contains(&format!(" {name} "))
}

/// make_audio_source writes an H.264 + audio file and returns its file name.
/// The caller skips the row when this ffmpeg lacks an encoder.
fn make_audio_source(ffmpeg: &str, dir: &std::path::Path, source: &AudioSource) -> Option<String> {
    if !has_encoder(ffmpeg, "libx264") || !has_encoder(ffmpeg, source.encoder) {
        return None;
    }
    let ext = if source.ext.is_empty() {
        ".mkv"
    } else {
        source.ext
    };
    let name = format!("avc_{}{ext}", source.name);
    let channels = source.channels.to_string();
    let mut args = vec![
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=25",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-t",
        "10",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "25",
        "-keyint_min",
        "25",
        "-sc_threshold",
        "0",
        "-c:a",
        source.encoder,
        "-ac",
        &channels,
    ];
    args.extend_from_slice(source.args);
    let path = dir.join(&name);
    let path_string = path.to_string_lossy().into_owned();
    args.push(&path_string);
    let mut out = run(ffmpeg, &args);
    if !out.status.success() {
        // ffmpeg's experimental dts encoder sometimes dies with a bus error;
        // the same command works on a second try.
        out = run(ffmpeg, &args);
    }
    assert!(
        out.status.success(),
        "make {} source: {}\n{}",
        source.name,
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    Some(name)
}

/// make_eac3_source writes an HEVC + E-AC-3 5.1 MP4 (hvc1) into dir and
/// returns its path, skipping when this ffmpeg lacks an encoder.
fn make_eac3_source(ffmpeg: &str, dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    if !has_encoder(ffmpeg, "libx265") || !has_encoder(ffmpeg, "eac3") {
        return None;
    }
    let path = dir.join(name);
    run_ok(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000",
            "-filter_complex",
            "[1:a][2:a]amerge=inputs=2,pan=5.1|FL=c0|FR=c1|FC=c0|LFE=c1|BL=c0|BR=c1[a]",
            "-t",
            "14",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-tag:v",
            "hvc1",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "log-level=none:keyint=25:min-keyint=25:scenecut=0",
            "-c:a",
            "eac3",
            "-b:a",
            "448k",
            "-ac",
            "6",
            path.to_str().unwrap(),
        ],
    );
    Some(path)
}

/// Audio that starts after the video: the converted rendition is silent until
/// then, and each segment holds the time its playlist gives it, whichever
/// segment the run starts at.
#[test]
fn late_audio_starts_with_silence_on_the_grid() {
    let (Some(ffmpeg), Some(ffprobe)) = (find_bin("ffmpeg"), find_bin("ffprobe")) else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("late.mkv");
    #[rustfmt::skip]
    run_ok(
        &ffmpeg,
        &[
            "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=20",
            "-itsoffset", "6", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=14",
            "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-preset", "ultrafast", "-g", "25",
            "-c:a", "ac3", &source.to_string_lossy(),
        ],
    );
    let root = dir.path().to_string_lossy().into_owned();
    // The first segment asked for is where the run starts.
    for order in [[0, 1, 2, 3, 4], [1, 2, 3, 4, 0], [3, 4, 0, 1, 2]] {
        let rig = Rig::new(&root, &ffmpeg);
        let (init, segments) = fetch_audio_rendition(&rig.engine, "late.mkv", "qaac2r128");
        assert_eq!(segments.len(), 5);
        let init = rig.get_ok(&format!("/hlsfmp4/late.mkv/{init}"));
        for k in order {
            let body = rig.get_ok(&format!("/hlsfmp4/late.mkv/{}", segments[k]));
            let path = write_parts(dir.path(), "segment.mp4", &[&init, &body]);
            let packets = probe_packets(&ffprobe, &path, "a:0");
            let (first, last) = (&packets[0], packets.last().unwrap());
            let (from, to) = (k as f64 * 4.0, k as f64 * 4.0 + 4.0);
            let label = format!("{order:?} segment {k}");
            assert!((first.pts - from).abs() < 0.05, "{label}: {}", first.pts);
            let end = last.pts + last.duration;
            assert!((end - to).abs() < 0.05, "{label}: ends at {end}");
            // A silent AAC frame is a few bytes; the tone's are many times that.
            let sound = |p: &&Packet| p.size > 50;
            let sounds: Vec<f64> = packets.iter().filter(sound).map(|p| p.pts).collect();
            match k {
                0 => assert!(sounds.len() < 3, "{label}: {sounds:?}"),
                1 => assert!((sounds[0] - 6.0).abs() < 0.1, "{label}: {}", sounds[0]),
                _ => assert!(sounds.len() > 100, "{label}: {}", sounds.len()),
            }
        }
    }
}

/// Every rendition of a file is on the remux's clock, whose first video frame
/// comes after the delay of its B-frames: a copied or converted audio beside a
/// remuxed or converted video is in step with it.
#[test]
fn every_rendition_starts_on_the_clock_of_the_remux() {
    let (Some(ffmpeg), Some(ffprobe)) = (find_bin("ffmpeg"), find_bin("ffprobe")) else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    for (name, b_frames) in [("b.mkv", "3"), ("p.mkv", "0")] {
        #[rustfmt::skip]
        run_ok(
            &ffmpeg,
            &[
                "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24:duration=10",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=10",
                "-c:v", "libx264", "-preset", "ultrafast", "-bf", b_frames, "-g", "48",
                "-c:a", "eac3", "-ac", "6", &dir.path().join(name).to_string_lossy(),
            ],
        );
    }
    let rig = Rig::new(&dir.path().to_string_lossy(), &ffmpeg);
    let master = text(&rig.get_ok("/hlsfmp4/b.mkv/master-v1-a1-qh180r500-qak.m3u8"));
    assert_eq!(video_uri(&master), "index-v1-qh180r500.m3u8");
    assert_eq!(audio_uri(&master), "index-a1.m3u8");
    assert!(master.contains(",ec-3\""), "{master}");
    // The key frames of the file are not those of a converted video.
    assert!(!master.contains("I-FRAME"), "{master}");
    let start = |file: &str, index: &str, stream: &str| {
        let playlist = text(&rig.get_ok(&format!("/hlsfmp4/{file}/{index}")));
        let (init, segments) = playlist_uris(&playlist);
        let part = |uri: &str| rig.get_ok(&format!("/hlsfmp4/{file}/{uri}"));
        let path = write_parts(
            dir.path(),
            "first.mp4",
            &[&part(&init), &part(&segments[0])],
        );
        let packets = probe_packets(&ffprobe, &path, stream);
        packets.iter().map(|p| p.pts).fold(f64::MAX, f64::min)
    };
    let remux = start("b.mkv", "index-v1.m3u8", "v:0");
    assert!(remux > 0.04, "the clip has no B-frame delay: {remux}");
    for (index, stream) in [
        ("index-v1-qh180r500.m3u8", "v:0"),
        ("index-a1.m3u8", "a:0"),
        ("index-a1-qaec6r448.m3u8", "a:0"),
        ("index-v1-a1-qh180r500.m3u8", "a:0"),
    ] {
        let at = start("b.mkv", index, stream);
        assert!((at - remux).abs() < 0.03, "{index}: {at}, remux {remux}");
    }
    // Without that delay the encoder's priming packet does not push it later.
    for index in ["index-v1.m3u8", "index-v1-a1-qh180r500.m3u8"] {
        assert_eq!(start("p.mkv", index, "v:0"), 0.0, "{index}");
    }
    for refused in [
        "index-a1-qak.m3u8",
        "master-v1-a1-qak.m3u8",
        "index-v1-a1-qh180r500-qak.m3u8",
        "master-v1-a1-qak-qh180r500.m3u8",
        "master-v1-a1-qh180r500-qak-qak.m3u8",
    ] {
        let (status, _) = rig.get(&format!("/hlsfmp4/b.mkv/{refused}"));
        assert!((400..500).contains(&status), "{refused}: {status}");
    }
}
