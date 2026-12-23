//! Probing a video file on demand: the [`Prober`] trait, which the playback
//! start and Watch Party call and the scanner implements, the longest a scan's
//! probe may run, and which stored probes are out of date.
//!
//! A stored probe carries the version of the prober that wrote it
//! ([`PROBE_VERSION`], in the media info's JSON). When the prober learns to
//! read something it missed before, the files it may have got wrong
//! ([`stale`]) are probed again when a person plays them. Nothing reads them
//! all again: for an on-demand file every probe costs downloads.

use async_trait::async_trait;
use moss_platform::timestamp::Duration;

use crate::VideoFile;
use moss_vodengine::{MediaInfo, VideoInfo, TRACK_VIDEO};
use serde::Deserialize;

/// How long the scan's probe task may run.
pub const PROBE_TIMEOUT: Duration = Duration(5 * moss_platform::timestamp::MINUTE.0);

/// The version a probe is stored with. 1: the prober reads the Dolby Vision
/// configuration of Matroska and MP4 files. Raise it when the prober reads
/// something new, and say in [`stale`] which files that matters for.
pub const PROBE_VERSION: u64 = 1;

/// The key of the version in the stored media info.
const VERSION_KEY: &str = "probe_version";

/// The media info of a probe as it is stored in `video_files.media_info`.
pub fn stored_media_info(info: &MediaInfo) -> serde_json::Result<String> {
    let mut value = serde_json::to_value(info)?;
    value[VERSION_KEY] = PROBE_VERSION.into();
    serde_json::to_string(&value)
}

/// Whether the file has probe data that can be used and trusted. A file
/// without it is probed when it is played.
pub fn current(file: &VideoFile) -> bool {
    probed(file) && !stale(file)
}

/// Whether the file has usable probe data. `media_info` is stored as JSON, so a
/// JSON null and a zero `probed_at` both mean "not probed".
pub fn probed(file: &VideoFile) -> bool {
    if file.probed_at.is_zero() {
        return false;
    }
    let raw = file.media_info.trim();
    !raw.is_empty() && raw != "null"
}

/// Whether an older prober may have got the file wrong. Version 0 did not see
/// Dolby Vision, which only a 10-bit HEVC or AV1 video can need a special
/// decoder for; every other file is right as it is.
pub fn stale(file: &VideoFile) -> bool {
    #[derive(Deserialize)]
    struct Version {
        #[serde(default)]
        probe_version: u64,
    }
    let version = serde_json::from_str::<Version>(&file.media_info);
    if version.is_ok_and(|v| v.probe_version >= PROBE_VERSION) {
        return false;
    }
    let Ok(info) = serde_json::from_str::<MediaInfo>(&file.media_info) else {
        return false;
    };
    info.tracks
        .iter()
        .any(|t| t.track_type == TRACK_VIDEO && may_be_dolby_vision(&t.codec))
}

/// Whether an RFC 6381 string is of a 10-bit HEVC or AV1 video.
fn may_be_dolby_vision(codec: &str) -> bool {
    let codec = codec.to_ascii_lowercase();
    let mut parts = codec.split('.');
    match parts.next() {
        Some("hvc1" | "hev1") => parts
            .next()
            .is_some_and(|profile| profile.trim_start_matches(['a', 'b', 'c']) == "2"),
        Some("dvh1" | "dvhe") => true,
        Some("av01") => parts.nth(2) == Some("10"),
        _ => false,
    }
}

/// The value of `tracks.hdr_format` for a video. Dolby Vision with a compatible
/// base layer is stored with that layer's format: `dolby_vision_hdr10`,
/// `dolby_vision_hlg` or `dolby_vision_sdr`.
pub fn hdr_format(video: &VideoInfo) -> String {
    match (video.dolby_vision.is_some(), video.hdr.as_str()) {
        (false, hdr) => hdr.to_string(),
        (true, DOLBY_VISION) => DOLBY_VISION.to_string(),
        (true, "") => format!("{DOLBY_VISION}_sdr"),
        (true, base) => format!("{DOLBY_VISION}_{base}"),
    }
}

/// The stored HDR format as the API names it: Dolby Vision of any profile is
/// `dolby_vision`.
pub(crate) fn api_hdr_format(stored: &str) -> &str {
    match stored.starts_with(DOLBY_VISION) {
        true => DOLBY_VISION,
        false => stored,
    }
}

/// The format of a Dolby Vision video's base layer (`hdr10`, `hlg` or `sdr`);
/// empty without a compatible one and for any other video.
pub(crate) fn hdr_base(stored: &str) -> &str {
    let base = stored.strip_prefix(DOLBY_VISION);
    base.and_then(|b| b.strip_prefix('_')).unwrap_or_default()
}

const DOLBY_VISION: &str = "dolby_vision";

/// Probes a file right away and returns the saved row. The start uses it for a
/// file the scan has not probed yet, or whose probe is [`stale`]. A returned file with no probe result means
/// the file changed or went away meanwhile.
#[async_trait]
pub trait Prober: Send + Sync {
    /// Probes one file.
    async fn probe_now(&self, file_id: &str) -> crate::Result<VideoFile>;

    /// Keeps the probe of `file_id` going for at most `max` after the
    /// caller stops waiting for it, and starts it if none runs (the caller
    /// gave up before its `probe_now` joined one). Called while the caller's
    /// `probe_now` is still waiting, so a probe it joined is never left
    /// without a waiter.
    async fn probe_in_background(&self, file_id: &str, max: Duration);
}

#[cfg(test)]
mod tests {
    use super::*;
    use moss_platform::timestamp::Timestamp;
    use moss_vodengine::{DolbyVision, Track};

    fn file(codec: &str, version: Option<u64>) -> VideoFile {
        let info = MediaInfo {
            container: "matroska".into(),
            tracks: vec![Track {
                track_type: TRACK_VIDEO.into(),
                codec: codec.into(),
                ..Track::default()
            }],
            ..MediaInfo::default()
        };
        let mut value = serde_json::to_value(&info).unwrap();
        if let Some(version) = version {
            value[VERSION_KEY] = version.into();
        }
        VideoFile {
            probed_at: Timestamp(1),
            media_info: value.to_string(),
            ..VideoFile::default()
        }
    }

    #[test]
    fn only_a_file_that_may_be_dolby_vision_is_stale() {
        for (codec, want) in [
            ("hvc1.2.4.H150.b0", true),
            ("hev1.2.4.L153.B0", true),
            ("dvh1.00.00", true),
            ("av01.0.12M.10", true),
            ("hvc1.1.6.L120.90", false),
            ("av01.0.08M.08", false),
            ("avc1.640028", false),
            ("", false),
        ] {
            assert_eq!(stale(&file(codec, None)), want, "{codec}");
            assert_eq!(current(&file(codec, None)), !want, "{codec}");
            assert!(!stale(&file(codec, Some(PROBE_VERSION))), "{codec}");
        }
        assert!(!current(&VideoFile::default()));
    }

    #[test]
    fn the_stored_media_info_has_the_version_and_reads_back() {
        let info = MediaInfo {
            container: "mp4".into(),
            ..MediaInfo::default()
        };
        let stored = stored_media_info(&info).unwrap();
        assert!(stored.contains("\"probe_version\":1"), "{stored}");
        assert_eq!(serde_json::from_str::<MediaInfo>(&stored).unwrap(), info);
    }

    #[test]
    fn hdr_formats_keep_the_base_layer() {
        for (dolby, hdr, stored, api, base) in [
            (false, "", "", "", ""),
            (false, "hdr10", "hdr10", "hdr10", ""),
            (true, "dolby_vision", "dolby_vision", "dolby_vision", ""),
            (true, "hdr10", "dolby_vision_hdr10", "dolby_vision", "hdr10"),
            (true, "hlg", "dolby_vision_hlg", "dolby_vision", "hlg"),
            (true, "", "dolby_vision_sdr", "dolby_vision", "sdr"),
        ] {
            let video = VideoInfo {
                hdr: hdr.into(),
                dolby_vision: dolby.then(DolbyVision::default),
                ..VideoInfo::default()
            };
            assert_eq!(hdr_format(&video), stored);
            assert_eq!(api_hdr_format(stored), api);
            assert_eq!(hdr_base(stored), base);
        }
    }
}
