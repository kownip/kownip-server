//! Probe / MediaInfo mapper (stage 4, docs/api.md §3).
//!
//! The mapper is deliberately thin: it only translates an uncached
//! `httpx::Asset` (the parse result `probe_asset` produces) into the public DTO.
//! Semantics that differ from the serving path are applied here, not in the
//! readers:
//!
//! - `language` is the raw ISO 639-2 tag (`Tags.lang_str`), never the RFC 5646
//!   form `serve_tracks` resolves for manifests.
//! - Tracks are not filtered and not rescaled to 90 kHz.
//! - `default` is the container's flag for Matroska and the
//!   first-track-of-each-type convention for ISO BMFF, whose tkhd has no
//!   default flag.
//! - `hdr` is computed for Probe only: ISO BMFF from the AVC/HEVC SPS, Matroska
//!   from Colour/TransferCharacteristics.
use super::types::*;
use crate::codec;
use crate::httpx;
use crate::media::{self, ByteString};
use crate::mkv;
use std::collections::HashMap;

/// ByteString -> String for the DTO: Go strings carry arbitrary bytes, Rust
/// strings are UTF-8, so an invalid sequence is replaced (recorded in the
/// notes).
pub(super) fn text(value: &ByteString) -> String {
    String::from_utf8_lossy(value.as_bytes()).into_owned()
}

/// mediaInfoFromAsset maps one uncached Probe asset to the public DTO.
pub fn media_info_from_asset(asset: &httpx::Asset, version: &str) -> MediaInfo {
    let mut info = MediaInfo {
        id: asset.id.clone(),
        container: container_name(asset),
        version: version.to_string(),
        size_bytes: asset.file_size,
        duration_ms: asset.duration_millis,
        bitrate_bps: probe_bitrate(asset.file_size, asset.duration_millis),
        tracks: Vec::with_capacity(asset.tracks.len()),
        extra: None,
    };
    for (i, track) in asset.tracks.iter().enumerate() {
        let mut out = probe_track(i, asset.format, track);
        out.last_frame_start = probe_last_frame(asset, track);
        info.tracks.push(out);
    }
    info
}

/// [`Track::last_frame_start`] of a video or audio track: from its frames,
/// or for a Cues-loaded Matroska track the end of the file the probe read
/// (`MkvLazy::measure_last_frames`). A whole-file track without frames has
/// none.
fn probe_last_frame(asset: &httpx::Asset, track: &media::Track) -> Option<LastFrameStart> {
    let info = &track.media_info;
    if info.media_type != media::MediaType::Video && info.media_type != media::MediaType::Audio {
        return None;
    }
    let frame = if track.frames.is_empty() && asset.mkv_lazy.is_none() {
        Some(media::LastFrame::NoFrames)
    } else {
        httpx::track_last_frame(track)
    };
    frame.map(|frame| match frame {
        media::LastFrame::NoFrames => LastFrameStart::NoFrames,
        media::LastFrame::Starts(ticks) => LastFrameStart::At {
            ticks,
            timescale: info.timescale,
        },
    })
}

/// Where the engine reads back the [`MediaInfo`] a media server stored from
/// [`Engine::probe`](super::Engine::probe) (`Options::probe_store`). A
/// Matroska file large enough to load through its Cues has no frame table
/// when it is served; its probe measured where each track's last frame is,
/// and the transcode counts its segments from that.
pub trait ProbeStore: Send + Sync {
    /// The stored probe of `id`; `None` when none is stored.
    fn get(&self, id: &crate::source::Id) -> crate::error::Result<Option<MediaInfo>>;
}

/// A [`ProbeStore`] as the engine reads it: the last frames of the stored
/// probe of the version being loaded.
pub(crate) struct StoredProbes(pub(crate) std::sync::Arc<dyn ProbeStore>);

impl httpx::StoredProbe for StoredProbes {
    fn last_frames(
        &self,
        id: &crate::source::Id,
        version: &str,
    ) -> crate::error::Result<Option<Vec<httpx::StoredLastFrame>>> {
        let Some(info) = self.0.get(id)? else {
            return Ok(None);
        };
        if info.version != version {
            return Ok(None);
        }
        let frames = info
            .tracks
            .iter()
            .filter_map(|t| {
                let media_type = match t.track_type.as_str() {
                    TRACK_VIDEO => media::MediaType::Video,
                    TRACK_AUDIO => media::MediaType::Audio,
                    _ => return None,
                };
                let (frame, timescale) = match t.last_frame_start? {
                    LastFrameStart::NoFrames => (media::LastFrame::NoFrames, 0),
                    LastFrameStart::At { ticks, timescale } => {
                        (media::LastFrame::Starts(ticks), timescale)
                    }
                };
                Some(httpx::StoredLastFrame {
                    track: usize::try_from(t.index).ok()?,
                    media_type,
                    timescale,
                    frame,
                })
            })
            .collect();
        Ok(Some(frames))
    }
}

/// mediaInfoFromAssetExtra is Probe's answer for a file with container
/// metadata: the DTO plus that.
pub fn media_info_from_asset_extra(
    asset: &httpx::Asset,
    version: &str,
    extra: Option<&mkv::Extra>,
) -> MediaInfo {
    let mut info = media_info_from_asset(asset, version);
    if let Some(extra) = extra {
        info.extra = Some(extra_from_mkv(extra));
    }
    info
}

/// containerName maps the demuxer + DocType to the DTO's container string.
pub fn container_name(asset: &httpx::Asset) -> String {
    match asset.format {
        media::FormatId::MP4 => "mp4".into(),
        media::FormatId::MKV => {
            if asset.doc_type == b"webm" {
                "webm".into()
            } else {
                "matroska".into()
            }
        }
        media::FormatId::TS => "mpegts".into(),
        media::FormatId::WebVTT => "webvtt".into(),
        _ => String::new(),
    }
}

/// probeBitrate is the whole-file bitrate from size and duration (audit §3); 0
/// when the duration is unknown.
pub fn probe_bitrate(size: i64, duration_ms: u64) -> u64 {
    if size <= 0 || duration_ms == 0 {
        return 0;
    }
    let rate = size as u128 * 8000 / duration_ms as u128;
    u64::try_from(rate).unwrap_or(u64::MAX)
}

pub fn probe_track(index: usize, format: media::FormatId, track: &media::Track) -> Track {
    let info = &track.media_info;
    let mut out = Track {
        index: index as i64,
        number: i64::from(track.index) + 1,
        track_type: probe_track_type(info.media_type).into(),
        codec: codec::codec_name(info, None),
        codec_name: codec::track_name(info.codec_id).into(),
        language: text(&info.tags.lang_str),
        title: probe_title(format, track),
        default: probe_default(format, track),
        forced: track.forced,
        duration_ms: u64::from(info.duration_millis),
        bitrate_bps: u64::from(info.bitrate),
        ..Default::default()
    };
    if info.media_type == media::MediaType::Subtitle {
        out.subtitle_format = probe_subtitle_format(info.codec_id).into();
        if format == media::FormatId::MP4 && info.codec_id == media::CodecId::WebVTT {
            // WebVTT stored in ISO BMFF samples (wvtt boxes) is not packaged by
            // vod yet: a distinct format string keeps CanServe honest.
            out.subtitle_format = "wvtt".into();
        }
    }
    if let Some(v) = &info.video {
        let (width, height) = v.shown_size();
        out.video = Some(VideoInfo {
            width: i64::from(width),
            height: i64::from(height),
            frame_rate: probe_frame_rate(format, track),
            hdr: probe_hdr(format, track),
            dolby_vision: v.dovi.map(probe_dolby_vision),
        });
    }
    if let Some(a) = &info.audio {
        out.audio = Some(AudioInfo {
            channels: i64::from(a.channels),
            sample_rate: i64::from(a.sample_rate),
            layout: probe_layout(a),
        });
    }
    out
}

/// probeSubtitleFormat maps a subtitle codec to the DTO's format string.
pub fn probe_subtitle_format(codec_id: media::CodecId) -> &'static str {
    match codec_id {
        media::CodecId::WebVTT => "webvtt",
        media::CodecId::SRT => "srt",
        media::CodecId::ASS => "ass",
        media::CodecId::SSA => "ssa",
        media::CodecId::MovText => "mov_text",
        media::CodecId::PGS => "pgs",
        media::CodecId::VobSub => "vobsub",
        media::CodecId::DVBSub => "dvb",
        media::CodecId::TTML => "ttml",
        media::CodecId::CEA608 => "cea608",
        _ => "",
    }
}

/// probeTrackType maps a media.MediaType to the DTO's TrackType.
pub fn probe_track_type(media_type: media::MediaType) -> &'static str {
    match media_type {
        media::MediaType::Video => TRACK_VIDEO,
        media::MediaType::Audio => TRACK_AUDIO,
        media::MediaType::Subtitle => TRACK_SUBTITLE,
        _ => "",
    }
}

/// probeTitle reports the container's own track title: Matroska's TrackName, or
/// an ISO BMFF text track's trak/udta/name.
pub fn probe_title(format: media::FormatId, track: &media::Track) -> String {
    match format {
        media::FormatId::MKV | media::FormatId::MP4 => text(&track.media_info.tags.title),
        _ => String::new(),
    }
}

/// probeDefault: Matroska parses TrackFlagDefault (0x88, default 1); ISO BMFF
/// and transport streams have no per-track default flag, so the first track of each type is the
/// documented convention.
pub fn probe_default(format: media::FormatId, track: &media::Track) -> bool {
    match format {
        media::FormatId::MP4 | media::FormatId::TS => track.index == 0,
        media::FormatId::MKV => track.media_info.tags.is_default,
        _ => false,
    }
}

/// probeFrameRate is timescale/min_frame_duration (or the rate of the declared
/// nanosecond frame duration, `MediaInfo::frame_duration_ns`), or 0 when the
/// frame table proves the rate is variable. Matroska gets one tick of
/// tolerance: its timescale is 1 ms, so a 33 1/3 ms frame is stored as
/// alternating 33/34-tick durations. So does a transport stream, whose 90 kHz
/// clock has no whole number of ticks for a picture of a 23.976 fps film.
pub fn probe_frame_rate(format: media::FormatId, track: &media::Track) -> f64 {
    let info = &track.media_info;
    if info.min_frame_duration == 0 || info.timescale == 0 || track.frames.is_empty() {
        return 0.0;
    }
    let tol: u32 = match format {
        media::FormatId::MKV | media::FormatId::TS => 1,
        _ => 0,
    };
    let mut lo = track.frames[0].duration;
    let mut hi = track.frames[0].duration;
    for frame in &track.frames[1..] {
        lo = lo.min(frame.duration);
        hi = hi.max(frame.duration);
    }
    if hi - lo > tol {
        return 0.0;
    }
    if info.frame_duration_ns != 0 {
        // The thousandths FRAME-RATE says: 30.000 for 33333333 ns, not
        // 30.0000003.
        let milli = media::frame_rate_milli(0, 0, info.frame_duration_ns);
        return milli as f64 / 1000.0;
    }
    f64::from(info.timescale) / f64::from(info.min_frame_duration)
}

/// probeHDR is what a decoder has to show: `dolby_vision` for a picture only a
/// Dolby Vision decoder shows right, otherwise the transfer characteristics,
/// which for Dolby Vision with a compatible base layer are the base layer's: 16
/// is PQ (hdr10), 18 is HLG, and everything else is SDR ("").
pub fn probe_hdr(format: media::FormatId, track: &media::Track) -> String {
    let info = &track.media_info;
    let Some(v) = &info.video else {
        return String::new();
    };
    if info.media_type != media::MediaType::Video {
        return String::new();
    }
    if v.needs_dovi_decoder() {
        return "dolby_vision".into();
    }
    let chr = codec::track_transfer(format, info);
    match chr {
        16 => "hdr10".into(),
        18 => "hlg".into(),
        _ => String::new(),
    }
}

fn probe_dolby_vision(config: media::DoviConfig) -> DolbyVision {
    DolbyVision {
        profile: i64::from(config.profile),
        level: i64::from(config.level),
        compatibility_id: i64::from(config.compatibility_id),
        rpu: config.rpu,
        el: config.el,
        bl: config.bl,
    }
}

/// probeLayout prefers the parsed channel layout and falls back to the common
/// channel counts (1/2/6) when the container only declares a count.
pub fn probe_layout(audio: &media::AudioInfo) -> String {
    let name = codec::channel_layout_name(audio.channel_layout);
    if !name.is_empty() {
        return name.into();
    }
    match audio.channels {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        _ => String::new(),
    }
}

/// extraFromMKV converts the parsed container extras to the public DTO.
pub fn extra_from_mkv(extra: &mkv::Extra) -> Extra {
    Extra {
        title: text(&extra.title),
        muxing_app: text(&extra.muxing_app),
        writing_app: text(&extra.writing_app),
        date_utc: extra
            .date_utc_nanos
            .map(|nanos| {
                // Matroska DateUTC counts nanoseconds from 2001-01-01T00:00:00Z
                // (internal/mkv/extras.go extraDateEpoch), not from 1970.
                format_rfc3339_utc(crate::gotime::Time::from_unix(
                    978_307_200 + nanos.div_euclid(1_000_000_000),
                    nanos.rem_euclid(1_000_000_000),
                ))
            })
            .unwrap_or_default(),
        tags: tags_from_mkv(&extra.tags),
        chapters: chapters_from_mkv(&extra.chapters),
        attachments: attachments_from_mkv(&extra.attachments),
    }
}

fn tags_from_mkv(items: &[mkv::Tag]) -> Vec<Tag> {
    items
        .iter()
        .map(|t| Tag {
            target_type: text(&t.target_type),
            target_type_value: t.target_type_value,
            track_number: t.track_number,
            items: simple_tags_from_mkv(&t.items),
        })
        .collect()
}

fn simple_tags_from_mkv(items: &[mkv::SimpleTag]) -> Vec<SimpleTag> {
    items
        .iter()
        .map(|s| SimpleTag {
            name: text(&s.name),
            value: text(&s.value),
            language: text(&s.language),
            default: s.default,
            children: simple_tags_from_mkv(&s.children),
        })
        .collect()
}

fn chapters_from_mkv(items: &[mkv::Chapter]) -> Vec<Chapter> {
    items
        .iter()
        .map(|c| Chapter {
            edition: c.edition as i64,
            uid: c.uid,
            start_ms: c.start_ms,
            end_ms: c.end_ms,
            title: text(&c.title),
            language: text(&c.language),
            hidden: c.hidden,
            children: chapters_from_mkv(&c.children),
        })
        .collect()
}

fn attachments_from_mkv(items: &[mkv::Attachment]) -> Vec<Attachment> {
    items
        .iter()
        .map(|a| Attachment {
            index: a.index as i64,
            name: text(&a.name),
            mime_type: text(&a.mime_type),
            description: text(&a.description),
            size_bytes: a.size_bytes,
            offset: a.offset,
        })
        .collect()
}

/// format_rfc3339_utc is Go's `time.Time.UTC().Format(time.RFC3339)`.
pub fn format_rfc3339_utc(t: crate::gotime::Time) -> String {
    let secs = t.unix();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let mut out = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}");
    // Go's time.RFC3339 layout has no fractional seconds (they are truncated).
    out.push('Z');
    out
}

/// civil_from_days is Howard Hinnant's civil-from-days algorithm.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The HashMap type the asset uses for subtitle documents; re-exported so a
/// caller can hold an asset without importing std collections.
pub type SubtitleDocs = HashMap<usize, crate::subtitles::Doc>;
