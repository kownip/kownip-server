//! Matroska layout and metadata reader.
use super::*;
use crate::{ebml, error::Error, media};

pub const SECTION_INFO: usize = 0;
pub const SECTION_TRACKS: usize = 1;
pub const SECTION_CUES: usize = 2;
pub const SECTION_LAYOUT: usize = 3;
pub const SECTION_COUNT: usize = 4;

#[derive(Clone, Debug, Default)]
pub struct FileLayout {
    pub position_reference: u64,
    pub segment_size: u64,
    pub positions: Vec<SectionPos>,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct SectionPos {
    pub id: u32,
    pub index: usize,
    pub pos: u64,
    pub present: bool,
}
fn wrap(prefix: &str, e: Error) -> Error {
    Error::wrap(format!("{prefix}: {e}"), &e)
}
fn bad(prefix: &str) -> Error {
    Error::wrap(format!("{prefix}: {}", *ERR_BAD_DATA), &ERR_BAD_DATA)
}

pub fn get_file_layout(buf: &[u8]) -> Result<FileLayout, Error> {
    get_file_layout_size(buf, buf.len() as u64)
}
pub fn get_file_layout_size(buf: &[u8], file_size: u64) -> Result<FileLayout, Error> {
    let mut c = ebml::Cursor::over(buf);
    c.parse_header()
        .map_err(|e| wrap("mkv_get_file_layout: ebml header", e))?;
    let (id, _) = c
        .read_id()
        .map_err(|e| wrap("mkv_get_file_layout: segment id", e))?;
    if id != ID_SEGMENT {
        return Err(bad("mkv_get_file_layout: expected segment element"));
    }
    let (mut size, size_len) = c
        .read_num(8, true)
        .map_err(|e| wrap("mkv_get_file_layout: segment size", e))?;
    let reference = c.pos as u64;
    if ebml::is_unknown_size(size, size_len) {
        if file_size < reference {
            return Err(bad(&format!(
                "mkv_get_file_layout: file size {file_size} is below the segment payload"
            )));
        }
        size = file_size - reference;
    }
    let mut positions = [SectionPos::default(); SECTION_LAYOUT];
    {
        let entry = ebml::Spec::custom(ID_SEEK_ENTRY, |c, _end| {
            let mut id = 0u64;
            let mut pos = 0u64;
            {
                let mut fields = [
                    ebml::Spec::uint(ID_SEEK_ID, |v| id = v.uint),
                    ebml::Spec::uint(ID_SEEK_POSITION, |v| pos = v.uint),
                ];
                c.parse_master(&mut fields)?;
            }
            let index = match id as u32 {
                ID_INFO => SECTION_INFO,
                ID_TRACKS => SECTION_TRACKS,
                ID_CUES => SECTION_CUES,
                _ => return Ok(()),
            };
            positions[index] = SectionPos {
                id: id as u32,
                index,
                pos,
                present: true,
            };
            Ok(())
        });
        let mut specs = [ebml::Spec::master(ID_SEEK_HEAD, vec![entry])];
        c.parse_single(&mut specs)
            .map_err(|e| wrap("mkv_get_file_layout: seekhead", e))?;
    }
    let mut sorted = Vec::new();
    for (i, mut p) in positions.into_iter().enumerate() {
        if !p.present {
            if i == SECTION_INFO || i == SECTION_TRACKS {
                return Err(bad(&format!(
                    "mkv_get_file_layout: missing position for index {i}"
                )));
            }
            continue;
        }
        p.pos = p
            .pos
            .checked_add(reference)
            .filter(|&pos| pos <= i64::MAX as u64)
            .ok_or_else(|| bad("mkv_get_file_layout: section past the end of any file"))?;
        sorted.push(p);
    }
    sorted.sort_by_key(|p| p.pos);
    Ok(FileLayout {
        position_reference: reference,
        segment_size: size,
        positions: sorted,
    })
}

pub(super) fn section_data(
    buf: &[u8],
    pos: u64,
    want_id: u32,
    limit: u64,
) -> Result<(&[u8], u64), Error> {
    if pos >= buf.len() as u64 {
        return Err(bad(&format!("mkv section 0x{want_id:x}: beyond buffer")));
    }
    let mut c = ebml::Cursor::new(buf, pos as usize, buf.len() - pos as usize);
    let (id, _) = c.read_id()?;
    if id != want_id {
        return Err(bad(&format!(
            "mkv section: expected id 0x{want_id:x} got 0x{id:x}"
        )));
    }
    let (size, size_len) = c.read_num(8, true)?;
    if ebml::is_unknown_size(size, size_len) {
        return Err(bad(&format!("mkv section 0x{want_id:x} has unknown size")));
    }
    if size > limit {
        return Err(bad("mkv section size exceeds the limit"));
    }
    let data_pos = c.pos as u64;
    if data_pos + size > buf.len() as u64 {
        return Err(bad(&format!("mkv section 0x{want_id:x} truncated")));
    }
    Ok((
        &buf[data_pos as usize..(data_pos + size) as usize],
        data_pos + size - pos,
    ))
}

#[derive(Clone, Debug, Default)]
pub(super) struct RawInfo {
    pub timescale: u64,
    pub duration: f64,
}
#[derive(Clone, Debug, Default)]
pub(super) struct RawTrack {
    pub num: u64,
    pub typ: u64,
    pub codec_id: Vec<u8>,
    pub codec_private: Vec<u8>,
    pub language: Vec<u8>,
    pub name: Vec<u8>,
    pub name_set: bool,
    pub default_flag: bool,
    pub forced_flag: bool,
    pub hearing_impaired_flag: bool,
    pub transfer_char: u64,
    pub default_duration: u64,
    pub codec_delay: u64,
    pub pixel_width: u64,
    pub pixel_height: u64,
    pub crop: media::Crop,
    pub projection: Projection,
    pub sample_rate: f64,
    pub bit_depth: u64,
    pub channels: u64,
    /// At least one ContentEncoding of the track is encryption.
    pub protected: bool,
    pub encodings: Vec<RawEncoding>,
    pub dovi: Option<media::DoviConfig>,
}
/// The Projection of a video track: what a flat picture uses of it is its turn.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Projection {
    /// 0 for a flat picture.
    pub kind: u64,
    /// Degrees: 180 mirrors the picture.
    pub yaw: f64,
    pub pitch: f64,
    /// Degrees, counter-clockwise.
    pub roll: f64,
}
impl Projection {
    fn orientation(&self) -> media::Orientation {
        let mirrored = self.yaw.abs() == 180.0;
        if self.kind != 0 || self.pitch != 0.0 || !(mirrored || self.yaw == 0.0) {
            return media::Orientation::default();
        }
        media::Orientation::from_pose(mirrored, self.roll)
    }
}
/// One ContentEncoding.
#[derive(Clone, Debug)]
pub(super) struct RawEncoding {
    pub scope: u64,
    pub typ: u64,
    pub algo: u64,
    pub settings: Vec<u8>,
}
impl Default for RawEncoding {
    fn default() -> Self {
        Self {
            scope: SCOPE_FRAMES,
            typ: 0,
            algo: 0,
            settings: Vec::new(),
        }
    }
}
const SCOPE_FRAMES: u64 = 1;
const SCOPE_CODEC_PRIVATE: u64 = 2;

/// The packing of the track's frames and of its CodecPrivate, or `None` when
/// vod cannot undo it.
fn track_packing(encodings: &[RawEncoding]) -> Option<(media::Packing, media::Packing)> {
    use media::Packing;
    let e = match encodings {
        [] => return Some(Default::default()),
        [e] if e.typ == 0 => e,
        _ => return None,
    };
    let packing = match e.algo {
        0 => Packing::Zlib,
        3 if e.settings.is_empty() => Packing::None,
        3 => Packing::Strip(e.settings.clone()),
        _ => return None,
    };
    let of = |scope| {
        if e.scope & scope != 0 {
            packing.clone()
        } else {
            Packing::None
        }
    };
    Some((of(SCOPE_FRAMES), of(SCOPE_CODEC_PRIVATE)))
}

pub(super) fn parse_info(payload: &[u8]) -> Result<RawInfo, Error> {
    let mut info = RawInfo::default();
    {
        let mut specs = [
            ebml::Spec::uint(ID_TIMECODE_SCALE, |v| info.timescale = v.uint),
            ebml::Spec::float(ID_DURATION, |v| info.duration = v.float),
        ];
        ebml::Cursor::over(payload).parse_master(&mut specs)?;
    }
    Ok(info)
}
/// One ContentEncoding, and whether it is encryption. Absent elements have the
/// spec defaults: compression (type 0) with zlib (algorithm 0) of the frames.
fn parse_encoding(c: &mut ebml::Cursor<'_>) -> Result<(RawEncoding, bool), Error> {
    let mut e = RawEncoding::default();
    let mut encryption = false;
    c.parse_master(&mut [
        ebml::Spec::uint(ID_CONTENT_ENCODING_SCOPE, |v| e.scope = v.uint),
        ebml::Spec::uint(ID_CONTENT_ENCODING_TYPE, |v| e.typ = v.uint),
        ebml::Spec::master(
            ID_CONTENT_COMPRESSION,
            vec![
                ebml::Spec::uint(ID_CONTENT_COMP_ALGO, |v| e.algo = v.uint),
                ebml::Spec::binary(ID_CONTENT_COMP_SETTINGS, |v| e.settings = v.str.to_vec()),
            ],
        ),
        ebml::Spec::custom(ID_CONTENT_ENCRYPTION, |_, _| {
            encryption = true;
            Ok(())
        }),
    ])?;
    let encrypted = encryption || e.typ == 1;
    Ok((e, encrypted))
}
/// The Dolby Vision configuration of one BlockAdditionMapping, when it is one:
/// its BlockAddIDType is the four characters of the MP4 box, its extra data
/// the box's payload.
fn parse_dovi_mapping(c: &mut ebml::Cursor<'_>) -> Result<Option<media::DoviConfig>, Error> {
    let mut typ = 0;
    let mut extra = Vec::new();
    c.parse_master(&mut [
        ebml::Spec::uint(ID_BLOCK_ADD_ID_TYPE, |v| typ = v.uint),
        ebml::Spec::binary(ID_BLOCK_ADD_ID_EXTRA_DATA, |v| extra = v.str.to_vec()),
    ])?;
    let is_dovi = media::DOVI_BOXES
        .iter()
        .any(|name| u64::from(u32::from_be_bytes(**name)) == typ);
    Ok(media::DoviConfig::parse(&extra).filter(|_| is_dovi))
}
pub(super) fn parse_tracks(payload: &[u8]) -> Result<Vec<RawTrack>, Error> {
    use std::cell::RefCell;
    let mut tracks = Vec::new();
    let mut top = ebml::Cursor::over(payload);
    while top.pos < top.end {
        let (id, _) = top.read_id()?;
        if id != ID_TRACK_ENTRY {
            top.parse_element(None)?;
            continue;
        }
        if media::track_count_exceeded(tracks.len()) {
            return Err(bad("mkv tracks: too many entries"));
        }
        let size = top.read_size(false)?;
        let end = top.pos + size as usize;
        if end > top.end {
            return Err(bad("mkv track entry overflows scope"));
        }
        let track = RefCell::new(RawTrack {
            default_flag: true,
            language: b"eng".to_vec(),
            ..Default::default()
        });
        {
            let mut fields = [
                ebml::Spec::uint(ID_TRACK_NUMBER, |v| track.borrow_mut().num = v.uint),
                ebml::Spec::uint(ID_TRACK_TYPE, |v| track.borrow_mut().typ = v.uint),
                ebml::Spec::string(ID_TRACK_CODEC_ID, |v| {
                    track.borrow_mut().codec_id = v.str.to_vec()
                }),
                ebml::Spec::binary(ID_TRACK_CODEC_PRIVATE, |v| {
                    track.borrow_mut().codec_private = v.str.to_vec()
                }),
                ebml::Spec::uint(ID_TRACK_DEFAULT_DURATION, |v| {
                    track.borrow_mut().default_duration = v.uint
                }),
                ebml::Spec::uint(ID_TRACK_CODEC_DELAY, |v| {
                    track.borrow_mut().codec_delay = v.uint
                }),
                ebml::Spec::string(ID_TRACK_LANGUAGE, |v| {
                    track.borrow_mut().language = v.str.to_vec()
                }),
                ebml::Spec::string(ID_TRACK_NAME, |v| {
                    let mut t = track.borrow_mut();
                    t.name = v.str.to_vec();
                    t.name_set = true;
                }),
                ebml::Spec::uint(ID_TRACK_FLAG_DEFAULT, |v| {
                    track.borrow_mut().default_flag = v.uint != 0
                }),
                ebml::Spec::uint(ID_TRACK_FLAG_FORCED, |v| {
                    track.borrow_mut().forced_flag = v.uint != 0
                }),
                ebml::Spec::uint(ID_TRACK_FLAG_HEARING_IMPAIRED, |v| {
                    track.borrow_mut().hearing_impaired_flag = v.uint != 0
                }),
                ebml::Spec::master(
                    ID_TRACK_VIDEO,
                    vec![
                        ebml::Spec::uint(ID_VIDEO_PIXEL_WIDTH, |v| {
                            track.borrow_mut().pixel_width = v.uint
                        }),
                        ebml::Spec::uint(ID_VIDEO_PIXEL_HEIGHT, |v| {
                            track.borrow_mut().pixel_height = v.uint
                        }),
                        ebml::Spec::uint(ID_VIDEO_CROP_LEFT, |v| {
                            track.borrow_mut().crop.left = u16::try_from(v.uint).unwrap_or(0)
                        }),
                        ebml::Spec::uint(ID_VIDEO_CROP_TOP, |v| {
                            track.borrow_mut().crop.top = u16::try_from(v.uint).unwrap_or(0)
                        }),
                        ebml::Spec::uint(ID_VIDEO_CROP_RIGHT, |v| {
                            track.borrow_mut().crop.right = u16::try_from(v.uint).unwrap_or(0)
                        }),
                        ebml::Spec::uint(ID_VIDEO_CROP_BOTTOM, |v| {
                            track.borrow_mut().crop.bottom = u16::try_from(v.uint).unwrap_or(0)
                        }),
                        ebml::Spec::master(
                            ID_VIDEO_PROJECTION,
                            vec![
                                ebml::Spec::uint(ID_PROJECTION_TYPE, |v| {
                                    track.borrow_mut().projection.kind = v.uint
                                }),
                                ebml::Spec::float(ID_PROJECTION_POSE_YAW, |v| {
                                    track.borrow_mut().projection.yaw = v.float
                                }),
                                ebml::Spec::float(ID_PROJECTION_POSE_PITCH, |v| {
                                    track.borrow_mut().projection.pitch = v.float
                                }),
                                ebml::Spec::float(ID_PROJECTION_POSE_ROLL, |v| {
                                    track.borrow_mut().projection.roll = v.float
                                }),
                            ],
                        ),
                        ebml::Spec::master(
                            ID_VIDEO_COLOUR,
                            vec![ebml::Spec::uint(ID_VIDEO_TRANSFER_CHARACTERISTICS, |v| {
                                track.borrow_mut().transfer_char = v.uint
                            })],
                        ),
                    ],
                ),
                ebml::Spec::custom(ID_BLOCK_ADDITION_MAPPING, |c, _| {
                    let dovi = parse_dovi_mapping(c)?;
                    let mut t = track.borrow_mut();
                    t.dovi = t.dovi.or(dovi);
                    Ok(())
                }),
                ebml::Spec::master(
                    ID_CONTENT_ENCODINGS,
                    vec![ebml::Spec::custom(ID_CONTENT_ENCODING, |c, _| {
                        let (encoding, encrypted) = parse_encoding(c)?;
                        let mut t = track.borrow_mut();
                        t.protected |= encrypted;
                        // `track_packing` refuses two, however many there are.
                        if t.encodings.len() < 2 {
                            t.encodings.push(encoding);
                        }
                        Ok(())
                    })],
                ),
                ebml::Spec::master(
                    ID_TRACK_AUDIO,
                    vec![
                        ebml::Spec::float(ID_AUDIO_SAMPLING_FREQ, |v| {
                            track.borrow_mut().sample_rate = v.float
                        }),
                        ebml::Spec::uint(ID_AUDIO_BIT_DEPTH, |v| {
                            track.borrow_mut().bit_depth = v.uint
                        }),
                        ebml::Spec::uint(ID_AUDIO_CHANNELS, |v| {
                            track.borrow_mut().channels = v.uint
                        }),
                    ],
                ),
            ];
            ebml::Cursor::new(top.buf, top.pos, end - top.pos).parse_master(&mut fields)?;
        }
        tracks.push(track.into_inner());
        top.pos = end;
    }
    Ok(tracks)
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CueEntry {
    pub track: u64,
    pub time: u64,
    pub cluster_pos: u64,
    pub relative_pos: u64,
}
/// The complete cue positions. CueTrack and CueClusterPosition are mandatory, so
/// each entry has at least 8 bytes in the file.
pub(super) fn parse_cues(payload: &[u8]) -> Result<Vec<CueEntry>, Error> {
    use std::cell::Cell;
    let mut cues = Vec::new();
    {
        let point = ebml::Spec::custom(ID_CUE_POINT, |c, _| {
            let time = Cell::new(0u64);
            let mut rows = Vec::new();
            {
                let row = ebml::Spec::custom(ID_CUE_TRACK_POSITIONS, |c, end| {
                    let mut entry = CueEntry {
                        time: time.get(),
                        ..Default::default()
                    };
                    let mut cluster_pos = None;
                    {
                        let mut fields = [
                            ebml::Spec::uint(ID_CUE_TRACK, |v| entry.track = v.uint),
                            ebml::Spec::uint(ID_CUE_CLUSTER_POSITION, |v| {
                                cluster_pos = Some(v.uint)
                            }),
                            ebml::Spec::uint(ID_CUE_RELATIVE_POSITION, |v| {
                                entry.relative_pos = v.uint
                            }),
                        ];
                        ebml::Cursor::new(c.buf, c.pos, end - c.pos).parse_master(&mut fields)?;
                    }
                    if let (1.., Some(pos)) = (entry.track, cluster_pos) {
                        entry.cluster_pos = pos;
                        rows.push(entry);
                    }
                    Ok(())
                });
                let mut fields = [ebml::Spec::uint(ID_CUE_TIME, |v| time.set(v.uint)), row];
                c.parse_master(&mut fields)?;
            }
            cues.extend(rows);
            Ok(())
        });
        ebml::Cursor::over(payload).parse_master(&mut [point])?;
    }
    Ok(cues)
}

pub(crate) fn language_id(code: &[u8]) -> crate::media::LanguageId {
    if code.len() < 3 {
        return 0;
    }
    let mut value = 0u32;
    for c in &code[..3] {
        let c = c.to_ascii_lowercase();
        if !c.is_ascii_lowercase() {
            return 0;
        }
        value = value * 27 + (c - b'a' + 1) as u32;
    }
    value
}

#[derive(Clone, Debug, Default)]
pub(super) struct SourceTags {
    pub label: crate::media::ByteString,
    pub lang_str: crate::media::ByteString,
    pub lang_id: crate::media::LanguageId,
}
fn codec_media_type(c: crate::media::CodecId) -> crate::media::MediaType {
    use crate::media::{CodecId as C, MediaType as M};
    match c {
        C::AVC | C::HEVC | C::VP8 | C::VP9 | C::AV1 | C::MPEG2 | C::MPEG4 | C::VC1 => M::Video,
        C::AAC
        | C::AC3
        | C::EAC3
        | C::MP3
        | C::DTS
        | C::Vorbis
        | C::Opus
        | C::FLAC
        | C::TrueHD
        | C::PCM
        | C::ALAC
        | C::MP2 => M::Audio,
        C::WebVTT | C::SRT | C::ASS | C::SSA | C::MovText | C::PGS | C::VobSub | C::DVBSub => {
            M::Subtitle
        }
        _ => M::None,
    }
}
/// The channels, sample rate and bit depth of an audio track.
///
/// A Matroska Audio element may omit a field that has its spec default
/// (Channels = 1, SamplingFrequency = 8000; BitDepth has none), and a parsed
/// value of 0 is out of range, so 0 means "absent" here. nginx-vod-module
/// serves the absent values as 0, which a browser rejects (a 0 channel count in
/// the fLaC entry disagrees with dfLa). Order of trust:
///
/// - FLAC: the CodecPrivate STREAMINFO, which the decoder uses, over Tracks.
/// - Other codecs: the Tracks value; when absent, the CodecPrivate value if
///   the codec carries one (AAC AudioSpecificConfig, Opus OpusHead), then the
///   spec default.
/// - DTS: absent values stay 0, `derive_dts` fills them from the first frame.
fn audio_params(
    codec: crate::media::CodecId,
    t: &RawTrack,
    codec_private: &[u8],
) -> (u16, u32, u16) {
    use crate::media::CodecId as C;
    // A number over 16 bits counts as absent.
    let field = |v: u64| u16::try_from(v).unwrap_or(0);
    let bits = field(t.bit_depth);
    if codec == C::FLAC {
        if let Some(si) = crate::codec::parse_flac_streaminfo(codec_private) {
            return (si.channels, si.sample_rate, si.bits_per_sample);
        }
    }
    let declared_rate = if t.sample_rate > 0.0 {
        t.sample_rate as u32
    } else {
        0
    };
    if codec == C::DTS {
        return (field(t.channels), declared_rate, bits);
    }
    let (private_channels, private_rate) = match codec {
        C::AAC => crate::codec::parse_audio_specific_config(codec_private)
            .map_or((0, 0), |asc| (asc.channels, asc.sample_rate)),
        C::Opus if codec_private.len() >= 19 && codec_private.starts_with(b"OpusHead") => {
            (u16::from(codec_private[9]), 48000)
        }
        C::Opus => (0, 48000),
        _ => (0, 0),
    };
    let channels = match field(t.channels) {
        0 if private_channels > 0 => private_channels,
        0 => 1,
        n => n,
    };
    let rate = match declared_rate {
        0 if private_rate > 0 => private_rate,
        0 => 8000,
        n => n,
    };
    (channels, rate, bits)
}

pub(super) fn build_tracks(
    raw: &[RawTrack],
    timescale: u32,
    duration: u64,
    p: &crate::media::ParseParams,
    src: &SourceTags,
) -> Result<Vec<crate::media::Track>, Error> {
    use crate::media::{CodecId as C, MediaType as M};
    let mut tracks = Vec::new();
    let mut indexes = [0u32; media::MEDIA_TYPE_COUNT];
    for (i, t) in raw.iter().enumerate() {
        let typ = match t.typ {
            1 => M::Video,
            2 => M::Audio,
            0x11 => M::Subtitle,
            _ => continue,
        };
        if t.protected {
            if typ == M::Subtitle {
                continue;
            }
            return Err(media::ERR_PROTECTED.clone());
        }
        let Some(codec) = lookup_codec(&t.codec_id, &t.codec_private) else {
            continue;
        };
        if codec_media_type(codec.codec) != typ || !media::codec_in_mask(codec.codec, p.codecs_mask)
        {
            continue;
        }
        // A block names its track with the whole number.
        let Ok(track_id) = u32::try_from(t.num) else {
            continue;
        };
        let Some((packing, private_packing)) = track_packing(&t.encodings) else {
            if typ == M::Subtitle {
                continue;
            }
            return Err(media::ERR_UNSUPPORTED_COMPRESSION.clone());
        };
        let mut lang_id = language_id(&t.language);
        let mut lang_str: media::ByteString = t.language.clone().into();
        let mut name: media::ByteString = t.name.clone().into();
        if !src.label.is_empty() {
            name = src.label.clone();
            if !src.lang_str.is_empty() {
                lang_str = src.lang_str.clone();
                lang_id = src.lang_id;
            }
        }
        let index = indexes[typ.0 as usize];
        indexes[typ.0 as usize] += 1;
        if let Some(masks) = &p.required_tracks_mask {
            if !media::track_mask_is_bit_set(&masks[typ.0 as usize], index) {
                continue;
            }
        }
        if let Some(mask) = p.langs_mask {
            if typ == M::Audio && mask & 1u64.checked_shl(lang_id).unwrap_or(0) == 0 {
                continue;
            }
        }
        // One that does not unpack counts as absent; an absent one stays so.
        let codec_private = if t.codec_private.is_empty() {
            Default::default()
        } else {
            private_packing
                .unpack(0, &t.codec_private, MAX_UNPACKED_CODEC_PRIVATE)
                .unwrap_or_default()
        };
        if codec.extra_data_required && codec_private.is_empty() {
            if typ == M::Video {
                return Err(bad("mkv_metadata_parse: no extra data for track"));
            }
            continue;
        }
        let mut info = media::MediaInfo::default();
        if typ == M::Video {
            let min_dur = media::rescale_time(t.default_duration, NANOS_PER_SEC as u32, timescale);
            if min_dur == 0 {
                return Err(bad("mkv_metadata_parse: min frame duration is zero"));
            }
            info.min_frame_duration = media::frame_ticks(min_dur);
            info.frame_duration_ns = t.default_duration;
            let (Ok(width), Ok(height)) =
                (u16::try_from(t.pixel_width), u16::try_from(t.pixel_height))
            else {
                return Err(bad("mkv_metadata_parse: the picture is too large"));
            };
            info.video = Some(Box::new(media::VideoInfo {
                width,
                height,
                colour_transfer: u8::try_from(t.transfer_char).unwrap_or(0),
                dovi: t.dovi,
                orientation: t.projection.orientation(),
                crop: t.crop,
                ..Default::default()
            }));
        } else if typ == M::Audio {
            let (channels, sample_rate, bits_per_sample) =
                audio_params(codec.codec, t, &codec_private);
            let mut audio = media::AudioInfo {
                bits_per_sample,
                channels,
                sample_rate,
                ..Default::default()
            };
            audio.object_type_id = match codec.codec {
                C::AAC => 0x40,
                C::MP3 if audio.sample_rate > 24000 => 0x6b,
                C::MP3 => 0x69,
                C::DTS => 0xa9,
                _ => 0,
            };
            info.audio = Some(Box::new(audio));
        }
        info.tags.lang_str = lang_str.clone();
        info.tags.language = lang_id;
        info.tags.is_default = t.default_flag;
        if t.name_set {
            info.tags.title = name.clone();
        }
        info.tags.label = if !name.is_empty() {
            name
        } else if lang_id > 0 && lang_str == "eng" {
            "English".into()
        } else {
            lang_str
        };
        info.media_type = typ;
        info.codec_id = codec.codec;
        info.format = match &info.video {
            // An ordinary HEVC decoder shows this picture in wrong colours,
            // so its sample entry and codec string name a Dolby Vision one.
            Some(v) if codec.codec == C::HEVC && v.needs_dovi_decoder() => FORMAT_DVH1,
            _ => codec.format,
        };
        info.track_id = track_id;
        info.timescale = timescale;
        info.frames_timescale = timescale;
        info.codec_delay = t.codec_delay;
        info.duration = duration;
        info.full_duration = duration;
        info.duration_millis = media::rescale_time(duration, timescale, 1000) as u32;
        info.extra_data = match codec.codec {
            // Until the first frame tells (`derive_from_first_frame`).
            C::AC3 => vec![0x50, 0x11, 0xe0],
            C::EAC3 => vec![0x07, 0x00, 0x20, 0x0f, 0x00, 0x00],
            // Its CodecPrivate is no `vpcC`.
            C::VP9 => Vec::new(),
            _ => codec_private.into_owned(),
        };
        info.packing = packing;
        tracks.push(media::Track {
            media_info: info,
            index,
            container_index: i as i64,
            forced: t.forced_flag,
            hearing_impaired: t.hearing_impaired_flag,
            ..Default::default()
        });
    }
    Ok(tracks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media;

    /// One audio TrackEntry: number 1, `codec`, `private`, Audio `audio`.
    fn audio_entry(codec: &[u8], private: &[u8], audio: &[u8]) -> Vec<u8> {
        let mut body = vec![0xd7, 0x81, 0x01, 0x83, 0x81, 0x02];
        body.extend_from_slice(&[0x86, 0x80 | codec.len() as u8]);
        body.extend_from_slice(codec);
        if !private.is_empty() {
            body.extend_from_slice(&[0x63, 0xa2, 0x80 | private.len() as u8]);
            body.extend_from_slice(private);
        }
        body.extend_from_slice(&[0xe1, 0x80 | audio.len() as u8]);
        body.extend_from_slice(audio);
        let mut entry = vec![0xae, 0x80 | body.len() as u8];
        entry.extend_from_slice(&body);
        entry
    }

    /// (channels, sample rate, bits per sample) of the one audio track.
    fn audio_of(entry: &[u8]) -> (u16, u32, u16) {
        let params = media::ParseParams {
            codecs_mask: u64::MAX,
            ..Default::default()
        };
        let raw = parse_tracks(entry).unwrap();
        let tracks = build_tracks(&raw, 1000, 12000, &params, &SourceTags::default()).unwrap();
        let a = tracks[0].media_info.audio.as_ref().unwrap();
        (a.channels, a.sample_rate, a.bits_per_sample)
    }

    /// FLAC CodecPrivate: magic, STREAMINFO block header, then STREAMINFO.
    fn flac_private(rate: u32, channels: u8, bits: u8) -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        let mut si = [0u8; 34];
        si[..4].copy_from_slice(&[0x10, 0, 0x10, 0]);
        si[10] = (rate >> 12) as u8;
        si[11] = (rate >> 4) as u8;
        si[12] = ((rate & 0xf) as u8) << 4 | (channels - 1) << 1 | (bits - 1) >> 4;
        si[13] = ((bits - 1) & 0xf) << 4;
        out.extend_from_slice(&si);
        out
    }

    const FLOAT_48K: [u8; 10] = [0xb5, 0x88, 0x40, 0xe7, 0x70, 0, 0, 0, 0, 0];

    // An Audio element may omit fields that have a spec default: Channels 1,
    // SamplingFrequency 8000. BitDepth has none and stays unknown (0).
    #[test]
    fn audio_element_defaults() {
        assert_eq!(audio_of(&audio_entry(b"A_AC3", &[], &[])), (1, 8000, 0));
        let mut declared = vec![0x9f, 0x81, 0x06, 0x62, 0x64, 0x81, 0x18];
        declared.extend_from_slice(&FLOAT_48K);
        assert_eq!(
            audio_of(&audio_entry(b"A_EAC3", &[], &declared)),
            (6, 48000, 24)
        );
        // AAC and Opus fill an absent value from their CodecPrivate.
        let asc = [0x11, 0x90]; // AAC-LC, 48 kHz, 2 channels
        assert_eq!(audio_of(&audio_entry(b"A_AAC", &asc, &[])), (2, 48000, 0));
        assert_eq!(
            audio_of(&audio_entry(b"A_AAC", &asc, &[0x9f, 0x81, 0x01])),
            (1, 48000, 0),
            "a declared value wins over the AudioSpecificConfig"
        );
        let head = b"OpusHead\x01\x06\x38\x01\x80\xbb\x00\x00\x00\x00\x01";
        assert_eq!(audio_of(&audio_entry(b"A_OPUS", head, &[])), (6, 48000, 0));
        // DTS keeps absent values at 0 for derive_dts (first frame).
        assert_eq!(audio_of(&audio_entry(b"A_DTS", &[], &[])), (0, 0, 0));
    }

    // FLAC: the STREAMINFO in CodecPrivate wins over omitted or disagreeing
    // Tracks values (a 0 channel count made Chrome refuse the fLaC entry).
    #[test]
    fn flac_streaminfo_wins() {
        let private = flac_private(48000, 1, 24);
        assert_eq!(
            audio_of(&audio_entry(b"A_FLAC", &private, &[])),
            (1, 48000, 24)
        );
        let mut wrong = vec![0x9f, 0x81, 0x06, 0x62, 0x64, 0x81, 0x10];
        wrong.extend_from_slice(&FLOAT_48K);
        let private = flac_private(96000, 2, 24);
        assert_eq!(
            audio_of(&audio_entry(b"A_FLAC", &private, &wrong)),
            (2, 96000, 24)
        );
        // Without a usable STREAMINFO the Tracks values and defaults apply.
        assert_eq!(
            audio_of(&audio_entry(b"A_FLAC", b"fLaC\x80\x00\x00\x10", &[])),
            (1, 8000, 0)
        );
        assert_eq!(
            crate::codec::parse_flac_streaminfo(&private[4..]),
            Some(crate::codec::FlacStreamInfo {
                sample_rate: 96000,
                channels: 2,
                bits_per_sample: 24
            }),
            "STREAMINFO without the magic (a dfLa payload)"
        );
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct BaseMetadata {
    pub tracks: Vec<crate::media::Track>,
    pub timescale: u32,
    pub duration: u64,
    pub duration_unknown: bool,
    pub cues: Vec<CueEntry>,
    pub layout: FileLayout,
    pub default_durs: Vec<u64>,
    pub start_time: u64,
    pub end_time: u64,
    pub max_frame_count: u32,
    pub parse_frames: bool,
    pub read_offset: u64,
    pub frame_window: Vec<u8>,
}
pub(super) fn parse_metadata(
    p: &crate::media::ParseParams,
    parts: &[Vec<u8>],
    src: &SourceTags,
) -> Result<BaseMetadata, Error> {
    if parts.len() != SECTION_COUNT {
        return Err(bad(&format!(
            "mkv_metadata_parse: {} parts, want {}",
            parts.len(),
            SECTION_COUNT
        )));
    }
    let info = parse_info(&parts[SECTION_INFO]).map_err(|e| wrap("mkv_metadata_parse: info", e))?;
    if info.timescale == 0 {
        return Err(bad("mkv_metadata_parse: timescale is zero"));
    }
    let timescale = (NANOS_PER_SEC / info.timescale) as u32;
    if timescale as u64 * info.timescale != NANOS_PER_SEC {
        return Err(bad("mkv_metadata_parse: timescale does not divide 1e9"));
    }
    if info.duration != 0.0
        && info.duration > (media::MAX_DURATION_SEC as u64 * timescale as u64) as f64
    {
        return Err(bad("mkv_metadata_parse: duration too big"));
    }
    // Negative and NaN are 0, which is "unknown".
    let duration = info.duration as u64;
    let raw =
        parse_tracks(&parts[SECTION_TRACKS]).map_err(|e| wrap("mkv_metadata_parse: tracks", e))?;
    let tracks = build_tracks(&raw, timescale, duration, p, src)?;
    let mut cues =
        parse_cues(&parts[SECTION_CUES]).map_err(|e| wrap("mkv_metadata_parse: cues", e))?;
    cues.retain(|c| !media::timeline_exceeded(c.time, timescale));
    let mut layout = FileLayout::default();
    if parts[SECTION_LAYOUT].len() == 16 {
        layout.position_reference =
            u64::from_le_bytes(parts[SECTION_LAYOUT][..8].try_into().unwrap());
        layout.segment_size = u64::from_le_bytes(parts[SECTION_LAYOUT][8..].try_into().unwrap());
    }
    let mut default_durs = vec![0; tracks.len()];
    let mut track_idx = std::collections::HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        track_idx.insert(t.media_info.track_id, i);
    }
    for t in raw {
        if let Some(&i) = u32::try_from(t.num).ok().and_then(|n| track_idx.get(&n)) {
            let ticks = media::rescale_time(t.default_duration, NANOS_PER_SEC as u32, timescale);
            default_durs[i] = media::frame_ticks(ticks) as u64;
        }
    }
    Ok(BaseMetadata {
        tracks,
        timescale,
        duration,
        duration_unknown: duration == 0,
        cues,
        layout,
        default_durs,
        ..Default::default()
    })
}

sentinel!(ERR_SHORT, "mkv: short buffer");

pub struct MetadataReader {
    max_size: u64,
    layout: Option<FileLayout>,
    section: usize,
    sections: [Vec<u8>; SECTION_COUNT],
    size_limit: u64,
    file_size: u64,
    doc_type: Vec<u8>,
}
impl MetadataReader {
    pub fn new(buf: &[u8], max_metadata_size: u64) -> Result<Self, Error> {
        let header = ebml::Cursor::over(buf)
            .parse_header()
            .map_err(|_| crate::media::ERR_NOT_THIS_FORMAT.clone())?;
        if header.doc_type != b"matroska" && header.doc_type != b"webm" {
            return Err(crate::media::ERR_NOT_THIS_FORMAT.clone());
        }
        Ok(Self {
            max_size: max_metadata_size,
            layout: None,
            section: 0,
            sections: Default::default(),
            size_limit: max_metadata_size,
            file_size: 0,
            doc_type: header.doc_type.to_vec(),
        })
    }
    pub fn doc_type(&self) -> &[u8] {
        &self.doc_type
    }
    pub fn set_file_size(&mut self, size: i64) {
        if size > 0 {
            self.file_size = size as u64;
        }
    }
    pub fn metadata_limit(&self) -> u64 {
        self.max_size
    }
}
fn section_data_at(
    offset: u64,
    buf: &[u8],
    pos: u64,
    want_id: u32,
    limit: u64,
) -> Result<(&[u8], u64), Error> {
    if pos < offset || pos + 16 > offset + buf.len() as u64 {
        return Err(ERR_SHORT.clone());
    }
    let rel = &buf[(pos - offset) as usize..];
    let mut c = ebml::Cursor::over(rel);
    let (id, _) = c.read_id().map_err(|_| ERR_SHORT.clone())?;
    if id != want_id {
        return Err(bad(&format!(
            "mkv section: expected 0x{want_id:x} got 0x{id:x}"
        )));
    }
    let (size, size_len) = c.read_num(8, true).map_err(|_| ERR_SHORT.clone())?;
    if ebml::is_unknown_size(size, size_len) {
        return Err(bad(&format!("mkv section 0x{want_id:x} has unknown size")));
    }
    if size > limit {
        return Err(bad("mkv section size exceeds the limit"));
    }
    if c.pos as u64 + size > rel.len() as u64 {
        return Err(ERR_SHORT.clone());
    }
    Ok((&rel[c.pos..c.pos + size as usize], c.pos as u64 + size))
}
impl crate::media::MetadataReader for MetadataReader {
    fn read_metadata(
        &mut self,
        offset: u64,
        buf: &[u8],
    ) -> (Vec<Vec<u8>>, crate::media::ReadRequest, Result<(), Error>) {
        use crate::media::{ReadRequest, ERR_AGAIN};
        let fail = |e| (vec![], ReadRequest::default(), Err(e));
        if self.layout.is_none() {
            if offset != 0 {
                return fail(bad("mkv reader: first read must start at 0"));
            }
            let file_size = if self.file_size == 0 {
                buf.len() as u64
            } else {
                self.file_size
            };
            match get_file_layout_size(buf, file_size) {
                Ok(layout) => self.layout = Some(layout),
                Err(e) if e.is(&ebml::ERR_BAD_DATA) && (buf.len() as u64) < self.max_size => {
                    return (
                        vec![],
                        ReadRequest {
                            offset: 0,
                            size: 65536,
                            ..Default::default()
                        },
                        Err(ERR_AGAIN.clone()),
                    )
                }
                Err(e) => return fail(e),
            }
        }
        let layout = self.layout.as_ref().unwrap();
        while self.section < layout.positions.len() {
            let sp = layout.positions[self.section];
            let want = [ID_INFO, ID_TRACKS, ID_CUES][sp.index];
            match section_data_at(offset, buf, sp.pos, want, self.size_limit) {
                Ok((payload, _)) => {
                    self.sections[sp.index] = payload.to_vec();
                    self.size_limit -= payload.len() as u64;
                    self.section += 1;
                }
                Err(e) if e.is(&ERR_SHORT) => {
                    return (
                        vec![],
                        ReadRequest {
                            offset: sp.pos,
                            size: 65536,
                            ..Default::default()
                        },
                        Err(ERR_AGAIN.clone()),
                    )
                }
                Err(e) => return fail(e),
            }
        }
        let mut encoded = layout.position_reference.to_le_bytes().to_vec();
        encoded.extend_from_slice(&layout.segment_size.to_le_bytes());
        self.sections[SECTION_LAYOUT] = encoded;
        (self.sections.to_vec(), ReadRequest::default(), Ok(()))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
