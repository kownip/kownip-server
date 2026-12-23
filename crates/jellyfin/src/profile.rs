//! A Jellyfin `DeviceProfile` as moss's [`ClientProfile`] for the direct
//! play of one file.
//!
//! What is read:
//!
//! - `DirectPlayProfiles` of type `Video` whose `Container` lists the file's
//!   container: their `VideoCodec` and `AudioCodec` lists, joined. An entry
//!   with an empty list takes any codec.
//! - `CodecProfiles` that apply to the container and have no
//!   `ApplyConditions`: `VideoProfile`, `VideoLevel`, `VideoBitDepth` and
//!   `VideoRangeType` become video limits of each codec named,
//!   `AudioChannels` audio limits, and `Width` and `Height` of an entry for
//!   every codec the largest picture.
//! - An HEVC or AV1 video with no `VideoRangeType` condition may be in every
//!   HDR format, Dolby Vision without a compatible base layer included: that
//!   is what a profile without the condition means to Jellyfin.
//! - The lowest of the request's `MaxStreamingBitrate` and the profile's.
//!
//! Everything else (transcoding, container and subtitle profiles,
//! `ApplyConditions`, other properties) is not read.

use moss_playback::selection::limits::HDR_FORMATS;
use moss_playback::selection::{self, AudioLimit, ClientProfile, VideoLimit};
use serde_json::Value;

/// The video codecs an entry for every codec limits.
const VIDEO_CODECS: [&str; 4] = ["h264", "hevc", "av1", "vp9"];
/// The audio codecs an entry for every codec limits.
const AUDIO_CODECS: [&str; 8] = ["aac", "ac3", "eac3", "dts", "truehd", "flac", "opus", "mp3"];

/// The direct-play container name moss takes for a container as Jellyfin
/// names it, or `None` for one moss does not play directly.
pub fn direct_container(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "mkv" | "matroska" => Some("mkv"),
        "mp4" | "m4v" | "mov" => Some("mp4"),
        "webm" => Some("webm"),
        _ => None,
    }
}

/// The field `name` of `object`, in any case, as ASP.NET binds JSON.
pub fn field<'a>(object: &'a Value, name: &str) -> Option<&'a Value> {
    object
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
        .filter(|value| !value.is_null())
}

/// `value` as text: a string, or a number written out.
pub fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `value` as a whole number: a number or a numeric string.
pub fn int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The items of a comma list, in lower case.
fn list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(text)
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The entries of the array field `name`.
fn entries<'a>(object: &'a Value, name: &str) -> &'a [Value] {
    field(object, name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Whether an entry with the `Container` list `containers` covers the
/// direct-play container `container`. An empty list covers every one.
fn covers(containers: &[String], container: &str) -> bool {
    containers.is_empty()
        || containers
            .iter()
            .any(|c| direct_container(c) == Some(container))
}

/// The profile to start the direct play of a file in `container` (a name
/// [`direct_container`] gives) with: `device` is the `DeviceProfile` sent,
/// `max_bitrate` the request's `MaxStreamingBitrate`. `None` when the
/// device plays no file in that container.
pub fn client_profile(
    device: Option<&Value>,
    max_bitrate: Option<i64>,
    container: &str,
) -> Option<ClientProfile> {
    let mut profile = ClientProfile {
        direct_containers: vec![container.to_string()],
        ..ClientProfile::default()
    };
    let mut bitrates: Vec<i64> = max_bitrate.into_iter().collect();
    let Some(device) = device else {
        profile.max_bitrate_bps = lowest(&bitrates);
        claim_unlimited_ranges(&mut profile);
        return Some(profile);
    };
    bitrates.extend(field(device, "MaxStreamingBitrate").and_then(int));
    profile.max_bitrate_bps = lowest(&bitrates);

    let mut fits = false;
    let mut any_video = false;
    let mut any_audio = false;
    for entry in entries(device, "DirectPlayProfiles") {
        let kind = field(entry, "Type").and_then(text).unwrap_or_default();
        if !kind.is_empty() && !kind.eq_ignore_ascii_case("Video") {
            continue;
        }
        if !covers(&list(field(entry, "Container")), container) {
            continue;
        }
        fits = true;
        let video = list(field(entry, "VideoCodec"));
        let audio = list(field(entry, "AudioCodec"));
        any_video |= video.is_empty();
        any_audio |= audio.is_empty();
        add_all(&mut profile.video_codecs, video);
        add_all(&mut profile.audio_codecs, audio);
    }
    if !fits {
        return None;
    }
    if any_video {
        profile.video_codecs.clear();
    }
    if any_audio {
        profile.audio_codecs.clear();
    }

    for entry in entries(device, "CodecProfiles") {
        if !entries(entry, "ApplyConditions").is_empty() {
            continue;
        }
        if !covers(&list(field(entry, "Container")), container) {
            continue;
        }
        let kind = field(entry, "Type").and_then(text).unwrap_or_default();
        let named = list(field(entry, "Codec"));
        let conditions = entries(entry, "Conditions");
        if kind.eq_ignore_ascii_case("Video") {
            let every = named.is_empty();
            let codecs: Vec<String> = if every {
                VIDEO_CODECS.iter().map(|c| c.to_string()).collect()
            } else {
                named
            };
            for condition in conditions {
                video_condition(&mut profile, &codecs, every, condition);
            }
        } else if kind.eq_ignore_ascii_case("VideoAudio") || kind.eq_ignore_ascii_case("Audio") {
            let codecs: Vec<String> = if named.is_empty() {
                AUDIO_CODECS.iter().map(|c| c.to_string()).collect()
            } else {
                named
            };
            for condition in conditions {
                audio_condition(&mut profile, &codecs, condition);
            }
        }
    }
    claim_unlimited_ranges(&mut profile);
    Some(profile)
}

/// Lists every HDR format for the codecs no `VideoRangeType` condition
/// limits. moss sends a picture that needs a Dolby Vision decoder only to a
/// client that lists it.
fn claim_unlimited_ranges(profile: &mut ClientProfile) {
    for family in ["hevc", "av1"] {
        let named = |l: &VideoLimit| selection::codec_family(&l.codec) == family;
        if !profile.video_limits.iter().any(named) {
            video_limit(profile, family);
        }
    }
    for limit in &mut profile.video_limits {
        limit
            .hdr
            .get_or_insert_with(|| HDR_FORMATS.map(String::from).to_vec());
    }
}

fn lowest(values: &[i64]) -> i64 {
    values.iter().copied().filter(|v| *v > 0).min().unwrap_or(0)
}

fn add_all(into: &mut Vec<String>, values: Vec<String>) {
    for value in values {
        if !into.contains(&value) {
            into.push(value);
        }
    }
}

/// One condition: its kind, property and value.
struct Condition {
    kind: String,
    property: String,
    value: String,
}

fn condition(value: &Value) -> Condition {
    let read = |name| field(value, name).and_then(text).unwrap_or_default();
    Condition {
        kind: read("Condition").to_ascii_lowercase(),
        property: read("Property").to_ascii_lowercase(),
        value: read("Value"),
    }
}

impl Condition {
    /// The highest value a `LessThanEqual` condition allows.
    fn at_most(&self) -> Option<i64> {
        (self.kind == "lessthanequal")
            .then(|| self.value.trim().parse().ok())
            .flatten()
    }

    /// The values an `Equals` or `EqualsAny` condition allows.
    fn one_of(&self) -> Option<Vec<String>> {
        (self.kind == "equals" || self.kind == "equalsany").then(|| {
            self.value
                .split('|')
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        })
    }
}

/// The limit of `codec` in `profile`, added when missing.
fn video_limit<'a>(profile: &'a mut ClientProfile, codec: &str) -> &'a mut VideoLimit {
    let at = match profile
        .video_limits
        .iter()
        .position(|l| l.codec.eq_ignore_ascii_case(codec))
    {
        Some(at) => at,
        None => {
            profile.video_limits.push(VideoLimit {
                codec: codec.to_string(),
                ..VideoLimit::default()
            });
            profile.video_limits.len() - 1
        }
    };
    &mut profile.video_limits[at]
}

fn video_condition(profile: &mut ClientProfile, codecs: &[String], every: bool, value: &Value) {
    let c = condition(value);
    match c.property.as_str() {
        "width" | "height" if every => {
            let Some(most) = c.at_most().filter(|v| (1..=16384).contains(v)) else {
                return;
            };
            let slot = if c.property == "width" {
                &mut profile.max_width
            } else {
                &mut profile.max_height
            };
            *slot = if *slot == 0 { most } else { (*slot).min(most) };
        }
        "videoprofile" => {
            let Some(names) = c.one_of() else { return };
            let names: Vec<String> = names.iter().map(|n| profile_name(n)).collect();
            for codec in codecs.iter().filter(|c| selection::known_codec(c)) {
                let limit = video_limit(profile, codec);
                limit.profiles = if limit.profiles.is_empty() {
                    names.clone()
                } else {
                    limit
                        .profiles
                        .iter()
                        .filter(|p| names.contains(p))
                        .cloned()
                        .collect()
                };
            }
        }
        "videolevel" => {
            let Some(most) = c.at_most() else { return };
            for codec in codecs.iter().filter(|c| selection::known_codec(c)) {
                let Some(level) = level_times_ten(codec, most) else {
                    continue;
                };
                let limit = video_limit(profile, codec);
                limit.max_level = if limit.max_level == 0 {
                    level
                } else {
                    limit.max_level.min(level)
                };
            }
        }
        "videobitdepth" => {
            let Some(most) = c.at_most().filter(|v| (1..=16).contains(v)) else {
                return;
            };
            for codec in codecs.iter().filter(|c| selection::known_codec(c)) {
                let limit = video_limit(profile, codec);
                limit.max_bit_depth = if limit.max_bit_depth == 0 {
                    most
                } else {
                    limit.max_bit_depth.min(most)
                };
            }
        }
        "videorangetype" => {
            let formats: Vec<String> = if c.kind == "notequals" {
                let refused = |f: &&str| !c.value.trim().eq_ignore_ascii_case(range_type(f));
                let left = HDR_FORMATS.iter().copied().filter(refused);
                left.map(String::from).collect()
            } else {
                let Some(ranges) = c.one_of() else { return };
                let mut formats = Vec::new();
                for format in ranges.iter().filter_map(|r| hdr_format(r)) {
                    add_all(&mut formats, vec![format.to_string()]);
                }
                formats
            };
            for codec in codecs.iter().filter(|c| selection::known_codec(c)) {
                let limit = video_limit(profile, codec);
                limit.hdr = Some(match &limit.hdr {
                    None => formats.clone(),
                    Some(had) => had
                        .iter()
                        .filter(|f| formats.contains(f))
                        .cloned()
                        .collect(),
                });
            }
        }
        _ => {}
    }
}

fn audio_condition(profile: &mut ClientProfile, codecs: &[String], value: &Value) {
    let c = condition(value);
    if c.property != "audiochannels" {
        return;
    }
    let Some(most) = c.at_most().filter(|v| (1..=32).contains(v)) else {
        return;
    };
    for codec in codecs.iter().filter(|c| selection::known_codec(c)) {
        match profile
            .audio_limits
            .iter_mut()
            .find(|l| l.codec.eq_ignore_ascii_case(codec))
        {
            Some(limit) => limit.max_channels = limit.max_channels.min(most),
            None => profile.audio_limits.push(AudioLimit {
                codec: codec.clone(),
                max_channels: most,
            }),
        }
    }
}

/// A Jellyfin profile name as moss names it: `High 10` is `high10`,
/// `Constrained Baseline` is `baseline`, `Profile 2` is `2`.
fn profile_name(name: &str) -> String {
    let joined: String = name
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    match joined.as_str() {
        "constrainedbaseline" => "baseline".to_string(),
        "high4:2:2" | "high422intra" => "high422".to_string(),
        "high4:4:4predictive" | "high4:4:4" => "high444".to_string(),
        other => other.strip_prefix("profile").unwrap_or(other).to_string(),
    }
}

/// A Jellyfin `VideoLevel` as moss's level times ten. Jellyfin writes the
/// level as the stream carries it: H.264 `51` is 5.1, HEVC `153` is 5.1
/// (thirty times the level), AV1 `13` is the level index of 5.1.
fn level_times_ten(codec: &str, level: i64) -> Option<i64> {
    let out = match codec {
        "hevc" | "h265" | "hvc1" | "hev1" => level / 3,
        "av1" | "av01" => (2 + level / 4) * 10 + level % 4,
        _ => level,
    };
    (1..=99).contains(&out).then_some(out)
}

/// The HDR format moss names for a `VideoRangeType`; `None` for SDR and
/// names moss does not know. `DOVI` alone is Dolby Vision without a compatible
/// base layer; with one, the format is that layer's.
fn hdr_format(range: &str) -> Option<&'static str> {
    match range.to_ascii_lowercase().as_str() {
        "dovi" => Some("dolby_vision"),
        "hdr10"
        | "hdr10plus"
        | "doviwithhdr10"
        | "doviwithhdr10plus"
        | "doviwithel"
        | "doviwithelhdr10plus" => Some("hdr10"),
        "hlg" | "doviwithhlg" => Some("hlg"),
        _ => None,
    }
}

/// The `VideoRangeType` of one of moss's HDR formats.
fn range_type(format: &str) -> &'static str {
    match format {
        "dolby_vision" => "DOVI",
        "hlg" => "HLG",
        _ => "HDR10",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn infuse_like() -> Value {
        json!({
            "MaxStreamingBitrate": 120000000,
            "DirectPlayProfiles": [
                {"Container": "mkv,mp4,mov", "Type": "Video",
                 "VideoCodec": "h264,hevc", "AudioCodec": "aac,ac3,eac3"},
                {"Container": "mp3", "Type": "Audio"}
            ],
            "CodecProfiles": [
                {"Type": "Video", "Codec": "h264", "Conditions": [
                    {"Condition": "EqualsAny", "Property": "VideoProfile", "Value": "high|main|constrained baseline"},
                    {"Condition": "LessThanEqual", "Property": "VideoLevel", "Value": "52"}
                ]},
                {"Type": "Video", "Codec": "hevc", "Conditions": [
                    {"Condition": "LessThanEqual", "Property": "VideoLevel", "Value": "153"},
                    {"Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "10"},
                    {"Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR|HDR10|DOVIWithHDR10"}
                ]},
                {"Type": "Video", "Conditions": [
                    {"Condition": "LessThanEqual", "Property": "Width", "Value": "3840"}
                ]},
                {"Type": "VideoAudio", "Codec": "eac3", "Conditions": [
                    {"Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "6"}
                ]},
                {"Type": "Video", "Codec": "h264",
                 "ApplyConditions": [{"Condition": "Equals", "Property": "IsAnamorphic", "Value": "true"}],
                 "Conditions": [{"Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "8"}]}
            ]
        })
    }

    #[test]
    fn direct_play_profiles_and_conditions_become_the_profile() {
        let profile = client_profile(Some(&infuse_like()), Some(80_000_000), "mkv").expect("fits");
        assert_eq!(profile.direct_containers, vec!["mkv"]);
        assert_eq!(profile.video_codecs, vec!["h264", "hevc"]);
        assert_eq!(profile.audio_codecs, vec!["aac", "ac3", "eac3"]);
        assert_eq!(profile.max_bitrate_bps, 80_000_000);
        assert_eq!(profile.max_width, 3840);
        let h264 = profile
            .video_limits
            .iter()
            .find(|l| l.codec == "h264")
            .unwrap();
        assert_eq!(h264.profiles, vec!["high", "main", "baseline"]);
        assert_eq!(h264.max_level, 52);
        // The entry with ApplyConditions is not read.
        assert_eq!(h264.max_bit_depth, 0);
        let hevc = profile
            .video_limits
            .iter()
            .find(|l| l.codec == "hevc")
            .unwrap();
        assert_eq!(hevc.max_level, 51);
        assert_eq!(hevc.max_bit_depth, 10);
        assert_eq!(
            hevc.hdr.as_deref(),
            Some(&["hdr10".to_string()][..]),
            "DOVIWithHDR10 is not the profile without an HDR10 base layer"
        );
        assert_eq!(
            profile.audio_limits,
            vec![AudioLimit {
                codec: "eac3".into(),
                max_channels: 6
            }]
        );
        profile.validate().expect("a valid profile");
    }

    #[test]
    fn a_container_the_device_does_not_list_does_not_fit() {
        assert!(client_profile(Some(&infuse_like()), None, "webm").is_none());
        assert!(client_profile(Some(&json!({})), None, "mkv").is_none());
    }

    #[test]
    fn without_a_device_profile_the_file_plays_as_it_is() {
        let profile = client_profile(None, Some(1_000), "mp4").expect("fits");
        assert_eq!(profile.direct_containers, vec!["mp4"]);
        assert!(profile.video_codecs.is_empty());
        assert_eq!(profile.max_bitrate_bps, 1_000);
    }

    /// To Jellyfin, a device that sets no condition on the range plays every
    /// one. moss itself needs `dolby_vision` listed.
    #[test]
    fn the_range_condition_decides_about_dolby_vision() {
        let hevc_ranges = |profiles: Value| {
            let device = json!({
                "DirectPlayProfiles": [{"Container": "mkv", "Type": "Video"}],
                "CodecProfiles": profiles,
            });
            let profile = client_profile(Some(&device), None, "mkv").expect("fits");
            profile.validate().expect("a valid profile");
            let limit = profile
                .video_limits
                .iter()
                .find(|l| selection::codec_family(&l.codec) == "hevc");
            limit.and_then(|l| l.hdr.clone()).expect("ranges").join(",")
        };
        let ranges = |codec: &str, kind: &str, value: &str| {
            hevc_ranges(json!([{"Type": "Video", "Codec": codec, "Conditions": [
                {"Condition": kind, "Property": "VideoRangeType", "Value": value}
            ]}]))
        };
        assert_eq!(hevc_ranges(json!([])), "hdr10,hlg,dolby_vision");
        assert_eq!(ranges("hevc", "EqualsAny", "SDR|HDR10|HLG"), "hdr10,hlg");
        assert_eq!(ranges("h265", "EqualsAny", "SDR|DOVI"), "dolby_vision");
        assert_eq!(ranges("hevc", "Equals", "SDR"), "");
        assert_eq!(ranges("hevc", "NotEquals", "DOVI"), "hdr10,hlg");
        assert_eq!(ranges("h264", "Equals", "SDR"), "hdr10,hlg,dolby_vision");
    }

    #[test]
    fn an_empty_codec_list_takes_any_codec() {
        let device = json!({"DirectPlayProfiles": [
            {"Container": "mkv", "Type": "Video", "VideoCodec": "h264"},
            {"Container": "mkv", "Type": "Video"}
        ]});
        let profile = client_profile(Some(&device), None, "mkv").expect("fits");
        assert!(profile.video_codecs.is_empty());
        assert!(profile.audio_codecs.is_empty());
    }

    #[test]
    fn levels_are_counted_as_moss_counts_them() {
        assert_eq!(level_times_ten("h264", 41), Some(41));
        assert_eq!(level_times_ten("hevc", 120), Some(40));
        assert_eq!(level_times_ten("av1", 13), Some(51));
        assert_eq!(level_times_ten("h264", 0), None);
        assert_eq!(profile_name("Main 10"), "main10");
        assert_eq!(profile_name("Profile 2"), "2");
        assert_eq!(direct_container("MOV"), Some("mp4"));
        assert_eq!(direct_container("avi"), None);
    }
}
