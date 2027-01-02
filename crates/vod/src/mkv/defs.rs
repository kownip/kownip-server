//! Matroska element IDs, codec mapping and parser limits.
use crate::media;

pub const ID_SEEK_ID: u32 = 0x53AB;
pub const ID_SEEK_POSITION: u32 = 0x53AC;
pub const ID_SEEK_ENTRY: u32 = 0x4DBB;
pub const ID_SEEK_HEAD: u32 = 0x114D9B74;
pub const ID_TIMECODE_SCALE: u32 = 0x2AD7B1;
pub const ID_DURATION: u32 = 0x4489;
pub const ID_VIDEO_PIXEL_WIDTH: u32 = 0xB0;
pub const ID_VIDEO_PIXEL_HEIGHT: u32 = 0xBA;
pub const ID_VIDEO_CROP_BOTTOM: u32 = 0x54AA;
pub const ID_VIDEO_CROP_TOP: u32 = 0x54BB;
pub const ID_VIDEO_CROP_LEFT: u32 = 0x54CC;
pub const ID_VIDEO_CROP_RIGHT: u32 = 0x54DD;
pub const ID_VIDEO_PROJECTION: u32 = 0x7670;
pub const ID_PROJECTION_TYPE: u32 = 0x7671;
pub const ID_PROJECTION_POSE_YAW: u32 = 0x7673;
pub const ID_PROJECTION_POSE_PITCH: u32 = 0x7674;
pub const ID_PROJECTION_POSE_ROLL: u32 = 0x7675;
pub const ID_VIDEO_COLOUR: u32 = 0x55B0;
pub const ID_VIDEO_TRANSFER_CHARACTERISTICS: u32 = 0x55BA;
pub const ID_AUDIO_SAMPLING_FREQ: u32 = 0xB5;
pub const ID_AUDIO_BIT_DEPTH: u32 = 0x6264;
pub const ID_AUDIO_CHANNELS: u32 = 0x9F;
pub const ID_TRACK_NUMBER: u32 = 0xD7;
pub const ID_TRACK_UID: u32 = 0x73C5;
pub const ID_TRACK_TYPE: u32 = 0x83;
pub const ID_TRACK_VIDEO: u32 = 0xE0;
pub const ID_TRACK_AUDIO: u32 = 0xE1;
pub const ID_TRACK_CODEC_ID: u32 = 0x86;
pub const ID_TRACK_CODEC_PRIVATE: u32 = 0x63A2;
pub const ID_TRACK_DEFAULT_DURATION: u32 = 0x23E383;
pub const ID_TRACK_ENTRY: u32 = 0xAE;
pub const ID_TRACK_CODEC_DELAY: u32 = 0x56AA;
pub const ID_CONTENT_ENCODINGS: u32 = 0x6D80;
pub const ID_CONTENT_ENCODING: u32 = 0x6240;
pub const ID_CONTENT_ENCODING_SCOPE: u32 = 0x5032;
pub const ID_CONTENT_ENCODING_TYPE: u32 = 0x5033;
pub const ID_CONTENT_COMPRESSION: u32 = 0x5034;
pub const ID_CONTENT_COMP_ALGO: u32 = 0x4254;
pub const ID_CONTENT_COMP_SETTINGS: u32 = 0x4255;
pub const ID_CONTENT_ENCRYPTION: u32 = 0x5035;
pub const ID_TRACK_LANGUAGE: u32 = 0x22B59C;
pub const ID_TRACK_NAME: u32 = 0x536E;
pub const ID_TRACK_FLAG_DEFAULT: u32 = 0x88;
pub const ID_TRACK_FLAG_FORCED: u32 = 0x55AA;
pub const ID_TRACK_FLAG_HEARING_IMPAIRED: u32 = 0x55AB;
pub const ID_BLOCK_ADDITION_MAPPING: u32 = 0x41E4;
pub const ID_BLOCK_ADD_ID_TYPE: u32 = 0x41E7;
pub const ID_BLOCK_ADD_ID_EXTRA_DATA: u32 = 0x41ED;
pub const ID_CUE_TIME: u32 = 0xB3;
pub const ID_CUE_TRACK_POSITIONS: u32 = 0xB7;
pub const ID_CUE_TRACK: u32 = 0xF7;
pub const ID_CUE_CLUSTER_POSITION: u32 = 0xF1;
pub const ID_CUE_RELATIVE_POSITION: u32 = 0xF0;
pub const ID_CUE_POINT: u32 = 0xBB;
pub const ID_CLUSTER_TIMECODE: u32 = 0xE7;
pub const ID_SIMPLE_BLOCK: u32 = 0xA3;
pub const ID_BLOCK_GROUP: u32 = 0xA0;
pub const ID_BLOCK: u32 = 0xA1;
pub const ID_REFERENCE_BLOCK: u32 = 0xFB;
pub const ID_BLOCK_DURATION: u32 = 0x9B;
pub const ID_CLUSTER: u32 = 0x1F43B675;
pub const ID_SEGMENT: u32 = 0x18538067;
pub const ID_INFO: u32 = 0x1549A966;
pub const ID_TRACKS: u32 = 0x1654AE6B;
pub const ID_CUES: u32 = 0x1C53BB6B;
pub const IDEBML: u32 = 0x1A45DFA3;
pub const ID_TITLE: u32 = 0x7BA9;
pub const ID_MUXING_APP: u32 = 0x4D80;
pub const ID_WRITING_APP: u32 = 0x5741;
pub const ID_DATE_UTC: u32 = 0x4461;
pub const ID_TAGS: u32 = 0x1254C367;
pub const ID_TAG: u32 = 0x7373;
pub const ID_TARGETS: u32 = 0x63C0;
pub const ID_TARGET_TYPE: u32 = 0x63CA;
pub const ID_TARGET_VALUE: u32 = 0x68CA;
pub const ID_TAG_TRACK_UID: u32 = 0x63C5;
pub const ID_SIMPLE_TAG: u32 = 0x67C8;
pub const ID_TAG_NAME: u32 = 0x45A3;
pub const ID_TAG_STRING: u32 = 0x4487;
pub const ID_TAG_LANGUAGE: u32 = 0x447A;
pub const ID_TAG_DEFAULT: u32 = 0x4484;
pub const ID_CHAPTERS: u32 = 0x1043A770;
pub const ID_EDITION_ENTRY: u32 = 0x45B9;
pub const ID_CHAPTER_ATOM: u32 = 0xB6;
pub const ID_CHAPTER_UID: u32 = 0x73C4;
pub const ID_CHAPTER_START: u32 = 0x91;
pub const ID_CHAPTER_END: u32 = 0x92;
pub const ID_CHAPTER_HIDDEN: u32 = 0x98;
pub const ID_CHAPTER_DISPLAY: u32 = 0x80;
pub const ID_CHAP_STRING: u32 = 0x85;
pub const ID_CHAP_LANGUAGE: u32 = 0x437C;
pub const ID_ATTACHMENTS: u32 = 0x1941A469;
pub const ID_ATTACHED_FILE: u32 = 0x61A7;
pub const ID_FILE_DESCRIPTION: u32 = 0x467E;
pub const ID_FILE_NAME: u32 = 0x466E;
pub const ID_FILE_MEDIA_TYPE: u32 = 0x4660;
pub const ID_FILE_DATA: u32 = 0x465C;
pub const TRACK_TYPE_VIDEO: u32 = 0x1;
pub const TRACK_TYPE_AUDIO: u32 = 0x2;
pub const TRACK_TYPE_SUBTITLE: u32 = 0x11;
pub const FORMAT_AVC1: u32 = 0x31637661;
pub const FORMAT_HVC1: u32 = 0x31637668;
pub(super) use crate::codec::FORMAT_DVH1;
pub const FORMAT_MP4_A: u32 = 0x6134706d;
pub const FORMAT_AC3: u32 = 0x332D6361;
pub const FORMAT_EAC3: u32 = 0x332D6365;
pub const FORMAT_OPUS: u32 = 0x7375704F;
pub const FORMAT_FLAC: u32 = 0x43614C66;
pub const FORMAT_ALAC: u32 = 0x63616C61;

#[derive(Clone, Copy, Debug)]
pub struct CodecType {
    pub mkv_codec_id: &'static str,
    pub codec: media::CodecId,
    pub format: u32,
    pub extra_data_required: bool,
}
pub const CODEC_TYPES: &[CodecType] = &[
    CodecType {
        mkv_codec_id: "V_MPEG4/ISO/AVC",
        codec: media::CodecId::AVC,
        format: FORMAT_AVC1,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "V_MPEGH/ISO/HEVC",
        codec: media::CodecId::HEVC,
        format: FORMAT_HVC1,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "V_VP8",
        codec: media::CodecId::VP8,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_VP9",
        codec: media::CodecId::VP9,
        format: crate::codec::FORMAT_VP09,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_AV1",
        codec: media::CodecId::AV1,
        format: crate::codec::FORMAT_AV01,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_MPEG2",
        codec: media::CodecId::MPEG2,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_MPEG4/ISO/SP",
        codec: media::CodecId::MPEG4,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_MPEG4/ISO/ASP",
        codec: media::CodecId::MPEG4,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "V_MPEG4/ISO/AP",
        codec: media::CodecId::MPEG4,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_AAC",
        codec: media::CodecId::AAC,
        format: FORMAT_MP4_A,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "A_MPEG/L3",
        codec: media::CodecId::MP3,
        format: FORMAT_MP4_A,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_VORBIS",
        codec: media::CodecId::Vorbis,
        format: 0,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "A_OPUS",
        codec: media::CodecId::Opus,
        format: FORMAT_OPUS,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "A_AC3",
        codec: media::CodecId::AC3,
        format: FORMAT_AC3,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_EAC3",
        codec: media::CodecId::EAC3,
        format: FORMAT_EAC3,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_DTS",
        codec: media::CodecId::DTS,
        format: FORMAT_MP4_A,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_FLAC",
        codec: media::CodecId::FLAC,
        format: FORMAT_FLAC,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "A_TRUEHD",
        codec: media::CodecId::TrueHD,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_PCM/INT/LIT",
        codec: media::CodecId::PCM,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_PCM/INT/BIG",
        codec: media::CodecId::PCM,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_PCM/FLOAT/IEEE",
        codec: media::CodecId::PCM,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "A_ALAC",
        codec: media::CodecId::ALAC,
        format: FORMAT_ALAC,
        extra_data_required: true,
    },
    CodecType {
        mkv_codec_id: "A_MPEG/L2",
        codec: media::CodecId::MP2,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_TEXT/UTF8",
        codec: media::CodecId::SRT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_TEXT/ASS",
        codec: media::CodecId::ASS,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_TEXT/SSA",
        codec: media::CodecId::SSA,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_TEXT/WEBVTT",
        codec: media::CodecId::WebVTT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "D_WEBVTT/SUBTITLES",
        codec: media::CodecId::WebVTT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "D_WEBVTT/CAPTIONS",
        codec: media::CodecId::WebVTT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "D_WEBVTT/DESCRIPTIONS",
        codec: media::CodecId::WebVTT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "D_WEBVTT/METADATA",
        codec: media::CodecId::WebVTT,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_HDMV/PGS",
        codec: media::CodecId::PGS,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_VOBSUB",
        codec: media::CodecId::VobSub,
        format: 0,
        extra_data_required: false,
    },
    CodecType {
        mkv_codec_id: "S_DVBSUB",
        codec: media::CodecId::DVBSub,
        format: 0,
        extra_data_required: false,
    },
];
/// The codec of a track. `private` is its CodecPrivate as stored: a
/// `V_MS/VFW/FOURCC` track names its codec there, in the `biCompression` of a
/// BITMAPINFOHEADER.
pub fn lookup_codec(id: &[u8], private: &[u8]) -> Option<&'static CodecType> {
    let id = if id == b"V_MS/VFW/FOURCC" {
        match &private.get(16..20)?.to_ascii_uppercase()[..] {
            b"WVC1" => return Some(&VC1),
            b"XVID" | b"DIVX" | b"DX50" | b"FMP4" | b"MP4V" => &b"V_MPEG4/ISO/ASP"[..],
            b"MPG2" => &b"V_MPEG2"[..],
            _ => return None,
        }
    } else {
        id
    };
    CODEC_TYPES
        .iter()
        .find(|entry| entry.mkv_codec_id.as_bytes() == id)
}
/// VC-1 has no codec id of its own in Matroska.
const VC1: CodecType = CodecType {
    mkv_codec_id: "V_MS/VFW/FOURCC",
    codec: media::CodecId::VC1,
    format: 0,
    extra_data_required: false,
};
pub const MAX_LACES: usize = 256;
pub const READ_FRAMES_EXTRA_SIZE: u64 = 51;
pub const MAX_SUBTITLE_BLOCKS: usize = 20000;
pub const MAX_SUBTITLE_PAYLOAD_BYTES: usize = 16 << 20;
/// The largest unpacked CodecPrivate.
pub const MAX_UNPACKED_CODEC_PRIVATE: usize = 4 << 20;
pub const NANOS_PER_SEC: u64 = 1_000_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_video_codecs_have_names() {
        let codec =
            |id: &str, private: &[u8]| lookup_codec(id.as_bytes(), private).map(|c| c.codec);
        assert_eq!(codec("V_MPEG2", b""), Some(media::CodecId::MPEG2));
        assert_eq!(codec("V_MPEG4/ISO/ASP", b""), Some(media::CodecId::MPEG4));
        // A Video for Windows track names its codec in its private data.
        let vfw = |fourcc: &[u8; 4]| {
            let mut header = vec![0; 40];
            header[16..20].copy_from_slice(fourcc);
            codec("V_MS/VFW/FOURCC", &header)
        };
        assert_eq!(vfw(b"WVC1"), Some(media::CodecId::VC1));
        assert_eq!(vfw(b"XVID"), Some(media::CodecId::MPEG4));
        assert_eq!(vfw(b"divx"), Some(media::CodecId::MPEG4));
        assert_eq!(vfw(b"MPG2"), Some(media::CodecId::MPEG2));
        assert_eq!(vfw(b"CVID"), None);
        assert_eq!(codec("V_MS/VFW/FOURCC", b"short"), None);
    }
}
