//! HLS playlist construction and URL naming.
use crate::media::{self, ByteString, CodecId, MediaType};
mod index;
mod urls;
pub use index::*;
pub use urls::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContainerFormat {
    #[default]
    Auto,
    MpegTs,
    Fmp4,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EncryptionMethod {
    #[default]
    None,
    Aes128,
    SampleAes,
    SampleAesCenc,
}
pub const CONTENT_TYPE_M3U8: &str = "application/vnd.apple.mpegurl";
pub const CONTENT_TYPE_TS: &str = "video/MP2T";
pub const CONTENT_TYPE_VTT: &str = "text/vtt";
pub const CONTENT_TYPE_MP4_VIDEO: &str = "video/mp4";
pub const CONTENT_TYPE_MP4_AUDIO: &str = "audio/mp4";
pub const CONTENT_TYPE_KEY: &str = "application/octet-stream";
pub const WEBVTT_TIMESCALE: u32 = 1000;
pub fn fragment_content_type(video: u32) -> &'static str {
    if video > 0 {
        CONTENT_TYPE_MP4_VIDEO
    } else {
        CONTENT_TYPE_MP4_AUDIO
    }
}
pub fn supported_codecs_mp4() -> u64 {
    [
        CodecId::AVC,
        CodecId::HEVC,
        CodecId::VP9,
        CodecId::AV1,
        CodecId::AAC,
        CodecId::AC3,
        CodecId::EAC3,
        CodecId::MP3,
        CodecId::DTS,
        CodecId::FLAC,
        CodecId::ALAC,
        CodecId::Opus,
    ]
    .into_iter()
    .fold(0, |v, c| v | media::codec_flag(c))
}
pub fn supported_codecs_ts() -> u64 {
    [
        CodecId::AVC,
        CodecId::HEVC,
        CodecId::AAC,
        CodecId::AC3,
        CodecId::EAC3,
        CodecId::MP3,
        CodecId::DTS,
    ]
    .into_iter()
    .fold(0, |v, c| v | media::codec_flag(c))
}
#[derive(Clone, Debug)]
pub struct Config {
    pub m3u8_version: i32,
    pub container: ContainerFormat,
    pub force_unmuxed: bool,
    pub output_iframes_playlist: bool,
    pub index_prefix: String,
    pub iframes_prefix: String,
    pub segment_prefix: String,
    pub init_prefix: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            m3u8_version: 3,
            container: ContainerFormat::Auto,
            force_unmuxed: false,
            output_iframes_playlist: true,
            index_prefix: "index".into(),
            iframes_prefix: "iframes".into(),
            segment_prefix: "seg".into(),
            init_prefix: "init".into(),
        }
    }
}
impl Config {
    pub fn init(&mut self, enc: EncryptionMethod, key_format: &str, versions: &str) {
        self.m3u8_version = if matches!(
            enc,
            EncryptionMethod::SampleAes | EncryptionMethod::SampleAesCenc
        ) || !key_format.is_empty()
            || !versions.is_empty()
        {
            5
        } else {
            3
        };
    }
}
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub media_type: MediaType,
    pub index: u32,
    pub codec_id: CodecId,
    pub codec_name: String,
    pub bitrate: u32,
    pub avg_bitrate: u32,
    pub width: u16,
    pub height: u16,
    /// The picture has to be turned, which only fMP4 can say.
    pub turned: bool,
    pub timescale: u32,
    pub min_frame_duration: u32,
    /// `MediaInfo::frame_duration_ns`.
    pub frame_duration_ns: u64,
    pub key_frame_bitrate: u32,
    /// The bytes of the track in each of `MasterParams::segments_ms`, with the
    /// container's own. Empty when they are not known: then `bitrate` counts.
    pub segment_sizes: Vec<u64>,
    pub transfer_chr: u8,
    /// Dolby Vision without a compatible base layer: PQ, whatever the
    /// bitstream says.
    pub is_dovi: bool,
    /// Dolby Vision over a base layer that `codec_name` names: the
    /// `SUPPLEMENTAL-CODECS` value, such as `dvh1.08.06/db1p`.
    pub supplemental_codecs: String,
    pub channels: u16,
    /// Dolby Atmos in E-AC-3: the number of its objects.
    pub atmos_objects: Option<u8>,
    pub label: ByteString,
    pub lang_str: ByteString,
    pub default_set: bool,
    pub is_default: bool,
    pub forced: bool,
    /// A subtitle track for people who are deaf or hard of hearing
    /// (`media::Track::is_sdh`).
    pub sdh: bool,
    pub embedded_subtitle: bool,
    pub transcode_token: String,
    pub bandwidth_override: u64,
    pub codecs_override: String,
    pub sequence_index: u32,
    pub sequence_id: String,
    pub file_uri: String,
}
pub fn track_from_media_info(
    info: &media::MediaInfo,
    index: u32,
    codec_name: &str,
    container_defaults: bool,
) -> Track {
    let mut t = Track {
        media_type: info.media_type,
        index,
        codec_id: info.codec_id,
        codec_name: codec_name.into(),
        bitrate: info.bitrate,
        avg_bitrate: info.avg_bitrate,
        timescale: info.timescale,
        min_frame_duration: info.min_frame_duration,
        frame_duration_ns: info.frame_duration_ns,
        label: info.tags.label.clone(),
        lang_str: info.tags.lang_str.clone(),
        default_set: container_defaults,
        is_default: container_defaults && info.tags.is_default,
        ..Default::default()
    };
    if let Some(v) = &info.video {
        (t.width, t.height) = v.sent_size();
        t.turned = !v.orientation.is_upright();
        t.key_frame_bitrate = v.key_frame_bitrate;
        t.transfer_chr = v.colour_transfer;
    }
    if let Some(a) = &info.audio {
        t.channels = a.channels;
        if info.codec_id == CodecId::EAC3 {
            t.atmos_objects = crate::codec::atmos_objects(&info.extra_data);
        }
    }
    t
}
pub fn select_container(
    configured: ContainerFormat,
    typ: MediaType,
    codec: CodecId,
    enc: EncryptionMethod,
) -> ContainerFormat {
    if configured != ContainerFormat::Auto {
        return configured;
    }
    if (typ == MediaType::Video && codec != CodecId::AVC) || enc == EncryptionMethod::SampleAesCenc
    {
        ContainerFormat::Fmp4
    } else {
        ContainerFormat::MpegTs
    }
}
pub fn select_container_for_tracks(
    configured: ContainerFormat,
    tracks: &[Track],
    enc: EncryptionMethod,
) -> ContainerFormat {
    if tracks.is_empty() {
        return ContainerFormat::MpegTs;
    }
    let c = select_container(configured, tracks[0].media_type, tracks[0].codec_id, enc);
    if c != ContainerFormat::MpegTs || configured != ContainerFormat::Auto {
        return c;
    }
    for t in tracks {
        if (t.media_type == MediaType::Video || t.media_type == MediaType::Audio)
            && (t.turned || !media::codec_in_mask(t.codec_id, supported_codecs_ts()))
        {
            return ContainerFormat::Fmp4;
        }
    }
    c
}
pub fn format_double(n: u32, scale: u32) -> String {
    let integer = n / scale;
    if scale == 1 {
        return integer.to_string();
    }
    let mut out = format!("{integer}.");
    let mut rem = n % scale;
    let mut s = scale / 10;
    loop {
        let d = rem / s;
        out.push((b'0' + d as u8) as char);
        rem -= d * s;
        if s == 1 {
            break;
        }
        s /= 10;
    }
    out
}
#[cfg(test)]
mod index_tests;

mod master;
pub use master::*;

#[cfg(test)]
mod master_tests;

mod iframe;
pub use iframe::*;

#[cfg(test)]
mod golden_tests;

#[cfg(test)]
mod grammar_tests;

mod requests;
pub use requests::*;
