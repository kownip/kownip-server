//! Time rescaling. Ports the two macros in vod/media_format.h:11-12 — the
//! rounding rule is a contract, not an implementation detail: every manifest
//! duration, segment boundary and trun duration flows through it, and the
//! reference's own test suite compares these values.

/// Ports rescale_time (vod/media_format.h:11):
///
/// ```text
/// (((uint64_t)time) * new_scale + cur_scale / 2) / cur_scale
/// ```
///
/// i.e. round-half-up on the half-scaling addition, which is NOT the same as
/// rounding to nearest at the end: the bias is added before the division.
/// The frame rate of a video track in thousandths of a frame per second,
/// truncated (the reference's `%u.%03u` of timescale / min_frame_duration).
/// A declared nanosecond frame duration wins over the rounded tick one; see
/// `MediaInfo::frame_duration_ns`. 0 when neither is known.
pub fn frame_rate_milli(timescale: u32, min_frame_duration: u32, frame_duration_ns: u64) -> u64 {
    1_000_000_000_000u64
        .checked_div(frame_duration_ns)
        .or_else(|| (timescale as u64 * 1000).checked_div(min_frame_duration as u64))
        .unwrap_or(0)
}

pub fn rescale_time(time: u64, cur_scale: u32, new_scale: u32) -> u64 {
    if cur_scale == 0 {
        return 0;
    }
    mul_div(time, new_scale, cur_scale / 2, cur_scale)
}

/// `(time * mul + add) / div`, with a product of up to 128 bits.
///
/// A frame table ends below 2^32 ms (see `timeline_exceeded`), so a time out of
/// one always fits the result. `u64::MAX` is the end of an unbounded range, and
/// stays it.
pub(crate) fn mul_div(time: u64, mul: u32, add: u32, div: u32) -> u64 {
    if let Some(n) = time
        .checked_mul(mul as u64)
        .and_then(|n| n.checked_add(add as u64))
    {
        return n / div as u64;
    }
    let wide = (time as u128 * mul as u128 + add as u128) / div as u128;
    u64::try_from(wide).unwrap_or(u64::MAX)
}

/// Ports rescale_time_neg (vod/media_format.h:12). The sign is applied around
/// the call, so a negative input rounds its MAGNITUDE half-up and is then
/// negated — it is not a symmetric round-toward-zero.
pub fn rescale_time_neg(time: i64, cur_scale: u32, new_scale: u32) -> i64 {
    let scaled = rescale_time(time.unsigned_abs(), cur_scale, new_scale);
    let scaled = i64::try_from(scaled).unwrap_or(i64::MAX);
    if time >= 0 {
        scaled
    } else {
        -scaled
    }
}

/// The operation the segmenter and the demuxers perform constantly (the C
/// spells out time*timescale/1000 in several places, e.g. mp4_parser.c:738 and
/// :833). Kept separate from `rescale_time` because the C does not consistently
/// use the rounding macro here, and mixing the two would shift segment
/// boundaries by a tick.
pub fn milliseconds_to_ticks(millis: u64, timescale: u32) -> u64 {
    mul_div(millis, timescale, 0, 1000)
}

/// Ports the reverse: (ticks * 1000) / timescale.
pub fn ticks_to_milliseconds(ticks: u64, timescale: u32) -> u64 {
    if timescale == 0 {
        return 0;
    }
    mul_div(ticks, 1000, 0, timescale)
}

/// `time * mul / div`, rounded up.
pub(super) fn mul_div_ceil(time: u64, mul: u32, div: u32) -> u64 {
    let wide = (time as u128 * mul as u128).div_ceil(div as u128);
    u64::try_from(wide).unwrap_or(u64::MAX)
}

/// The highest rate a playlist or a manifest states, in bits per second. Players
/// read the number as a signed int of 32 bits, and Media3 refuses a whole
/// playlist with a higher one.
pub const MAX_BITRATE: u32 = i32::MAX as u32;

/// The bits per second of `size` bytes over `duration` ticks (not 0), at most
/// `MAX_BITRATE`.
pub fn bitrate(size: u64, duration: u64, timescale: u32) -> u32 {
    let bits = size as u128 * 8 * timescale as u128;
    (bits / duration as u128).min(MAX_BITRATE.into()) as u32
}

/// `time` in the 32 bits a frame has for its duration and its pts delay. 32
/// bits hold 13 h at 90 kHz; a frame that says more is as long as they can say.
pub fn frame_ticks(time: u64) -> u32 {
    u32::try_from(time).unwrap_or(u32::MAX)
}
