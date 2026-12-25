//! The display facts a playback session keeps about a movie or episode. Port of
//! `internal/playback/start/facts.go`.

use moss_vodengine::{
    transcode_codec_name, MediaInfo, Track, TranscodeSpec, TRACK_AUDIO, TRACK_VIDEO,
};

/// Describes a video track of the source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoFacts {
    /// The codec name.
    pub codec: String,
    /// The picture width.
    pub width: i64,
    /// The picture height.
    pub height: i64,
}

/// Describes the chosen audio track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioFacts {
    /// The codec name.
    pub codec: String,
    /// The channel count.
    pub channels: i64,
    /// The language.
    pub language: String,
}

/// Describes what a transcode produces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputFacts {
    /// The output video codec.
    pub video_codec: String,
    /// The height cap in effect.
    pub max_height: i64,
    /// The bitrate cap in effect.
    pub bitrate_bps: i64,
}

/// Describes the source video track with the given per-type number, or `None`
/// when there is no such track.
pub fn video_facts(info: &MediaInfo, number: i64) -> Option<VideoFacts> {
    let track = find_track(info, TRACK_VIDEO, number)?;
    let mut facts = VideoFacts {
        codec: track.codec_name.clone(),
        ..VideoFacts::default()
    };
    if let Some(video) = &track.video {
        facts.width = video.width;
        facts.height = video.height;
    }
    Some(facts)
}

/// Describes the chosen audio track, or `None` when there is none. A transcode
/// with no audio carries number 0, which finds no track.
pub fn audio_facts(info: &MediaInfo, number: i64) -> Option<AudioFacts> {
    let track = find_track(info, TRACK_AUDIO, number)?;
    let mut facts = AudioFacts {
        codec: track.codec_name.clone(),
        language: track.language.clone(),
        ..AudioFacts::default()
    };
    if let Some(audio) = &track.audio {
        facts.channels = audio.channels;
    }
    Some(facts)
}

/// Describes what a transcode produces. `max_height` is the cap in effect: the
/// requested one, or the source height when none was asked, and never above the
/// source because vod does not upscale. `bitrate_bps` is the requested cap only;
/// the engine's default is not exposed here, so it stays 0.
pub fn output_facts(
    spec: Option<&TranscodeSpec>,
    video: Option<&VideoFacts>,
) -> Option<OutputFacts> {
    let spec = spec?;
    let mut height = 0;
    if let Some(video) = video {
        height = video.height;
    }
    if spec.max_height > 0 && (height == 0 || spec.max_height < height) {
        height = spec.max_height;
    }
    Some(OutputFacts {
        video_codec: transcode_codec_name(&spec.video_codec).to_string(),
        max_height: height,
        bitrate_bps: spec.max_bitrate_bps as i64,
    })
}

/// Returns the track of the type with the given per-type number, or `None` when
/// no track has it.
pub fn find_track<'a>(info: &'a MediaInfo, track_type: &str, number: i64) -> Option<&'a Track> {
    info.tracks
        .iter()
        .find(|track| track.track_type == track_type && track.number == number)
}
