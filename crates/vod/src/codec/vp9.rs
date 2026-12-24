//! The `vpcC` box of a VP9 stream, from its first key frame. Matroska and WebM
//! store no such configuration.
use super::{BitReader, BitWriter};

/// (level, largest luma sample rate, largest luma picture): Annex A of the VP9
/// bitstream specification.
const LEVELS: [(u8, u64, u64); 14] = [
    (10, 829_440, 36_864),
    (11, 2_764_800, 73_728),
    (20, 4_608_000, 122_880),
    (21, 9_216_000, 245_760),
    (30, 20_736_000, 552_960),
    (31, 36_864_000, 983_040),
    (40, 83_558_400, 2_228_224),
    (41, 160_432_128, 2_228_224),
    (50, 311_951_360, 8_912_896),
    (51, 588_251_136, 8_912_896),
    (52, 1_176_502_272, 8_912_896),
    (60, 1_176_502_272, 35_651_584),
    (61, 2_353_004_544, 35_651_584),
    (62, 4_706_009_088, 35_651_584),
];

/// The payload of `vpcC` (a version 1 full box) for a stream that starts with
/// the key frame `frame`. `transfer` is the container's transfer function (0
/// when it has none): VP9 itself has no field for HDR. `milli_fps` picks the
/// level with the picture size.
pub fn vpcc_from_key_frame(frame: &[u8], transfer: u8, milli_fps: u64) -> Option<Vec<u8>> {
    const SYNC_CODE: u32 = 0x49_83_42;
    const RGB: u32 = 7;
    let mut r = BitReader::new(frame);
    if r.get(2) != 2 {
        return None;
    }
    let profile = r.get_one() | r.get_one() << 1;
    if profile == 3 {
        r.skip(1);
    }
    let (existing, inter) = (r.get_one(), r.get_one());
    r.skip(2); // show_frame, error_resilient_mode
    if existing == 1 || inter == 1 || r.get(24) != SYNC_CODE {
        return None;
    }
    let depth = match profile {
        2 | 3 => 10 + 2 * r.get_one(),
        _ => 8,
    };
    let space = r.get(3);
    let mut full_range = 1;
    let (mut sub_x, mut sub_y) = (1, 1);
    if space != RGB {
        full_range = r.get_one();
        if profile & 1 == 1 {
            (sub_x, sub_y) = (r.get_one(), r.get_one());
            r.skip(1);
        }
    } else {
        (sub_x, sub_y) = (0, 0);
        r.skip(1);
    }
    let (width, height) = (u64::from(r.get(16)) + 1, u64::from(r.get(16)) + 1);
    if r.eof {
        return None;
    }
    let chroma = match (sub_x, sub_y) {
        (1, 1) => 1, // 4:2:0, the default of the codec string too
        (1, 0) => 2,
        _ => 3,
    };
    // Colour primaries, transfer and matrix (ISO 23091-2).
    let (primaries, mut curve, matrix) = match space {
        1 => (5, 6, 5),
        2 => (1, 1, 1),
        3 => (6, 6, 6),
        4 => (7, 7, 7),
        5 => (9, if depth == 12 { 15 } else { 14 }, 9),
        RGB => (1, 13, 0),
        _ => (2, 2, 2),
    };
    if transfer != 0 {
        curve = u32::from(transfer);
    }
    let picture = width * height;
    let rate = picture.saturating_mul(milli_fps) / 1000;
    let level = LEVELS
        .iter()
        .find(|l| rate <= l.1 && picture <= l.2)
        .map_or(62, |l| l.0);
    let mut w = BitWriter::default();
    w.put(1 << 24, 32); // version 1, no flags
    w.put(profile, 8);
    w.put(u32::from(level), 8);
    w.put(depth, 4);
    w.put(chroma, 3);
    w.put(full_range, 1);
    w.put(primaries, 8);
    w.put(curve, 8);
    w.put(matrix, 8);
    w.put(0, 16);
    Some(w.bytes)
}

/// The RFC 6381 name of a `vpcC` payload: `vp09.PP.LL.DD`, with the chroma,
/// colour and range fields when one of them is not the default.
pub fn vp9_codec_name(vpcc: &[u8]) -> Option<String> {
    let &[1, _, _, _, profile, level, packed, primaries, curve, matrix, ..] = vpcc else {
        return None;
    };
    let (depth, chroma, range) = (packed >> 4, packed >> 1 & 7, packed & 1);
    let mut name = format!("vp09.{profile:02}.{level:02}.{depth:02}");
    let known = |v: u8| if v == 2 { 1 } else { v };
    let rest = [chroma, known(primaries), known(curve), known(matrix), range];
    if rest != [1, 1, 1, 1, 0] {
        for v in rest {
            name.push_str(&format!(".{v:02}"));
        }
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first key frame of `vp9_opus.mkv` (libvpx, 640x360, 30 fps), and the
    /// box ffmpeg's MP4 muxer writes for it.
    #[test]
    fn a_key_frame_gives_the_box_that_ffmpeg_writes() {
        let frame = [
            0x82, 0x49, 0x83, 0x42, 0x00, 0x27, 0xf0, 0x16, 0x76, 0x0c, 0x38, 0x24,
        ];
        let vpcc = vpcc_from_key_frame(&frame, 0, 30_000).unwrap();
        assert_eq!(vpcc, [1, 0, 0, 0, 0, 0x15, 0x82, 2, 2, 2, 0, 0]);
        assert_eq!(vp9_codec_name(&vpcc).unwrap(), "vp09.00.21.08");

        // An HDR container: VP9 has no field for it.
        let pq = vpcc_from_key_frame(&frame, 16, 30_000).unwrap();
        assert_eq!(vp9_codec_name(&pq).unwrap(), "vp09.00.21.08.01.01.16.01.00");
    }

    #[test]
    fn an_inter_or_cut_frame_gives_nothing() {
        for frame in [
            &[][..],
            &[0x82],
            &[0x86, 0x49, 0x83, 0x42],
            &[0x82, 0, 0, 0],
        ] {
            assert_eq!(vpcc_from_key_frame(frame, 0, 30_000), None);
        }
        assert_eq!(vp9_codec_name(&[]), None);
    }
}
