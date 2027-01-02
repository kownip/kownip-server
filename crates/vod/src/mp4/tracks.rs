//! Track metadata parsing, ported from internal/mp4/tracks.go.
use super::atoms::*;
use crate::{error::Error, media};

#[derive(Default)]
pub(super) struct MetaParse {
    pub params: media::ParseParams,
    pub info: media::MediaInfo,
    /// The object type of the sample entry's esds, which names the codec of an
    /// `mp4a` or `mp4v` entry.
    pub object_type_id: u8,
}

// port of mp4_parser_parse_mvhd_atom (vod/mp4/mp4_parser.c:2652)
pub(super) fn parse_mvhd(moov: &[u8], a: &AtomInfo) -> Result<u32, Error> {
    let p = a.payload(moov);
    if p.len() < 16 {
        return Err(bad_data!("mvhd atom size {} too small", p.len()));
    }
    if p[0] == 1 {
        if p.len() < 24 {
            return Err(bad_data!("mvhd atom size {} too small (2)", p.len()));
        }
        Ok(be32(&p[20..24]))
    } else {
        Ok(be32(&p[12..16]))
    }
}

// port of mp4_parser_parse_hdlr_atom (vod/mp4/mp4_parser.c:253)
pub(super) fn parse_hdlr(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.len() < 24 {
        return Err(bad_data!("hdlr atom size {} too small", p.len()));
    }
    mp.info.media_type = match &p[8..12] {
        b"vide" => media::MediaType::Video,
        b"soun" => media::MediaType::Audio,
        b"sbtl" | b"text" | b"subt" => media::MediaType::Subtitle,
        _ => media::MediaType::None,
    };
    let name = hdlr_name(p);
    if mp.info.media_type == media::MediaType::Subtitle {
        if !matches!(
            name.as_bytes(),
            b"" | b"SubtitleHandler" | b"TextHandler" | b"Subtitle" | b"Text"
        ) {
            mp.info.tags.title = name;
        }
    } else if mp.params.parse_type & media::PARSE_FLAG_HDLR_NAME != 0
        && mp.info.tags.label.is_empty()
    {
        mp.info.tags.label = name;
    }
    Ok(())
}
fn hdlr_name(p: &[u8]) -> media::ByteString {
    if p.len() <= 24 {
        return media::ByteString::default();
    }
    let mut n = &p[24..];
    if n[0] as usize == n.len() - 1 {
        n = &n[1..];
    }
    while n.last() == Some(&0) {
        n = &n[..n.len() - 1];
    }
    n.to_vec().into()
}

// port of mp4_parser_parse_tkhd_atom (vod/mp4/mp4_parser.c:324)
pub(super) fn parse_tkhd(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.len() < 80 {
        return Err(bad_data!("tkhd atom size {} too small (1)", p.len()));
    }
    let offset = if p[0] == 1 {
        if p.len() < 96 {
            return Err(bad_data!("tkhd atom size {} too small (2)", p.len()));
        }
        20
    } else {
        12
    };
    mp.info.track_id = be32(&p[offset..offset + 4]);
    if mp.info.track_id == 0 {
        return Err(bad_data!("tkhd invalid track id"));
    }
    // The matrix (a b u c d v x y w) ends 8 bytes before the end of the box.
    let at = if p[0] == 1 { 52 } else { 40 };
    if let Some(video) = &mut mp.info.video {
        let n = |i: usize| be32(&p[at + 4 * i..at + 4 * i + 4]) as i32;
        video.orientation = media::Orientation::from_matrix([n(0), n(1), n(3), n(4)]);
    }
    Ok(())
}

// port of mp4_parser_parse_mdhd_atom (vod/mp4/mp4_parser.c:474)
pub(super) fn parse_mdhd(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.len() < 24 {
        return Err(bad_data!("mdhd atom size {} too small (1)", p.len()));
    }
    let (timescale, duration, language) = if p[0] == 1 {
        if p.len() < 36 {
            return Err(bad_data!("mdhd atom size {} too small (2)", p.len()));
        }
        (be32(&p[20..24]), be64(&p[24..32]), be16(&p[32..34]))
    } else {
        (be32(&p[12..16]), be32(&p[16..20]) as u64, be16(&p[20..22]))
    };
    if timescale == 0 {
        return Err(bad_data!("mdhd timescale is zero"));
    }
    if duration > media::MAX_DURATION_SEC as u64 * timescale as u64 {
        return Err(bad_data!("mdhd media duration {} too big", duration));
    }
    mp.info.timescale = timescale;
    mp.info.frames_timescale = timescale;
    mp.info.full_duration = duration;
    mp.info.duration_millis = media::rescale_time(duration, timescale, 1000) as u32;
    if language != 0 {
        let chars = [
            ((language >> 10) & 31) as u8 + 0x60,
            ((language >> 5) & 31) as u8 + 0x60,
            (language & 31) as u8 + 0x60,
        ];
        mp.info.tags.lang_str = chars.to_vec().into();
    }
    Ok(())
}

// port of mp4_parser_parse_elst_atom (vod/mp4/mp4_parser.c:363)
pub(super) fn parse_elst(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.is_empty() {
        return Ok(());
    }
    if p.len() < 8 {
        return Err(bad_data!("elst atom size {} too small", p.len()));
    }
    let entries = be32(&p[4..8]);
    if entries == 0 {
        return Err(bad_data!("elst zero entries"));
    }
    let v1 = p[0] == 1;
    let size = if v1 { 20u64 } else { 12u64 };
    if entries as u64 >= ((i32::MAX as u64 - 8) / size) {
        return Err(bad_data!("elst number of entries {} too big", entries));
    }
    if (p.len() as u64) < 8 + entries as u64 * size {
        return Err(bad_data!(
            "elst atom size {} too small to hold {} entries",
            p.len(),
            entries
        ));
    }
    if entries > 2 {
        return Err(bad_data!(
            "elst unsupported edit - atom has {} entries",
            entries
        ));
    }
    let time_at = |i: usize| -> i64 {
        if v1 {
            be64(&p[8 + i * 20 + 8..8 + i * 20 + 16]) as i64
        } else {
            be32(&p[8 + i * 12 + 4..8 + i * 12 + 8]) as i32 as i64
        }
    };
    let t = time_at(0);
    if t == -1 {
        mp.info.empty_duration = if v1 {
            be64(&p[8..16]) as i64
        } else {
            be32(&p[8..12]) as i32 as i64
        };
        if entries > 1 {
            mp.info.start_time = time_at(1);
        }
    } else if t >= 0 {
        if entries == 2 {
            return Err(bad_data!(
                "elst unsupported edit - atom has 2 entries and the first is not empty"
            ));
        }
        mp.info.start_time = t;
    } else {
        return Err(bad_data!("elst unsupported edit - time is {}", t));
    }
    if media::timeline_exceeded(mp.info.start_time.unsigned_abs(), mp.info.timescale) {
        return Err(bad_data!("elst start time {} too big", mp.info.start_time));
    }
    Ok(())
}

// port of media_format_finalize_track (vod/media_format.c:7)
pub(super) fn finalize_track(mut parse_type: u32, info: &mut media::MediaInfo) {
    if info.media_type == media::MediaType::Audio {
        parse_type |= media::PARSE_FLAG_EXTRA_DATA;
    }
    if parse_type & (media::PARSE_FLAG_EXTRA_DATA | media::PARSE_FLAG_EXTRA_DATA_SIZE) == 0 {
        info.extra_data.clear();
    }
}

#[derive(Clone)]
pub(super) struct TrackMeta {
    pub info: media::MediaInfo,
    pub trak: TrakAtoms,
    pub track_index: u32,
    pub container_index: i64,
}
pub(super) struct Mp4BaseMetadata {
    pub tracks: std::sync::Mutex<Vec<TrackMeta>>,
    pub mvhd_timescale: u32,
    pub ftyp: Vec<u8>,
    pub moov: Vec<u8>,
    pub duration: u64,
    pub timescale: u32,
}
impl media::BaseMetadata for Mp4BaseMetadata {
    fn tracks(&self) -> Vec<media::Track> {
        self.tracks
            .lock()
            .unwrap()
            .iter()
            .map(|t| media::Track {
                media_info: t.info.clone(),
                index: t.track_index,
                container_index: t.container_index,
                ..Default::default()
            })
            .collect()
    }
    fn duration_and_timescale(&self) -> (u64, u32) {
        (self.duration, self.timescale)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// port of mp4_parser_parse_basic_metadata (vod/mp4/mp4_parser.c:3046)
impl Demuxer {
    pub fn parse_metadata_impl(
        &self,
        p: &media::ParseParams,
        parts: Vec<Vec<u8>>,
    ) -> Result<Box<dyn media::BaseMetadata>, Error> {
        let count = parts.len();
        let [ftyp, moov] = <[Vec<u8>; 2]>::try_from(parts)
            .map_err(|_| bad_data!("expected {} metadata parts, got {}", 2, count))?;
        let mut b = Mp4BaseMetadata {
            tracks: std::sync::Mutex::new(Vec::new()),
            mvhd_timescale: 0,
            ftyp,
            moov: Vec::new(),
            duration: 0,
            timescale: 0,
        };
        let mut indexes = [0u32; media::MEDIA_TYPE_COUNT];
        let mut container_index = 0;
        walk_atoms(&moov, 0, true, |a| {
            if a.is(b"mvhd") {
                b.mvhd_timescale = parse_mvhd(&moov, a)?;
            } else if a.is(b"trak") {
                process_trak(p, &moov, &mut b, &mut indexes, container_index, a)?;
                container_index += 1;
            }
            Ok(())
        })?;
        b.moov = moov;
        if b.mvhd_timescale == 0 {
            return Err(bad_data!("mvhd timescale was not set"));
        }
        Ok(Box::new(b))
    }
}

/// The sample entry an HEVC track is served with. Its name decides which decoder
/// a player picks: `dvh1` for a picture only a Dolby Vision decoder shows
/// right, an ordinary one for every other, whatever the source wrote.
fn hevc_entry(info: &media::MediaInfo) -> u32 {
    let needs_dovi = info.video.as_ref().is_some_and(|v| v.needs_dovi_decoder());
    match &info.format.to_le_bytes() {
        _ if needs_dovi => u32::from_le_bytes(*b"dvh1"),
        b"dvh1" if info.video.as_ref().is_some_and(|v| v.dovi.is_some()) => {
            u32::from_le_bytes(*b"hvc1")
        }
        b"dvhe" => u32::from_le_bytes(*b"hev1"),
        _ => info.format,
    }
}

fn process_trak(
    p: &media::ParseParams,
    moov: &[u8],
    b: &mut Mp4BaseMetadata,
    indexes: &mut [u32; media::MEDIA_TYPE_COUNT],
    container_index: i64,
    a: &AtomInfo,
) -> Result<(), Error> {
    let trak = collect_trak_atoms(moov, a)?;
    let mut mp = MetaParse {
        params: p.clone(),
        ..Default::default()
    };
    parse_hdlr(&mut mp, moov, &trak.hdlr)?;
    super::stsd::parse_stsd(&mut mp, moov, &trak.stsd)?;
    let mut extra_required = true;
    let format = mp.info.format.to_le_bytes();
    mp.info.codec_id = match mp.info.media_type {
        media::MediaType::Video => match &format {
            b"avc1" | b"h264" | b"H264" | b"dva1" => media::CodecId::AVC,
            b"hev1" | b"hvc1" | b"dvh1" | b"dvhe" => media::CodecId::HEVC,
            b"vp09" => media::CodecId::VP9,
            b"av01" => media::CodecId::AV1,
            b"mp4v" => {
                extra_required = false;
                match mp.object_type_id {
                    0x20 => media::CodecId::MPEG4,
                    0x60..=0x65 => media::CodecId::MPEG2,
                    _ => media::CodecId::Invalid,
                }
            }
            b"vc-1" => {
                extra_required = false;
                media::CodecId::VC1
            }
            _ => media::CodecId::Invalid,
        },
        media::MediaType::Audio => match &format {
            b"mp4a" => match mp.info.audio.as_ref().map_or(0, |a| a.object_type_id) {
                0x40 | 0x66 | 0x67 | 0x68 => media::CodecId::AAC,
                0x69 | 0x6b => {
                    extra_required = false;
                    media::CodecId::MP3
                }
                0xa9 => {
                    extra_required = false;
                    media::CodecId::DTS
                }
                _ => media::CodecId::Invalid,
            },
            b"ac-3" => {
                extra_required = false;
                media::CodecId::AC3
            }
            b"ec-3" => {
                extra_required = false;
                media::CodecId::EAC3
            }
            b"fLaC" => {
                extra_required = false;
                media::CodecId::FLAC
            }
            b"Opus" => media::CodecId::Opus,
            b"alac" => {
                extra_required = false;
                media::CodecId::ALAC
            }
            b"mlpa" => {
                extra_required = false;
                media::CodecId::TrueHD
            }
            b"ipcm" | b"fpcm" => {
                extra_required = false;
                media::CodecId::PCM
            }
            _ => media::CodecId::Invalid,
        },
        media::MediaType::Subtitle => {
            extra_required = false;
            match &format {
                b"tx3g" => media::CodecId::MovText,
                b"wvtt" => media::CodecId::WebVTT,
                b"stpp" => media::CodecId::TTML,
                b"c608" | b"c708" => media::CodecId::CEA608,
                _ => media::CodecId::Invalid,
            }
        }
        _ => media::CodecId::Invalid,
    };
    if mp.info.codec_id == media::CodecId::HEVC {
        mp.info.format = hevc_entry(&mp.info);
    }
    if mp.info.codec_id == media::CodecId::Invalid {
        return Ok(());
    }
    if p.codecs_mask != 0 && !media::codec_in_mask(mp.info.codec_id, p.codecs_mask) {
        return Ok(());
    }
    if extra_required && mp.info.extra_data.is_empty() {
        return Err(bad_data!("no extra data was parsed for track"));
    }
    parse_tkhd(&mut mp, moov, &trak.tkhd)?;
    parse_mdhd(&mut mp, moov, &trak.mdhd)?;
    if mp.info.media_type == media::MediaType::Subtitle {
        if trak.udta_name.present() {
            let mut title = trak.udta_name.payload(moov);
            while title.last() == Some(&0) {
                title = &title[..title.len() - 1];
            }
            mp.info.tags.title = title.to_vec().into();
        }
        mp.info.tags.label = if mp.info.tags.title.is_empty() {
            mp.info.tags.lang_str.clone()
        } else {
            mp.info.tags.title.clone()
        };
    }
    let i = mp.info.media_type.0 as usize;
    let track_index = indexes[i];
    indexes[i] += 1;
    if let Some(masks) = &p.required_tracks_mask {
        if !media::track_mask_is_bit_set(&masks[i], track_index) {
            return Ok(());
        }
    }
    if let Some(mask) = p.langs_mask {
        if mp.info.media_type == media::MediaType::Audio
            && mp.info.tags.language < 64
            && mask & (1 << mp.info.tags.language) == 0
        {
            return Ok(());
        }
    }
    if p.parse_type & media::PARSE_FLAG_EDIT_LIST != 0 {
        parse_elst(&mut mp, moov, &trak.elst)?;
    }
    if b.ftyp.len() >= 4 && &b.ftyp[..4] == b"mp42" {
        stts_total_duration(&mut mp, moov, &trak.stts)?;
    }
    if mp.info.duration_millis <= p.clip_from {
        return Ok(());
    }
    let duration = mp.info.duration_millis.min(p.clip_to) - p.clip_from;
    if duration != mp.info.duration_millis {
        mp.info.duration_millis = duration;
        mp.info.duration = duration as u64 * mp.info.timescale as u64 / 1000;
    } else {
        mp.info.duration = mp.info.full_duration;
    }
    finalize_track(p.parse_type, &mut mp.info);
    let mut tracks = b.tracks.lock().unwrap();
    if media::track_count_exceeded(tracks.len()) {
        return Err(Error::wrap(
            format!(
                "{}: track count exceeded the limit of {}",
                *ERR_BAD_REQUEST,
                media::MAX_TRACK_COUNT
            ),
            &ERR_BAD_REQUEST,
        ));
    }
    if b.duration == 0
        || (b.duration as u128 * mp.info.timescale as u128)
            < mp.info.duration as u128 * b.timescale as u128
    {
        b.duration = mp.info.duration;
        b.timescale = mp.info.timescale;
    }
    tracks.push(TrackMeta {
        info: mp.info,
        trak,
        track_index,
        container_index,
    });
    Ok(())
}

// port of mp4_parser_parse_stts_atom_total_duration_only (vod/mp4/mp4_parser.c:579)
fn stts_total_duration(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    let p = a.payload(moov);
    let n = super::frames::validate_stts(p)?;
    let (_, ticks) = super::frames::stts_totals(p, n);
    let duration = u64::try_from(ticks)
        .ok()
        .filter(|&d| !media::duration_exceeded(d, mp.info.timescale))
        .ok_or_else(|| bad_data!("stts media duration {} too big", ticks))?;
    mp.info.full_duration = duration;
    mp.info.duration_millis = media::rescale_time(duration, mp.info.timescale, 1000) as u32;
    Ok(())
}
