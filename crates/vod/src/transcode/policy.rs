//! Selection of the encoder for a new transcoding stream.
use super::{
    ffargs::{self, Profile},
    hw::{self, Status},
    pace,
};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, SystemTime},
};
pub const MAX_HW_DIM: i64 = 4096;
pub const REASON_HARDWARE: &str = "hardware";
pub const REASON_FAST: &str = "fast";
pub const REASON_FAST_SOFTWARE: &str = "fast_software";
pub const REASON_OFF: &str = "off";
pub const REASON_PROBE_PENDING: &str = "probe_pending";
pub const REASON_UNUSABLE: &str = "backend_unusable";
pub const REASON_DEGRADED: &str = "degraded";
pub const REASON_SOURCE: &str = "source";
pub const REASON_GRID: &str = "grid";
pub const REASON_HDR: &str = "hdr";
pub const REASON_MAX_SESSIONS: &str = "max_sessions";
pub const REASON_SMART_NONE: &str = "smart_none";
pub const REASON_HARDWARE_FAILED: &str = "hw_failed";
pub const REASON_CODEC_UNAVAILABLE: &str = "codec_unavailable";
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub width: i64,
    pub height: i64,
    pub bit_depth: i64,
    pub fps: f64,
    pub vfr: bool,
    pub hdr: bool,
    /// The picture is right only once its Dolby Vision RPU is applied.
    pub dovi: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub goos: String,
    pub mode: String,
    pub prefer: String,
    pub intent: String,
    pub report: Vec<Status>,
    pub software_spd: f64,
    /// What a software conversion costs; empty until it is measured.
    pub software_costs: pace::Costs,
    /// The measurement of `software_costs` still runs.
    pub measuring_costs: bool,
    pub hw_in_use: i64,
    pub max_sessions: i64,
    pub degraded: HashSet<String>,
    pub source: Source,
    pub segment_ms: u64,
    pub tone_map: HashMap<String, String>,
    /// The chain each hardware backend uses for HDR with `software_frames`.
    /// The filter needs software frames, so it is never a chain of the GPU.
    pub burn_tone_map: HashMap<String, String>,
    /// The chain each backend, `software` included, uses for a source that is
    /// `dovi`. It takes software frames, so burned-in subtitles use it too.
    pub dovi_tone_map: HashMap<String, String>,
    pub decode: bool,
    pub codec: String,
    /// The picture is changed by a filter that takes no frames of the GPU: burned-in
    /// subtitles, or a turn.
    pub software_frames: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub profile: Profile,
    pub reason: String,
    pub tone_map: String,
}
impl Input {
    /// The tone-map chain of `backend` for this source.
    fn chain(&self, backend: &str) -> &str {
        let chains = if self.source.dovi {
            &self.dovi_tone_map
        } else if self.software_frames && backend != "software" {
            &self.burn_tone_map
        } else {
            &self.tone_map
        };
        chains.get(backend).map_or("", String::as_str)
    }
    /// The chain a stream of this source uses when it is encoded in software.
    pub fn software_chain(&self) -> &str {
        self.chain("software")
    }
}
fn software(reason: &str) -> Decision {
    Decision {
        reason: reason.into(),
        ..Default::default()
    }
}
pub fn choose(input: &Input) -> Decision {
    let mut narrowed = input.clone();
    let hardware_only = !input.codec.is_empty() && input.codec != ffargs::CODEC_H264;
    if hardware_only {
        narrowed.report.retain(|s| {
            !s.profile.backend.is_empty() && s.name != "software" && s.codecs.contains(&input.codec)
        });
    }
    let mut d = choose_inner(&narrowed);
    if hardware_only {
        if !d.profile.hardware() {
            return software(REASON_CODEC_UNAVAILABLE);
        }
        d.profile.codec = input.codec.clone();
    }
    if input.source.hdr && !d.profile.hardware() && d.reason != REASON_CODEC_UNAVAILABLE {
        d.tone_map = input.software_chain().into();
    }
    d
}
fn choose_inner(input: &Input) -> Decision {
    if input.mode.is_empty() || input.mode == "none" {
        return software(REASON_OFF);
    }
    if input.report.is_empty() {
        return software(REASON_PROBE_PENDING);
    }
    let status = if input.mode == "smart" {
        match hw::smart(&input.goos, &input.report) {
            Some(s) => s,
            None => return software(REASON_SMART_NONE),
        }
    } else {
        match input
            .report
            .iter()
            .find(|s| s.name == input.mode && s.usable)
        {
            Some(s) => s,
            None => return software(REASON_UNUSABLE),
        }
    };
    let b = status.name.as_str();
    if input.degraded.contains(b) {
        return software(REASON_DEGRADED);
    }
    if input.source.width > MAX_HW_DIM
        || input.source.height > MAX_HW_DIM
        || input.source.bit_depth > 10
    {
        return software(REASON_SOURCE);
    }
    if !grid_ok(status, &input.source, input.segment_ms) {
        return software(REASON_GRID);
    }
    let tm = if input.source.hdr {
        let tm = input.chain(b);
        let full_ok = input.decode && b == ffargs::BACKEND_VIDEOTOOLBOX;
        if tm.is_empty() || (ffargs::tone_map_needs_full(tm) && !full_ok) {
            return software(REASON_HDR);
        }
        tm
    } else {
        ""
    };
    if input.max_sessions > 0 && input.hw_in_use >= input.max_sessions {
        return software(REASON_MAX_SESSIONS);
    }
    let mut profile = status.profile.clone();
    if profile.backend.is_empty() {
        profile = Profile {
            backend: b.into(),
            ..Default::default()
        };
    }
    profile.full = input.decode
        && !input.software_frames
        && b == ffargs::BACKEND_VIDEOTOOLBOX
        && (tm.is_empty() || ffargs::tone_map_needs_full(tm));
    let reason = if input.intent == "bulk" || input.prefer == "speed" {
        if input.software_spd > 0.0 && input.software_spd >= status.speed {
            return software(REASON_FAST_SOFTWARE);
        }
        REASON_FAST
    } else {
        REASON_HARDWARE
    };
    Decision {
        profile,
        reason: reason.into(),
        tone_map: tm.into(),
    }
}
fn grid_ok(status: &Status, src: &Source, seg_ms: u64) -> bool {
    if !status.fixed_gop {
        return true;
    }
    if src.vfr || src.fps <= 0.0 {
        return false;
    }
    let frames = src.fps * seg_ms as f64 / 1000.0;
    (frames - ((frames + 0.5) as i64) as f64).abs() < 1e-6
}
#[derive(Debug)]
pub struct Health {
    pub limit: usize,
    pub window: Duration,
    pub cooldown: Duration,
    fails: HashMap<String, Vec<SystemTime>>,
    until: HashMap<String, SystemTime>,
}
impl Default for Health {
    fn default() -> Self {
        Self {
            limit: 3,
            window: Duration::from_secs(300),
            cooldown: Duration::from_secs(600),
            fails: HashMap::new(),
            until: HashMap::new(),
        }
    }
}
impl Health {
    pub fn fail(&mut self, backend: &str, now: SystemTime) {
        let fails = self.fails.entry(backend.into()).or_default();
        fails.retain(|t| now.duration_since(*t).map_or(true, |d| d < self.window));
        fails.push(now);
        if fails.len() >= self.limit {
            self.until.insert(backend.into(), now + self.cooldown);
            fails.clear();
        }
    }
    pub fn degraded(&self, now: SystemTime) -> HashSet<String> {
        self.until
            .iter()
            .filter(|(_, until)| now < **until)
            .map(|(b, _)| b.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Input {
        Input {
            goos: "darwin".into(),
            mode: "smart".into(),
            software_spd: 13.0,
            segment_ms: 4000,
            report: vec![
                Status {
                    name: "videotoolbox".into(),
                    usable: true,
                    speed: 7.9,
                    profile: Profile {
                        backend: "videotoolbox".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Status {
                    name: "software".into(),
                    usable: true,
                    ..Default::default()
                },
            ],
            source: Source {
                width: 1920,
                height: 1080,
                fps: 23.976,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    #[test]
    fn choose_cases() {
        let mut cases: Vec<(Input, &str, bool)> = Vec::new();
        let mut i = base();
        i.mode.clear();
        cases.push((i, REASON_OFF, false));
        let mut i = base();
        i.mode = "none".into();
        cases.push((i, REASON_OFF, false));
        let mut i = base();
        i.report.clear();
        cases.push((i, REASON_PROBE_PENDING, false));
        cases.push((base(), REASON_HARDWARE, true));
        let mut i = base();
        i.mode = "videotoolbox".into();
        cases.push((i, REASON_HARDWARE, true));
        let mut i = base();
        i.mode = "vaapi".into();
        cases.push((i, REASON_UNUSABLE, false));
        let mut i = base();
        i.mode = "videotoolbox".into();
        i.report[0].usable = false;
        cases.push((i, REASON_UNUSABLE, false));
        let mut i = base();
        i.report[0].speed = 1.0;
        cases.push((i, REASON_SMART_NONE, false));
        let mut i = base();
        i.degraded.insert("videotoolbox".into());
        cases.push((i, REASON_DEGRADED, false));
        let mut i = base();
        i.source.width = 8192;
        cases.push((i, REASON_SOURCE, false));
        let mut i = base();
        i.source.hdr = true;
        cases.push((i, REASON_HDR, false));
        let mut i = base();
        i.source.hdr = true;
        i.tone_map.insert("videotoolbox".into(), "zscale".into());
        cases.push((i, REASON_HARDWARE, true));
        // A frame of the GPU is not turned and takes no subtitles.
        let mut i = base();
        i.decode = true;
        assert!(choose(&i).profile.full);
        i.software_frames = true;
        assert!(!choose(&i).profile.full && choose(&i).profile.hardware());
        // Burned-in subtitles use their own chain: a chain of the GPU cannot
        // take the overlay's software frames.
        let mut burn = base();
        burn.source.hdr = true;
        burn.software_frames = true;
        burn.tone_map
            .insert("videotoolbox".into(), "tonemap_videotoolbox".into());
        cases.push((burn.clone(), REASON_HDR, false));
        burn.burn_tone_map
            .insert("videotoolbox".into(), "libplacebo".into());
        cases.push((burn.clone(), REASON_HARDWARE, true));
        assert_eq!(choose(&burn).tone_map, "libplacebo");
        let mut i = burn.clone();
        i.mode = "videotoolbox".into();
        cases.push((i, REASON_HARDWARE, true));
        let mut i = burn.clone();
        i.mode = "vaapi".into();
        cases.push((i, REASON_UNUSABLE, false));
        let mut i = burn.clone();
        i.prefer = "speed".into();
        cases.push((i, REASON_FAST_SOFTWARE, false));
        let mut i = burn;
        i.max_sessions = 1;
        i.hw_in_use = 1;
        cases.push((i, REASON_MAX_SESSIONS, false));
        // Dolby Vision without a compatible base layer needs a chain that
        // applies its RPU, burned-in subtitles or not.
        let mut dovi = base();
        dovi.source.hdr = true;
        dovi.source.dovi = true;
        for chains in [&mut dovi.tone_map, &mut dovi.burn_tone_map] {
            chains.insert("videotoolbox".into(), "zscale".into());
            chains.insert("software".into(), "zscale".into());
        }
        cases.push((dovi.clone(), REASON_HDR, false));
        assert_eq!(choose(&dovi).tone_map, "", "a wrong picture is not made");
        dovi.dovi_tone_map
            .insert("software".into(), "tonemapx".into());
        assert_eq!(choose(&dovi).tone_map, "tonemapx");
        dovi.dovi_tone_map
            .insert("videotoolbox".into(), "libplacebo".into());
        cases.push((dovi.clone(), REASON_HARDWARE, true));
        assert_eq!(choose(&dovi).tone_map, "libplacebo");
        dovi.software_frames = true;
        cases.push((dovi.clone(), REASON_HARDWARE, true));
        assert_eq!(choose(&dovi).tone_map, "libplacebo");
        let mut i = base();
        i.max_sessions = 2;
        i.hw_in_use = 2;
        cases.push((i, REASON_MAX_SESSIONS, false));
        let mut i = base();
        i.max_sessions = 2;
        i.hw_in_use = 1;
        cases.push((i, REASON_HARDWARE, true));
        let mut i = base();
        i.intent = "bulk".into();
        cases.push((i, REASON_FAST_SOFTWARE, false));
        let mut i = base();
        i.prefer = "speed".into();
        cases.push((i, REASON_FAST_SOFTWARE, false));
        let mut i = base();
        i.intent = "bulk".into();
        i.software_spd = 3.0;
        cases.push((i, REASON_FAST, true));
        let mut i = base();
        i.intent = "bulk".into();
        i.software_spd = 0.0;
        cases.push((i, REASON_FAST, true));
        for (i, reason, hardware) in cases {
            let d = choose(&i);
            assert_eq!(d.reason, reason);
            assert_eq!(d.profile.hardware(), hardware);
        }
    }
}
