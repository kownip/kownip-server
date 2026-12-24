//! What a client says about its decoders beyond the codec names: per video
//! codec the profiles, the highest level, the deepest bit depth and the HDR
//! formats it decodes, per audio codec the most channels, and a bitrate cap.
//! Selection checks the selected tracks against them and transcodes a track
//! that exceeds one, naming the limit.
//!
//! The facts come from the probe: profile, level and bit depth from the track's
//! RFC 6381 string (`avc1.640028`, `hvc1.2.4.L153.90`, `av01.0.08M.10`,
//! `vp09.02.10.10`), HDR from [`moss_vodengine::VideoInfo::hdr`]. A fact the
//! probe does not give is taken to fit, as a missing picture size is.
//!
//! Dolby Vision with a compatible base layer (profiles 7 and 8) is that layer's
//! format to the probe and here: every HDR10, HLG or SDR decoder shows it.
//! `dolby_vision` is a picture without one (profile 5), which any other decoder
//! shows in purple and green. So it is the one format a client has to claim: a
//! profile that says nothing about it does not get it.

use serde::{Deserialize, Serialize};

use moss_vodengine::{Track, TRACK_AUDIO, TRACK_VIDEO};

use super::{codec_family, Error, MAX_LIST_LEN};

/// The HDR formats a limit may list, in the probe's names.
pub const HDR_FORMATS: [&str; 3] = ["hdr10", "hlg", DOLBY_VISION];
/// Dolby Vision without a compatible base layer.
pub const DOLBY_VISION: &str = "dolby_vision";

/// The limits of one video decoder. A zero or empty field states no limit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoLimit {
    /// The codec the limit is for, in any spelling the profile's codec lists
    /// take ("hevc", "hvc1", "h265").
    pub codec: String,
    /// The profiles the decoder takes: `h264`: baseline, main, high, high10,
    /// high422, high444; `hevc`: main, main10, rext; `av1`: main, high,
    /// professional; `vp9`: 0 to 3. Empty: any.
    pub profiles: Vec<String>,
    /// The highest level, times ten (5.1 is 51). For HEVC this is the level
    /// itself, not the RFC 6381 `L153` value. Zero: any.
    pub max_level: i64,
    /// The deepest bit depth (8, 10, 12). Zero: any.
    pub max_bit_depth: i64,
    /// The HDR formats the decoder shows ("hdr10", "hlg", "dolby_vision").
    /// Absent: any except `dolby_vision`, which must be listed. Empty: SDR only.
    pub hdr: Option<Vec<String>>,
}

/// The limits of one audio decoder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioLimit {
    /// The codec the limit is for.
    pub codec: String,
    /// The most channels it outputs (2 for stereo, 6 for 5.1). Zero: any.
    pub max_channels: i64,
}

/// The transcode reason of a video outside its codec's `profiles`.
pub const TRANSCODE_REASON_CODEC_PROFILE: &str = "codec_profile";
/// The transcode reason of a video above its codec's `max_level`.
pub const TRANSCODE_REASON_CODEC_LEVEL: &str = "codec_level";
/// The transcode reason of a video deeper than its codec's `max_bit_depth`.
pub const TRANSCODE_REASON_BIT_DEPTH: &str = "bit_depth";
/// The transcode reason of an HDR format outside its codec's `hdr`.
pub const TRANSCODE_REASON_HDR: &str = "hdr";
/// The transcode reason of a file over the profile's `max_bitrate_bps`.
pub const TRANSCODE_REASON_BITRATE: &str = "bitrate";
/// The transcode reason of audio with more channels than its codec's
/// `max_channels`.
pub const TRANSCODE_REASON_AUDIO_CHANNELS: &str = "audio_channels";

/// The decoder facts of a video track, read from its RFC 6381 string. `None`
/// is a fact the string does not carry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VideoDetail {
    pub(crate) profile: Option<String>,
    pub(crate) level: Option<i64>,
    pub(crate) bit_depth: Option<i64>,
}

/// Reads profile, level (times ten) and bit depth from a track's RFC 6381
/// codec string. Unknown parts stay `None`.
pub(crate) fn video_detail(codec: &str) -> VideoDetail {
    let s = codec.trim().to_lowercase();
    let mut parts = s.split('.');
    let head = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match head {
        "avc1" | "avc3" => avc_detail(rest.first().copied().unwrap_or_default()),
        "hvc1" | "hev1" => hevc_detail(&rest),
        "av01" => av1_detail(&rest),
        "vp09" => vp9_detail(&rest),
        _ => VideoDetail::default(),
    }
}

/// `avc1.PPCCLL`: profile_idc, constraint flags and level_idc, in hex.
fn avc_detail(hex: &str) -> VideoDetail {
    if hex.len() != 6 {
        return VideoDetail::default();
    }
    let byte = |at: usize| i64::from_str_radix(&hex[at..at + 2], 16).ok();
    let profile_idc = byte(0);
    let (profile, bit_depth) = match profile_idc {
        Some(66) => (Some("baseline"), Some(8)),
        Some(77) => (Some("main"), Some(8)),
        Some(88) => (Some("extended"), Some(8)),
        Some(100) => (Some("high"), Some(8)),
        Some(110) => (Some("high10"), Some(10)),
        Some(122) => (Some("high422"), None),
        Some(244) => (Some("high444"), None),
        _ => (None, None),
    };
    VideoDetail {
        profile: profile.map(str::to_string),
        level: byte(4),
        bit_depth,
    }
}

/// `hvc1.<space><profile_idc>.<compat>.<tier><level>.<constraints>`: the level
/// is 30 times the level number (`L153` is 5.1).
fn hevc_detail(rest: &[&str]) -> VideoDetail {
    let profile_idc = rest
        .first()
        .map(|p| p.trim_start_matches(['a', 'b', 'c']))
        .and_then(|p| p.parse::<i64>().ok());
    let (profile, bit_depth) = match profile_idc {
        Some(1) => (Some("main"), Some(8)),
        Some(2) => (Some("main10"), Some(10)),
        Some(3) => (Some("mainstill"), Some(8)),
        Some(4) => (Some("rext"), None),
        _ => (None, None),
    };
    let level = rest
        .get(2)
        .and_then(|tier| tier.strip_prefix(['l', 'h']))
        .and_then(|value| value.parse::<i64>().ok())
        .map(|value| value / 3);
    VideoDetail {
        profile: profile.map(str::to_string),
        level,
        bit_depth,
    }
}

/// `av01.<profile>.<level><tier>.<bit depth>`: the level index maps to
/// `2 + idx / 4` `.` `idx % 4`.
fn av1_detail(rest: &[&str]) -> VideoDetail {
    let profile = match rest.first().copied() {
        Some("0") => Some("main"),
        Some("1") => Some("high"),
        Some("2") => Some("professional"),
        _ => None,
    };
    let level = rest
        .get(1)
        .map(|value| value.trim_end_matches(['m', 'h']))
        .and_then(|value| value.parse::<i64>().ok())
        .map(|idx| (2 + idx / 4) * 10 + idx % 4);
    VideoDetail {
        profile: profile.map(str::to_string),
        level,
        bit_depth: rest.get(2).and_then(|value| value.parse::<i64>().ok()),
    }
}

/// `vp09.<profile>.<level>.<bit depth>`: the level is already times ten.
fn vp9_detail(rest: &[&str]) -> VideoDetail {
    let number = |at: usize| rest.get(at).and_then(|value| value.parse::<i64>().ok());
    VideoDetail {
        profile: number(0).map(|p| p.to_string()),
        level: number(1),
        bit_depth: number(2),
    }
}

/// The limit the profile states for a track's codec, if any.
fn limit_for<'a, L>(
    track: &Track,
    limits: &'a [L],
    codec_of: impl Fn(&L) -> &str,
) -> Option<&'a L> {
    let family = track_family(track);
    if family.is_empty() {
        return None;
    }
    limits
        .iter()
        .find(|limit| codec_family(codec_of(limit)) == family)
}

/// The short codec name of a track, from either of its spellings.
fn track_family(track: &Track) -> &'static str {
    let family = codec_family(&track.codec_name);
    if !family.is_empty() {
        return family;
    }
    codec_family(&track.codec)
}

/// Whether `formats` names `format`.
fn lists(formats: &[String], format: &str) -> bool {
    formats
        .iter()
        .any(|listed| listed.trim().eq_ignore_ascii_case(format))
}

/// Whether only a Dolby Vision decoder shows the track's picture right.
pub(crate) fn needs_dolby_vision(track: &Track) -> bool {
    track
        .video
        .as_ref()
        .is_some_and(|video| video.hdr.trim() == DOLBY_VISION)
}

/// The first video limit `track` exceeds, as its transcode reason; `None` when
/// it fits. A profile that states no limit for its codec takes everything but
/// a picture that needs a Dolby Vision decoder.
pub(crate) fn video_misfit(track: &Track, limits: &[VideoLimit]) -> Option<&'static str> {
    if track.track_type != TRACK_VIDEO {
        return None;
    }
    let limit = limit_for(track, limits, |limit| limit.codec.as_str());
    if needs_dolby_vision(track)
        && !limit
            .and_then(|limit| limit.hdr.as_ref())
            .is_some_and(|formats| lists(formats, DOLBY_VISION))
    {
        return Some(TRANSCODE_REASON_HDR);
    }
    let limit = limit?;
    let detail = video_detail(&track.codec);
    if let Some(profile) = &detail.profile {
        if !limit.profiles.is_empty()
            && !limit
                .profiles
                .iter()
                .any(|allowed| allowed.trim().eq_ignore_ascii_case(profile))
        {
            return Some(TRANSCODE_REASON_CODEC_PROFILE);
        }
    }
    if let Some(level) = detail.level {
        if limit.max_level > 0 && level > limit.max_level {
            return Some(TRANSCODE_REASON_CODEC_LEVEL);
        }
    }
    if let Some(depth) = detail.bit_depth {
        if limit.max_bit_depth > 0 && depth > limit.max_bit_depth {
            return Some(TRANSCODE_REASON_BIT_DEPTH);
        }
    }
    if let (Some(allowed), Some(video)) = (&limit.hdr, &track.video) {
        let hdr = video.hdr.trim();
        if !hdr.is_empty() && !lists(allowed, hdr) {
            return Some(TRANSCODE_REASON_HDR);
        }
    }
    None
}

/// Whether an audio track has more channels than its codec's limit.
pub(crate) fn audio_misfit(track: &Track, limits: &[AudioLimit]) -> Option<&'static str> {
    if track.track_type != TRACK_AUDIO {
        return None;
    }
    let limit = limit_for(track, limits, |limit| limit.codec.as_str())?;
    let channels = track
        .audio
        .as_ref()
        .map(|audio| audio.channels)
        .unwrap_or(0);
    if limit.max_channels > 0 && channels > limit.max_channels {
        return Some(TRANSCODE_REASON_AUDIO_CHANNELS);
    }
    None
}

/// The most channels the profile lets `codec` carry; 0 is no limit.
pub(crate) fn max_channels(limits: &[AudioLimit], codec: &str) -> i64 {
    let family = codec_family(codec);
    limits
        .iter()
        .find(|limit| codec_family(&limit.codec) == family)
        .map(|limit| limit.max_channels)
        .unwrap_or(0)
}

/// Checks the limits for values no real client sends.
pub(crate) fn validate(
    video: &[VideoLimit],
    audio: &[AudioLimit],
    max_bitrate_bps: i64,
) -> Result<(), Error> {
    let invalid = |detail: String| Err(Error::Invalid(format!("selection: profile: {detail}")));
    if video.len() > MAX_LIST_LEN || audio.len() > MAX_LIST_LEN {
        return invalid(format!("limit list longer than {MAX_LIST_LEN} entries"));
    }
    if max_bitrate_bps < 0 {
        return invalid("max_bitrate_bps must not be negative".to_string());
    }
    for limit in video {
        if codec_family(&limit.codec).is_empty() {
            return invalid(format!("unknown video limit codec {:?}", limit.codec));
        }
        if limit.profiles.len() > MAX_LIST_LEN {
            return invalid(format!("profile list longer than {MAX_LIST_LEN} entries"));
        }
        if !(0..=99).contains(&limit.max_level) {
            return invalid(format!(
                "max_level {} is not a level times ten",
                limit.max_level
            ));
        }
        if !(0..=16).contains(&limit.max_bit_depth) {
            return invalid(format!(
                "max_bit_depth {} is implausible",
                limit.max_bit_depth
            ));
        }
        for format in limit.hdr.iter().flatten() {
            if !HDR_FORMATS.contains(&format.trim().to_lowercase().as_str()) {
                return invalid(format!("unknown HDR format {format:?}"));
            }
        }
    }
    for limit in audio {
        if codec_family(&limit.codec).is_empty() {
            return invalid(format!("unknown audio limit codec {:?}", limit.codec));
        }
        if !(0..=32).contains(&limit.max_channels) {
            return invalid(format!(
                "max_channels {} is implausible",
                limit.max_channels
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
