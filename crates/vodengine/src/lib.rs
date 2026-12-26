//! The boundary between moss and the vod packaging engine: the [`Engine`]
//! trait moss codes against, vod's public types re-exported under this module's
//! name, and the adapter that runs vod off the async runtime.
//!
//! Port of `internal/vodengine`. Go's `*vod.Engine` satisfies the interface
//! directly; the Rust vod engine is synchronous, so [`adapter::VodAdapter`]
//! wraps it and every call runs in [`tokio::task::spawn_blocking`] (handoff
//! O4). The canned engine the tests use lives under `src/mock/`.
//!
//! No other moss crate depends on `vod`, so this crate is the one place a vod
//! API change lands. [`storage`] is where media bytes come from.
#![deny(unsafe_code)]

pub mod adapter;
pub mod indexdb;
pub mod storage;

#[cfg(test)]
mod tests;

use std::any::Any;
use std::time::Instant;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

// --- vod's public types, re-exported -----------------------------------
//
// Go aliases them (`type MediaInfo = vod.MediaInfo`) so moss code keeps writing
// `vodengine.MediaInfo` and an alias cannot drift from vod. The same holds
// here: these are `pub use`s, not copies.

/// The real manifest path for a target, for tests whose fake engine answers
/// with the URL vod would build.
#[cfg(any(test, feature = "testing"))]
pub use vod::api::location;

/// vod's own rules for what a target serves and what a transcode puts out,
/// for tests that check playback selection against the real engine
/// (`.agents/skills/verify-stream-negotiation`).
#[cfg(any(test, feature = "testing"))]
pub mod real {
    pub use vod::api::{
        can_serve_with, capability_matrix, pick_track, sort_capability_entries,
        transcode_capabilities_for, transcode_entries, ToneMapping,
    };
    pub use vod::transcode::ffargs::Info as FfmpegInfo;
    pub use vod::transcode::session::not_tested;
    pub use vod::transcode::spec::{codecs_attr, default_bitrate, level, output_size};
}
pub use vod::api::{subtitle_location, SubtitleLocation, SUBTITLE_SEGMENT_INDEX};
pub use vod::api::{
    untested_part, Attachment, AudioInfo, AudioTranscodeSpec, Authorizer, Capabilities,
    CapabilityEntry, DolbyVision, Extra, FfmpegTest, HWBackendStatus, HWSettings, Hooks,
    IndexDialect, LoadEvent, MediaInfo, RequestEvent, Speed, Target, Track, TrackVerdict,
    TranscodeCapabilities, TranscodeEvent, TranscodeOptions, TranscodeSpec, Verdict, VideoInfo,
};
pub use vod::context::Context;
pub use vod::error::{Error, Result};
pub use vod::httpx::{attachment_mime, MAX_ATTACHMENT_BYTES};
pub use vod::source::{File, Id, Source};
pub use vod::transcode::hw::REASON_TESTING;
pub use vod::transcode::spec::{
    codec_name as transcode_codec_name, codecs_attr as transcode_codecs, keeps_hdr,
    output_size as transcode_size, HEVC10 as TRANSCODE_HEVC10,
};

/// Go's named string type for a track's `type` field. Rust models it as a
/// `String`; the constants below are the values, exactly as vod spells them.
pub type TrackType = String;
/// Go's named string type for a protocol. See [`PROTOCOL_HLS`].
pub type Protocol = String;
/// Go's named string type for a packager. See [`PACKAGER_FMP4`].
pub type Packager = String;
/// Go's named string type for a serving mode. See [`MODE_REMUX`].
pub type Mode = String;
/// Go's named string type for a track verdict's reason. See [`REASON_NOT_SELECTED`].
pub type Reason = String;

// Track types.
/// A video track.
pub const TRACK_VIDEO: &str = vod::api::TRACK_VIDEO;
/// An audio track.
pub const TRACK_AUDIO: &str = vod::api::TRACK_AUDIO;
/// A subtitle track.
pub const TRACK_SUBTITLE: &str = vod::api::TRACK_SUBTITLE;

// Protocols and packagers.
/// HLS.
pub const PROTOCOL_HLS: &str = vod::api::PROTOCOL_HLS;
/// DASH.
pub const PROTOCOL_DASH: &str = vod::api::PROTOCOL_DASH;
/// MPEG-TS segments.
pub const PACKAGER_MPEGTS: &str = vod::api::PACKAGER_MPEGTS;
/// fMP4 segments.
pub const PACKAGER_FMP4: &str = vod::api::PACKAGER_FMP4;
/// WebM segments.
pub const PACKAGER_WEBM: &str = vod::api::PACKAGER_WEBM;

// Modes.
/// Nothing is re-encoded.
pub const MODE_REMUX: &str = vod::api::MODE_REMUX;
/// The stream is re-encoded.
pub const MODE_TRANSCODE: &str = vod::api::MODE_TRANSCODE;

// Verdict reasons.
/// The codec cannot be carried by this target.
pub const REASON_CODEC_UNSUPPORTED_FOR_TARGET: &str = vod::api::REASON_CODEC_UNSUPPORTED_FOR_TARGET;
/// The item has no audio or video track.
pub const REASON_NO_AV_TRACKS: &str = vod::api::REASON_NO_AV_TRACKS;
/// The item has tracks, but only subtitles.
pub const REASON_SUBTITLE_ONLY: &str = vod::api::REASON_SUBTITLE_ONLY;
/// Image-based subtitles are not carried by a remux.
pub const REASON_SUBTITLE_IMAGE_BASED: &str = vod::api::REASON_SUBTITLE_IMAGE_BASED;
/// The container cannot be served at all.
pub const REASON_CONTAINER_UNSUPPORTED: &str = vod::api::REASON_CONTAINER_UNSUPPORTED;
/// Transcoding is off.
pub const REASON_TRANSCODE_UNAVAILABLE: &str = vod::api::REASON_TRANSCODE_UNAVAILABLE;
/// HDR cannot be carried by this target.
pub const REASON_HDR_UNSUPPORTED: &str = vod::api::REASON_HDR_UNSUPPORTED;
/// The subtitle cannot be burnt in.
pub const REASON_BURN_IN_UNSUPPORTED: &str = vod::api::REASON_BURN_IN_UNSUPPORTED;
/// The track was not selected.
pub const REASON_NOT_SELECTED: &str = vod::api::REASON_NOT_SELECTED;

/// How far before a seek target a client fetches the segmented subtitles
/// (`seg-K-tN.ass`, `seg-K-tN.vtt`): a segment holds the cues that start in
/// it, so a cue still on screen at the target started up to this much earlier.
pub const SUBTITLE_LOOKBACK_MS: u64 = vod::api::SUBTITLE_LOOKBACK_MS;

// The error values are vod's own, so `Error::is` matches across the boundary
// exactly as Go's `errors.Is` does.
/// The request is signed in but not allowed.
pub use vod::api::ERR_FORBIDDEN;
/// The item or route does not exist.
pub use vod::api::ERR_NOT_FOUND;
/// Transcoding is turned off.
pub use vod::api::ERR_TRANSCODE_OFF;
/// The film cannot be converted, now or later (a 502's
/// [`VodResponse::status_error`]).
pub use vod::transcode::session::ERR_REFUSED as ERR_CONVERSION_REFUSED;
/// The request is not signed in.
pub use vod::api::ERR_UNAUTHORIZED;
/// The target names a codec vod cannot serve.
pub use vod::api::ERR_UNSUPPORTED_CODEC;
/// The target names a protocol/packager vod cannot serve.
pub use vod::api::ERR_UNSUPPORTED_FORMAT;
/// The request's context was canceled.
pub use vod::error::CONTEXT_CANCELED;

/// vod's request and response values: what [`Engine::serve`] takes and returns.
/// Re-exported so moss never names vod's internal `httpx` module.
pub use vod::api::{Headers, Request as VodRequest, Response as VodResponse};

/// The vod contract moss depends on (Go's `vodengine.Engine`).
///
/// Every operation is async and runs off the async runtime: moss calls vod from
/// request handlers and task workers that must never block a runtime thread
/// (O4). The stub answers immediately; the adapter moves the call into
/// `spawn_blocking`.
#[async_trait]
pub trait Engine: Send + Sync {
    /// Serves `/<hls|hlsfmp4|dash>/<id>/<artifact>`, **no** prefix: mount it
    /// with the prefix stripped.
    async fn serve(&self, request: VodRequest) -> VodResponse;

    /// Ingest: the container facts and track list of `id`; never cached by
    /// vod; warms vod's Matroska index. `cancel` ends a probe in flight.
    async fn probe(&self, id: &str, cancel: &CancellationToken) -> Result<MediaInfo>;

    /// The capability matrix this build advertises.
    async fn capabilities(&self) -> Capabilities;

    /// Whether `target` can serve `info`, and which tracks would appear.
    async fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict>;

    /// The relative path of the manifest, e.g. `"hls/9f3a/master.m3u8"`; the
    /// caller prepends mount/origin and signs it.
    async fn location(&self, id: &str, target: &Target) -> Result<String>;

    /// Runs `task` against the synchronous engine view on **one**
    /// `spawn_blocking` (O31), so a caller's whole conversation with the engine
    /// — a playback start's capabilities, verdicts and location — costs one hop
    /// instead of one per call. The task must not await anything: it runs on a
    /// blocking thread. Use [`run_on_engine`] rather than building a task by
    /// hand.
    async fn with_engine(&self, task: EngineTask) -> Result<TaskOutput>;

    /// Drops what vod cached for `id`; call when a file changes, is replaced
    /// or is deleted.
    async fn invalidate(&self, id: &str);

    /// Stops the transcode runs that `viewer` used and nobody else uses; call
    /// when a viewer stopped watching, with the name its requests carried
    /// ([`VodRequest::viewer`]). A run with a request in flight ends with that
    /// request.
    async fn release(&self, viewer: &str);

    /// Changes the hardware settings of a running engine.
    async fn set_hardware(&self, settings: &HWSettings) -> Result<()>;

    /// Stops serving and closes held files.
    async fn close(&self) -> Result<()>;
}

/// The synchronous half of the engine: the calls a playback start makes, with
/// no async boundary.
///
/// A `&dyn SyncEngine` only exists inside [`Engine::with_engine`]'s task, and is
/// valid only on that blocking thread. Everywhere else an engine is called
/// through [`Engine`]'s async methods, which keep the call off the runtime
/// (O4). An engine implements the three calls here once and its async methods
/// delegate to them.
pub trait SyncEngine: Send + Sync {
    /// The capability matrix this build advertises.
    fn capabilities(&self) -> Capabilities;

    /// Whether `target` can serve `info`, and which tracks would appear.
    /// An error that [`untested_part`] knows when that is not known yet.
    fn can_serve(&self, info: &MediaInfo, target: &Target) -> Result<Verdict>;

    /// Waits until `part` of the test the engine runs on its ffmpeg has
    /// finished, at most until `until`; whether it has. An engine that tests
    /// nothing knows every answer.
    fn wait_tested(&self, _part: FfmpegTest, _until: Instant) -> bool {
        true
    }

    /// The relative path of the manifest for `id`.
    fn location(&self, id: &str, target: &Target) -> Result<String>;
}

/// What an [`EngineTask`] hands back, erased so [`Engine`] stays object-safe.
pub type TaskOutput = Box<dyn Any + Send>;

/// One task for [`Engine::with_engine`]. It is boxed for the same reason: the
/// trait is stored as `dyn Engine`, so its method cannot be generic.
pub type EngineTask = Box<dyn FnOnce(&dyn SyncEngine) -> TaskOutput + Send + 'static>;

/// Runs `f` against `engine`'s synchronous view on one blocking thread
/// (handoff O31).
///
/// This is the generic front of [`Engine::with_engine`]: the trait method erases
/// the task's type to stay object-safe, and this puts the caller's own type
/// back.
pub async fn run_on_engine<R, F>(engine: &dyn Engine, f: F) -> Result<R>
where
    R: Send + 'static,
    F: FnOnce(&dyn SyncEngine) -> R + Send + 'static,
{
    let output = engine
        .with_engine(Box::new(move |sync| Box::new(f(sync)) as TaskOutput))
        .await?;
    // The engine ran the task it was given, so the erased output is that task's
    // own return type.
    Ok(*output
        .downcast::<R>()
        .expect("with_engine returns its task's own output type"))
}

/// The item id as a string, which is what Go's `string(Id)` produced: the raw
/// bytes when they are UTF-8, and the lossy text otherwise.
pub fn id_text(id: &Id) -> String {
    id.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| String::from_utf8_lossy(id.as_bytes()).into_owned())
}

/// Answers an [`Engine`] call on an engine reference.
///
/// Go's code holds `vodengine.Engine` values; Rust needs `&dyn Engine` in the
/// trait objects moss stores, so this is the shared shape of the few places
/// that would otherwise repeat `Arc<dyn Engine>` plumbing.
pub type Shared = std::sync::Arc<dyn Engine>;
