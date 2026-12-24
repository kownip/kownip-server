//! The codec parameters that Matroska does not store, from a track's first
//! frame.
use super::{complete_hevc_config, derive_dts};
use crate::{codec, error::Error, media};

/// The largest first frame that is read.
pub const MAX_FIRST_FRAME: u32 = 4 << 20;

/// How much of its first frame `derive_from_first_frame` reads for this track
/// at most; 0 when the container says all.
pub fn first_frame_need(info: &media::MediaInfo) -> u32 {
    use media::CodecId as C;
    match info.codec_id {
        // The header; a zlib frame only inflates whole.
        C::DTS | C::VP9 => match info.packing {
            media::Packing::Zlib => MAX_FIRST_FRAME,
            _ => 64,
        },
        C::HEVC if info.extra_data.len() == 23 && info.extra_data[22] == 0 => MAX_FIRST_FRAME,
        _ => 0,
    }
}

/// Complete `track` from its first frame (`stored`, as the file holds it). A
/// frame that does not parse leaves the track as it is; for HEVC that is an
/// error, as such a track may not play.
pub fn derive_from_first_frame(track: &mut media::Track, stored: &[u8]) -> Result<(), Error> {
    use media::CodecId as C;
    let packing = track.media_info.packing.clone();
    let frame = packing.unpack(stored, MAX_FIRST_FRAME as usize)?;
    let info = &mut track.media_info;
    match info.codec_id {
        C::DTS => derive_dts(track, &frame),
        C::HEVC => info.extra_data = complete_hevc_config(&info.extra_data, &frame)?,
        C::VP9 => {
            let transfer = info.video.as_ref().map_or(0, |v| v.colour_transfer);
            let rate = media::frame_rate_milli(
                info.timescale,
                info.min_frame_duration,
                info.frame_duration_ns,
            );
            info.extra_data =
                codec::vpcc_from_key_frame(&frame, transfer, rate).unwrap_or_default();
        }
        _ => {}
    }
    Ok(())
}
