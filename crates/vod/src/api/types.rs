//! Public DTOs (docs/api.md §3-§5).
//!
//! These are flat structs, deliberately not re-exports of `crate::media`: the
//! media server stores their JSON, so its shape is a contract of its own.
//! Enumerations (`Protocol`, `Packager`, `Mode`, `Reason`, `TrackType`) are
//! strings so an unknown value survives a round trip.
use crate::source::Id;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// MediaInfo is one probed media item: container facts plus the track list a
/// library page needs, keyed to the content version it was read from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaInfo {
    /// JSON replaces bytes that are not UTF-8. Use `id.as_bytes()` when the
    /// exact name matters.
    pub id: Id,
    /// "mp4", "matroska", "webm", "webvtt".
    pub container: String,
    /// `File.Version()` at probe time.
    pub version: String,
    pub size_bytes: i64,
    pub duration_ms: u64,
    /// 0 when unknown.
    pub bitrate_bps: u64,
    pub tracks: Vec<Track>,
    /// Matroska and WebM only (never None there); None for MP4 and WebVTT.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
}

/// Track is one elementary stream. Tracks are addressed by `number`, not by a
/// container id: `number` is the per-type 1-based ordinal the URL grammar and
/// Target use (v1, a2), while `index` is the position in `MediaInfo.tracks`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub index: i64,
    pub number: i64,
    #[serde(rename = "type")]
    pub track_type: String,
    /// RFC 6381, e.g. "avc1.640028"; empty for subtitles.
    pub codec: String,
    pub codec_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub default: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub forced: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subtitle_format: String,
    pub duration_ms: u64,
    /// Where the track's last frame starts, exactly: a video or audio track's
    /// end as the encoder sees it, which a transcode counts its segments from
    /// (`duration_ms` can end past a segment boundary that no frame reaches).
    /// Absent for a subtitle track, and in a probe stored before it was
    /// measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_frame_start: Option<LastFrameStart>,
    pub bitrate_bps: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioInfo>,
}

/// [`Track::last_frame_start`]. JSON: `"none"`, or
/// `{"at": {"ticks": 15917, "timescale": 1000}}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastFrameStart {
    /// The track has no frame.
    #[serde(rename = "none")]
    NoFrames,
    /// The frame that presents last starts `ticks / timescale` seconds into
    /// the source's own timeline (what a decoder reads; for Matroska the
    /// block's timestamp, for MP4 its composition time after the edit list).
    At { ticks: i64, timescale: u32 },
}

fn is_false(b: &bool) -> bool {
    !*b
}

pub const TRACK_VIDEO: &str = "video";
pub const TRACK_AUDIO: &str = "audio";
pub const TRACK_SUBTITLE: &str = "subtitle";

/// VideoInfo is the video-specific half of a Track. The zero value means
/// "unknown"; `frame_rate` is 0 for a variable or unknown rate.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoInfo {
    pub width: i64,
    pub height: i64,
    pub frame_rate: f64,
    /// What a decoder has to show: "" (SDR) | "hdr10" | "hlg" |
    /// "dolby_vision". Dolby Vision with a compatible base layer is that
    /// layer's format here; "dolby_vision" is a picture that is right on a
    /// Dolby Vision decoder only (profile 5).
    pub hdr: String,
    /// The Dolby Vision configuration, of any profile. Absent for a video
    /// without one, and in a probe stored before Matroska's was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dolby_vision: Option<DolbyVision>,
}

/// The Dolby Vision configuration of a video track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DolbyVision {
    pub profile: i64,
    pub level: i64,
    /// What the base layer is to other decoders: 0 none, 1 HDR10, 2 SDR,
    /// 4 HLG, 6 HDR10 (Ultra HD Blu-ray).
    pub compatibility_id: i64,
    /// The stream carries the metadata, an enhancement layer, a base layer.
    pub rpu: bool,
    pub el: bool,
    pub bl: bool,
}

/// AudioInfo is the audio-specific half of a Track.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioInfo {
    pub channels: i64,
    pub sample_rate: i64,
    /// "mono", "stereo", "5.1", ...
    pub layout: String,
}

/// Extra is the container metadata beyond the tracks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extra {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub muxing_app: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub writing_app: String,
    /// Info DateUTC, RFC 3339; empty if absent.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date_utc: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Tag>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

/// Tag is one Matroska Tag.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tag {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_type: String,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub target_type_value: i64,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub track_number: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<SimpleTag>,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// SimpleTag is one name/value pair of a Tag.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimpleTag {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(skip_serializing_if = "is_false")]
    pub default: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<SimpleTag>,
}

/// Chapter is one ChapterAtom; times are milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chapter {
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub edition: i64,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub uid: u64,
    pub start_ms: u64,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub end_ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Chapter>,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// Attachment is one attached file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attachment {
    pub index: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mime_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub size_bytes: i64,
    pub offset: i64,
}

pub const PROTOCOL_HLS: &str = "hls";
pub const PROTOCOL_DASH: &str = "dash";

pub const PACKAGER_MPEGTS: &str = "mpegts";
pub const PACKAGER_FMP4: &str = "fmp4";
pub const PACKAGER_WEBM: &str = "webm";

pub const MODE_REMUX: &str = "remux";
pub const MODE_TRANSCODE: &str = "transcode";

/// Target is one way to serve an item: a protocol and packager, plus the track
/// selection the media server made from MediaInfo before requesting the stream.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub protocol: String,
    pub packager: String,
    /// 0 = default video track.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub video: i64,
    /// 0 = default audio track.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub audio: i64,
    /// 0 = no subtitle selected (none is the default).
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub subtitle: i64,
    #[serde(skip_serializing_if = "is_false")]
    pub only_selected: bool,
    /// The manifest lists every subtitle track the route can serve, and
    /// `subtitle`, when set, is the default one. For clients whose native
    /// player shows the stream's own subtitles: the viewer's pick is there
    /// whatever was selected when the stream started.
    #[serde(skip_serializing_if = "is_false")]
    pub all_subtitles: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcode: Option<TranscodeSpec>,
    /// With `transcode` too, the audio is a rendition of its own beside the
    /// converted video; without it, `transcode` mixes the audio to stereo AAC
    /// in the same segments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_transcode: Option<AudioTranscodeSpec>,
}

impl Target {
    pub fn new(protocol: &str, packager: &str) -> Target {
        Target {
            protocol: protocol.into(),
            packager: packager.into(),
            ..Default::default()
        }
    }

    /// Whether the target re-encodes the selected audio: a converted video
    /// takes it along unless `audio_transcode` asks for a copy.
    pub fn converts_audio(&self) -> bool {
        match &self.audio_transcode {
            Some(audio) => !audio.to_spec().is_copy(),
            None => self.transcode.is_some(),
        }
    }
}

/// AudioTranscodeSpec asks for one audio track converted to another codec.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioTranscodeSpec {
    /// "aac" or "eac3"; or "copy", beside `Target::transcode`: the source track
    /// as it is, with 0 channels and 0 bitrate.
    pub codec: String,
    /// 1 to 6 minor units; 6 keeps 5.1.
    pub channels: i64,
    pub bitrate_bps: u64,
}

impl AudioTranscodeSpec {
    /// The internal spec, which owns the rules and the URL token.
    pub fn to_spec(&self) -> crate::transcode::spec::AudioSpec {
        crate::transcode::spec::AudioSpec {
            codec: self.codec.clone(),
            channels: self.channels,
            bitrate_bps: self.bitrate_bps,
        }
    }
}

/// TranscodeSpec asks for a re-encoded stream instead of a remux.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscodeSpec {
    /// "h264", or a codec a hardware encoder passed its probe for: "hevc",
    /// "hevc10" (Main 10, keeps an HDR source's format) or "av1".
    pub video_codec: String,
    /// 0 keeps the source height.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub max_height: i64,
    /// 0 picks the default for the output height.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub max_bitrate_bps: u64,
    /// Track.Number of an image-based subtitle to draw into the picture.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub burn_subtitle: i64,
}

impl TranscodeSpec {
    /// The internal spec, which owns the rules and the URL token.
    pub fn to_spec(&self) -> crate::transcode::spec::Spec {
        crate::transcode::spec::Spec {
            video_codec: self.video_codec.clone(),
            max_height: self.max_height,
            max_bitrate_bps: self.max_bitrate_bps,
            burn_subtitle: self.burn_subtitle,
        }
    }
}

/// Verdict answers whether (and how) a Target can serve an item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Verdict {
    pub ok: bool,
    /// Meaningful only if `ok`.
    pub mode: String,
    /// One per MediaInfo track.
    pub tracks: Vec<TrackVerdict>,
    /// For a video transcode: how fast it is expected to run now.
    #[serde(skip_serializing_if = "Speed::is_unknown")]
    pub speed: Speed,
}

/// How fast a video transcode is expected to run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    /// Nothing says it. A hardware encoder is not measured before it runs.
    #[default]
    Unknown,
    /// A software conversion, and the test that says it still runs
    /// ([`FfmpegTest::Pace`]).
    Measuring,
    /// A software conversion that nothing measured.
    NotMeasured,
    /// This many times faster than real time.
    Times(f64),
    /// No faster than this: the host was too slow to be measured to the end.
    AtMost(f64),
}

impl Speed {
    fn is_unknown(&self) -> bool {
        *self == Speed::Unknown
    }
}

/// The parts of the test an engine runs on its ffmpeg in the background after
/// it was built, in the order they finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FfmpegTest {
    /// Which encoders work, and for which codecs.
    Encoders,
    /// Which chains convert HDR to SDR.
    ToneMaps,
    /// What a software conversion costs.
    Pace,
}

/// TrackVerdict says whether one track would appear in the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackVerdict {
    pub index: i64,
    pub served: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(skip_serializing_if = "is_false")]
    pub burn_in: bool,
}

pub const REASON_CODEC_UNSUPPORTED_FOR_TARGET: &str = "codec_unsupported_for_target";
pub const REASON_NO_AV_TRACKS: &str = "no_av_tracks";
pub const REASON_SUBTITLE_ONLY: &str = "subtitle_only";
pub const REASON_SUBTITLE_IMAGE_BASED: &str = "subtitle_image_based";
pub const REASON_CONTAINER_UNSUPPORTED: &str = "container_unsupported";
pub const REASON_TRANSCODE_UNAVAILABLE: &str = "transcode_unavailable";
pub const REASON_HDR_UNSUPPORTED: &str = "hdr_tonemap_unsupported";
pub const REASON_BURN_IN_UNSUPPORTED: &str = "burn_in_unsupported";
pub const REASON_NOT_SELECTED: &str = "not_selected";

/// Capabilities advertises the (Target, codec) pairs this build can serve.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// Bumped when the matrix changes.
    pub version: i64,
    pub entries: Vec<CapabilityEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcode: Option<TranscodeCapabilities>,
    /// `transcode` is absent only for now: the engine still waits for its
    /// ffmpeg to say what it can do.
    #[serde(skip_serializing_if = "is_false")]
    pub transcode_pending: bool,
}

/// TranscodeCapabilities says which transcodes this engine can run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscodeCapabilities {
    pub targets: Vec<Target>,
    pub video_codecs: Vec<String>,
    pub audio_codecs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub audio_only: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub audio_inputs: Vec<String>,
    pub burn_in: Vec<String>,
    pub max_height: i64,
    /// HDR10 and HLG are converted to SDR.
    pub hdr: bool,
    /// So is Dolby Vision without a compatible base layer (profile 5).
    pub dolby_vision: bool,
    /// The backend new streams use; "" = software.
    pub hwaccel: String,
    /// The hardware probe report; empty until the background probe finished.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hw_backends: Vec<HWBackendStatus>,
    /// Version line, for diagnostics.
    pub ffmpeg: String,
}

/// CapabilityEntry is one row of the capability matrix.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapabilityEntry {
    pub target: Target,
    pub codec: String,
    pub mode: String,
}

/// HWBackendStatus is one row of the hardware report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HWBackendStatus {
    #[serde(rename = "Name")]
    pub name: String,
    /// The device that was tried, such as a render node; empty for a
    /// backend's default device.
    #[serde(rename = "Device")]
    pub device: String,
    #[serde(rename = "Usable")]
    pub usable: bool,
    /// Failure class when not usable, see `hw::REASON_*`.
    #[serde(rename = "Reason")]
    pub reason: String,
    /// stderr tail or note, for the admin.
    #[serde(rename = "Detail")]
    pub detail: String,
    /// Not verified on real hardware by the project.
    #[serde(rename = "Experimental")]
    pub experimental: bool,
    /// Output codecs that passed.
    #[serde(rename = "Codecs")]
    pub codecs: Vec<String>,
    /// Video seconds per wall second at 1080p.
    #[serde(rename = "Speed")]
    pub speed: f64,
    /// Seconds to the first segment.
    #[serde(rename = "FirstSegment")]
    pub first_segment: f64,
    /// Grid only reachable with a fixed GOP.
    #[serde(rename = "FixedGOP")]
    pub fixed_gop: bool,
}

/// Authorizer runs on every request the handler serves, including segments,
/// Range and HEAD. Return an error to refuse: ERR_UNAUTHORIZED => 401,
/// ERR_FORBIDDEN => 403, ERR_NOT_FOUND => 404, anything else => 500.
pub type Authorizer =
    Arc<dyn Fn(&crate::httpx::AuthorizerRequest, &Id) -> crate::error::Result<()> + Send + Sync>;

/// Hooks report what vod did, for logging, metrics and later debugging.
///
/// Called synchronously after the work finished (after the response is written
/// for `on_request`). A panic in a hook is recovered by the engine and never
/// fails a request.
#[derive(Clone, Default)]
pub struct Hooks {
    pub on_request: Option<Arc<dyn Fn(&RequestEvent) + Send + Sync>>,
    /// For a load that saves an index this runs on the engine's one index
    /// writer thread. It must return quickly and must not call the engine: a
    /// load from here can wait for this same thread, and so does `close`.
    pub on_load: Option<Arc<dyn Fn(&LoadEvent) + Send + Sync>>,
    pub on_transcode: Option<Arc<dyn Fn(&TranscodeEvent) + Send + Sync>>,
}

impl Hooks {
    /// request delivers `e` to `on_request`, recovering a panic (the zero value
    /// and a panicking hook both stay safe).
    pub fn request(&self, event: RequestEvent) {
        if let Some(hook) = &self.on_request {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(&event)));
        }
    }
    /// load delivers `e` to `on_load`, with the same recovery contract.
    pub fn load(&self, event: LoadEvent) {
        if let Some(hook) = &self.on_load {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(&event)));
        }
    }
    /// transcode delivers `e` to `on_transcode`, with the same recovery.
    pub fn transcode(&self, event: TranscodeEvent) {
        if let Some(hook) = &self.on_transcode {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(&event)));
        }
    }
}

/// TranscodeEvent reports the life of one ffmpeg run.
#[derive(Clone, Debug, Default)]
pub struct TranscodeEvent {
    /// "start" | "end" | "reject".
    pub kind: String,
    pub id: Id,
    /// Opaque stream key (hex).
    pub stream: String,
    /// "start": "" = software, else the hardware backend.
    pub encoder: String,
    pub run_id: u64,
    pub spec: TranscodeSpec,
    /// 1-based segment the run started at.
    pub start_segment: i64,
    /// "end": segments the run finished.
    pub segments: i64,
    /// "end": idle | seek | merged | ahead | evicted | finished | init | error
    /// | closed; "reject": busy.
    pub reason: String,
    /// "end": process lifetime.
    pub duration: Duration,
    pub err: Option<crate::error::Error>,
    /// Runs alive after this event.
    pub running: i64,
}

/// RequestEvent describes one served request.
#[derive(Clone, Debug, Default)]
pub struct RequestEvent {
    pub id: Id,
    /// "master", "index", "iframes", "manifest", "init", "segment",
    /// "fragment", "subtitle", "subtitle_ass", "subtitle_ass_segment",
    /// "subtitle_ass_head", "subtitle_pgs", "subtitle_pgs_segment",
    /// "attachment".
    pub kind: String,
    pub segment: i64,
    pub status: u16,
    pub bytes: i64,
    pub range: bool,
    /// Media time covered by a "segment"/"fragment" response, else 0.
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration: Duration,
    pub err: Option<crate::error::Error>,
}

impl RequestEvent {
    pub fn from_httpx(ev: &crate::httpx::RequestEvent) -> RequestEvent {
        RequestEvent {
            id: ev.id.clone(),
            kind: ev.kind.clone(),
            segment: ev.segment,
            status: ev.status,
            bytes: ev.bytes,
            range: ev.range,
            start_ms: ev.start_ms,
            end_ms: ev.end_ms,
            duration: ev.duration,
            err: ev.err.clone(),
        }
    }
}

/// LoadEvent describes one metadata load; it fires only on a memory miss.
#[derive(Clone, Debug, Default)]
pub struct LoadEvent {
    pub id: Id,
    pub version: String,
    /// "index" (database hit) or "parse" (read from the file).
    pub source: String,
    /// For a Source "parse" of an MKV with an index DB: whether the save
    /// succeeded.
    pub index_saved: bool,
    pub read_at_calls: i64,
    pub bytes_read: i64,
    pub duration: Duration,
    pub err: Option<crate::error::Error>,
}

impl LoadEvent {
    pub fn from_httpx(ev: &crate::httpx::LoadEvent) -> LoadEvent {
        LoadEvent {
            id: ev.id.clone(),
            version: ev.version.clone(),
            source: ev.source.clone(),
            index_saved: ev.index_saved,
            read_at_calls: ev.read_at_calls as i64,
            bytes_read: ev.bytes_read,
            duration: ev.duration,
            err: ev.err.clone(),
        }
    }
}

/// HWSettings are the hardware settings of an engine that is already running.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HWSettings {
    pub accel: String,
    pub device: String,
    pub decode: String,
    pub max_sessions: i64,
    pub prefer: String,
}

pub const HW_ACCEL_NONE: &str = "none";
pub const HW_ACCEL_SMART: &str = "smart";

pub const STORAGE_DISK: &str = "disk";
pub const STORAGE_MEMORY: &str = "memory";

/// IndexDialect selects the SQL flavour of `Options.index_db`. The zero value is
/// invalid, so a forgotten dialect is a construction error rather than a guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexDialect {
    Sqlite,
    Postgres,
    /// Anything unknown.
    Other(String),
}
impl Default for IndexDialect {
    fn default() -> Self {
        IndexDialect::Other(String::new())
    }
}
impl IndexDialect {
    pub fn parse(value: &str) -> IndexDialect {
        match value {
            "sqlite" => IndexDialect::Sqlite,
            "postgres" => IndexDialect::Postgres,
            other => IndexDialect::Other(other.to_string()),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            IndexDialect::Sqlite => "sqlite",
            IndexDialect::Postgres => "postgres",
            IndexDialect::Other(value) => value,
        }
    }
}
