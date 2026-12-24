//! Synthesized sample descriptions, from internal/mp4/stsd_synth.go.
use super::init_segment::{put_header, BoxWriter};
use crate::{error::Error, media};
fn esds_dec_specific_size(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        2 + n
    }
}
fn esds_box_size(n: usize) -> u64 {
    8 + 27 + esds_dec_specific_size(n) as u64
}
fn flac_dfla_parts(extra: &[u8]) -> ([u8; 4], &[u8]) {
    if extra.len() >= 4 && &extra[..4] == b"fLaC" {
        ([0; 4], &extra[4..])
    } else if extra.len() >= 4 {
        (extra[..4].try_into().unwrap(), &extra[4..])
    } else {
        ([0; 4], &[])
    }
}
/// The `samplesize` of an AudioSampleEntry when the source has none (ISO 14496-12).
const TEMPLATE_SAMPLE_SIZE: u16 = 16;
fn audio_entry_size(info: &media::MediaInfo) -> u64 {
    let mut size = 36;
    if info.format.to_le_bytes() == *b"mp4a" {
        size += esds_box_size(info.extra_data.len());
    } else if info.codec_id == media::CodecId::FLAC {
        size += 12 + flac_dfla_parts(&info.extra_data).1.len() as u64;
    } else {
        size += 8 + info.extra_data.len() as u64;
    }
    size
}
/// The Dolby Vision configuration a `dvh1` entry must have. A stream with a
/// compatible base layer is sent as that layer (`hvc1`), without one.
fn dovi_box(info: &media::MediaInfo) -> Option<media::DoviConfig> {
    let dovi = info.video.as_ref()?.dovi?;
    (info.format.to_le_bytes() == *b"dvh1").then_some(dovi)
}
// port of mp4_init_segment_get_stsd_atom_size (vod/mp4/mp4_init_segment.c:654)
pub(super) fn synth_stsd_size(info: &media::MediaInfo) -> Result<u64, Error> {
    // `write_esds` writes a descriptor length of one byte, which has 7 bits.
    if info.format.to_le_bytes() == *b"mp4a" && info.extra_data.len() > 127 - 23 {
        return Err(Error::new(format!(
            "mp4: audio codec private of {} bytes is too long for an esds",
            info.extra_data.len()
        )));
    }
    let size = match info.media_type {
        media::MediaType::Video => {
            16 + 8
                + 8
                + 70
                + 8
                + info.extra_data.len() as u64
                + dovi_box(info).map_or(0, |_| 8 + media::DOVI_RECORD_SIZE as u64)
        }
        media::MediaType::Audio => 16 + audio_entry_size(info),
        _ => {
            return Err(Error::new(format!(
                "mp4: cannot synthesise stsd for media type {}",
                info.media_type.0
            )))
        }
    };
    Ok(size)
}
// port of mp4_init_segment_write_stsd_atom (vod/mp4/mp4_init_segment.c:674)
pub(super) fn synth_stsd(info: &media::MediaInfo) -> Result<Vec<u8>, Error> {
    let size = synth_stsd_size(info)?;
    let mut w = BoxWriter {
        buf: Vec::with_capacity(size as usize),
    };
    w.u32(0);
    w.bytes(b"stsd");
    w.u32(0);
    w.u32(1);
    if info.media_type == media::MediaType::Video {
        write_video_entry(&mut w, info);
    } else {
        write_audio_entry(&mut w, info);
    }
    let len = w.buf.len();
    put_header(&mut w.buf, 0, len as u32, b"stsd");
    if len as u64 != size {
        return Err(Error::new(format!(
            "mp4: synthesised stsd length {} differs from allocated {}",
            len, size
        )));
    }
    Ok(w.buf)
}
// port of mp4_init_segment_write_stsd_video_entry (vod/mp4/mp4_init_segment.c:501)
fn write_video_entry(w: &mut BoxWriter, info: &media::MediaInfo) {
    let (width, height) = info.video.as_ref().map_or((0, 0), |v| (v.width, v.height));
    let at = w.buf.len();
    let format = info.format.to_le_bytes();
    w.u32(0);
    w.bytes(&format);
    w.u32(0);
    w.u16(0);
    w.u16(1);
    w.u16(0);
    w.u16(0);
    w.u32(0);
    w.u32(0);
    w.u32(0);
    w.u16(width);
    w.u16(height);
    w.u32(0x00480000);
    w.u32(0x00480000);
    w.u32(0);
    w.u16(1);
    w.zero(32);
    w.u16(0x18);
    w.u16(0xffff);
    let name = if info.codec_id == media::CodecId::AVC {
        Some(b"avcC")
    } else if info.codec_id == media::CodecId::HEVC {
        Some(b"hvcC")
    } else {
        None
    };
    if let Some(name) = name {
        w.u32((8 + info.extra_data.len()) as u32);
        w.bytes(name);
        w.bytes(&info.extra_data);
    }
    if let Some(dovi) = dovi_box(info) {
        w.u32(8 + media::DOVI_RECORD_SIZE as u32);
        w.bytes(dovi.box_type());
        w.bytes(&dovi.record());
    }
    let len = w.buf.len() - at;
    put_header(&mut w.buf, at, len as u32, &format);
}
// port of mp4_init_segment_write_stsd_audio_entry (vod/mp4/mp4_init_segment.c:600)
//
// Deliberate difference: nginx-vod-module writes the parsed bit depth as is, so
// a source without one (a Matroska AAC track has no BitDepth) gets samplesize 0.
// Chrome's MSE accepts only 8, 16, 24 and 32 and refuses the init
// (CHUNK_DEMUXER_ERROR_APPEND_FAILED). An absent bit depth is written as 16, the
// template value of ISO 14496-12 (12.2.3). The parsed value stays 0 ("absent"),
// so a DTS track still derives its own from the first frame first.
fn write_audio_entry(w: &mut BoxWriter, info: &media::MediaInfo) {
    let (channels, bits, rate) = info.audio.as_ref().map_or((0, 0, 0), |a| {
        (a.channels, a.bits_per_sample, a.sample_rate)
    });
    let bits = if bits == 0 {
        TEMPLATE_SAMPLE_SIZE
    } else {
        bits
    };
    let at = w.buf.len();
    let format = info.format.to_le_bytes();
    w.u32(0);
    w.bytes(&format);
    w.u32(0);
    w.u16(0);
    w.u16(1);
    w.u32(0);
    w.u32(0);
    w.u16(channels);
    w.u16(bits);
    w.u16(0);
    w.u16(0);
    w.u16(rate as u16);
    w.u16(0);
    if &format == b"mp4a" {
        write_esds(w, info);
    } else if info.codec_id == media::CodecId::FLAC {
        let (vf, blocks) = flac_dfla_parts(&info.extra_data);
        w.u32((12 + blocks.len()) as u32);
        w.bytes(b"dfLa");
        w.bytes(&vf);
        w.bytes(blocks);
    } else {
        let name = if info.codec_id == media::CodecId::AC3 {
            Some(b"dac3")
        } else if info.codec_id == media::CodecId::EAC3 {
            Some(b"dec3")
        } else if info.codec_id == media::CodecId::Opus {
            Some(b"dOps")
        } else {
            None
        };
        if let Some(name) = name {
            w.u32((8 + info.extra_data.len()) as u32);
            w.bytes(name);
            w.bytes(&info.extra_data);
        }
    }
    let len = w.buf.len() - at;
    put_header(&mut w.buf, at, len as u32, &format);
}
// port of mp4_init_segment_write_esds_atom (vod/mp4/mp4_init_segment.c:546)
fn write_esds(w: &mut BoxWriter, info: &media::MediaInfo) {
    let n = info.extra_data.len();
    let object = info.audio.as_ref().map_or(0, |a| a.object_type_id);
    let (es_len, config_len) = if n == 0 { (21, 13) } else { (23 + n, 15 + n) };
    w.u32(esds_box_size(n) as u32);
    w.bytes(b"esds");
    w.u32(0);
    w.bytes(&[3, es_len as u8]);
    w.u16(1);
    w.bytes(&[0, 4, config_len as u8, object, 0x15, 0, 0, 0]);
    w.u32(info.bitrate);
    w.u32(info.bitrate);
    if n > 0 {
        w.bytes(&[5, n as u8]);
        w.bytes(&info.extra_data);
    }
    w.bytes(&[6, 1, 2]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aac(bits: u16) -> media::MediaInfo {
        media::MediaInfo {
            media_type: media::MediaType::Audio,
            codec_id: media::CodecId::AAC,
            format: u32::from_le_bytes(*b"mp4a"),
            extra_data: vec![0x11, 0x90],
            audio: Some(Box::new(media::AudioInfo {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: bits,
                object_type_id: 0x40,
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    /// The `samplesize` field of the one AudioSampleEntry in a synthesised stsd.
    fn sample_size(stsd: &[u8]) -> u16 {
        // stsd header (16) + entry header (8) + reserved/index (8) + reserved (8)
        // + channelcount (2), then samplesize.
        let at = 16 + 8 + 8 + 8 + 2;
        u16::from_be_bytes([stsd[at], stsd[at + 1]])
    }

    #[test]
    fn an_absent_bit_depth_is_written_as_sixteen() {
        let stsd = synth_stsd(&aac(0)).unwrap();
        assert_eq!(&stsd[20..24], b"mp4a");
        assert_eq!(u16::from_be_bytes([stsd[40], stsd[41]]), 2, "channelcount");
        assert_eq!(sample_size(&stsd), 16);
    }

    /// Safari decodes Dolby Vision without a compatible base layer only from a
    /// `dvh1` entry with the configuration box; every other entry is as before.
    #[test]
    fn only_a_dvh1_entry_has_the_dolby_vision_box() {
        let dovi = media::DoviConfig {
            version_major: 1,
            profile: 5,
            level: 6,
            rpu: true,
            bl: true,
            ..Default::default()
        };
        let stsd = |format: &[u8; 4]| {
            synth_stsd(&media::MediaInfo {
                media_type: media::MediaType::Video,
                codec_id: media::CodecId::HEVC,
                format: u32::from_le_bytes(*format),
                extra_data: vec![9; 23],
                video: Some(Box::new(media::VideoInfo {
                    dovi: Some(dovi),
                    ..Default::default()
                })),
                ..Default::default()
            })
            .unwrap()
        };
        let plain = stsd(b"hvc1");
        let dolby = stsd(b"dvh1");
        assert_eq!(&dolby[20..24], b"dvh1");
        assert_eq!(dolby.len(), plain.len() + 32);
        let tail = &dolby[plain.len()..];
        assert_eq!(&tail[..8], b"\0\0\0\x20dvcC");
        assert_eq!(media::DoviConfig::parse(&tail[8..]), Some(dovi));
    }

    #[test]
    fn a_declared_bit_depth_is_kept() {
        for bits in [8, 16, 24, 32] {
            assert_eq!(sample_size(&synth_stsd(&aac(bits)).unwrap()), bits);
        }
    }
}
