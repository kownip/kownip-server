use crate::{codec, media};

/// Fill missing DTS track parameters from the first core frame.
pub fn derive_dts(track: &mut media::Track, frame: &[u8]) {
    if track.media_info.codec_id != media::CodecId::DTS {
        return;
    }
    let Some(audio) = track.media_info.audio.as_mut() else {
        return;
    };
    let Ok(header) = codec::parse_dts_core_header(frame) else {
        return;
    };
    if audio.sample_rate == 0 {
        audio.sample_rate = header.sample_rate;
    }
    if audio.channels == 0 {
        audio.channels = header.channels;
    }
    if track.media_info.bitrate == 0 {
        track.media_info.bitrate = header.bit_rate;
    }
}

pub(super) fn derive_dts_in_window(track: &mut media::Track, window: &[u8], window_base: u64) {
    if track.media_info.codec_id != media::CodecId::DTS || track.frames.is_empty() {
        return;
    }
    let frame = &track.frames[0];
    if frame.offset < window_base {
        return;
    }
    let start = frame.offset - window_base;
    if start >= window.len() as u64 {
        return;
    }
    let end = (start + frame.size as u64).min(window.len() as u64);
    let stored = &window[start as usize..end as usize];
    let packing = &track.media_info.packing;
    if let Ok(frame) = packing.unpack(frame.offset, stored, media::MAX_UNPACKED_FRAME) {
        derive_dts(track, &frame);
    }
}

/// A DTS core frame: 48 kHz, 2 channels, 768 kbit/s.
#[cfg(test)]
pub(crate) fn dts_test_frame() -> Vec<u8> {
    let mut out = vec![0; 1024];
    out[..4].copy_from_slice(&[0x7f, 0xfe, 0x80, 0x01]);
    let mut pos = 32;
    for (v, n) in [
        (0u32, 1),
        (31, 5),
        (0, 1),
        (15, 7),
        (1023, 14),
        (2, 6),
        (13, 4),
        (15, 5),
    ] {
        for i in (0..n).rev() {
            if v & (1 << i) != 0 {
                out[pos / 8] |= 1 << (7 - pos % 8);
            }
            pos += 1;
        }
    }
    out
}
