use super::*;

// These request classes and flags use the same numeric values as httpx.
// The handler-bearing request descriptor will be attached when httpx is ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestClass {
    Manifest = 1,
    Segment = 2,
    Other = 8,
}
pub const REQ_SINGLE_TRACK: u32 = 0x01;
pub const REQ_SINGLE_TRACK_PER_MEDIA_TYPE: u32 = 0x02;
pub const REQ_TIME_DEPENDENT_ON_LIVE: u32 = 0x04;
pub const REQ_PARSE_ALL_CLIPS: u32 = 0x08;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub flags: u32,
    pub parse_type: u32,
    pub class: RequestClass,
    pub codecs_mask: u64,
    pub timescale: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Master,
    Index,
    Iframes,
    EncryptionKey,
    TsSegment,
    Fmp4Segment,
    VttSegment,
    Fmp4Init,
}
pub fn descriptor(kind: RequestKind) -> Descriptor {
    use media::*;
    let mp4 = supported_codecs_mp4();
    let ts = supported_codecs_ts();
    let all = mp4 | ts;
    let vtt = codec_flag(CodecId::WebVTT);
    let (flags, parse_type, class, codecs_mask, timescale) = match kind {
        RequestKind::Master => (
            0,
            PARSE_FLAG_DURATION_LIMITS_AND_TOTAL_SIZE
                | PARSE_FLAG_KEY_FRAME_BITRATE
                | PARSE_FLAG_CODEC_NAME
                | PARSE_FLAG_PARSED_EXTRA_DATA_SIZE
                | PARSE_FLAG_CODEC_TRANSFER_CHR,
            RequestClass::Other,
            all | vtt,
            HLS_TIMESCALE,
        ),
        RequestKind::Index => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE | REQ_TIME_DEPENDENT_ON_LIVE,
            PARSE_BASIC_METADATA_ONLY,
            RequestClass::Manifest,
            all | vtt,
            HLS_TIMESCALE,
        ),
        RequestKind::Iframes => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE | REQ_PARSE_ALL_CLIPS,
            PARSE_FLAG_FRAMES_ALL_EXCEPT_OFFSETS | PARSE_FLAG_PARSED_EXTRA_DATA_SIZE,
            RequestClass::Other,
            all,
            HLS_TIMESCALE,
        ),
        RequestKind::EncryptionKey => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE,
            PARSE_BASIC_METADATA_ONLY,
            RequestClass::Other,
            all,
            HLS_TIMESCALE,
        ),
        RequestKind::TsSegment => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE,
            PARSE_FLAG_FRAMES_ALL | PARSE_FLAG_PARSED_EXTRA_DATA | PARSE_FLAG_INITIAL_PTS_DELAY,
            RequestClass::Segment,
            ts,
            HLS_TIMESCALE,
        ),
        RequestKind::Fmp4Segment => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE,
            PARSE_FLAG_FRAMES_ALL | PARSE_FLAG_INITIAL_PTS_DELAY,
            RequestClass::Segment,
            mp4,
            HLS_TIMESCALE,
        ),
        RequestKind::VttSegment => (
            REQ_SINGLE_TRACK,
            PARSE_FLAG_FRAMES_ALL | PARSE_FLAG_EXTRA_DATA,
            RequestClass::Segment,
            vtt,
            WEBVTT_TIMESCALE,
        ),
        RequestKind::Fmp4Init => (
            REQ_SINGLE_TRACK_PER_MEDIA_TYPE,
            PARSE_BASIC_METADATA_ONLY | PARSE_FLAG_SAVE_RAW_ATOMS,
            RequestClass::Other,
            mp4,
            HLS_TIMESCALE,
        ),
    };
    Descriptor {
        flags,
        parse_type,
        class,
        codecs_mask,
        timescale,
    }
}
