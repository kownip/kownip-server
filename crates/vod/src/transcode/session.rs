//! Decides which ffmpeg process produces
//! which segment. A media request is answered by one Segment call: it returns a
//! cached segment, waits for a run that is about to produce it, or starts a run
//! there. The rest of the package keeps that cheap without leaving encoders
//! running that nobody uses: runs are shared by viewers at the same position,
//! merged when they catch up, paused or stopped when they run too far ahead,
//! and reaped when idle.
//!
//! Why one mutex: each decision reads several runs and streams at once, and they
//! must see one consistent state. Lock order is manager, then stream, then run.

use std::collections::HashMap;
use std::io::{BufRead as _, Read as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::context::Context;
use crate::error::{Error, Result, CONTEXT_CANCELED};
use crate::gotime::Time;
use crate::source::{Access, File};

use super::ffargs;
use super::initcache;
use super::loopback::{self, UploadFunc};
use super::machine::{Machine, Turn};
use super::pace;
use super::policy;
use super::proc;
use super::spec::{AudioSpec, Spec};
use super::store;
use crate::api::{FfmpegTest, Speed};

sentinel!(pub ERR_BUSY, "transcode: concurrency cap reached");
sentinel!(pub ERR_TIMEOUT, "transcode: segment not ready in time");
sentinel!(pub ERR_ENCODER, "transcode: encoder failed");
sentinel!(pub ERR_PAST_END, "transcode: segment past end of output");
sentinel!(pub ERR_CLOSED, "transcode: manager closed");
sentinel!(
    pub ERR_CODEC_UNAVAILABLE,
    "transcode: no hardware encoder for the codec"
);
sentinel!(
    pub ERR_HDR_UNAVAILABLE,
    "transcode: no tone-mapping chain for the HDR source"
);
sentinel!(
    /// This viewer's stream cannot be converted, now or later. Every request of
    /// the viewer gets it until [`Manager::release`]. Never given for a fault
    /// that can pass: that is a plain [`ERR_ENCODER`].
    pub ERR_REFUSED,
    "transcode: the film cannot be converted"
);
sentinel!(
    /// ffmpeg gave up on a readable source before it made anything. Once is not
    /// a verdict: see [`Manager::judge`].
    ERR_NOTHING_MADE,
    "transcode: ffmpeg made nothing"
);

pub const REASON_SEEK: &str = "seek";
pub const REASON_MERGED: &str = "merged";
pub const REASON_AHEAD: &str = "ahead";
pub const REASON_IDLE: &str = "idle";
pub const REASON_EVICTED: &str = "evicted";
pub const REASON_CLOSED: &str = "closed";
pub const REASON_INIT: &str = "init";
pub const REASON_FINISHED: &str = "finished";
pub const REASON_ERROR: &str = "error";
/// A source read failed and ffmpeg could not go on: the output it wrote last is
/// cut short, which says nothing about the encoder or the length of the file.
pub const REASON_SOURCE: &str = "source";
pub const REASON_BUSY: &str = "busy";
/// The media server said a viewer stopped watching, and nobody else uses the run
/// ([`Manager::release`]).
pub const REASON_RELEASED: &str = "released";
/// End reason of a run whose source open or ffmpeg start failed (or panicked)
/// before it ran. Internal: such a run has no start event, so no end event.
const START_FAILED: &str = "start_failed";

/// How long a run that only the init segment was asked of goes on after that.
/// ffmpeg uploads the init just before its first segment, and a player asks for
/// that segment as soon as it has the init.
pub const INIT_GRACE: Duration = Duration::from_secs(5);
pub const STOP_GRACE: Duration = Duration::from_secs(2);
pub const FAILURE_MEMO: Duration = Duration::from_secs(10);
/// How long a refusal is kept after the viewer's last request, for a viewer who
/// goes away without [`Manager::release`].
pub const REFUSAL_KEPT: Duration = Duration::from_secs(60 * 60);
pub const MAX_REPLANS: usize = 3;
pub const DEFAULT_STARTUP: Duration = Duration::from_secs(3);
/// Segments a run over an on-demand source ([`File::on_demand`]) may get ahead
/// of the last request before it pauses, when `max_ahead` is not lower. Every
/// segment of lead is source read before anyone asked for it: on disk that is
/// cheap, but on an on-demand file it is a download, and ffmpeg reads the whole
/// interleaved file even for an audio-only run. With `max_ahead`'s 15, a start
/// or a seek into a 19 Mbit/s film downloaded 60 s of it (some 145 MB) within
/// seconds, beside the player's own reads, most of it never played when the
/// viewer seeks again or stops. Two keep the next segment ready when the
/// player asks for it: the run resumes when the player reaches the last one
/// it made, and an audio run makes a segment in a fraction of its length.
pub const ON_DEMAND_MAX_AHEAD: i64 = 2;

/// Registrar hands a run its loopback URLs.
pub trait Registrar: Send + Sync {
    fn register(
        &self,
        file: Arc<dyn File>,
        mod_time: Time,
        on_upload: Option<UploadFunc>,
    ) -> (loopback::Run, Box<dyn Fn() + Send + Sync>);
}

impl Registrar for loopback::Server {
    fn register(
        &self,
        file: Arc<dyn File>,
        mod_time: Time,
        on_upload: Option<UploadFunc>,
    ) -> (loopback::Run, Box<dyn Fn() + Send + Sync>) {
        loopback::Server::register(self, file, mod_time, on_upload)
    }
}

/// Opener leases the source File for the run's lifetime. release is called
/// exactly once, after ffmpeg has exited and the run's token is unregistered.
pub type Opener =
    Arc<dyn Fn(&Context) -> Result<(Arc<dyn File>, Time, Box<dyn FnOnce() + Send>)> + Send + Sync>;

pub use super::log::Logger;

/// Event is the internal mirror of vod.TranscodeEvent.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub kind: String,
    pub id: crate::source::Id,
    pub stream: String,
    pub encoder: String,
    pub encoder_why: String,
    pub run_id: u64,
    pub spec: Spec,
    pub start_segment: i64,
    pub segments: i64,
    pub reason: String,
    pub duration: Duration,
    pub err: Option<Error>,
    pub running: i64,
    pub stderr_tail: String,
}

/// Config is the Manager's wiring and limits. Zero durations and counts take
/// the defaults named in each comment.
#[derive(Clone)]
pub struct Config {
    pub ffmpeg: String,
    pub cache: Option<Arc<store::Cache>>,
    pub inits: Option<Arc<dyn initcache::Store>>,
    pub ffmpeg_version: String,
    pub max_concurrent: i64,
    pub idle_timeout: Duration,
    /// How long a request waits while the conversion makes no progress. See
    /// [`Patience`].
    pub segment_timeout: Duration,
    pub max_ahead: i64,
    pub threads: i64,
    pub preset: String,
    pub policy: Option<Arc<dyn Fn(&policy::Input) -> policy::Decision + Send + Sync>>,
    pub policy_base: Option<Arc<dyn Fn() -> policy::Input + Send + Sync>>,
    /// Waits, at most the given time, until the policy knows what this ffmpeg
    /// can do for a stream (`true`: one that is tone-mapped). Returns the part
    /// of the test it still needs then. `None`: it always knows.
    pub wait_tested: Option<WaitTested>,
    pub starter: Option<Arc<dyn proc::Starter>>,
    pub loopback: Option<Arc<dyn Registrar>>,
    /// Shared with the test of the host. `None`: nothing else uses it.
    pub machine: Option<Arc<Machine>>,
    pub logger: Option<Logger>,
    /// Event sink. Events arrive in order and never
    /// concurrently: delivery is serialised, and a caller returns only after the
    /// events it queued have been delivered, so a `close` that returned has
    /// delivered every `"end"`.
    ///
    /// The callback runs with the manager's **state lock released**, so it may
    /// call [`Manager::running`]. It must not call [`Manager::segment`],
    /// [`Manager::init`] or [`Manager::close`]: those deliver through the same
    /// slot the callback is running in, and a non-reentrant mutex makes that a
    /// deadlock.
    pub on_event: Option<Arc<dyn Fn(&Event) + Send + Sync>>,
    pub now: Option<Arc<dyn Fn() -> SystemTime + Send + Sync>>,
    pub reap_interval: Duration,
    pub exit_grace: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ffmpeg: String::new(),
            cache: None,
            inits: None,
            ffmpeg_version: String::new(),
            max_concurrent: 0,
            idle_timeout: Duration::ZERO,
            segment_timeout: Duration::ZERO,
            max_ahead: 0,
            threads: 0,
            preset: String::new(),
            policy: None,
            policy_base: None,
            wait_tested: None,
            starter: None,
            loopback: None,
            machine: None,
            logger: None,
            on_event: None,
            now: None,
            reap_interval: Duration::ZERO,
            exit_grace: Duration::ZERO,
        }
    }
}

/// See [`Config::wait_tested`].
pub type WaitTested = Arc<dyn Fn(bool, Duration) -> Option<FfmpegTest> + Send + Sync>;

/// The error for an answer that depends on a part of the ffmpeg test that still
/// runs: ask again.
pub fn not_tested(part: FfmpegTest) -> Error {
    Error::value("transcode: ffmpeg is still being tested", part)
}

/// The part of the ffmpeg test that `err` waits for, if it is [`not_tested`].
pub fn untested_part(err: &Error) -> Option<FfmpegTest> {
    err.downcast_ref::<FfmpegTest>().copied()
}

/// StreamKey identifies one stream: an item, its version, and every field that
/// changes the bytes ffmpeg writes.
#[derive(Clone, Debug, Default)]
pub struct StreamKey {
    pub id: crate::source::Id,
    pub version: String,
    pub spec: Spec,
    pub audio: AudioSpec,
    pub video_pos: i64,
    pub audio_pos: i64,
    pub burn_pos: i64,
    pub src_width: i64,
    pub src_height: i64,
    /// The file tells a player to turn the picture or to cut its borders. ffmpeg
    /// does that with filters, and only to frames that are not on the GPU. It
    /// follows from `id` and `version`, so the hash leaves it out.
    pub edited: bool,
    /// This and `fps` are for the expected cost only: they follow from `id` and
    /// `version`, so the hash leaves them out. vod's name of the source codec.
    pub src_codec: String,
    /// Zero when unknown.
    pub fps: f64,
    pub segment_ms: u64,
    pub duration_ms: u64,
    /// Where the presentation starts in the source (the first video frame), ms.
    pub source_start_ms: u64,
    /// Where the output starts, ms (see `ffargs::Job::served_start_ms`).
    pub served_start_ms: u64,
    /// The source's edit list cuts a track (see `ffargs::Job::source_cut`).
    pub source_cut: bool,
    /// See `ffargs::Job::ts_seek`. It follows from `id` and `version`, so the hash
    /// leaves it out.
    pub ts_seek: Option<ffargs::TsSeek>,
    pub fmp4: bool,
    pub encoder: ffargs::Profile,
    pub hdr: bool,
    /// An HDR source that is right only with its Dolby Vision RPU applied.
    pub dovi: bool,
    pub tone_map: String,
    pub intent: String,
}
impl StreamKey {
    /// Hash names the stream in the segment cache. Strings are quoted so that no
    /// field can run into the next one, and the digest is cut to 128 bits.
    pub fn hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut s = format!(
            "{:?} {:?} {:?} {} {} {} {} {} {} {} {} {} {}",
            self.id,
            self.version,
            self.spec.video_codec,
            self.spec.max_height,
            self.spec.max_bitrate_bps,
            self.spec.burn_subtitle,
            self.video_pos,
            self.audio_pos,
            self.burn_pos,
            self.src_width,
            self.src_height,
            self.segment_ms,
            self.duration_ms
        );
        if self.source_start_ms > 0 {
            s.push_str(&format!(" start{}", self.source_start_ms));
        }
        if self.served_start_ms > 0 {
            s.push_str(&format!(" served{}", self.served_start_ms));
        }
        if self.source_cut {
            s.push_str(" cut");
        }
        if self.fmp4 {
            s.push_str(" fmp4");
        }
        if self.encoder.hardware() {
            s.push_str(&format!(
                " hw {:?} {:?} {:?} {} {} {}",
                self.encoder.backend,
                self.encoder.codec,
                self.encoder.device,
                self.encoder.q,
                self.encoder.windows,
                self.encoder.amd
            ));
            if self.encoder.full {
                s.push_str(" full");
            }
        }
        if self.hdr {
            s.push_str(&format!(" hdr {:?}", self.tone_map));
        }
        if self.dovi {
            s.push_str(" dovi");
        }
        if self.audio_only() {
            s.push_str(&format!(
                " audio {:?} {} {}",
                self.audio.codec, self.audio.channels, self.audio.bitrate_bps
            ));
        }
        let digest = Sha256::digest(s.as_bytes());
        let mut out = String::with_capacity(32);
        for b in &digest[..16] {
            out.push_str(&format!("{:02x}", b));
        }
        out
    }

    /// The name the encoder choice is pinned under: the stream before an
    /// encoder and its tone mapping are chosen.
    fn pin_hash(&self) -> String {
        let mut base = self.clone();
        base.encoder = ffargs::Profile::default();
        base.tone_map = String::new();
        base.hash()
    }

    pub fn audio_only(&self) -> bool {
        !self.audio.codec.is_empty()
    }

    /// The video conversion, for its expected cost.
    fn work(&self) -> pace::Work {
        let (_, height) =
            super::spec::output_size(self.src_width, self.src_height.max(1), self.spec.max_height);
        pace::Work {
            backend: self.encoder.backend.clone(),
            codec: self.spec.video_codec.clone(),
            tone_map: self.tone_map.clone(),
            src_codec: self.src_codec.clone(),
            src_width: self.src_width,
            src_height: self.src_height,
            fps: self.fps,
            height,
        }
    }

    /// Segments is the number of segments on the fixed grid.
    pub fn segments(&self) -> i64 {
        if self.segment_ms == 0 || self.duration_ms == 0 {
            return 0;
        }
        ((self.duration_ms - 1) / self.segment_ms + 1) as i64
    }
}

/// gapMax is how far past a run's next segment a request may still be served by
/// that run: 24 s of segments, and never less than 2.
pub fn gap_max(seg_ms: u64) -> i64 {
    let g = 24000 / seg_ms.max(1);
    if g < 2 {
        2
    } else {
        g as i64
    }
}

struct Stream {
    key: StreamKey,
    runs: Mutex<Vec<Arc<Run>>>,
    startup_est: Mutex<Duration>,
    failed_at: Mutex<HashMap<i64, SystemTime>>,
    served: AtomicBool,
    /// Bumped by `signal`; a waiter parks on it (see [`Wake::wait`]).
    changed: Arc<Wake<u64>>,
}
impl Stream {
    fn signal(&self) {
        *self.changed.lock() += 1;
        self.changed.notify_all();
    }
    /// The value a waiter snapshots **before** it checks any state `signal`
    /// covers, and passes to [`wait_changed`]. Taking it after the check loses a
    /// signal that lands in the gap (see `wait_changed`).
    fn generation(&self) -> u64 {
        *self.changed.lock()
    }
}

/// A predicate state plus the condvar a blocking wait parks on. Everything that
/// blocks on a `Context` in this module goes through [`Wake::wait`], so the
/// lost-wakeup and lock-order argument is written once (see the module docs of
/// [`crate::context`]) instead of once per wait.
struct Wake<T> {
    state: Mutex<T>,
    cv: Condvar,
}
impl<T: Send + 'static> Wake<T> {
    fn new(state: T) -> Arc<Wake<T>> {
        Arc::new(Wake {
            state: Mutex::new(state),
            cv: Condvar::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, T> {
        self.state.lock().unwrap()
    }

    /// Wakes every parked waiter. Call after the state has been updated (the
    /// update is serialised by the state mutex, so a waiter either sees it in
    /// its predicate or is parked before the notify).
    fn notify_all(&self) {
        self.cv.notify_all();
    }

    /// Blocks until `ready(state)`, or until `bound` or the context ends.
    /// Returns true when `ready` said so.
    ///
    /// `bound` is the caller's own deadline (typically the segment or exit
    /// grace timeout) and `Context::deadline()` can only tighten it: this port
    /// has no timer thread, so a `with_timeout` context ends its waits by
    /// bounding them rather than by notifying them.
    ///
    /// Two invariants keep this correct, and both are easy to break by copying
    /// this loop instead of calling it:
    ///
    /// - the registration happens **before** the predicate lock is taken: the
    ///   callback locks that same mutex, and `on_done` runs inline for an
    ///   already-done context, so registering under the lock would self-deadlock
    ///   on a non-reentrant `std::sync::Mutex`;
    /// - the callback notifies only the waiter's condvar and takes only the
    ///   waiter's own mutex. `cancel_with` drops every context lock before it
    ///   runs a listener, so the waiter's `ctx.err()` under this mutex cannot
    ///   deadlock against the canceller.
    fn wait(
        self: &Arc<Self>,
        bound: Option<Instant>,
        ctx: &Context,
        ready: impl Fn(&T) -> bool,
    ) -> bool {
        let _wake = {
            let me = self.clone();
            ctx.on_done(move || {
                let _g = me.lock();
                me.notify_all();
            })
        };
        let bound = match (bound, ctx.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let mut state = self.lock();
        loop {
            if ready(&state) {
                return true;
            }
            if ctx.err().is_some() {
                return false;
            }
            let now = Instant::now();
            match bound {
                Some(b) if now >= b => return false,
                Some(b) => {
                    let (g, _) = self.cv.wait_timeout(state, b - now).unwrap();
                    state = g;
                }
                None => state = self.cv.wait(state).unwrap(),
            }
        }
    }
}

struct Done {
    closed: Arc<Wake<bool>>,
}
impl Done {
    fn new() -> Arc<Done> {
        Arc::new(Done {
            closed: Wake::new(false),
        })
    }
    fn close(&self) {
        *self.closed.lock() = true;
        self.closed.notify_all();
    }
    fn wait(&self, deadline: Instant, ctx: &Context) -> bool {
        self.closed.wait(Some(deadline), ctx, |closed| *closed)
    }
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct TestRunState {
    pub id: u64,
    pub token: String,
    pub start: i64,
    pub next: i64,
    pub waiters: i64,
    pub init_waiters: i64,
    pub used: i64,
    pub stopping: bool,
    pub last_used: SystemTime,
}

pub(crate) struct RunFields {
    start: i64,
    next: i64,
    last_k: i64,
    waiters: i64,
    used: i64,
    finished: i64,
    init_waiters: i64,
    have_rate: bool,
    sec_per_seg: Duration,
    first_done: bool,
    paused: bool,
    /// Segments it may get ahead of `last_k` before it pauses: `max_ahead`, or
    /// [`ON_DEMAND_MAX_AHEAD`] once the launch found an on-demand source.
    max_ahead: i64,
    /// The launch found an on-demand source: what it reads is downloaded.
    on_demand: bool,
    stopping: bool,
    stop_reason: String,
    ended: bool,
    end_reason: String,
    err: Option<Error>,
    bad_init: bool,
    init_ok: bool,
    init_bytes: Vec<u8>,
    init_only: bool,
    init_fin: Option<Arc<Done>>,
    last_used: SystemTime,
    /// The end of the last segment, or of the last pause.
    last_mark: SystemTime,
    /// The time the next segment took before that pause.
    spent: Duration,
    /// Its use of the machine, until it stops.
    turn: Option<Turn>,
    /// The next segments whose time is not that of one segment: the first one
    /// holds the start of ffmpeg.
    unmeasured: i64,
    /// Who uses the run (see `seen`).
    viewers: Vec<RunUse>,
}

/// One viewer's use of a run.
struct RunUse {
    viewer: Arc<Viewer>,
    /// The last request that the run answers.
    at: SystemTime,
    /// The viewer started another run of the stream since: a seek.
    moved: bool,
}
impl RunUse {
    fn new(viewer: &Arc<Viewer>, at: SystemTime) -> RunUse {
        RunUse {
            viewer: viewer.clone(),
            at,
            moved: false,
        }
    }
    fn over(&self) -> bool {
        self.moved || self.viewer.stopped()
    }
}

impl RunFields {
    /// Ends the time of a segment, and begins the next one: how long it took
    /// without the pauses, and whether the run had the machine to itself.
    fn lap(&mut self, now: SystemTime) -> (Duration, bool) {
        self.stop_clock(now);
        self.last_mark = now;
        let alone = self.turn.as_mut().is_some_and(Turn::lap);
        (std::mem::take(&mut self.spent), alone)
    }
    fn stop_clock(&mut self, now: SystemTime) {
        if !self.paused {
            self.spent += now.duration_since(self.last_mark).unwrap_or_default();
        }
    }
    /// Records that `viewer` asked for a segment this run covers, or waits for
    /// its init segment.
    fn seen(&mut self, viewer: &Arc<Viewer>, now: SystemTime) {
        self.last_used = now;
        match self
            .viewers
            .iter_mut()
            .find(|u| Arc::ptr_eq(&u.viewer, viewer))
        {
            Some(u) => (u.at, u.moved) = (now, false),
            None => self.viewers.push(RunUse::new(viewer, now)),
        }
    }
    fn used_by(&self, viewer: &Arc<Viewer>) -> bool {
        self.viewers
            .iter()
            .any(|u| Arc::ptr_eq(&u.viewer, viewer) && !u.over())
    }
    /// Records that `viewer` plays another place of the stream now. False when
    /// it did not use this run.
    fn moved_on(&mut self, viewer: &Arc<Viewer>) -> bool {
        let used = self
            .viewers
            .iter_mut()
            .find(|u| Arc::ptr_eq(&u.viewer, viewer));
        used.map(|u| u.moved = true).is_some()
    }
    /// Whether a viewer still uses the run: its last request here is at most
    /// `idle` old.
    fn in_use(&self, now: SystemTime, idle: Duration) -> bool {
        self.viewers
            .iter()
            .any(|u| !u.over() && now.duration_since(u.at).map_or(true, |d| d <= idle))
    }
    /// Ends one wait. The wait was a use of the run, and it can be longer than
    /// a run may be idle.
    fn leave(&mut self, now: SystemTime) {
        self.waiters -= 1;
        self.last_used = now;
    }
    /// [`RunFields::leave`] for a wait on the init segment.
    fn leave_init(&mut self, now: SystemTime) {
        self.init_waiters -= 1;
        self.last_used = now;
    }
    /// An init request started the run, and nobody asked for a segment of it.
    fn only_made_init(&self) -> bool {
        self.init_only && self.waiters == 0 && self.used == 0
    }
    fn waited_on(&self) -> bool {
        self.waiters > 0 || self.init_waiters > 0
    }
    /// Every viewer that used the run stopped watching, or plays another place.
    fn left_by_all(&self) -> bool {
        !self.viewers.is_empty() && self.viewers.iter().all(RunUse::over)
    }
}

/// One viewer of the media server (a playback session), as the requests name
/// it. The runs it used and its requests in flight hold it, so a request that
/// is still waiting when the viewer stops does not count as a new viewer.
#[derive(Default)]
struct Viewer {
    /// The requests name it. All requests without a name are one `Viewer`, and
    /// can be several people at several places.
    named: bool,
    stopped: AtomicBool,
    /// The last segment that a named viewer asked for.
    asked: Mutex<Option<i64>>,
    refusal: Mutex<Option<Refusal>>,
}

/// The verdict that a viewer's stream cannot be converted ([`ERR_REFUSED`]).
struct Refusal {
    err: Error,
    /// The last request that it answered.
    at: SystemTime,
}
impl Viewer {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

struct Run {
    s: Arc<Stream>,
    hash: String,
    segs: i64,
    id: u64,
    proc: Mutex<Option<Arc<dyn proc::Process>>>,
    token: Mutex<String>,
    unregister: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    release: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    done: Arc<Done>,
    source: Arc<SourceHealth>,
    advance: Arc<Advance>,
    intake: Arc<Intake>,
    /// The last segment, when the source was broken as its upload ended. It is
    /// whole if ffmpeg goes on to another segment, and cut if ffmpeg exits.
    held: Mutex<Option<(i64, store::Upload)>>,
    started_at: SystemTime,
    fmp4: bool,
    init_key: initcache::Key,
    up_mu: Mutex<()>,
    fields: Mutex<RunFields>,
}

/// How often a waiting request hears that the conversion goes on. AVPlayer drops
/// a request that is silent for 4 s, and ffmpeg reports every 2 s.
const WAITING_INTERVAL: Duration = Duration::from_secs(2);

/// How long one request waits: until the conversion has made no progress for
/// `timeout`, because ffmpeg hangs or waits for its source. There is no other
/// limit, so a slow server gives the segment late.
struct Patience<'a> {
    began: Instant,
    timeout: Duration,
    /// The latest progress of the runs that the request waited on.
    advanced: Option<Instant>,
    /// Called every [`WAITING_INTERVAL`] while the conversion goes on.
    waiting: &'a dyn Fn(),
    next_call: Instant,
}

impl<'a> Patience<'a> {
    fn new(timeout: Duration, waiting: &'a dyn Fn()) -> Patience<'a> {
        let began = Instant::now();
        Patience {
            began,
            timeout,
            advanced: None,
            waiting,
            next_call: began + WAITING_INTERVAL,
        }
    }
    fn ends_at(&self) -> Instant {
        self.advanced.map_or(self.began, |at| at.max(self.began)) + self.timeout
    }
    /// Waits as [`wait_changed`] does. The error is what ended the request.
    fn wait_changed(&mut self, r: &Run, gen: u64, ctx: &Context) -> Result<()> {
        loop {
            self.advanced = self.advanced.max(r.advance.at());
            let now = Instant::now();
            if now >= self.ends_at() {
                return Err(ERR_TIMEOUT.clone());
            }
            if now >= self.next_call {
                // Nothing is said for a run that never moved: its request can
                // still end in an error of its own.
                if self.advanced.is_some_and(|at| at + self.timeout > now) {
                    (self.waiting)();
                }
                self.next_call = now + WAITING_INTERVAL;
            }
            if wait_changed(&r.s, gen, self.ends_at().min(self.next_call), ctx) {
                return Ok(());
            }
            if let Some(err) = ctx.err() {
                return Err(err);
            }
        }
    }
}

/// When a run last made progress: ffmpeg reported more frames or time, or it
/// took bytes of the source. The bytes count because ffmpeg reports nothing
/// before its first output, and after a seek it first decodes from the keyframe
/// before the place, up to 10 s of film. A run whose ffmpeg hangs takes no more
/// bytes, and one that waits for its source gets none.
#[derive(Default)]
struct Advance(Mutex<Advanced>);

#[derive(Default)]
struct Advanced {
    at: Option<Instant>,
    frames: i64,
    time_us: i64,
}

impl Advance {
    fn at(&self) -> Option<Instant> {
        self.0.lock().unwrap().at
    }
    fn took_source(&self) {
        self.0.lock().unwrap().at = Some(Instant::now());
    }
    /// One line of ffmpeg's `-progress` report, `key=value`.
    fn reported(&self, line: &str) {
        let Some((key, value)) = line.split_once('=') else {
            return;
        };
        // `N/A` before the first output.
        let Ok(value) = value.trim().parse::<i64>() else {
            return;
        };
        let mut advanced = self.0.lock().unwrap();
        let known = match key {
            "frame" => &mut advanced.frames,
            "out_time_us" => &mut advanced.time_us,
            _ => return,
        };
        if value > *known {
            *known = value;
            advanced.at = Some(Instant::now());
        }
    }
}

/// Whether the latest read of a run's source failed. ffmpeg sees a failed read
/// only as an early end of its input: it retries for a few seconds, then writes
/// the segment it has and exits 0. Only the read itself tells that apart from
/// the real end of the file.
#[derive(Default)]
struct SourceHealth(Mutex<SourceReads>);

#[derive(Default)]
struct SourceReads {
    started: u64,
    /// The latest started read that finished, and whether it failed.
    finished: u64,
    broken: bool,
    /// Any read failed, also when a later one went well.
    failed: bool,
}
impl SourceHealth {
    fn failed(&self) -> bool {
        self.0.lock().unwrap().failed
    }
    fn broken(&self) -> bool {
        self.0.lock().unwrap().broken
    }
    fn start(&self) -> u64 {
        let mut reads = self.0.lock().unwrap();
        reads.started += 1;
        reads.started
    }
    /// A read that an abandoned connection finishes late says nothing.
    fn finish(&self, read: u64, broken: bool) {
        let mut reads = self.0.lock().unwrap();
        reads.failed |= broken;
        if read > reads.finished {
            reads.finished = read;
            reads.broken = broken;
        }
    }
}

/// Whether a run takes more of an on-demand source. A paused ffmpeg reads
/// nothing, but the system still takes bytes for it into the connection's
/// buffers, some of them seconds after the pause. The loopback would read on for
/// them, and a read at a place that the download left starts its read-ahead
/// again, for nobody.
#[derive(Default)]
struct Intake {
    state: Mutex<Taking>,
    changed: Condvar,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Taking {
    #[default]
    Open,
    Paused,
    /// The run ends.
    Ended,
}

impl Intake {
    fn pause(&self) {
        self.set(|s| if s == Taking::Open { Taking::Paused } else { s });
    }
    fn resume(&self) {
        self.set(|s| if s == Taking::Paused { Taking::Open } else { s });
    }
    fn end(&self) {
        self.set(|_| Taking::Ended);
    }
    /// Ends a paused run's reads. One that goes on may still read.
    fn end_paused(&self) {
        self.set(|s| {
            if s == Taking::Paused {
                Taking::Ended
            } else {
                s
            }
        });
    }
    fn set(&self, to: impl FnOnce(Taking) -> Taking) {
        let mut state = self.state.lock().unwrap();
        *state = to(*state);
        self.changed.notify_all();
    }
    /// Waits while the run is paused. False when it ended.
    fn wait(&self) -> bool {
        let state = self
            .changed
            .wait_while(self.state.lock().unwrap(), |s| *s == Taking::Paused)
            .unwrap();
        *state == Taking::Open
    }
}

/// The run's source, recording in its [`SourceHealth`] and its [`Advance`] how
/// each read went. Over an on-demand file it reads only what its [`Intake`] lets it.
struct WatchedFile {
    inner: Arc<dyn File>,
    health: Arc<SourceHealth>,
    advance: Arc<Advance>,
    intake: Arc<Intake>,
}
impl WatchedFile {
    fn watch(
        &self,
        off: i64,
        read: impl FnOnce() -> (usize, Option<Error>),
    ) -> (usize, Option<Error>) {
        if self.inner.on_demand() && !self.intake.wait() {
            return (0, Some(Error::new("transcode session: the run ended")));
        }
        let id = self.health.start();
        let (n, err) = read();
        let short = n == 0 || err.is_some();
        self.health
            .finish(id, short && off + (n as i64) < self.inner.size());
        if n > 0 {
            self.advance.took_source();
        }
        (n, err)
    }
}
impl File for WatchedFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.watch(off, || self.inner.read_at(buf, off))
    }
    fn read_at_access(&self, buf: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
        self.watch(off, || self.inner.read_at_access(buf, off, access))
    }
    fn close(&self) -> Result<()> {
        self.inner.close()
    }
    fn size(&self) -> i64 {
        self.inner.size()
    }
    fn mod_time(&self) -> Time {
        self.inner.mod_time()
    }
    fn version(&self) -> String {
        self.inner.version()
    }
    fn on_demand(&self) -> bool {
        self.inner.on_demand()
    }
}

impl Run {
    fn fields(&self) -> std::sync::MutexGuard<'_, RunFields> {
        self.fields.lock().unwrap()
    }
}

struct State {
    streams: HashMap<String, Arc<Stream>>,
    pinned: HashMap<String, PinnedEncoder>,
    health: policy::Health,
    pace: pace::Ledger,
    runs: Vec<Arc<Run>>,
    /// The viewers that did not stop, by the name their requests carry. The
    /// reaper drops one that no run and no request holds.
    viewers: HashMap<String, Arc<Viewer>>,
    closed: bool,
    next_run: u64,
    events: Vec<Event>,
}

struct PinnedEncoder {
    profile: ffargs::Profile,
    reason: String,
    tone_map: String,
    sw_tm: String,
}

/// Manager owns every stream and every ffmpeg run of one process.
pub struct Manager {
    cfg: Config,
    state: Mutex<State>,
    deliver: Mutex<()>,
    inits: Arc<dyn initcache::Store>,
    cache: Arc<store::Cache>,
    starter: Arc<dyn proc::Starter>,
    registrar: Arc<dyn Registrar>,
    machine: Arc<Machine>,
    logger: Logger,
    on_event: Arc<dyn Fn(&Event) + Send + Sync>,
    now: Arc<dyn Fn() -> SystemTime + Send + Sync>,
    /// The idle reaper's stop flag and the condvar that wakes it, so `close`
    /// can stop and join it at once instead of waiting out `reap_interval`.
    reap: Arc<ReapControl>,
    reap_join: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Supervisors alive; `close` waits here.
    wg: Arc<Wake<i64>>,
}

/// The reaper's stop signal. It is separate from `Manager` so the thread parks
/// on the condvar without holding a strong `Arc<Manager>` (a Manager dropped
/// without `close` must still be freed when the thread's weak handle dies).
struct ReapControl {
    stop: Mutex<bool>,
    cv: Condvar,
}

impl Manager {
    /// New starts a Manager and its idle reaper.
    pub fn new(mut cfg: Config) -> Result<Arc<Manager>> {
        if cfg.ffmpeg.is_empty() {
            return Err(Error::new("transcode session: FFmpeg path is empty"));
        }
        let cache = cfg
            .cache
            .clone()
            .ok_or_else(|| Error::new("transcode session: Cache is nil"))?;
        let registrar = cfg
            .loopback
            .clone()
            .ok_or_else(|| Error::new("transcode session: Loopback is nil"))?;
        if cfg.max_concurrent < 0 || cfg.max_ahead < 0 || cfg.threads < 0 {
            return Err(Error::new("transcode session: negative limit"));
        }
        if cfg.idle_timeout.is_zero() {
            cfg.idle_timeout = Duration::from_secs(60);
        }
        if cfg.segment_timeout.is_zero() {
            cfg.segment_timeout = Duration::from_secs(30);
        }
        if cfg.max_ahead == 0 {
            cfg.max_ahead = 15;
        }
        if cfg.preset.is_empty() {
            cfg.preset = "veryfast".into();
        }
        if cfg.reap_interval.is_zero() {
            cfg.reap_interval = Duration::from_secs(5);
        }
        if cfg.exit_grace.is_zero() {
            cfg.exit_grace = Duration::from_secs(2);
        }
        let machine = cfg.machine.clone().unwrap_or_default();
        let starter = cfg.starter.clone().unwrap_or_else(proc::exec_starter);
        let logger = cfg.logger.clone().unwrap_or_default();
        let now = cfg.now.clone().unwrap_or_else(|| Arc::new(SystemTime::now));
        let on_event = cfg.on_event.clone().unwrap_or_else(|| Arc::new(|_| {}));
        let inits = cfg
            .inits
            .clone()
            .unwrap_or_else(|| Arc::new(MemoryInits::default()));
        let m = Arc::new(Manager {
            cfg,
            state: Mutex::new(State {
                streams: HashMap::new(),
                pinned: HashMap::new(),
                health: policy::Health::default(),
                pace: pace::Ledger::default(),
                runs: Vec::new(),
                viewers: HashMap::new(),
                closed: false,
                next_run: 0,
                events: Vec::new(),
            }),
            deliver: Mutex::new(()),
            inits,
            cache,
            starter,
            registrar,
            machine,
            logger,
            on_event,
            now,
            reap: Arc::new(ReapControl {
                stop: Mutex::new(false),
                cv: Condvar::new(),
            }),
            reap_join: Mutex::new(None),
            wg: Wake::new(0),
        });
        let weak = Arc::downgrade(&m);
        let interval = m.cfg.reap_interval;
        let reap = m.reap.clone();
        let join = std::thread::spawn(move || reap_loop(weak, reap, interval));
        *m.reap_join.lock().unwrap() = Some(join);
        Ok(m)
    }

    /// Segment returns segment k (0-based) of the stream, held: the caller
    /// serves it and then closes it. `viewer` names who asks, for
    /// [`Manager::release`]; empty when unknown. `waiting` is called every
    /// [`WAITING_INTERVAL`] while the conversion makes progress.
    pub fn segment(
        self: &Arc<Self>,
        ctx: &Context,
        viewer: &str,
        key: StreamKey,
        open: Opener,
        k: i64,
        waiting: &dyn Fn(),
    ) -> Result<store::Segment> {
        if k < 0 || k >= key.segments() {
            return Err(ERR_PAST_END.clone());
        }
        let viewer = self.viewer(viewer);
        if viewer.named {
            *viewer.asked.lock().unwrap() = Some(k);
        }
        let mut patience = Patience::new(self.cfg.segment_timeout, waiting);
        self.convert(ctx, &viewer, key.clone(), &open, k, &mut patience)
            .map_err(|err| self.judge(ctx, &viewer, key, &open, k, &mut patience, err))
    }

    /// Whether the conversion that failed with `err` at segment `k` can never
    /// work. One failure can be bad luck, or one bad place in the file. So a
    /// second run at another place decides: only when that one makes nothing
    /// either is the answer [`ERR_REFUSED`], and it is kept for the viewer.
    #[allow(clippy::too_many_arguments)]
    fn judge(
        self: &Arc<Self>,
        ctx: &Context,
        viewer: &Arc<Viewer>,
        key: StreamKey,
        open: &Opener,
        k: i64,
        patience: &mut Patience<'_>,
        err: Error,
    ) -> Error {
        if !err.is(&ERR_NOTHING_MADE) {
            return err;
        }
        let elsewhere = if k == 0 { key.segments() / 2 } else { 0 };
        if elsewhere == k {
            // A film of one segment has no other place.
            self.forget_failure(&key, k);
        }
        let id = key.id.clone();
        let second = self.convert(ctx, viewer, key, open, elsewhere, patience);
        if !second.is_err_and(|second| second.is(&ERR_NOTHING_MADE)) {
            return err;
        }
        let refused = Error::wrap_all(
            format!("{}: {}", ERR_REFUSED.message(), err.message()),
            &[ERR_REFUSED.clone(), err],
        );
        self.logger.warn(
            "transcode: the film cannot be converted",
            &format!(
                "{} {}",
                super::log::attr_bytes("id", id.as_bytes()),
                super::log::attr("err", refused.message())
            ),
        );
        if viewer.named {
            *viewer.refusal.lock().unwrap() = Some(Refusal {
                err: refused.clone(),
                at: self.now(),
            });
        }
        refused
    }

    /// The verdict of an earlier request of `viewer`, if its stream cannot be
    /// converted.
    pub fn refusal(&self, viewer: &str) -> Option<Error> {
        let viewer = self.state.lock().unwrap().viewers.get(viewer)?.clone();
        let mut refusal = viewer.refusal.lock().unwrap();
        let refusal = refusal.as_mut()?;
        refusal.at = self.now();
        Some(refusal.err.clone())
    }

    /// Lets the next request for segment `k` start ffmpeg at once.
    fn forget_failure(&self, key: &StreamKey, k: i64) {
        let Ok(key) = self.pin(key.clone()) else {
            return;
        };
        let state = self.state.lock().unwrap();
        if let Some(s) = state.streams.get(&key.hash()) {
            s.failed_at.lock().unwrap().remove(&k);
        }
    }

    /// [`Manager::segment`] without the verdict about the whole film.
    fn convert(
        self: &Arc<Self>,
        ctx: &Context,
        viewer: &Arc<Viewer>,
        key: StreamKey,
        open: &Opener,
        k: i64,
        patience: &mut Patience<'_>,
    ) -> Result<store::Segment> {
        let mut key = self.pin(key)?;
        let mut hash = key.hash();
        let mut replans = 0;
        loop {
            let plan = {
                let mut state = self.state.lock().unwrap();
                match self.plan_locked(&mut state, viewer, &key, &hash, k) {
                    Plan::Segment(seg) => PlanDone::Segment(seg),
                    Plan::Error(err) => PlanDone::Error(err),
                    Plan::Busy(done) => PlanDone::Busy(done),
                    Plan::Start(r) => PlanDone::Start(r),
                    Plan::Run(r) => PlanDone::Run(r),
                }
            };
            let plan = match plan {
                PlanDone::Start(r) => match self.launch(ctx, &key, &r, open) {
                    Ok(()) => PlanDone::Run(r),
                    Err(err) => PlanDone::Error(err),
                },
                plan => plan,
            };
            self.flush();
            let r = match plan {
                PlanDone::Segment(seg) => return Ok(seg),
                PlanDone::Error(err) => return Err(err),
                PlanDone::Busy(done) => {
                    if !done.wait(patience.ends_at(), ctx) {
                        if ctx.err().is_some() {
                            return Err(ctx.err().unwrap());
                        }
                        return Err(ERR_TIMEOUT.clone());
                    }
                    continue;
                }
                PlanDone::Run(r) => r,
                PlanDone::Start(_) => unreachable!("launched above"),
            };
            match self.await_segment(ctx, patience, &hash, k, &r) {
                Await::Segment(seg) => return Ok(seg),
                Await::StartFailed(err) => return Err(err),
                Await::Error(err) => {
                    if err.is(&ERR_ENCODER) {
                        if let Some(sw) = self.downgrade(&key, &hash) {
                            key = sw;
                            hash = key.hash();
                            continue;
                        }
                    }
                    return Err(err);
                }
                Await::Replan => {
                    if replans == MAX_REPLANS {
                        return Err(ERR_TIMEOUT.clone());
                    }
                    replans += 1;
                }
            }
        }
    }

    fn viewer(&self, name: &str) -> Arc<Viewer> {
        let mut state = self.state.lock().unwrap();
        let viewer = state.viewers.entry(name.into()).or_insert_with(|| {
            Arc::new(Viewer {
                named: !name.is_empty(),
                ..Viewer::default()
            })
        });
        viewer.clone()
    }

    fn plan_locked(
        self: &Arc<Self>,
        state: &mut State,
        viewer: &Arc<Viewer>,
        key: &StreamKey,
        hash: &str,
        k: i64,
    ) -> Plan {
        if state.closed {
            return Plan::Error(ERR_CLOSED.clone());
        }
        let s = stream_locked(state, key, hash);
        let now = self.now();
        let gap = gap_max(key.segment_ms);

        // Take the snapshot before the loop: resume_locked may stop the run,
        // which re-locks the stream's run list.
        let runs: Vec<_> = s.runs.lock().unwrap().clone();
        for r in runs {
            let mut f = r.fields();
            if f.start <= k && k <= f.next + gap {
                f.seen(viewer, now);
                if k > f.last_k {
                    f.last_k = k;
                }
                f.used += 1;
                if f.paused && f.next - k <= f.max_ahead / 2 {
                    drop(f);
                    self.resume_locked(state, &r);
                }
            }
        }

        if let Some(seg) = self.cache.open(hash, k) {
            return Plan::Segment(seg);
        }

        if let Some(r) = self.reaching_locked(&s, k, gap) {
            r.fields().waiters += 1;
            return Plan::Run(r);
        }

        {
            let sf = s.failed_at.lock().unwrap().get(&k).copied();
            if let Some(at) = sf {
                if now.duration_since(at).is_ok_and(|d| d < FAILURE_MEMO) {
                    return Plan::Error(ERR_ENCODER.clone());
                }
            }
        }

        self.start_locked(state, viewer, key, hash, &s, k, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_locked(
        self: &Arc<Self>,
        state: &mut State,
        viewer: &Arc<Viewer>,
        key: &StreamKey,
        hash: &str,
        s: &Arc<Stream>,
        k: i64,
        init_only: bool,
    ) -> Plan {
        // Drop the run-list guard before stopping: stop_locked re-locks it.
        let runs: Vec<_> = s.runs.lock().unwrap().clone();
        for r in runs {
            let f = r.fields();
            if f.waiters > 0 || f.init_waiters > 0 {
                continue;
            }
            if f.used == 0 {
                drop(f);
                self.stop_locked(state, &r, REASON_SEEK);
            } else if !init_only && f.on_demand && !f.stopping && !key.encoder.hardware() {
                // The player went elsewhere: the rest of the lead would be
                // downloaded for nobody. Another viewer's next request at
                // this run resumes it. (A hardware run would be stopped.)
                drop(f);
                self.pause_locked(state, &r);
            }
        }
        if let Some(d) = state.runs.iter().find(|r| r.fields().stopping) {
            return Plan::Busy(d.done.clone());
        }
        if viewer.named {
            self.move_locked(state, viewer, s);
        }

        if self.cfg.max_concurrent > 0 && state.runs.len() as i64 >= self.cfg.max_concurrent {
            if let Some(d) = state.runs.iter().find(|r| r.fields().stopping) {
                return Plan::Busy(d.done.clone());
            }
            let now = self.now();
            if let Some(v) = self.victim_locked(state, |r| {
                let f = r.fields();
                // A run of this stream makes the same init.
                let init_wanted = f.init_waiters > 0 && !Arc::ptr_eq(&r.s, s);
                f.waiters == 0 && f.used == 0 && !init_wanted
            }) {
                self.stop_locked(state, &v, REASON_SEEK);
                return Plan::Busy(v.done.clone());
            }
            let idle = now - self.cfg.idle_timeout / 2;
            if let Some(v) = self.victim_locked(state, |r| {
                let f = r.fields();
                f.waiters == 0 && f.init_waiters == 0 && f.last_used < idle
            }) {
                self.stop_locked(state, &v, REASON_EVICTED);
                return Plan::Busy(v.done.clone());
            }
            let mut e = Event {
                kind: "reject".into(),
                id: key.id.clone(),
                stream: hash.into(),
                spec: key.spec.clone(),
                start_segment: k + 1,
                reason: REASON_BUSY.into(),
                running: state.runs.len() as i64,
                ..Default::default()
            };
            e.run_id = 0;
            self.emit_locked(state, e);
            return Plan::Error(ERR_BUSY.clone());
        }

        // Reserve the run and return: opening the source and starting ffmpeg
        // are slow (a network mount, a process spawn) and run caller code, so
        // they happen in `launch`, without the lock. The reserved run is in
        // both run lists, so a request for the same segment joins it (single
        // flight) and `max_concurrent` counts it.
        let now = self.now();
        state.next_run += 1;
        let id = state.next_run;
        let r = Arc::new(Run {
            s: s.clone(),
            hash: hash.into(),
            segs: key.segments(),
            id,
            proc: Mutex::new(None),
            token: Mutex::new(String::new()),
            unregister: Mutex::new(None),
            release: Mutex::new(None),
            done: Done::new(),
            source: Arc::new(SourceHealth::default()),
            advance: Arc::new(Advance::default()),
            intake: Arc::new(Intake::default()),
            held: Mutex::new(None),
            started_at: now,
            fmp4: key.fmp4,
            init_key: self.init_key(key, hash),
            up_mu: Mutex::new(()),
            fields: Mutex::new(RunFields {
                start: k,
                next: k,
                last_k: k,
                waiters: if init_only { 0 } else { 1 },
                used: 0,
                finished: 0,
                init_waiters: if init_only { 1 } else { 0 },
                have_rate: false,
                sec_per_seg: Duration::ZERO,
                first_done: false,
                paused: false,
                max_ahead: self.cfg.max_ahead,
                on_demand: false,
                stopping: false,
                stop_reason: String::new(),
                ended: false,
                end_reason: String::new(),
                err: None,
                bad_init: false,
                init_ok: false,
                init_bytes: Vec::new(),
                init_only,
                init_fin: None,
                last_used: now,
                last_mark: now,
                spent: Duration::ZERO,
                turn: Some(self.machine.run()),
                unmeasured: 1,
                viewers: vec![RunUse::new(viewer, now)],
            }),
        });
        state.runs.push(r.clone());
        s.runs.lock().unwrap().push(r.clone());
        // `close` waits for a launch as for a supervisor; a launched run hands
        // this count to its supervisor.
        self.wg_add(1);
        Plan::Start(r)
    }

    /// `viewer` is about to start a run at another place of the stream `s`: it
    /// leaves the runs it used there, and each one that nobody else uses stops.
    /// A run kept for the viewer's way back would hold a whole ffmpeg, more
    /// than 1 GB for a 4K film, after each seek. What it wrote stays in the cache.
    /// A run that a request still waits on ends with that wait (see `leave`), but
    /// a wait of `viewer` for the init segment goes on with the new run: every
    /// run makes the same init, and on a slow server two runs of one viewer take
    /// twice as long. AVPlayer asks for the init and a segment at once.
    ///
    /// The new run does not wait for the old one to exit, so that a seek is not
    /// slower: ffmpeg needs some 250 ms to exit.
    fn move_locked(&self, state: &mut State, viewer: &Arc<Viewer>, s: &Arc<Stream>) {
        let now = self.now();
        let runs: Vec<_> = s.runs.lock().unwrap().clone();
        for r in runs {
            let mut f = r.fields();
            if !f.moved_on(viewer)
                || f.stopping
                || f.waiters > 0
                || (f.init_waiters > 0 && !f.left_by_all())
                || f.in_use(now, self.cfg.idle_timeout)
            {
                continue;
            }
            drop(f);
            self.stop_locked(state, &r, REASON_SEEK);
        }
    }

    /// Opens the source and starts ffmpeg for a run that `start_locked`
    /// reserved, then publishes the process and the start event under the
    /// lock. On an error or a panic the reservation is undone: waiters that
    /// joined the run get the error, and nothing stays registered or open.
    fn launch(
        self: &Arc<Self>,
        ctx: &Context,
        key: &StreamKey,
        r: &Arc<Run>,
        open: &Opener,
    ) -> Result<()> {
        let mut guard = Launching {
            m: self,
            r,
            settled: false,
        };
        #[cfg(test)]
        launch_hooks::hit(key);
        let res = self.launch_unlocked(ctx, key, r, open);
        guard.settled = true;
        if let Err(err) = &res {
            self.abandon(r, err.clone());
        }
        res
    }

    fn launch_unlocked(
        self: &Arc<Self>,
        ctx: &Context,
        key: &StreamKey,
        r: &Arc<Run>,
        open: &Opener,
    ) -> Result<()> {
        let (f, mod_time, release) = open(ctx).map_err(|err| {
            ctx.err().unwrap_or_else(|| {
                Error::wrap_all(
                    format!("{}: open source: {}", ERR_ENCODER.message(), err.message()),
                    &[ERR_ENCODER.clone(), err],
                )
            })
        })?;
        *r.release.lock().unwrap() = Some(release);
        if f.on_demand() {
            let mut fields = r.fields();
            fields.on_demand = true;
            fields.max_ahead = fields.max_ahead.min(ON_DEMAND_MAX_AHEAD);
        }
        let f: Arc<dyn File> = Arc::new(WatchedFile {
            inner: f,
            health: r.source.clone(),
            advance: r.advance.clone(),
            intake: r.intake.clone(),
        });
        let upload = self.upload_func(r);
        let (lr, unregister) = self.registrar.register(f, mod_time, Some(upload));
        *r.unregister.lock().unwrap() = Some(unregister);
        *r.token.lock().unwrap() = last_element(&lr.input_url);
        let k = r.fields().start;
        let mut argv = self.argv_for(key, k, &lr.input_url, &lr.output_base);
        // Not in `argv_for`, whose arguments name the init segment: the report
        // changes nothing in the output.
        let report = format!("{}/{}", lr.output_base, loopback::PROGRESS);
        argv.splice(
            1..1,
            ["-stats_period", "2", "-progress", &report].map(String::from),
        );
        let p = self
            .starter
            .start(&Context::background(), &argv, "")
            .map_err(|err| {
                r.s.failed_at.lock().unwrap().insert(k, self.now());
                Error::wrap_all(
                    format!("{}: start ffmpeg: {}", ERR_ENCODER.message(), err.message()),
                    &[ERR_ENCODER.clone(), err],
                )
            })?;
        self.logger.debug(
            "transcode: ffmpeg started",
            &format!(
                "{} {} {} {}",
                super::log::attr_bytes("id", key.id.as_bytes()),
                super::log::attr_int("run", r.id as i64),
                super::log::attr_int("start_segment", k + 1),
                super::log::attr_int("pid", p.pid() as i64)
            ),
        );
        let mut state = self.state.lock().unwrap();
        *r.proc.lock().unwrap() = Some(p.clone());
        // A stop while the run was launching (close, a seek, an upload that
        // found it ahead) saw no process to end; end it now. `stop_locked`
        // runs under this lock too, so it either saw the process or left the
        // flag for this check.
        if r.fields().stopping {
            std::thread::spawn(move || {
                let _ = p.stop(STOP_GRACE);
            });
        }
        {
            let manager = self.clone();
            let r2 = r.clone();
            std::thread::spawn(move || manager.supervise(r2));
        }
        let ev = Event {
            kind: "start".into(),
            id: key.id.clone(),
            stream: r.hash.clone(),
            encoder: key.encoder.backend.clone(),
            encoder_why: self.why_locked(&state, key),
            run_id: r.id,
            spec: key.spec.clone(),
            start_segment: k + 1,
            running: state.runs.len() as i64,
            ..Default::default()
        };
        self.emit_locked(&mut state, ev);
        Ok(())
    }

    /// Undoes a reservation whose launch failed or panicked: releases what the
    /// launch took, ends the run with `START_FAILED` so its waiters return
    /// `err`, and drops the launch's count in `wg`.
    fn abandon(&self, r: &Arc<Run>, err: Error) {
        r.intake.end();
        if let Some(unregister) = r.unregister.lock().unwrap().take() {
            unregister();
        }
        if let Some(release) = r.release.lock().unwrap().take() {
            release();
        }
        let mut state = self.state.lock().unwrap();
        {
            let mut f = r.fields();
            f.ended = true;
            f.end_reason = START_FAILED.into();
            f.err = Some(err);
        }
        forget_locked(&mut state, r);
        r.s.signal();
        r.done.close();
        drop(state);
        self.wg_done();
    }

    fn job_for(
        &self,
        key: &StreamKey,
        start: i64,
        input_url: &str,
        output_base: &str,
    ) -> ffargs::Job {
        ffargs::Job {
            ffmpeg: self.cfg.ffmpeg.clone(),
            input_url: input_url.into(),
            start_segment: start,
            source_start_ms: key.source_start_ms,
            served_start_ms: key.served_start_ms,
            source_cut: key.source_cut,
            ts_seek: key.ts_seek.clone(),
            segment_ms: key.segment_ms,
            video_pos: key.video_pos,
            audio_pos: key.audio_pos,
            burn_pos: key.burn_pos,
            src_width: key.src_width,
            src_height: key.src_height,
            spec: key.spec.clone(),
            preset: self.cfg.preset.clone(),
            threads: self.cfg.threads,
            output_base: output_base.into(),
            fmp4: key.fmp4,
            encoder: key.encoder.clone(),
            tone_map: key.tone_map.clone(),
        }
    }

    fn why_locked(&self, state: &State, key: &StreamKey) -> String {
        state
            .pinned
            .get(&key.pin_hash())
            .map(|p| p.reason.clone())
            .unwrap_or_default()
    }

    /// The policy input with the state of the encoders now, for no stream yet.
    fn policy_input(&self) -> policy::Input {
        let (degraded, hw_in_use) = {
            let state = self.state.lock().unwrap();
            let hardware = |e: &&PinnedEncoder| e.profile.hardware();
            (
                state.health.degraded(self.now()),
                state.pinned.values().filter(hardware).count() as i64,
            )
        };
        let base = self.cfg.policy_base.as_ref();
        policy::Input {
            degraded,
            hw_in_use,
            ..base.map_or_else(policy::Input::default, |f| f())
        }
    }

    /// Whether a new stream of this output codec and source size would get an
    /// encoder now.
    pub fn encodes(&self, codec: &str, width: i64, height: i64) -> bool {
        let Some(policy) = &self.cfg.policy else {
            return codec == ffargs::CODEC_H264;
        };
        let mut input = self.policy_input();
        input.codec = codec.into();
        input.source.width = width;
        input.source.height = height;
        policy(&input).reason != policy::REASON_CODEC_UNAVAILABLE
    }

    fn pin(&self, mut key: StreamKey) -> Result<StreamKey> {
        if key.audio_only() || key.encoder.hardware() {
            return Ok(key);
        }
        let policy = match &self.cfg.policy {
            Some(p) => p.clone(),
            None => {
                if !key.spec.video_codec.is_empty() && key.spec.video_codec != "h264" {
                    return Err(ERR_CODEC_UNAVAILABLE.clone());
                }
                if key.hdr {
                    return Err(ERR_HDR_UNAVAILABLE.clone());
                }
                return Ok(key);
            }
        };
        let base = key.hash();
        if let Some(p) = self.state.lock().unwrap().pinned.get(&base) {
            key.encoder = p.profile.clone();
            key.tone_map = p.tone_map.clone();
            return Ok(key);
        }
        self.wait_tested(key.hdr)?;
        let inp = self.stream_input(&key);
        let d = policy(&inp);
        if d.reason == policy::REASON_CODEC_UNAVAILABLE {
            return Err(ERR_CODEC_UNAVAILABLE.clone());
        }
        if key.hdr && d.tone_map.is_empty() {
            return Err(ERR_HDR_UNAVAILABLE.clone());
        }
        // Two first requests for one stream can both decide; the first pin
        // wins and both use it, so a stream keeps one encoder.
        let mut state = self.state.lock().unwrap();
        let p = state.pinned.entry(base).or_insert_with(|| PinnedEncoder {
            profile: d.profile,
            reason: d.reason,
            tone_map: d.tone_map,
            sw_tm: inp.software_chain().into(),
        });
        key.encoder = p.profile.clone();
        key.tone_map = p.tone_map.clone();
        Ok(key)
    }

    /// Waits until the policy knows what this ffmpeg can do. A decision made
    /// before that would pin software, or refuse HDR, for a host that can do
    /// better.
    pub fn wait_tested(&self, tone_mapped: bool) -> Result<()> {
        let wait = self.cfg.wait_tested.as_ref();
        match wait.and_then(|wait| wait(tone_mapped, self.cfg.segment_timeout)) {
            Some(part) => Err(not_tested(part)),
            None => Ok(()),
        }
    }

    /// What the policy is asked for a new stream.
    fn stream_input(&self, key: &StreamKey) -> policy::Input {
        // The policy and its base are caller code (the host's hardware report
        // and choice): they run without the lock, so a slow or panicking
        // policy cannot stall or poison every other stream (V-R2).
        let mut inp = self.policy_input();
        inp.intent = key.intent.clone();
        inp.software_frames = key.burn_pos >= 0 || key.edited;
        inp.codec = key.spec.video_codec.clone();
        inp.source.hdr = key.hdr;
        inp.source.dovi = key.dovi;
        inp.segment_ms = key.segment_ms;
        inp.source.width = key.src_width;
        inp.source.height = key.src_height;
        inp
    }

    /// How many times faster than real time a new conversion of `key` is
    /// expected to run now, next to the software conversions of other files.
    /// Runs of the same file are left out: a viewer who changes the quality
    /// leaves one.
    pub fn expected_speed(&self, key: &StreamKey) -> Speed {
        let Some(policy) = self.cfg.policy.as_ref() else {
            return Speed::Unknown;
        };
        let inp = self.stream_input(key);
        let choice = policy(&inp);
        if choice.reason == policy::REASON_CODEC_UNAVAILABLE {
            return Speed::Unknown;
        }
        let mut key = key.clone();
        key.encoder = choice.profile;
        key.tone_map = choice.tone_map;
        let now = self.now();
        let state = self.state.lock().unwrap();
        let cost = |key: &StreamKey| state.pace.cost(&key.work(), &inp.software_costs, now);
        let Some(own) = cost(&key) else {
            // The measurement is of software conversions only.
            return if key.encoder.hardware() {
                Speed::Unknown
            } else if inp.measuring_costs {
                Speed::Measuring
            } else {
                Speed::NotMeasured
            };
        };
        if key.encoder.hardware() {
            return Speed::Times(1.0 / own.seconds);
        }
        let mut at_most = own.at_least;
        let taken: f64 = state
            .runs
            .iter()
            .filter(|r| {
                let other = &r.s.key;
                other.id != key.id
                    && !other.audio_only()
                    && !other.encoder.hardware()
                    && !r.fields().stopping
            })
            // One that keeps ahead pauses, so it takes its cost and no more.
            .filter_map(|r| cost(&r.s.key))
            .map(|other| {
                at_most |= other.at_least && other.seconds < 1.0;
                other.seconds.min(1.0)
            })
            .sum();
        let speed = (1.0 - taken).max(0.0) / own.seconds;
        if at_most {
            Speed::AtMost(speed)
        } else {
            Speed::Times(speed)
        }
    }

    fn downgrade(&self, key: &StreamKey, hash: &str) -> Option<StreamKey> {
        if !key.encoder.hardware() || key.spec.video_codec != "h264" {
            return None;
        }
        let pin = key.pin_hash();
        let mut state = self.state.lock().unwrap();
        if state
            .streams
            .get(hash)
            .is_some_and(|s| s.served.load(Ordering::SeqCst))
        {
            return None;
        }
        let sw = state
            .pinned
            .get(&pin)
            .map(|p| p.sw_tm.clone())
            .unwrap_or_default();
        if key.hdr && sw.is_empty() {
            return None;
        }
        let mut base = key.clone();
        base.encoder = ffargs::Profile::default();
        base.tone_map = sw.clone();
        state.pinned.insert(
            pin,
            PinnedEncoder {
                profile: ffargs::Profile::default(),
                reason: policy::REASON_HARDWARE_FAILED.into(),
                tone_map: sw.clone(),
                sw_tm: sw,
            },
        );
        Some(base)
    }

    fn argv_for(
        &self,
        key: &StreamKey,
        start: i64,
        input_url: &str,
        output_base: &str,
    ) -> Vec<String> {
        if key.audio_only() {
            return ffargs::build_audio(&ffargs::AudioJob {
                ffmpeg: self.cfg.ffmpeg.clone(),
                input_url: input_url.into(),
                start_segment: start,
                source_start_ms: key.source_start_ms,
                served_start_ms: key.served_start_ms,
                source_cut: key.source_cut,
                ts_seek: key.ts_seek.clone(),
                segment_ms: key.segment_ms,
                audio_pos: key.audio_pos,
                spec: key.audio.clone(),
                threads: self.cfg.threads,
                output_base: output_base.into(),
            });
        }
        ffargs::build(&self.job_for(key, start, input_url, output_base))
    }

    fn init_key(&self, key: &StreamKey, hash: &str) -> initcache::Key {
        initcache::Key {
            stream: hash.into(),
            ffmpeg: self.cfg.ffmpeg_version.clone(),
            args: self.fingerprint_for(key),
        }
    }

    fn fingerprint_for(&self, key: &StreamKey) -> String {
        if key.audio_only() {
            return ffargs::fingerprint_audio(&ffargs::AudioJob {
                ffmpeg: self.cfg.ffmpeg.clone(),
                source_start_ms: key.source_start_ms,
                served_start_ms: key.served_start_ms,
                source_cut: key.source_cut,
                ts_seek: key.ts_seek.clone(),
                segment_ms: key.segment_ms,
                audio_pos: key.audio_pos,
                spec: key.audio.clone(),
                threads: self.cfg.threads,
                ..Default::default()
            });
        }
        ffargs::fingerprint(&self.job_for(key, 0, "in", "out"))
    }

    #[cfg(test)]
    pub(crate) fn test_run_states(&self) -> Vec<TestRunState> {
        let state = self.state.lock().unwrap();
        state
            .runs
            .iter()
            .map(|r| {
                let f = r.fields();
                TestRunState {
                    id: r.id,
                    token: r.token.lock().unwrap().clone(),
                    start: f.start,
                    next: f.next,
                    waiters: f.waiters,
                    init_waiters: f.init_waiters,
                    used: f.used,
                    stopping: f.stopping,
                    last_used: f.last_used,
                }
            })
            .collect()
    }

    /// The viewers the manager knows.
    #[cfg(test)]
    pub(crate) fn test_viewers(&self) -> usize {
        self.state.lock().unwrap().viewers.len()
    }

    /// Supervisors alive (`close` waits for it to reach 0).
    #[cfg(test)]
    pub(crate) fn test_supervisors(&self) -> i64 {
        *self.wg.lock()
    }

    /// Publishes a run end and signals its stream, as the supervisor does, but
    /// without ending the process: the wait tests need the state change and its
    /// signal to land in a precisely known window (see `WaitPoint`).
    #[cfg(test)]
    pub(crate) fn test_end_run(&self, token: &str, reason: &str, next: i64) {
        let state = self.state.lock().unwrap();
        let r = state
            .runs
            .iter()
            .find(|r| r.token.lock().unwrap().as_str() == token)
            .cloned()
            .unwrap_or_else(|| panic!("test_end_run: no run with token {token}"));
        {
            let mut f = r.fields();
            f.ended = true;
            f.end_reason = reason.into();
            f.next = next;
        }
        // Under the state lock, like `supervise`.
        r.s.signal();
    }

    /// Runs the supervisor's post-exit wait on the calling thread, so a test can
    /// arm the hook for that window. True when the wait settled rather than
    /// running out `exit_grace`.
    #[cfg(test)]
    pub(crate) fn test_await_final_upload(&self, token: &str) -> bool {
        let r = {
            let state = self.state.lock().unwrap();
            state
                .runs
                .iter()
                .find(|r| r.token.lock().unwrap().as_str() == token)
                .cloned()
                .unwrap_or_else(|| panic!("test_await_final_upload: no run with token {token}"))
        };
        self.await_final_upload(&r)
    }

    /// True once `Close` has signalled the idle reaper.
    #[cfg(test)]
    pub(crate) fn test_reaper_stopped(&self) -> bool {
        *self.reap.stop.lock().unwrap()
    }

    /// True once `Close` has joined the idle reaper thread.
    #[cfg(test)]
    pub(crate) fn test_reaper_joined(&self) -> bool {
        self.reap_join.lock().unwrap().is_none()
    }

    #[cfg(test)]
    pub(crate) fn test_init_fin_active(&self, token: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .runs
            .iter()
            .any(|r| r.token.lock().unwrap().as_str() == token && r.fields().init_fin.is_some())
    }

    #[cfg(test)]
    pub(crate) fn test_failed_count(&self, hash: &str) -> usize {
        let state = self.state.lock().unwrap();
        state
            .streams
            .get(hash)
            .map_or(0, |s| s.failed_at.lock().unwrap().len())
    }

    #[cfg(test)]
    pub(crate) fn test_pin(&self, key: StreamKey) -> Result<StreamKey> {
        self.pin(key)
    }

    /// Whether an HDR source can be converted; `dovi` asks for one that needs
    /// its Dolby Vision RPU applied.
    pub fn hdr_ok(&self, dovi: bool) -> bool {
        match (&self.cfg.policy, &self.cfg.policy_base) {
            (Some(_), Some(base)) if dovi => !base().dovi_tone_map.is_empty(),
            (Some(_), Some(base)) => !base().tone_map.is_empty(),
            _ => false,
        }
    }

    pub fn touch(&self, key: StreamKey) {
        let state = self.state.lock().unwrap();
        let mut key = key;
        if let Some(p) = state.pinned.get(&key.hash()) {
            if !key.audio_only() {
                key.encoder = p.profile.clone();
                key.tone_map = p.tone_map.clone();
            }
        }
        let s = match state.streams.get(&key.hash()) {
            Some(s) => s.clone(),
            None => return,
        };
        let now = self.now();
        for r in s.runs.lock().unwrap().iter() {
            r.fields().last_used = now;
        }
    }

    /// The viewer `viewer` stopped watching: stops, with reason
    /// [`REASON_RELEASED`], the runs it used that nobody else uses. Another
    /// viewer uses a run while its last request for a segment the run covers is
    /// at most the idle timeout old. What another viewer of the same file does
    /// (another variant, another position) does not matter: that is another
    /// run.
    ///
    /// A run that a request waits on is never stopped here, so a release cannot
    /// cut off a segment someone is waiting for: it ends with that wait if no
    /// other viewer uses it by then (see `leave`). The segments already
    /// written stay in the cache. Returns how many runs it stopped.
    pub fn release(&self, viewer: &str) -> usize {
        let mut state = self.state.lock().unwrap();
        let Some(viewer) = state.viewers.remove(viewer) else {
            return 0;
        };
        viewer.stopped.store(true, Ordering::SeqCst);
        let now = self.now();
        let runs: Vec<_> = state.runs.clone();
        let mut stopped = 0;
        for r in runs {
            let f = r.fields();
            let used = f.viewers.iter().any(|u| Arc::ptr_eq(&u.viewer, &viewer));
            if !used || f.in_use(now, self.cfg.idle_timeout) || f.stopping || f.waited_on() {
                continue;
            }
            drop(f);
            self.stop_locked(&mut state, &r, REASON_RELEASED);
            stopped += 1;
        }
        stopped
    }

    pub fn running(&self) -> i64 {
        self.state.lock().unwrap().runs.len() as i64
    }

    /// Close stops every run with reason "closed", waits for the reaper and for
    /// their supervisors (up to `ctx`), and delivers the remaining events. The
    /// caller closes the cache after. A second call returns Ok.
    pub fn close(self: &Arc<Self>, ctx: &Context) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.closed = true;
            let runs: Vec<_> = state.runs.clone();
            for r in runs {
                self.stop_locked(&mut state, &r, REASON_CLOSED);
            }
        }
        // The reaper parks on this condvar instead of sleeping out one
        // interval, so the join is its own exit, not a tick of latency.
        {
            let mut stop = self.reap.stop.lock().unwrap();
            *stop = true;
            self.reap.cv.notify_all();
        }
        // Take the handle out of the mutex before joining: `if let` on a
        // temporary guard would hold `reap_join` for the whole `join`, and a
        // second `close` (or `test_reaper_joined`) would then wait on an exit it
        // cannot help with.
        let join = self.reap_join.lock().unwrap().take();
        if let Some(join) = join {
            let _ = join.join();
        }
        // A cancelled or expired context ends the wait at once.
        let drained = self.wg.wait(ctx.deadline(), ctx, |n| *n == 0);
        self.flush();
        if !drained {
            return Err(ctx.err().unwrap_or_else(|| CONTEXT_CANCELED.clone()));
        }
        Ok(())
    }

    fn await_segment(
        &self,
        ctx: &Context,
        patience: &mut Patience<'_>,
        hash: &str,
        k: i64,
        r: &Arc<Run>,
    ) -> Await {
        loop {
            // The signal snapshot is taken **before** any state this wait
            // depends on is read (see `wait_changed`): a signal that lands
            // while the predicate is being checked must still differ from the
            // snapshot, or the waiter would park until the deadline.
            let gen = r.s.generation();
            if let Some(seg) = self.cache.open(hash, k) {
                r.fields().used += 1;
                self.leave(r);
                return Await::Segment(seg);
            }
            let (ended, reason, err) = {
                let f = r.fields();
                (f.ended, f.end_reason.clone(), f.err.clone())
            };
            if ended {
                let mut f = r.fields();
                f.waiters -= 1;
                drop(f);
                let mut out = None;
                match reason.as_str() {
                    START_FAILED => {
                        // The launch already memoised what it had to.
                        self.flush();
                        return Await::StartFailed(err.unwrap_or_else(|| ERR_ENCODER.clone()));
                    }
                    REASON_CLOSED => {
                        out = Some(ERR_CLOSED.clone());
                    }
                    REASON_FINISHED => {
                        if k >= r.fields().next {
                            out = Some(ERR_PAST_END.clone());
                        }
                    }
                    REASON_ERROR => {
                        let mut state = self.state.lock().unwrap();
                        let key = r.s.key.clone();
                        let s = stream_locked(&mut state, &key, hash);
                        s.failed_at.lock().unwrap().insert(k, self.now());
                        if r.s.key.encoder.hardware() {
                            state.health.fail(&r.s.key.encoder.backend, self.now());
                        }
                        drop(state);
                        let cause = err.clone().unwrap_or_else(|| ERR_ENCODER.clone());
                        out = Some(Error::wrap_all(
                            format!("{}: {}", ERR_ENCODER.message(), cause.message()),
                            &[ERR_ENCODER.clone(), cause],
                        ));
                    }
                    _ => {}
                }
                self.flush();
                if let Some(out) = out {
                    return Await::Error(out);
                }
                return Await::Replan;
            }
            wait_hook(WaitPoint::Segment);
            if let Err(err) = patience.wait_changed(r, gen, ctx) {
                self.leave(r);
                return Await::Error(err);
            }
        }
    }

    /// Ends one wait on a run that goes on. [`Manager::release`] and a seek
    /// (`move_locked`) spare a run that a request waits on, so the last of these
    /// requests stops it when every viewer has left it by then.
    fn leave(&self, r: &Arc<Run>) {
        self.end_wait(r, RunFields::leave);
    }

    /// [`Manager::leave`] for a wait on the init segment.
    fn leave_init(&self, r: &Arc<Run>) {
        self.end_wait(r, RunFields::leave_init);
    }

    fn end_wait(&self, r: &Arc<Run>, end: fn(&mut RunFields, SystemTime)) {
        let last = {
            let mut f = r.fields();
            end(&mut f, self.now());
            !f.waited_on() && f.left_by_all()
        };
        if last {
            let mut state = self.state.lock().unwrap();
            // Another viewer may have joined since.
            let f = r.fields();
            if !f.ended && !f.waited_on() && f.left_by_all() {
                drop(f);
                self.stop_locked(&mut state, r, REASON_RELEASED);
            }
        }
    }

    fn supervise(self: &Arc<Self>, r: Arc<Run>) {
        let process = r.proc.lock().unwrap().clone();
        let wait_err = match process {
            Some(p) => p.wait(),
            None => None,
        };
        r.intake.end();
        if wait_err.is_none() {
            // The bool is "the last segment settled" vs "exit_grace ran out";
            // the supervisor records the end either way.
            let _ = self.await_final_upload(&r);
        }
        if let Some(unregister) = r.unregister.lock().unwrap().take() {
            unregister();
        }
        if let Some(release) = r.release.lock().unwrap().take() {
            release();
        }
        // No upload is in flight after `unregister`. Dropping a cut segment
        // deletes what it staged.
        let held = r.held.lock().unwrap().take();
        if let Some((k, upload)) = held {
            if wait_err.is_none() && !r.source.broken() {
                let _ = self.store_segment(&r, k, upload);
            }
        }
        let mut state = self.state.lock().unwrap();
        let reason = r.fields().stop_reason.clone();
        let mut reason = reason;
        let mut err = None;
        let unfinished = r.fields().next < r.segs;
        match (reason.as_str(), &wait_err) {
            ("", _) if unfinished && r.source.broken() => reason = REASON_SOURCE.into(),
            ("", Some(e)) => {
                reason = REASON_ERROR.into();
                let exit = self.exit_error(&r, e);
                err = Some(if self.made_nothing(&r, e) {
                    Error::wrap_all(
                        exit.message().to_string(),
                        &[ERR_NOTHING_MADE.clone(), exit],
                    )
                } else {
                    exit
                });
            }
            ("", None) => reason = REASON_FINISHED.into(),
            (REASON_ERROR, _) => err = r.fields().err.clone(),
            _ => {}
        }
        let mut f = r.fields();
        f.end_reason = reason.clone();
        f.err = err.clone();
        f.ended = true;
        drop(f);
        forget_locked(&mut state, &r);
        r.s.signal();
        r.done.close();
        let (start_segment, segments) = {
            let f = r.fields();
            (f.start + 1, f.finished)
        };
        let mut ev = Event {
            kind: "end".into(),
            id: r.s.key.id.clone(),
            stream: r.hash.clone(),
            run_id: r.id,
            spec: r.s.key.spec.clone(),
            start_segment,
            segments,
            reason: reason.clone(),
            duration: self.now().duration_since(r.started_at).unwrap_or_default(),
            err: err.clone(),
            running: state.runs.len() as i64,
            ..Default::default()
        };
        if reason == REASON_ERROR {
            ev.stderr_tail = self.redacted_stderr_tail(&r);
        }
        self.emit_locked(&mut state, ev);
        drop(state);
        self.flush();
        self.wg_done();
    }

    fn await_final_upload(&self, r: &Arc<Run>) -> bool {
        let deadline = Instant::now() + self.cfg.exit_grace;
        loop {
            // Snapshot before the predicate; see `wait_changed`.
            let gen = r.s.generation();
            let (stopping, next) = {
                let f = r.fields();
                (f.stopping, f.next)
            };
            if stopping || next >= r.segs {
                return true;
            }
            wait_hook(WaitPoint::FinalUpload);
            if !wait_changed(&r.s, gen, deadline, &Context::background()) {
                return false;
            }
        }
    }

    fn exit_error(&self, r: &Arc<Run>, wait_err: &Error) -> Error {
        let mut cause = String::new();
        let tail = match r.proc.lock().unwrap().clone() {
            Some(p) => p.stderr_tail(),
            None => String::new(),
        };
        for line in tail.split('\n') {
            let line = line.trim();
            if !line.is_empty() {
                cause = line.to_string();
                break;
            }
        }
        let token = r.token.lock().unwrap().clone();
        if !token.is_empty() {
            cause = cause.replace(&token, "<token>");
        }
        if cause.len() > 200 {
            cause.truncate(200);
        }
        if cause.is_empty() {
            return Error::wrap(
                format!("transcode: ffmpeg exited: {}", wait_err.message()),
                wait_err,
            );
        }
        Error::wrap(
            format!(
                "transcode: ffmpeg exited: {}: {}",
                wait_err.message(),
                cause
            ),
            wait_err,
        )
    }

    /// Whether the end of `r` speaks against the film ([`ERR_NOTHING_MADE`]). A
    /// hardware encoder can be out of sessions, so it never does.
    fn made_nothing(&self, r: &Arc<Run>, end: &Error) -> bool {
        let tail = match r.proc.lock().unwrap().clone() {
            Some(p) => p.stderr_tail(),
            None => String::new(),
        };
        !r.s.key.encoder.hardware()
            && !r.s.served.load(Ordering::SeqCst)
            && !r.source.failed()
            && gave_up_on_the_film(end, &tail)
    }

    fn redacted_stderr_tail(&self, r: &Arc<Run>) -> String {
        let mut tail = match r.proc.lock().unwrap().clone() {
            Some(p) => p.stderr_tail().trim().to_string(),
            None => String::new(),
        };
        let token = r.token.lock().unwrap().clone();
        if !token.is_empty() {
            tail = tail.replace(&token, "<token>");
        }
        if tail.len() > 2000 {
            let start = tail.len() - 2000;
            let start = (0..=start)
                .rev()
                .find(|i| tail.is_char_boundary(*i))
                .unwrap_or(0);
            tail = tail[start..].to_string();
        }
        tail
    }

    fn victim_locked(&self, state: &State, want: impl Fn(&Arc<Run>) -> bool) -> Option<Arc<Run>> {
        let mut best: Option<Arc<Run>> = None;
        for r in &state.runs {
            if r.fields().stopping || !want(r) {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|b| r.fields().last_used < b.fields().last_used)
            {
                best = Some(r.clone());
            }
        }
        best
    }

    fn reaching_locked(&self, s: &Arc<Stream>, k: i64, gap: i64) -> Option<Arc<Run>> {
        let mut best: Option<Arc<Run>> = None;
        let mut best_cost = Duration::ZERO;
        for r in s.runs.lock().unwrap().iter() {
            let (start, next, have_rate, sec_per_seg) = {
                let f = r.fields();
                (f.start, f.next, f.have_rate, f.sec_per_seg)
            };
            if k < start || k < next || k - next > gap {
                continue;
            }
            let cost;
            if have_rate {
                cost = sec_per_seg * (k - next + 1) as u32;
                if cost > *s.startup_est.lock().unwrap() + sec_per_seg {
                    continue;
                }
            } else {
                if k != start {
                    continue;
                }
                cost = *s.startup_est.lock().unwrap();
            }
            if best.is_none() || cost < best_cost {
                best = Some(r.clone());
                best_cost = cost;
            }
        }
        best
    }

    fn stop_locked(&self, state: &mut State, r: &Arc<Run>, reason: &str) {
        {
            let mut f = r.fields();
            if f.stopping {
                return;
            }
            f.stopping = true;
            f.stop_reason = reason.into();
            // What is left of it is the exit of ffmpeg.
            if let Some(turn) = &mut f.turn {
                turn.pause();
            }
        }
        r.intake.end_paused();
        r.s.runs.lock().unwrap().retain(|x| !Arc::ptr_eq(x, r));
        let p = r.proc.lock().unwrap().clone();
        if let Some(p) = p {
            std::thread::spawn(move || {
                if let Err(err) = p.stop(STOP_GRACE) {
                    let _ = err;
                }
            });
        }
        let _ = state;
    }

    fn pause_locked(&self, state: &mut State, r: &Arc<Run>) {
        if r.fields().paused {
            return;
        }
        if r.s.key.encoder.hardware() {
            self.stop_locked(state, r, REASON_AHEAD);
            return;
        }
        r.intake.pause();
        let p = r.proc.lock().unwrap().clone();
        let paused = match p {
            Some(p) => match p.pause() {
                Ok(()) => true,
                Err(err) => {
                    if !err.is(&proc::ERR_PAUSE_UNSUPPORTED) {
                        self.logger.warn(
                            "transcode: pause ffmpeg",
                            &super::log::attr("err", err.message()),
                        );
                    }
                    false
                }
            },
            None => false,
        };
        if !paused {
            self.stop_locked(state, r, REASON_AHEAD);
            return;
        }
        let mut f = r.fields();
        f.stop_clock(self.now());
        f.paused = true;
        if let Some(turn) = &mut f.turn {
            turn.pause();
        }
    }

    fn resume_locked(&self, state: &mut State, r: &Arc<Run>) {
        let p = r.proc.lock().unwrap().clone();
        if let Some(p) = p {
            if let Err(err) = p.resume() {
                self.logger.warn(
                    "transcode: resume ffmpeg",
                    &super::log::attr("err", err.message()),
                );
                self.stop_locked(state, r, REASON_AHEAD);
                return;
            }
        }
        let mut f = r.fields();
        r.intake.resume();
        f.paused = false;
        f.last_mark = self.now();
        if let Some(turn) = &mut f.turn {
            turn.resume();
        }
    }

    fn upload_func(self: &Arc<Self>, r: &Arc<Run>) -> UploadFunc {
        let suffix = if r.fmp4 { ".m4s" } else { ".ts" };
        let manager = Arc::downgrade(self);
        let r = r.clone();
        Arc::new(move |name: &str, body: &mut dyn std::io::Read| -> i32 {
            let Some(manager) = manager.upgrade() else {
                return 503;
            };
            if name == "ffmpeg.m3u8" {
                let mut discard = Vec::new();
                if body.read_to_end(&mut discard).is_err() {
                    return 400;
                }
                return 201;
            }
            if name == loopback::PROGRESS {
                let lines = std::io::BufReader::new(body).lines();
                lines
                    .map_while(std::io::Result::ok)
                    .for_each(|line| r.advance.reported(&line));
                return 201;
            }
            if name == "init.mp4" && r.fmp4 {
                return manager.init_upload(&r, body);
            }
            let k = match segment_index(name, suffix, r.segs) {
                Some(k) => k,
                None => {
                    let mut discard = Vec::new();
                    let _ = body.read_to_end(&mut discard);
                    return 400;
                }
            };
            manager.segment_upload(&r, k, body)
        })
    }

    fn init_upload(self: &Arc<Self>, r: &Arc<Run>, body: &mut dyn std::io::Read) -> i32 {
        let fin = {
            let mut f = r.fields();
            match &f.init_fin {
                Some(fin) => Some(fin.clone()),
                None => {
                    let fin = Done::new();
                    f.init_fin = Some(fin.clone());
                    Some(fin)
                }
            }
        };
        let mut init = Vec::new();
        let mut limited = std::io::Read::take(&mut *body, init_limit() + 1);
        let err = limited.read_to_end(&mut init).err();
        let mut discard = Vec::new();
        let _ = body.read_to_end(&mut discard);
        if let Some(err) = err {
            self.logger.debug(
                "transcode: init upload discarded",
                &format!(
                    "{} {}",
                    super::log::attr("stream", &r.hash),
                    super::log::attr("err", &err.to_string())
                ),
            );
            close_fin(fin);
            return 400;
        }
        if init.len() as u64 > init_limit() {
            self.logger.debug(
                "transcode: init upload too large",
                &format!(
                    "{} {}",
                    super::log::attr("stream", &r.hash),
                    super::log::attr_int("size", init.len() as i64)
                ),
            );
            close_fin(fin);
            return 413;
        }
        if init.is_empty() {
            self.logger.debug(
                "transcode: empty init upload",
                &super::log::attr("stream", &r.hash),
            );
            close_fin(fin);
            return 400;
        }

        let _up = r.up_mu.lock().unwrap();
        let (pinned, pin_err) = match self.inits.pin(&r.init_key, &init) {
            Ok((p, _)) => (p, None),
            Err(err) => (init.clone(), Some(err)),
        };
        if let Some(err) = pin_err {
            self.logger.warn(
                "transcode: pin init",
                &format!(
                    "{} {}",
                    super::log::attr("stream", &r.hash),
                    super::log::attr("err", err.message())
                ),
            );
        }

        let mut state = self.state.lock().unwrap();
        if r.fields().bad_init {
            drop(state);
            close_fin(fin);
            return 409;
        }
        if pinned != init {
            let err = Error::wrap(
                format!("transcode: init: {}", initcache::ERR_MISMATCH.message()),
                &initcache::ERR_MISMATCH,
            );
            self.fail_init_locked(&mut state, r, err);
            drop(state);
            close_fin(fin);
            return 409;
        }
        {
            let mut f = r.fields();
            f.init_ok = true;
            f.init_bytes = init;
        }
        drop(state);
        r.s.signal();
        close_fin(fin);
        201
    }

    fn fail_init_locked(&self, state: &mut State, r: &Arc<Run>, err: Error) {
        {
            let mut f = r.fields();
            f.bad_init = true;
            f.err = Some(err.clone());
        }
        self.logger.warn(
            "transcode: bad init upload",
            &format!(
                "{} {} {}",
                super::log::attr("stream", &r.hash),
                super::log::attr_int("run", r.id as i64),
                super::log::attr("err", err.message())
            ),
        );
        self.stop_locked(state, r, REASON_ERROR);
    }

    fn segment_upload(self: &Arc<Self>, r: &Arc<Run>, k: i64, body: &mut dyn std::io::Read) -> i32 {
        let fin = r.fields().init_fin.clone();
        if let Some(fin) = fin {
            let _ = fin.wait(
                Instant::now() + self.cfg.segment_timeout,
                &Context::background(),
            );
        }
        let _up = r.up_mu.lock().unwrap();
        let held = r.held.lock().unwrap().take();
        if let Some((held_k, upload)) = held.filter(|(held_k, _)| *held_k < k) {
            let _ = self.store_segment(r, held_k, upload);
        }

        if r.fields().stopping {
            let mut discard = Vec::new();
            let _ = body.read_to_end(&mut discard);
            self.logger.debug(
                "transcode: segment upload from a stopping run discarded",
                &format!(
                    "{} {}",
                    super::log::attr("stream", &r.hash),
                    super::log::attr_int("k", k)
                ),
            );
            return 503;
        }

        if r.fmp4 {
            let (bad_init, init_ok) = {
                let f = r.fields();
                (f.bad_init, f.init_ok)
            };
            if bad_init || !init_ok {
                let mut discard = Vec::new();
                let _ = body.read_to_end(&mut discard);
                let mut state = self.state.lock().unwrap();
                if !r.fields().bad_init {
                    let err = Error::wrap(
                        format!(
                            "transcode: init: {}: segment before init",
                            initcache::ERR_MISMATCH.message()
                        ),
                        &initcache::ERR_MISMATCH,
                    );
                    self.fail_init_locked(&mut state, r, err);
                }
                return 409;
            }
        }

        let upload = match self.cache.stage(&r.hash, k, body) {
            Ok(upload) => upload,
            Err(err) => return self.refused_segment(r, k, &err),
        };
        if r.source.broken() {
            *r.held.lock().unwrap() = Some((k, upload));
            // It is stored when the next one is there, and both at once.
            r.fields().unmeasured = 2;
            return 201;
        }
        match self.store_segment(r, k, upload) {
            Ok(()) => 201,
            Err(err) => self.refused_segment(r, k, &err),
        }
    }

    /// Makes an uploaded segment visible to every viewer of the stream.
    fn store_segment(&self, r: &Arc<Run>, k: i64, upload: store::Upload) -> Result<()> {
        if !self.cache.commit(upload)? {
            self.logger.debug(
                "transcode: duplicate segment kept first copy",
                &format!(
                    "{} {}",
                    super::log::attr("stream", &r.hash),
                    super::log::attr_int("k", k)
                ),
            );
        }
        let mut state = self.state.lock().unwrap();
        self.segment_done_locked(&mut state, r, k);
        Ok(())
    }

    fn refused_segment(&self, r: &Arc<Run>, k: i64, err: &Error) -> i32 {
        self.logger.debug(
            "transcode: segment upload discarded",
            &format!(
                "{} {} {}",
                super::log::attr("stream", &r.hash),
                super::log::attr_int("k", k),
                super::log::attr("err", err.message())
            ),
        );
        if err.is(&store::ERR_TOO_LARGE) {
            return 413;
        }
        if err.is(&store::ERR_CLOSED) {
            return 503;
        }
        400
    }

    fn segment_done_locked(&self, state: &mut State, r: &Arc<Run>, k: i64) {
        let now = self.now();
        {
            let mut f = r.fields();
            let (took, alone) = f.lap(now);
            if f.unmeasured > 0 {
                f.unmeasured -= 1;
            } else if !r.s.key.audio_only() {
                let film = Duration::from_millis(r.s.key.segment_ms).as_secs_f64();
                let (work, cost) = (r.s.key.work(), took.as_secs_f64() / film);
                // Alone, a run shows what its conversion costs. The time of an
                // on-demand source also holds its download.
                if alone && !f.on_demand {
                    state.pace.record(&work, cost, now);
                } else {
                    state.pace.record_limit(&work, cost, film, now);
                }
            }
            if !f.first_done {
                f.first_done = true;
                let sample = now.duration_since(r.started_at).unwrap_or_default();
                let old = *r.s.startup_est.lock().unwrap();
                *r.s.startup_est.lock().unwrap() = ewma(old, sample);
            }
            if f.have_rate {
                f.sec_per_seg = ewma(f.sec_per_seg, took);
            } else {
                f.sec_per_seg = took;
                f.have_rate = true;
            }
            f.finished += 1;
            if k + 1 > f.next {
                f.next = k + 1;
            }
        }
        r.s.served.store(true, Ordering::SeqCst);
        r.s.signal();

        if r.fields().stopping {
            return;
        }
        let next = r.fields().next;
        if self.cache.has(&r.hash, next) {
            self.stop_locked(state, r, REASON_MERGED);
            return;
        }
        let (next, last_k, max_ahead) = {
            let f = r.fields();
            (f.next, f.last_k, f.max_ahead)
        };
        if next - last_k > max_ahead {
            self.pause_locked(state, r);
        }
    }

    fn emit_locked(&self, state: &mut State, e: Event) {
        state.events.push(e);
    }

    fn flush(&self) {
        // A panic in `on_event` (caller code) must not poison delivery for
        // the rest of the process: the event was already taken off the queue.
        let _deliver = crate::poison::lock_or_reset(&self.deliver);
        loop {
            let e = {
                let mut state = self.state.lock().unwrap();
                if state.events.is_empty() {
                    return;
                }
                state.events.remove(0)
            };
            (self.on_event)(&e);
            self.log_event(&e);
        }
    }

    fn log_event(&self, e: &Event) {
        use super::log::{attr, attr_bytes, attr_duration, attr_int};
        match e.kind.as_str() {
            "start" => self.logger.info(
                "transcode: run started",
                &format!(
                    "{} {} {} {}",
                    attr_bytes("id", e.id.as_bytes()),
                    attr_int("run", e.run_id as i64),
                    attr_int("start_segment", e.start_segment),
                    attr_int("running", e.running)
                ),
            ),
            "end" => {
                let mut attrs = format!(
                    "{} {} {} {} {} {} {}",
                    attr_bytes("id", e.id.as_bytes()),
                    attr_int("run", e.run_id as i64),
                    attr("reason", &e.reason),
                    attr_int("start_segment", e.start_segment),
                    attr_int("segments", e.segments),
                    attr_duration("duration", e.duration),
                    attr_int("running", e.running)
                );
                if e.reason != REASON_ERROR {
                    self.logger.info("transcode: run ended", &attrs);
                    return;
                }
                if let Some(err) = &e.err {
                    attrs.push(' ');
                    attrs.push_str(&attr("err", err.message()));
                }
                if !e.stderr_tail.is_empty() {
                    attrs.push(' ');
                    attrs.push_str(&attr("stderr", &e.stderr_tail));
                }
                self.logger.warn("transcode: run failed", &attrs);
            }
            "reject" => self.logger.info(
                "transcode: busy",
                &format!(
                    "{} {} {}",
                    attr_bytes("id", e.id.as_bytes()),
                    attr_int("start_segment", e.start_segment),
                    attr_int("running", e.running)
                ),
            ),
            _ => {}
        }
    }

    fn now(&self) -> SystemTime {
        (self.now)()
    }

    fn wg_add(&self, n: i64) {
        *self.wg.lock() += n;
    }

    fn wg_done(&self) {
        *self.wg.lock() -= 1;
        self.wg.notify_all();
    }
}

fn init_limit() -> u64 {
    1 << 20
}

fn close_fin(fin: Option<Arc<Done>>) {
    if let Some(fin) = fin {
        fin.close();
    }
}

fn ewma(old: Duration, sample: Duration) -> Duration {
    (old + sample) / 2
}

fn last_element(url: &str) -> String {
    url[url.rfind('/').map(|i| i + 1).unwrap_or(0)..].to_string()
}

/// segmentIndex parses "seg-<N><suffix>". N must be canonical decimal, with no
/// sign and no leading zeros, and inside the stream's range.
pub fn segment_index(name: &str, suffix: &str, segs: i64) -> Option<i64> {
    const PREFIX: &str = "seg-";
    if name.len() <= PREFIX.len() + suffix.len()
        || !name.starts_with(PREFIX)
        || !name.ends_with(suffix)
    {
        return None;
    }
    let digits = &name[PREFIX.len()..name.len() - suffix.len()];
    if digits.as_bytes()[0] == b'0' && digits.len() > 1 {
        return None;
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let k: i64 = digits.parse().ok()?;
    if k >= segs {
        return None;
    }
    Some(k)
}

fn forget_locked(state: &mut State, r: &Arc<Run>) {
    state.runs.retain(|x| !Arc::ptr_eq(x, r));
    r.s.runs.lock().unwrap().retain(|x| !Arc::ptr_eq(x, r));
    let mut f = r.fields();
    f.viewers.clear();
    f.turn = None;
}

/// The segment at which a run for the init segment starts.
fn init_start(viewer: &Viewer, key: &StreamKey, start_ms: u64) -> i64 {
    let start = (start_ms / key.segment_ms.max(1)) as i64;
    let k = viewer.asked.lock().unwrap().unwrap_or(start);
    k.min((key.segments() - 1).max(0))
}

/// What ffmpeg writes when the machine, and not the film, stopped it.
const PASSING_FAULTS: [&str; 16] = [
    "cannot allocate",
    "out of memory",
    "not enough memory",
    "resource temporarily unavailable",
    "resource busy",
    "too many open files",
    "no space left",
    "quota exceeded",
    "input/output error",
    "connection re", // refused, reset
    "timed out",
    "broken pipe",
    "http error",
    "server returned",
    "shared librar",
    "library not loaded",
];

/// Whether the end of a run was ffmpeg's own word on the film: it exited by
/// itself with an error, and nothing in its last lines blames the machine.
fn gave_up_on_the_film(end: &Error, stderr_tail: &str) -> bool {
    let by_itself = end
        .downcast_ref::<proc::ExitError>()
        .is_some_and(|exit| exit.signaled().is_none());
    let tail = stderr_tail.to_lowercase();
    by_itself && !PASSING_FAULTS.iter().any(|fault| tail.contains(fault))
}

fn stream_locked(state: &mut State, key: &StreamKey, hash: &str) -> Arc<Stream> {
    if let Some(s) = state.streams.get(hash) {
        return s.clone();
    }
    let s = Arc::new(Stream {
        key: key.clone(),
        runs: Mutex::new(Vec::new()),
        startup_est: Mutex::new(DEFAULT_STARTUP),
        failed_at: Mutex::new(HashMap::new()),
        served: AtomicBool::new(false),
        changed: Wake::new(0),
    });
    state.streams.insert(hash.into(), s.clone());
    s
}

/// The three blocking waits that snapshot a stream's generation. The names exist
/// for the test-only hook below.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WaitPoint {
    Segment,
    Init,
    FinalUpload,
}

/// Test-only fault injection: when a hook is armed on the current thread for a
/// point, it runs once when that wait has finished its state check and is about
/// to register. That window is exactly what a lost wakeup needs, so a test can
/// place a `signal` there without depending on scheduler timing. Always a no-op
/// outside tests.
#[cfg(test)]
fn wait_hook(point: WaitPoint) {
    wait_hooks::hit(point);
}
#[cfg(not(test))]
#[inline(always)]
fn wait_hook(_point: WaitPoint) {}

#[cfg(test)]
pub(crate) mod wait_hooks {
    use super::WaitPoint;
    use std::cell::RefCell;

    thread_local! {
        static ARMED: RefCell<Option<(WaitPoint, Box<dyn FnOnce()>)>> = RefCell::new(None);
    }

    /// Arms `fire` on this thread for `point`: it runs once, at the first wait on
    /// this thread that reaches `point`. Thread-local, so a test that arms it
    /// cannot fire another test's wait.
    pub(crate) fn arm(point: WaitPoint, fire: impl FnOnce() + 'static) {
        ARMED.with(|slot| *slot.borrow_mut() = Some((point, Box::new(fire))));
    }

    pub(crate) fn hit(point: WaitPoint) {
        // Take the hook out before running it: the action may itself reach a wait.
        let fire = ARMED.with(|slot| {
            let mut slot = slot.borrow_mut();
            match slot.as_ref() {
                Some((armed, _)) if *armed == point => slot.take().map(|(_, fire)| fire),
                _ => None,
            }
        });
        if let Some(fire) = fire {
            fire();
        }
    }
}

/// Blocks until the stream has signalled a change since `gen`, or until the
/// deadline or the context ends. True means a signal was seen and the caller
/// must re-check its predicate.
///
/// `gen` **must have been read before** the caller looked at the state this wait
/// protects (`Stream::generation`, i.e. `r.s.generation()` at the top of the
/// loop). A state change and its `signal` are two steps — the writer publishes
/// the state first, then bumps the generation — and this wait's ready predicate
/// is checked under the generation's own mutex. So:
///
/// - a signal that lands before the predicate check is included in `gen`, and
///   the predicate then sees the new state (or, if it does not, the bump was
///   after its read and differs from `gen`);
/// - a signal that lands after the predicate check differs from `gen`, so the
///   wait returns instead of parking;
/// - reading `gen` *after* the predicate (this port's earlier shape) misses a
///   signal that landed in between: the snapshot already includes it, nothing
///   changes again, and the waiter sleeps out its deadline with the answer
///   already published.
///
/// The predicate passed to [`Wake::wait`] reads only the generation. It must not
/// lock the manager state or a run's fields: `signal` runs with the state lock
/// held (`supervise`, `segment_done_locked`), so a predicate that took that lock
/// under the generation's mutex would close the cycle state → generation →
/// state.
fn wait_changed(s: &Arc<Stream>, gen: u64, deadline: Instant, ctx: &Context) -> bool {
    // The same cancellation wakeup as `Done::wait`: the woken predicate is the
    // stream's generation, which `signal` bumps on a real state change.
    s.changed
        .wait(Some(deadline), ctx, |current| *current != gen)
}

fn reap_loop(manager: std::sync::Weak<Manager>, reap: Arc<ReapControl>, interval: Duration) {
    loop {
        {
            // Wait for the next tick or for `close` to stop us. The stop flag is
            // set and notified under this mutex, so a close that lands between
            // the check and `wait_timeout` cannot lose its wakeup.
            let mut stop = reap.stop.lock().unwrap();
            if !*stop {
                let (g, _) = reap.cv.wait_timeout(stop, interval).unwrap();
                stop = g;
            }
            if *stop {
                return;
            }
        }
        let Some(m) = manager.upgrade() else {
            return;
        };
        m.reap();
    }
}

impl Manager {
    pub(crate) fn reap(&self) {
        let mut state = self.state.lock().unwrap();
        let now = self.now();
        let runs: Vec<_> = state.runs.clone();
        for r in runs {
            let f = r.fields();
            let (idle, reason) = if f.init_ok && f.only_made_init() {
                (INIT_GRACE, REASON_INIT)
            } else {
                (self.cfg.idle_timeout, REASON_IDLE)
            };
            if !f.stopping
                && !f.waited_on()
                && now.duration_since(f.last_used).is_ok_and(|d| d > idle)
            {
                drop(f);
                self.stop_locked(&mut state, &r, reason);
            }
        }
        let mut drop_streams = Vec::new();
        for (hash, s) in state.streams.iter_mut() {
            s.failed_at
                .lock()
                .unwrap()
                .retain(|_, at| now.duration_since(*at).map_or(true, |d| d < FAILURE_MEMO));
            if s.runs.lock().unwrap().is_empty() && s.failed_at.lock().unwrap().is_empty() {
                drop_streams.push(hash.clone());
            }
        }
        state.viewers.retain(|_, v| {
            let kept = v.refusal.lock().unwrap().as_ref().is_some_and(|refusal| {
                now.duration_since(refusal.at)
                    .map_or(true, |d| d < REFUSAL_KEPT)
            });
            kept || Arc::strong_count(v) > 1
        });
        for hash in drop_streams {
            if let Some(s) = state.streams.remove(&hash) {
                // The pin may name another stream by now: after a downgrade the
                // software stream is in use while the failed one is dropped.
                let pin = s.key.pin_hash();
                if state
                    .pinned
                    .get(&pin)
                    .is_some_and(|p| p.profile == s.key.encoder && p.tone_map == s.key.tone_map)
                {
                    state.pinned.remove(&pin);
                }
            }
        }
    }
}

impl Manager {
    /// Init returns the fMP4 init segment of the stream: from the init cache, or
    /// from the first run that uploads one. A run that starts for it starts at
    /// `start_ms`, where the viewer will begin to play as far as the caller knows,
    /// so that it makes the segment that is asked for next. `viewer` and `waiting`
    /// as in [`Manager::segment`].
    pub fn init(
        self: &Arc<Self>,
        ctx: &Context,
        viewer: &str,
        start_ms: u64,
        key: StreamKey,
        open: Opener,
        waiting: &dyn Fn(),
    ) -> Result<Vec<u8>> {
        if !key.fmp4 {
            return Err(Error::new("init: not an fMP4 stream"));
        }
        let viewer = self.viewer(viewer);
        let mut patience = Patience::new(self.cfg.segment_timeout, waiting);
        self.convert_init(ctx, &viewer, start_ms, key.clone(), &open, &mut patience)
            .map_err(|err| {
                let k = init_start(&viewer, &key, start_ms);
                self.judge(ctx, &viewer, key, &open, k, &mut patience, err)
            })
    }

    /// [`Manager::init`] without the verdict about the whole film.
    fn convert_init(
        self: &Arc<Self>,
        ctx: &Context,
        viewer: &Arc<Viewer>,
        start_ms: u64,
        key: StreamKey,
        open: &Opener,
        patience: &mut Patience<'_>,
    ) -> Result<Vec<u8>> {
        let mut key = self.pin(key)?;
        let mut hash = key.hash();
        let mut ik = self.init_key(&key, &hash);
        let mut replans = 0;
        loop {
            if self.is_closed() {
                return Err(ERR_CLOSED.clone());
            }
            if let Some(init) = self.get_init(&ik) {
                return Ok(init);
            }
            let plan = {
                let mut state = self.state.lock().unwrap();
                let s = stream_locked(&mut state, &key, &hash);
                match self.init_plan_locked(&mut state, viewer, start_ms, &key, &hash, &s) {
                    Plan::Error(err) => PlanDone::Error(err),
                    Plan::Busy(done) => PlanDone::Busy(done),
                    Plan::Start(r) => PlanDone::Start(r),
                    Plan::Run(r) => PlanDone::Run(r),
                    Plan::Segment(_) => PlanDone::Error(Error::new("unreachable")),
                }
            };
            let plan = match plan {
                PlanDone::Start(r) => match self.launch(ctx, &key, &r, open) {
                    Ok(()) => PlanDone::Run(r),
                    Err(err) => PlanDone::Error(err),
                },
                plan => plan,
            };
            self.flush();
            let r = match plan {
                PlanDone::Error(err) => return Err(err),
                PlanDone::Busy(done) => {
                    if !done.wait(patience.ends_at(), ctx) {
                        if ctx.err().is_some() {
                            return Err(ctx.err().unwrap());
                        }
                        return Err(ERR_TIMEOUT.clone());
                    }
                    continue;
                }
                _ => match plan {
                    PlanDone::Run(r) => r,
                    _ => unreachable!(),
                },
            };
            match self.await_init(ctx, patience, &ik, &r) {
                InitAwait::Init(init) => return Ok(init),
                InitAwait::StartFailed(err) => return Err(err),
                InitAwait::Error(err) => {
                    if err.is(&ERR_ENCODER) {
                        if let Some(sw) = self.downgrade(&key, &hash) {
                            key = sw;
                            hash = key.hash();
                            ik = self.init_key(&key, &hash);
                            continue;
                        }
                    }
                    return Err(err);
                }
                InitAwait::Replan => {
                    if replans == MAX_REPLANS {
                        return Err(ERR_TIMEOUT.clone());
                    }
                    replans += 1;
                }
            }
        }
    }

    fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    fn init_plan_locked(
        self: &Arc<Self>,
        state: &mut State,
        viewer: &Arc<Viewer>,
        start_ms: u64,
        key: &StreamKey,
        hash: &str,
        s: &Arc<Stream>,
    ) -> Plan {
        let runs = s.runs.lock().unwrap().clone();
        let own = runs.iter().find(|r| r.fields().used_by(viewer));
        if let Some(r) = own.or(runs.first()) {
            let mut f = r.fields();
            f.init_waiters += 1;
            f.seen(viewer, self.now());
            return Plan::Run(r.clone());
        }
        let k = init_start(viewer, key, start_ms);
        self.start_locked(state, viewer, key, hash, s, k, true)
    }

    fn await_init(
        &self,
        ctx: &Context,
        patience: &mut Patience<'_>,
        ik: &initcache::Key,
        r: &Arc<Run>,
    ) -> InitAwait {
        loop {
            // Snapshot before the predicate; see `wait_changed`.
            let gen = r.s.generation();
            if let Some(init) = self.get_init(ik) {
                self.leave_init(r);
                return InitAwait::Init(init);
            }
            {
                let f = r.fields();
                if f.init_ok {
                    let init = f.init_bytes.clone();
                    drop(f);
                    self.leave_init(r);
                    return InitAwait::Init(init);
                }
            }
            let (ended, reason, err) = {
                let f = r.fields();
                (f.ended, f.end_reason.clone(), f.err.clone())
            };
            if ended {
                self.leave_init(r);
                match reason.as_str() {
                    START_FAILED => {
                        return InitAwait::StartFailed(err.unwrap_or_else(|| ERR_ENCODER.clone()))
                    }
                    REASON_CLOSED => return InitAwait::Error(ERR_CLOSED.clone()),
                    REASON_ERROR => {
                        let cause = err.clone().unwrap_or_else(|| ERR_ENCODER.clone());
                        return InitAwait::Error(Error::wrap_all(
                            format!("{}: {}", ERR_ENCODER.message(), cause.message()),
                            &[ERR_ENCODER.clone(), cause],
                        ));
                    }
                    _ => return InitAwait::Replan,
                }
            }
            wait_hook(WaitPoint::Init);
            if let Err(err) = patience.wait_changed(r, gen, ctx) {
                self.leave_init(r);
                return InitAwait::Error(err);
            }
        }
    }

    fn get_init(&self, ik: &initcache::Key) -> Option<Vec<u8>> {
        match self.inits.get(ik) {
            Ok(Some(init)) if !init.is_empty() => Some(init),
            Ok(_) => None,
            Err(err) => {
                self.logger.warn(
                    "transcode: read init",
                    &super::log::attr("err", err.message()),
                );
                None
            }
        }
    }
}

/// Undoes a launch that panicked (V-R2): without it the reserved run would
/// stay in the run lists, its waiters would wait out their deadline, and
/// `close` would wait for a launch that ended.
struct Launching<'a> {
    m: &'a Arc<Manager>,
    r: &'a Arc<Run>,
    settled: bool,
}
impl Drop for Launching<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.m.abandon(
                self.r,
                Error::wrap(
                    format!("{}: start panicked", ERR_ENCODER.message()),
                    &ERR_ENCODER,
                ),
            );
        }
    }
}

/// Test-only fault injection for `launch`: a hook armed for a stream id runs
/// at the start of each launch of that id, outside the state lock, where the
/// source open and the ffmpeg start run. Tests use it to make one launch
/// panic or block while another file transcodes.
#[cfg(test)]
pub(crate) mod launch_hooks {
    use super::StreamKey;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Hook = Arc<dyn Fn() + Send + Sync>;
    static ARMED: Mutex<Option<HashMap<String, Hook>>> = Mutex::new(None);

    /// Arms `hook` for launches of stream `id` (ids are unique per test).
    pub(crate) fn arm(id: &str, hook: impl Fn() + Send + Sync + 'static) {
        crate::poison::lock_or_reset(&ARMED)
            .get_or_insert_with(HashMap::new)
            .insert(id.into(), Arc::new(hook));
    }

    pub(crate) fn disarm(id: &str) {
        if let Some(m) = crate::poison::lock_or_reset(&ARMED).as_mut() {
            m.remove(id);
        }
    }

    pub(crate) fn hit(key: &StreamKey) {
        let hook = crate::poison::lock_or_reset(&ARMED).as_ref().and_then(|m| {
            m.get(String::from_utf8_lossy(key.id.as_bytes()).as_ref())
                .cloned()
        });
        if let Some(hook) = hook {
            hook();
        }
    }
}

enum Plan {
    /// A run reserved under the lock; the caller launches it after the lock
    /// is dropped (`Manager::launch`).
    Start(Arc<Run>),
    Run(Arc<Run>),
    Busy(Arc<Done>),
    Segment(store::Segment),
    Error(Error),
}
enum PlanDone {
    Start(Arc<Run>),
    Run(Arc<Run>),
    Busy(Arc<Done>),
    Segment(store::Segment),
    Error(Error),
}
enum Await {
    Segment(store::Segment),
    Error(Error),
    /// The run this request joined never started; the error is the launch's,
    /// returned as the request that launched it returns it (no downgrade).
    StartFailed(Error),
    Replan,
}
enum InitAwait {
    Init(Vec<u8>),
    Error(Error),
    StartFailed(Error),
    Replan,
}

/// Memory-only init tier used when Config.Inits is absent.
#[derive(Default)]
struct MemoryInits {
    rows: Mutex<HashMap<initcache::Key, Vec<u8>>>,
}
impl initcache::Store for MemoryInits {
    fn get(&self, key: &initcache::Key) -> Result<Option<Vec<u8>>> {
        Ok(self.rows.lock().unwrap().get(key).cloned())
    }
    fn pin(&self, key: &initcache::Key, init: &[u8]) -> Result<(Vec<u8>, bool)> {
        let mut rows = self.rows.lock().unwrap();
        if let Some(existing) = rows.get(key) {
            return Ok((existing.clone(), false));
        }
        rows.insert(key.clone(), init.to_vec());
        Ok((init.to_vec(), true))
    }
}
