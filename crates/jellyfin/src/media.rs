//! A file as Jellyfin's `MediaSourceInfo`, and its tracks as `MediaStream`s.
//!
//! Every stream of a file has one `Index`, counted over video, audio and
//! subtitle tracks together in the order the probe found them. The routes
//! that serve a stream or a subtitle by that index read it back with
//! [`stream_track`], so both sides number the tracks the same way.

use std::collections::BTreeMap;

use moss_catalog::probe::hdr_format;
use moss_catalog::reads::FileDetail;
use moss_vodengine::MediaInfo;
use serde::Serialize;

use crate::ids;

/// Ticks per millisecond: Jellyfin counts time in 100 ns ticks.
pub const TICKS_PER_MS: i64 = 10_000;

/// Jellyfin's `MediaSourceInfo` of one file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MediaSource {
    pub protocol: &'static str,
    pub id: String,
    pub path: String,
    #[serde(rename = "Type")]
    pub kind: &'static str,
    pub container: String,
    pub size: i64,
    pub name: String,
    pub is_remote: bool,
    #[serde(rename = "ETag")]
    pub etag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_time_ticks: Option<i64>,
    pub read_at_native_framerate: bool,
    pub ignore_dts: bool,
    pub ignore_index: bool,
    pub gen_pts_input: bool,
    pub supports_transcoding: bool,
    pub supports_direct_stream: bool,
    pub supports_direct_play: bool,
    pub is_infinite_stream: bool,
    pub use_most_compatible_transcoding_profile: bool,
    pub requires_opening: bool,
    pub requires_closing: bool,
    pub requires_looping: bool,
    pub supports_probing: bool,
    pub video_type: &'static str,
    pub has_segments: bool,
    pub formats: Vec<String>,
    pub required_http_headers: BTreeMap<String, String>,
    pub media_attachments: Vec<serde_json::Value>,
    pub transcoding_sub_protocol: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_stream_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_audio_stream_index: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_subtitle_stream_index: Option<i64>,
    pub media_streams: Vec<MediaStream>,
}

impl MediaSource {
    /// The source of `file`.
    pub fn of(file: &FileDetail) -> MediaSource {
        let streams = media_streams(file);
        let default_audio = streams
            .iter()
            .filter(|s| s.kind == "Audio")
            .find(|s| s.is_default)
            .or_else(|| streams.iter().find(|s| s.kind == "Audio"))
            .map(|s| s.index);
        let default_subtitle = streams
            .iter()
            .find(|s| s.kind == "Subtitle" && (s.is_forced || s.is_default))
            .map(|s| s.index);
        let row = &file.file;
        let container = container(file);
        let info = media_info(file);
        let bitrate = info
            .as_ref()
            .map(|info| info.bitrate_bps as i64)
            .filter(|b| *b > 0)
            .or_else(|| (row.duration_ms > 0).then(|| row.size * 8000 / row.duration_ms))
            .filter(|b| *b > 0);
        MediaSource {
            protocol: "File",
            id: ids::media_source(&row.id),
            path: format!("/{}.{container}", ids::media_source(&row.id)),
            kind: "Default",
            name: source_name(file),
            container,
            size: row.size,
            is_remote: false,
            etag: if row.version.is_empty() {
                ids::media_source(&row.id)
            } else {
                crate::dto::dashless(&row.version)
            },
            run_time_ticks: (row.duration_ms > 0).then(|| row.duration_ms * TICKS_PER_MS),
            read_at_native_framerate: false,
            ignore_dts: false,
            ignore_index: false,
            gen_pts_input: false,
            supports_transcoding: false,
            supports_direct_stream: true,
            supports_direct_play: true,
            is_infinite_stream: false,
            use_most_compatible_transcoding_profile: false,
            requires_opening: false,
            requires_closing: false,
            requires_looping: false,
            supports_probing: true,
            video_type: "VideoFile",
            has_segments: false,
            formats: Vec::new(),
            required_http_headers: BTreeMap::new(),
            media_attachments: Vec::new(),
            transcoding_sub_protocol: "http",
            direct_stream_url: None,
            bitrate,
            default_audio_stream_index: default_audio,
            default_subtitle_stream_index: default_subtitle,
            media_streams: streams,
        }
    }
}

impl MediaSource {
    /// Offers each text subtitle of the source as a file of its own,
    /// converted to the format `format` picks for its codec (see
    /// [`subtitle_format`]): `External`, with the `DeliveryUrl` of the
    /// subtitle route for item `item_id`, signed with `token`. The track stays
    /// in the file (`IsExternal` is false). Picture subtitles stay `Embed`.
    pub fn deliver_subtitles(
        &mut self,
        item_id: &str,
        token: &str,
        format: impl Fn(&str) -> Option<&'static str>,
    ) {
        for stream in &mut self.media_streams {
            if stream.kind != "Subtitle" || !stream.is_text_subtitle_stream {
                continue;
            }
            let Some(format) = format(&stream.codec) else {
                continue;
            };
            stream.delivery_method = Some("External");
            stream.delivery_url = Some(with_token(
                format!(
                    "/Videos/{item_id}/{}/Subtitles/{}/0/Stream.{format}",
                    self.id, stream.index
                ),
                token,
                '?',
            ));
        }
    }
}

/// `url` with `ApiKey={token}` added after `join` (`?` or `&`); as it is
/// when `token` is empty.
pub fn with_token(url: String, token: &str, join: char) -> String {
    if token.is_empty() {
        return url;
    }
    let encoded: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
    format!("{url}{join}ApiKey={encoded}")
}

/// The format a text subtitle with the Jellyfin codec `codec` is served
/// in, among `accepted` (`None`: any): its own format when accepted, else
/// SRT, else WebVTT. `None` when none fits or moss cannot convert it.
pub fn subtitle_format(codec: &str, accepted: Option<&[String]>) -> Option<&'static str> {
    let own = match codec.to_ascii_lowercase().as_str() {
        "subrip" | "srt" | "mov_text" => "srt",
        "ass" | "ssa" => "ass",
        "webvtt" | "vtt" => "vtt",
        _ => return None,
    };
    let Some(accepted) = accepted else {
        return Some(own);
    };
    let takes = |format: &str| {
        accepted.iter().any(|a| {
            let a = a.to_ascii_lowercase();
            a == format
                || (format == "srt" && a == "subrip")
                || (format == "vtt" && a == "webvtt")
                || (format == "ass" && a == "ssa")
        })
    };
    [own, "srt", "vtt"].into_iter().find(|f| takes(f))
}

/// The sources of the files of an item that can play: probed files only.
pub fn media_sources(files: &[FileDetail]) -> Vec<MediaSource> {
    files
        .iter()
        .filter(|f| f.playable())
        .map(MediaSource::of)
        .collect()
}

/// The container as Jellyfin names it (`mkv`, `mp4`, `webm`), from the
/// probe or else the file name.
pub fn container(file: &FileDetail) -> String {
    match file.file.container.to_ascii_lowercase().as_str() {
        "matroska" | "mkv" => "mkv".to_string(),
        "mpegts" => "ts".to_string(),
        "" => std::path::Path::new(&file.file.rel_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase(),
        other => other.to_string(),
    }
}

/// The name an app shows to pick a version: the edition, else the file name.
fn source_name(file: &FileDetail) -> String {
    if !file.file.edition.is_empty() {
        return file.file.edition.clone();
    }
    std::path::Path::new(&file.file.rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

/// Jellyfin's `MediaStream`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MediaStream {
    pub index: i64,
    #[serde(rename = "Type")]
    pub kind: &'static str,
    pub codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub display_title: String,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_external: bool,
    pub is_original: bool,
    pub is_hearing_impaired: bool,
    pub is_interlaced: bool,
    pub is_text_subtitle_stream: bool,
    pub supports_external_stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_method: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "IsAVC")]
    pub is_avc: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_range: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_range_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localized_default: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localized_external: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localized_forced: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localized_undefined: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localized_hearing_impaired: Option<&'static str>,
}

/// The kind of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

/// The track a stream index names: what vod addresses it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamTrack {
    /// Video, audio or subtitle.
    pub kind: TrackKind,
    /// vod's 1-based number among the tracks of its kind (`a2`, `s1`).
    pub number: i64,
    /// The codec as ffprobe names it (`subrip`, `hdmv_pgs_subtitle`).
    pub codec: String,
    /// Whether it is a text subtitle.
    pub text: bool,
}

/// The track of `file` with stream index `index`.
pub fn stream_track(file: &FileDetail, index: i64) -> Option<StreamTrack> {
    let track = tracks(file).into_iter().nth(usize::try_from(index).ok()?)?;
    Some(StreamTrack {
        kind: track.kind,
        text: track.kind == TrackKind::Subtitle && is_text_subtitle(&track.codec_name),
        number: track.number,
        codec: track.codec_name,
    })
}

/// The stream index of the track of `kind` numbered `number` among its
/// kind (vod's numbering); `None` when `file` has no such track.
pub fn stream_index(file: &FileDetail, kind: TrackKind, number: i64) -> Option<i64> {
    tracks(file)
        .iter()
        .position(|t| t.kind == kind && t.number == number)
        .and_then(|at| i64::try_from(at).ok())
}

/// The streams of `file`, numbered from 0.
pub fn media_streams(file: &FileDetail) -> Vec<MediaStream> {
    tracks(file)
        .into_iter()
        .enumerate()
        .map(|(index, track)| stream(index as i64, track))
        .collect()
}

/// One track, from the probe or the catalog.
#[derive(Debug, Clone, Default)]
struct Facts {
    kind: Option<TrackKind>,
    number: i64,
    codec_name: String,
    /// RFC 6381, such as `avc1.640028`; empty when unknown.
    codec_string: String,
    language: String,
    title: String,
    default: bool,
    forced: bool,
    width: i64,
    height: i64,
    frame_rate: f64,
    hdr: String,
    channels: i64,
    sample_rate: i64,
    layout: String,
    bitrate: i64,
}

struct Track {
    kind: TrackKind,
    number: i64,
    codec_name: String,
    facts: Facts,
}

fn media_info(file: &FileDetail) -> Option<MediaInfo> {
    if file.file.media_info.is_empty() {
        return None;
    }
    serde_json::from_str::<MediaInfo>(&file.file.media_info)
        .ok()
        .filter(|info| !info.tracks.is_empty())
}

fn kind_of(name: &str) -> Option<TrackKind> {
    match name {
        "video" => Some(TrackKind::Video),
        "audio" => Some(TrackKind::Audio),
        "subtitle" => Some(TrackKind::Subtitle),
        _ => None,
    }
}

/// The video, audio and subtitle tracks of `file`, in stream order: the
/// probe's order, else the catalog's tracks by kind and number.
fn tracks(file: &FileDetail) -> Vec<Track> {
    let facts: Vec<Facts> = match media_info(file) {
        Some(info) => info
            .tracks
            .iter()
            .map(|t| Facts {
                kind: kind_of(&t.track_type),
                number: t.number,
                codec_name: t.codec_name.clone(),
                codec_string: t.codec.clone(),
                language: t.language.clone(),
                title: t.title.clone(),
                default: t.default,
                forced: t.forced,
                width: t.video.as_ref().map_or(0, |v| v.width),
                height: t.video.as_ref().map_or(0, |v| v.height),
                frame_rate: t.video.as_ref().map_or(0.0, |v| v.frame_rate),
                hdr: t.video.as_ref().map(hdr_format).unwrap_or_default(),
                channels: t.audio.as_ref().map_or(0, |a| a.channels),
                sample_rate: t.audio.as_ref().map_or(0, |a| a.sample_rate),
                layout: t
                    .audio
                    .as_ref()
                    .map(|a| a.layout.clone())
                    .unwrap_or_default(),
                bitrate: t.bitrate_bps as i64,
            })
            .collect(),
        None => {
            let mut stored: Vec<Facts> = file
                .tracks
                .iter()
                .map(|t| Facts {
                    kind: kind_of(&t.r#type),
                    number: t.number,
                    codec_name: t.codec.clone(),
                    language: t.language.clone(),
                    title: t.title.clone(),
                    default: t.default,
                    forced: t.forced,
                    width: t.width,
                    height: t.height,
                    hdr: t.hdr_format.clone(),
                    channels: t.channels,
                    ..Facts::default()
                })
                .collect();
            let rank = |k: Option<TrackKind>| match k {
                Some(TrackKind::Video) => 0,
                Some(TrackKind::Audio) => 1,
                Some(TrackKind::Subtitle) => 2,
                None => 3,
            };
            stored.sort_by_key(|f| (rank(f.kind), f.number));
            stored
        }
    };
    facts
        .into_iter()
        .filter_map(|f| {
            Some(Track {
                kind: f.kind?,
                number: f.number,
                codec_name: f.codec_name.clone(),
                facts: f,
            })
        })
        .collect()
}

fn stream(index: i64, track: Track) -> MediaStream {
    let f = &track.facts;
    let codec = jellyfin_codec(track.kind, &track.codec_name);
    let mut out = MediaStream {
        index,
        kind: match track.kind {
            TrackKind::Video => "Video",
            TrackKind::Audio => "Audio",
            TrackKind::Subtitle => "Subtitle",
        },
        codec: codec.clone(),
        language: Some(f.language.clone()).filter(|l| !l.is_empty()),
        title: Some(f.title.clone()).filter(|t| !t.is_empty()),
        display_title: String::new(),
        is_default: f.default,
        is_forced: f.forced,
        is_external: false,
        is_original: false,
        is_hearing_impaired: false,
        is_interlaced: false,
        is_text_subtitle_stream: false,
        supports_external_stream: false,
        delivery_method: None,
        delivery_url: None,
        is_avc: None,
        profile: None,
        level: None,
        bit_depth: None,
        width: None,
        height: None,
        average_frame_rate: None,
        real_frame_rate: None,
        video_range: None,
        video_range_type: None,
        channels: None,
        channel_layout: None,
        sample_rate: None,
        bit_rate: (f.bitrate > 0).then_some(f.bitrate),
        localized_default: None,
        localized_external: None,
        localized_forced: None,
        localized_undefined: None,
        localized_hearing_impaired: None,
    };
    match track.kind {
        TrackKind::Video => {
            let parsed = parse_codec_string(&f.codec_string);
            let (range, range_type) = video_range(&f.hdr, &f.codec_string);
            out.is_avc = Some(codec == "h264");
            out.profile = parsed.profile;
            out.level = parsed.level;
            out.bit_depth = parsed.bit_depth;
            out.width = (f.width > 0).then_some(f.width);
            out.height = (f.height > 0).then_some(f.height);
            out.average_frame_rate = (f.frame_rate > 0.0).then_some(f.frame_rate);
            out.real_frame_rate = out.average_frame_rate;
            out.video_range = Some(range);
            out.video_range_type = Some(range_type);
            out.display_title = join(&[
                resolution(f.width, f.height),
                codec.to_uppercase(),
                range_type.to_string(),
            ]);
        }
        TrackKind::Audio => {
            out.channels = (f.channels > 0).then_some(f.channels);
            out.channel_layout = Some(f.layout.clone())
                .filter(|l| !l.is_empty())
                .or_else(|| layout_of(f.channels));
            out.sample_rate = (f.sample_rate > 0).then_some(f.sample_rate);
            out.localized_default = Some("Default");
            out.localized_external = Some("External");
            out.display_title = join(&[
                f.title.clone(),
                f.language.clone(),
                codec.to_uppercase(),
                out.channel_layout.clone().unwrap_or_default(),
                if f.default {
                    "Default".to_string()
                } else {
                    String::new()
                },
            ]);
        }
        TrackKind::Subtitle => {
            let text = is_text_subtitle(&track.codec_name);
            out.is_text_subtitle_stream = text;
            out.supports_external_stream = text;
            out.delivery_method = Some("Embed");
            out.localized_default = Some("Default");
            out.localized_external = Some("External");
            out.localized_forced = Some("Forced");
            out.localized_undefined = Some("Undefined");
            out.localized_hearing_impaired = Some("Hearing Impaired");
            out.display_title = join(&[
                f.title.clone(),
                f.language.clone(),
                codec.to_uppercase(),
                if f.forced {
                    "Forced".to_string()
                } else {
                    String::new()
                },
                if f.default {
                    "Default".to_string()
                } else {
                    String::new()
                },
            ]);
        }
    }
    if out.display_title.is_empty() {
        out.display_title = codec.to_uppercase();
    }
    out
}

/// The non-empty parts joined with " - ".
fn join(parts: &[String]) -> String {
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" - ")
}

/// The codec as Jellyfin names it.
fn jellyfin_codec(kind: TrackKind, name: &str) -> String {
    let name = name.to_ascii_lowercase();
    match (kind, name.as_str()) {
        (TrackKind::Subtitle, "hdmv_pgs_subtitle" | "pgs") => "PGSSUB".to_string(),
        (TrackKind::Subtitle, "dvd_subtitle" | "vobsub") => "DVDSUB".to_string(),
        (TrackKind::Subtitle, "dvb_subtitle" | "dvb") => "DVBSUB".to_string(),
        (TrackKind::Subtitle, "srt") => "subrip".to_string(),
        (TrackKind::Video, "avc" | "avc1") => "h264".to_string(),
        (TrackKind::Video, "h265" | "hvc1" | "hev1") => "hevc".to_string(),
        _ => name,
    }
}

/// Whether a subtitle codec is text an app can take as a file.
pub fn is_text_subtitle(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "vtt" | "mov_text" | "ttml"
    )
}

/// `(VideoRange, VideoRangeType)` of a video track.
fn video_range(hdr: &str, codec_string: &str) -> (&'static str, &'static str) {
    let dolby = codec_string.starts_with("dvh1")
        || codec_string.starts_with("dvhe")
        || codec_string.starts_with("dva1")
        || codec_string.starts_with("dvav");
    match hdr {
        "hdr10" => ("HDR", "HDR10"),
        "hlg" => ("HDR", "HLG"),
        "dolby_vision" => ("HDR", "DOVI"),
        "dolby_vision_hdr10" => ("HDR", "DOVIWithHDR10"),
        "dolby_vision_hlg" => ("HDR", "DOVIWithHLG"),
        "dolby_vision_sdr" => ("SDR", "DOVIWithSDR"),
        _ if dolby => ("HDR", "DOVI"),
        _ => ("SDR", "SDR"),
    }
}

/// A short name of a video size, as Jellyfin's display titles use. Width
/// counts too: a wide film of 1920x800 is 1080p.
fn resolution(width: i64, height: i64) -> String {
    match (width, height) {
        (w, h) if w >= 3800 || h >= 2000 => "4K".to_string(),
        (w, _) if w >= 2500 => "1440p".to_string(),
        (w, h) if w >= 1900 || h >= 1000 => "1080p".to_string(),
        (w, h) if w >= 1260 || h >= 700 => "720p".to_string(),
        (w, h) if w >= 700 || h >= 440 => "480p".to_string(),
        (w, h) if w > 0 || h > 0 => "SD".to_string(),
        _ => String::new(),
    }
}

fn layout_of(channels: i64) -> Option<String> {
    Some(
        match channels {
            1 => "mono",
            2 => "stereo",
            6 => "5.1",
            8 => "7.1",
            _ => return None,
        }
        .to_string(),
    )
}

/// What an RFC 6381 codec string says about the video.
#[derive(Debug, Default, PartialEq, Eq)]
struct CodecFacts {
    profile: Option<String>,
    level: Option<i64>,
    bit_depth: Option<i64>,
}

/// Profile, level and bit depth from an RFC 6381 codec string
/// (`avc1.640028`, `hvc1.2.4.L150.B0`, `av01.0.08M.10`, `vp09.02.10.10`).
fn parse_codec_string(codec: &str) -> CodecFacts {
    let mut parts = codec.split('.');
    let family = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match family {
        "avc1" | "avc3" => {
            let Some(hex) = rest.first().filter(|h| h.len() == 6) else {
                return CodecFacts::default();
            };
            let profile_idc = u8::from_str_radix(&hex[..2], 16).ok();
            let level = i64::from_str_radix(&hex[4..], 16).ok();
            let profile = profile_idc.map(|p| {
                match p {
                    66 => "Constrained Baseline",
                    77 => "Main",
                    88 => "Extended",
                    100 => "High",
                    110 => "High 10",
                    122 => "High 4:2:2",
                    244 => "High 4:4:4 Predictive",
                    _ => "",
                }
                .to_string()
            });
            let bit_depth = profile_idc.map(|p| if matches!(p, 110 | 122 | 244) { 10 } else { 8 });
            CodecFacts {
                profile: profile.filter(|p| !p.is_empty()),
                level,
                bit_depth,
            }
        }
        "hvc1" | "hev1" => {
            let profile_idc = rest
                .first()
                .map(|p| p.trim_start_matches(|c: char| c.is_ascii_alphabetic()))
                .and_then(|p| p.parse::<u8>().ok());
            let level = rest
                .iter()
                .find_map(|p| p.strip_prefix('L').or_else(|| p.strip_prefix('H')))
                .and_then(|l| l.parse::<i64>().ok());
            CodecFacts {
                profile: profile_idc.and_then(|p| {
                    Some(
                        match p {
                            1 => "Main",
                            2 => "Main 10",
                            3 => "Main Still Picture",
                            4 => "Rext",
                            _ => return None,
                        }
                        .to_string(),
                    )
                }),
                level,
                bit_depth: profile_idc.map(|p| if p == 2 { 10 } else { 8 }),
            }
        }
        // Dolby Vision on HEVC: the base layer is Main 10.
        "dvh1" | "dvhe" => CodecFacts {
            profile: Some("Main 10".to_string()),
            level: None,
            bit_depth: Some(10),
        },
        "av01" => CodecFacts {
            profile: rest.first().and_then(|p| {
                Some(
                    match *p {
                        "0" => "Main",
                        "1" => "High",
                        "2" => "Professional",
                        _ => return None,
                    }
                    .to_string(),
                )
            }),
            level: rest
                .get(1)
                .map(|l| l.trim_end_matches(|c: char| c.is_ascii_alphabetic()))
                .and_then(|l| l.parse().ok()),
            bit_depth: rest.get(2).and_then(|d| d.parse().ok()),
        },
        "vp09" => CodecFacts {
            profile: rest
                .first()
                .and_then(|p| p.parse::<u8>().ok())
                .map(|p| format!("Profile {p}")),
            level: rest.get(1).and_then(|l| l.parse().ok()),
            bit_depth: rest.get(2).and_then(|d| d.parse().ok()),
        },
        _ => CodecFacts::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_counts_width() {
        assert_eq!(resolution(1920, 802), "1080p");
        assert_eq!(resolution(3840, 1600), "4K");
        assert_eq!(resolution(1280, 720), "720p");
        assert_eq!(resolution(640, 360), "SD");
        assert_eq!(resolution(0, 0), "");
    }

    #[test]
    fn codec_strings_give_profile_level_and_depth() {
        assert_eq!(
            parse_codec_string("avc1.640028"),
            CodecFacts {
                profile: Some("High".to_string()),
                level: Some(40),
                bit_depth: Some(8)
            }
        );
        assert_eq!(
            parse_codec_string("hvc1.2.4.L150.B0"),
            CodecFacts {
                profile: Some("Main 10".to_string()),
                level: Some(150),
                bit_depth: Some(10)
            }
        );
        assert_eq!(
            parse_codec_string("av01.0.08M.10"),
            CodecFacts {
                profile: Some("Main".to_string()),
                level: Some(8),
                bit_depth: Some(10)
            }
        );
        assert_eq!(parse_codec_string("dvh1.08.06").bit_depth, Some(10));
        assert_eq!(parse_codec_string(""), CodecFacts::default());
    }

    #[test]
    fn ranges_follow_the_hdr_format() {
        assert_eq!(video_range("", "avc1.640028"), ("SDR", "SDR"));
        assert_eq!(video_range("hdr10", ""), ("HDR", "HDR10"));
        assert_eq!(video_range("hlg", ""), ("HDR", "HLG"));
        assert_eq!(video_range("dolby_vision", ""), ("HDR", "DOVI"));
        assert_eq!(video_range("", "dvh1.08.06"), ("HDR", "DOVI"));
        assert_eq!(
            video_range("dolby_vision_hdr10", "hvc1.2.4.L153.B0"),
            ("HDR", "DOVIWithHDR10")
        );
        assert_eq!(video_range("dolby_vision_hlg", ""), ("HDR", "DOVIWithHLG"));
        assert_eq!(video_range("dolby_vision_sdr", ""), ("SDR", "DOVIWithSDR"));
    }
}
