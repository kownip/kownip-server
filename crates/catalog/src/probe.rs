//! Probing a video file on demand: the [`Prober`] trait, which the playback
//! start and Watch Party call and the scanner implements, the longest a scan's
//! probe may run, and which stored probes are out of date.
//!
//! A stored probe carries the version of the prober that wrote it
//! ([`PROBE_VERSION`], in the media info's JSON). When the prober learns to
//! read something it missed before, the files it may have got wrong
//! ([`stale`]) are probed again: each one when a person plays it, and all of
//! them once by the background job that the server starts with (`reread` in
//! the scanner). A probe of an on-demand file costs downloads, so that job
//! takes a file whose new probe failed ([`tried`]) out of its list.

use async_trait::async_trait;
use moss_platform::timestamp::Duration;

use crate::VideoFile;
use moss_vodengine::{MediaInfo, VideoInfo, TRACK_VIDEO};
use serde::Deserialize;

/// How long the scan's probe task may run.
pub const PROBE_TIMEOUT: Duration = Duration(5 * moss_platform::timestamp::MINUTE.0);

/// The version a probe is stored with. 1: the prober reads the Dolby Vision
/// configuration of Matroska and MP4 files. 2: it knows MPEG-2, MPEG-4 part 2
/// and VC-1 video. 3: it reads the chapters of MP4 files. 4: it lists every
/// attached font of a Matroska file. Raise it when the
/// prober reads something new, say in [`stale`] which files that matters for,
/// and in [`PROBE_READS`] what it is. The next start then reads those files
/// again.
pub const PROBE_VERSION: u64 = 4;

/// What the prober of [`PROBE_VERSION`] reads that the ones before it did not,
/// for a person: the words before "of 56 files".
pub const PROBE_READS: &str = "Fonts, chapters, Dolby Vision, MPEG-2, MPEG-4 and VC-1 details";

/// The key of the version in the stored media info.
const VERSION_KEY: &str = "probe_version";

/// The key of the newest version whose probe of the file failed. It stands
/// beside the older probe, which stays in use, until a probe succeeds.
const TRIED_KEY: &str = "probe_tried";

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

/// A file to probe again because its stored probe is [`stale`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldFile {
    /// The file's id.
    pub id: String,
    /// Its library.
    pub library_id: String,
    /// Its path in the library.
    pub rel_path: String,
    /// Its version now.
    pub version: String,
}

/// Whether an older prober may have got the file wrong. Version 0 did not see
/// Dolby Vision, which only a 10-bit HEVC or AV1 video can need a special
/// decoder for. Version 1 left out a video track of a codec it did not know,
/// so such a file has none. Version 2 did not see the chapters of an MP4 file.
/// Version 3 ended the list of attached files after 16 MiB of them.
/// Every other file is right as it is.
pub fn stale(file: &VideoFile) -> bool {
    let version = versions(file).probe_version;
    if version >= PROBE_VERSION {
        return false;
    }
    let Ok(info) = serde_json::from_str::<MediaInfo>(&file.media_info) else {
        return false;
    };
    let mut videos = info.tracks.iter().filter(|t| t.track_type == TRACK_VIDEO);
    let no_video = videos.clone().next().is_none();
    (version < 3 && info.container == "mp4")
        || attached_bytes(&info) >= LISTED_BYTES
        || (version < 2 && no_video)
        || (version < 1 && videos.any(|t| may_be_dolby_vision(&t.codec)))
}

/// Prober 3 ended a list at 16 MiB of attached files, names and headers
/// included. A shorter list is complete.
const LISTED_BYTES: i64 = 15 << 20;

fn attached_bytes(info: &MediaInfo) -> i64 {
    let files = info.extra.iter().flat_map(|extra| &extra.attachments);
    files.map(|file| file.size_bytes).sum()
}

/// Whether the prober of this version already failed on the file. A playback
/// start probes it again all the same.
pub fn tried(file: &VideoFile) -> bool {
    versions(file).probe_tried >= PROBE_VERSION
}

/// The file's stored media info with the note that the prober of this version
/// failed on it (see [`tried`]); `None` when there is no stored probe.
pub(crate) fn tried_media_info(file: &VideoFile) -> Option<String> {
    let mut value: serde_json::Value = serde_json::from_str(&file.media_info).ok()?;
    value
        .as_object_mut()?
        .insert(TRIED_KEY.to_string(), PROBE_VERSION.into());
    serde_json::to_string(&value).ok()
}

/// The versions in the stored media info; 0 for one that is not there.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Versions {
    probe_version: u64,
    probe_tried: u64,
}

fn versions(file: &VideoFile) -> Versions {
    serde_json::from_str(&file.media_info).unwrap_or_default()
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
    use moss_vodengine::{Attachment, DolbyVision, Extra, Track};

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
            for version in [1, PROBE_VERSION] {
                assert!(!stale(&file(codec, Some(version))), "{codec}");
            }
        }
        assert!(!current(&VideoFile::default()));
    }

    #[test]
    fn a_file_with_no_video_from_an_older_probe_is_stale() {
        let without = |version| {
            let file = file("", version);
            VideoFile {
                media_info: file.media_info.replace("\"video\"", "\"audio\""),
                ..file
            }
        };
        assert!(stale(&without(None)) && stale(&without(Some(1))));
        assert!(!stale(&without(Some(PROBE_VERSION))));
    }

    #[test]
    fn an_mp4_file_from_an_older_probe_is_stale() {
        let mp4 = |version| {
            let file = file("avc1.640028", version);
            VideoFile {
                media_info: file.media_info.replace("matroska", "mp4"),
                ..file
            }
        };
        for (version, want) in [(None, true), (Some(2), true), (Some(3), false)] {
            assert_eq!(stale(&mp4(version)), want, "{version:?}");
        }
    }

    #[test]
    fn a_long_list_of_fonts_from_an_older_probe_is_stale() {
        for (sizes, version, want) in [
            (vec![23 << 20], 3, true),
            (vec![9 << 20, 9 << 20], 3, true),
            (vec![9 << 20, 1 << 20], 3, false),
            (vec![], 3, false),
            (vec![23 << 20], PROBE_VERSION, false),
        ] {
            let old = file("avc1.640028", Some(version));
            let mut value: serde_json::Value = serde_json::from_str(&old.media_info).unwrap();
            let fonts = sizes.iter().map(|&size_bytes| Attachment {
                size_bytes,
                ..Attachment::default()
            });
            let extra = Extra {
                attachments: fonts.collect(),
                ..Extra::default()
            };
            value["extra"] = serde_json::to_value(extra).unwrap();
            let old = VideoFile {
                media_info: value.to_string(),
                ..old
            };
            assert_eq!(stale(&old), want, "{sizes:?} from {version}");
        }
    }

    #[test]
    fn a_failed_probe_leaves_the_old_one_in_use() {
        let old = file("hvc1.2.4.H150.b0", None);
        assert!(!tried(&old));
        let noted = VideoFile {
            media_info: tried_media_info(&old).unwrap(),
            ..old.clone()
        };
        assert!(tried(&noted) && stale(&noted) && probed(&noted));
        let info = |f: &VideoFile| serde_json::from_str::<MediaInfo>(&f.media_info).unwrap();
        assert_eq!(info(&noted), info(&old));
        assert!(tried_media_info(&VideoFile::default()).is_none());
    }

    #[test]
    fn the_stored_media_info_has_the_version_and_reads_back() {
        let info = MediaInfo {
            container: "mp4".into(),
            ..MediaInfo::default()
        };
        let stored = stored_media_info(&info).unwrap();
        assert!(stored.contains("\"probe_version\":4"), "{stored}");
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
