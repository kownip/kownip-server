//! Cues-driven Matroska loading (`cues.rs`): what it reads, and that the
//! segments it builds are the whole-file path's, byte for byte.
use super::*;
use crate::{
    context::Context,
    error::{Error, Result},
    gotime::Time,
    source::{Access, File, Id, Source},
};
use std::sync::{Arc, Mutex};

/// Records the byte range of every read through the files it opens, and
/// the access hint each read carried (a plain `read_at` is `Sequential`).
struct RecordingSource {
    inner: Arc<dyn Source>,
    reads: Arc<Mutex<Vec<(u64, u64)>>>,
    access: Arc<Mutex<Vec<Access>>>,
}
struct RecordingFile {
    file: Box<dyn File>,
    reads: Arc<Mutex<Vec<(u64, u64)>>>,
    access: Arc<Mutex<Vec<Access>>>,
}
impl Source for RecordingSource {
    fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
        Ok(Box::new(RecordingFile {
            file: self.inner.open(ctx, id)?,
            reads: self.reads.clone(),
            access: self.access.clone(),
        }))
    }
}
impl File for RecordingFile {
    fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.read_at_access(p, off, Access::Sequential)
    }
    fn read_at_access(&self, p: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
        let (n, err) = self.file.read_at_access(p, off, access);
        self.reads.lock().unwrap().push((off as u64, n as u64));
        self.access.lock().unwrap().push(access);
        (n, err)
    }
    fn close(&self) -> Result<()> {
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

fn corpus() -> Option<String> {
    std::env::var_os("VOD_TEST_CORPUS").map(|c| c.to_string_lossy().into_owned())
}

fn engine(root: &str, cues_min_size: u64) -> (Arc<Engine>, Arc<Mutex<Vec<(u64, u64)>>>) {
    let (engine, reads, _) = engine_with_access(root, cues_min_size);
    (engine, reads)
}

type AccessLog = Arc<Mutex<Vec<Access>>>;
fn engine_with_access(
    root: &str,
    cues_min_size: u64,
) -> (Arc<Engine>, Arc<Mutex<Vec<(u64, u64)>>>, AccessLog) {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let access = Arc::new(Mutex::new(Vec::new()));
    let source = RecordingSource {
        inner: Arc::new(crate::source::DirSource::new(root.to_string())),
        reads: reads.clone(),
        access: access.clone(),
    };
    let mut engine = Engine::new(Arc::new(source), 4000).unwrap();
    engine.set_mkv_cues_min_size(cues_min_size);
    (Arc::new(engine), reads, access)
}

fn get(engine: &Arc<Engine>, path: &str) -> Response {
    engine.handle_request(&Request {
        method: "GET".into(),
        path: path.into(),
        ..Default::default()
    })
}

fn take(reads: &Mutex<Vec<(u64, u64)>>) -> Vec<(u64, u64)> {
    std::mem::take(&mut *reads.lock().unwrap())
}

fn total(reads: &[(u64, u64)]) -> u64 {
    reads.iter().map(|r| r.1).sum()
}

// avc_aac.mkv (pinned in tests/corpus/files.sha256): Segment payload at 52,
// one cue per second at these cluster positions, Cues at 3201771 (the end).
const SEGMENT_DATA: u64 = 52;
const CUE_CLUSTERS: [u64; 12] = [
    702, 256889, 515178, 785286, 1069237, 1334262, 1597367, 1869114, 2145908, 2405343, 2663085,
    2930496,
];
const CUES_AT: u64 = 3201771;
const HEAD: u64 = 64 << 10;
/// The last cue interval: the clusters from the last cue to the Cues. The
/// probe reads them for each track's last frame (`measure_last_frames`).
const LAST_INTERVAL: std::ops::Range<u64> = SEGMENT_DATA + CUE_CLUSTERS[11]..CUES_AT;

/// A read inside the last cue interval.
fn in_last_interval(off: u64, n: u64) -> bool {
    off >= LAST_INTERVAL.start && off + n <= LAST_INTERVAL.end
}

#[test]
fn cues_load_reads_metadata_and_segment_reads_its_clusters() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac.mkv";
    let size = std::fs::metadata(format!("{root}/{name}")).unwrap().len();
    let seg = format!("/hls/{name}/seg-2-v1-a1.ts");

    // Before: the whole-file scan.
    let (full, full_reads) = engine(&root, u64::MAX);
    full.probe_asset(&Context::background(), name).unwrap();
    let full_probe = take(&full_reads);
    let (full, full_reads) = engine(&root, u64::MAX);
    let full_body = get(&full, &seg);
    assert_eq!(full_body.status, 200);
    let full_seg = take(&full_reads);
    assert!(
        total(&full_probe) >= size - HEAD,
        "the whole-file probe reads the clusters"
    );

    // After: the Cues load.
    let (lazy, lazy_reads) = engine(&root, 0);
    lazy.probe_asset(&Context::background(), name).unwrap();
    let probe = take(&lazy_reads);
    let cluster_start = SEGMENT_DATA + CUE_CLUSTERS[0];
    for &(off, n) in &probe {
        // The identification head is always read; besides the SeekHead,
        // Info, Tracks and Cues, only the last cue interval is: the end of
        // the file, for each track's last frame.
        assert!(
            off + n <= HEAD
                || off + n <= cluster_start
                || off >= CUES_AT - 4096
                || in_last_interval(off, n),
            "probe read [{off},+{n}) touches the clusters before the last cue"
        );
    }
    let last_interval = LAST_INTERVAL.end - LAST_INTERVAL.start;
    assert!(
        total(&probe) < 2 * HEAD + last_interval,
        "probe read {} bytes",
        total(&probe)
    );

    // Manifests read nothing past the load.
    let (lazy, lazy_reads) = engine(&root, 0);
    assert_eq!(get(&lazy, &format!("/hls/{name}/index.m3u8")).status, 200);
    assert_eq!(
        get(&lazy, &format!("/dash/{name}/manifest.mpd")).status,
        200
    );
    assert!(total(&take(&lazy_reads)) < 2 * HEAD);

    // The first segment request reads the timeline constants once (the
    // first two cue intervals); later segments read only their clusters.
    assert_eq!(
        get(&lazy, &format!("/hls/{name}/seg-1-v1-a1.ts")).status,
        200
    );
    let first = take(&lazy_reads);
    let body = get(&lazy, &seg);
    assert_eq!(body.status, 200);
    let segment = take(&lazy_reads);
    assert_eq!(
        body.body, full_body.body,
        "Cues segment differs from whole-file"
    );
    // seg-2 is [4 s, 8 s): from the 4 s cue to one cue past the first cue at
    // or after 8 s (9 s), plus the planner's extra bytes.
    let lo = SEGMENT_DATA + CUE_CLUSTERS[4];
    let hi = SEGMENT_DATA + CUE_CLUSTERS[10] + 4096;
    for &(off, n) in &segment {
        assert!(
            off >= lo && off + n <= hi,
            "segment read [{off},+{n}) outside [{lo},{hi})"
        );
    }
    eprintln!(
        "{name} ({size} B): probe whole-file {} reads / {} B, cues {} reads / {} B; \
         seg-2 whole-file (cold) {} reads / {} B, cues {} reads / {} B \
         (first segment incl. timeline {} reads / {} B)",
        full_probe.len(),
        total(&full_probe),
        probe.len(),
        total(&probe),
        full_seg.len(),
        total(&full_seg),
        segment.len(),
        total(&segment),
        first.len(),
        total(&first),
    );
}

/// The extras read (moss always asks for them) must not walk the Clusters
/// either: avc_aac.mkv's SeekHead lists no Chapters or Attachments, which
/// once sent the search through every top-level header to the end of the
/// file (one seek each on a remote source). Only the head and the tail from
/// the Cues are read, and by the probe the last cue interval (for each
/// track's last frame); the attachment lookup reads no cluster.
#[test]
fn cues_probe_extras_skip_the_clusters() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac.mkv";
    let size = std::fs::metadata(format!("{root}/{name}")).unwrap().len();
    let cluster_start = SEGMENT_DATA + CUE_CLUSTERS[0];
    // The probe also reads the last cue interval, for each track's last
    // frame; the attachment lookup reads no cluster at all.
    let check = |what: &str, reads: &[(u64, u64)], last_interval: bool| {
        for &(off, n) in reads {
            assert!(
                off + n <= HEAD
                    || off <= cluster_start
                    || off >= CUES_AT
                    || (last_interval && in_last_interval(off, n)),
                "{what} read [{off},+{n}) lands in the clusters"
            );
        }
        let tail = if last_interval {
            LAST_INTERVAL.end - LAST_INTERVAL.start
        } else {
            0
        };
        assert!(
            total(reads) <= HEAD + (size - CUES_AT) + 4096 + tail,
            "{what} read {} bytes in {} reads",
            total(reads),
            reads.len()
        );
    };

    let (lazy, reads) = engine(&root, 0);
    let (_, _, extra) = lazy
        .probe_asset_extra(&Context::background(), name, true)
        .unwrap();
    let extra = extra.expect("MKV extras");
    assert!(!extra.tags.is_empty(), "the Tags before the Clusters");
    let probe = take(&reads);
    check("probe", &probe, true);

    assert!(lazy
        .read_attachment(&Context::background(), name, 0)
        .is_err());
    check("read_attachment", &take(&reads), false);
    eprintln!(
        "{name} ({size} B): probe with extras {} reads / {} B",
        probe.len(),
        total(&probe)
    );
}

fn segment_count(engine: &Arc<Engine>, path: &str) -> usize {
    let body = get(engine, path).body;
    String::from_utf8_lossy(&body)
        .lines()
        .filter(|l| l.starts_with("#EXTINF"))
        .count()
}

#[test]
fn cues_segments_match_whole_file() {
    let Some(root) = corpus() else { return };
    for ignore_edit_list in [false, true] {
        for name in [
            "avc_aac.mkv",
            "avc_aac_meta.mkv",
            "avc_flac.mkv",
            "vp9_opus.mkv",
        ] {
            let make = |min| {
                let (e, _) = engine(&root, min);
                let mut e = Arc::try_unwrap(e).ok().unwrap();
                e.set_ignore_edit_list(ignore_edit_list);
                Arc::new(e)
            };
            let full = make(u64::MAX);
            let lazy = make(0);
            let mut paths = Vec::new();
            // The last segment is the one place the two may differ: a Cues
            // load ends every track at the Info duration, a whole-file load at
            // its last frame (avc_aac.mkv: 12.021 s against 12.031 s).
            let compared = |playlist: &str| {
                let f = segment_count(&full, &format!("/{playlist}/{name}/index-v1-a1.m3u8"));
                let l = segment_count(&lazy, &format!("/{playlist}/{name}/index-v1-a1.m3u8"));
                assert!(
                    f.abs_diff(l) <= 1,
                    "{name} {playlist}: {f} against {l} segments"
                );
                if l > 0 {
                    // MPEG-TS has no VP9, so its HLS is fMP4 on both paths.
                    let ts = playlist == "hls" && name != "vp9_opus.mkv";
                    let ext = if ts { "ts" } else { "m4s" };
                    let last = get(&lazy, &format!("/{playlist}/{name}/seg-{l}-v1-a1.{ext}"));
                    assert_eq!(last.status, 200, "{name} {playlist} last segment");
                }
                f.min(l).saturating_sub(1)
            };
            let ts = compared("hls");
            let fmp4 = compared("hlsfmp4");
            for i in 1..=ts {
                paths.push(format!("/hls/{name}/seg-{i}-v1-a1.ts"));
                paths.push(format!("/hls/{name}/seg-{i}-v1.ts"));
                paths.push(format!("/hls/{name}/seg-{i}-a1.ts"));
                paths.push(format!("/dash/{name}/fragment-{i}-v1-x3.m4s"));
                paths.push(format!("/dash/{name}/fragment-{i}-a1-x3.m4s"));
            }
            for i in 1..=fmp4 {
                paths.push(format!("/hlsfmp4/{name}/seg-{i}-v1-a1.m4s"));
            }
            // Init segments carry the durations (Info against last frame)
            // and the esds bitrates (unknown without frames): same layout,
            // different values.
            for init in [
                format!("/hlsfmp4/{name}/init-v1-a1.mp4"),
                format!("/dash/{name}/init-v1-x3.mp4"),
                format!("/dash/{name}/init-a1-x3.mp4"),
            ] {
                let (a, b) = (get(&full, &init), get(&lazy, &init));
                assert_eq!((a.status, a.body.len()), (b.status, b.body.len()), "{init}");
            }
            let mut diffs = Vec::new();
            for path in &paths {
                let (a, b) = (get(&full, path), get(&lazy, path));
                if a.status != b.status || a.body != b.body {
                    diffs.push(format!(
                        "{path}: whole-file {} {} B, cues {} {} B",
                        a.status,
                        a.body.len(),
                        b.status,
                        b.body.len()
                    ));
                }
            }
            assert!(
                diffs.is_empty(),
                "ignore_edit_list={ignore_edit_list}:\n{}",
                diffs.join("\n")
            );
        }
    }
}

#[test]
fn cues_policy_edges() {
    let Some(root) = corpus() else { return };
    let (lazy, _) = engine(&root, 0);
    // No Cues: always the whole-file scan, so everything is served.
    let nocues = lazy
        .probe_asset(&Context::background(), "avc_aac_nocues.mkv")
        .unwrap()
        .0;
    assert!(nocues.mkv_lazy.is_none());
    assert!(!nocues.tracks[0].frames.is_empty());
    // A Cues load has no I-frames playlist.
    let cued = lazy
        .probe_asset(&Context::background(), "avc_aac.mkv")
        .unwrap()
        .0;
    assert!(cued.mkv_lazy.is_some());
    assert!(cued.tracks.iter().all(|t| t.frames.is_empty()));
    assert!(cued.tracks.iter().all(|t| t.media_info.bitrate > 0));
    assert_eq!(get(&lazy, "/hls/avc_aac.mkv/iframes.m3u8").status, 400);
    // Below the threshold: the whole-file scan.
    let (small, _) = engine(&root, 1 << 30);
    let asset = small
        .probe_asset(&Context::background(), "avc_aac.mkv")
        .unwrap()
        .0;
    assert!(asset.mkv_lazy.is_none());
}

/// avc_flac.mkv's FLAC Audio element: Channels 1, SamplingFrequency 48000.0,
/// BitDepth 16 (STREAMINFO: mono, 48 kHz, 16 bits).
const FLAC_AUDIO: &[u8] = &[
    0xe1, 0x91, 0x9f, 0x81, 0x01, 0xb5, 0x88, 0x40, 0xe7, 0x70, 0x00, 0x00, 0x00, 0x00, 0x00, 0x62,
    0x64, 0x81, 0x10,
];

/// avc_flac.mkv with its FLAC Audio element replaced by `audio` (same size,
/// padded with an EBML Void, so every offset stays put).
fn patched_flac_mkv(root: &str, dir: &std::path::Path, name: &str, audio: &[u8]) {
    let mut data = std::fs::read(format!("{root}/avc_flac.mkv")).unwrap();
    let at = data
        .windows(FLAC_AUDIO.len())
        .position(|w| w == FLAC_AUDIO)
        .expect("avc_flac.mkv Audio element");
    let mut element = audio.to_vec();
    let pad = FLAC_AUDIO.len() - element.len();
    assert!(pad >= 2);
    element.extend_from_slice(&[0xec, 0x80 | (pad - 2) as u8]);
    element.resize(FLAC_AUDIO.len(), 0);
    data[at..at + element.len()].copy_from_slice(&element);
    std::fs::write(dir.join(name), data).unwrap();
}

/// The fLaC sample entry's (channelcount, samplesize, samplerate) and the
/// dfLa STREAMINFO's (channels, bits, rate).
fn flac_entry(init: &[u8]) -> ((u16, u16, u32), (u16, u16, u32)) {
    let be16 = |at: usize| u16::from_be_bytes([init[at], init[at + 1]]);
    let i = init.windows(4).position(|w| w == b"fLaC").expect("fLaC");
    let entry = (be16(i + 20), be16(i + 22), u32::from(be16(i + 28)));
    let d = init.windows(4).position(|w| w == b"dfLa").expect("dfLa");
    // dfLa: version/flags, block header, then STREAMINFO.
    let si = crate::codec::parse_flac_streaminfo(&init[d + 8..]).expect("STREAMINFO");
    (entry, (si.channels, si.bits_per_sample, si.sample_rate))
}

/// A Cues-loaded FLAC track whose Tracks Audio element omits Channels and
/// SamplingFrequency (as the spec allows for the defaults), or disagrees with
/// the STREAMINFO: the fLaC entry follows the STREAMINFO (a 0 channel count
/// made Chrome refuse the init segment). The probed track (which feeds the
/// HLS CHANNELS attribute) too.
#[test]
fn cues_flac_init_follows_streaminfo() {
    let Some(root) = corpus() else { return };
    let dir = tempfile::tempdir().unwrap();
    // Only BitDepth 16: Channels and SamplingFrequency absent.
    patched_flac_mkv(
        &root,
        dir.path(),
        "omitted.mkv",
        &[0xe1, 0x84, 0x62, 0x64, 0x81, 0x10],
    );
    // Channels 6, BitDepth 24, no SamplingFrequency: all wrong or absent.
    patched_flac_mkv(
        &root,
        dir.path(),
        "wrong.mkv",
        &[0xe1, 0x87, 0x9f, 0x81, 0x06, 0x62, 0x64, 0x81, 0x18],
    );
    let (lazy, _) = engine(dir.path().to_str().unwrap(), 0);
    for name in ["omitted.mkv", "wrong.mkv"] {
        let asset = lazy.probe_asset(&Context::background(), name).unwrap().0;
        assert!(asset.mkv_lazy.is_some(), "{name}: a Cues load");
        let init = get(&lazy, &format!("/hlsfmp4/{name}/init-v1-a1.mp4"));
        assert_eq!(init.status, 200, "{name}");
        let (entry, streaminfo) = flac_entry(&init.body);
        assert_eq!(streaminfo, (1, 16, 48000), "{name}");
        assert_eq!(entry, streaminfo, "{name}: fLaC entry against dfLa");
        let audio = asset
            .tracks
            .iter()
            .find_map(|t| t.media_info.audio.as_ref())
            .expect("audio track");
        assert_eq!(
            (audio.channels, audio.bits_per_sample, audio.sample_rate),
            (1, 16, 48000),
            "{name}: probed track"
        );
    }
}

fn find_bin(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// One fMP4 fragment's first run (the video): tfdt and each sample's
/// (duration, composition offset).
fn fragment_run(seg: &[u8]) -> (u64, Vec<(u32, i32)>) {
    let (_, tfdt, samples) = fragment_runs(seg).swap_remove(0);
    (tfdt, samples)
}

/// Every track run of one fMP4 fragment, in traf order: track ID, tfdt and
/// each sample's (duration, composition offset).
fn fragment_runs(seg: &[u8]) -> Vec<(u32, u64, Vec<(u32, i32)>)> {
    fn boxes(buf: &[u8]) -> Vec<(&[u8; 4], &[u8])> {
        let mut out = Vec::new();
        let mut p = 0;
        while p + 8 <= buf.len() {
            let size = u32::from_be_bytes(buf[p..p + 4].try_into().unwrap()) as usize;
            let kind: &[u8; 4] = buf[p + 4..p + 8].try_into().unwrap();
            out.push((kind, &buf[p + 8..p + size]));
            p += size;
        }
        out
    }
    let be32 = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let mut runs = Vec::new();
    for (kind, moof) in boxes(seg) {
        if kind != b"moof" {
            continue;
        }
        for (kind, traf) in boxes(moof) {
            if kind != b"traf" {
                continue;
            }
            let (mut tfdt, mut samples) = (None, Vec::new());
            let (mut id, mut default_dur) = (0, 0);
            for (kind, b) in boxes(traf) {
                let flags = be32(b, 0) & 0xff_ffff;
                match kind {
                    b"tfhd" => {
                        id = be32(b, 4);
                        if flags & 0x8 == 0 {
                            continue;
                        }
                        let at = 8
                            + if flags & 0x1 != 0 { 8 } else { 0 }
                            + if flags & 0x2 != 0 { 4 } else { 0 };
                        default_dur = be32(b, at);
                    }
                    b"tfdt" if tfdt.is_none() => {
                        tfdt = Some(if b[0] == 1 {
                            u64::from_be_bytes(b[4..12].try_into().unwrap())
                        } else {
                            be32(b, 4) as u64
                        });
                    }
                    b"trun" => {
                        let mut p = 8;
                        p += if flags & 0x1 != 0 { 4 } else { 0 };
                        p += if flags & 0x4 != 0 { 4 } else { 0 };
                        for _ in 0..be32(b, 4) {
                            let mut dur = default_dur;
                            if flags & 0x100 != 0 {
                                dur = be32(b, p);
                                p += 4;
                            }
                            p += if flags & 0x200 != 0 { 4 } else { 0 };
                            p += if flags & 0x400 != 0 { 4 } else { 0 };
                            let mut cto = 0;
                            if flags & 0x800 != 0 {
                                cto = be32(b, p) as i32;
                                p += 4;
                            }
                            samples.push((dur, cto));
                        }
                    }
                    _ => {}
                }
            }
            runs.push((id, tfdt.expect("tfdt"), samples));
        }
    }
    assert!(!runs.is_empty(), "no traf");
    runs
}

/// HEVC open GOP (CRA with RASL leading pictures, as x265 `open-gop=1`
/// writes, and as the Night of the Living Dead 4K remux has). A cue window
/// used to run its last presented frame up to the next key, past the next
/// window's RASL pictures (which reference it), and its decode time passed
/// the boundary by the window's own first-key lead, so `slice_frames`
/// dropped the last two decode-order frames of every segment after the
/// first. Chromium/VideoToolbox failed with -17694 at the boundary. The
/// Cues path must serve every frame with decode time contiguous across
/// segments, and no segment may overlap the next in presentation time.
#[test]
fn cues_open_gop_hevc_keeps_every_frame() {
    let Some(ffmpeg) = find_bin("ffmpeg") else {
        return;
    };
    let encoders = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    if !String::from_utf8_lossy(&encoders.stdout).contains(" libx265 ") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let name = "hevc_open_gop.mkv";
    let out = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24:duration=12",
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "open-gop=1:keyint=48:min-keyint=48:scenecut=0:bframes=2:b-adapt=0:log-level=error",
        ])
        .arg(dir.path().join(name))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let root = dir.path().to_string_lossy().into_owned();
    let playlist = format!("/hlsfmp4/{name}/index-v1.m3u8");
    // 24 fps in a 90 kHz timescale, from 1 ms Matroska timecodes.
    let frame = 3690..=3780;
    for (label, min) in [("whole-file", u64::MAX), ("cues", 0)] {
        let (e, _) = engine(&root, min);
        let count = segment_count(&e, &playlist);
        assert!(count >= 3, "{label}: {count} segments");
        let (mut frames, mut prev) = (0, None);
        for i in 1..=count {
            let path = format!("/hlsfmp4/{name}/seg-{i}-v1.m4s");
            let resp = get(&e, &path);
            assert_eq!(resp.status, 200, "{label} {path}");
            let (tfdt, samples) = fragment_run(&resp.body);
            // (pts, duration) per sample, in decode order.
            let mut dts = tfdt as i64;
            let mut pts = Vec::new();
            for &(dur, cto) in &samples {
                pts.push((dts + cto as i64, dur as i64));
                dts += dur as i64;
            }
            let first_pts = pts.iter().map(|p| p.0).min().unwrap();
            if let Some((dts_end, last_end)) = prev {
                assert_eq!(tfdt as i64, dts_end, "{label} {path}: decode time");
                // Neither an overlap nor a gap (beyond the 1 ms Matroska
                // timecodes round to): the next segment's RASL pictures
                // reference this one's last presented frame. After the IDR
                // window a Cues load used to leave a gap of the next key's
                // lead (2 frames).
                assert!(
                    (-90..=90).contains(&(first_pts - last_end)),
                    "{label} {path}: presentation {last_end} -> {first_pts}"
                );
            }
            let last = pts.iter().max().unwrap();
            assert!(
                frame.contains(&last.1),
                "{label} {path}: last presented {last:?}"
            );
            // Every sample is one frame long but the last in decode order,
            // which may carry the decode time the first window's IDR does not
            // lead by.
            let n = samples.len();
            assert!(
                samples[..n - 1]
                    .iter()
                    .all(|s| frame.contains(&(s.0 as i64))),
                "{label} {path}: durations {:?}",
                samples.iter().map(|s| s.0).collect::<Vec<_>>()
            );
            prev = Some((dts, last.0 + last.1));
            frames += n;
        }
        assert_eq!(frames, 12 * 24, "{label}: frames served");
    }
}

/// The audio of an open-GOP HEVC + FLAC Matroska (the Night of the Living
/// Dead 4K remux's layout). A muxer interleaves by decode time, so the audio
/// up to a key's presentation time is stored after that key, in the next
/// cluster. A Cues window used to stop every track at the first frame after
/// the end key, so the last FLAC frame of the segment went missing, the next
/// segment's audio decode time jumped by just over two frames, and Chromium's
/// MSE treated that as a discontinuity on every track of the SourceBuffer.
/// That reset the video's coded frame group mid-GOP, and the next RASL
/// picture failed in VideoToolbox (-17694). Every track's decode time must run
/// on across segments, in both paths.
#[test]
fn cues_open_gop_hevc_audio_is_contiguous() {
    let Some(ffmpeg) = find_bin("ffmpeg") else {
        return;
    };
    let encoders = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    if !String::from_utf8_lossy(&encoders.stdout).contains(" libx265 ") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let name = "hevc_open_gop_flac.mkv";
    let encode = |name: &str, rate: &str| {
        let out = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=320x180:rate={rate}:duration=12"))
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=14",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-x265-params",
                "open-gop=1:keyint=48:min-keyint=48:scenecut=0:bframes=2:b-adapt=0:log-level=error",
                "-c:a",
                "flac",
            ])
            .arg(dir.path().join(name))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    encode(name, "24000/1001");
    // mkvmerge laces the audio (eight FLAC frames a block), so a block can
    // start before a window's start cue and still hold frames it needs. The
    // subtitle track's cues (one every 50 ms, as the real file's subtitle
    // cues) put start cues inside such blocks.
    let mut names = vec![name.to_owned()];
    if let Some(mkvmerge) = find_bin("mkvmerge") {
        let laced = "hevc_open_gop_flac_laced.mkv";
        let mut srt = String::new();
        for n in 0..240u32 {
            let at = |ms: u32| format!("00:00:{:02},{:03}", ms / 1000, ms % 1000);
            let start = n * 50;
            srt += &format!("{}\n{} --> {}\nx\n\n", n + 1, at(start), at(start + 40));
        }
        std::fs::write(dir.path().join("subs.srt"), srt).unwrap();
        let out = std::process::Command::new(mkvmerge)
            .args(["-q", "-o"])
            .arg(dir.path().join(laced))
            .arg(dir.path().join(name))
            .arg(dir.path().join("subs.srt"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        names.push(laced.to_owned());
    }
    let root = dir.path().to_string_lossy().into_owned();
    for name in &names {
        audio_runs_on(&root, name);
        cues_timeline_matches_whole_file(&root, name);
    }
    // A clip cut at the CRA at 2 s: the file itself starts on an open-GOP
    // key. Its first window took no lead off, so it played one lead behind
    // its audio, and the next segment repeated an audio frame.
    let cut = "hevc_open_gop_flac_cut.mkv";
    let cut_clip = |name: &str, cut: &str| {
        let data = std::fs::read(dir.path().join(name)).unwrap();
        let data = crate::mkv::repack::join_clusters(&data, 1, 1);
        std::fs::write(dir.path().join(cut), data).unwrap();
        cues_timeline_matches_whole_file(&root, cut);
    };
    cut_clip(name, cut);
    // Such a clip has 4 s segments, not the key-frame grid. At this rate a
    // key decodes at 3.97 s and presents at 4.05 s: the first segment holds
    // it, and its window used to end there.
    encode("hevc_open_gop_early_key.mkv", "24.2");
    cut_clip(
        "hevc_open_gop_early_key.mkv",
        "hevc_open_gop_early_key_cut.mkv",
    );
    // The cut moves every track by the same time.
    let times = |name: &str| {
        let (whole, _) = engine(&root, u64::MAX);
        let asset = whole.probe_asset(&Context::background(), name).unwrap().0;
        let times = |t: &crate::media::Track| {
            let mut dts = t.first_frame_time_offset as i64;
            let frames = t.frames.iter().map(|f| {
                let at = dts + f.pts_delay as i32 as i64;
                dts += f.duration as i64;
                at
            });
            frames.collect::<Vec<_>>()
        };
        asset.tracks.iter().map(times).collect::<Vec<_>>()
    };
    let moved: Vec<i64> = times(name)
        .iter()
        .zip(&times(cut))
        .map(|(whole, cut)| whole[whole.len() - cut.len()] - cut[0])
        .collect();
    assert_eq!(moved[0], moved[1], "video and audio move apart: {moved:?}");
    // Two encodes joined in one stream, so the keys are an IDR at 0, a CRA
    // at 4 s, an IDR at 8 s and a CRA at 12 s: a key's lead is not the one of
    // the key before it. With the audio track first, the audio ends a cue
    // window; the video's end key is then stored before the window's end,
    // and the segment cuts the video at that key's decode time.
    if let Some(mkvmerge) = find_bin("mkvmerge") {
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
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            stream.extend_from_slice(&out.stdout);
        }
        std::fs::write(dir.path().join("mixed.hevc"), stream).unwrap();
        let out = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("sine=frequency=440:sample_rate=48000:duration=14")
            .arg(dir.path().join("mixed.flac"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let merge = |out_name: &str, order: &str| {
            let out = std::process::Command::new(&mkvmerge)
                .current_dir(dir.path())
                .args(["-q", "-o", out_name, "--default-duration", "0:24fps"])
                .args(["mixed.hevc", "mixed.flac", "--track-order", order])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
        };
        merge("mixed.mkv", "0:0,1:0");
        merge("mixed_audio_first.mkv", "1:0,0:0");
        for name in ["mixed.mkv", "mixed_audio_first.mkv"] {
            cues_timeline_matches_whole_file(&root, name);
        }
    }
}

/// Every track of `name` starts each fragment where the previous one ended,
/// and all fourteen seconds of its audio are served, in both paths.
fn audio_runs_on(root: &str, name: &str) {
    let playlist = format!("/hlsfmp4/{name}/index-v1-a1.m3u8");
    for (label, min) in [("whole-file", u64::MAX), ("cues", 0)] {
        let label = format!("{name} {label}");
        let (e, _) = engine(root, min);
        let count = segment_count(&e, &playlist);
        assert!(count >= 3, "{label}: {count} segments");
        // Per track ID: the decode time the next fragment must start at, and
        // the total served.
        let mut next = std::collections::HashMap::new();
        let mut served = std::collections::HashMap::new();
        for i in 1..=count {
            let path = format!("/hlsfmp4/{name}/seg-{i}-v1-a1.m4s");
            let resp = get(&e, &path);
            assert_eq!(resp.status, 200, "{label} {path}");
            for (id, tfdt, samples) in fragment_runs(&resp.body) {
                let duration: u64 = samples.iter().map(|s| s.0 as u64).sum();
                if let Some(&at) = next.get(&id) {
                    assert_eq!(tfdt, at, "{label} {path}: track {id} decode time");
                }
                next.insert(id, tfdt + duration);
                *served.entry(id).or_insert(0) += duration;
            }
        }
        let audio = served[&2];
        // All fourteen seconds of the audio, within a frame.
        assert!(
            (14 * 90_000 - 8_640..=14 * 90_000 + 8_640).contains(&audio),
            "{label}: audio served {audio}"
        );
    }
}

/// The whole-document paths that serve the embedded subtitles of `name`:
/// their bodies are compared byte for byte. (The segments of a Cues load hold
/// the cues that start in them: `segmented_subtitles_match_whole_file`.)
fn subtitle_paths(name: &str, raw: &[&str]) -> Vec<String> {
    let mut paths = Vec::new();
    for s in 1..=4 {
        paths.push(format!("/dash/{name}/sub-t{s}.vtt"));
    }
    for p in raw {
        paths.push(format!("/hls/{name}/{p}"));
    }
    paths
}

/// The paths that offer the embedded subtitles of `name`, and the part of
/// each body that is about subtitles. The rest differs by design: a Cues load
/// ends every track at the Info duration and has no frame bitrates (see
/// `cues_segments_match_whole_file`), so the last segment of a subtitle
/// playlist (which follows the asset duration) is left out too.
fn offer_paths(name: &str) -> Vec<(String, fn(&[u8]) -> String)> {
    fn master(b: &[u8]) -> String {
        String::from_utf8_lossy(b)
            .lines()
            .filter(|l| l.starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES"))
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn mpd(b: &[u8]) -> String {
        String::from_utf8_lossy(b)
            .split("<AdaptationSet")
            .filter(|a| a.contains("contentType=\"text\""))
            .map(|a| a.split("</AdaptationSet>").next().unwrap_or(a))
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn playlist(b: &[u8]) -> String {
        let text = String::from_utf8_lossy(b);
        let mut lines: Vec<_> = text.lines().collect();
        if let Some(last) = lines.iter().rposition(|l| l.starts_with("#EXTINF")) {
            lines[last] = "#EXTINF";
        }
        lines.join("\n")
    }
    let mut paths: Vec<(String, fn(&[u8]) -> String)> = vec![
        (format!("/hls/{name}/master.m3u8"), master),
        (format!("/hlsfmp4/{name}/master.m3u8"), master),
        (format!("/dash/{name}/manifest.mpd"), mpd),
    ];
    for s in 1..=4 {
        paths.push((format!("/hls/{name}/index-t{s}.m3u8"), playlist));
    }
    paths
}

/// The differences between the two engines on `paths` (bodies compared
/// whole) and `offers` (bodies compared through their function).
fn diff_paths(
    full: &Arc<Engine>,
    lazy: &Arc<Engine>,
    paths: &[String],
    offers: &[(String, fn(&[u8]) -> String)],
) -> Vec<String> {
    let mut diffs = Vec::new();
    let mut check = |path: &str, a: Response, b: Response, part: fn(&[u8]) -> String| {
        if a.status != b.status || part(&a.body) != part(&b.body) {
            diffs.push(format!(
                "{path}: whole-file {} {} B, cues {} {} B",
                a.status,
                a.body.len(),
                b.status,
                b.body.len()
            ));
        }
    };
    for path in paths {
        check(path, get(full, path), get(lazy, path), |b| format!("{b:?}"));
    }
    for (path, part) in offers {
        check(path, get(full, path), get(lazy, path), *part);
    }
    diffs
}

fn lazy_source(engine: &Arc<Engine>, name: &str) -> Option<crate::mkv::SubtitleSource> {
    let lease = engine.load_asset(&Context::background(), name).unwrap();
    let lazy = lease.asset().mkv_lazy.clone().expect("a Cues load");
    lazy.subtitles.get().map(|s| s.source)
}

/// The embedded subtitles of a Cues load (raw ASS, WebVTT files,
/// playlists, and the manifests' offer) are the whole-file load's, byte for
/// byte, whichever route reads them first.
#[test]
fn cues_subtitles_match_whole_file() {
    let Some(root) = corpus() else { return };
    for (name, raw) in [(
        "avc_aac_subs.mkv",
        &["sub-t1.ass", "sub-t2.ass", "sub-t3.ass"][..],
    )] {
        let paths = subtitle_paths(name, raw);
        let offers = offer_paths(name);
        // A whole-document request reads the blocks: try a raw track, a
        // WebVTT file and a subtitle playlist (which reads none) first.
        for first in 0..3 {
            let (full, _) = engine(&root, u64::MAX);
            let (lazy, _) = engine(&root, 0);
            let diffs = match first {
                0 => diff_paths(&full, &lazy, &paths[paths.len() - 1..], &[]),
                1 => diff_paths(&full, &lazy, &paths[..1], &[]),
                _ => diff_paths(&full, &lazy, &[], &offers[3..4]),
            };
            assert!(diffs.is_empty(), "{name}:\n{}", diffs.join("\n"));
            let diffs = diff_paths(&full, &lazy, &paths, &offers);
            assert!(diffs.is_empty(), "{name}:\n{}", diffs.join("\n"));
            assert_eq!(
                lazy_source(&lazy, name),
                Some(crate::mkv::SubtitleSource::Cues),
                "{name}"
            );
        }
        // Before the read the manifests offer the same tracks.
        let (full, _) = engine(&root, u64::MAX);
        let (lazy, _) = engine(&root, 0);
        let diffs = diff_paths(&full, &lazy, &[], &offers[..3]);
        assert!(diffs.is_empty(), "{name} unread:\n{}", diffs.join("\n"));
        assert_eq!(lazy_source(&lazy, name), None, "{name}");
        // The raw track answers: the comparison is not of errors (sub-t1 and
        // sub-t2 of avc_aac_subs.mkv are SRT, which has no raw route).
        let (lazy, _) = engine(&root, 0);
        for p in &raw[raw.len() - 1..] {
            let r = get(&lazy, &format!("/hls/{name}/{p}"));
            assert_eq!(r.status, 200, "{name} {p}");
            assert!(!r.body.is_empty(), "{name} {p}");
        }
    }
    let (lazy, _) = engine(&root, 0);
    let master = get(&lazy, "/hls/avc_aac_subs.mkv/master.m3u8");
    assert_eq!(
        String::from_utf8_lossy(&master.body)
            .matches("TYPE=SUBTITLES")
            .count(),
        3
    );
    let ass = get(&lazy, "/hls/avc_aac_subs.mkv/sub-t3.ass");
    assert!(String::from_utf8_lossy(&ass.body).contains("\nDialogue:"));
    for s in 1..=3 {
        let vtt = get(&lazy, &format!("/dash/avc_aac_subs.mkv/sub-t{s}.vtt"));
        assert_eq!(vtt.status, 200, "sub-t{s}.vtt");
        assert!(
            String::from_utf8_lossy(&vtt.body).contains(" --> "),
            "sub-t{s}.vtt"
        );
    }
}

/// Probe and manifests read no subtitle block; the first subtitle request
/// reads the cluster heads and the cued blocks only, once.
#[test]
fn cues_subtitle_reads() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let size = std::fs::metadata(format!("{root}/{name}")).unwrap().len();
    let (lazy, reads) = engine(&root, 0);
    assert_eq!(get(&lazy, &format!("/hls/{name}/index.m3u8")).status, 200);
    assert_eq!(
        get(&lazy, &format!("/dash/{name}/manifest.mpd")).status,
        200
    );
    take(&reads);
    assert_eq!(
        lazy_source(&lazy, name),
        None,
        "manifests read no subtitles"
    );
    // The timeline (the first two GOPs) is read by the first segment too.
    assert_eq!(
        get(&lazy, &format!("/hls/{name}/seg-1-v1-a1.ts")).status,
        200
    );
    take(&reads);

    let r = get(&lazy, &format!("/dash/{name}/sub-t3.vtt"));
    assert_eq!(r.status, 200);
    let build = take(&reads);
    assert_eq!(
        lazy_source(&lazy, name),
        Some(crate::mkv::SubtitleSource::Cues)
    );
    // Cluster heads and blocks, each at most a 4 KiB peek (the blocks of
    // this file are small).
    assert!(build.iter().all(|&(_, n)| n <= 4 << 10), "{build:?}");
    assert!(total(&build) < size / 20, "{} of {size} B", total(&build));

    // Later subtitle requests read nothing more than their own data.
    for path in [
        format!("/dash/{name}/sub-t1.vtt"),
        format!("/hls/{name}/index-t2.m3u8"),
        format!("/hls/{name}/seg-1-t3.vtt"),
    ] {
        assert_eq!(get(&lazy, &path).status, 200, "{path}");
    }
    assert!(take(&reads).is_empty(), "the build is cached");
    // A raw ASS track is built from the payloads the build read: no file
    // read (an on-demand file would download them again).
    assert_eq!(get(&lazy, &format!("/hls/{name}/sub-t3.ass")).status, 200);
    let raw = take(&reads);
    assert!(raw.is_empty(), "{raw:?}");
    eprintln!(
        "{name} ({size} B): subtitle build {} reads / {} B",
        build.len(),
        total(&build)
    );
}

/// The walk (used when the Cues do not locate every subtitle block) finds the
/// same blocks and payloads as the cue reads.
#[test]
fn subtitle_walk_matches_cues() {
    struct Bytes(Vec<u8>);
    impl crate::mkv::WindowReader for Bytes {
        fn read_window(&mut self, dst: &mut [u8], off: u64) -> Result<usize> {
            let at = (off as usize).min(self.0.len());
            let n = dst.len().min(self.0.len() - at);
            dst[..n].copy_from_slice(&self.0[at..at + n]);
            Ok(n)
        }
    }
    let Some(root) = corpus() else { return };
    for name in ["avc_aac_subs.mkv"] {
        let (lazy, _) = engine(&root, 0);
        let lease = lazy.load_asset(&Context::background(), name).unwrap();
        let lazy = lease.asset().mkv_lazy.clone().unwrap();
        let mut file = Bytes(std::fs::read(format!("{root}/{name}")).unwrap());
        let size = file.0.len() as u64;
        let (cued, source) = crate::mkv::Demuxer
            .read_subtitle_blocks(lazy.base.as_ref(), &mut file, size)
            .unwrap();
        assert_eq!(source, crate::mkv::SubtitleSource::Cues, "{name}");
        let (walked, source) = crate::mkv::Demuxer
            .walk_subtitle_blocks(lazy.base.as_ref(), &mut file, size)
            .unwrap();
        assert_eq!(source, crate::mkv::SubtitleSource::Walk, "{name}");
        let mut blocks = 0;
        for (c, w) in cued.iter().zip(&walked) {
            assert_eq!(c.subtitle_blocks, w.subtitle_blocks, "{name}");
            assert_eq!(c.subtitle_payloads, w.subtitle_payloads, "{name}");
            blocks += c.subtitle_blocks.len();
        }
        assert!(blocks > 0, "{name}");
    }
}

/// A whole-document read takes the text tracks only: a picture track is served
/// in segments, and its pictures are most of the file's subtitle bytes.
#[test]
fn whole_document_reads_leave_the_pictures() {
    let Some(root) = corpus() else { return };
    let Some(mkvmerge) = find_bin("mkvmerge") else {
        eprintln!("skipping: no mkvmerge");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(mkvmerge)
        .args(["-q", "-o"])
        .arg(dir.path().join("both.mkv"))
        .arg(format!("{root}/avc_aac_subs.mkv"))
        .args(["-A", "-D"])
        .arg(format!("{root}/{PGS}"))
        .status()
        .unwrap();
    // 1 is a warning: both files have a track with the same UID.
    assert!(matches!(status.code(), Some(0 | 1)), "{status}");
    let dir = dir.path().to_string_lossy().into_owned();
    let (engine, _) = engine(&dir, 0);
    let vtt = get(&engine, "/dash/both.mkv/sub-t1.vtt");
    assert_eq!(vtt.status, 200);
    let lease = engine
        .load_asset(&Context::background(), "both.mkv")
        .unwrap();
    let subs = engine.lazy_subtitles(&lease).unwrap().unwrap();
    assert_eq!(subs.source, crate::mkv::SubtitleSource::Cues);
    let blocks = |pgs: bool| -> usize {
        let tracks = subs.tracks.iter();
        tracks
            .filter(|t| (t.media_info.codec_id == crate::media::CodecId::PGS) == pgs)
            .map(|t| t.subtitle_blocks.len())
            .sum()
    };
    assert!(blocks(false) > 0);
    assert_eq!(blocks(true), 0);
    assert!(!whole_sup(&dir, "both.mkv").is_empty());
}

/// A subtitle read that fails answers an error, never an empty document, and
/// the next request reads again.
#[test]
fn cues_subtitle_read_error() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Failing {
        inner: Arc<dyn Source>,
        fail: Arc<AtomicBool>,
    }
    struct FailingFile {
        file: Box<dyn File>,
        fail: Arc<AtomicBool>,
    }
    impl Source for Failing {
        fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
            Ok(Box::new(FailingFile {
                file: self.inner.open(ctx, id)?,
                fail: self.fail.clone(),
            }))
        }
    }
    impl File for FailingFile {
        fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
            if self.fail.load(Ordering::SeqCst) {
                return (0, Some(Error::new("injected read error")));
            }
            self.file.read_at(p, off)
        }
        fn close(&self) -> Result<()> {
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
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let fail = Arc::new(AtomicBool::new(false));
    let source = Failing {
        inner: Arc::new(crate::source::DirSource::new(root.clone())),
        fail: fail.clone(),
    };
    let mut lazy = Engine::new(Arc::new(source), 4000).unwrap();
    lazy.set_mkv_cues_min_size(0);
    let lazy = Arc::new(lazy);
    assert_eq!(
        get(&lazy, &format!("/hls/{name}/seg-1-v1-a1.ts")).status,
        200
    );
    assert_eq!(
        get(&lazy, &format!("/hls/{PGS}/seg-1-v1-a1.ts")).status,
        200
    );
    fail.store(true, Ordering::SeqCst);
    // The PGS track is there; its bytes cannot be fetched.
    let r = get(&lazy, &format!("/hls/{PGS}/seg-3-t1.sup"));
    assert_eq!(r.status, 502);
    // Segment 3 was not read: its subtitle segments read its cued blocks.
    for path in [
        format!("/dash/{name}/sub-t3.vtt"),
        format!("/hls/{name}/seg-3-t3.vtt"),
        format!("/hls/{name}/seg-3-t1.vtt"),
        format!("/hls/{name}/seg-3-t3.ass"),
        format!("/hls/{name}/sub-t3.ass"),
    ] {
        let r = get(&lazy, &path);
        assert!(r.status >= 400, "{path}: {}", r.status);
    }
    assert_eq!(lazy_source(&lazy, name), None);
    // What reads nothing still answers: the playlist and the head from
    // metadata, segment 1 from the window its video segment read.
    for path in [
        format!("/hls/{name}/index-t3.m3u8"),
        format!("/hls/{name}/sub-t3-head.ass"),
        format!("/hls/{name}/seg-1-t3.ass"),
        format!("/hls/{name}/seg-1-t1.vtt"),
    ] {
        assert_eq!(get(&lazy, &path).status, 200, "{path}");
    }
    fail.store(false, Ordering::SeqCst);
    let r = get(&lazy, &format!("/dash/{name}/sub-t3.vtt"));
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains(" --> "));
    let r = get(&lazy, &format!("/hls/{name}/seg-3-t3.ass"));
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).starts_with("Dialogue: "));
}

/// Blocks every read while closed, and counts the readers it holds.
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, usize)>,
    cv: std::sync::Condvar,
}
impl Gate {
    fn set_closed(&self, closed: bool) {
        self.state.lock().unwrap().0 = closed;
        self.cv.notify_all();
    }
    fn held(&self) -> usize {
        self.state.lock().unwrap().1
    }
    fn pass(&self) {
        let mut state = self.state.lock().unwrap();
        if state.0 {
            state.1 += 1;
            while state.0 {
                state = self.cv.wait(state).unwrap();
            }
            state.1 -= 1;
        }
    }
}
struct GatedSource {
    inner: Arc<dyn Source>,
    gate: Arc<Gate>,
}
struct GatedFile {
    file: Box<dyn File>,
    gate: Arc<Gate>,
}
impl Source for GatedSource {
    fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
        Ok(Box::new(GatedFile {
            file: self.inner.open(ctx, id)?,
            gate: self.gate.clone(),
        }))
    }
}
impl File for GatedFile {
    fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.gate.pass();
        self.file.read_at(p, off)
    }
    fn close(&self) -> Result<()> {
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

fn gated_engine(root: &str, wait: std::time::Duration) -> (Arc<Engine>, Arc<Gate>) {
    let gate = Arc::new(Gate::default());
    let source = GatedSource {
        inner: Arc::new(crate::source::DirSource::new(root.to_string())),
        gate: gate.clone(),
    };
    let mut engine = Engine::new(Arc::new(source), 4000).unwrap();
    engine.set_mkv_cues_min_size(0);
    engine.set_subtitle_wait(wait);
    (Arc::new(engine), gate)
}

/// A whole-document subtitle request that outwaits the build answers 503,
/// not an empty document; the build goes on and a later request is served
/// from it.
#[test]
fn subtitle_wait_times_out() {
    let Some(root) = corpus() else { return };
    let ctx = Context::background();
    let name = "avc_aac_subs.mkv";
    let (engine, gate) = gated_engine(&root, std::time::Duration::from_millis(200));
    // Loaded into the serving cache (a probe is not cached): the requests
    // below read nothing but the subtitle build's blocks.
    drop(engine.load_asset(&ctx, name).unwrap());
    gate.set_closed(true);
    for path in [
        format!("/hls/{name}/sub-t3.ass"),
        format!("/dash/{name}/sub-t1.vtt"),
    ] {
        let r = get(&engine, &path);
        assert_eq!(r.status, 503, "{path}");
    }
    assert_eq!(gate.held(), 1, "one build");
    gate.set_closed(false);
    let r = get(&engine, &format!("/dash/{name}/sub-t1.vtt"));
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).contains(" --> "));
}

/// The cue blocks of a WebVTT body (timing line and text), without its
/// header and padding.
fn vtt_cues(body: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(body)
        .split("\n\n")
        .map(|b| b.trim_matches('\n').to_string())
        .filter(|b| b.contains(" --> "))
        .collect()
}

/// The number of segments of an HLS playlist.
fn playlist_segments(engine: &Arc<Engine>, path: &str) -> usize {
    let r = get(engine, path);
    assert_eq!(r.status, 200, "{path}");
    String::from_utf8_lossy(&r.body).matches("#EXTINF").count()
}

/// The segmented routes of a Cues load hold the cues that start in each
/// segment: in order, the segments are the whole-file track. For ASS the
/// head and the events of every segment are the whole document, byte for
/// byte; for SRT and ASS as WebVTT the segments' cues are the whole WebVTT
/// file's. A whole-file asset answers the ASS routes the same way.
#[test]
fn segmented_subtitles_match_whole_file() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let (full, _) = engine(&root, u64::MAX);
    for proto in ["hls", "hlsfmp4"] {
        let (lazy, _) = engine(&root, 0);
        let count = playlist_segments(&lazy, &format!("/{proto}/{name}/index-t1.m3u8"));
        assert!(count >= 3, "{count} segments");
        for s in 1..=3 {
            let whole = vtt_cues(&get(&full, &format!("/dash/{name}/sub-t{s}.vtt")).body);
            assert!(!whole.is_empty(), "sub-t{s}.vtt");
            let mut segmented = Vec::new();
            for k in 1..=count {
                let path = format!("/{proto}/{name}/seg-{k}-t{s}.vtt");
                let r = get(&lazy, &path);
                assert_eq!(r.status, 200, "{path}");
                segmented.extend(vtt_cues(&r.body));
            }
            assert_eq!(segmented, whole, "{proto} t{s}");
        }
        let whole = get(&full, &format!("/{proto}/{name}/sub-t3.ass")).body;
        for engine in [&lazy, &full] {
            let mut doc = get(engine, &format!("/{proto}/{name}/sub-t3-head.ass")).body;
            for k in 1..=count {
                let r = get(engine, &format!("/{proto}/{name}/seg-{k}-t3.ass"));
                assert_eq!(r.status, 200, "{proto} seg-{k}-t3.ass");
                doc.extend_from_slice(&r.body);
            }
            assert_eq!(
                String::from_utf8_lossy(&doc),
                String::from_utf8_lossy(&whole),
                "{proto}"
            );
        }
        // The segmented routes built nothing whole.
        assert_eq!(lazy_source(&lazy, name), None, "{proto}");
    }
}

/// A client that seeks fetches the target segment and the segments of the
/// lookback before it: the cue on screen at the target that started in an
/// earlier segment is in that segment, not the target's. No video segment
/// was read: each subtitle segment reads only its cued blocks.
#[test]
fn segmented_subtitle_seek_lookback() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let (lazy, reads) = engine(&root, 0);
    // The fMP4 playlist reads the timeline, as the player's start does.
    get(&lazy, &format!("/hlsfmp4/{name}/index-t1.m3u8"));
    take(&reads);
    let small =
        |reads: &[(u64, u64)]| reads.iter().all(|&(_, n)| n <= 4 << 10) && total(reads) <= 64 << 10;
    // 4 s segments; t1 has a cue from 3 s to 5 s. Seek to 4.5 s: segment 2.
    let target = get(&lazy, &format!("/hls/{name}/seg-2-t1.vtt"));
    assert_eq!(target.status, 200);
    let target_reads = take(&reads);
    assert!(small(&target_reads), "{target_reads:?}");
    let cue = "00:00:03.000 --> 00:00:05.000";
    assert!(
        !vtt_cues(&target.body).iter().any(|c| c.starts_with(cue)),
        "the cue is in the segment it starts in"
    );
    const { assert!(4000 < SUBTITLE_LOOKBACK_MS) };
    let back = get(&lazy, &format!("/hls/{name}/seg-1-t1.vtt"));
    assert_eq!(back.status, 200);
    assert!(
        vtt_cues(&back.body).iter().any(|c| c.starts_with(cue)),
        "{}",
        String::from_utf8_lossy(&back.body)
    );
    let back_reads = take(&reads);
    assert!(small(&back_reads), "{back_reads:?}");
    // The ASS track: seek into segment 3, fetch it and the lookback.
    let mut events = String::new();
    for k in [3, 2, 1] {
        let r = get(&lazy, &format!("/hls/{name}/seg-{k}-t3.ass"));
        assert_eq!(r.status, 200);
        events.push_str(&String::from_utf8_lossy(&r.body));
        let r = take(&reads);
        assert!(small(&r), "seg-{k}-t3.ass: {r:?}");
    }
    assert_eq!(
        events.matches("Dialogue: ").count(),
        2,
        "every event within the lookback: {events}"
    );
    eprintln!(
        "seek: target {} B, lookback {} B",
        total(&target_reads),
        total(&back_reads)
    );
}

/// A cued subtitle segment tells the source its reads are small ones, so a
/// source that reads ahead (a download) fetches only those bytes. A video
/// segment's frame window keeps its sequential reads.
#[test]
fn cued_subtitle_reads_are_small_and_video_reads_sequential() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let (engine, reads, access) = engine_with_access(&root, 0);
    get(&engine, &format!("/hlsfmp4/{name}/index-t1.m3u8"));
    take(&reads);
    std::mem::take(&mut *access.lock().unwrap());
    for path in [
        format!("/hls/{name}/seg-2-t1.vtt"),
        format!("/hls/{name}/seg-3-t3.ass"),
    ] {
        let r = get(&engine, &path);
        assert_eq!(r.status, 200, "{path}");
        assert!(!take(&reads).is_empty(), "{path}: the blocks are read");
        let hints = std::mem::take(&mut *access.lock().unwrap());
        assert!(
            hints.iter().all(|&a| a == Access::Small),
            "{path}: {hints:?}"
        );
    }
    let r = get(&engine, &format!("/hlsfmp4/{name}/seg-2-v1-a1.m4s"));
    assert_eq!(r.status, 200);
    assert!(!take(&reads).is_empty());
    let hints = std::mem::take(&mut *access.lock().unwrap());
    assert!(
        !hints.is_empty() && hints.iter().all(|&a| a == Access::Sequential),
        "{hints:?}"
    );
}

/// The subtitle paths of segment `k`.
fn segment_subtitle_paths(proto: &str, name: &str, k: usize) -> [String; 4] {
    [
        format!("/{proto}/{name}/seg-{k}-t1.vtt"),
        format!("/{proto}/{name}/seg-{k}-t2.vtt"),
        format!("/{proto}/{name}/seg-{k}-t3.vtt"),
        format!("/{proto}/{name}/seg-{k}-t3.ass"),
    ]
}

/// A subtitle segment with no video read answers from its cued blocks, with
/// a few small reads, exactly what it answers from the window its video
/// segment read. Video segments read after it keep its answer and make the
/// next subtitle request read nothing.
#[test]
fn cued_subtitle_segments_match_harvest() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    for (proto, ext) in [("hls", "ts"), ("hlsfmp4", "m4s")] {
        let (windows, window_reads) = engine(&root, 0);
        let (cued, cued_reads) = engine(&root, 0);
        get(&cued, &format!("/hlsfmp4/{name}/index-t1.m3u8"));
        take(&cued_reads);
        let count = playlist_segments(&windows, &format!("/{proto}/{name}/index-t1.m3u8"));
        assert!(count >= 3, "{count} segments");
        let (mut video, mut subtitles) = (0, 0);
        for k in 1..=count {
            let r = get(&windows, &format!("/{proto}/{name}/seg-{k}-v1-a1.{ext}"));
            assert_eq!(r.status, 200);
            video += total(&take(&window_reads));
            for path in segment_subtitle_paths(proto, name, k) {
                let a = get(&windows, &path);
                assert_eq!(a.status, 200, "{path}");
                let r = take(&window_reads);
                assert_eq!(total(&r), 0, "after the video: {path}: {r:?}");
                let b = get(&cued, &path);
                assert_eq!(b.status, 200, "{path}");
                assert_eq!(
                    String::from_utf8_lossy(&b.body),
                    String::from_utf8_lossy(&a.body),
                    "{path}"
                );
                let r = take(&cued_reads);
                assert!(r.iter().all(|&(_, n)| n <= 4 << 10), "{path}: {r:?}");
                subtitles += total(&r);
            }
        }
        assert!(
            subtitles * 50 < video,
            "{proto}: {subtitles} B, video {video} B"
        );
        // The video read after the cued reads: the harvest keeps one copy.
        for k in 1..=count {
            let r = get(&cued, &format!("/{proto}/{name}/seg-{k}-v1-a1.{ext}"));
            assert_eq!(r.status, 200);
            take(&cued_reads);
            for path in segment_subtitle_paths(proto, name, k) {
                let a = get(&windows, &path).body;
                let b = get(&cued, &path);
                assert_eq!(b.status, 200, "{path}");
                assert_eq!(
                    String::from_utf8_lossy(&b.body),
                    String::from_utf8_lossy(&a),
                    "{path}"
                );
                let r = take(&cued_reads);
                assert_eq!(total(&r), 0, "{path}: {r:?}");
            }
        }
        assert_eq!(lazy_source(&cued, name), None, "{proto}");
        eprintln!("{proto}: cued subtitle reads {subtitles} B, video reads {video} B");
    }
}

/// When the Cues do not locate the subtitle blocks (mkvmerge `--cues
/// N:none`), a subtitle segment reads its video segment's window, and the
/// segments still add up to the whole-file document.
#[test]
fn uncued_subtitle_segments_read_windows() {
    let Some(root) = corpus() else { return };
    let Some(mkvmerge) = find_bin("mkvmerge") else {
        eprintln!("skipping: no mkvmerge");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let name = "uncued.mkv";
    let status = std::process::Command::new(mkvmerge)
        .args(["-q", "-o"])
        .arg(dir.path().join(name))
        .args(["--cues", "2:none", "--cues", "3:none", "--cues", "4:none"])
        .arg(format!("{root}/avc_aac_subs.mkv"))
        .status()
        .unwrap();
    assert!(status.success());
    let dir = dir.path().to_string_lossy().into_owned();
    let (full, _) = engine(&dir, u64::MAX);
    let (lazy, reads) = engine(&dir, 0);
    get(&lazy, &format!("/hlsfmp4/{name}/index-t1.m3u8"));
    take(&reads);
    let count = playlist_segments(&lazy, &format!("/hls/{name}/index-t1.m3u8"));
    assert!(count >= 3, "{count} segments");
    let whole = vtt_cues(&get(&full, &format!("/dash/{name}/sub-t1.vtt")).body);
    assert!(!whole.is_empty());
    let mut segmented = Vec::new();
    for k in 1..=count {
        let r = get(&lazy, &format!("/hls/{name}/seg-{k}-t1.vtt"));
        assert_eq!(r.status, 200, "seg-{k}-t1.vtt");
        segmented.extend(vtt_cues(&r.body));
        // The last, short segment is in the windows read before it.
        let r = take(&reads);
        assert!(
            k == count || r.iter().any(|&(_, n)| n > 64 << 10),
            "seg-{k}: a window read: {r:?}"
        );
    }
    assert_eq!(segmented, whole);
    let mut doc = get(&lazy, &format!("/hls/{name}/sub-t3-head.ass")).body;
    for k in 1..=count {
        let r = get(&lazy, &format!("/hls/{name}/seg-{k}-t3.ass"));
        assert_eq!(r.status, 200, "seg-{k}-t3.ass");
        doc.extend_from_slice(&r.body);
    }
    assert_eq!(
        String::from_utf8_lossy(&doc),
        String::from_utf8_lossy(&get(&full, &format!("/hls/{name}/sub-t3.ass")).body)
    );
}

/// A subtitle segment after its video segment reads nothing: the window is
/// read once, and its subtitle blocks kept. The head and the playlists read
/// nothing either.
#[test]
fn subtitle_segment_after_video_reads_nothing() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    for (proto, ext) in [("hls", "ts"), ("hlsfmp4", "m4s")] {
        let (lazy, reads) = engine(&root, 0);
        get(&lazy, &format!("/{proto}/{name}/master.m3u8"));
        take(&reads);
        for path in [
            format!("/{proto}/{name}/sub-t3-head.ass"),
            format!("/{proto}/{name}/index-t1.m3u8"),
            format!("/{proto}/{name}/index-t3.m3u8"),
        ] {
            assert_eq!(get(&lazy, &path).status, 200, "{path}");
        }
        // The fMP4 playlists are on the key-frame grid: the timeline (the
        // first two cue intervals) is read once, as for the video playlist.
        let timeline = take(&reads);
        if proto == "hls" {
            assert!(timeline.is_empty(), "{proto}: {timeline:?}");
        }
        for k in 1..=3 {
            let video = get(&lazy, &format!("/{proto}/{name}/seg-{k}-v1-a1.{ext}"));
            assert_eq!(video.status, 200, "{proto} {k}");
            let video_reads = take(&reads);
            assert!(!video_reads.is_empty());
            for path in [
                format!("/{proto}/{name}/seg-{k}-t1.vtt"),
                format!("/{proto}/{name}/seg-{k}-t2.vtt"),
                format!("/{proto}/{name}/seg-{k}-t3.vtt"),
                format!("/{proto}/{name}/seg-{k}-t3.ass"),
            ] {
                assert_eq!(get(&lazy, &path).status, 200, "{path}");
                let r = take(&reads);
                assert_eq!(total(&r), 0, "{path}: {r:?}");
            }
        }
    }
}

/// Subtitle requests while their video segment is being read join that
/// read; without one, requests for one segment read its cued blocks once.
/// One that outwaits the subtitle wait answers 503.
#[test]
fn subtitle_segments_single_flight() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let wait_for = |gate: &Gate, n: usize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while gate.held() < n {
            assert!(
                std::time::Instant::now() < deadline,
                "no reader reached the gate"
            );
            std::thread::yield_now();
        }
    };
    let spawn = |engine: &Arc<Engine>, path: String| {
        let engine = engine.clone();
        std::thread::spawn(move || (get(&engine, &path).status, path))
    };
    let subtitles = |k: usize| {
        let mut paths = Vec::new();
        for _ in 0..3 {
            paths.push(format!("/hls/{name}/seg-{k}-t3.ass"));
            paths.push(format!("/hls/{name}/seg-{k}-t1.vtt"));
        }
        paths
    };
    let (engine, gate) = gated_engine(&root, std::time::Duration::from_secs(30));
    // The timeline is read with the gate open.
    assert_eq!(
        get(&engine, &format!("/hls/{name}/seg-1-v1-a1.ts")).status,
        200
    );
    gate.set_closed(true);
    let mut threads = vec![spawn(&engine, format!("/hls/{name}/seg-2-v1-a1.ts"))];
    wait_for(&gate, 1);
    threads.extend(subtitles(2).into_iter().map(|p| spawn(&engine, p)));
    // Every request has had the time to reach the gate; one read is held.
    for _ in 0..200 {
        std::thread::yield_now();
        assert_eq!(gate.held(), 1, "the subtitle requests join the window read");
    }
    // No video read: one cued read for segment 3's requests.
    threads.extend(subtitles(3).into_iter().map(|p| spawn(&engine, p)));
    wait_for(&gate, 2);
    for _ in 0..200 {
        std::thread::yield_now();
        assert_eq!(gate.held(), 2, "one cued read");
    }
    gate.set_closed(false);
    for t in threads {
        let (status, path) = t.join().unwrap();
        assert_eq!(status, 200, "{path}");
    }

    let (engine, gate) = gated_engine(&root, std::time::Duration::from_millis(200));
    assert_eq!(
        get(&engine, &format!("/hls/{name}/seg-1-v1-a1.ts")).status,
        200
    );
    gate.set_closed(true);
    let video = spawn(&engine, format!("/hls/{name}/seg-3-v1-a1.ts"));
    wait_for(&gate, 1);
    assert_eq!(
        get(&engine, &format!("/hls/{name}/seg-3-t3.ass")).status,
        503
    );
    let cued = spawn(&engine, format!("/hls/{name}/seg-2-t3.ass"));
    wait_for(&gate, 2);
    assert_eq!(
        get(&engine, &format!("/hls/{name}/seg-2-t1.vtt")).status,
        503
    );
    gate.set_closed(false);
    assert_eq!(video.join().unwrap().0, 200);
    assert_eq!(cued.join().unwrap().0, 200);
    for k in [2, 3] {
        assert_eq!(
            get(&engine, &format!("/hls/{name}/seg-{k}-t3.ass")).status,
            200
        );
    }
}

/// Requests that arrive together on a fresh asset (a player asks for the
/// video and subtitle segments at once) share one timeline read.
#[test]
fn timeline_loads_once() {
    let Some(root) = corpus() else { return };
    let name = "avc_aac_subs.mkv";
    let (engine, gate) = gated_engine(&root, std::time::Duration::from_secs(30));
    // The master playlist loads the asset from its metadata alone.
    assert_eq!(
        get(&engine, &format!("/hls/{name}/master.m3u8")).status,
        200
    );
    gate.set_closed(true);
    let threads: Vec<_> = [
        format!("/hls/{name}/seg-1-v1-a1.ts"),
        format!("/hls/{name}/seg-2-v1-a1.ts"),
        format!("/hls/{name}/seg-1-t3.ass"),
        format!("/hls/{name}/seg-2-t1.vtt"),
    ]
    .into_iter()
    .map(|path| {
        let engine = engine.clone();
        std::thread::spawn(move || (get(&engine, &path).status, path))
    })
    .collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while gate.held() < 1 {
        assert!(
            std::time::Instant::now() < deadline,
            "no reader reached the gate"
        );
        std::thread::yield_now();
    }
    for _ in 0..200 {
        std::thread::yield_now();
        assert_eq!(gate.held(), 1, "one timeline read");
    }
    gate.set_closed(false);
    for t in threads {
        let (status, path) = t.join().unwrap();
        assert_eq!(status, 200, "{path}");
    }
}

/// The segmented routes answer an error for a track they cannot serve, on
/// both loads.
#[test]
fn segmented_subtitle_errors() {
    let Some(root) = corpus() else { return };
    for min in [0, u64::MAX] {
        let (engine, _) = engine(&root, min);
        for (path, status) in [
            // An unknown track, an SRT track, a segment past the end.
            ("/hls/avc_aac_subs.mkv/seg-1-t9.ass", 404),
            ("/hls/avc_aac_subs.mkv/seg-1-t9.vtt", 404),
            ("/hls/avc_aac_subs.mkv/seg-1-t1.ass", 404),
            ("/hls/avc_aac_subs.mkv/seg-9-t3.ass", 404),
            ("/hls/avc_aac_subs.mkv/sub-t9-head.ass", 404),
            ("/hls/avc_aac_subs.mkv/sub-t1-head.ass", 404),
            // A PGS track has its own segments only, and only a PGS track.
            ("/hls/avc_aac_pgs.mkv/seg-1-t1.ass", 404),
            ("/hls/avc_aac_pgs.mkv/seg-1-t1.vtt", 404),
            ("/hls/avc_aac_pgs.mkv/seg-1-t9.sup", 404),
            ("/hls/avc_aac_pgs.mkv/seg-9-t1.sup", 404),
            ("/hls/avc_aac_subs.mkv/seg-1-t1.sup", 404),
            ("/hls/avc_aac_pgs.mkv/sub-t1-head.ass", 404),
            ("/hls/avc_aac.mkv/seg-1-t1.ass", 404),
        ] {
            assert_eq!(get(&engine, path).status, status, "{min} {path}");
        }
    }
}

const PGS: &str = "avc_aac_pgs.mkv";

/// The PGS segments of `name` in `root`, and the whole document.
fn pgs_segments(
    root: &str,
    engine: &Arc<Engine>,
    proto: &str,
    name: &str,
) -> (Vec<Vec<u8>>, Vec<u8>) {
    let list = get(engine, &format!("/{proto}/{name}/index-t1.m3u8"));
    assert_eq!(list.status, 200);
    let list = String::from_utf8(list.body).unwrap();
    let segments = list.lines().filter(|l| !l.starts_with('#'));
    let segments: Vec<_> = segments
        .map(|segment| {
            assert!(segment.ends_with("-t1.sup"), "{segment}");
            let r = get(engine, &format!("/{proto}/{name}/{segment}"));
            assert_eq!(r.status, 200, "{segment}");
            assert_eq!(
                r.headers.get("content-type").map(String::as_str),
                Some("application/octet-stream")
            );
            r.body
        })
        .collect();
    (segments, whole_sup(root, name))
}

/// The first PGS track of `name` as one `.sup` document, from the whole-file
/// parse.
fn whole_sup(root: &str, name: &str) -> Vec<u8> {
    let (engine, _) = engine(root, u64::MAX);
    let lease = engine.load_asset(&Context::background(), name).unwrap();
    let track = lease
        .asset()
        .tracks
        .iter()
        .find(|t| t.media_info.codec_id == crate::media::CodecId::PGS)
        .unwrap();
    let payloads = crate::httpx::container::read_subtitle_blocks(
        &engine.counters,
        lease.file(),
        &track.subtitle_blocks,
        &track.media_info.packing,
    )
    .ok()
    .unwrap();
    assert!(!payloads.is_empty());
    let blocks: Vec<_> = track
        .subtitle_blocks
        .iter()
        .zip(payloads)
        .map(|(b, data)| crate::subtitles::Block {
            start_ms: b.start_ms as i64,
            duration_ms: b.duration_ms as i64,
            data,
        })
        .collect();
    crate::subtitles::build_pgs_file(&blocks)
}

/// The `.sup` segments of a PGS track, in order, are the whole document, on
/// both grids, through the Cues (small reads of its own blocks) and from a
/// whole-file load. A segment without a display set is empty.
#[test]
fn pgs_segments_make_the_whole_document() {
    let Some(root) = corpus() else { return };
    for proto in ["hls", "hlsfmp4"] {
        for min in [0, u64::MAX] {
            let (engine, reads) = engine(&root, min);
            get(&engine, &format!("/hlsfmp4/{PGS}/index-v1-a1.m3u8"));
            take(&reads);
            let (segments, whole) = pgs_segments(&root, &engine, proto, PGS);
            assert!(segments.len() >= 3, "{}", segments.len());
            assert!(segments.iter().filter(|s| !s.is_empty()).count() >= 2);
            assert_eq!(segments.concat(), whole, "{proto} {min}");
            let reads = take(&reads);
            assert!(reads.iter().all(|&(_, n)| n <= 64 << 10), "{reads:?}");
        }
    }
    // The master playlist lists text tracks only.
    let (engine, _) = engine(&root, 0);
    let master = get(&engine, &format!("/hls/{PGS}/master.m3u8"));
    assert!(!String::from_utf8_lossy(&master.body).contains("SUBTITLES"));
}

/// A PGS segment whose video segment was read comes from that read, and one
/// that was served before is kept: neither reads the file again. Without
/// cued PGS blocks it reads the video segment's window.
#[test]
fn pgs_segments_share_the_reads_of_the_video() {
    let Some(root) = corpus() else { return };
    for (proto, ext) in [("hls", "ts"), ("hlsfmp4", "m4s")] {
        let (cued, _) = engine(&root, 0);
        let (lazy, reads) = engine(&root, 0);
        for k in 1..=3 {
            let path = format!("/{proto}/{PGS}/seg-{k}-t1.sup");
            let video = format!("/{proto}/{PGS}/seg-{k}-v1-a1.{ext}");
            assert_eq!(get(&lazy, &video).status, 200);
            take(&reads);
            let r = get(&lazy, &path);
            assert_eq!(r.status, 200, "{path}");
            assert_eq!(total(&take(&reads)), 0, "{path}");
            assert_eq!(r.body, get(&cued, &path).body, "{path}");
        }
        let (lazy, reads) = engine(&root, 0);
        let path = format!("/{proto}/{PGS}/seg-1-t1.sup");
        let first = get(&lazy, &path).body;
        assert!(!take(&reads).is_empty());
        assert_eq!(get(&lazy, &path).body, first);
        assert_eq!(total(&take(&reads)), 0);
    }
    let Some(mkvmerge) = find_bin("mkvmerge") else {
        eprintln!("skipping: no mkvmerge");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(mkvmerge)
        .args(["-q", "-o"])
        .arg(dir.path().join(PGS))
        .args(["--cues", "2:none"])
        .arg(format!("{root}/{PGS}"))
        .status()
        .unwrap();
    assert!(status.success());
    let dir = dir.path().to_string_lossy().into_owned();
    let (lazy, reads) = engine(&dir, 0);
    get(&lazy, &format!("/hlsfmp4/{PGS}/index-v1-a1.m3u8"));
    take(&reads);
    let (segments, whole) = pgs_segments(&dir, &lazy, "hls", PGS);
    assert_eq!(segments.concat(), whole);
    assert!(take(&reads).iter().any(|&(_, n)| n > 64 << 10));
}

/// Requests for one PGS segment share one read, and one that outwaits it is
/// told to ask again.
#[test]
fn pgs_segments_single_flight() {
    let Some(root) = corpus() else { return };
    let (engine, gate) = gated_engine(&root, std::time::Duration::from_millis(200));
    let video = get(&engine, &format!("/hls/{PGS}/seg-1-v1-a1.ts"));
    assert_eq!(video.status, 200);
    gate.set_closed(true);
    let path = format!("/hls/{PGS}/seg-3-t1.sup");
    let reader = {
        let (engine, path) = (engine.clone(), path.clone());
        std::thread::spawn(move || get(&engine, &path).status)
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while gate.held() < 1 {
        assert!(std::time::Instant::now() < deadline, "no read");
        std::thread::yield_now();
    }
    let late = get(&engine, &path);
    assert_eq!(late.status, 503);
    assert_eq!(
        late.headers.get("retry-after").map(String::as_str),
        Some("1")
    );
    assert_eq!(gate.held(), 1, "the second request read nothing");
    gate.set_closed(false);
    assert_eq!(reader.join().unwrap(), 200);
    assert_eq!(get(&engine, &path).status, 200);
}

/// Display sets of 4 MB each: `count` of them from `at` ms.
fn large_sets(at: u32, count: u32) -> Vec<u8> {
    let segment = |out: &mut Vec<u8>, pts: u32, kind: u8, body: &[u8]| {
        out.extend_from_slice(b"PG");
        out.extend_from_slice(&pts.to_be_bytes());
        out.extend_from_slice(&[0; 4]);
        out.push(kind);
        out.extend_from_slice(&(body.len() as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    let mut out = Vec::new();
    for i in 0..count {
        let pts = (at + i * 100) * 90;
        let composition = [7, 128, 4, 56, 0x10, 0, i as u8, 0x80, 0, 0, 0];
        segment(&mut out, pts, 0x16, &composition);
        for _ in 0..64 {
            segment(&mut out, pts, 0x15, &[0; 65_000]);
        }
        segment(&mut out, pts, 0x80, &[]);
    }
    out
}

/// A segment whose pictures are over the 16 MiB cap answers 413, and the
/// other segments of the track are served.
#[test]
fn a_pgs_segment_over_the_cap_is_told_apart() {
    let Some(root) = corpus() else { return };
    let Some(mkvmerge) = find_bin("mkvmerge") else {
        eprintln!("skipping: no mkvmerge");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let sup = dir.path().join("large.sup");
    let sets = [
        large_sets(1000, 1),
        large_sets(4500, 6),
        large_sets(9000, 1),
    ];
    std::fs::write(&sup, sets.concat()).unwrap();
    let status = std::process::Command::new(mkvmerge)
        .args(["-q", "-o"])
        .arg(dir.path().join(PGS))
        .arg(format!("{root}/avc_aac.mkv"))
        .arg(&sup)
        .status()
        .unwrap();
    assert!(status.success());
    let dir = dir.path().to_string_lossy().into_owned();
    for min in [0, u64::MAX] {
        let (engine, _) = engine(&dir, min);
        for (k, status) in [(1, 200), (2, 413), (3, 200), (2, 413)] {
            let r = get(&engine, &format!("/hls/{PGS}/seg-{k}-t1.sup"));
            assert_eq!(r.status, status, "{min} seg-{k}");
            assert!(status != 200 || r.body.len() > 4_000_000, "{min} seg-{k}");
        }
        // The same from the window of the video segment.
        get(&engine, &format!("/hls/{PGS}/seg-2-v1-a1.ts"));
        let r = get(&engine, &format!("/hlsfmp4/{PGS}/seg-2-t1.sup"));
        assert_eq!(r.status, 413, "{min}");
    }
}

/// Each fMP4 segment of `name` through the Cues path carries the whole-file
/// path's track runs: per track the same tfdt and the same sample durations
/// and composition offsets, so video and audio start where the whole-file
/// output starts them. Open GOPs: a window that starts on a CRA used to take
/// the key's own time as its decode origin (and the Cues grid's boundary, the
/// key's presentation time, as its slice start), one lead (its leading
/// pictures) later than the whole-file timeline, so its video ran that much
/// behind its audio and segments did not hold the whole-file frames. The last
/// segment is skipped (the Info duration against the last frame, see
/// `cues_segments_match_whole_file`), and so is the duration of the last
/// sample before it, which can be the file's last frame of a track (no
/// successor: the whole-file parse estimates it, a window takes the Info
/// duration).
fn cues_runs_match_whole_file(root: &str, name: &str) {
    let playlist = format!("/hlsfmp4/{name}/index-v1-a1.m3u8");
    let (full, _) = engine(root, u64::MAX);
    let (lazy, _) = engine(root, 0);
    let count = segment_count(&full, &playlist).min(segment_count(&lazy, &playlist));
    assert!(count >= 3, "{name}: {count} segments");
    let mut diffs = Vec::new();
    for i in 1..count {
        let path = format!("/hlsfmp4/{name}/seg-{i}-v1-a1.m4s");
        let (a, b) = (get(&full, &path), get(&lazy, &path));
        assert_eq!(
            (a.status, b.status),
            (200, 200),
            "{path} {:?}",
            String::from_utf8_lossy(&b.body)
        );
        let (a, b) = (fragment_runs(&a.body), fragment_runs(&b.body));
        assert_eq!(a.len(), b.len(), "{path}: tracks");
        for ((id, tfdt, want), (got_id, got_tfdt, got)) in a.into_iter().zip(b) {
            let mut same = (id, tfdt, want.len()) == (got_id, got_tfdt, got.len());
            if same && i + 1 == count {
                let n = want.len() - 1;
                same = want[..n] == got[..n] && want[n].1 == got[n].1;
            } else {
                same &= want == got;
            }
            if !same {
                let first = want.iter().zip(&got).position(|(x, y)| x != y);
                diffs.push(format!(
                    "{path} track {id}: tfdt {tfdt} against {got_tfdt}, {} against {} samples, \
                     first difference at {first:?}",
                    want.len(),
                    got.len(),
                ));
            }
        }
    }
    assert!(diffs.is_empty(), "{name}:\n{}", diffs.join("\n"));
}

/// Every sample of `name`, served through the Cues path, sits where the
/// whole-file path serves it: per track the same decode time, duration and
/// composition offset, so video and audio play in sync. Segment by segment
/// the two can differ: the Cues grid bounds segments at the keys'
/// presentation times, the whole-file grid at their decode times (earlier by
/// an open-GOP key's lead), and the segmenter groups the key intervals by
/// those durations. The last sample of a track (no successor) is compared
/// without its duration.
fn cues_timeline_matches_whole_file(root: &str, name: &str) {
    let playlist = format!("/hlsfmp4/{name}/index-v1-a1.m3u8");
    let timeline = |min| {
        let (e, _) = engine(root, min);
        let mut out: std::collections::BTreeMap<u32, Vec<(u64, u32, i32)>> = Default::default();
        // Segments are numbered by the grid: a key interval longer than
        // the segment duration leaves a number out.
        let body = get(&e, &playlist).body;
        let uris = String::from_utf8_lossy(&body)
            .lines()
            .filter(|l| l.starts_with("seg-"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for uri in uris {
            let resp = get(&e, &format!("/hlsfmp4/{name}/{uri}"));
            assert_eq!(resp.status, 200, "{name} {uri}");
            for (id, tfdt, samples) in fragment_runs(&resp.body) {
                let mut dts = tfdt;
                let run = out.entry(id).or_default();
                for (dur, cto) in samples {
                    run.push((dts, dur, cto));
                    dts += dur as u64;
                }
            }
        }
        for run in out.values_mut() {
            if let Some(last) = run.last_mut() {
                last.1 = 0;
            }
        }
        out
    };
    let (want, got) = (timeline(u64::MAX), timeline(0));
    assert_eq!(want.len(), got.len(), "{name}: tracks");
    for ((id, want), got) in want.iter().zip(got.values()) {
        let first = want.iter().zip(got).position(|(x, y)| x != y);
        assert!(
            first.is_none() && want.len() == got.len(),
            "{name} track {id}: {} against {} samples, first difference at {first:?}: {:?} against {:?}",
            want.len(),
            got.len(),
            first.map(|i| want[i]),
            first.map(|i| got[i]),
        );
    }
}

/// Key frames in the middle of clusters, and Cues that name only the cluster:
/// a segment ends inside a cluster, further in than the planner reads. The
/// window once ended there: the last frames were cut short or missing, and a
/// cut laced block made the segment a 404.
#[test]
fn cues_keys_inside_clusters_match_whole_file() {
    let Some(root) = corpus() else { return };
    let dir = tempfile::tempdir().unwrap();
    for name in ["avc_aac.mkv", "avc_flac.mkv"] {
        let data = std::fs::read(format!("{root}/{name}")).unwrap();
        // 3 s and 8 s clusters: in the second, a whole segment is in one
        // cluster.
        for n in [3, 8] {
            let file = format!("{n}_{name}");
            let joined = crate::mkv::repack::join_clusters(&data, 0, n);
            std::fs::write(dir.path().join(&file), joined).unwrap();
            let root = dir.path().to_string_lossy();
            let (lazy, _) = engine(&root, 0);
            let asset = lazy.probe_asset(&Context::background(), &file);
            assert!(asset.unwrap().0.mkv_lazy.is_some(), "{file}: no Cues");
            cues_timeline_matches_whole_file(&root, &file);
        }
    }
}

/// The real-world open-GOP HEVC fixture (CRA keys with an 83 ms lead between
/// IDRs; see `mkv::c1_tests`) through the Cues path.
#[test]
fn cues_open_gop_real_fixture_matches_whole_file() {
    let path = std::env::var_os("VOD_TEST_REAL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus/real/real_world_1min.mkv")
        });
    if !path.is_file() {
        return;
    }
    let root = path.parent().unwrap().to_string_lossy().into_owned();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    cues_runs_match_whole_file(&root, &name);
}

/// Writes the open-GOP HEVC file of `cues_open_gop_hevc_keeps_every_frame`
/// (`size` frames) to `dir/name`; `false` without ffmpeg or libx265.
fn write_open_gop_hevc(dir: &std::path::Path, name: &str, size: &str) -> bool {
    let Some(ffmpeg) = find_bin("ffmpeg") else {
        return false;
    };
    let encoders = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .unwrap();
    if !String::from_utf8_lossy(&encoders.stdout).contains(" libx265 ") {
        return false;
    }
    let out = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate=24:duration=12"))
        .args([
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "open-gop=1:keyint=48:min-keyint=48:scenecut=0:bframes=2:b-adapt=0:log-level=error",
        ])
        .arg(dir.join(name))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

/// The end key's lead is read past a Cues window (`peek_key_lead`): at most
/// one source read per segment beyond the window's own sequential reads.
/// The window holds the end key's cluster head; one read from the end key's
/// block on holds its leading pictures and the first trailing one.
#[test]
fn cues_end_key_peek_reads_once_per_segment() {
    let dir = tempfile::tempdir().unwrap();
    let name = "hevc_open_gop_peek.mkv";
    if !write_open_gop_hevc(dir.path(), name, "1920x1080") {
        return;
    }
    let root = dir.path().to_string_lossy().into_owned();
    let (engine, _, access) = engine_with_access(&root, 0);
    let playlist = format!("/hlsfmp4/{name}/index-v1.m3u8");
    let count = segment_count(&engine, &playlist);
    assert!(count >= 3, "{count} segments");
    for i in 1..=count {
        std::mem::take(&mut *access.lock().unwrap());
        let path = format!("/hlsfmp4/{name}/seg-{i}-v1.m4s");
        assert_eq!(get(&engine, &path).status, 200, "{path}");
        let hints = std::mem::take(&mut *access.lock().unwrap());
        let small = hints.iter().filter(|&&a| a == Access::Small).count();
        assert!(small <= 1, "{path}: {hints:?}");
    }
}

/// A source error while reading the end key's lead past a Cues window
/// fails the segment. Taking the estimate instead let the segment end where
/// the next one does not start (a CRA after an IDR, or the reverse), so
/// frames were dropped or doubled at the join.
#[test]
fn cues_end_key_peek_error_fails_the_segment() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct SmallFails {
        inner: Arc<dyn Source>,
        fail: Arc<AtomicBool>,
    }
    struct SmallFailsFile {
        file: Box<dyn File>,
        fail: Arc<AtomicBool>,
    }
    impl Source for SmallFails {
        fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
            Ok(Box::new(SmallFailsFile {
                file: self.inner.open(ctx, id)?,
                fail: self.fail.clone(),
            }))
        }
    }
    impl File for SmallFailsFile {
        fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
            self.file.read_at(p, off)
        }
        fn read_at_access(&self, p: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
            if access == Access::Small && self.fail.load(Ordering::SeqCst) {
                return (0, Some(Error::new("injected read error")));
            }
            self.file.read_at_access(p, off, access)
        }
        fn close(&self) -> Result<()> {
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
    let dir = tempfile::tempdir().unwrap();
    let name = "hevc_open_gop_peek_error.mkv";
    if !write_open_gop_hevc(dir.path(), name, "1920x1080") {
        return;
    }
    let fail = Arc::new(AtomicBool::new(false));
    let source = SmallFails {
        inner: Arc::new(crate::source::DirSource::new(
            dir.path().to_string_lossy().into_owned(),
        )),
        fail: fail.clone(),
    };
    let mut engine = Engine::new(Arc::new(source), 4000).unwrap();
    engine.set_mkv_cues_min_size(0);
    let engine = Arc::new(engine);
    assert!(segment_count(&engine, &format!("/hlsfmp4/{name}/index-v1.m3u8")) >= 3);
    fail.store(true, Ordering::SeqCst);
    let path = format!("/hlsfmp4/{name}/seg-2-v1.m4s");
    let failed = get(&engine, &path);
    assert_ne!(failed.status, 200, "{path}");
    fail.store(false, Ordering::SeqCst);
    assert_eq!(get(&engine, &path).status, 200, "{path}");
}

/// What one Cues segment request read: every byte, the bytes read more than
/// once, and the bytes of the end-key peek (`Access::Small`).
struct SegmentReads {
    total: u64,
    twice: u64,
    small: u64,
    /// The gaps between the reads that are not the peek's: none when they
    /// are one window.
    holes: u64,
}

fn segment_reads(reads: &[(u64, u64)], access: &[Access]) -> SegmentReads {
    let mut ranges: Vec<_> = reads.iter().map(|&(off, n)| (off, off + n)).collect();
    ranges.sort_unstable();
    let (mut twice, mut reach) = (0, 0);
    for &(lo, hi) in &ranges {
        twice += reach.min(hi).saturating_sub(lo);
        reach = reach.max(hi);
    }
    let small = reads
        .iter()
        .zip(access)
        .filter(|(_, &a)| a == Access::Small)
        .map(|(r, _)| r.1)
        .sum();
    let mut window: Vec<_> = reads
        .iter()
        .zip(access)
        .filter(|(_, &a)| a != Access::Small)
        .map(|(&(off, n), _)| (off, off + n))
        .collect();
    window.sort_unstable();
    let mut holes = 0;
    let mut reach = window.first().map_or(0, |r| r.0);
    for &(lo, hi) in &window {
        holes += lo.saturating_sub(reach);
        reach = reach.max(hi);
    }
    SegmentReads {
        total: total(reads),
        twice,
        small,
        holes,
    }
}

/// Each segment after the first (which also reads the timeline constants)
/// reads its Cues window once: the parse, the end-key peek and the frames
/// share one read of each byte. Slack: the end-key peek reads past the
/// window at most once per video track, `PEEK_READ` (64 KiB) each. The
/// asset cache's byte count follows the kept bytes as windows add and drop
/// them. Returns the bytes read over those segments, and whether an older
/// window lost its bytes to the limit.
fn cues_segments_read_once(root: &str, name: &str, video_tracks: u64) -> (u64, bool) {
    let (engine, reads, access) = engine_with_access(root, 0);
    let playlist = format!("/hlsfmp4/{name}/index-v1-a1.m3u8");
    let count = segment_count(&engine, &playlist);
    assert!(count >= 3, "{name}: {count} segments");
    let seg = |i: usize| format!("/hlsfmp4/{name}/seg-{i}-v1-a1.m4s");
    assert_eq!(get(&engine, &seg(1)).status, 200);
    let lease = engine.load_asset(&Context::background(), name).unwrap();
    let lazy = lease.asset().mkv_lazy.clone().expect("a Cues load");
    drop(lease);
    let mut sum = 0;
    let mut dropped = false;
    for i in 2..=count {
        take(&reads);
        std::mem::take(&mut *access.lock().unwrap());
        assert_eq!(get(&engine, &seg(i)).status, 200, "{}", seg(i));
        let got = segment_reads(&take(&reads), &std::mem::take(&mut *access.lock().unwrap()));
        sum += got.total;
        assert_eq!(
            got.twice,
            0,
            "{}: {} of {} bytes read twice",
            seg(i),
            got.twice,
            got.total
        );
        assert_eq!(
            got.holes,
            0,
            "{}: the window was not read in one piece",
            seg(i)
        );
        assert!(
            got.small <= video_tracks * (64 << 10),
            "{}: the end-key peek read {} bytes",
            seg(i),
            got.small
        );
        // The window keeps what it read (the end-key peek included), within
        // the limit, and counts it in the asset's memory.
        let (kept, limit) = lazy.kept_window_bytes();
        let held: usize = kept.iter().sum();
        assert!(
            held <= limit && lazy.mem_bytes() >= held,
            "{}: {kept:?}",
            seg(i)
        );
        if got.total as usize <= limit {
            assert_eq!(kept[0] as u64, got.total, "{}", seg(i));
        }
        dropped |= kept.iter().skip(1).any(|&k| k == 0);
        assert_eq!(
            engine.cache.current_bytes(),
            lease_free_mem(&engine, name),
            "{}: the cache does not count the kept bytes",
            seg(i)
        );
        // A retry is served from the kept window: nothing is read.
        assert_eq!(get(&engine, &seg(i)).status, 200);
        assert_eq!(total(&take(&reads)), 0, "{}: a retry read the file", seg(i));
    }
    eprintln!("{name}: segments 2..={count} read {sum} bytes");
    (sum, dropped)
}

/// The asset's memory as the cache last measured it is what it is now: no
/// request holds the asset, and the last lease to end measured it.
fn lease_free_mem(engine: &Arc<Engine>, name: &str) -> usize {
    let lease = engine.load_asset(&Context::background(), name).unwrap();
    let mem = lease.asset().mem_bytes();
    drop(lease);
    assert_eq!(engine.cache.current_bytes(), mem);
    mem
}

#[test]
fn cues_segment_reads_its_window_once() {
    if let Some(root) = corpus() {
        cues_segments_read_once(&root, "avc_aac.mkv", 1);
    }
    let dir = tempfile::tempdir().unwrap();
    let name = "hevc_open_gop_once.mkv";
    if write_open_gop_hevc(dir.path(), name, "1920x1080") {
        cues_segments_read_once(&dir.path().to_string_lossy(), name, 1);
    }
    let path = std::env::var_os("VOD_TEST_REAL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus/real/real_world_1min.mkv")
        });
    if path.is_file() {
        let root = path.parent().unwrap().to_string_lossy().into_owned();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // Its windows (about 26 MB) pass the 64 MiB limit by the third.
        let (_, dropped) = cues_segments_read_once(&root, &name, 1);
        assert!(dropped, "no window lost its kept bytes");
    }
}

/// The I-frame playlist of an fMP4 stream has the segments of the media
/// playlist, each as a file with just its key frame, on both load paths.
#[test]
fn an_fmp4_iframe_playlist_has_the_key_frame_of_each_segment() {
    let Some(root) = corpus() else { return };
    let base = "/hlsfmp4/avc_aac.mkv";
    let mdat = |body: &[u8]| {
        let at = body.windows(4).position(|w| w == b"mdat").expect("mdat");
        body[at + 4..].to_vec()
    };
    let mut bodies = Vec::new();
    for min_size in [u64::MAX, 1] {
        let (engine, _) = engine(&root, min_size);
        let text = |name: &str| {
            let response = get(&engine, &format!("{base}/{name}"));
            assert_eq!(response.status, 200, "{name}");
            String::from_utf8(response.body).unwrap()
        };
        let master = text("master-v1-a1.m3u8");
        let line = master.lines().find(|l| l.contains("I-FRAME-STREAM-INF"));
        let line = line.expect("an I-frame playlist");
        assert!(line.contains("URI=\"iframes-v1.m3u8\""), "{line}");

        let index = text("index-v1.m3u8");
        let iframes = text("iframes-v1.m3u8");
        assert!(iframes.contains("#EXT-X-I-FRAMES-ONLY\n"), "{iframes}");
        assert_eq!(
            iframes.replace("#EXT-X-I-FRAMES-ONLY\n", ""),
            index.replace("seg-", "iframe-")
        );

        let key = get(&engine, &format!("{base}/iframe-2-v1.m4s"));
        let segment = get(&engine, &format!("{base}/seg-2-v1.m4s"));
        assert_eq!((key.status, segment.status), (200, 200));
        let (key_data, segment_data) = (mdat(&key.body), mdat(&segment.body));
        assert!(key_data.len() < segment_data.len() / 4);
        assert!(segment_data.starts_with(&key_data));
        bodies.push(key.body);

        for (name, status) in [
            ("iframes-v1-a1.m3u8", 400),
            ("iframes-a1.m3u8", 400),
            ("iframe-2-a1.m4s", 404),
            ("iframe-99-v1.m4s", 404),
        ] {
            let got = get(&engine, &format!("{base}/{name}")).status;
            assert_eq!(got, status, "{name}");
        }
    }
    assert_eq!(bodies[0], bodies[1]);
}
