//! Hardware probing and the engine's hardware view (backlog B8, plan §7).
//!
//! `HWState` holds the probe report and the inputs of the encoder policy. New
//! never waits on a GPU: the probe runs in the background, and what it has not
//! answered yet is not known ([`HWState::untested_for`]), which is not a "no".
//! Whoever needs the answer waits for it ([`HWState::wait_tested`]).
//!
//! The first test runs at once and to its end, also beside a conversion, because
//! playback needs an answer. It has only what the current setting can use. The
//! other encoders are for the settings page: each is tested when no conversion
//! runs ([`HWState::run_rest`]), and is [`hw::REASON_TESTING`] until then.
//!
//! What a conversion costs is not exact beside another one: that part runs again
//! when the machine is quiet ([`HWState::retest_pace`]). What a quiet machine
//! said is stored, and the next start of the server begins with it.
use super::types::*;
use crate::context::{CancelFunc, Context};
use crate::error::{Error, Result};
use crate::transcode::ffargs::{self, Profile};
use crate::transcode::hw;
use crate::transcode::machine::{Machine, Turn};
use crate::transcode::pace;
use crate::transcode::pace_store::PaceStore;
use crate::transcode::policy;
use crate::transcode::session::Logger;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Instant,
};

/// validHWAccel reports whether v is a value HWAccel accepts.
pub fn valid_hw_accel(v: &str) -> bool {
    match v {
        "" | HW_ACCEL_NONE | HW_ACCEL_SMART => true,
        _ => ffargs::known(v),
    }
}

fn is_off(mode: &str) -> bool {
    mode.is_empty() || mode == HW_ACCEL_NONE
}

/// HWSettings.validate validates a settings set without an engine.
pub fn validate_hw_settings(s: &HWSettings) -> Result<()> {
    if !valid_hw_accel(&s.accel) {
        return Err(Error::new(format!(
            "video: Options.Transcode.HWAccel {:?}: want none, smart or a known backend",
            s.accel
        )));
    }
    if s.max_sessions < 0 {
        return Err(Error::new(format!(
            "video: Options.Transcode.HWMaxSessions {} is negative",
            s.max_sessions
        )));
    }
    match s.prefer.as_str() {
        "" | "efficiency" | "speed" => {}
        _ => {
            return Err(Error::new(format!(
                "video: Options.Transcode.HWPrefer {:?}: want efficiency or speed",
                s.prefer
            )))
        }
    }
    if !matches!(s.decode.as_str(), "" | "on" | "off") {
        return Err(Error::new(format!(
            "video: Options.Transcode.HWDecode {:?}: want on or off",
            s.decode
        )));
    }
    Ok(())
}

/// The engine's hardware view: the probe report and the policy inputs.
pub struct HWState {
    state: Mutex<State>,
    /// Signals a change of `State::tested`, and the close.
    tested: Condvar,
    cfg: hw::Config,
    host: hw::HostFs,
    info: ffargs::Info,
    machine: Arc<Machine>,
    /// Keeps the software costs for the next start; `None` keeps nothing.
    pace_store: Option<PaceStore>,
    root: Context,
    stop: CancelFunc,
    logger: Option<Logger>,
    cancel: Mutex<Option<CancelFunc>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

struct State {
    mode: String,
    off: bool,
    prefer: String,
    device: String,
    max: i64,
    decode: bool,
    report: Vec<hw::Status>,
    soft_spd: f64,
    /// What software conversions cost, by tone-map chain.
    costs: pace::Costs,
    tone_maps: ToneMaps,
    goos: String,
    generation: u64,
    /// The mode whose encoders the last probe tests first.
    first: String,
    /// The last probe has encoders left to test.
    testing: bool,
    /// The last part of a probe that finished, whatever it found; `None` until
    /// the first one has. It is about the encoders of `first`.
    tested: Option<FfmpegTest>,
}

/// The HDR to SDR chain of each backend; "software" is a backend here.
#[derive(Default)]
struct ToneMaps {
    streams: HashMap<String, String>,
    /// The chains for streams with burned-in subtitles, for hardware backends.
    burn: HashMap<String, String>,
    /// The software-frame chain for a source that needs its Dolby Vision RPU
    /// applied, with and without burned-in subtitles.
    dovi: HashMap<String, String>,
}

impl State {
    /// Whether one of `chains` is one a stream would use.
    fn converts(&self, chains: &HashMap<String, String>) -> bool {
        if self.off {
            return chains.contains_key("software");
        }
        !chains.is_empty()
    }

    /// Whether `status` is of an encoder that the current mode can use.
    fn uses(&self, status: &hw::Status) -> bool {
        !self.off && (self.mode == HW_ACCEL_SMART || self.mode == status.name)
    }

    /// [`State::tested`] for the current mode, which can name an encoder that
    /// the probe did not test first.
    fn tested(&self) -> Option<FfmpegTest> {
        let mut own = self.report.iter().filter(|s| self.uses(s));
        if own.any(|s| s.reason == hw::REASON_TESTING) {
            return None;
        }
        self.tested
    }
}

/// The encoders that a probe leaves for later: their rows in the report.
struct Rest {
    rows: Vec<(usize, Profile)>,
    soft: SoftChains,
}

/// The software-frame chains tested so far, and whether each works.
type SoftChains = HashMap<&'static str, bool>;

/// newHWState starts the background probe. It runs when hardware is off too:
/// the report tells an admin what the host could do, and the policy still
/// answers software for "none" (ReasonOff), so probing changes no stream.
pub fn new_hw_state(
    mode: &str,
    prefer: &str,
    device: &str,
    max_sessions: i64,
    cfg: hw::Config,
    info: ffargs::Info,
    machine: Arc<Machine>,
    pace_store: Option<PaceStore>,
    logger: Option<Logger>,
) -> Arc<HWState> {
    let (root, stop) = Context::background().with_cancel();
    let state = Arc::new(HWState {
        state: Mutex::new(State {
            mode: mode.into(),
            off: is_off(mode),
            prefer: prefer.into(),
            device: device.into(),
            max: max_sessions,
            decode: false,
            report: Vec::new(),
            soft_spd: 0.0,
            costs: pace::Costs::new(),
            tone_maps: ToneMaps::default(),
            goos: hw::goos().into(),
            generation: 0,
            first: String::new(),
            testing: false,
            tested: None,
        }),
        tested: Condvar::new(),
        cfg,
        host: hw::HostFs::default(),
        info,
        machine,
        pace_store,
        root,
        stop,
        logger,
        cancel: Mutex::new(None),
        threads: Mutex::new(Vec::new()),
    });
    state.probe();
    state
}

impl HWState {
    /// setDecode records whether streams should decode and scale on the device
    /// where supported (HWDecode "on").
    pub fn set_decode(&self, decode: bool) {
        self.state.lock().unwrap().decode = decode;
    }

    fn log(&self, message: &str) {
        if let Some(logger) = &self.logger {
            logger.info(message, "");
        }
    }

    fn log_probe(&self, status: &hw::Status) {
        self.log(&format!(
            "hardware probe backend={} device={} usable={} reason={} speed={} detail={:?}",
            status.name,
            status.profile.device,
            status.usable,
            status.reason,
            status.speed,
            status.detail
        ));
    }

    /// A new probe begins, for the settings of now.
    fn next_generation(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.generation += 1;
        state.first = state.mode.clone();
        state.testing = true;
        state.generation
    }

    /// probe starts a background probe, replacing one that is still running:
    /// its result would describe settings that no longer apply. The report
    /// stays as it is until the new probe has tested what the settings use.
    fn probe(self: &Arc<Self>) {
        let generation = self.next_generation();
        if let Some(cancel) = self.cancel.lock().unwrap().take() {
            cancel.cancel();
        }
        let (ctx, cancel) = self.root.with_cancel();
        *self.cancel.lock().unwrap() = Some(cancel);
        let me = self.clone();
        let handle = thread::spawn(move || {
            let (rest, shared) = {
                // Whatever ends the probe, nobody waits for it any more.
                let _ended = ProbeEnded {
                    hw: &me,
                    ctx: ctx.clone(),
                    generation,
                };
                me.run(&ctx, generation)
            };
            me.run_rest(&ctx, generation, rest);
            me.retest_pace(&ctx, generation, shared);
        });
        self.threads.lock().unwrap().push(handle);
    }

    /// configure applies new settings to streams started from now on.
    pub fn configure(self: &Arc<Self>, s: &HWSettings) {
        let mut state = self.state.lock().unwrap();
        let mut reprobe = s.device != state.device;
        state.mode = s.accel.clone();
        state.off = is_off(&s.accel);
        state.prefer = s.prefer.clone();
        state.device = s.device.clone();
        state.max = s.max_sessions;
        state.decode = s.decode == "on";
        if !state.off
            && s.accel != HW_ACCEL_SMART
            && !state.report.is_empty()
            && !state.report.iter().any(|r| r.name == s.accel)
        {
            reprobe = true;
        }
        // The encoder of the new mode may be among those left for later, which
        // can take until a film has ended. A test that began for the automatic
        // mode covers the encoders of this host, and no other.
        if !state.off && state.testing && state.first != s.accel {
            let covered = state.first == HW_ACCEL_SMART
                && hw::candidates(&state.goos, &self.host, &state.device)
                    .profiles
                    .iter()
                    .any(|p| p.backend == s.accel);
            reprobe |= !covered;
        }
        drop(state);
        if reprobe {
            self.probe();
        }
    }

    /// run probes software and the encoders the current mode can use, and stores
    /// the report. Returns the other encoders, and the tone-map chains whose cost
    /// is to be measured on a quiet machine.
    fn run(&self, ctx: &Context, generation: u64) -> (Rest, Vec<String>) {
        let mut turn = self.machine.test();
        let (mode, device, goos) = {
            let state = self.state.lock().unwrap();
            (
                state.first.clone(),
                state.device.clone(),
                state.goos.clone(),
            )
        };
        // Every candidate is probed whatever the mode is, so the settings can
        // move between backends without a new probe, and the report always
        // lists all of them. A named backend is probed even if enumeration did
        // not list it: the admin asked for it, and the probe says whether it
        // works (plan §4.1).
        let hw::Candidates {
            profiles: mut cands,
            unmatched,
        } = hw::candidates(&goos, &self.host, &device);
        if !mode.is_empty()
            && mode != HW_ACCEL_NONE
            && mode != HW_ACCEL_SMART
            && !cands.iter().any(|p| p.backend == mode)
        {
            cands.push(Profile {
                backend: mode.clone(),
                device: device.clone(),
                windows: goos == "windows" && mode == ffargs::BACKEND_QSV,
                ..Default::default()
            });
        }
        for gpu in &unmatched {
            self.log_probe(gpu);
        }
        let mut statuses = unmatched;
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for profile in cands {
            let encoder = profile.encoder();
            let mut status = hw::Status {
                name: profile.backend.clone(),
                experimental: hw::experimental(&profile.backend, &goos),
                profile,
                ..Default::default()
            };
            if encoder.is_empty() || !self.info.encoders.contains(&encoder) {
                status.reason = hw::REASON_ENCODER_MISSING.into();
                self.log_probe(&status);
            } else {
                status.reason = hw::REASON_TESTING.into();
                let row = (statuses.len(), status.profile.clone());
                if mode == HW_ACCEL_SMART || mode == status.name {
                    first.push(row);
                } else {
                    rest.push(row);
                }
            }
            statuses.push(status);
        }
        for (at, profile) in &first {
            statuses[*at] = self.probe_encoder(ctx, profile);
            self.log_probe(&statuses[*at]);
        }
        // Software is measured too: "prefer speed" compares against it.
        let software = hw::probe(ctx, &self.cfg, &Profile::default());
        statuses.push(software.clone());
        {
            let mut state = self.state.lock().unwrap();
            // The first report is out before the tone maps are known, for the
            // streams that need none. A later one replaces both at once.
            if ctx.err().is_none() && state.generation == generation && state.tested.is_none() {
                state.report = statuses.clone();
                state.soft_spd = software.speed;
                state.tested = Some(FfmpegTest::Encoders);
                self.tested.notify_all();
            }
        }
        // Tone-map chains are probed with hardware off too.
        let mut soft = SoftChains::new();
        let mut tone_maps = self.software_tone_maps(ctx, &mut soft);
        // With two GPUs the policy uses the first usable one of a name.
        let mut seen = HashSet::new();
        for (at, _) in &first {
            if statuses[*at].usable && seen.insert(&statuses[*at].name) {
                self.probe_tone_maps(ctx, &statuses[*at], &mut soft, &mut tone_maps);
            }
        }
        {
            let mut state = self.state.lock().unwrap();
            // A probe that was replaced or stopped while it ran would store a
            // report for settings that no longer apply.
            if ctx.err().is_none() && state.generation == generation {
                state.report = statuses;
                state.soft_spd = software.speed;
                state.tone_maps = tone_maps;
                state.tested = state.tested.max(Some(FfmpegTest::ToneMaps));
                self.tested.notify_all();
            }
        }
        self.log(&format!(
            "hardware probe done mode={} software_speed={}",
            mode, software.speed
        ));
        let shared = self.first_pace(ctx, generation, &mut turn);
        (Rest { rows: rest, soft }, shared)
    }

    /// Tests the encoders that `run` left, each when no conversion runs. A
    /// conversion that starts ends the test of one, which begins again later: a
    /// film must not wait for the settings page.
    fn run_rest(&self, ctx: &Context, generation: u64, mut rest: Rest) {
        let mut seen = HashSet::new();
        for (at, profile) in rest.rows {
            let (status, tone_maps) = loop {
                let Some((quiet, _turn)) = self.machine.when_quiet(ctx) else {
                    return;
                };
                let status = self.probe_encoder(&quiet, &profile);
                let mut tone_maps = ToneMaps::default();
                if status.usable && !seen.contains(&status.name) {
                    self.probe_tone_maps(&quiet, &status, &mut rest.soft, &mut tone_maps);
                }
                if quiet.err().is_none() {
                    break (status, tone_maps);
                }
            };
            self.log_probe(&status);
            if status.usable {
                seen.insert(status.name.clone());
            }
            let mut state = self.state.lock().unwrap();
            if ctx.err().is_some() || state.generation != generation {
                return;
            }
            state.report[at] = status;
            state.tone_maps.streams.extend(tone_maps.streams);
            state.tone_maps.burn.extend(tone_maps.burn);
            state.tone_maps.dovi.extend(tone_maps.dovi);
        }
        let mut state = self.state.lock().unwrap();
        if ctx.err().is_none() && state.generation == generation {
            state.testing = false;
        }
    }

    /// Tests one encoder, and which codecs beyond H.264 it makes.
    fn probe_encoder(&self, ctx: &Context, profile: &Profile) -> hw::Status {
        let mut status = hw::probe(ctx, &self.cfg, profile);
        if !status.usable {
            return status;
        }
        // The other output codecs are probed the same way (backlog B8 P7); a
        // backend lists the codecs whose probe passed.
        for codec in ffargs::HARDWARE_CODECS {
            let mut candidate = profile.clone();
            candidate.codec = codec.into();
            if !ffargs::supported(&profile.backend, codec)
                || !self.info.encoders.contains(&candidate.encoder())
            {
                continue;
            }
            let codec_status = hw::probe(ctx, &self.cfg, &candidate);
            if codec_status.usable {
                status.codecs.push(codec.into());
            } else if ctx.err().is_none() {
                self.log(&format!(
                    "hardware codec probe backend={} codec={} reason={}",
                    status.name, codec, codec_status.reason
                ));
            }
        }
        status
    }

    /// Finds out what software conversions cost on this host. It comes last: it
    /// takes the longest, and only an automatic quality needs the answer. A
    /// chain whose cost is known from before is not measured now: a film that
    /// starts meanwhile would slow the test, and the test would slow the film.
    /// Returns the chains to measure when the machine is quiet.
    fn first_pace(&self, ctx: &Context, generation: u64, turn: &mut Turn) -> Vec<String> {
        let mut chains = vec![String::new()];
        let known = {
            let state = self.state.lock().unwrap();
            let maps = [&state.tone_maps.streams, &state.tone_maps.dovi];
            chains.extend(maps.iter().filter_map(|m| m.get("software").cloned()));
            state.costs.clone()
        };
        chains.dedup();
        let stored = self.stored_pace(chains.iter().filter(|chain| !known.contains_key(*chain)));
        let unknown: Vec<String> = chains
            .iter()
            .filter(|chain| !known.contains_key(*chain) && !stored.contains_key(*chain))
            .cloned()
            .collect();
        if !self.learn(ctx, generation, stored) {
            return Vec::new();
        }
        let mut disturbed = Vec::new();
        if !unknown.is_empty() {
            let (measured, again) = self.measure_pace(ctx, &unknown, turn);
            if !self.learn(ctx, generation, measured) {
                return Vec::new();
            }
            disturbed = again;
        }
        let state = self.state.lock().unwrap();
        let provisional = |chain: &String| {
            let rates = state.costs.get(chain);
            rates.map_or(disturbed.contains(chain), |rates| rates.provisional)
        };
        chains.into_iter().filter(provisional).collect()
    }

    /// Uses `costs` from now on, and stores those that are not provisional.
    /// False when the probe they belong to was replaced or stopped.
    fn learn(&self, ctx: &Context, generation: u64, costs: pace::Costs) -> bool {
        {
            let mut state = self.state.lock().unwrap();
            if ctx.err().is_some() || state.generation != generation {
                return false;
            }
            state.costs.extend(costs.clone());
        }
        let Some(store) = &self.pace_store else {
            return true;
        };
        for (chain, rates) in costs.iter().filter(|(_, rates)| !rates.provisional) {
            if let Err(err) = store.save(chain, &hw::pace_question(&self.cfg, chain), rates) {
                self.log(&format!("conversion pace is not stored: {}", err.message()));
            }
        }
        true
    }

    /// What an earlier start of the server measured for `chains`.
    fn stored_pace<'a>(&self, chains: impl Iterator<Item = &'a String>) -> pace::Costs {
        let Some(store) = &self.pace_store else {
            return pace::Costs::new();
        };
        let load = |chain: &'a String| {
            let stored = store.load(chain, &hw::pace_question(&self.cfg, chain));
            let rates = stored.unwrap_or_else(|err| {
                self.log(&format!(
                    "stored conversion pace is not used: {}",
                    err.message()
                ));
                None
            });
            Some((chain.clone(), rates?))
        };
        let costs: pace::Costs = chains.filter_map(load).collect();
        self.log_pace(&costs, "stored");
        costs
    }

    /// Measures the pace of `chains`, each time the machine is quiet, until
    /// every one had it to itself. A conversion that starts ends the test; the
    /// chains it had finished by then count.
    fn retest_pace(&self, ctx: &Context, generation: u64, mut chains: Vec<String>) {
        while !chains.is_empty() {
            self.log(&format!(
                "conversion pace of chains={chains:?} is measured again when no conversion runs"
            ));
            let Some((quiet, mut turn)) = self.machine.when_quiet(ctx) else {
                return;
            };
            let (mut costs, again) = self.measure_pace(&quiet, &chains, &mut turn);
            costs.retain(|_, rates| !rates.provisional);
            if !self.learn(ctx, generation, costs) {
                return;
            }
            chains = again;
        }
    }

    /// Times `chains` and logs the answers. The second list has the chains whose
    /// answer, or failure, something else on the machine may have caused.
    fn measure_pace(
        &self,
        ctx: &Context,
        chains: &[String],
        turn: &mut Turn,
    ) -> (pace::Costs, Vec<String>) {
        let names: Vec<&str> = chains.iter().map(String::as_str).collect();
        let mut costs = pace::Costs::new();
        turn.lap();
        // A failure can come from what happened before the chain, as the time
        // that a slowed one took.
        let mut disturbed = false;
        let measured = hw::probe_pace(ctx, &self.cfg, &names, &mut || {
            let alone = turn.lap();
            disturbed |= !alone;
            alone
        });
        disturbed |= !turn.lap();
        let measured = match measured {
            Ok(measured) => measured,
            Err(err) => {
                if ctx.err().is_none() {
                    self.log(&format!("conversion pace probe failed: {}", err.message()));
                }
                let again = if disturbed {
                    chains.to_vec()
                } else {
                    Vec::new()
                };
                return (costs, again);
            }
        };
        let mut shared = Vec::new();
        for (chain, rates) in measured {
            if rates.as_ref().map_or(disturbed, |rates| rates.provisional) {
                shared.push(chain.clone());
            }
            match rates {
                Ok(rates) => drop(costs.insert(chain, rates)),
                // Stopped, for a conversion or for good.
                Err(_) if ctx.err().is_some() => {}
                Err(err) => self.log(&format!(
                    "conversion pace of chain={chain:?} is unknown: {}",
                    err.message()
                )),
            }
        }
        self.log_pace(&costs, "measured");
        (costs, shared)
    }

    fn log_pace(&self, costs: &pace::Costs, from: &str) {
        for (chain, rates) in costs {
            let speed = |height| {
                let work = pace::Work {
                    codec: ffargs::CODEC_H264.into(),
                    tone_map: chain.clone(),
                    src_width: 3840,
                    src_height: 2160,
                    fps: 24.0,
                    height,
                    ..Default::default()
                };
                let cost = pace::Ledger::default().cost(&work, costs, std::time::SystemTime::now());
                cost.map_or(0.0, |cost| 1.0 / cost.seconds)
            };
            self.log(&format!(
                "conversion pace of 4K 24 fps in software chain={chain:?} from={from} provisional={} speed_2160={:.2} speed_1080={:.2} speed_480={:.2} rates={rates:?}",
                rates.provisional,
                speed(2160),
                speed(1080),
                speed(480)
            ));
        }
    }

    /// The first software-frame chain of the build that works and `fits`, for
    /// Dolby Vision only one that applies its RPU. Each chain is tested when it
    /// is asked for, and once: the later ones only stand in for the first.
    fn soft_chain(
        &self,
        ctx: &Context,
        soft: &mut SoftChains,
        dovi: bool,
        fits: impl Fn(&str) -> bool,
    ) -> Option<&'static str> {
        let chains = ffargs::TONE_MAPS.iter().copied().filter(|tm| {
            ffargs::tone_map_available(tm, &self.info.filters)
                && !ffargs::tone_map_hardware_output(tm)
                && (!dovi || ffargs::tone_map_applies_dovi(tm))
        });
        for tm in chains {
            let works = soft.get(tm).copied().unwrap_or_else(|| {
                let r = hw::probe_tone_map(ctx, &self.cfg, tm, &Profile::default());
                // A test that was stopped is no answer.
                if ctx.err().is_none() {
                    self.log(&format!(
                        "tone-map probe chain={tm} usable={} reason={} detail={:?}",
                        r.usable, r.reason, r.detail
                    ));
                    soft.insert(tm, r.usable);
                }
                r.usable
            });
            if works && fits(tm) {
                return Some(tm);
            }
        }
        None
    }

    /// The HDR to SDR chains of streams encoded in software (plan §10).
    fn software_tone_maps(&self, ctx: &Context, soft: &mut SoftChains) -> ToneMaps {
        let mut out = ToneMaps::default();
        for (dovi, map) in [(false, &mut out.streams), (true, &mut out.dovi)] {
            if let Some(tm) = self.soft_chain(ctx, soft, dovi, |_| true) {
                map.insert("software".into(), tm.into());
            }
        }
        out
    }

    /// Adds the HDR to SDR chains of the backend of `status`, whose encoder
    /// works. A software-frame chain counts for it only when it also works
    /// together with that encoder: burned-in subtitles always need one, and
    /// other HDR uses it when no device chain works.
    fn probe_tone_maps(
        &self,
        ctx: &Context,
        status: &hw::Status,
        soft: &mut SoftChains,
        out: &mut ToneMaps,
    ) {
        let with_encoder = |tm: &str| {
            let failed = hw::probe_burn(ctx, &self.cfg, tm, &status.profile);
            let (reason, detail) = failed.clone().unwrap_or_default();
            if ctx.err().is_none() {
                self.log(&format!(
                    "burn-in tone-map probe backend={} chain={tm} usable={} reason={reason} detail={detail:?}",
                    status.name,
                    failed.is_none(),
                ));
            }
            failed.is_none()
        };
        let burn = self.soft_chain(ctx, soft, false, with_encoder);
        // The same chain needs no second run when it applies the RPU.
        let dovi = burn
            .filter(|tm| ffargs::tone_map_applies_dovi(tm))
            .or_else(|| self.soft_chain(ctx, soft, true, with_encoder));
        let device = ffargs::TONE_MAPS.iter().copied().find(|tm| {
            if !ffargs::tone_map_hardware_output(tm)
                || !ffargs::tone_map_available(tm, &self.info.filters)
                || !ffargs::tone_map_fits(tm, &status.profile.backend)
            {
                return false;
            }
            let r = hw::probe_tone_map(ctx, &self.cfg, tm, &status.profile);
            if ctx.err().is_none() {
                self.log(&format!(
                    "tone-map probe backend={} chain={tm} usable={} reason={} detail={:?}",
                    status.name, r.usable, r.reason, r.detail
                ));
            }
            r.usable
        });
        for (map, chain) in [
            (&mut out.dovi, dovi),
            (&mut out.burn, burn),
            (&mut out.streams, device.or(burn)),
        ] {
            if let Some(tm) = chain {
                map.insert(status.name.clone(), tm.into());
            }
        }
    }

    /// The next part of the first probe that a conversion needs and that has
    /// not finished. With hardware off only a tone-mapped one needs any.
    pub fn untested_for(&self, tone_mapped: bool) -> Option<FfmpegTest> {
        let state = self.state.lock().unwrap();
        let encoders = (!state.off).then_some(FfmpegTest::Encoders);
        let tone_maps = tone_mapped.then_some(FfmpegTest::ToneMaps);
        let mut needed = encoders.into_iter().chain(tone_maps);
        needed.find(|part| state.tested() < Some(*part))
    }

    /// Waits until `part` of a probe has finished, at most until `until`;
    /// whether it has. A closed state answers at once.
    pub fn wait_tested(&self, part: FfmpegTest, until: Instant) -> bool {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.tested() >= Some(part) {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || self.root.err().is_some() {
                return false;
            }
            state = self.tested.wait_timeout(state, left).unwrap().0;
        }
    }

    /// policyBase is the engine-owned part of the policy input.
    pub fn policy_base(&self) -> policy::Input {
        let state = self.state.lock().unwrap();
        policy::Input {
            goos: state.goos.clone(),
            mode: state.mode.clone(),
            prefer: state.prefer.clone(),
            report: state.report.clone(),
            software_spd: state.soft_spd,
            software_costs: state.costs.clone(),
            measuring_costs: state.tested < Some(FfmpegTest::Pace),
            max_sessions: state.max,
            decode: state.decode,
            tone_map: state.tone_maps.streams.clone(),
            burn_tone_map: state.tone_maps.burn.clone(),
            dovi_tone_map: state.tone_maps.dovi.clone(),
            ..Default::default()
        }
    }

    /// active is the backend an interactive 1080p stream would get now.
    pub fn active(&self) -> String {
        let mut input = self.policy_base();
        input.segment_ms = 4000;
        input.source = policy::Source {
            width: 1920,
            height: 1080,
            ..Default::default()
        };
        policy::choose(&input).profile.backend
    }

    /// report is the current probe table, empty until the probe finishes.
    pub fn report(&self) -> Vec<HWBackendStatus> {
        let state = self.state.lock().unwrap();
        state
            .report
            .iter()
            .map(|s| HWBackendStatus {
                name: s.name.clone(),
                device: s.profile.device.clone(),
                usable: s.usable,
                reason: s.reason.clone(),
                detail: s.detail.clone(),
                experimental: s.experimental,
                codecs: s.codecs.clone(),
                speed: s.speed,
                first_segment: s.first_segment,
                fixed_gop: s.fixed_gop,
            })
            .collect()
    }

    pub fn close(&self) {
        self.stop.cancel();
        {
            // Under the lock, so no waiter misses it between its check and its
            // wait.
            let _state = self.state.lock().unwrap();
            self.tested.notify_all();
        }
        let handles: Vec<_> = self.threads.lock().unwrap().drain(..).collect();
        for handle in handles {
            let _ = handle.join();
        }
    }

    /// codecs lists the output codecs beyond h264 that a usable hardware
    /// backend passed the probe for, in the order of `HARDWARE_CODECS`.
    pub fn codecs(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        if state.off {
            return Vec::new();
        }
        let mut out = Vec::new();
        for codec in ffargs::HARDWARE_CODECS {
            if state.report.iter().any(|s| {
                s.usable
                    && s.profile.backend != ffargs::BACKEND_SOFTWARE
                    && s.codecs.iter().any(|c| c == codec)
            }) {
                out.push(codec.into());
            }
        }
        out
    }

    /// toneMapAny reports whether a tone-mapping chain passed the probe that
    /// a stream would use. With hardware off every stream is encoded in
    /// software, so only the software-frame chain (zscale, libplacebo) counts:
    /// a hardware backend's chain passing must not make HDR transcodable when
    /// that backend is never used, and the software chain must make it so even
    /// though hardware is off. Policy applies that same chain to a software
    /// stream (`policy::choose`).
    pub fn tone_map_any(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.converts(&state.tone_maps.streams)
    }

    /// The same for a source that needs its Dolby Vision RPU applied.
    pub fn dovi_tone_map_any(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.converts(&state.tone_maps.dovi)
    }
}

/// Marks the whole probe as finished when it ends, also when a part of it
/// failed: a part that found nothing is an answer.
struct ProbeEnded<'a> {
    hw: &'a HWState,
    ctx: Context,
    generation: u64,
}

impl Drop for ProbeEnded<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.hw.state.lock() else {
            return;
        };
        // A probe that was replaced or stopped answers nothing.
        if self.ctx.err().is_none() && state.generation == self.generation {
            // Without an answer by now, it does not come.
            for at in 0..state.report.len() {
                let status = &state.report[at];
                if state.uses(status) && status.reason == hw::REASON_TESTING {
                    state.report[at].reason = hw::REASON_UNKNOWN.into();
                }
            }
            state.tested = Some(FfmpegTest::Pace);
            self.hw.tested.notify_all();
        }
    }
}

#[cfg(test)]
impl HWState {
    /// A state with no background probe, an explicit OS and a fake runner and
    /// grid.
    pub(crate) fn test_state(
        mode: &str,
        goos: &str,
        info: ffargs::Info,
        cfg: hw::Config,
    ) -> Arc<HWState> {
        Self::test_state_on(hw::HostFs::default(), mode, goos, info, cfg)
    }
    /// [`HWState::test_state`] on a host whose files are under another root.
    pub(crate) fn test_state_on(
        host: hw::HostFs,
        mode: &str,
        goos: &str,
        info: ffargs::Info,
        cfg: hw::Config,
    ) -> Arc<HWState> {
        let (root, stop) = Context::background().with_cancel();
        Arc::new(HWState {
            state: Mutex::new(State {
                mode: mode.into(),
                off: is_off(mode),
                prefer: String::new(),
                device: String::new(),
                max: 0,
                decode: false,
                report: Vec::new(),
                soft_spd: 0.0,
                costs: pace::Costs::new(),
                tone_maps: ToneMaps::default(),
                goos: goos.into(),
                generation: 0,
                first: String::new(),
                testing: false,
                tested: None,
            }),
            tested: Condvar::new(),
            cfg,
            host,
            info,
            machine: Arc::default(),
            pace_store: None,
            root,
            stop,
            logger: None,
            cancel: Mutex::new(None),
            threads: Mutex::new(Vec::new()),
        })
    }
    /// Runs one probe synchronously.
    pub(crate) fn run_once(self: &Arc<Self>, ctx: &Context) {
        let generation = self.next_generation();
        let (rest, _) = self.run(ctx, generation);
        self.run_rest(ctx, generation, rest);
    }
    pub(crate) fn machine(&self) -> &Arc<Machine> {
        &self.machine
    }
    pub(crate) fn probe_once(self: &Arc<Self>) {
        self.probe();
    }
    pub(crate) fn join(self: &Arc<Self>) {
        let handles: Vec<_> = self.threads.lock().unwrap().drain(..).collect();
        for handle in handles {
            let _ = handle.join();
        }
    }
    pub(crate) fn set_prefer_max(&self, prefer: &str, max: i64) {
        let mut state = self.state.lock().unwrap();
        state.prefer = prefer.into();
        state.max = max;
    }
    pub(crate) fn device(&self) -> String {
        self.state.lock().unwrap().device.clone()
    }
    pub(crate) fn set_tone_maps(&self, maps: HashMap<String, String>) {
        self.state.lock().unwrap().tone_maps.streams = maps;
    }
}

#[cfg(test)]
mod hwaccel_tests;
#[cfg(test)]
mod pace_tests;
