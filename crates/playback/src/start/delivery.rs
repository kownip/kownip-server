//! What a start decided about how the stream is made, for the playback
//! history: the play method, the encoder, tone mapping, the subtitles and the
//! delivered video and audio.

use moss_vodengine::{
    keeps_hdr, transcode_codec_name, MediaInfo, TRACK_AUDIO, TRACK_SUBTITLE, TRACK_VIDEO,
};

use super::facts::{find_track, output_facts, video_facts};
use crate::selection::Selection;

/// The container is repackaged or the audio is converted; the video is copied.
pub const PLAY_DIRECT_STREAM: &str = "direct_stream";
/// The stream is the source's own container and codecs, only cut into
/// segments.
pub const PLAY_DIRECT_PLAY: &str = "direct_play";
/// The video is re-encoded.
pub const PLAY_TRANSCODE: &str = "transcode";

/// No subtitles.
pub const SUBTITLES_NONE: &str = "none";
/// Drawn into the picture.
pub const SUBTITLES_BURNED: &str = "burned";
/// A track the manifest lists, which the player reads from the stream.
pub const SUBTITLES_STREAM: &str = "stream";
/// A document the client fetches beside the stream (a text track's segments,
/// or a PGS track's raw file).
pub const SUBTITLES_FILE: &str = "file";

/// What one start decided about the stream. Zero and empty fields are unknown
/// or do not apply.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delivery {
    /// [`PLAY_DIRECT_PLAY`], [`PLAY_DIRECT_STREAM`] or [`PLAY_TRANSCODE`].
    pub play_method: String,
    /// `hardware` or `software` for a video transcode; empty otherwise.
    pub encoder_kind: String,
    /// The video encoder (`libx264`, `h264_videotoolbox`, ...); empty when the
    /// video is not re-encoded.
    pub encoder: String,
    /// Whether the transcode maps an HDR source down to SDR.
    pub tone_mapped: bool,
    /// One of the `SUBTITLES_*` values.
    pub subtitle_delivery: String,
    /// The format of the burned track; empty unless burned.
    pub burned_subtitle_format: String,
    /// The video codec the player receives.
    pub video_codec: String,
    /// The delivered picture width.
    pub width: i64,
    /// The delivered picture height.
    pub height: i64,
    /// `copy` or `convert`; empty without an audio track.
    pub audio_action: String,
    /// The delivered channel count.
    pub audio_channels: i64,
}

/// The ffmpeg encoder of a backend for an output codec, as vod names it:
/// `libx264` for software (an empty backend), `<codec>_<backend>` for a
/// hardware one.
pub fn encoder_name(backend: &str, codec: &str) -> String {
    if backend.is_empty() {
        "libx264".to_string()
    } else {
        format!("{}_{backend}", transcode_codec_name(codec))
    }
}

/// The delivery of `selection`. `hwaccel` is the backend vod's capabilities
/// name for new transcodes (empty: software). `subtitle_file` says whether the
/// start offers the selected subtitle track as a document of its own.
pub fn delivery(
    info: &MediaInfo,
    selection: &Selection,
    hwaccel: &str,
    subtitle_file: bool,
) -> Delivery {
    let spec = selection.target.transcode.as_ref();
    let audio_spec = selection.target.audio_transcode.as_ref();
    let source = find_track(info, TRACK_VIDEO, selection.video);
    let (src_w, src_h) = source
        .and_then(|t| t.video.as_ref())
        .map_or((0, 0), |v| (v.width, v.height));
    let hdr = source
        .and_then(|t| t.video.as_ref())
        .is_some_and(|v| !v.hdr.is_empty());
    let mut out = Delivery {
        subtitle_delivery: SUBTITLES_NONE.to_string(),
        video_codec: source.map(|t| t.codec_name.clone()).unwrap_or_default(),
        width: src_w,
        height: src_h,
        ..Delivery::default()
    };
    // Direct play sends the file as it is. A remux always puts the streams in
    // a new container, so it is a direct stream even when the audio is copied.
    out.play_method = if selection.mode == crate::selection::MODE_DIRECT {
        PLAY_DIRECT_PLAY
    } else if spec.is_some() {
        PLAY_TRANSCODE
    } else {
        PLAY_DIRECT_STREAM
    }
    .to_string();
    if let Some(spec) = spec {
        out.encoder_kind = if hwaccel.is_empty() {
            "software"
        } else {
            "hardware"
        }
        .to_string();
        out.encoder = encoder_name(hwaccel, &spec.video_codec);
        out.tone_mapped = hdr && !keeps_hdr(&spec.video_codec);
        out.video_codec = transcode_codec_name(&spec.video_codec).to_string();
        let source_facts = video_facts(info, selection.video);
        if let Some(output) = output_facts(Some(spec), source_facts.as_ref()) {
            out.height = output.max_height;
            if src_h > 0 && output.max_height > 0 && output.max_height < src_h {
                // Scaled to the cap, with an even width.
                out.width = (src_w * output.max_height / src_h + 1) / 2 * 2;
            }
        }
        if spec.burn_subtitle != 0 {
            out.subtitle_delivery = SUBTITLES_BURNED.to_string();
            out.burned_subtitle_format = find_track(info, TRACK_SUBTITLE, spec.burn_subtitle)
                .map(|t| t.subtitle_format.clone())
                .unwrap_or_default();
        }
    }
    if out.subtitle_delivery == SUBTITLES_NONE && selection.subtitle != 0 {
        out.subtitle_delivery = if subtitle_file {
            SUBTITLES_FILE
        } else {
            SUBTITLES_STREAM
        }
        .to_string();
    }
    if let Some(audio) = find_track(info, TRACK_AUDIO, selection.audio) {
        let (action, channels) = match audio_spec {
            Some(converted) if selection.target.converts_audio() => ("convert", converted.channels),
            // A video transcode without an audio spec makes stereo AAC.
            None if spec.is_some() => ("convert", 2),
            _ => ("copy", audio.audio.as_ref().map_or(0, |a| a.channels)),
        };
        out.audio_action = action.to_string();
        out.audio_channels = channels;
    }
    out
}
