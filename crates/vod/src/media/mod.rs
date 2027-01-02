//! The data model and the contracts shared by every stage of the pipeline:
//! demuxers produce a frame table, the segmenter turns it into ranges, writers
//! consume frames through a reader.
//!
//! This is a port of the reference's data model: field order and integer
//! widths mirror the C so layout arithmetic ports literally:
//!
//! ```text
//! media_info_t     vod/media_format.h:235
//! media_track_t    vod/media_format.h:293
//! input_frame_t    vod/media_format.h:266
//! media_range_t    vod/media_format.h:174
//! media_clip_timing_t  vod/media_set.h:88
//! ```
//!
//! Anything that deviates from the C is marked "Deviation".

mod demuxer;
mod dovi;
mod framereader;
mod limits;
mod packing;
mod rescale;

#[cfg(test)]
mod rescale_tests;
#[cfg(test)]
mod sdh_tests;
#[cfg(test)]
mod start_tests;

pub use demuxer::*;
pub use dovi::*;
pub use framereader::*;
pub use limits::*;
pub use packing::*;
pub use rescale::*;

/// `CodecID` mirrors the VOD_CODEC_ID_* enum (vod/media_format.h:126-154).
///
/// The ORDER is load-bearing: the reference builds codec bitmasks as
/// `1 << (codec_id - 1)`, so reordering these silently changes every request's
/// accepted-codec mask.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct CodecId(pub u32);

// The VOD_CODEC_ID_* names keep Go's spelling.
#[allow(non_upper_case_globals)]
impl CodecId {
    pub const Invalid: CodecId = CodecId(0);
    pub const AVC: CodecId = CodecId(1); // VOD_CODEC_ID_VIDEO
    pub const HEVC: CodecId = CodecId(2);
    pub const VP8: CodecId = CodecId(3);
    pub const VP9: CodecId = CodecId(4);
    pub const AV1: CodecId = CodecId(5);
    pub const AAC: CodecId = CodecId(6); // VOD_CODEC_ID_AUDIO
    pub const AC3: CodecId = CodecId(7);
    pub const EAC3: CodecId = CodecId(8);
    pub const MP3: CodecId = CodecId(9);
    pub const DTS: CodecId = CodecId(10);
    pub const Vorbis: CodecId = CodecId(11);
    pub const Opus: CodecId = CodecId(12);
    pub const VolumeMap: CodecId = CodecId(13);
    pub const FLAC: CodecId = CodecId(14);
    pub const WebVTT: CodecId = CodecId(15); // VOD_CODEC_ID_SUBTITLE

    // Subtitle codecs (task B1a). They sit after WebVTT so every existing
    // codec's bit position — and therefore every request's accepted-codec
    // mask — is unchanged. Only the text ones can be served (as WebVTT
    // renditions in phase B1b); the image ones are recognised so Probe can
    // list them and CanServe can refuse them as image based.
    pub const SRT: CodecId = CodecId(16);
    pub const ASS: CodecId = CodecId(17);
    pub const SSA: CodecId = CodecId(18);
    pub const MovText: CodecId = CodecId(19);
    pub const PGS: CodecId = CodecId(20);
    pub const VobSub: CodecId = CodecId(21);
    pub const DVBSub: CodecId = CodecId(22);

    // Task B1c: ISO BMFF text tracks that Probe must list but this build
    // cannot convert yet.
    pub const TTML: CodecId = CodecId(23); // stpp (TTML in MP4)
    pub const CEA608: CodecId = CodecId(24); // c608 / c708 closed captions

    // Recognised-only audio codecs: Probe lists them and the audio-only
    // transcode converts them to AAC, but no target packages them.
    pub const TrueHD: CodecId = CodecId(25);
    pub const PCM: CodecId = CodecId(26); // every PCM flavour; the sample format is not modelled
    pub const ALAC: CodecId = CodecId(27);
    pub const MP2: CodecId = CodecId(28);

    // Recognised-only video codecs: Probe lists them and the transcode reads
    // them, but no target packages them.
    pub const MPEG2: CodecId = CodecId(29);
    pub const MPEG4: CodecId = CodecId(30); // part 2: Xvid, DivX
    pub const VC1: CodecId = CodecId(31);

    /// AAC in the form of a broadcast (LATM, or channels that only the stream
    /// names): recognised only, as no sample entry can describe it.
    pub const AACLatm: CodecId = CodecId(32);
}

/// Ports VOD_CODEC_FLAG (vod/media_format.h:121).
pub fn codec_flag(c: CodecId) -> u64 {
    // A codec without an id (0) has the last bit.
    1u64.wrapping_shl(c.0.wrapping_sub(1))
}

/// Ports vod_codec_in_mask (vod/media_format.h:123).
pub fn codec_in_mask(c: CodecId, mask: u64) -> bool {
    mask & codec_flag(c) != 0
}

/// Mirrors MEDIA_TYPE_* (vod/common.h:367-371).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct MediaType(pub u32);

impl MediaType {
    pub const Video: MediaType = MediaType(0);
    pub const Audio: MediaType = MediaType(1);
    pub const Subtitle: MediaType = MediaType(2);
    pub const Count: MediaType = MediaType(3);
    pub const None: MediaType = MediaType(4);
}

pub const MEDIA_TYPE_COUNT: usize = 3;

/// Mirrors FORMAT_ID_* (vod/media_format.h:156-162).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct FormatId(pub u32);

impl FormatId {
    /// A film's container, with subtitle tracks beside the picture and the sound.
    pub fn has_embedded_subtitles(self) -> bool {
        matches!(self, Self::MP4 | Self::MKV | Self::TS)
    }
}

impl FormatId {
    pub const MP4: FormatId = FormatId(0);
    pub const MKV: FormatId = FormatId(1);
    pub const WebVTT: FormatId = FormatId(2);
    pub const CAP: FormatId = FormatId(3);
    pub const DFXP: FormatId = FormatId(4);
    /// An MPEG transport stream (`.ts`, `.m2ts`).
    pub const TS: FormatId = FormatId(5);
}

/// The reference's track_mask_t: a bitmap indexed by track index within a
/// media type. It has a bit for every track the demuxers admit.
pub type TrackMask = [u64; MAX_TRACK_COUNT / 64];

pub fn track_mask_set_all(m: &mut TrackMask) {
    for w in m.iter_mut() {
        *w = !0u64;
    }
}

pub fn track_mask_is_bit_set(m: &TrackMask, bit: u32) -> bool {
    m.get((bit / 64) as usize)
        .is_some_and(|word| word & (1u64 << (bit % 64)) != 0)
}

pub fn track_mask_set_bit(m: &mut TrackMask, bit: u32) {
    m[(bit / 64) as usize] |= 1u64 << (bit % 64);
}

// Limit constants. Sources cited so drift is detectable by re-reading the C.
/// Tracks in one file. No container has such a limit: it bounds what a hostile file
/// makes vod keep (an empty MKV entry takes 2 bytes). The reference has 64
/// (vod/media_format.h:32), the bits of its mask, which releases with many subtitle
/// languages exceed.
pub const MAX_TRACK_COUNT: usize = 1024;
pub const MAX_FRAME_SIZE: u32 = 10 * 1024 * 1024; // vod/media_format.h:24
pub const MAX_DURATION_SEC: u32 = 1_000_000; // vod/media_format.h:35

pub const MIN_SEGMENT_DURATION: u32 = 500; // vod/segmenter.h:11
pub const MAX_SEGMENT_DURATION: u32 = 600_000; // vod/segmenter.h:12

pub const HLS_TIMESCALE: u32 = 90_000; // vod/hls/hls_muxer.h:13
pub const DASH_TIMESCALE: u32 = 90_000; // vod/dash/dash_packager.h:10

pub const MAX_MOOV_START_READS: usize = 4; // vod/mp4/mp4_format.c:6

// Parse flags: vod/media_format.h:46-74. Values are the wire contract for the
// request descriptors; the encrypted request variants differ only in these.
pub const PARSE_FLAG_CODEC_NAME: u32 = 0x00000001;
pub const PARSE_FLAG_EXTRA_DATA: u32 = 0x00000002;
pub const PARSE_FLAG_EXTRA_DATA_SIZE: u32 = 0x00000004;
pub const PARSE_FLAG_EXTRA_DATA_PARSE: u32 = 0x00000008;
pub const PARSE_FLAG_SAVE_RAW_ATOMS: u32 = 0x00000010; // mp4: keep the original stsd
pub const PARSE_FLAG_EDIT_LIST: u32 = 0x00000020;
pub const PARSE_FLAG_HDLR_NAME: u32 = 0x00000040;
pub const PARSE_FLAG_UDTA_NAME: u32 = 0x00000080;
pub const PARSE_FLAG_CODEC_TRANSFER_CHR: u32 = 0x00000100;

pub const PARSE_FLAG_FRAMES_DURATION: u32 = 0x00010000;
pub const PARSE_FLAG_FRAMES_PTS_DELAY: u32 = 0x00020000;
pub const PARSE_FLAG_FRAMES_SIZE: u32 = 0x00040000;
pub const PARSE_FLAG_FRAMES_OFFSET: u32 = 0x00080000;
pub const PARSE_FLAG_FRAMES_IS_KEY: u32 = 0x00100000;
pub const PARSE_FLAG_DURATION_LIMITS: u32 = 0x00200000;
pub const PARSE_FLAG_TOTAL_SIZE_ESTIMATE: u32 = 0x00400000;
pub const PARSE_FLAG_INITIAL_PTS_DELAY: u32 = 0x01000000;
pub const PARSE_FLAG_KEY_FRAME_BITRATE: u32 = 0x02000000;

pub const PARSE_FLAG_FRAMES_ALL: u32 = PARSE_FLAG_FRAMES_DURATION
    | PARSE_FLAG_FRAMES_PTS_DELAY
    | PARSE_FLAG_FRAMES_SIZE
    | PARSE_FLAG_FRAMES_OFFSET
    | PARSE_FLAG_FRAMES_IS_KEY;
pub const PARSE_FLAG_FRAMES_ALL_EXCEPT_OFFSETS: u32 = PARSE_FLAG_FRAMES_DURATION
    | PARSE_FLAG_FRAMES_PTS_DELAY
    | PARSE_FLAG_FRAMES_SIZE
    | PARSE_FLAG_FRAMES_IS_KEY;
pub const PARSE_FLAG_PARSED_EXTRA_DATA: u32 = PARSE_FLAG_EXTRA_DATA_PARSE | PARSE_FLAG_EXTRA_DATA;
pub const PARSE_FLAG_PARSED_EXTRA_DATA_SIZE: u32 =
    PARSE_FLAG_EXTRA_DATA_PARSE | PARSE_FLAG_EXTRA_DATA_SIZE;
pub const PARSE_FLAG_DURATION_LIMITS_AND_TOTAL_SIZE: u32 =
    PARSE_FLAG_DURATION_LIMITS | PARSE_FLAG_TOTAL_SIZE_ESTIMATE;
pub const PARSE_BASIC_METADATA_ONLY: u32 = 0;

/// Ports input_frame_t (vod/media_format.h:266): 5 integers per frame, which is
/// why the reference goes to such lengths to avoid materialising them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// A byte offset into the source for MP4, but a pointer into the
    /// already-parsed buffer for MKV (mkv_format.c:1836 stores
    /// `(uintptr_t)context->cur_pos`). Frame sources must treat the two cases.
    pub offset: u64,
    pub size: u32,
    /// 1 for a key frame; also reused as a chunk index in MP4 stsc parsing.
    pub key_frame: u32,
    /// In the track's media timescale.
    pub duration: u32,
    /// pts - dts, non-negative after the demuxer's normalisation.
    pub pts_delay: u32,
}

/// Ports video_media_info_t (vod/media_format.h:203-216).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u16,
    pub height: u16,
    pub nal_packet_size_length: u32,
    pub initial_pts_delay: u32,
    pub key_frame_bitrate: u32,
    pub transfer_chr: u8,
    /// The container's Dolby Vision configuration.
    pub dovi: Option<DoviConfig>,

    /// The container's own transfer_characteristics when it is carried outside
    /// the bitstream (Matroska Colour, 0x55B0 > TransferCharacteristics
    /// 0x55BA). `codec::track_transfer` prefers it over the parameter sets.
    pub colour_transfer: u8,

    /// How the container tells a player to turn the picture.
    pub orientation: Orientation,
    /// What the container tells a player to cut off (Matroska PixelCrop).
    pub crop: Crop,
}

/// The turn and the mirroring of a picture: the first two columns and rows of
/// the display matrix (ISO/IEC 14496-12, 6.2.2), each -1, 0 or 1. A pixel at
/// (x, y) shows at (a*x + c*y, b*x + d*y), moved so that no corner is negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Orientation {
    pub a: i8,
    pub b: i8,
    pub c: i8,
    pub d: i8,
}

impl Default for Orientation {
    fn default() -> Self {
        Self {
            a: 1,
            b: 0,
            c: 0,
            d: 1,
        }
    }
}

impl Orientation {
    /// From a display matrix. One that is no quarter turn (a slant, or all
    /// zeros) counts as upright.
    pub fn from_matrix([a, b, c, d]: [i32; 4]) -> Self {
        let sign = |n: i32| n.signum() as i8;
        let quarter =
            (b == 0 && c == 0 && a != 0 && d != 0) || (a == 0 && d == 0 && b != 0 && c != 0);
        if !quarter {
            return Self::default();
        }
        Self {
            a: sign(a),
            b: sign(b),
            c: sign(c),
            d: sign(d),
        }
    }

    pub fn is_upright(self) -> bool {
        self == Self::default()
    }

    /// The orientation of a Matroska projection: the degrees of `roll`, counter-
    /// clockwise, after the yaw: `mirrored` for 180.
    pub fn from_pose(mirrored: bool, roll: f64) -> Self {
        let (sin, cos) = match roll.rem_euclid(360.0) {
            90.0 => (1, 0),
            180.0 => (0, -1),
            270.0 => (-1, 0),
            _ => (0, 1),
        };
        let flip = if mirrored { -1 } else { 1 };
        Self {
            a: flip * cos,
            b: -flip * sin,
            c: sin,
            d: cos,
        }
    }

    /// The Matroska pose of a picture that is not upright: yaw and roll, in
    /// degrees ([`Orientation::from_pose`]).
    pub fn pose(self) -> Option<(f64, f64)> {
        let poses = [false, true]
            .into_iter()
            .flat_map(|mirrored| [0.0, 90.0, 180.0, -90.0].map(|roll| (mirrored, roll)));
        let (mirrored, roll) = poses
            .skip(1)
            .find(|&(mirrored, roll)| Self::from_pose(mirrored, roll) == self)?;
        Some((if mirrored { 180.0 } else { 0.0 }, roll))
    }

    /// Whether width and height change places.
    pub fn swaps_sides(self) -> bool {
        self.a == 0
    }
}

/// The borders of a picture that are not shown, in pixels of the picture as
/// it is stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crop {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

impl VideoInfo {
    /// The size of the picture when the frames are sent as they are: turned.
    /// The packagers cannot tell a player to cut the borders.
    pub fn sent_size(&self) -> (u16, u16) {
        self.turned(self.width, self.height)
    }

    /// The size of the picture that a person is meant to see, and that ffmpeg
    /// converts: without the borders, and turned.
    pub fn shown_size(&self) -> (u16, u16) {
        let Crop {
            left,
            top,
            right,
            bottom,
        } = self.crop;
        let cut = |side: u16, a: u16, b: u16| match side.saturating_sub(a).saturating_sub(b) {
            0 => side,
            left => left,
        };
        self.turned(cut(self.width, left, right), cut(self.height, top, bottom))
    }

    fn turned(&self, width: u16, height: u16) -> (u16, u16) {
        if self.orientation.swaps_sides() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Whether a player has to turn or cut the frames.
    pub fn is_edited(&self) -> bool {
        !self.orientation.is_upright() || self.crop != Crop::default()
    }

    /// Whether only a Dolby Vision decoder shows this picture right
    /// ([`DoviConfig::has_compatible_base`]).
    pub fn needs_dovi_decoder(&self) -> bool {
        self.dovi.is_some_and(|d| !d.has_compatible_base())
    }
}

/// Ports audio_media_info_t (vod/media_format.h:218-226).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioInfo {
    pub object_type_id: u8,
    pub channels: u16,
    pub channel_layout: u64,
    pub bits_per_sample: u16,
    pub packet_size: u16,
    pub sample_rate: u32,
}

/// The reference's language_id_t (vod/language_code.h).
pub type LanguageId = u32;

/// A Go string, preserving non-UTF-8 container metadata byte for byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ByteString(pub Vec<u8>);

impl ByteString {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl From<Vec<u8>> for ByteString {
    fn from(value: Vec<u8>) -> Self {
        Self(value)
    }
}
impl From<String> for ByteString {
    fn from(value: String) -> Self {
        Self(value.into_bytes())
    }
}
impl From<&str> for ByteString {
    fn from(value: &str) -> Self {
        Self(value.as_bytes().to_vec())
    }
}
impl PartialEq<&str> for ByteString {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

/// Ports media_tags_t (vod/media_format.h:228-233).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub language: LanguageId,
    /// RFC 5646 name.
    pub lang_str: ByteString,
    pub label: ByteString,
    pub is_default: bool,

    /// The container's own track title, set only when the container actually
    /// carried one (Matroska TrackName). `label` stays the manifest label and
    /// keeps its language fallback, so Probe can report a title without
    /// exposing the fallback as one.
    pub title: ByteString,
}

/// Ports media_info_t (vod/media_format.h:235-258).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaInfo {
    pub media_type: MediaType,
    /// 4CC, little-endian in the file (mp4) — see CONTEXT.md §2.3.
    pub format: u32,
    pub track_id: u32,
    pub timescale: u32,
    pub frames_timescale: u32,

    pub full_duration: u64,
    pub duration: u64,
    pub duration_millis: u32,
    pub bitrate: u32,
    pub avg_bitrate: u32,
    /// Video only.
    pub min_frame_duration: u32,
    /// Video only: the frame duration the container declares, in
    /// nanoseconds (Matroska DefaultDuration), or 0. A Matroska timescale is
    /// usually 1 ms, so `min_frame_duration` is rounded to whole milliseconds
    /// and a rate taken from it is wrong (V-S2: 41.708 ms becomes 42 ms, and
    /// 23.976 fps becomes 23.809).
    pub frame_duration_ns: u64,

    pub codec_id: CodecId,
    /// RFC 6381, e.g. avc1.64001f.
    pub codec_name: String,
    /// avcC / hvcC / AudioSpecificConfig / OpusHead.
    pub extra_data: Vec<u8>,
    /// How the frames and subtitle blocks are stored in the file. `Frame` and
    /// `SubtitleBlock` hold the stored range.
    pub packing: Packing,

    // Temporary during parsing (the C keeps them in the same struct).
    pub empty_duration: i64,
    pub start_time: i64,
    pub codec_delay: u64,

    pub tags: Tags,
    /// Exactly one of video/audio is set.
    pub video: Option<Box<VideoInfo>>,
    pub audio: Option<Box<AudioInfo>>,
}

/// One container subtitle block: the payload range in the source file plus its
/// media time. Subtitle blocks carry their own start (the block timecode) and,
/// in Matroska, an optional BlockDuration; unlike audio/video frames they have
/// no decode-order or GOP semantics, and the generic Frame table — whose start
/// is implied by the running sum of durations — cannot represent a gap between
/// cues without losing the cue end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleBlock {
    pub offset: u64,
    pub size: u32,
    pub start_ms: u32,
    /// 0 when the container carried no duration.
    pub duration_ms: u32,
}

/// Ports media_track_t (vod/media_format.h:293-311).
///
/// Deviation: the C holds frames as a linked list of frame_list_part_t arrays
/// (frame_list_part_t, media_format.h:276) so a range-limited parse can be
/// appended to while it continues. Rust keeps one Vec plus the range bounds
/// that matter downstream; `clip_to` preserves the "this part ends here"
/// semantics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub media_info: MediaInfo,
    pub uri: String,
    /// Index within its media type.
    pub index: u32,

    /// The track's 0-based position among ALL tracks in the file, counting the
    /// tracks vod drops (unsupported codecs, masks, clip bounds). ffmpeg maps
    /// streams by this absolute position, never by `index`
    /// (docs/plans/b6-transcoding.md D7), so a transcode passes it as
    /// `-map 0:<ContainerIndex>`. The MP4 reader sets it in trak order, the MKV
    /// reader in TrackEntry order.
    pub container_index: i64,

    /// The container's forced-narrative flag (Matroska TrackFlagForced,
    /// 0x55AA). ISO BMFF has no model flag: ffmpeg writes a
    /// urn:mpeg:dash:role "forced-subtitle" kind box, which this build does not
    /// map (task B1c), so an MP4 forced track reports `forced = false`.
    pub forced: bool,
    /// The container's flag for a track made for people who are deaf or hard
    /// of hearing (Matroska FlagHearingImpaired, 0x55AB). ISO BMFF has none.
    /// Few files set it: `is_sdh` reads the title too.
    pub hearing_impaired: bool,

    /// The per-block table of a subtitle track (task B1a): payload range plus
    /// start/duration. `frames` stays empty for subtitle tracks.
    /// `subtitle_truncated` reports that the reader stopped recording blocks at
    /// its hard cap, so the extractor must not build a partial document.
    pub subtitle_blocks: Vec<SubtitleBlock>,
    pub subtitle_truncated: bool,
    /// Optionally carries the block payloads alongside the table: the Matroska
    /// streaming parse copies them out of the frame window it already reads, so
    /// converting the cues costs no extra ReadAt (task B1c). It is parallel to
    /// `subtitle_blocks`, already unpacked (`MediaInfo::packing`), and None when
    /// the reader did not capture them (ISO BMFF, or a track over the payload
    /// cap). The engine clears it after
    /// conversion; it is deliberately not part of the index blob (a warm start
    /// carries the converted documents instead).
    pub subtitle_payloads: Option<Vec<Vec<u8>>>,

    pub frames: Vec<Frame>,
    pub frame_count: u32,
    pub key_frame_count: u32,
    pub total_frames_size: u64,
    pub total_frames_duration: u64,

    pub first_frame_index: u32,
    pub first_frame_time_offset: u64,
    /// How far `start_at_first_video_frame` moved this track earlier, in its
    /// timescale: a position in the source's own timeline is this much later
    /// than the same position in the served timeline.
    pub start_shift: u64,
    /// How much later than the source's own timeline `shift_tracks` put this
    /// track (the common constant that keeps every timestamp non-negative), in
    /// its timescale. A position in the source's timeline (what ffmpeg reads)
    /// is the served position minus this.
    pub timeline_late: u64,
    /// How much earlier ffmpeg's timeline puts a track cut by an edit list than
    /// ours does, in its timescale (under one frame; 0 when not cut). A
    /// transcode that seeks its input subtracts it.
    pub ffmpeg_skew: u64,
    /// An edit list cut this track: its frames start after the source's first.
    pub edit_cut: bool,
    /// Where the track's last frame is, for a track loaded without its frame
    /// table (a Cues-loaded Matroska track): measured from the end of the file
    /// by a probe, or the stored probe's value when the asset is loaded to be
    /// served. `None`: not known; a track with frames leaves it `None` and
    /// reads them.
    pub last_frame: Option<LastFrame>,
    /// The duration of the last frame of a track without its frame table (a
    /// Cues-loaded one, or a segment request's, whose table is apart), in its
    /// timescale, when `total_frames_duration` ends with that frame. 0:
    /// `total_frames_duration` is the length the file states, or the track has
    /// its frames.
    pub last_frame_duration: u32,
    pub clip_start_time: i64,
    pub original_clip_time: i64,
    pub clip_from_frame_offset: i32,
    /// UINT_MAX when unbounded.
    pub clip_to: u32,

    /// The source's stsd atom, copied verbatim when PARSE_FLAG_SAVE_RAW_ATOMS
    /// is set (RTA_STSD, media_format.h:164-168); the init segment reuses it
    /// byte-for-byte so MP4 sources produce byte-identical init segments.
    pub raw_stsd: Vec<u8>,
}

/// Whether a track title has the word SDH or CC, or the words "hearing
/// impaired" or "hard of hearing", in any case.
fn names_sdh(title: &[u8]) -> bool {
    let title = String::from_utf8_lossy(title).to_lowercase();
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let has = |phrase: &[&str]| words.windows(phrase.len()).any(|at| at == phrase);
    has(&["sdh"])
        || has(&["cc"])
        || has(&["hearing", "impaired"])
        || has(&["hard", "of", "hearing"])
}

impl Track {
    /// Whether this is a subtitle track for people who are deaf or hard of
    /// hearing: its text also says who speaks and what sounds there are. The
    /// container's flag says so, or the track's title, which is all that most
    /// files have ("English (SDH)", "CC").
    pub fn is_sdh(&self) -> bool {
        self.media_info.media_type == MediaType::Subtitle
            && (self.hearing_impaired || names_sdh(&self.media_info.tags.title.0))
    }

    /// A copy of everything but the frame table, which can have hundreds of
    /// MB: a segment request copies only the frames of its window.
    pub fn clone_without_frames(&self) -> Track {
        let Track {
            media_info,
            uri,
            index,
            container_index,
            forced,
            hearing_impaired,
            subtitle_blocks,
            subtitle_truncated,
            subtitle_payloads,
            frames: _,
            frame_count,
            key_frame_count,
            total_frames_size,
            total_frames_duration,
            first_frame_index,
            first_frame_time_offset,
            start_shift,
            timeline_late,
            ffmpeg_skew,
            edit_cut,
            last_frame,
            last_frame_duration,
            clip_start_time,
            original_clip_time,
            clip_from_frame_offset,
            clip_to,
            raw_stsd,
        } = self;
        Track {
            media_info: media_info.clone(),
            uri: uri.clone(),
            index: *index,
            container_index: *container_index,
            forced: *forced,
            hearing_impaired: *hearing_impaired,
            subtitle_blocks: subtitle_blocks.clone(),
            subtitle_truncated: *subtitle_truncated,
            subtitle_payloads: subtitle_payloads.clone(),
            frames: Vec::new(),
            frame_count: *frame_count,
            key_frame_count: *key_frame_count,
            total_frames_size: *total_frames_size,
            total_frames_duration: *total_frames_duration,
            first_frame_index: *first_frame_index,
            first_frame_time_offset: *first_frame_time_offset,
            start_shift: *start_shift,
            timeline_late: *timeline_late,
            ffmpeg_skew: *ffmpeg_skew,
            edit_cut: *edit_cut,
            last_frame: *last_frame,
            last_frame_duration: *last_frame_duration,
            clip_start_time: *clip_start_time,
            original_clip_time: *original_clip_time,
            clip_from_frame_offset: *clip_from_frame_offset,
            clip_to: *clip_to,
            raw_stsd: raw_stsd.clone(),
        }
    }
}

/// The last frame of a track ([`Track::last_frame`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastFrame {
    /// The track has no frame.
    NoFrames,
    /// The frame that presents last starts here on the source's own timeline
    /// (what ffmpeg reads: a served position plus `start_shift`, less
    /// `timeline_late` and `ffmpeg_skew`), in the track's timescale. For
    /// Matroska that is the block's own timestamp.
    Starts(i64),
}

/// Ports media_track_array_t (vod/media_format.h:313-318).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackArray {
    pub tracks: Vec<Track>,
    pub track_count: [u32; MEDIA_TYPE_COUNT],
    pub total_track_count: u32,
}

/// Ports media_range_t (vod/media_format.h:174-179).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    /// Relative to ClipFrom, in Timescale units.
    pub start: u64,
    pub end: u64,
    pub timescale: u32,
    pub original_clip_time: i64,
}

/// Ports media_parse_params_t (vod/media_format.h:181-192).
#[derive(Clone, Debug, Default)]
pub struct ParseParams {
    pub required_tracks_mask: Option<[TrackMask; MEDIA_TYPE_COUNT]>,
    pub langs_mask: Option<u64>,
    pub clip_from: u32,
    pub clip_to: u32,
    pub range: Option<Range>,
    pub max_frame_count: u32,
    pub max_frames_size: u64,
    pub parse_type: u32,
    pub codecs_mask: u64,
}

/// Ports media_clip_timing_t (vod/media_set.h:88-99): the master timeline, in
/// milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipTiming {
    /// Per-clip durations (ms).
    pub durations: Vec<u32>,
    /// Per-clip start times (ms).
    pub times: Vec<u64>,
    pub original_times: Vec<u64>,
    /// Time of segment 0, or SEGMENT_BASE_TIME_RELATIVE.
    pub segment_base_time: u64,
    pub total_duration: u64,
    pub first_time: u64,
    pub original_first_time: u64,
    pub first_clip_start_offset: u64,
    pub first_segment_alignment_offset: u32,
}

/// Mirrors SEGMENT_BASE_TIME_RELATIVE (vod/segmenter.h).
pub const SEGMENT_BASE_TIME_RELATIVE: u64 = !0u64;

// UINT_MAX equivalents used by the reference for "unbounded".
pub const UNBOUNDED_CLIP_TO: u32 = !0u32;
pub const UNBOUNDED_RANGE_END: u64 = !0u64;

/// Ports media_clip_t (vod/media_clip.h) at the level we need: a chunk of one
/// source file. The reference's full model (filters, generators, dynamic
/// clips) is out of scope — see CONTEXT.md §8.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    /// The file this clip reads from.
    pub uri: String,
    /// The tracks this clip contributes, already filtered for the request
    /// (media_set.filtered_tracks in the C).
    pub tracks: Vec<Track>,
    /// Carries the clip's slice of the master timeline. ms.
    pub duration: u32,
    /// ms.
    pub time: u64,
}

/// Ports the reference's notion of "clips played one after another" (README:
/// sequence = a set of clips played in order; a set = several sequences played
/// together as an adaptive set). For a single-file asset there is exactly one
/// of each, but the shape is kept so ABR and playlists stay addable
/// (CONTEXT.md §8.3).
#[derive(Clone, Debug, Default)]
pub struct Sequence {
    pub index: u32,
    pub id: String,
    pub clips: Vec<Clip>,
    pub tags: Tags,
    pub bitrate: [u32; MEDIA_TYPE_COUNT],
    pub avg_bitrate: [u32; MEDIA_TYPE_COUNT],
}

/// Ports media_set_t (vod/media_set.h:106-160) reduced to what a single-file
/// VOD request needs.
#[derive(Clone, Debug, Default)]
pub struct MediaSet {
    pub sequence_count: u32,
    pub sequences: Vec<Sequence>,
    pub clip_count: u32,
    pub timing: ClipTiming,
    pub typ: MediaSetType,

    /// Means segment numbering restarts per clip and each clip gets its own
    /// init segment (CONTEXT.md §8.3). Always false for a single-file asset,
    /// but it changes URL shapes, so it is carried explicitly.
    pub use_discontinuity: bool,

    pub track_count: [u32; MEDIA_TYPE_COUNT],
    pub total_track_count: u32,
    /// Flattened, filtered tracks for this request.
    pub tracks: Vec<Track>,
}

/// Ports MEDIA_SET_VOD / MEDIA_SET_LIVE (vod/media_set.h).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MediaSetType {
    #[default]
    VOD,
    Live,
}

/// Ports vod_get_number_of_set_bits_in_mask, used to report how many tracks a
/// request selected.
pub fn track_mask_get_set_bits(m: &TrackMask) -> u32 {
    m.iter().map(|w| w.count_ones()).sum()
}

/// Starts the presentation at the first video frame. For a set with video:
/// audio frames that present before the first video frame are dropped (the
/// rest keep their timestamps), and the whole set moves earlier by the video's
/// first decode time, so the timeline and segment 0 begin at the video's
/// start. A late video (an empty edit, a late first sample) then has no
/// audio-only lead. Every track moves by the same amount, so the difference
/// between tracks, and with it lip sync, is unchanged. A set without video is
/// left alone. Returns the number of audio frames dropped, per track index.
pub fn start_at_first_video_frame(tracks: &mut [Track]) -> Vec<usize> {
    let mut dropped = vec![0usize; tracks.len()];
    let Some(video) = tracks.iter().find(|t| {
        t.media_info.media_type == MediaType::Video
            && !t.frames.is_empty()
            && t.media_info.timescale != 0
    }) else {
        return dropped;
    };
    let vscale = video.media_info.timescale as u64;
    let shift = video.first_frame_time_offset;
    // The first video frame to present: the earliest pts among the first
    // frames in decode order (leading frames can present before the key frame).
    let mut dts = video.first_frame_time_offset;
    let mut origin = u64::MAX;
    for f in video.frames.iter().take(32) {
        origin = origin.min(dts + f.pts_delay as u64);
        dts += f.duration as u64;
    }
    for (i, t) in tracks.iter_mut().enumerate() {
        let ascale = t.media_info.timescale as u64;
        if t.media_info.media_type == MediaType::Audio && ascale != 0 && !t.frames.is_empty() {
            let mut start = t.first_frame_time_offset;
            let mut n = 0;
            let mut cut = 0u64;
            for f in &t.frames {
                let pts = start + f.pts_delay as u64;
                // A 1 ms tolerance: the rounding of the common shift can put a
                // frame that presents with the video a fraction of a ms early.
                if (pts as u128 * 1000 + ascale as u128) * (vscale as u128)
                    >= (origin as u128) * (ascale as u128) * 1000
                {
                    break;
                }
                start += f.duration as u64;
                cut += f.duration as u64;
                n += 1;
            }
            if n > 0 && n < t.frames.len() {
                let gone: Vec<Frame> = t.frames.drain(..n).collect();
                t.first_frame_time_offset = start;
                t.total_frames_duration = t.total_frames_duration.saturating_sub(cut);
                t.frame_count = t.frames.len() as u32;
                t.key_frame_count = t.frames.iter().filter(|f| f.key_frame != 0).count() as u32;
                t.total_frames_size = t
                    .total_frames_size
                    .saturating_sub(gone.iter().map(|f| f.size as u64).sum());
                t.media_info.duration = t.media_info.duration.saturating_sub(cut).max(1);
                t.media_info.full_duration = t.media_info.full_duration.saturating_sub(cut).max(1);
                dropped[i] = n;
            }
        }
    }
    if shift > 0 {
        let shift_ms = rescale_time(shift, vscale as u32, 1000);
        for t in tracks.iter_mut() {
            let scale = t.media_info.timescale;
            if scale != 0 {
                let moved = rescale_time(shift, vscale as u32, scale);
                t.first_frame_time_offset = t.first_frame_time_offset.saturating_sub(moved);
                t.start_shift = moved;
            }
            for b in &mut t.subtitle_blocks {
                b.start_ms = (b.start_ms as u64).saturating_sub(shift_ms) as u32;
            }
        }
    }
    dropped
}

/// Moves each track earlier by its own `shifts` entry (in the track's ticks)
/// so that the same presentation time sits at the same place in every track:
/// an MP4 edit list's media_time, and the amount a demuxer raised the
/// presentation times to avoid a negative delay (B-frame reorder). A track
/// then starts before zero when its first sample is before that time, so one
/// constant, the same for all tracks, moves the set later by as much as the
/// worst track needs. A/V sync is the difference between the shifts and stays
/// as the source has it. Nothing moves when every shift is 0.
///
/// `origin` (per track, in the track's ticks) replaces each track's
/// `first_frame_time_offset` when the constant is computed, and only there.
/// A parse of a window that starts later in the file passes the file's start
/// timeline, so the constant (and so the timeline) is the one the whole-file
/// parse gets; `None` uses the tracks' own first frames.
///
/// Returns the late start in microseconds (0 when nothing moves); subtitle
/// blocks move by `late_us.div_ceil(1000)` ms.
pub fn shift_tracks(tracks: &mut [Track], shifts: &[u64], origin: Option<&[u64]>) -> u64 {
    let mut late_us = 0u64;
    for (i, (t, &shift)) in tracks.iter().zip(shifts).enumerate() {
        let scale = t.media_info.timescale;
        let first = origin.map_or(t.first_frame_time_offset, |o| o[i]);
        if shift > first && scale != 0 {
            late_us = late_us.max(mul_div_ceil(shift - first, 1_000_000, scale));
        }
    }
    if late_us == 0 && shifts.iter().all(|&s| s == 0) {
        return 0;
    }
    let late_ms = late_us.div_ceil(1000) as i64;
    for (t, &shift) in tracks.iter_mut().zip(shifts) {
        let scale = t.media_info.timescale;
        let late = mul_div_ceil(late_us, scale, 1_000_000);
        t.timeline_late = late;
        // A window's first frame can be before the file's `origin`.
        t.first_frame_time_offset = (t.first_frame_time_offset + late).saturating_sub(shift);
        if !t.subtitle_blocks.is_empty() && scale != 0 {
            let delta = late_ms - rescale_time(shift, t.media_info.timescale, 1000) as i64;
            for b in &mut t.subtitle_blocks {
                b.start_ms = frame_ticks((b.start_ms as i64 + delta).max(0) as u64);
            }
        }
    }
    late_us
}
