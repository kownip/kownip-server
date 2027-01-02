use super::ebml::*;
use crate::{error::Error, media};
#[derive(Clone, Debug, Default)]
pub struct InitParams {
    pub track: media::Track,
    pub track_uid: u64,
}
fn codec_id(c: media::CodecId) -> Result<&'static str, Error> {
    use media::CodecId as C;
    match c {
        C::VP8 => Ok("V_VP8"),
        C::VP9 => Ok("V_VP9"),
        C::AV1 => Ok("V_AV1"),
        C::Vorbis => Ok("A_VORBIS"),
        C::Opus => Ok("A_OPUS"),
        _ => Err(Error::new(format!(
            "webm: codec {} has no Matroska CodecID",
            c.0
        ))),
    }
}
fn opus_private(info: &media::MediaInfo) -> Vec<u8> {
    if info.extra_data.len() >= 19 && &info.extra_data[..8] == b"OpusHead" {
        return info.extra_data.clone();
    }
    let (channels, rate) = info
        .audio
        .as_ref()
        .map_or((0, 0), |a| (a.channels, a.sample_rate));
    let skip = u16::try_from(media::mul_div(info.codec_delay, 48000, 0, 1_000_000_000))
        .unwrap_or(u16::MAX);
    let mut out = b"OpusHead".to_vec();
    out.extend_from_slice(&[1, channels as u8]);
    out.extend_from_slice(&skip.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0]);
    out
}
pub fn build_init_segment(p: &InitParams) -> Result<Vec<u8>, Error> {
    let t = &p.track;
    let info = &t.media_info;
    let codec = codec_id(info.codec_id)?;
    let typ = match info.media_type {
        media::MediaType::Video => 1,
        media::MediaType::Audio => 2,
        _ => {
            return Err(Error::new(format!(
                "webm: media type {} is not servable over WebM",
                info.media_type.0
            )))
        }
    };
    let private = if info.codec_id == media::CodecId::Opus {
        opus_private(info)
    } else if info.media_type == media::MediaType::Audio {
        info.extra_data.clone()
    } else {
        vec![]
    };
    let mut out = EBML_HEADER.to_vec();
    id(&mut out, SEGMENT);
    out.extend_from_slice(&[1, 255, 255, 255, 255, 255, 255, 255]);
    master(&mut out, INFO, |out| {
        uint_element(out, TIMECODE_SCALE, 1000000);
        id(out, DURATION);
        float(out, info.duration_millis as f64);
        id(out, MUXING_APP);
        bytes(out, b"nginx-vod-module");
        id(out, WRITING_APP);
        bytes(out, b"nginx-vod-module");
    });
    master(&mut out, TRACKS, |out| {
        master(out, TRACK_ENTRY, |out| {
            uint_element(out, TRACK_NUMBER, 1);
            uint_element(out, TRACK_UID, p.track_uid);
            id(out, TRACK_CODEC_ID);
            bytes(out, codec.as_bytes());
            if info.codec_delay != 0 {
                uint_element(out, CODEC_DELAY, info.codec_delay);
            }
            if !private.is_empty() {
                id(out, CODEC_PRIVATE);
                bytes(out, &private);
            }
            uint_element(out, TRACK_TYPE, typ);
            if info.media_type == media::MediaType::Video {
                master(out, TRACK_VIDEO, |out| {
                    let (w, h) = info
                        .video
                        .as_ref()
                        .map_or((0, 0), |v| (v.width as u64, v.height as u64));
                    uint_element(out, PIXEL_WIDTH, w);
                    uint_element(out, PIXEL_HEIGHT, h);
                    let orientation = info.video.as_ref().map(|v| v.orientation);
                    if let Some((yaw, roll)) = orientation.and_then(|o| o.pose()) {
                        master(out, PROJECTION, |out| {
                            uint_element(out, PROJECTION_TYPE, 0);
                            id(out, PROJECTION_YAW);
                            float(out, yaw);
                            id(out, PROJECTION_ROLL);
                            float(out, roll);
                        });
                    }
                });
            } else {
                master(out, TRACK_AUDIO, |out| {
                    let (rate, channels, depth) = info.audio.as_ref().map_or((0, 0, 0), |a| {
                        (a.sample_rate, a.channels, a.bits_per_sample)
                    });
                    id(out, SAMPLING_FREQ);
                    float(out, rate as f64);
                    uint_element(out, CHANNELS, channels as u64);
                    if depth != 0 {
                        uint_element(out, BIT_DEPTH, depth as u64);
                    }
                });
            }
        })
    });
    Ok(out)
}
#[cfg(test)]
mod roundtrip_tests {
    use super::*;
    fn children(buf: &[u8]) -> Vec<(u32, &[u8])> {
        let mut c = crate::ebml::Cursor::over(buf);
        let mut out = vec![];
        while c.pos < c.end {
            let (id, _) = c.read_id().unwrap();
            let size = c.read_size(false).unwrap() as usize;
            let start = c.pos;
            out.push((id, &buf[start..start + size]));
            c.pos += size;
        }
        out
    }
    fn find<'a>(items: &[(u32, &'a [u8])], id: u32) -> Option<&'a [u8]> {
        items.iter().find(|p| p.0 == id).map(|p| p.1)
    }
    fn uint(buf: &[u8]) -> u64 {
        assert!(!buf.is_empty() && buf.len() <= 8);
        buf.iter().fold(0, |v, &b| v << 8 | b as u64)
    }
    fn float(buf: &[u8]) -> f64 {
        f64::from_bits(uint(buf))
    }
    fn segment(body: &[u8]) -> &[u8] {
        let mut c = crate::ebml::Cursor::over(body);
        let header = c.parse_header().unwrap();
        assert_eq!(header.doc_type, b"webm");
        assert_eq!(c.read_id().unwrap().0, SEGMENT);
        let len = c.read_size(false).unwrap() as usize;
        assert_eq!(c.pos + len, body.len());
        &body[c.pos..]
    }
}
