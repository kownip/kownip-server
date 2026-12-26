//! The public embedding API (docs/api.md).
//!
//! `Engine::new` builds the whole stack: the source, the metadata cache, the
//! HTTP front end and, when configured, transcoding with its segment cache,
//! loopback listener and hardware probe. `Engine::handle_request` serves the
//! same URL grammar and the same bytes as the vod binary.
use super::capability::{
    can_serve_with, capability_matrix, check_transcode_target, missing_transcode_decoders,
    pick_track, sort_capability_entries, transcode_capabilities_for, transcode_entries,
    ToneMapping, CAPABILITIES_VERSION,
};
use super::hwaccel::{new_hw_state, validate_hw_settings, HWState};
use super::location::location;
use super::probe::{media_info_from_asset_extra, ProbeStore};
use super::types::*;
use crate::context::{CancelFunc, Context};
use crate::database::ERR_BUSY;
use crate::error::{Error, Result};
use crate::httpx;
use crate::source::Source;
use crate::transcode::machine::Machine;
use crate::transcode::pace_store::PaceStore;
use crate::transcode::{
    ffargs, hw, initcache, initcache_sql, loopback, policy, session, spec, store,
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use crate::transcode::session::untested_part;

sentinel!(
    /// ErrTranscodeOff is returned by SetHardware when the engine was built
    /// without ffmpeg.
    pub ERR_TRANSCODE_OFF, "video: transcoding is off"
);

sentinel!(
    /// `close` gave up waiting for leases in use and background index writes.
    pub ERR_CLOSE_TIMEOUT, "video: close timeout"
);

/// [`ERR_CLOSE_TIMEOUT`] with the text of the engine's own timeout.
pub(crate) fn close_timeout_error() -> Error {
    Error::wrap(
        format!("{}: httpx: close timed out", ERR_CLOSE_TIMEOUT.message()),
        &ERR_CLOSE_TIMEOUT,
    )
}

/// The error of `close`: the cache/index timeout wins when both fail, and a
/// manager error is only reported when the cache close succeeded. It wraps the
/// manager's error, so `Error::is` still finds it.
pub(crate) fn close_error(report: Option<httpx::CloseError>) -> Option<Error> {
    match report? {
        httpx::CloseError::TimedOut => Some(close_timeout_error()),
        httpx::CloseError::Transcode(err) => Some(Error::wrap(
            format!("video: close transcode: {}", err.message()),
            &err,
        )),
    }
}

/// defaultCloseTimeout is Options.close_timeout's zero value.
pub const DEFAULT_CLOSE_TIMEOUT: Duration = Duration::from_secs(30);

/// defaultTranscodeDir is the WorkDir below the temp dir when neither
/// TranscodeOptions.work_dir nor an explicit directory is given (§7.4b).
pub const DEFAULT_TRANSCODE_DIR: &str = "vod-transcode";

/// Revalidate describes the staleness window of the metadata cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Revalidate {
    /// 2 s.
    #[default]
    Default,
    /// Re-check on every request.
    Every,
    /// Re-check once the cached entry is older than this.
    After(Duration),
}

/// Options configures the Engine returned by `Engine::new`.
#[derive(Clone, Default)]
pub struct Options {
    /// The directory holding the source files. Exactly one of root and source
    /// must be set.
    pub root: String,
    /// Opens media items by ID. Exactly one of root and source must be set.
    pub source: Option<Arc<dyn Source>>,
    /// Target segment length in milliseconds; zero means 4000.
    pub segment_duration_ms: u64,
    /// Matroska files with Cues at or above this size load through their Cues
    /// (`httpx::cues`): only the head and the Cues before the first byte is
    /// served, then a window per segment. Smaller ones are parsed whole. Zero
    /// means 256 MiB.
    pub mkv_cues_min_size: u64,
    /// Metadata cache capacity in parsed-asset entries. Zero means 64.
    pub cache_size: i64,
    /// Caps the metadata cache by estimated parsed-asset bytes; zero or less
    /// means no byte cap. The least recently used assets go first, and the
    /// newest asset stays cached even when it alone is over the cap.
    pub cache_bytes: i64,
    /// Staleness window of the metadata cache.
    pub revalidate_after: Revalidate,
    /// Optional SQL handle for the persistent caches.
    pub index_db: Option<Arc<crate::database::Database>>,
    /// SQL flavour of index_db; required when index_db is set.
    pub index_dialect: IndexDialect,
    /// Runs on every request the handler serves.
    pub authorizer: Option<Authorizer>,
    /// Hooks report what the handler did.
    pub hooks: Hooks,
    /// Receives vod's own diagnostics. `None` writes lines at Info and above to
    /// stderr. Use `Logger::discard()` for no lines.
    pub logger: Option<session::Logger>,
    /// Bounds how long close waits for in-flight leases and index writes.
    pub close_timeout: Duration,
    /// Configures on-demand transcoding. The zero value disables it.
    pub transcode: TranscodeOptions,
    /// nginx-vod-module's `vod_ignore_edit_list`. False (the default) honours
    /// MP4 edit lists: empty edits and a positive media time shape the timeline.
    pub ignore_edit_list: bool,
    /// Where the media server keeps what [`Engine::probe`] answered. A large
    /// Matroska file (one that loads through its Cues) reads its tracks' last
    /// frames from it to count its transcode segments; without it, or
    /// without a stored probe of the file's version, the count comes from the
    /// file's stated duration and can list one segment the encoder never
    /// writes.
    pub probe_store: Option<Arc<dyn ProbeStore>>,
}

/// TranscodeOptions configures on-demand transcoding. Every zero value is the
/// documented default; a negative duration or count is an error in `new`
/// (a negative Rust `Duration` cannot be expressed, so that class of error is
/// a type-level impossibility here).
#[derive(Clone, Debug, Default)]
pub struct TranscodeOptions {
    /// "" disables transcoding; checked by new.
    pub ffmpeg_path: String,
    /// Where finished segments live; "" = disk (D14).
    pub storage: String,
    /// StorageDisk only: "" = temp/vod-transcode; vod owns it (§7.4b).
    pub work_dir: String,
    /// Running ffmpeg processes; 0 = unlimited.
    pub max_concurrent: i64,
    /// A run no request has used for this long is stopped; 0 = 60 s.
    pub idle_timeout: Duration,
    /// How long a request waits for its segment while the conversion makes no
    /// progress; 0 = 30 s. While it makes progress there is no limit.
    pub segment_timeout: Duration,
    /// Cap for finished segments.
    pub cache_bytes: i64,
    /// Segments a run may get ahead before it pauses; 0 = 15.
    pub max_ahead: i64,
    /// ffmpeg -threads; 0 = ffmpeg's default.
    pub threads: i64,
    /// x264 preset; "" = "veryfast".
    pub preset: String,
    /// Hardware encoding selection: ""/"none"/"smart"/a backend name.
    pub hw_accel: String,
    /// The device the backend uses.
    pub hw_device: String,
    /// ""/"on"/"off".
    pub hw_decode: String,
    /// Caps the hardware streams alive at once; 0 = unlimited.
    pub hw_max_sessions: i64,
    /// ""/"efficiency"/"speed".
    pub hw_prefer: String,
}

impl TranscodeOptions {
    fn set_hardware(&mut self, settings: &HWSettings) {
        let HWSettings {
            accel,
            device,
            decode,
            max_sessions,
            prefer,
        } = settings.clone();
        self.hw_accel = accel;
        self.hw_device = device;
        self.hw_decode = decode;
        self.hw_max_sessions = max_sessions;
        self.hw_prefer = prefer;
    }
}

/// x264Presets are the names x264 accepts for --preset.
fn x264_presets() -> [&'static str; 10] {
    [
        "ultrafast",
        "superfast",
        "veryfast",
        "faster",
        "fast",
        "medium",
        "slow",
        "slower",
        "veryslow",
        "placebo",
    ]
}

/// validateTranscode rejects options that could never mean anything.
pub fn validate_transcode(o: &TranscodeOptions) -> Result<()> {
    match o.storage.as_str() {
        "" | STORAGE_DISK | STORAGE_MEMORY => {}
        other => {
            return Err(Error::new(format!(
                "video: Options.Transcode.Storage {:?}: want {:?} or {:?}",
                other, STORAGE_DISK, STORAGE_MEMORY
            )))
        }
    }
    if o.max_concurrent < 0 {
        return Err(Error::new(format!(
            "video: Options.Transcode.MaxConcurrent {} is negative",
            o.max_concurrent
        )));
    }
    if o.cache_bytes < 0 {
        return Err(Error::new(format!(
            "video: Options.Transcode.CacheBytes {} is negative",
            o.cache_bytes
        )));
    }
    if o.max_ahead < 0 {
        return Err(Error::new(format!(
            "video: Options.Transcode.MaxAhead {} is negative",
            o.max_ahead
        )));
    }
    if o.threads < 0 {
        return Err(Error::new(format!(
            "video: Options.Transcode.Threads {} is negative",
            o.threads
        )));
    }
    validate_hw_settings(&HWSettings {
        accel: o.hw_accel.clone(),
        device: o.hw_device.clone(),
        decode: o.hw_decode.clone(),
        max_sessions: o.hw_max_sessions,
        prefer: o.hw_prefer.clone(),
    })?;
    if !o.preset.is_empty() && !x264_presets().contains(&o.preset.as_str()) {
        return Err(Error::new(format!(
            "video: Options.Transcode.Preset {:?} is not an x264 preset",
            o.preset
        )));
    }
    Ok(())
}

fn index_store_dialect(d: &IndexDialect) -> Result<crate::database::Dialect> {
    match d {
        IndexDialect::Sqlite => Ok(crate::database::Dialect::SQLite),
        IndexDialect::Postgres => Ok(crate::database::Dialect::Postgres),
        IndexDialect::Other(value) => Err(Error::new(format!(
            "video: Options.IndexDialect is required when IndexDB is set (got {:?})",
            value
        ))),
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        return (*text).to_string();
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text.clone();
    }
    "panic".into()
}

/// A cloneable HTTP handler over one Engine.
#[derive(Clone)]
pub struct Handler {
    engine: Arc<httpx::Engine>,
}
impl Handler {
    /// Serve one request: the whole answer, with HEAD, Range and conditional
    /// requests done. It fires [`Hooks::on_request`] and writes the request
    /// line.
    ///
    /// This call blocks: it reads the file, and a transcoded segment waits up to
    /// 30 s for the encoder. An async server must run it on its blocking pool.
    ///
    /// The server cancels [`Request::context`](httpx::Request::context) when the
    /// client goes away. A transcode wait then ends at once, and so do the
    /// request's own reads. A load that other requests share goes on.
    ///
    /// ```
    /// use vod::api::{Context, Handler, Request};
    /// # fn serve(handler: &Handler) {
    /// let (context, cancel) = Context::background().with_cancel();
    /// let request = Request {
    ///     method: "GET".into(),
    ///     path: "/hls/a.mp4/seg-1-v1-a1.ts".into(),
    ///     ..Default::default()
    /// }
    /// .with_context(context);
    /// // Call `cancel.cancel()` when the client disconnects.
    /// let response = handler.handle(&request);
    /// # let _ = (cancel, response);
    /// # }
    /// ```
    pub fn handle(&self, request: &httpx::Request) -> httpx::Response {
        self.engine.handle_request(request)
    }
}

/// Engine is a running vod instance. It owns the parsed-metadata cache, the
/// source Files it holds, and the HTTP handler.
pub struct Engine {
    engine: Arc<httpx::Engine>,
    close_timeout: Duration,
    transcoder: Arc<TranscoderSlot>,
}

/// What an engine that converts knows about its ffmpeg.
struct Transcoder {
    ffmpeg: ffargs::Info,
    caps: TranscodeCapabilities,
    hw: Arc<HWState>,
}

/// The place of the [`Transcoder`]. It is filled when the engine is built, or
/// later when ffmpeg did not answer in time, or never.
#[derive(Default)]
struct TranscoderSlot {
    ready: OnceLock<Transcoder>,
    /// `Some` while ffmpeg still owes its answer.
    waiting: Mutex<Option<Waiting>>,
    changed: Condvar,
}

struct Waiting {
    stop: CancelFunc,
    thread: Option<JoinHandle<()>>,
    /// The hardware settings that came in the meantime.
    settings: Option<HWSettings>,
}

impl TranscoderSlot {
    /// A poisoned lock keeps its content, unlike `poison::lock_or_reset`:
    /// `close` still has to stop the thread that the content names.
    fn waiting(&self) -> MutexGuard<'_, Option<Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The transcoder, or whether one is still to come. The lock is held for
    /// both, so a transcoder that arrives now is seen as one or the other.
    fn now(&self) -> std::result::Result<&Transcoder, bool> {
        let waiting = self.waiting();
        self.ready.get().ok_or(waiting.is_some())
    }

    fn hw(&self) -> Option<&Arc<HWState>> {
        self.ready.get().map(|t| &t.hw)
    }

    /// Blocks until `until`, or until the wait for ffmpeg ends. Whether ffmpeg
    /// still owes its answer then.
    fn still_waiting_at(&self, until: Instant) -> bool {
        let left = until.saturating_duration_since(Instant::now());
        let (waiting, _) = self
            .changed
            .wait_timeout_while(self.waiting(), left, |waiting| waiting.is_some())
            .unwrap_or_else(PoisonError::into_inner);
        waiting.is_some()
    }

    /// Ends the wait for ffmpeg. No transcoder arrives after it.
    fn stop_waiting(&self) {
        // The lock is free again before the join: the thread takes it too.
        let waiting = self.waiting().take();
        if let Some(waiting) = waiting {
            waiting.stop.cancel();
            self.changed.notify_all();
            if let Some(thread) = waiting.thread {
                let _ = thread.join();
            }
        }
    }
}

/// Ends the wait for ffmpeg when the thread that asks ends, however it ends.
struct WaitEnded<'a>(&'a TranscoderSlot);

impl Drop for WaitEnded<'_> {
    fn drop(&mut self) {
        *self.0.waiting() = None;
        self.0.changed.notify_all();
    }
}

/// How long the engine waits for ffmpeg to say what it can do.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Patience {
    /// For one launch while the engine is built, which holds up the start.
    pub start: Duration,
    /// For one launch in a later attempt, which holds up nobody.
    pub later: Duration,
    /// Before the first later attempt. It doubles up to `longest_pause`.
    pub pause: Duration,
    pub longest_pause: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience {
            start: Duration::from_secs(5),
            later: Duration::from_secs(30),
            pause: Duration::from_secs(5),
            longest_pause: Duration::from_secs(60),
        }
    }
}

impl Engine {
    /// Handler returns the HTTP handler serving the library URL grammar.
    pub fn handler(&self) -> Handler {
        Handler {
            engine: self.engine.clone(),
        }
    }

    /// The underlying engine's request entry point (same as Handler::handle).
    pub fn handle_request(self: &Arc<Self>, request: &httpx::Request) -> httpx::Response {
        self.engine.handle_request(request)
    }

    /// Probe reads id and returns its track list and its Extra (of Matroska and
    /// WebM, and the chapters of MP4), without going through the serving cache: it neither
    /// populates nor evicts a cached asset, and it fires no Hooks event.
    pub fn probe(&self, ctx: &crate::context::Context, id: impl AsRef<[u8]>) -> Result<MediaInfo> {
        let (asset, version, extra) = self.engine.probe_asset_extra(ctx, id, true)?;
        Ok(media_info_from_asset_extra(
            &asset,
            &version,
            extra.as_ref(),
        ))
    }

    /// ReadAttachment returns the payload of attachment `index`, the position
    /// in `MediaInfo.extra.attachments` that Probe reported for id.
    pub fn read_attachment(
        &self,
        ctx: &crate::context::Context,
        id: impl AsRef<[u8]>,
        index: i64,
    ) -> Result<httpx::AttachmentReader> {
        self.engine.read_attachment(ctx, id, index)
    }

    /// Capabilities returns the capability matrix this build advertises: the
    /// package-level matrix plus, on an engine with transcoding enabled, the
    /// transcode rows and the Transcode section.
    pub fn capabilities(&self) -> Capabilities {
        let mut caps = capability_matrix();
        let Transcoder { caps: own, hw, .. } = match self.transcoder.now() {
            Ok(transcoder) => transcoder,
            Err(pending) => {
                caps.transcode_pending = pending;
                return caps;
            }
        };
        let extra = hw.codecs();
        caps.entries.extend(transcode_entries(&extra));
        sort_capability_entries(&mut caps.entries);
        let mut section = own.clone();
        section.video_codecs.extend(extra);
        let tone_map = self.tone_mapping();
        section.hdr = tone_map.hdr;
        section.dolby_vision = tone_map.dolby_vision;
        section.hwaccel = hw.active();
        section.hw_backends = hw.report();
        caps.transcode = Some(section);
        caps
    }

    fn tone_mapping(&self) -> ToneMapping {
        let hw = self.transcoder.hw();
        ToneMapping {
            hdr: hw.is_some_and(|hw| hw.tone_map_any()),
            dolby_vision: hw.is_some_and(|hw| hw.dovi_tone_map_any()),
        }
    }

    /// CanServe reports whether t can serve info, the same answer as the
    /// package-level `can_serve`. While the answer depends on what this ffmpeg
    /// can do and the test of that still runs, it is an error that
    /// [`untested_part`] knows: see [`Engine::wait_tested`].
    pub fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict> {
        if let Some(part) = self.untested_for(info, target) {
            return Err(session::not_tested(part));
        }
        self.check_codec(target)?;
        self.check_encoder(info, target)?;
        let mut verdict = can_serve_with(
            info,
            target,
            self.transcoder.ready.get().is_some(),
            self.tone_mapping(),
            self.transcoder.ready.get().map(|t| &t.ffmpeg),
        )?;
        if verdict.ok {
            verdict.speed = self.expected_speed(info, target);
        }
        Ok(verdict)
    }

    /// Waits until `part` of the ffmpeg test has finished, at most until
    /// `until`; whether it has. The test begins when ffmpeg has said what it
    /// can do. An engine without ffmpeg has nothing to test.
    pub fn wait_tested(&self, part: FfmpegTest, until: Instant) -> bool {
        if self.transcoder.still_waiting_at(until) {
            return false;
        }
        self.transcoder
            .hw()
            .is_none_or(|hw| hw.wait_tested(part, until))
    }

    /// The part of the ffmpeg test that the verdict on `target` still needs.
    fn untested_for(&self, info: &MediaInfo, target: &Target) -> Option<FfmpegTest> {
        let (Some(hw), Some(wanted)) = (self.transcoder.hw(), &target.transcode) else {
            return None;
        };
        hw.untested_for(source_track(info, target).is_some_and(|t| tone_mapped(t, wanted)))
    }

    /// How fast the video conversion `target` asks for is expected to run now.
    fn expected_speed(&self, info: &MediaInfo, target: &Target) -> Speed {
        let (Some(wanted), Some(track), Some(transcode)) = (
            &target.transcode,
            source_track(info, target),
            self.engine.transcode.get(),
        ) else {
            return Speed::Unknown;
        };
        let Some(video) = &track.video else {
            return Speed::Unknown;
        };
        let key = session::StreamKey {
            id: info.id.clone(),
            spec: spec::Spec {
                video_codec: wanted.video_codec.clone(),
                max_height: wanted.max_height,
                max_bitrate_bps: wanted.max_bitrate_bps,
                burn_subtitle: wanted.burn_subtitle,
            },
            burn_pos: if wanted.burn_subtitle > 0 { 0 } else { -1 },
            src_width: video.width,
            src_height: video.height,
            src_codec: track.codec_name.clone(),
            fps: video.frame_rate,
            segment_ms: self.engine.segment_conf.segment_duration,
            hdr: tone_mapped(track, wanted),
            dovi: video.hdr == "dolby_vision",
            ..Default::default()
        };
        transcode.manager.expected_speed(&key)
    }

    /// Location returns the relative path of the manifest for id and t, the
    /// same answer as the package-level `location`.
    pub fn location(&self, id: impl AsRef<[u8]>, target: &Target) -> Result<String> {
        self.check_codec(target)?;
        location(id.as_ref(), target)
    }

    /// Invalidate drops the cached metadata and held File for id.
    pub fn invalidate(&self, id: impl AsRef<[u8]>) {
        self.engine.invalidate(id.as_ref());
    }

    /// Release stops the transcode runs that `viewer` used and nobody else
    /// uses: call it when that viewer stopped watching, with the name its
    /// requests carried ([`Request::viewer`]). Returns how many runs it
    /// stopped.
    pub fn release(&self, viewer: &str) -> usize {
        self.engine.release(viewer)
    }

    /// SetHardware changes the hardware settings of a running engine. While
    /// ffmpeg still owes its answer they are kept for the transcoder to come.
    pub fn set_hardware(&self, settings: &HWSettings) -> Result<()> {
        // Under the lock, so that a transcoder that arrives now gets them.
        let mut waiting = self.transcoder.waiting();
        if let Some(waiting) = waiting.as_mut() {
            validate_hw_settings(settings)?;
            waiting.settings = Some(settings.clone());
            return Ok(());
        }
        drop(waiting);
        let Some(hw) = self.transcoder.hw() else {
            return Err(ERR_TRANSCODE_OFF.clone());
        };
        validate_hw_settings(settings)?;
        hw.configure(settings);
        Ok(())
    }

    /// Close stops serving: it refuses new loads, waits for in-flight leases
    /// and background index writes, and closes their Files.
    ///
    /// A cache/index timeout (`ERR_CLOSE_TIMEOUT`) is reported before the
    /// transcode manager's own error.
    pub fn close(&self) -> Result<()> {
        self.transcoder.stop_waiting();
        if let Some(hw) = self.transcoder.hw() {
            hw.close();
        }
        match close_error(self.engine.close_report(Some(self.close_timeout))) {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// The running segment cache, for the close-order test.
    #[cfg(test)]
    pub(crate) fn transcode_segments(&self) -> Option<Arc<store::Cache>> {
        self.engine.transcode.get().map(|t| t.cache.clone())
    }

    /// Whether ffmpeg still owes its answer.
    #[cfg(test)]
    pub(crate) fn asks_ffmpeg(&self) -> bool {
        self.transcoder.waiting().is_some()
    }

    /// Leaves the lock of the wait poisoned.
    #[cfg(test)]
    pub(crate) fn break_the_lock(&self) {
        let slot = self.transcoder.clone();
        let broken = std::thread::spawn(move || {
            let _held = slot.waiting();
            panic!("while the lock is held");
        });
        assert!(broken.join().is_err());
    }

    /// The hardware mode and session limit the next conversion goes by.
    #[cfg(test)]
    pub(crate) fn hardware_mode(&self) -> Option<(String, i64)> {
        let input = self.transcoder.hw()?.policy_base();
        Some((input.mode, input.max_sessions))
    }

    /// Whether the handler converts.
    #[cfg(test)]
    pub(crate) fn handler_converts(&self) -> bool {
        self.engine.transcode_enabled()
    }

    /// The session manager's running count, for the close-order test.
    #[cfg(test)]
    pub(crate) fn transcode_running(&self) -> i64 {
        self.engine
            .transcode
            .get()
            .map_or(0, |t| t.manager.running())
    }

    /// Refuses a codec without a software encoder for a stream the hardware
    /// would not take now: its sessions are in use, it failed lately, or the
    /// picture is too large. The caller then asks for H.264, which has one.
    fn check_encoder(&self, info: &MediaInfo, target: &Target) -> Result<()> {
        let (Some(transcode), Some(runtime)) = (&target.transcode, self.engine.transcode.get())
        else {
            return Ok(());
        };
        let picture = source_track(info, target).and_then(|t| t.video.as_ref());
        let (width, height) = picture.map_or((0, 0), |v| (v.width, v.height));
        if !spec::fmp4_only(&transcode.video_codec)
            || runtime
                .manager
                .encodes(&transcode.video_codec, width, height)
        {
            return Ok(());
        }
        Err(Error::wrap(
            format!(
                "{}: the hardware encoder for {} is not free",
                crate::verr::ERR_UNSUPPORTED_FORMAT.message(),
                transcode.video_codec
            ),
            &crate::verr::ERR_UNSUPPORTED_FORMAT,
        ))
    }

    /// checkCodec refuses a HEVC or AV1 transcode the hardware cannot encode:
    /// these codecs have no software encoder (backlog B8 P7).
    fn check_codec(&self, target: &Target) -> Result<()> {
        let Some(transcode) = &target.transcode else {
            return Ok(());
        };
        if !spec::fmp4_only(&transcode.video_codec) {
            return Ok(());
        }
        let codecs = self.transcoder.hw().map_or_else(Vec::new, |hw| hw.codecs());
        if codecs.contains(&transcode.video_codec) {
            return Ok(());
        }
        Err(Error::wrap(
            format!(
                "{}: no hardware encoder for {}",
                crate::verr::ERR_UNSUPPORTED_FORMAT.message(),
                transcode.video_codec
            ),
            &crate::verr::ERR_UNSUPPORTED_FORMAT,
        ))
    }
}

/// An engine dropped without `close` still ends its wait for ffmpeg.
impl Drop for Engine {
    fn drop(&mut self) {
        self.transcoder.stop_waiting();
    }
}

/// The video track `target` selects.
fn source_track<'a>(info: &'a MediaInfo, target: &Target) -> Option<&'a Track> {
    let index = pick_track(info, TRACK_VIDEO, target.video);
    info.tracks.get(usize::try_from(index).ok()?)
}

/// Whether the conversion `wanted` of `track` turns HDR into SDR.
fn tone_mapped(track: &Track, wanted: &TranscodeSpec) -> bool {
    let hdr = track.video.as_ref().is_some_and(|v| !v.hdr.is_empty());
    hdr && !spec::keeps_hdr(&wanted.video_codec)
}

/// New builds an Engine over the configured Source (or a DirSource over the
/// content root).
///
/// An ffmpeg that cannot convert is an error. One that does not answer in time
/// is not: the engine then serves without conversion, asks again in the
/// background and converts from the first answer on.
pub fn new(opts: Options) -> Result<Engine> {
    new_with(opts, Patience::default())
}

pub(crate) fn new_with(opts: Options, patience: Patience) -> Result<Engine> {
    if !opts.root.is_empty() && opts.source.is_some() {
        return Err(Error::new(
            "video: exactly one of Options.Root or Options.Source must be set",
        ));
    }
    if opts.root.is_empty() && opts.source.is_none() {
        return Err(Error::new(
            "video: exactly one of Options.Root or Options.Source must be set",
        ));
    }
    validate_transcode(&opts.transcode)?;
    let source: Arc<dyn Source> = if !opts.root.is_empty() {
        let absolute = std::path::absolute(&opts.root).map_err(|error| {
            Error::new(format!(
                "video: resolve content root {:?}: {error}",
                opts.root
            ))
        })?;
        let metadata = std::fs::metadata(&absolute)
            .map_err(|error| Error::new(format!("video: content root {absolute:?}: {error}")))?;
        if !metadata.is_dir() {
            return Err(Error::new(format!(
                "video: content root {absolute:?} is not a directory"
            )));
        }
        Arc::new(crate::source::DirSource::new(
            absolute.to_string_lossy().into_owned(),
        ))
    } else {
        opts.source.clone().unwrap()
    };

    let mut engine = httpx::Engine::new(source, opts.segment_duration_ms).map_err(|error| {
        Error::wrap(
            format!("video: invalid segment configuration: {error}"),
            &error,
        )
    })?;
    engine.set_ignore_edit_list(opts.ignore_edit_list);
    if let Some(store) = opts.probe_store.clone() {
        engine.set_stored_probe(Arc::new(super::probe::StoredProbes(store)));
    }
    if opts.mkv_cues_min_size > 0 {
        engine.set_mkv_cues_min_size(opts.mkv_cues_min_size);
    }
    match opts.revalidate_after {
        Revalidate::Default => engine.set_revalidate_after(Some(Duration::ZERO)),
        Revalidate::Every => engine.set_revalidate_after(None),
        Revalidate::After(d) => engine.set_revalidate_after(Some(d)),
    }
    let cache_size = if opts.cache_size <= 0 {
        64
    } else {
        opts.cache_size as usize
    };
    engine.set_cache_size(cache_size);
    if opts.cache_bytes > 0 {
        engine.set_cache_bytes(opts.cache_bytes as usize);
    }

    // The dialect is resolved once and shared: the MKV index and the transcode
    // init cache both write into Options.index_db, and both must refuse a
    // missing or unknown dialect rather than guess.
    let mut dialect = None;
    if let Some(db) = &opts.index_db {
        let resolved = index_store_dialect(&opts.index_dialect)?;
        let store = crate::indexstore::Store::new(db.clone())
            .map_err(|error| Error::wrap(format!("video: open index store: {error}"), &error))?;
        engine.set_index_store(Arc::new(store));
        dialect = Some(resolved);
    }

    let logger = Some(opts.logger.clone().unwrap_or_default());
    // The handler and the engine share one logger, so a request is logged once.
    if let Some(logger) = &logger {
        engine.set_logger(logger.clone());
    }
    let hook_logger = logger.clone();
    let hooks = opts.hooks.clone();
    if let Some(on_request) = hooks.on_request {
        let logger = hook_logger.clone();
        engine.set_on_request(Arc::new(move |event| {
            let event = RequestEvent::from_httpx(event);
            let result = catch_unwind(AssertUnwindSafe(|| on_request(&event)));
            if let Err(payload) = result {
                log_hook_panic(logger.as_ref(), "OnRequest", payload);
            }
        }));
    }
    if let Some(on_load) = hooks.on_load {
        let logger = hook_logger.clone();
        engine.set_load_hook(Arc::new(move |event| {
            let event = LoadEvent::from_httpx(event);
            let result = catch_unwind(AssertUnwindSafe(|| on_load(&event)));
            if let Err(payload) = result {
                log_hook_panic(logger.as_ref(), "OnLoad", payload);
            }
        }));
    }
    if let Some(authorizer) = opts.authorizer.clone() {
        engine.set_authorizer(authorizer);
    }

    let engine = Arc::new(engine);
    let transcoder = Arc::new(TranscoderSlot::default());
    if !opts.transcode.ffmpeg_path.is_empty() {
        let parts = TranscoderParts {
            ffmpeg: find_ffmpeg(&opts.transcode)?,
            options: opts.transcode.clone(),
            index_db: opts.index_db.clone(),
            dialect,
            logger,
            on_event: hooks.on_transcode.clone(),
        };
        let built = examine(&Context::background(), &parts.ffmpeg, patience.start)
            .and_then(|info| new_transcode(&parts, info));
        match built {
            Ok((runtime, built)) => {
                engine.set_transcode(runtime);
                let _ = transcoder.ready.set(built);
            }
            Err(error) if error.is(&ffargs::ERR_NO_ANSWER) || error.is(&ERR_BUSY) => {
                ask_later(&engine, &transcoder, parts, patience, &error)?;
            }
            Err(error) => return Err(error),
        }
    }

    let close_timeout = if opts.close_timeout.is_zero() {
        DEFAULT_CLOSE_TIMEOUT
    } else {
        opts.close_timeout
    };
    Ok(Engine {
        engine,
        close_timeout,
        transcoder,
    })
}

fn log_hook_panic(
    logger: Option<&session::Logger>,
    name: &str,
    payload: Box<dyn std::any::Any + Send>,
) {
    if let Some(logger) = logger {
        logger.warn(
            &format!("video: {name} hook panic: {}", panic_message(payload)),
            "",
        );
    }
}

/// What a transcoder is built from, when the engine is built or later.
struct TranscoderParts {
    ffmpeg: String,
    options: TranscodeOptions,
    index_db: Option<Arc<crate::database::Database>>,
    dialect: Option<crate::database::Dialect>,
    logger: Option<session::Logger>,
    on_event: Option<Arc<dyn Fn(&TranscodeEvent) + Send + Sync>>,
}

fn find_ffmpeg(options: &TranscodeOptions) -> Result<String> {
    look_path(&options.ffmpeg_path).ok_or_else(|| {
        Error::new(format!(
            "video: transcode: ffmpeg {:?}: executable file not found in $PATH",
            options.ffmpeg_path
        ))
    })
}

/// What this ffmpeg can do, or why it cannot convert.
fn examine(ctx: &Context, ffmpeg: &str, limit: Duration) -> Result<ffargs::Info> {
    let info = ffargs::detect(ctx, ffmpeg, limit)
        .map_err(|error| Error::wrap(format!("video: transcode: {error}"), &error))?;
    info.require()
        .map_err(|error| Error::wrap(format!("video: transcode: {error}"), &error))?;
    // The static decodable set is what CanServe advertises; a binary without
    // one of those decoders must not silently take transcode Targets it cannot
    // run.
    let missing = missing_transcode_decoders(&info);
    if !missing.is_empty() {
        return Err(Error::new(format!(
            "video: transcode: ffmpeg cannot decode {}, which the capability matrix advertises",
            missing.join(", ")
        )));
    }
    Ok(info)
}

/// Starts the thread that asks ffmpeg again until it answers. `first` is what
/// the first attempt ended with.
fn ask_later(
    engine: &Arc<httpx::Engine>,
    slot: &Arc<TranscoderSlot>,
    parts: TranscoderParts,
    patience: Patience,
    first: &Error,
) -> Result<()> {
    use crate::transcode::log::attr;
    if let Some(logger) = &parts.logger {
        logger.warn(
            "conversion is not ready yet; kownip keeps trying",
            &attr("reason", first.message()),
        );
    }
    let (ctx, stop) = Context::background().with_cancel();
    *slot.waiting() = Some(Waiting {
        stop,
        thread: None,
        settings: None,
    });
    let engine = engine.clone();
    let asking = slot.clone();
    let thread = std::thread::Builder::new()
        .name("vod-ffmpeg-ask".into())
        .spawn(move || {
            let _ended = WaitEnded(&asking);
            keep_asking(&ctx, &engine, &asking, parts, patience);
        })
        .map_err(|error| Error::new(format!("video: transcode: ask ffmpeg later: {error}")))?;
    if let Some(waiting) = slot.waiting().as_mut() {
        waiting.thread = Some(thread);
    }
    Ok(())
}

/// How one later attempt ended.
enum Attempt {
    /// The transcoder is in its place, or nobody wants it any more.
    Done,
    /// ffmpeg cannot convert.
    No(Error),
    /// Something stood in the way that can pass.
    Again(Error),
}

/// Tries until the transcoder is in its place, ffmpeg says no, or the wait
/// ends. Each new reason for another try is logged once.
fn keep_asking(
    ctx: &Context,
    engine: &httpx::Engine,
    slot: &TranscoderSlot,
    mut parts: TranscoderParts,
    patience: Patience,
) {
    use crate::transcode::log::attr;
    let logger = parts.logger.clone();
    let warn = |message: &str, reason: &str| {
        if let Some(logger) = &logger {
            logger.warn(message, &attr("reason", reason));
        }
    };
    let mut pause = patience.pause;
    let mut last = String::new();
    while slot.still_waiting_at(Instant::now() + pause) {
        let attempt = catch_unwind(AssertUnwindSafe(|| {
            attempt(ctx, engine, slot, &mut parts, patience.later)
        }));
        let error = match attempt {
            Ok(Attempt::Done) => return,
            Ok(Attempt::No(error)) => {
                return warn("transcoding disabled", error.message());
            }
            Ok(Attempt::Again(error)) => error,
            Err(payload) => Error::new(format!("panic: {}", panic_message(payload))),
        };
        if error.message() != last {
            last = error.message().to_string();
            warn("conversion is still not ready; kownip keeps trying", &last);
        }
        pause = (pause * 2).min(patience.longest_pause);
    }
}

/// Asks ffmpeg once, and builds the transcoder when it can convert. The build
/// uses the hardware settings that came in the meantime from its first step,
/// because the hardware probe tries the backends those settings name.
fn attempt(
    ctx: &Context,
    engine: &httpx::Engine,
    slot: &TranscoderSlot,
    parts: &mut TranscoderParts,
    limit: Duration,
) -> Attempt {
    let info = match examine(ctx, &parts.ffmpeg, limit) {
        Ok(info) => info,
        Err(error) if error.is(&ffargs::ERR_NO_ANSWER) => return Attempt::Again(error),
        Err(error) => return Attempt::No(error),
    };
    loop {
        let settings = (slot.waiting().as_ref()).and_then(|waiting| waiting.settings.clone());
        if let Some(settings) = &settings {
            parts.options.set_hardware(settings);
        }
        let (runtime, built) = match new_transcode(parts, info.clone()) {
            Ok(built) => built,
            Err(error) => return Attempt::Again(error),
        };
        // The lock makes this and `stop_waiting` exclude each other: the
        // engine either closes this transcoder or never gets it.
        let mut waiting = slot.waiting();
        let wanted = waiting.as_ref().map(|waiting| &waiting.settings);
        if wanted == Some(&settings) {
            // The handler converts before the capabilities say so.
            engine.set_transcode(runtime);
            let _ = slot.ready.set(built);
            *waiting = None;
            return Attempt::Done;
        }
        let closed = wanted.is_none();
        drop(waiting);
        built.hw.close();
        let _ = runtime.close(&Context::background());
        if closed {
            return Attempt::Done;
        }
        // The settings changed during the build: build with the new ones.
    }
}

/// Builds the transcode stack for an ffmpeg that can convert: the init cache,
/// the loopback listener ffmpeg reads and uploads through, the segment cache,
/// the hardware probe and the session Manager. It fails rather than start half
/// a stack.
fn new_transcode(
    parts: &TranscoderParts,
    info: ffargs::Info,
) -> Result<(httpx::TranscodeRuntime, Transcoder)> {
    let TranscoderParts {
        ffmpeg: path,
        options,
        index_db,
        dialect,
        logger,
        on_event,
    } = parts;
    let loop_server = Arc::new(loopback::Server::new_with_logger(
        logger.clone().unwrap_or_default(),
    )?);
    let inits = new_init_cache(index_db.as_ref(), *dialect, logger.as_ref()).inspect_err(|_| {
        let _ = loop_server.close();
    })?;
    let storage = if options.storage.is_empty() {
        STORAGE_DISK.to_string()
    } else {
        options.storage.clone()
    };
    let work_dir = if storage == STORAGE_DISK && options.work_dir.is_empty() {
        std::env::temp_dir()
            .join(DEFAULT_TRANSCODE_DIR)
            .to_string_lossy()
            .into_owned()
    } else {
        options.work_dir.clone()
    };
    let cache = store::Cache::new(store::Config {
        storage: storage.clone(),
        work_dir: std::path::PathBuf::from(&work_dir),
        cache_bytes: options.cache_bytes,
        logger: logger.clone(),
        ..Default::default()
    })
    .map_err(|error| {
        let _ = loop_server.close();
        Error::wrap(format!("video: transcode: {error}"), &error)
    })?;
    let cache = Arc::new(cache);
    let machine = Arc::new(Machine::default());
    // Without a database, or on a processor that is not known, each start of
    // the server measures anew.
    let pace_store = (index_db.clone().zip(hw::HostFs::default().cpu()))
        .map(|(db, cpu)| PaceStore::new(db, &cpu, &info.version));
    let hw = new_hw_state(
        &options.hw_accel,
        &options.hw_prefer,
        &options.hw_device,
        options.hw_max_sessions,
        hw::Config {
            ffmpeg: path.clone(),
            preset: options.preset.clone(),
            threads: options.threads,
            ..Default::default()
        },
        info.clone(),
        machine.clone(),
        pace_store,
        logger.clone(),
    );
    hw.set_decode(options.hw_decode == "on");

    let on_event = on_event.clone().map(|hook| {
        Arc::new(move |event: &session::Event| {
            let public = transcode_event_from_session(event);
            let _ = catch_unwind(AssertUnwindSafe(|| hook(&public)));
        }) as Arc<dyn Fn(&session::Event) + Send + Sync>
    });
    let hw_for_policy = hw.clone();
    let hw_for_wait = hw.clone();
    let manager = session::Manager::new(session::Config {
        ffmpeg: path.clone(),
        cache: Some(cache.clone()),
        inits: Some(inits),
        ffmpeg_version: info.version.clone(),
        max_concurrent: options.max_concurrent,
        idle_timeout: options.idle_timeout,
        segment_timeout: options.segment_timeout,
        max_ahead: options.max_ahead,
        threads: options.threads,
        preset: options.preset.clone(),
        policy: Some(Arc::new(policy::choose)),
        policy_base: Some(Arc::new(move || hw_for_policy.policy_base())),
        wait_tested: Some(Arc::new(move |tone_mapped, max| {
            let until = Instant::now() + max;
            while let Some(part) = hw_for_wait.untested_for(tone_mapped) {
                if !hw_for_wait.wait_tested(part, until) {
                    return Some(part);
                }
            }
            None
        })),
        starter: Some(crate::transcode::proc::exec_starter()),
        loopback: Some(loop_server.clone() as Arc<dyn session::Registrar>),
        machine: Some(machine),
        logger: logger.clone(),
        on_event,
        ..Default::default()
    });
    let manager = match manager {
        Ok(manager) => manager,
        Err(error) => {
            hw.close();
            let _ = cache.close();
            let _ = loop_server.close();
            return Err(Error::wrap(format!("video: transcode: {error}"), &error));
        }
    };
    if let Some(logger) = logger {
        use crate::transcode::log::{attr, attr_int};
        logger.info(
            "transcode enabled",
            &format!(
                "{} {} {} {}",
                attr("ffmpeg", &info.version),
                attr("storage", &storage),
                attr("dir", &work_dir),
                attr_int("max_concurrent", options.max_concurrent)
            ),
        );
    }
    let runtime = httpx::TranscodeRuntime {
        manager,
        loopback: loop_server,
        cache,
    };
    let caps = transcode_capabilities_for(&info);
    let built = Transcoder {
        ffmpeg: info,
        caps,
        hw,
    };
    Ok((runtime, built))
}

/// newInitCache builds the transcode init cache: the memory tier always, the
/// database tier only when Options.index_db is set.
pub(crate) fn new_init_cache(
    db: Option<&Arc<crate::database::Database>>,
    dialect: Option<crate::database::Dialect>,
    logger: Option<&session::Logger>,
) -> Result<Arc<dyn initcache::Store>> {
    let memory: Arc<dyn initcache::Store> = Arc::new(initcache::Memory::new(0));
    let Some(db) = db else {
        if let Some(logger) = logger {
            logger.info(
                "transcode init cache",
                &crate::transcode::log::attr("tier", "memory"),
            );
        }
        return Ok(memory);
    };
    let sql = initcache_sql::Sql::new(
        db.clone(),
        initcache_sql::Config {
            logger: logger.cloned(),
            ..Default::default()
        },
    )
    .map_err(|error| {
        Error::wrap(
            format!("video: transcode: open init cache: {error}"),
            &error,
        )
    })?;
    let dialect = dialect.unwrap_or(crate::database::Dialect::SQLite);
    if let Some(logger) = logger {
        let name = match dialect {
            crate::database::Dialect::SQLite => "sqlite",
            crate::database::Dialect::Postgres => "postgres",
        };
        logger.info(
            "transcode init cache",
            &crate::transcode::log::attr("tier", &format!("memory+{name}")),
        );
    }
    Ok(Arc::new(initcache::Tiered::with_logger(
        Some(memory),
        Some(Arc::new(sql)),
        logger.cloned(),
    )))
}

/// transcodeEventFromSession converts the session event to the public DTO.
pub(crate) fn transcode_event_from_session(event: &session::Event) -> TranscodeEvent {
    TranscodeEvent {
        kind: event.kind.clone(),
        id: event.id.clone(),
        stream: event.stream.clone(),
        encoder: event.encoder.clone(),
        run_id: event.run_id,
        spec: TranscodeSpec {
            video_codec: event.spec.video_codec.clone(),
            max_height: event.spec.max_height,
            max_bitrate_bps: event.spec.max_bitrate_bps,
            burn_subtitle: event.spec.burn_subtitle,
        },
        start_segment: event.start_segment,
        segments: event.segments,
        reason: event.reason.clone(),
        duration: event.duration,
        err: event.err.clone(),
        running: event.running,
    }
}

pub(crate) fn look_path(name: &str) -> Option<String> {
    if name.contains('/') {
        return std::path::Path::new(name)
            .is_file()
            .then(|| name.to_string());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .map(|candidate| candidate.to_string_lossy().into_owned())
}

/// The capability matrix of this build without an engine.
pub fn capability_matrix_public() -> Capabilities {
    let _ = CAPABILITIES_VERSION;
    capability_matrix()
}

/// Checks a transcode Target's input rules without a MediaInfo (Location and
/// CanServe share them).
pub fn validate_target(target: &Target) -> Result<()> {
    check_transcode_target(target)
}
