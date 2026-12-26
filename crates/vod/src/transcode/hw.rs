//! Port of `internal/transcode/hw`: proves which hardware encoders work on this
//! host (backlog B8, plan §7). It encodes a short generated clip with the real
//! encoder flags and checks the result lands on the segment grid, so a backend
//! that merely appears in `ffmpeg -encoders` is never trusted.
use super::child::run_child;
use super::ffargs::{self, Profile};
use super::pace::{self, Rates};
use super::spec;
use crate::context::Context;
use crate::error::{Error, Result};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Failure reasons (plan §7.2). Empty means usable.
pub const REASON_ENCODER_MISSING: &str = "encoder_missing";
pub const REASON_DEVICE_MISSING: &str = "device_missing";
/// A GPU is there, but no backend is for its vendor.
pub const REASON_NO_BACKEND: &str = "no_backend";
pub const REASON_PERMISSION_DENIED: &str = "permission_denied";
pub const REASON_DRIVER_ERROR: &str = "driver_error";
pub const REASON_SESSION_LIMIT: &str = "session_limit";
pub const REASON_GRID_FAILED: &str = "grid_failed";
pub const REASON_TONEMAP_FAILED: &str = "tonemap_failed";
/// The encoder runs, but its stream does not say that the picture is HDR.
pub const REASON_HDR_LOST: &str = "hdr_lost";
pub const REASON_TIMEOUT: &str = "timeout";
pub const REASON_UNKNOWN: &str = "unknown";
/// No reason yet: the test of this encoder has not finished.
pub const REASON_TESTING: &str = "testing";

/// The name of a report row for a GPU that no backend is for.
pub const UNMATCHED_GPU: &str = "gpu";

/// Status is one row of the probe report (plan §7.4). Software has a row too,
/// and so has a GPU that no backend is for ([`UNMATCHED_GPU`]).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub name: String,
    pub usable: bool,
    pub reason: String,
    pub detail: String,
    pub experimental: bool,
    pub codecs: Vec<String>,
    pub speed: f64,
    pub first_segment: f64,
    pub profile: Profile,
    pub fixed_gop: bool,
}

/// Runner runs one ffmpeg argv and returns its stderr. The production runner
/// executes the binary; tests substitute a fake (plan §11.2).
pub type Runner = Arc<dyn Fn(&Context, &[String]) -> (String, Option<Error>) + Send + Sync>;

/// Grid checks the segments a probe wrote (plan §7.2 step 2).
pub type Grid = Arc<dyn Fn(&Context, &str, u64, i64) -> Result<()> + Send + Sync>;

/// Config wires a probe.
#[derive(Clone, Default)]
pub struct Config {
    pub ffmpeg: String,
    pub run: Option<Runner>,
    pub grid: Option<Grid>,
    pub timeout: Duration,
    pub temp_dir: String,
    /// The x264 preset of the server's conversions; empty means veryfast.
    pub preset: String,
    /// Their `-threads`; 0 is ffmpeg's default.
    pub threads: i64,
}

pub const PROBE_SEG_MS: u64 = 4000;

/// Go's runtime.GOOS name for this build.
pub fn goos() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}
pub const PROBE_SEGMENTS: i64 = 3;

/// Experimental says whether a backend is Tier B on goos (plan §5): not yet
/// passed by a probe report from real hardware.
pub fn experimental(backend: &str, goos: &str) -> bool {
    match backend {
        ffargs::BACKEND_VIDEOTOOLBOX if goos == "darwin" => false,
        ffargs::BACKEND_QSV | ffargs::BACKEND_VAAPI if goos == "linux" => false,
        _ => true,
    }
}

/// Probe tests one backend. A backend whose encoder the caller already knows is
/// missing should be reported by the caller as REASON_ENCODER_MISSING without
/// calling probe.
pub fn probe(ctx: &Context, c: &Config, p: &Profile) -> Status {
    let b = p.backend.as_str();
    let mut st = Status {
        name: b.to_string(),
        experimental: experimental(b, goos()),
        profile: p.clone(),
        ..Default::default()
    };
    if b == ffargs::BACKEND_SOFTWARE {
        st.name = "software".into();
        st.experimental = false;
    }
    let timeout = if c.timeout.is_zero() {
        Duration::from_secs(60)
    } else {
        c.timeout
    };
    let run = c.run.clone();

    let tmp = if c.temp_dir.is_empty() {
        std::env::temp_dir()
    } else {
        c.temp_dir.clone().into()
    };
    let dir = match tempfile::Builder::new()
        .prefix("vod-hwprobe-")
        .tempdir_in(&tmp)
    {
        Ok(d) => d,
        Err(err) => {
            st.reason = REASON_UNKNOWN.into();
            st.detail = err.to_string();
            return st;
        }
    };

    let (probe_ctx, cancel) = ctx.with_timeout(timeout);
    let argv = ffargs::probe_args(&ffargs::ProbeJob {
        ffmpeg: c.ffmpeg.clone(),
        segment_ms: PROBE_SEG_MS,
        segments: PROBE_SEGMENTS,
        encoder: p.clone(),
        out_dir: dir.path().to_string_lossy().into_owned(),
    });
    let start = Instant::now();
    let (stderr, err) = match &run {
        Some(run) => run(&probe_ctx, &argv),
        None => exec_runner(&probe_ctx, &argv),
    };
    let wall = start.elapsed().as_secs_f64();
    if err.is_some() {
        if probe_ctx.err().is_some() || ctx.err().is_some() {
            st.reason = REASON_TIMEOUT.into();
        } else {
            st.reason = classify(&stderr);
        }
        st.detail = tail(&stderr);
        cancel.cancel();
        return st;
    }
    let grid = c.grid.clone();
    let grid = match grid {
        Some(g) => Some(g),
        None => ffprobe_grid(&c.ffmpeg),
    };
    if let Some(grid) = grid {
        if let Err(err) = grid(
            &probe_ctx,
            &dir.path().to_string_lossy(),
            PROBE_SEG_MS,
            PROBE_SEGMENTS,
        ) {
            st.reason = REASON_GRID_FAILED.into();
            st.detail = err.message().to_string();
            cancel.cancel();
            return st;
        }
    } else {
        st.detail = "grid unchecked: ffprobe not found".into();
    }
    if c.grid.is_none() && spec::keeps_hdr(&p.codec) {
        if let Err(err) = check_hdr(&probe_ctx, &c.ffmpeg, dir.path()) {
            st.reason = REASON_HDR_LOST.into();
            st.detail = err.message().to_string();
            cancel.cancel();
            return st;
        }
    }
    st.usable = true;
    st.codecs = vec![if p.codec.is_empty() {
        ffargs::CODEC_H264.into()
    } else {
        p.codec.clone()
    }];
    st.first_segment = wall;
    st.speed = (PROBE_SEG_MS * PROBE_SEGMENTS as u64) as f64 / 1000.0 / wall.max(0.001);
    cancel.cancel();
    st
}

/// Classify maps an ffmpeg stderr tail to a failure reason (plan §7.2 step 1).
pub fn classify(stderr: &str) -> String {
    let s = stderr.to_lowercase();
    let has = |subs: &[&str]| subs.iter().any(|x| s.contains(x));
    if has(&["permission denied", "operation not permitted"]) {
        return REASON_PERMISSION_DENIED.into();
    }
    if has(&[
        "no such file or directory",
        "cannot open display",
        "no device",
        "device not found",
        "failed to open",
        "no vaapi device",
        "cannot load libcuda",
        "no capable devices",
    ]) {
        return REASON_DEVICE_MISSING.into();
    }
    if has(&[
        "openencodesessionex failed",
        "incompatible client key",
        "out of memory",
        "too many sessions",
        "no free encoder",
        "encoder session",
    ]) {
        return REASON_SESSION_LIMIT.into();
    }
    if has(&[
        "driver",
        "unsupported",
        "not supported",
        "libva",
        "vaapi",
        "error initializing",
        "mfx",
        "hardware",
        "failed to create",
        "cannot create",
    ]) {
        return REASON_DRIVER_ERROR.into();
    }
    REASON_UNKNOWN.into()
}

/// tail keeps the last 600 bytes of s, which is where ffmpeg puts the cause.
fn tail(s: &str) -> String {
    let s = s.trim();
    if s.len() > 600 {
        let start = s.len() - 600;
        // Keep the truncation on a char boundary; ffmpeg stderr is UTF-8 in
        // practice, and Go simply slices bytes here.
        let start = (0..=start)
            .rev()
            .find(|i| s.is_char_boundary(*i))
            .unwrap_or(0);
        return format!("...{}", &s[start..]);
    }
    s.to_string()
}

fn exec_runner(ctx: &Context, argv: &[String]) -> (String, Option<Error>) {
    // The later runs of a test that was stopped for a film.
    if let Some(err) = ctx.err() {
        return (String::new(), Some(err));
    }
    let done = match run_child(
        ctx,
        std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped()),
    ) {
        Ok(done) => done,
        Err(err) => return (String::new(), Some(Error::from_io(&err))),
    };
    let text = String::from_utf8_lossy(&done.stderr.unwrap_or_default()).into_owned();
    if done.stopped.is_some() {
        return (text, done.stopped);
    }
    if done.status.success() {
        return (text, None);
    }
    let code = done.status.code().unwrap_or(-1);
    (text, Some(Error::new(format!("exit status {}", code))))
}

/// Checks that a probe's first segment says it is HDR10, as its source does.
/// Without an ffprobe there is no check.
fn check_hdr(ctx: &Context, ffmpeg: &str, dir: &Path) -> Result<()> {
    let Some(probe) = ffprobe(ffmpeg) else {
        return Ok(());
    };
    let done = run_child(
        ctx,
        std::process::Command::new(probe)
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
            .args(["stream=color_transfer", "-of", "csv=p=0"])
            .arg(dir.join("seg-0.ts"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null()),
    )
    .map_err(|e| Error::from_io(&e))?;
    if let Some(err) = done.stopped {
        return Err(err);
    }
    let out = done.stdout.unwrap_or_default();
    let transfer = String::from_utf8_lossy(&out);
    // A transport stream is listed twice: in its program and on its own.
    if transfer.lines().any(|line| line.trim() == "smpte2084") {
        return Ok(());
    }
    Err(Error::new(format!("transfer is {:?}", transfer.trim())))
}

/// The ffprobe that sits beside ffmpeg, or None when there is none.
fn ffprobe(ffmpeg: &str) -> Option<std::path::PathBuf> {
    if Path::new(ffmpeg).file_name().is_some_and(|n| n == ffmpeg) {
        which("ffprobe")
    } else {
        let p = Path::new(ffmpeg)
            .parent()
            .unwrap_or(Path::new("."))
            .join("ffprobe");
        p.exists().then_some(p)
    }
}

/// ffprobeGrid returns a Grid backed by ffmpeg's ffprobe, or None when there is
/// none.
fn ffprobe_grid(ffmpeg: &str) -> Option<Grid> {
    let probe = ffprobe(ffmpeg)?;
    Some(Arc::new(
        move |ctx: &Context, dir: &str, seg_ms: u64, n: i64| {
            for k in 0..n {
                let path = Path::new(dir).join(format!("seg-{}.ts", k));
                let fail = |msg: &str| Error::new(format!("segment {}: ffprobe: {}", k, msg));
                let done = run_child(
                    ctx,
                    std::process::Command::new(&probe)
                        .args([
                            "-v",
                            "error",
                            "-select_streams",
                            "v:0",
                            "-show_entries",
                            "packet=pts_time,flags",
                            "-of",
                            "csv=p=0",
                        ])
                        .arg(&path)
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped()),
                )
                .map_err(|e| fail(&e.to_string()))?;
                if let Some(err) = done.stopped {
                    return Err(fail(err.message()));
                }
                if !done.status.success() {
                    let err = done.stderr.unwrap_or_default();
                    return Err(fail(String::from_utf8_lossy(&err).trim()));
                }
                let out = done.stdout.unwrap_or_default();
                check_packets(&String::from_utf8_lossy(&out), k as usize, seg_ms)?;
            }
            Ok(())
        },
    ))
}

/// CheckPackets verifies one segment's packets, given as ffprobe csv lines
/// "pts_time,flags": the first packet is a keyframe at 10 + k*D within 1 ms and
/// no other packet is a keyframe (plan §7.2 step 2, a small TG3).
pub fn check_packets(csv: &str, k: usize, seg_ms: u64) -> Result<()> {
    let (mut first, mut seen, mut keys, mut first_key) = (0.0f64, false, 0, false);
    for line in csv.trim().split('\n') {
        let line = line.trim();
        let Some((pts, flags)) = line.split_once(',') else {
            continue;
        };
        let Ok(t) = pts.parse::<f64>() else {
            continue;
        };
        let key = flags.starts_with('K');
        if !seen {
            first = t;
            first_key = key;
            seen = true;
        }
        if key {
            keys += 1;
        }
    }
    if !seen {
        return Err(Error::new(format!("segment {} has no video packets", k)));
    }
    let want = spec::base_offset_ms(false) as f64 / 1000.0 + k as f64 * seg_ms as f64 / 1000.0;
    if !first_key {
        return Err(Error::new(format!(
            "segment {} does not start with a keyframe",
            k
        )));
    }
    if keys != 1 {
        return Err(Error::new(format!(
            "segment {} has {} keyframes, want 1",
            k, keys
        )));
    }
    if (first - want).abs() > 0.001 {
        return Err(Error::new(format!(
            "segment {} starts at {:.3} s, want {:.3} s",
            k, first, want
        )));
    }
    Ok(())
}

/// Encoder is the ffmpeg H.264 encoder name a backend needs, "" when it has none.
pub fn encoder(backend: &str) -> String {
    Profile {
        backend: backend.into(),
        ..Default::default()
    }
    .encoder()
}

/// The part of the host's file system that the enumeration reads. `root` is
/// `/`; a test points it at a folder tree of its own, so it reads with the same
/// code as a real host. A lookup names one directory and the start of an
/// entry's name: there is no pattern that could match nothing by mistake.
pub struct HostFs {
    root: PathBuf,
}

impl Default for HostFs {
    fn default() -> Self {
        Self::at("/")
    }
}

impl HostFs {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn real(&self, name: &str) -> PathBuf {
        self.root.join(name.trim_start_matches('/'))
    }

    fn exists(&self, name: &str) -> bool {
        self.real(name).exists()
    }

    /// The entries of `dir` whose name starts with `prefix`, sorted.
    fn entries(&self, dir: &str, prefix: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.real(dir)) else {
            return Vec::new();
        };
        let mut out: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(prefix))
            .map(|n| format!("{dir}/{n}"))
            .collect();
        out.sort();
        out
    }

    /// The processors this process may use: model and number. `None` when the
    /// model is not known.
    pub fn cpu(&self) -> Option<String> {
        let model = match goos() {
            "darwin" => {
                let mut ask = std::process::Command::new("/usr/sbin/sysctl");
                let said = ask.args(["-n", "machdep.cpu.brand_string"]).output().ok()?;
                String::from_utf8_lossy(&said.stdout).trim().to_string()
            }
            "windows" => std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
            _ => cpu_model(&std::fs::read_to_string(self.real("/proc/cpuinfo")).ok()?),
        };
        let count = std::thread::available_parallelism().ok()?;
        (!model.is_empty()).then(|| format!("{model} x{count}"))
    }

    /// The PCI vendor id of a render node ("0x8086"), `None` when the kernel
    /// names none. The node may be a link, as in `/dev/dri/by-path`.
    fn vendor(&self, node: &str) -> Option<String> {
        let target = std::fs::read_link(self.real(node)).unwrap_or_else(|_| node.into());
        let name = target.file_name()?.to_string_lossy().into_owned();
        let file = format!("/sys/class/drm/{name}/device/vendor");
        std::fs::read_to_string(self.real(&file))
            .ok()
            .map(|v| v.trim().to_string())
    }
}

/// What the enumeration found.
#[derive(Debug, Default)]
pub struct Candidates {
    /// The profiles worth probing.
    pub profiles: Vec<Profile>,
    /// A report row for each render node that no backend is for, so an admin
    /// sees that the GPU was found.
    pub unmatched: Vec<Status>,
}

/// Candidates lists the profiles worth probing on goos (plan §7.1), cheaply and
/// without running ffmpeg. device overrides the render node or device index; ""
/// means every render node, and each backend's default device.
pub fn candidates(goos: &str, host: &HostFs, device: &str) -> Candidates {
    let profiles = match goos {
        "darwin" => vec![Profile {
            backend: ffargs::BACKEND_VIDEOTOOLBOX.into(),
            ..Default::default()
        }],
        "windows" => vec![
            Profile {
                backend: ffargs::BACKEND_QSV.into(),
                windows: true,
                ..Default::default()
            },
            Profile {
                backend: ffargs::BACKEND_NVENC.into(),
                device: device.into(),
                ..Default::default()
            },
            Profile {
                backend: ffargs::BACKEND_AMF.into(),
                ..Default::default()
            },
        ],
        "linux" => return linux_candidates(host, device),
        _ => Vec::new(),
    };
    Candidates {
        profiles,
        unmatched: Vec::new(),
    }
}

/// Each render node is matched to the backends of its own vendor, so with two
/// GPUs neither is probed through the other's node.
fn linux_candidates(host: &HostFs, device: &str) -> Candidates {
    let mut out = Candidates::default();
    let on_node = |backend: &str, node: &str, amd: bool| Profile {
        backend: backend.into(),
        device: node.into(),
        amd,
        ..Default::default()
    };
    // A device index is for nvenc; only a path names a render node.
    let nodes = if device.starts_with('/') {
        vec![device.to_string()]
    } else {
        host.entries("/dev/dri", "renderD")
    };
    let mut nvidia = host.exists("/dev/nvidia0");
    let mut unnamed = Vec::new();
    for node in &nodes {
        match host.vendor(node).as_deref() {
            Some("0x8086") => {
                out.profiles.push(on_node(ffargs::BACKEND_QSV, node, false));
                out.profiles
                    .push(on_node(ffargs::BACKEND_VAAPI, node, false));
            }
            Some("0x1002") => out
                .profiles
                .push(on_node(ffargs::BACKEND_VAAPI, node, true)),
            Some("0x10de") => nvidia = true,
            Some(vendor) => out.unmatched.push(unmatched(
                node,
                format!("no backend is for GPU vendor {vendor}"),
            )),
            None => unnamed.push(node),
        }
    }
    if nvidia {
        out.profiles.push(Profile {
            backend: ffargs::BACKEND_NVENC.into(),
            device: device.into(),
            ..Default::default()
        });
    }
    let boards = out.profiles.len();
    if host.exists("/dev/mpp_service") {
        out.profiles.push(Profile {
            backend: ffargs::BACKEND_RKMPP.into(),
            ..Default::default()
        });
    }
    if !host.entries("/dev", "video").is_empty() {
        out.profiles.push(Profile {
            backend: ffargs::BACKEND_V4L2M2M.into(),
            ..Default::default()
        });
    }
    // The GPU of a board with its own video encoder (a Raspberry Pi, a
    // Rockchip) has no PCI vendor, and it is not what encodes there.
    if out.profiles.len() == boards {
        out.unmatched.extend(
            unnamed
                .into_iter()
                .map(|node| unmatched(node, "the GPU's vendor cannot be read".into())),
        );
    }
    out
}

fn unmatched(node: &str, detail: String) -> Status {
    Status {
        name: UNMATCHED_GPU.into(),
        reason: REASON_NO_BACKEND.into(),
        detail,
        profile: Profile {
            device: node.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// SmartMinSpeed is the floor `smart` applies (plan §7.3): below it a backend
/// would start every stream behind playback.
pub const SMART_MIN_SPEED: f64 = 2.0;

/// Smart picks a status from probe results the way plan §7.3 says: usable, not
/// experimental, at least SMART_MIN_SPEED, then the first in goos order.
pub fn smart<'a>(goos: &str, statuses: &'a [Status]) -> Option<&'a Status> {
    let order: &[&str] = match goos {
        "darwin" => &[ffargs::BACKEND_VIDEOTOOLBOX],
        "linux" => &[ffargs::BACKEND_QSV, ffargs::BACKEND_VAAPI],
        _ => &[],
    };
    for b in order {
        if let Some(s) = statuses.iter().find(|s| {
            s.profile.backend == *b && s.usable && !s.experimental && s.speed >= SMART_MIN_SPEED
        }) {
            return Some(s);
        }
    }
    None
}

/// ToneMapStatus is the result of test-running one HDR to SDR chain (plan §10).
#[derive(Clone, Debug, Default)]
pub struct ToneMapStatus {
    pub chain: String,
    pub usable: bool,
    pub reason: String,
    pub detail: String,
    pub luma: f64,
    pub naive: f64,
}

/// ToneMapMinDelta is how far the chain's mean luma must sit from the control.
pub const TONE_MAP_MIN_DELTA: f64 = 5.0;
/// ToneMapMinLuma is the darkest mean luma a chain may produce on the sample.
pub const TONE_MAP_MIN_LUMA: f64 = 40.0;

/// ProbeToneMap runs the control and then the chain, both on the generated PQ
/// sample, and accepts the chain when it runs and its output is a real
/// conversion: mean luma at least TONE_MAP_MIN_DELTA from the control and
/// inside the legal range.
pub fn probe_tone_map(ctx: &Context, c: &Config, tm: &str, enc: &Profile) -> ToneMapStatus {
    let mut st = ToneMapStatus {
        chain: tm.into(),
        ..Default::default()
    };
    let timeout = if c.timeout.is_zero() {
        Duration::from_secs(60)
    } else {
        c.timeout
    };
    let run = c.run.clone();
    let tmp = if c.temp_dir.is_empty() {
        std::env::temp_dir()
    } else {
        c.temp_dir.clone().into()
    };
    let dir = match tempfile::Builder::new()
        .prefix("vod-tmprobe-")
        .tempdir_in(&tmp)
    {
        Ok(d) => d,
        Err(err) => {
            st.reason = REASON_UNKNOWN.into();
            st.detail = err.to_string();
            return st;
        }
    };
    let (probe_ctx, cancel) = ctx.with_timeout(timeout);
    let sample_path = dir.path().join("sample.mkv");
    let sample = match &run {
        Some(run) => {
            let (_, err) = run(
                &probe_ctx,
                &ffargs::tone_map_sample_args(&c.ffmpeg, &sample_path.to_string_lossy()),
            );
            if err.is_some() {
                String::new()
            } else {
                sample_path.to_string_lossy().into_owned()
            }
        }
        None => {
            let (_, err) = exec_runner(
                &probe_ctx,
                &ffargs::tone_map_sample_args(&c.ffmpeg, &sample_path.to_string_lossy()),
            );
            if err.is_some() {
                String::new()
            } else {
                sample_path.to_string_lossy().into_owned()
            }
        }
    };
    let measure = |chain: &str, name: &str| -> (f64, String, Option<Error>) {
        let file = dir.path().join(name);
        let argv =
            ffargs::tone_map_probe_args(&c.ffmpeg, chain, enc, &sample, &file.to_string_lossy());
        let (stderr, err) = match &run {
            Some(run) => run(&probe_ctx, &argv),
            None => exec_runner(&probe_ctx, &argv),
        };
        if err.is_some() {
            if probe_ctx.err().is_some() {
                return (0.0, REASON_TIMEOUT.into(), err);
            }
            return (0.0, classify(&stderr), Some(Error::new(tail(&stderr))));
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) => return (0.0, REASON_UNKNOWN.into(), Some(Error::from_io(&e))),
        };
        match mean_yavg(&text) {
            Some(v) => (v, String::new(), None),
            None => (
                0.0,
                REASON_UNKNOWN.into(),
                Some(Error::new(format!("no luma statistics in {}", name))),
            ),
        }
    };
    let (naive, reason, err) = measure(ffargs::TONE_MAP_NONE, "control.txt");
    if let Some(err) = err {
        st.reason = reason;
        st.detail = format!("control run: {}", err.message());
        cancel.cancel();
        return st;
    }
    st.naive = naive;
    let (luma, reason, err) = measure(tm, "chain.txt");
    if let Some(err) = err {
        st.reason = reason;
        st.detail = err.message().to_string();
        cancel.cancel();
        return st;
    }
    st.luma = luma;
    // Kept as two comparisons, not a RangeInclusive::contains: Go's `luma <
    // ToneMapMinLuma || luma > 235` lets a NaN luma fall through.
    #[allow(clippy::manual_range_contains)]
    if luma < TONE_MAP_MIN_LUMA || luma > 235.0 {
        st.reason = REASON_TONEMAP_FAILED.into();
        st.detail = format!("mean luma {:.1} is black or outside the legal range", luma);
    } else if (luma - naive).abs() < TONE_MAP_MIN_DELTA {
        st.reason = REASON_TONEMAP_FAILED.into();
        st.detail = format!(
            "mean luma {:.1} equals the unconverted {:.1}: the chain only relabels the stream",
            luma, naive
        );
    } else {
        st.usable = true;
    }
    cancel.cancel();
    st
}

/// Test-runs a burn-in of the generated PQ sample with the software-frame chain
/// `tm` and the hardware encoder `enc` together. `None` when it works, else the
/// reason and ffmpeg's output. What the chain does to the picture is checked by
/// [`probe_tone_map`].
pub fn probe_burn(ctx: &Context, c: &Config, tm: &str, enc: &Profile) -> Option<(String, String)> {
    let timeout = if c.timeout.is_zero() {
        Duration::from_secs(60)
    } else {
        c.timeout
    };
    let run = |ctx: &Context, argv: &[String]| match &c.run {
        Some(run) => run(ctx, argv),
        None => exec_runner(ctx, argv),
    };
    let tmp = if c.temp_dir.is_empty() {
        std::env::temp_dir()
    } else {
        c.temp_dir.clone().into()
    };
    let dir = match tempfile::Builder::new()
        .prefix("vod-burnprobe-")
        .tempdir_in(&tmp)
    {
        Ok(d) => d,
        Err(err) => return Some((REASON_UNKNOWN.into(), err.to_string())),
    };
    let (probe_ctx, cancel) = ctx.with_timeout(timeout);
    let sample = dir.path().join("sample.mkv").to_string_lossy().into_owned();
    // Without libx265 there is no sample file: the generated picture is used.
    let (_, err) = run(
        &probe_ctx,
        &ffargs::tone_map_sample_args(&c.ffmpeg, &sample),
    );
    let sample = if err.is_some() { String::new() } else { sample };
    let (stderr, err) = run(
        &probe_ctx,
        &ffargs::burn_probe_args(&c.ffmpeg, tm, enc, &sample),
    );
    let failed = err.map(|_| {
        let reason = if probe_ctx.err().is_some() {
            REASON_TIMEOUT.into()
        } else {
            classify(&stderr)
        };
        (reason, tail(&stderr))
    });
    cancel.cancel();
    failed
}

/// How long the pace probe may take in all, making the clip, and one
/// conversion. A small host is slow at each of them and needs the answer most.
const PACE_TIMEOUT: Duration = Duration::from_secs(300);
const PACE_CLIP_TIMEOUT: Duration = Duration::from_secs(120);
const PACE_RUN_TIMEOUT: Duration = Duration::from_secs(45);
/// A conversion is measured over at least this time and this many frames.
const PACE_WINDOW: Duration = Duration::from_millis(1500);
const PACE_MIN_FRAMES: i64 = 24;
/// Goes up when the figure is taken or computed in another way, so that a
/// stored one no longer counts. The commands count by themselves.
const PACE_TIMING: u32 = 1;
/// The two output heights it times. Any other follows from them.
const PACE_HEIGHTS: (i64, i64) = (2160, 480);

/// What ffmpeg said about the frames it finished, and when.
#[derive(Clone, Copy, Debug)]
struct Report {
    at: Duration,
    frames: i64,
}

/// How an ffmpeg that reports its frames ended.
enum Ended {
    /// By itself, without an error.
    Finished,
    /// `enough` said so.
    Enough,
    TimedOut,
}

/// Runs `argv` for at most `limit` and gives each report of finished frames to
/// `enough`, which ends the run when it answers `true`. Returns how long the
/// run took too.
fn run_reporting(
    ctx: &Context,
    argv: &[String],
    limit: Duration,
    mut enough: impl FnMut(Report) -> bool + Send,
) -> Result<(Ended, Duration)> {
    let (ctx, cancel) = ctx.with_timeout(limit);
    let (reader, writer) = std::io::pipe().map_err(|e| Error::from_io(&e))?;
    let start = Instant::now();
    let (done, stopped_here) = std::thread::scope(|scope| {
        let stop = cancel.clone();
        let reports = scope.spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                let frames = line.strip_prefix("frame=").map(|n| n.trim().parse());
                let Some(Ok(frames)) = frames else { continue };
                let at = start.elapsed();
                if enough(Report { at, frames }) {
                    stop.cancel();
                    return true;
                }
            }
            false
        });
        let done = {
            let mut cmd = std::process::Command::new(&argv[0]);
            cmd.args(&argv[1..])
                .stdout(writer)
                .stderr(std::process::Stdio::piped());
            run_child(&ctx, &mut cmd)
            // The end of `cmd` closes our side of the pipe: the reader ends
            // with the last ffmpeg that writes to it.
        };
        (done, reports.join().unwrap_or(false))
    });
    let took = start.elapsed();
    cancel.cancel();
    let done = done.map_err(|e| Error::from_io(&e))?;
    let ended = match done.stopped {
        _ if stopped_here => Ended::Enough,
        Some(err) if err.is(&crate::error::DEADLINE_EXCEEDED) => Ended::TimedOut,
        Some(err) => return Err(err),
        None if done.status.success() => Ended::Finished,
        None => {
            let text = String::from_utf8_lossy(&done.stderr.unwrap_or_default()).into_owned();
            return Err(Error::new(format!("{}: {}", done.status, tail(&text))));
        }
    };
    Ok((ended, took))
}

/// The seconds a frame takes, and whether that is only the least it takes.
#[derive(Clone, Copy, Debug)]
struct FrameTime {
    seconds: f64,
    at_least: bool,
}

/// Times one conversion while it runs: the frames ffmpeg finished between two of
/// its own reports. The time before the first finished frame is left out, which
/// is for the start of ffmpeg and for filling its queues; a film pays it once.
///
/// It is one run, not the difference of two: with one, a moment in which the
/// host does something else is a small part of the time, and never a negative
/// one.
fn time_frames(ctx: &Context, argv: &[String], limit: Duration) -> Result<FrameTime> {
    let mut seen: Option<(Report, Report)> = None;
    let (ended, took) = run_reporting(ctx, argv, limit, |report| {
        if report.frames <= 0 {
            return false;
        }
        let (first, last) = seen.get_or_insert((report, report));
        *last = report;
        last.at - first.at >= PACE_WINDOW && last.frames - first.frames >= PACE_MIN_FRAMES
    })?;
    let made = seen.map_or(0, |(first, last)| last.frames - first.frames);
    if let (true, Some((first, last))) = (made >= PACE_MIN_FRAMES, seen) {
        return Ok(FrameTime {
            seconds: (last.at - first.at).as_secs_f64() / made as f64,
            at_least: false,
        });
    }
    if !matches!(ended, Ended::TimedOut) {
        return Err(Error::new(format!(
            "ffmpeg ended after {} frames",
            seen.map_or(0, |(_, last)| last.frames)
        )));
    }
    // Too slow to be measured, which says how slow it is at least. The next
    // frame was not finished; before the first one, all that ffmpeg may read
    // can be under way.
    let seconds = match seen {
        Some((first, _)) => took.saturating_sub(first.at).as_secs_f64() / (made + 1) as f64,
        None => took.as_secs_f64() / ffargs::PACE_FRAMES as f64,
    };
    Ok(FrameTime {
        seconds,
        at_least: true,
    })
}

/// Times software conversions of a 4K HDR clip, for each of `chains` (the empty
/// name is no tone map). A chain that could not be timed has the reason. `lap`
/// says whether nothing else worked on the machine since it was last asked.
pub fn probe_pace(
    ctx: &Context,
    c: &Config,
    chains: &[&str],
    lap: &mut dyn FnMut() -> bool,
) -> Result<Vec<(String, Result<Rates>)>> {
    let (ctx, cancel) = ctx.with_timeout(PACE_TIMEOUT);
    let measured = measure_pace(&ctx, c, chains, lap);
    cancel.cancel();
    measured
}

fn pace_args(c: &Config, ffmpeg: &str, sample: &str, chain: &str, height: i64) -> Vec<String> {
    let preset = if c.preset.is_empty() {
        "veryfast"
    } else {
        &c.preset
    };
    ffargs::pace_args(ffmpeg, sample, chain, height, preset, c.threads)
}

/// What the pace of `chain` answers: the commands that are timed, with the
/// encoder and its settings, and the version of the timing. A figure from
/// another question is not the answer to this one.
pub fn pace_question(c: &Config, chain: &str) -> String {
    let (large, small) = PACE_HEIGHTS;
    let timed = [large, small].map(|height| pace_args(c, "ffmpeg", "sample", chain, height));
    let clip = ffargs::pace_sample_args("ffmpeg", "sample");
    let commands: Vec<String> = [clip].iter().chain(&timed).map(|a| a.join(" ")).collect();
    format!("timing {PACE_TIMING}\n{}", commands.join("\n"))
}

fn measure_pace(
    ctx: &Context,
    c: &Config,
    chains: &[&str],
    lap: &mut dyn FnMut() -> bool,
) -> Result<Vec<(String, Result<Rates>)>> {
    if c.run.is_some() {
        return Err(Error::new("a fake ffmpeg reports no frames"));
    }
    let tmp = if c.temp_dir.is_empty() {
        std::env::temp_dir()
    } else {
        c.temp_dir.clone().into()
    };
    let dir = tempfile::Builder::new()
        .prefix("vod-paceprobe-")
        .tempdir_in(&tmp)
        .map_err(|e| Error::from_io(&e))?;
    let sample = dir.path().join("sample.mkv").to_string_lossy().into_owned();
    let limit = |max: Duration| if c.timeout.is_zero() { max } else { c.timeout };

    // A clip that is cut short is not the work that is asked for.
    let mut written = 0;
    let (ended, took) = run_reporting(
        ctx,
        &ffargs::pace_sample_args(&c.ffmpeg, &sample),
        limit(PACE_CLIP_TIMEOUT),
        |report| {
            written = report.frames;
            false
        },
    )?;
    if !matches!(ended, Ended::Finished) || written != ffargs::PACE_CLIP_FRAMES {
        return Err(Error::new(format!(
            "the clip has {written} of {} frames after {:.1} s",
            ffargs::PACE_CLIP_FRAMES,
            took.as_secs_f64()
        )));
    }

    let point = |chain: &str, height: i64| {
        let argv = pace_args(c, &c.ffmpeg, &sample, chain, height);
        time_frames(ctx, &argv, limit(PACE_RUN_TIMEOUT))
            .map_err(|e| Error::new(format!("at {height} lines: {}", e.message())))
    };
    let made = |height: i64| {
        let (w, h) = spec::output_size(ffargs::PACE_WIDTH, ffargs::PACE_HEIGHT, height);
        pace::megapixels(w, h)
    };
    let mut rates = |chain: &str| -> Result<Rates> {
        let source = pace::megapixels(ffargs::PACE_WIDTH, ffargs::PACE_HEIGHT);
        let (large, small) = PACE_HEIGHTS;
        lap();
        let (slow, fast) = (point(chain, large)?, point(chain, small)?);
        Ok(Rates {
            at_least: slow.at_least || fast.at_least,
            // The rates are the difference of both points, so one that was
            // slowed spoils them.
            provisional: !lap(),
            ..Rates::fit(
                source,
                (made(large), slow.seconds),
                (made(small), fast.seconds),
            )
        })
    };
    Ok(chains
        .iter()
        .map(|chain| (chain.to_string(), rates(chain)))
        .collect())
}

/// meanYAVG averages the lavfi.signalstats.YAVG values of a metadata=print file.
pub fn mean_yavg(s: &str) -> Option<f64> {
    let mut sum = 0.0;
    let mut n = 0;
    for line in s.split('\n') {
        let line = line.trim();
        let Some(idx) = line.find("lavfi.signalstats.YAVG=") else {
            continue;
        };
        let v = &line[idx + "lavfi.signalstats.YAVG=".len()..];
        let Ok(f) = v.parse::<f64>() else {
            continue;
        };
        sum += f;
        n += 1;
    }
    if n == 0 {
        None
    } else {
        Some(sum / n as f64)
    }
}

/// The processor models that `/proc/cpuinfo` lists, each once. ARM has numbers
/// and no name.
fn cpu_model(cpuinfo: &str) -> String {
    let mut models: Vec<&str> = Vec::new();
    for line in cpuinfo.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let names = ["model name", "CPU implementer", "CPU part", "CPU variant"];
        if names.contains(&key.trim()) && !models.contains(&value.trim()) {
            models.push(value.trim());
        }
    }
    models.join(" ")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(stderr: &str, err: Option<Error>) -> Runner {
        let stderr = stderr.to_string();
        Arc::new(move |_ctx, _argv| (stderr.clone(), err.clone()))
    }
    fn ok_grid() -> Grid {
        Arc::new(|_ctx, _dir, _ms, _n| Ok(()))
    }

    fn vt(speed: f64) -> Status {
        Status {
            name: "videotoolbox".into(),
            usable: true,
            speed,
            profile: Profile {
                backend: ffargs::BACKEND_VIDEOTOOLBOX.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A folder tree that looks like a Linux host. Real sysfs has a link from
    /// `renderD128` to a device folder that holds `vendor`; a folder reads the
    /// same.
    struct Host(tempfile::TempDir);
    impl Host {
        fn new(devices: &[&str]) -> Host {
            let host = Host(tempfile::tempdir().unwrap());
            for device in devices {
                host.file(device, "");
            }
            host
        }
        fn gpu(self, node: &str, vendor: &str) -> Host {
            self.file(&format!("/dev/dri/{node}"), "");
            self.file(
                &format!("/sys/class/drm/{node}/device/vendor"),
                &format!("{vendor}\n"),
            );
            self
        }
        fn file(&self, name: &str, text: &str) {
            let path = self.0.path().join(name.trim_start_matches('/'));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        fn found(&self, goos: &str, device: &str) -> (String, String) {
            let c = candidates(goos, &HostFs::at(self.0.path()), device);
            let node = |p: &Profile| p.device.trim_start_matches("/dev/dri/").to_string();
            let profiles = c.profiles.iter().map(|p| {
                let kind = match (p.amd, p.windows) {
                    (true, _) => "-amd",
                    (_, true) => "-win",
                    _ => "",
                };
                format!("{}{kind}@{}", p.backend, node(p))
            });
            let unmatched = c.unmatched.iter().map(|s| {
                assert_eq!(s.reason, REASON_NO_BACKEND);
                assert!(!s.usable);
                format!("{}: {}", node(&s.profile), s.detail)
            });
            (
                profiles.collect::<Vec<_>>().join(" "),
                unmatched.collect::<Vec<_>>().join(" "),
            )
        }
    }

    #[test]
    fn test_candidates() {
        let bare = || Host::new(&[]);
        for (name, goos, host, device, want, want_unmatched) in [
            ("mac", "darwin", bare(), "", "videotoolbox@", ""),
            ("windows", "windows", bare(), "", "qsv-win@ nvenc@ amf@", ""),
            ("other os", "plan9", bare(), "", "", ""),
            ("bare", "linux", bare(), "", "", ""),
            (
                "intel",
                "linux",
                bare().gpu("renderD128", "0x8086"),
                "",
                "qsv@renderD128 vaapi@renderD128",
                "",
            ),
            (
                "amd",
                "linux",
                bare().gpu("renderD128", "0x1002"),
                "",
                "vaapi-amd@renderD128",
                "",
            ),
            (
                "each vendor on its own node",
                "linux",
                bare()
                    .gpu("renderD128", "0x1002")
                    .gpu("renderD129", "0x8086"),
                "",
                "vaapi-amd@renderD128 qsv@renderD129 vaapi@renderD129",
                "",
            ),
            (
                "the chosen node",
                "linux",
                bare()
                    .gpu("renderD128", "0x1002")
                    .gpu("renderD129", "0x8086"),
                "/dev/dri/renderD129",
                "qsv@renderD129 vaapi@renderD129",
                "",
            ),
            (
                "nvidia, one backend for its two devices",
                "linux",
                Host::new(&["/dev/nvidia0"]).gpu("renderD128", "0x10de"),
                "",
                "nvenc@",
                "",
            ),
            (
                "an nvidia device index is not a render node",
                "linux",
                Host::new(&["/dev/nvidia0"]).gpu("renderD128", "0x8086"),
                "1",
                "qsv@renderD128 vaapi@renderD128 nvenc@1",
                "",
            ),
            (
                "rockchip",
                "linux",
                Host::new(&["/dev/mpp_service", "/dev/dri/renderD128"]),
                "",
                "rkmpp@",
                "",
            ),
            (
                "pi",
                "linux",
                Host::new(&["/dev/video10", "/dev/dri/renderD128"]),
                "",
                "v4l2m2m@",
                "",
            ),
            (
                "a virtual GPU",
                "linux",
                bare().gpu("renderD128", "0x1af4"),
                "",
                "",
                "renderD128: no backend is for GPU vendor 0x1af4",
            ),
            (
                "no vendor to read",
                "linux",
                Host::new(&["/dev/dri/renderD128"]),
                "",
                "",
                "renderD128: the GPU's vendor cannot be read",
            ),
        ] {
            assert_eq!(
                host.found(goos, device),
                (want.to_string(), want_unmatched.to_string()),
                "{name}"
            );
        }
        assert!(!experimental(ffargs::BACKEND_VIDEOTOOLBOX, "darwin"));
        assert!(experimental(ffargs::BACKEND_NVENC, "linux"));
        assert!(experimental(ffargs::BACKEND_QSV, "windows"));
        assert!(!experimental(ffargs::BACKEND_QSV, "linux"));
    }

    /// `/dev/dri/by-path` names a GPU by its slot, with a link to the node.
    #[cfg(unix)]
    #[test]
    fn a_linked_render_node_has_the_vendor_of_its_target() {
        let host = Host::new(&[]).gpu("renderD129", "0x8086");
        let link = "/dev/dri/by-path/pci-0000:00:02.0-render";
        std::fs::create_dir_all(host.0.path().join("dev/dri/by-path")).unwrap();
        std::os::unix::fs::symlink(
            "../renderD129",
            host.0.path().join(link.trim_start_matches('/')),
        )
        .unwrap();
        assert_eq!(
            host.found("linux", link).0,
            "qsv@by-path/pci-0000:00:02.0-render vaapi@by-path/pci-0000:00:02.0-render"
        );
    }

    fn luma_runner(control: f64, chain: f64, fail: &str) -> Runner {
        let fail = fail.to_string();
        Arc::new(move |_ctx, argv| {
            let joined = argv.join(" ");
            if !fail.is_empty() && joined.contains(&fail) {
                return (
                    format!("No such filter: '{}'", fail),
                    Some(Error::new("exit status 1")),
                );
            }
            let mut file = String::new();
            for a in argv {
                if let Some(i) = a.find("file=") {
                    file = a[i + "file=".len()..].to_string();
                }
            }
            let v = if joined.contains("-vf format=yuv420p,signalstats") {
                control
            } else {
                chain
            };
            let text = format!(
                "frame:0 pts:0\nlavfi.signalstats.YAVG={:.3}\nframe:1 pts:1\nlavfi.signalstats.YAVG={:.3}\n",
                v, v
            );
            let _ = std::fs::write(file, text);
            (String::new(), None)
        })
    }

    #[test]
    fn test_probe_tone_map() {
        let mut c = Config {
            ffmpeg: "ffmpeg".into(),
            ..Default::default()
        };
        c.run = Some(luma_runner(126.6, 150.2, ""));
        let st = probe_tone_map(
            &Context::background(),
            &c,
            ffargs::TONE_MAP_ZSCALE,
            &Profile::default(),
        );
        assert!(st.usable, "{:?}", st);
        assert_eq!((st.luma, st.naive), (150.2, 126.6));

        c.run = Some(luma_runner(126.6, 126.6, ""));
        let st = probe_tone_map(
            &Context::background(),
            &c,
            ffargs::TONE_MAP_VT,
            &Profile {
                backend: ffargs::BACKEND_VIDEOTOOLBOX.into(),
                ..Default::default()
            },
        );
        assert!(!st.usable && st.reason == REASON_TONEMAP_FAILED, "{:?}", st);

        c.run = Some(luma_runner(126.6, 16.0, ""));
        let st = probe_tone_map(
            &Context::background(),
            &c,
            ffargs::TONE_MAP_VAAPI,
            &Profile {
                backend: ffargs::BACKEND_VAAPI.into(),
                ..Default::default()
            },
        );
        assert!(!st.usable, "{:?}", st);

        c.run = Some(luma_runner(126.6, 250.0, ""));
        let st = probe_tone_map(
            &Context::background(),
            &c,
            ffargs::TONE_MAP_PLACEBO,
            &Profile::default(),
        );
        assert!(!st.usable, "{:?}", st);

        c.run = Some(luma_runner(126.6, 150.0, "tonemap_vaapi"));
        let st = probe_tone_map(
            &Context::background(),
            &c,
            ffargs::TONE_MAP_VAAPI,
            &Profile {
                backend: ffargs::BACKEND_VAAPI.into(),
                ..Default::default()
            },
        );
        assert!(
            !st.usable && !st.reason.is_empty() && !st.detail.is_empty(),
            "{:?}",
            st
        );
    }

    /// Two hosts are told apart by what does not change from one read to the
    /// next, as the clock does.
    #[test]
    fn a_cpu_is_its_models() {
        let intel = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-12400\ncpu MHz\t\t: 800.1\n\n\
                     processor\t: 1\nmodel name\t: Intel(R) Core(TM) i5-12400\ncpu MHz\t\t: 4100.7\n";
        assert_eq!(cpu_model(intel), "Intel(R) Core(TM) i5-12400");
        let arm = "processor\t: 0\nBogoMIPS\t: 48.00\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\
                   processor\t: 4\nCPU implementer\t: 0x41\nCPU part\t: 0xd0b\n";
        assert_eq!(cpu_model(arm), "0x41 0xd05 0xd0b");
        assert_eq!(cpu_model("processor\t: 0\n"), "");
    }
}
