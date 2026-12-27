//! Parses decoder configuration records and derives RFC 6381 codec names.
//! Port of vod/codec_config.c (645 LOC) plus the transfer-characteristics
//! helpers in vod/avc_parser.c / vod/hevc_parser.c and the esds/dOps walk in
//! vod/mp4/mp4_parser.c:2042-2213.
//!
//! Why it is its own package: both demuxers need it and neither owns it. The
//! MP4 reader extracts avcC/hvcC/esds out of stsd (mp4_parser.c:2000-2313), the
//! MKV reader passes CodecPrivate through (or synthesises dac3/dec3/dOps), and
//! both must produce the same codec_id + extra_data bytes for the same source,
//! or the init segment and the m3u8 CODECS string diverge from the reference.

use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::media::{CodecId, MediaInfo, MediaType};

mod ac3;
mod adts;
mod avc_hevc;
mod dts;
mod vp9;

#[cfg(test)]
mod codec_tests;
#[cfg(test)]
mod dts_tests;
#[cfg(test)]
mod probe_names_tests;

pub use ac3::{atmos_objects, parse_ac3_frame, parse_eac3_frame, DolbyConfig};
pub use adts::*;
pub use avc_hevc::*;
pub use dts::*;
pub use vp9::{vp9_codec_name, vpcc_from_key_frame};

sentinel!(
    /// The Rust spelling of VOD_BAD_DATA: the configuration record is truncated
    /// or structurally invalid.
    pub ERR_BAD_DATA, "codec: bad data"
);

/// `fmt.Errorf("%w: ...", ErrBadData, ...)`.
pub(crate) fn bad(msg: impl std::fmt::Display) -> Error {
    Error::wrap(format!("codec: bad data: {msg}"), &ERR_BAD_DATA)
}

/// The parsed avcC record (codec_config.c:AVCDecoderConfigurationRecord).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvcDecoderConfig {
    pub profile: u8,
    pub level: u8,
    pub profile_compat: u8,
    /// (nula_length_size & 3) + 1
    pub nal_packet_size_length: u32,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    pub transfer_characteristics: u8,
}

/// The parsed hvcC record (bit-reader port of GPAC's gf_odf_hevc_cfg_read_bs;
/// see CONTEXT.md §2.2 for the field order).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HvcnDecoderConfig {
    pub general_profile_space: u8,
    pub general_profile_idc: u8,
    pub general_tier_flag: bool,
    pub general_compat_flags: u32,
    pub progressive_source: bool,
    pub interlaced_source: bool,
    pub non_packed_constraint: bool,
    pub frame_only_constraint: bool,
    /// Only the lowest 44 bits used.
    pub constraint_indicator_flags: u64,
    pub level_idc: u8,
    pub nal_packet_size_length: u32,
    /// By NAL unit type.
    pub arrays: BTreeMap<u8, Vec<Vec<u8>>>,

    /// The sequence in which the NAL arrays appeared in the hvcC box. The
    /// reference writes these arrays in box order (hevc_parser.c walks them in
    /// order), so anything that concatenates NAL units - Annex-B extra data,
    /// the TS path's inlined parameter sets - must iterate `order`, or the
    /// output bytes change. Keeping the map as well serves lookups by type.
    pub order: Vec<u8>,
}

/// The parsed esds DecSpecificDescr (codec_config.c).
///
/// `object_type` is the ASC audioObjectType with the 31-escape resolved
/// (codec_config_mp4a_config_parse, codec_config.c:605). `object_type_id` is
/// NOT set by `parse_audio_specific_config`: in the C it lives in a different
/// struct (media_info_t.u.audio.object_type_id) and comes from the esds
/// DecConfig descriptor (0x40 for AAC, mp4_parser.c:2094) or is fixed by the
/// MKV reader (0x40 for A_AAC, 0x69/0x6B for MP3, mkv_format.c:922-935). The
/// demuxer assigns it after the esds walk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSpecificConfig {
    /// From the esds DecConfig descriptor, set by the demuxer.
    pub object_type_id: u8,
    /// ASC audioObjectType, 31 => escape, 32+next 6 bits.
    pub object_type: u8,
    pub sample_rate: u32,
    pub channels: u16,
}

/// The MPEG-4 Audio sampling-frequency table indexed by the 4-bit
/// sample_rate_index. Index 15 means the rate follows explicitly in 24 bits; 13
/// and 14 are reserved.
const AAC_SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// Indexed by the 4-bit channel_configuration (codec_config.c:14-34).
const AAC_CHANNEL_COUNTS: [u16; 8] = [0, 1, 2, 3, 4, 5, 6, 8];

const AAC_CHANNEL_LAYOUTS: [u64; 8] = [
    0,
    CH_LAYOUT_MONO,
    CH_LAYOUT_STEREO,
    CH_LAYOUT_SURROUND,
    CH_LAYOUT_4POINT0,
    CH_LAYOUT_5POINT0_BACK,
    CH_LAYOUT_5POINT1_BACK,
    CH_LAYOUT_7POINT1_WIDE_BACK,
];

// Channel layout bits, aligned with ffmpeg AV_CH_* (vod/media_format.h:86-119).
pub const CH_FRONT_LEFT: u64 = 0x00000001;
pub const CH_FRONT_RIGHT: u64 = 0x00000002;
pub const CH_FRONT_CENTER: u64 = 0x00000004;
pub const CH_LOW_FREQUENCY: u64 = 0x00000008;
pub const CH_BACK_LEFT: u64 = 0x00000010;
pub const CH_BACK_RIGHT: u64 = 0x00000020;
pub const CH_FRONT_LEFT_OF_CENTER: u64 = 0x00000040;
pub const CH_FRONT_RIGHT_OF_CENTER: u64 = 0x00000080;
pub const CH_BACK_CENTER: u64 = 0x00000100;
pub const CH_SIDE_LEFT: u64 = 0x00000200;
pub const CH_SIDE_RIGHT: u64 = 0x00000400;
pub const CH_TOP_CENTER: u64 = 0x00000800;
pub const CH_TOP_FRONT_LEFT: u64 = 0x00001000;
pub const CH_TOP_FRONT_CENTER: u64 = 0x00002000;
pub const CH_TOP_FRONT_RIGHT: u64 = 0x00004000;
pub const CH_TOP_BACK_LEFT: u64 = 0x00008000;
pub const CH_TOP_BACK_CENTER: u64 = 0x00010000;
pub const CH_TOP_BACK_RIGHT: u64 = 0x00020000;
pub const CH_WIDE_LEFT: u64 = 0x0000000080000000;
pub const CH_WIDE_RIGHT: u64 = 0x0000000100000000;
pub const CH_SURROUND_DIRECT_LEFT: u64 = 0x0000000200000000;
pub const CH_SURROUND_DIRECT_RIGHT: u64 = 0x0000000400000000;
pub const CH_LOW_FREQUENCY_2: u64 = 0x0000000800000000;

// Channel layout composites (vod/media_format.h:110-119).
pub const CH_LAYOUT_MONO: u64 = CH_FRONT_CENTER;
pub const CH_LAYOUT_STEREO: u64 = CH_FRONT_LEFT | CH_FRONT_RIGHT;
pub const CH_LAYOUT_SURROUND: u64 = CH_LAYOUT_STEREO | CH_FRONT_CENTER;
pub const CH_LAYOUT_2_1: u64 = CH_LAYOUT_STEREO | CH_BACK_CENTER;
pub const CH_LAYOUT_4POINT0: u64 = CH_LAYOUT_SURROUND | CH_BACK_CENTER;
pub const CH_LAYOUT_2_2: u64 = CH_LAYOUT_STEREO | CH_SIDE_LEFT | CH_SIDE_RIGHT;
pub const CH_LAYOUT_5POINT0: u64 = CH_LAYOUT_SURROUND | CH_SIDE_LEFT | CH_SIDE_RIGHT;
pub const CH_LAYOUT_5POINT0_BACK: u64 = CH_LAYOUT_SURROUND | CH_BACK_LEFT | CH_BACK_RIGHT;
pub const CH_LAYOUT_5POINT1_BACK: u64 = CH_LAYOUT_5POINT0_BACK | CH_LOW_FREQUENCY;
pub const CH_LAYOUT_7POINT1_WIDE_BACK: u64 =
    CH_LAYOUT_5POINT1_BACK | CH_FRONT_LEFT_OF_CENTER | CH_FRONT_RIGHT_OF_CENTER;

/// Names a channel-layout bitmask the way ffprobe does ("mono", "stereo",
/// "5.1", ...). It returns "" for a zero or unknown mask, so callers can fall
/// back to the channel count.
pub fn channel_layout_name(layout: u64) -> &'static str {
    match layout {
        CH_LAYOUT_MONO => "mono",
        CH_LAYOUT_STEREO => "stereo",
        CH_LAYOUT_SURROUND => "3.0",
        CH_LAYOUT_2_1 => "2.1",
        CH_LAYOUT_4POINT0 => "4.0",
        CH_LAYOUT_2_2 => "quad(side)",
        CH_LAYOUT_5POINT0 => "5.0",
        CH_LAYOUT_5POINT0_BACK => "5.0(back)",
        CH_LAYOUT_5POINT1_BACK => "5.1",
        CH_LAYOUT_7POINT1_WIDE_BACK => "7.1",
        _ => "",
    }
}

/// Maps an ASC channel_configuration to count and layout. Configurations >= 8
/// leave both zero, matching the C which only assigns when channel_config < 8
/// (codec_config.c:634).
pub fn aac_channels(channel_config: u8) -> (u16, u64) {
    if channel_config < 8 {
        (
            AAC_CHANNEL_COUNTS[channel_config as usize],
            AAC_CHANNEL_LAYOUTS[channel_config as usize],
        )
    } else {
        (0, 0)
    }
}

/// Maps the (acmod, lfeon) pair plus dependent-substream channel locations to a
/// layout bitmask (mp4_parser_get_ac3_channel_layout, mp4_parser.c:2124).
fn acmod_channel_layout(acmod: u8, lfeon: u8, chan_loc: u16) -> u64 {
    const ACMOD_TABLE: [u64; 8] = [
        CH_LAYOUT_STEREO,
        CH_LAYOUT_MONO,
        CH_LAYOUT_STEREO,
        CH_LAYOUT_SURROUND,
        CH_LAYOUT_2_1,
        CH_LAYOUT_4POINT0,
        CH_LAYOUT_2_2,
        CH_LAYOUT_5POINT0,
    ];
    const LFE_TABLE: [u64; 2] = [0, CH_LOW_FREQUENCY];
    const CHAN_LOC_TABLE: [u64; 9] = [
        CH_FRONT_LEFT_OF_CENTER | CH_FRONT_RIGHT_OF_CENTER,
        CH_BACK_LEFT | CH_BACK_RIGHT,
        CH_BACK_CENTER,
        CH_TOP_CENTER,
        CH_SURROUND_DIRECT_LEFT | CH_SURROUND_DIRECT_RIGHT,
        CH_WIDE_LEFT | CH_WIDE_RIGHT,
        CH_TOP_FRONT_LEFT | CH_TOP_FRONT_RIGHT,
        CH_TOP_FRONT_CENTER,
        CH_LOW_FREQUENCY_2,
    ];
    let mut result: u64 = 0;
    if acmod < 8 {
        result = ACMOD_TABLE[acmod as usize];
    }
    if lfeon < 2 {
        result |= LFE_TABLE[lfeon as usize];
    }
    for (i, loc) in CHAN_LOC_TABLE.iter().enumerate() {
        if chan_loc & (1 << i) != 0 {
            result |= loc;
        }
    }
    result
}

/// Ports vod_get_number_of_set_bits64 (vod/common.c).
fn popcount64(v: u64) -> u16 {
    v.count_ones() as u16
}

/// Derives channel count and layout from a dac3 box payload
/// (mp4_parser_parse_audio_atoms, mp4_parser.c:2238-2251). A payload of 1 byte
/// or less leaves both zero: the C returns VOD_OK without assigning anything.
pub fn channels_from_dac3(payload: &[u8]) -> (u16, u64) {
    if payload.len() <= 1 {
        return (0, 0);
    }
    let acmod = (payload[1] >> 3) & 0x7;
    let lfeon = (payload[1] >> 2) & 0x1;
    let layout = acmod_channel_layout(acmod, lfeon, 0);
    (popcount64(layout), layout)
}

/// Derives channel count and layout from a dec3 box payload
/// (mp4_parser.c:2253-2280). A payload of 3 bytes or less leaves both zero.
pub fn channels_from_dec3(payload: &[u8]) -> (u16, u64) {
    if payload.len() <= 3 {
        return (0, 0);
    }
    let acmod = (payload[3] >> 1) & 0x7;
    let lfeon = payload[3] & 0x1;
    let mut chan_loc: u16 = 0;
    if payload.len() > 5 && (payload[4] >> 1) & 0xf != 0 {
        // num_dep_sub
        chan_loc = ((payload[4] & 0x1) as u16) << 8 | payload[5] as u16;
    }
    let layout = acmod_channel_layout(acmod, lfeon, chan_loc);
    (popcount64(layout), layout)
}

/// Bits put together from the most significant one, padded with 0.
#[derive(Default)]
pub(crate) struct BitWriter {
    pub(crate) bytes: Vec<u8>,
    used: usize,
}

impl BitWriter {
    pub(crate) fn put(&mut self, value: u32, bits: u32) {
        for i in (0..bits).rev() {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = (value >> i & 1) as u8;
            *self.bytes.last_mut().expect("a byte was pushed") |= bit << (7 - self.used % 8);
            self.used += 1;
        }
    }
}

/// A port of bit_reader_state_t (vod/bit_read_stream.h:8-12). Reads past the
/// end set eof and return zero bits, exactly like read_stream_get_byte
/// (vod/read_stream.h:27-36).
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    /// Next byte to load.
    pos: usize,
    cur: u8,
    /// Bits remaining in cur; <=0 means load a new byte.
    bits_left: i32,
    pub(crate) eof: bool,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> BitReader<'a> {
        BitReader {
            data,
            pos: 0,
            cur: 0,
            bits_left: 0,
            eof: false,
        }
    }

    pub(crate) fn get_one(&mut self) -> u32 {
        if self.bits_left <= 0 {
            if self.pos >= self.data.len() {
                self.eof = true;
                self.cur = 0;
            } else {
                self.cur = self.data[self.pos];
                self.pos += 1;
            }
            self.bits_left = 8;
        }
        self.bits_left -= 1;
        ((self.cur >> self.bits_left) & 1) as u32
    }

    /// Reads count bits, MSB first (bit_read_stream_get, bit_read_stream.h:58).
    pub(crate) fn get(&mut self, mut count: i64) -> u32 {
        let mut result: u32 = 0;
        while count > 0 {
            result = (result << 1) | self.get_one();
            count -= 1;
        }
        result
    }

    /// Reads count bits into a u64 (bit_read_stream_get_long,
    /// bit_read_stream.h:77).
    pub(crate) fn get_long(&mut self, mut count: i64) -> u64 {
        let mut result: u64 = 0;
        while count > 0 {
            result = (result << 1) | self.get_one() as u64;
            count -= 1;
        }
        result
    }

    /// Advances count bits (bit_read_stream_skip, bit_read_stream.h:42).
    pub(crate) fn skip(&mut self, mut count: i64) {
        while count > 0 && !self.eof {
            self.get_one();
            count -= 1;
        }
    }

    /// Reads an unsigned Exp-Golomb code (bit_read_stream_get_unsigned_exp,
    /// vod/avc_hevc_parser.h:32).
    pub(crate) fn get_ue(&mut self) -> u32 {
        let mut zeros: i64 = 0;
        while self.get_one() == 0 && !self.eof {
            zeros += 1;
        }
        if zeros >= 32 {
            // No field is that large.
            self.eof = true;
            return 0;
        }
        (1 << zeros) - 1 + self.get(zeros)
    }

    /// Skips an unsigned Exp-Golomb code.
    pub(crate) fn skip_ue(&mut self) {
        let mut zeros: i64 = 0;
        while self.get_one() == 0 && !self.eof {
            zeros += 1;
        }
        self.skip(zeros);
    }

    /// Reads a signed Exp-Golomb code (bit_read_stream_get_signed_exp,
    /// vod/avc_hevc_parser.h:42).
    pub(crate) fn get_se(&mut self) -> i32 {
        let v = self.get_ue();
        let half = v.div_ceil(2) as i32;
        if v & 1 != 0 {
            half
        } else {
            -half
        }
    }

    /// Skips a signed Exp-Golomb code.
    pub(crate) fn skip_se(&mut self) {
        self.get_se();
    }

    /// The offset of the first unread byte: if bits remain in the current byte,
    /// that byte is only partially consumed, so the caller's end-of-header
    /// lands one byte back. This mirrors `*end_pos = reader.stream.cur_pos +
    /// (reader.cur_bit >= 0 ? 1 : 0)` (codec_config.c:204-207): cur_pos there
    /// already points past the loaded byte, so end = pos when byte-aligned.
    pub(crate) fn byte_pos(&self) -> usize {
        self.pos
    }
}

/// Strips 0x03 emulation-prevention bytes, port of
/// avc_hevc_parser_emulation_prevention_decode (vod/avc_hevc_parser.c:92). When
/// the buffer needs no stripping the input is used as-is (zero copy, same as
/// the C which inits the reader directly on the buffer).
pub(crate) fn emulation_prevention_decode(buf: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let limit = buf.len() as isize - 2;
    let mut needs_strip = false;
    let mut i = 0isize;
    while i < limit {
        let u = i as usize;
        if buf[u] == 0 && buf[u + 1] == 0 && buf[u + 2] == 3 {
            needs_strip = true;
            break;
        }
        i += 1;
    }
    if !needs_strip {
        return std::borrow::Cow::Borrowed(buf);
    }
    let mut out: Vec<u8> = Vec::with_capacity(buf.len());
    let mut i = 0isize;
    while i < limit {
        let u = i as usize;
        if buf[u] == 0 && buf[u + 1] == 0 && buf[u + 2] == 3 {
            out.push(0);
            out.push(0);
            i += 3;
        } else {
            out.push(buf[u]);
            i += 1;
        }
    }
    out.extend_from_slice(&buf[i as usize..]);
    std::borrow::Cow::Owned(out)
}

/// Ports avc_hevc_parser_rbsp_trailing_bits (vod/avc_hevc_parser.c:3): a one
/// bit followed by zero bits to end of data.
pub(crate) fn rbsp_trailing_bits(r: &mut BitReader<'_>) -> bool {
    if r.eof {
        return false;
    }
    if r.get_one() != 1 {
        return false;
    }
    while !r.eof {
        if r.get_one() != 0 {
            return false;
        }
    }
    true
}

/// Parses an avcC record (codec_config_avcc_get_nal_units,
/// vod/codec_config.c:37). `data` is the avcC box payload: a 5-byte header
/// (version, profile, compatibility, level, nula_length_size) followed by the
/// SPS array then the PPS array, each a count byte (low 5 bits) of BE16-sized
/// units.
pub fn parse_avcc(data: &[u8]) -> Result<AvcDecoderConfig> {
    if data.len() < 5 {
        // sizeof(avcc_config_t), codec_config.c:54
        return Err(bad(format!("avcC size {} too small", data.len())));
    }
    let mut cfg = AvcDecoderConfig {
        profile: data[1],
        profile_compat: data[2],
        level: data[3],
        nal_packet_size_length: (data[4] & 0x3) as u32 + 1,
        ..Default::default()
    };
    let mut cur = &data[5..];
    for i in 0..2 {
        // once for SPS, once for PPS
        if cur.is_empty() {
            return Err(bad("avcC overflow while reading unit count"));
        }
        let mut count = (cur[0] & 0x1f) as i32;
        cur = &cur[1..];
        while count > 0 {
            if cur.len() < 2 {
                return Err(bad("avcC overflow while reading unit size"));
            }
            let size = (cur[0] as usize) << 8 | cur[1] as usize;
            cur = &cur[2..];
            if cur.len() < size {
                return Err(bad(format!("avcC unit size {size} overflows buffer")));
            }
            let unit = cur[..size].to_vec();
            cur = &cur[size..];
            if i == 0 {
                cfg.sps.push(unit);
            } else {
                cfg.pps.push(unit);
            }
            count -= 1;
        }
    }
    Ok(cfg)
}

/// Parses an hvcC record: the fixed bit-reader header (port of
/// codec_config_hevc_config_parse, codec_config.c:146, itself from GPAC's
/// gf_odf_hevc_cfg_read_bs) followed by the NAL-unit arrays
/// (codec_config_hevc_get_nal_units, codec_config.c:213). `data` is the hvcC box
/// payload. The bit order is MSB-first; the header is exactly 22 bytes (176
/// bits), so the arrays start byte-aligned.
pub fn parse_hvcc(data: &[u8]) -> Result<HvcnDecoderConfig> {
    let mut r = BitReader::new(data);
    let mut cfg = HvcnDecoderConfig::default();
    let _ = r.get(8); // configurationVersion
    cfg.general_profile_space = r.get(2) as u8;
    let tier = r.get_one();
    cfg.general_tier_flag = tier != 0;
    cfg.general_profile_idc = r.get(5) as u8;
    cfg.general_compat_flags = r.get(32);
    cfg.progressive_source = r.get_one() != 0;
    cfg.interlaced_source = r.get_one() != 0;
    cfg.non_packed_constraint = r.get_one() != 0;
    cfg.frame_only_constraint = r.get_one() != 0;
    cfg.constraint_indicator_flags = r.get_long(44); // only lowest 44 bits used
    cfg.level_idc = r.get(8) as u8;
    r.skip(4);
    let _ = r.get(12); // min_spatial_segmentation_idc
    r.skip(6);
    let _ = r.get(2); // parallelismType
    r.skip(6);
    let _ = r.get(2); // chromaFormat
    r.skip(5);
    let _ = r.get(3); // luma_bit_depth_minus8
    r.skip(5);
    let _ = r.get(3); // chroma_bit_depth_minus8
    let _ = r.get(16); // avgFrameRate
    let _ = r.get(2); // constantFrameRate
    let _ = r.get(3); // numTemporalLayers
    let _ = r.get_one(); // temporalIdNested
    cfg.nal_packet_size_length = r.get(2) + 1;

    if r.eof {
        return Err(bad("hvcC overflow while parsing config"));
    }
    let start = r.byte_pos();

    if start >= data.len() {
        return Err(bad("hvcC overflow while reading type count"));
    }
    let mut cur = &data[start..];
    let mut type_count = cur[0] as i32;
    cur = &cur[1..];
    while type_count > 0 {
        if cur.len() < 3 {
            return Err(bad("hvcC overflow while reading type header"));
        }
        // Array header byte: 1 bit array_completeness, 1 bit reserved, 6 bit
        // NAL_unit_type. (The (b>>1)&0x3f mask in hevc_parser.c applies to the
        // NAL unit's own 2-byte header, read later; here the type sits in the
        // low 6 bits.)
        let nal_type = cur[0] & 0x3f;
        if !cfg.order.contains(&nal_type) {
            cfg.order.push(nal_type);
        }
        let mut count = (cur[1] as i32) << 8 | cur[2] as i32;
        cur = &cur[3..];
        while count > 0 {
            if cur.len() < 2 {
                return Err(bad("hvcC overflow while reading unit size"));
            }
            let size = (cur[0] as usize) << 8 | cur[1] as usize;
            cur = &cur[2..];
            if cur.len() < size {
                return Err(bad("hvcC unit overflows buffer"));
            }
            cfg.arrays
                .entry(nal_type)
                .or_default()
                .push(cur[..size].to_vec());
            cur = &cur[size..];
            count -= 1;
        }
        type_count -= 1;
    }
    Ok(cfg)
}

/// Flattens the avcC SPS/PPS arrays into a single 4-byte-length-prefixed
/// stream, which is what the reference uses as extra_data when
/// PARSE_FLAG_EXTRA_DATA_PARSE is set (codec_config_avcc_get_nal_units,
/// codec_config.c:37).
///
/// Byte-order note: the C writes `*((uint32_t*)p) = 0x01000000`, which on a
/// little-endian host emits the bytes 00 00 00 01.
pub fn nal_units_to_annex_b(cfg: &AvcDecoderConfig) -> Vec<u8> {
    let mut out = Vec::new();
    for arr in [&cfg.sps, &cfg.pps] {
        for unit in arr {
            out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            out.extend_from_slice(unit);
        }
    }
    out
}

/// Flattens the hvcC NAL arrays the same way (codec_config_hevc_get_nal_units,
/// codec_config.c:213). The reference walks the arrays in box order.
pub fn hvcc_nal_units(cfg: &HvcnDecoderConfig) -> Vec<u8> {
    let mut out = Vec::new();
    for nal_type in hvcc_order(cfg) {
        if let Some(units) = cfg.arrays.get(&nal_type) {
            for unit in units {
                out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
                out.extend_from_slice(unit);
            }
        }
    }
    out
}

/// The NAL array types in a deterministic order: box order when the parser
/// recorded it, otherwise sorted keys (synthetic configs built by tests).
pub(crate) fn hvcc_order(cfg: &HvcnDecoderConfig) -> Vec<u8> {
    if !cfg.order.is_empty() {
        return cfg.order.clone();
    }
    cfg.arrays.keys().copied().collect()
}

/// Parses an AudioSpecificConfig blob (codec_config_mp4a_config_parse,
/// codec_config.c:605): 5-bit object type (31 => escape, 32 + next 6 bits),
/// 4-bit sample-rate index (15 => explicit 24-bit rate), 4-bit channel
/// configuration.
pub fn parse_audio_specific_config(data: &[u8]) -> Result<AudioSpecificConfig> {
    let mut r = BitReader::new(data);
    let mut cfg = AudioSpecificConfig {
        object_type: r.get(5) as u8,
        ..Default::default()
    };
    if cfg.object_type == 31 {
        // AOT_ESCAPE, codec_config.c:12
        cfg.object_type = (32 + r.get(6)) as u8;
    }
    let sample_rate_index = r.get(4);
    if sample_rate_index == 0x0f {
        cfg.sample_rate = r.get(24);
    } else if (sample_rate_index as usize) < AAC_SAMPLE_RATES.len() {
        cfg.sample_rate = AAC_SAMPLE_RATES[sample_rate_index as usize];
    } else {
        return Err(bad(format!(
            "reserved sample rate index {sample_rate_index}"
        )));
    }
    let channel_config = r.get(4) as u8;
    if r.eof {
        return Err(bad("truncated AudioSpecificConfig"));
    }
    if (channel_config as usize) < AAC_CHANNEL_COUNTS.len() {
        cfg.channels = AAC_CHANNEL_COUNTS[channel_config as usize];
    }
    Ok(cfg)
}

// esds descriptor tags (ffmpeg names, vod/mp4/mp4_defs.h:95-100).
const ES_DESCR_TAG: i32 = 0x03;
const DEC_CONFIG_DESCR_TAG: i32 = 0x04;
const DEC_SPECIFIC_DESCR_TAG: i32 = 0x05;

/// The Rust spelling of simple_read_stream_t (vod/read_stream.h:20): reads
/// return zeros past the end, but unlike the C this walker treats truncation as
/// an error (fail closed).
struct EsdsReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> EsdsReader<'a> {
    fn byte(&mut self) -> Result<u8> {
        if self.pos >= self.data.len() {
            return Err(bad("esds truncated"));
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        if self.pos + n > self.data.len() {
            self.pos = self.data.len();
            return Err(bad("esds truncated"));
        }
        self.pos += n;
        Ok(())
    }

    /// Ports mp4_parser_read_descriptor_length (mp4_parser.c:2042, from
    /// ffmpeg's ff_mp4_read_descr_len): up to 4 bytes, 7 payload bits each,
    /// high bit means continue.
    fn read_descriptor_length(&mut self) -> Result<i64> {
        let mut length: i64 = 0;
        for _ in 0..4 {
            let c = self.byte()?;
            length = (length << 7) | (c & 0x7f) as i64;
            if c & 0x80 == 0 {
                break;
            }
        }
        Ok(length)
    }

    /// Ports mp4_parser_read_descriptor (mp4_parser.c:2059, from ffmpeg's
    /// ff_mp4_read_descr): one tag byte followed by the varint length.
    fn read_descriptor(&mut self) -> Result<(i32, i64)> {
        let c = self.byte()?;
        let tag = c as i32;
        let length = self.read_descriptor_length()?;
        Ok((tag, length))
    }
}

/// The audio parameters of a FLAC STREAMINFO block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlacStreamInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
}

/// Parses the STREAMINFO block at the start of a FLAC header: the Matroska
/// `A_FLAC` CodecPrivate (`fLaC` followed by the metadata blocks) or the same
/// blocks without the magic. Returns None when the first block is not a
/// complete STREAMINFO or its sample rate is 0.
pub fn parse_flac_streaminfo(data: &[u8]) -> Option<FlacStreamInfo> {
    let blocks = data.strip_prefix(b"fLaC").unwrap_or(data);
    let (header, rest) = blocks.split_at_checked(4)?;
    let len = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
    if header[0] & 0x7f != 0 || len < 34 || rest.len() < 34 {
        return None;
    }
    // 16+16 block sizes, 24+24 frame sizes, then 20 bits rate, 3 bits
    // channels-1, 5 bits bits-per-sample-1.
    let b = &rest[10..14];
    let sample_rate = (u32::from(b[0]) << 12) | (u32::from(b[1]) << 4) | (u32::from(b[2]) >> 4);
    if sample_rate == 0 {
        return None;
    }
    Some(FlacStreamInfo {
        sample_rate,
        channels: u16::from((b[2] >> 1) & 7) + 1,
        bits_per_sample: (u16::from(b[2] & 1) << 4 | u16::from(b[3] >> 4)) + 1,
    })
}

/// Walks an esds box payload (mp4_parser_parse_audio_atoms,
/// mp4_parser.c:2235-2311, itself from ffmpeg's ff_mp4_read_dec_config_descr):
/// skip version/flags, optional ES descriptor (tag 3, with its
/// stream-dependence/URL/OCR flags), DecoderConfig descriptor (tag 4, carrying
/// the object_type_id and bitrate), and DecSpecific descriptor (tag 5, the
/// AudioSpecificConfig bytes).
///
/// `data` is the full esds box payload including the 4-byte version/flags. It
/// returns the object_type_id, the raw AudioSpecificConfig bytes (None when the
/// box carries no DecSpecific descriptor), and the average bitrate. A truncated
/// box is an error.
pub fn parse_esds(data: &[u8]) -> Result<(u8, Option<Vec<u8>>, u32)> {
    let mut s = EsdsReader { data, pos: 0 };
    s.skip(4)?; // version + flags
    let (tag, _) = s.read_descriptor()?;
    if tag == ES_DESCR_TAG {
        // mp4_parser_parse_es_descriptor, mp4_parser.c:2066
        s.skip(2)?; // ES_ID
        let flags = s.byte()?;
        if flags & 0x80 != 0 {
            // streamDependenceFlag
            s.skip(2)?;
        }
        if flags & 0x40 != 0 {
            // URL_Flag
            let url_len = s.byte()?;
            s.skip(url_len as usize)?;
        }
        if flags & 0x20 != 0 {
            // OCRstreamFlag
            s.skip(2)?;
        }
    } else {
        s.skip(2)?; // ID
    }
    let (tag, _) = s.read_descriptor()?;
    if tag != DEC_CONFIG_DESCR_TAG {
        return Ok((0, None, 0));
    }
    // mp4_parser_read_config_descriptor, mp4_parser.c:2088
    let object_type_id = s.byte()?;
    // stream_type(1) + buffer_size(3) + max_bitrate(4)
    s.skip(1 + 3 + 4)?;
    if s.pos + 4 > s.data.len() {
        return Err(bad("esds truncated"));
    }
    let bitrate = (s.data[s.pos] as u32) << 24
        | (s.data[s.pos + 1] as u32) << 16
        | (s.data[s.pos + 2] as u32) << 8
        | s.data[s.pos + 3] as u32;
    s.pos += 4;
    let (tag, specific_len) = s.read_descriptor()?;
    let mut asc = None;
    if tag == DEC_SPECIFIC_DESCR_TAG {
        if specific_len > (s.data.len() - s.pos) as i64 {
            return Err(bad(format!(
                "esds DecSpecific length {specific_len} too big"
            )));
        }
        asc = Some(s.data[s.pos..s.pos + specific_len as usize].to_vec());
    }
    Ok((object_type_id, asc, bitrate))
}

/// Converts an MP4 dOps box payload into the OpusHead blob the MKV path uses
/// (mp4_parser_parse_dops_atom, mp4_parser.c:2171-2213), and returns the codec
/// delay in nanoseconds: initial_padding * 1e9 / 48000.
///
/// Byte order matters: the dOps fields are big-endian in the file; the OpusHead
/// fields are little-endian, so each field is byte-swapped (write_swap16/32,
/// mp4_parser.c:35-47), not copied. The OpusHead version is hardcoded to 1, not
/// taken from the box. `dops` is the payload without any version/flags header
/// (dOps is not a full box).
pub fn opus_head_from_dops(dops: &[u8]) -> Result<(Vec<u8>, u64)> {
    if dops.len() < 11 {
        return Err(bad(format!("dOps size {} too small", dops.len())));
    }
    let channels = dops[1];
    let initial_padding = &dops[2..4];
    let sample_rate = &dops[4..8];
    let gain = &dops[8..10];
    let mut head: Vec<u8> = Vec::with_capacity(19); // sizeof(opus_extra_data_t), mp4_parser.c:143-151
    head.extend_from_slice(b"OpusHead");
    head.push(1); // version, hardcoded (mp4_parser.c:2193)
    head.push(channels);
    head.extend_from_slice(&[initial_padding[1], initial_padding[0]]); // write_swap16
    head.extend_from_slice(&[
        sample_rate[3],
        sample_rate[2],
        sample_rate[1],
        sample_rate[0],
    ]); // write_swap32
    head.extend_from_slice(&[gain[1], gain[0]]); // write_swap16
                                                 // The mapping family, and the table of one with more than two channels.
    head.extend_from_slice(&dops[10..]);
    let codec_delay =
        ((initial_padding[0] as u16) << 8 | initial_padding[1] as u16) as u64 * 1000000000 / 48000;
    Ok((head, codec_delay))
}

/// The `dOps` payload of an `OpusHead` blob: `opus_head_from_dops` the other
/// way round.
pub fn dops_from_opus_head(head: &[u8]) -> Result<Vec<u8>> {
    let Some((b"OpusHead", head)) = head.split_first_chunk::<8>() else {
        return Err(bad("no OpusHead"));
    };
    let &[_, channels, s0, s1, r0, r1, r2, r3, g0, g1, ref mapping @ ..] = head else {
        return Err(bad(format!(
            "OpusHead of {} bytes is too small",
            head.len()
        )));
    };
    let mut dops = vec![0, channels, s1, s0, r3, r2, r1, r0, g1, g0];
    dops.extend_from_slice(if mapping.is_empty() { &[0] } else { mapping });
    Ok(dops)
}

/// Renders a media_info.format word as its 4 ASCII bytes. The MP4 4CC is read
/// little-endian (mp4_parser.c:2470 parse_le32), so the first character sits in
/// the low byte; the C prints the word with %*s which emits the bytes in memory
/// order.
fn format_4cc(format: u32) -> String {
    // Go's string([]byte{...}) keeps raw bytes; the names are ASCII in practice.
    let b = [
        format as u8,
        (format >> 8) as u8,
        (format >> 16) as u8,
        (format >> 24) as u8,
    ];
    bytes_to_go_string(&b)
}

/// Go strings are byte strings; Rust Strings must be UTF-8. Bytes >= 0x80 would
/// be rendered as U+FFFD in a response body by Go's writers only if they were
/// not valid UTF-8 already; here each byte maps to the same code point (Latin-1)
/// only for ASCII, which is all a 4CC carries in a playable file.
fn bytes_to_go_string(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Ports codec_config_flip_bits_32 (codec_config.c:366): reverses the bit order
/// of the hvcC general_profile_compatibility_flags for the RFC 6381 name.
fn flip_bits_32(mut n: u32) -> u32 {
    let mut res: u32 = 0;
    for _ in 0..32 {
        res <<= 1;
        res |= n & 1;
        n >>= 1;
    }
    res
}

/// Builds the hvc1 RFC 6381 name from a parsed hvcC header
/// (codec_config_get_hevc_codec_name, codec_config.c:380):
/// hvc1.[A]P.C.H.L.C[.C...] — profile space letter, decimal profile, hex
/// compatibility (bit-flipped), tier letter + decimal level, then the
/// constraint bytes: one byte holding progressive/interlaced/non-packed/
/// frame-only plus the top 4 constraint bits, followed by the remaining
/// constraint bytes high-to-low, trailing all-zero bytes omitted.
fn hevc_codec_name(format: u32, cfg: &HvcnDecoderConfig) -> String {
    let mut profile_space = String::new();
    if cfg.general_profile_space > 0 {
        profile_space.push(b'A'.wrapping_add(cfg.general_profile_space).wrapping_sub(1) as char);
    }
    let tier = if cfg.general_tier_flag { 'H' } else { 'L' };
    let c = cfg.constraint_indicator_flags >> 40;
    let mut cb: u8 = 0;
    if cfg.progressive_source {
        cb |= 1 << 7;
    }
    if cfg.interlaced_source {
        cb |= 1 << 6;
    }
    if cfg.non_packed_constraint {
        cb |= 1 << 5;
    }
    if cfg.frame_only_constraint {
        cb |= 1 << 4;
    }
    cb |= c as u8;
    let mut name = format!(
        "{}.{}{}.{:x}.{}{}.{:02x}",
        format_4cc(format),
        profile_space,
        cfg.general_profile_idc,
        flip_bits_32(cfg.general_compat_flags),
        tier,
        cfg.level_idc,
        cb
    );
    let mut shift: i32 = 32;
    while shift >= 0 {
        if cfg.constraint_indicator_flags & ((1u64 << (shift + 8)) - 1) == 0 {
            break;
        }
        name.push_str(&format!(
            ".{:02x}",
            (cfg.constraint_indicator_flags >> shift) as u8
        ));
        shift -= 8;
    }
    name
}

/// Ports codec_config_get_avc_codec_name (codec_config.c:339): avc1.PPCCLL with
/// profile, compatibility and level in lowercase hex.
fn avc_codec_name(format: u32, profile: u8, compat: u8, level: u8) -> String {
    format!(
        "{}.{:02x}{:02x}{:02x}",
        format_4cc(format),
        profile,
        compat,
        level
    )
}

/// Ports codec_config_get_av1_codec_name (codec_config.c:431): av01.P.LL{T}.BB
/// from the av1C payload (marker 1 bit must be 1, version 7 bits must be 1).
fn av1_codec_name(format: u32, extra_data: &[u8]) -> Result<String> {
    let mut r = BitReader::new(extra_data);
    if r.get(1) != 1 {
        return Err(bad("av1C invalid marker"));
    }
    if r.get(7) != 1 {
        return Err(bad("av1C invalid version"));
    }
    let profile = r.get(3);
    let level = r.get(5);
    let tier = r.get_one();
    let high_bitdepth = r.get_one();
    let twelve_bit = r.get_one();
    if r.eof {
        return Err(bad("av1C truncated"));
    }
    let mut bit_depth: u32 = 8;
    if twelve_bit != 0 {
        bit_depth = 12;
    } else if high_bitdepth != 0 {
        bit_depth = 10;
    }
    let tier_char = if tier != 0 { 'H' } else { 'M' };
    Ok(format!(
        "{}.{}.{:02}{}.{:02}",
        format_4cc(format),
        profile,
        level,
        tier_char,
        bit_depth
    ))
}

/// Ports codec_config_get_dovi_codec_name (codec_config.c:492): e.g.
/// dvh1.05.09 with decimal profile and level.
fn dovi_codec_name(info: &MediaInfo) -> String {
    let video = info.video.as_deref().expect("video info");
    let config = video.dovi.unwrap_or_default();
    format!(
        "{}.{:02}.{:02}",
        format_4cc(info.format),
        config.profile,
        config.level
    )
}

/// Ports codec_config_get_mp4a_codec_name (codec_config.c:549): mp4a.40.<srIdx>
/// when AudioSpecificConfig bytes are present (the index is the top 5 bits of
/// the first ASC byte), else mp4a.40.
fn mp4a_codec_name(format: u32, object_type_id: u8, extra_data: &[u8]) -> String {
    if !extra_data.is_empty() {
        return format!(
            "{}.{:02x}.{}",
            format_4cc(format),
            object_type_id,
            (extra_data[0] & 0xF8) >> 3
        );
    }
    format!("{}.{:02x}", format_4cc(format), object_type_id)
}

/// A pre-parsed decoder config handed to [`codec_name`] to avoid re-parsing.
pub enum CodecCfg<'a> {
    Avc(&'a AvcDecoderConfig),
    Hvc(&'a HvcnDecoderConfig),
}

/// Returns the RFC 6381 name used in CODECS="..." and codecs="...", e.g.
/// "avc1.64001f", "hvc1.1.6.L93.B0", "mp4a.40.2", "ac-3", "opus". See
/// CONTEXT.md §2.2 and codec_config_get_video/audio_codec_name
/// (codec_config.c:512-602).
///
/// `cfg` carries a pre-parsed config to avoid re-parsing: `Avc` for AVC, `Hvc`
/// for HEVC. When None (or of unexpected type) the name is derived from
/// `info.extra_data`, which must then hold the raw avcC/hvcC bytes — exactly
/// what the C reads (it never uses the flattened NAL form for names;
/// media_format_finalize_track computes the name before EXTRA_DATA_PARSE
/// flattening, media_format.c:76-137).
pub fn codec_name(info: &MediaInfo, cfg: Option<CodecCfg<'_>>) -> String {
    if info.media_type == MediaType::Video {
        match info.codec_id {
            CodecId::AVC => {
                if info.format == FORMAT_DVA1 {
                    return dovi_codec_name(info);
                }
                if let Some(CodecCfg::Avc(c)) = cfg {
                    return avc_codec_name(info.format, c.profile, c.profile_compat, c.level);
                }
                if info.extra_data.len() < 5 {
                    return String::new();
                }
                return avc_codec_name(
                    info.format,
                    info.extra_data[1],
                    info.extra_data[2],
                    info.extra_data[3],
                );
            }
            CodecId::HEVC => {
                if info.format == FORMAT_DVH1 {
                    return dovi_codec_name(info);
                }
                if let Some(CodecCfg::Hvc(c)) = cfg {
                    return hevc_codec_name(info.format, c);
                }
                return match parse_hvcc(&info.extra_data) {
                    Ok(parsed) => hevc_codec_name(info.format, &parsed),
                    Err(_) => String::new(),
                };
            }
            CodecId::VP8 => return "vp8".to_string(),
            CodecId::VP9 => return "vp9".to_string(),
            CodecId::AV1 => {
                return av1_codec_name(info.format, &info.extra_data).unwrap_or_default();
            }
            _ => {}
        }
    } else if info.media_type == MediaType::Audio {
        return match info.codec_id {
            CodecId::Vorbis => "vorbis".to_string(),
            CodecId::Opus => "opus".to_string(),
            CodecId::AC3 => "ac-3".to_string(),
            CodecId::EAC3 => "ec-3".to_string(),
            CodecId::FLAC => "fLaC".to_string(),
            CodecId::ALAC => "alac".to_string(),
            _ => {
                let mut object_type_id = 0u8;
                if let Some(a) = &info.audio {
                    object_type_id = a.object_type_id;
                }
                mp4a_codec_name(info.format, object_type_id, &info.extra_data)
            }
        };
    }
    String::new()
}

/// The short codec name ffprobe reports ("h264", "aac", "hevc"), which the
/// public Probe DTO calls CodecName. It is deliberately separate from
/// `codec_name` above: that returns the RFC 6381 string ("avc1.42c01e",
/// "mp4a.40.2") whose internal media.MediaInfo field is confusingly also named
/// codec_name.
pub fn track_name(id: CodecId) -> &'static str {
    match id {
        CodecId::AVC => "h264",
        CodecId::HEVC => "hevc",
        CodecId::VP8 => "vp8",
        CodecId::VP9 => "vp9",
        CodecId::AV1 => "av1",
        CodecId::MPEG2 => "mpeg2video",
        CodecId::MPEG4 => "mpeg4",
        CodecId::VC1 => "vc1",
        CodecId::AAC => "aac",
        CodecId::AC3 => "ac3",
        CodecId::EAC3 => "eac3",
        CodecId::MP3 => "mp3",
        CodecId::DTS => "dts",
        CodecId::Vorbis => "vorbis",
        CodecId::Opus => "opus",
        CodecId::FLAC => "flac",
        CodecId::TrueHD => "truehd",
        CodecId::PCM => "pcm",
        CodecId::ALAC => "alac",
        CodecId::MP2 => "mp2",
        CodecId::AACLatm => "aac_latm",
        CodecId::WebVTT => "webvtt",
        // Subtitle formats (task B1a). S_TEXT/SSA shares ffmpeg's ass decoder,
        // so ffprobe reports "ass" for it too; the image formats keep
        // ffprobe's long names. The DTO's friendly names ("srt", "ssa", "pgs",
        // ...) live in Probe's SubtitleFormat field, not here.
        CodecId::SRT => "subrip",
        CodecId::ASS | CodecId::SSA => "ass",
        CodecId::MovText => "mov_text",
        CodecId::PGS => "hdmv_pgs_subtitle",
        CodecId::VobSub => "dvd_subtitle",
        CodecId::DVBSub => "dvb_subtitle",
        CodecId::TTML => "ttml",
        CodecId::CEA608 => "cea608",
        _ => "",
    }
}

// MP4 4CCs read little-endian (mp4_parser.c:2470 parse_le32;
// vod/mp4/mp4_defs.h:66-88).
pub(crate) const FORMAT_AVC1: u32 = 0x31637661;
pub(crate) const FORMAT_DVA1: u32 = 0x31617664;
pub(crate) const FORMAT_HEV1: u32 = 0x31766568;
pub(crate) const FORMAT_HVC1: u32 = 0x31637668;
pub(crate) const FORMAT_DVH1: u32 = 0x31687664;
pub(crate) const FORMAT_VP09: u32 = 0x39307076;
pub(crate) const FORMAT_AV01: u32 = 0x31307661;
pub(crate) const FORMAT_MP4A: u32 = 0x6134706d;
pub(crate) const FORMAT_AC3: u32 = 0x332d6361;
pub(crate) const FORMAT_EAC3: u32 = 0x332d6365;
pub(crate) const FORMAT_OPUS: u32 = 0x7375704f;
pub(crate) const FORMAT_FLAC: u32 = 0x43614c66;
