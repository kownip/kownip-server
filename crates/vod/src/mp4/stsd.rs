//! Sample description (stsd) parsing. Port of internal/mp4/stsd.go.

use super::atoms::*;
use super::tracks::MetaParse;
use crate::error::Error;
use crate::media::{self, AudioInfo, VideoInfo};

/// Ports mp4_parser_parse_stsd_atom (vod/mp4/mp4_parser.c:2424-2517).
/// Entry header is 8 bytes (size BE32, format LE32 — the endianness trap),
/// plus 8 more bytes when size >= 16; then a fixed 78-byte video
/// (stsd_video_t) or 20-byte audio (stsd_audio_t) body is skipped, and whatever
/// remains before the next entry is parsed for codec atoms. Multiple entries
/// are walked; the last one wins, like the C's loop. Unlike the C, which can
/// decrypt, one protected video or audio entry refuses the file.
/// port of mp4_parser_parse_stsd_atom (vod/mp4/mp4_parser.c:2424)
pub(super) fn parse_stsd(mp: &mut MetaParse, moov: &[u8], a: &AtomInfo) -> Result<(), Error> {
    if mp.info.media_type != media::MediaType::Video
        && mp.info.media_type != media::MediaType::Audio
        && mp.info.media_type != media::MediaType::Subtitle
    {
        return Ok(());
    }
    let payload = a.payload(moov);
    if !a.present() || payload.len() < 8 {
        return Err(bad_data!("stsd atom size {} too small", payload.len()));
    }
    let mut entries = be32(&payload[4..8]);
    // `cur` is an absolute offset range into moov.
    let mut cur = a.start + a.hdr_size + 8;
    let end = a.start + a.hdr_size + a.payload_len;
    while entries > 0 {
        let cur_len = end - cur;
        if cur_len < 8 {
            return Err(bad_data!("stsd not enough room for stsd entry"));
        }
        let size = be32(&moov[cur..cur + 4]);
        mp.info.format = le32(&moov[cur + 4..cur + 8]);
        if size < 8 {
            return Err(bad_data!(
                "stsd entry size {} is smaller than its header",
                size
            ));
        }
        if size as u64 > cur_len as u64 {
            return Err(bad_data!("stsd entry overflow the stream"));
        }
        let entry_start = cur;
        let entry = &moov[cur..cur + size as usize];
        cur += size as usize;
        if mp.info.media_type == media::MediaType::Subtitle {
            // 3GPP timed-text (tx3g) and the other text entries carry their
            // payload format in the 4CC only; the entry body (display flags,
            // justification, style, ftab) and any child boxes (vttC, etc.)
            // carry nothing the WebVTT conversion needs (task B1c).
            entries -= 1;
            continue;
        }
        if is_protected_entry(&entry[4..8]) {
            return Err(media::ERR_PROTECTED.clone());
        }
        let mut pos: usize = 8;
        if size >= 16 {
            pos += 8; // stsd_large_entry_header_t
        }
        if mp.info.media_type == media::MediaType::Video {
            pos = skip_stsd_video(mp, entry, pos)?;
        } else {
            pos = skip_stsd_audio(mp, entry, pos)?;
        }
        if pos > entry.len() {
            return Err(bad_data!("stsd stream overflow before reaching extra data"));
        }
        if pos + 8 < entry.len() {
            let off = entry_start + pos;
            let is_video = mp.info.media_type == media::MediaType::Video;
            walk_atoms(&moov[off..entry_start + entry.len()], off, true, |child| {
                if is_video {
                    parse_video_extra_atom(mp, moov, child)
                } else {
                    parse_audio_extra_atom(mp, moov, child)
                }
            })?;
        }
        entries -= 1;
    }
    Ok(())
}

/// The sample entry types of encrypted video and audio: Common Encryption
/// (`encv`, `enca`) and FairPlay (`drmi`, `drms`).
fn is_protected_entry(format: &[u8]) -> bool {
    matches!(format, b"encv" | b"enca" | b"drmi" | b"drms")
}

/// Ports mp4_parser_skip_stsd_atom_video (vod/mp4/mp4_parser.c:2338-2387):
/// 70-byte stsd_video_t body (mp4_defs.h: width/height at +16/+18) plus the
/// optional QuickTime palette.
/// port of mp4_parser_skip_stsd_atom_video (vod/mp4/mp4_parser.c:2338)
fn skip_stsd_video(mp: &mut MetaParse, entry: &[u8], mut pos: usize) -> Result<usize, Error> {
    if pos + 70 > entry.len() {
        return Err(bad_data!("stsd failed to skip audio/video data"));
    }
    let video = &entry[pos..pos + 70];
    // width/height at +16/+18 (mp4_defs.h:289-299 stsd_video_t).
    let v = mp
        .info
        .video
        .get_or_insert_with(|| Box::new(VideoInfo::default()));
    v.width = be16(&video[16..18]);
    v.height = be16(&video[18..20]);
    let bits = be16(&video[66..68]);
    let color_table = be16(&video[68..70]);
    let depth = bits & 0x1F;
    let grey = bits & 0x20;
    pos += 70;
    if (depth == 2 || depth == 4 || depth == 8) && grey == 0 && color_table == 0 {
        if pos + 8 > entry.len() {
            return Err(bad_data!("stsd failed to skip audio/video data"));
        }
        let start = be32(&entry[pos..pos + 4]);
        let end = be16(&entry[pos + 6..pos + 8]);
        pos += 8;
        if start <= 255 && end <= 255 && end >= start as u16 {
            pos += (end - start as u16 + 1) as usize * 8; // palette entries
        }
    }
    Ok(pos)
}

/// Ports mp4_parser_skip_stsd_atom_audio (vod/mp4/mp4_parser.c:2390-2421):
/// 20-byte body; channels, bits, packet size, sample rate as 16.16 fixed >> 16;
/// version 1/2 extras.
/// port of mp4_parser_skip_stsd_atom_audio (vod/mp4/mp4_parser.c:2390)
fn skip_stsd_audio(mp: &mut MetaParse, entry: &[u8], mut pos: usize) -> Result<usize, Error> {
    if pos + 20 > entry.len() {
        return Err(bad_data!("stsd failed to skip audio/video data"));
    }
    let audio = &entry[pos..pos + 20];
    let a = mp
        .info
        .audio
        .get_or_insert_with(|| Box::new(AudioInfo::default()));
    a.channels = be16(&audio[8..10]);
    a.bits_per_sample = be16(&audio[10..12]);
    a.packet_size = be16(&audio[14..16]);
    a.sample_rate = be32(&audio[16..20]) >> 16;
    let version = be16(&audio[..2]);
    pos += 20;
    match version {
        1 => pos += 16, // stsd_audio_qt_version_1_t
        2 => pos += 36, // stsd_audio_qt_version_2_t
        _ => {}
    }
    Ok(pos)
}

/// Ports mp4_parser_parse_video_extra_data_atom (vod/mp4/mp4_parser.c:2001-2037):
/// avcC/hvcC/vpcC/av1C verbatim become extra_data; dvcC/dvvC/dvwC are the
/// Dolby Vision configuration. The C also unwraps sinf; parse_stsd refuses those entries.
/// port of mp4_parser_parse_video_extra_data_atom (vod/mp4/mp4_parser.c:2001)
fn parse_video_extra_atom(mp: &mut MetaParse, moov: &[u8], child: &AtomInfo) -> Result<(), Error> {
    let payload = child.payload(moov);
    match &child.name {
        name if media::DOVI_BOXES.contains(&name) => {
            let v = mp
                .info
                .video
                .get_or_insert_with(|| Box::new(VideoInfo::default()));
            v.dovi = media::DoviConfig::parse(payload);
            Ok(())
        }
        b"avcC" | b"hvcC" | b"vpcC" | b"av1C" => {
            mp.info.extra_data = payload.to_vec();
            Ok(())
        }
        // Only the object type counts, so a bad one is no reason to refuse.
        b"esds" => parse_esds(mp, payload).or(Ok(())),
        _ => Ok(()),
    }
}

/// Ports mp4_parser_parse_audio_extra_data_atom (vod/mp4/mp4_parser.c:2314-2335):
/// a wave box re-dispatches its children; everything else goes straight to
/// parse_audio_atoms.
fn parse_audio_extra_atom(mp: &mut MetaParse, moov: &[u8], child: &AtomInfo) -> Result<(), Error> {
    if child.is(b"wave") && child.payload_len > 8 {
        let off = child.start + child.hdr_size;
        return walk_atoms(&moov[off..off + child.payload_len], off, true, |grand| {
            parse_audio_atoms(mp, moov, grand)
        });
    }
    parse_audio_atoms(mp, moov, child)
}

/// Ports mp4_parser_parse_audio_atoms (vod/mp4/mp4_parser.c:2216-2311): esds
/// descriptor walk, dac3/dec3 channel layouts (dec3 bytes become extra_data for
/// SAMPLE-AES setup), dOps -> OpusHead conversion.
/// port of mp4_parser_parse_audio_atoms (vod/mp4/mp4_parser.c:2216)
fn parse_audio_atoms(mp: &mut MetaParse, moov: &[u8], child: &AtomInfo) -> Result<(), Error> {
    let payload = child.payload(moov);
    let audio = mp
        .info
        .audio
        .get_or_insert_with(|| Box::new(AudioInfo::default()));
    match &child.name {
        b"dOps" => return parse_dops(mp, payload),
        // A full box around the ALACSpecificConfig that Matroska stores bare.
        b"alac" => {
            mp.info.extra_data = payload.get(4..).unwrap_or_default().to_vec();
            return Ok(());
        }
        b"esds" => {} // handled below the switch, like the C
        b"dac3" => {
            if payload.len() > 1 {
                (audio.channels, audio.channel_layout) = crate::codec::channels_from_dac3(payload);
            }
            return Ok(());
        }
        b"dec3" => {
            if payload.len() > 3 {
                (audio.channels, audio.channel_layout) = crate::codec::channels_from_dec3(payload);
                // The dec3 bytes become extra_data (SAMPLE-AES setup info).
                mp.info.extra_data = payload.to_vec();
            }
            return Ok(());
        }
        _ => return Ok(()),
    }
    parse_esds(mp, payload)
}

// Descriptor tags, ported from ffmpeg via mp4_defs.h:94-100.
const DESCR_ES: u8 = 0x03;
const DESCR_DEC_CONFIG: u8 = 0x04;
const DESCR_DEC_SPECIFIC: u8 = 0x05;

struct ReadStream<'a> {
    pos: &'a [u8],
}

impl<'a> ReadStream<'a> {
    fn byte(&mut self) -> Option<u8> {
        if self.pos.is_empty() {
            return None;
        }
        let b = self.pos[0];
        self.pos = &self.pos[1..];
        Some(b)
    }
    fn skip(&mut self, n: usize) -> bool {
        if self.pos.len() < n {
            return false;
        }
        self.pos = &self.pos[n..];
        true
    }
    fn be32(&mut self) -> Option<u32> {
        if self.pos.len() < 4 {
            return None;
        }
        let v = be32(&self.pos[..4]);
        self.pos = &self.pos[4..];
        Some(v)
    }
}

/// Ports mp4_parser_read_descriptor_length (vod/mp4/mp4_parser.c:2042-2056,
/// ff_mp4_read_descr_len): 7-bits-per-byte varint, up to 4 bytes.
fn read_descriptor_length(s: &mut ReadStream) -> Option<i64> {
    let mut length: i64 = 0;
    let mut count = 4;
    while count > 0 {
        let c = s.byte()?;
        length = (length << 7) | (c & 0x7f) as i64;
        if c & 0x80 == 0 {
            break;
        }
        count -= 1;
    }
    Some(length)
}

/// Ports the esds half of mp4_parser_parse_audio_atoms plus
/// mp4_parser_parse_es_descriptor / mp4_parser_read_config_descriptor
/// (vod/mp4/mp4_parser.c:2066-2121, ff_mp4_parse_es_descr /
/// ff_mp4_read_dec_config_descr): ES descriptor -> DecoderConfig descriptor
/// (object_type_id selects the codec split; avg bitrate) -> DecSpecific
/// descriptor (the AudioSpecificConfig blob becomes extra_data).
///
/// The inner AudioSpecificConfig parse is not done here; the blob is captured
/// opaquely so identification never blocks on it.
/// port of mp4_parser_parse_audio_atoms esds half (vod/mp4/mp4_parser.c:2235)
fn parse_esds(mp: &mut MetaParse, payload: &[u8]) -> Result<(), Error> {
    let mut s = ReadStream { pos: payload };
    if !s.skip(4) {
        return Ok(()); // short esds tolerated (version + flags)
    }
    let Some(tag) = s.byte() else { return Ok(()) };
    if read_descriptor_length(&mut s).is_none() {
        return Ok(());
    }
    if tag == DESCR_ES {
        // port of mp4_parser_parse_es_descriptor: skip ES_ID(2), flags(1),
        // then streamDependence / URL / OCR branches.
        if !s.skip(2) {
            return Ok(());
        }
        let Some(flags) = s.byte() else { return Ok(()) };
        if flags & 0x80 != 0 && !s.skip(2) {
            return Ok(());
        }
        if flags & 0x40 != 0 {
            let Some(n) = s.byte() else { return Ok(()) };
            if !s.skip(n as usize) {
                return Ok(());
            }
        }
        if flags & 0x20 != 0 && !s.skip(2) {
            return Ok(());
        }
    } else if !s.skip(2) {
        // ID
        return Ok(());
    }
    let Some(tag) = s.byte() else { return Ok(()) };
    if read_descriptor_length(&mut s).is_none() {
        return Ok(());
    }
    if tag != DESCR_DEC_CONFIG {
        return Ok(());
    }
    let Some(otype) = s.byte() else { return Ok(()) };
    mp.object_type_id = otype;
    if let Some(audio) = &mut mp.info.audio {
        audio.object_type_id = otype;
    }
    // stream_type(1) + buffer_size(3) + max_bitrate(4) skipped, then avg
    // bitrate (mp4_parser.c:2095-2096).
    if !s.skip(1 + 3 + 4) {
        return Ok(());
    }
    let Some(bitrate) = s.be32() else {
        return Ok(());
    };
    mp.info.bitrate = bitrate;
    let Some(tag) = s.byte() else { return Ok(()) };
    let Some(length) = read_descriptor_length(&mut s) else {
        return Ok(());
    };
    if tag != DESCR_DEC_SPECIFIC {
        return Ok(());
    }
    if length > s.pos.len() as i64 {
        return Err(bad_data!("esds tag length {} too big", length));
    }
    mp.info.extra_data = s.pos[..length as usize].to_vec();
    Ok(())
}

/// Ports mp4_parser_parse_dops_atom (vod/mp4/mp4_parser.c:2171-2213): the BE
/// dOps atom becomes a LE OpusHead blob (byte swaps, not a copy), and
/// codec_delay = initial_padding * 1e9 / 48000. Channels stay as the stsd body
/// set them (the C does not re-derive them from dOps either).
fn parse_dops(mp: &mut MetaParse, d: &[u8]) -> Result<(), Error> {
    (mp.info.extra_data, mp.info.codec_delay) =
        crate::codec::opus_head_from_dops(d).map_err(|e| bad_data!("{e}"))?;
    Ok(())
}

#[cfg(test)]
mod audio_box_tests {
    use super::*;

    fn bx(name: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut b = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(name);
        b.extend(payload);
        b
    }

    /// The audio info that `parse_stsd` reads from one sample entry of type
    /// `format` (6 channels in its body) with `child` as its only child box.
    fn parse_audio(format: &[u8; 4], child: &[u8]) -> Result<media::MediaInfo, Error> {
        let mut p = vec![0; 6];
        p.extend([0, 1]);
        p.extend([0; 8]);
        p.extend([0, 6, 0, 16, 0, 0, 0, 0, 0xbb, 0x80, 0, 0]);
        p.extend(child);
        let mut payload = vec![0, 0, 0, 0, 0, 0, 0, 1];
        payload.extend(bx(format, &p));
        let stsd = bx(b"stsd", &payload);
        let mut a = AtomInfo::default();
        walk_atoms(&stsd, 0, true, |v| {
            a = *v;
            Ok(())
        })?;
        let mut mp = MetaParse {
            params: media::ParseParams::default(),
            info: media::MediaInfo {
                media_type: media::MediaType::Audio,
                ..Default::default()
            },
            object_type_id: 0,
        };
        parse_stsd(&mut mp, &stsd, &a)?;
        Ok(mp.info)
    }
}
