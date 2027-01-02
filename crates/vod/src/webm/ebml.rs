pub(super) const EBML_HEADER: &[u8] = &[
    0x1a, 0x45, 0xdf, 0xa3, 0x9f, 0x42, 0x86, 0x81, 0x01, 0x42, 0xf7, 0x81, 0x01, 0x42, 0xf2, 0x81,
    0x04, 0x42, 0xf3, 0x81, 0x08, 0x42, 0x82, 0x84, 0x77, 0x65, 0x62, 0x6d, 0x42, 0x87, 0x81, 0x04,
    0x42, 0x85, 0x81, 0x02,
];
pub(super) const SEGMENT: u32 = 0x18538067;
pub(super) const INFO: u32 = 0x1549a966;
pub(super) const TIMECODE_SCALE: u32 = 0x2ad7b1;
pub(super) const DURATION: u32 = 0x4489;
pub(super) const MUXING_APP: u32 = 0x4d80;
pub(super) const WRITING_APP: u32 = 0x5741;
pub(super) const TRACKS: u32 = 0x1654ae6b;
pub(super) const TRACK_ENTRY: u32 = 0xae;
pub(super) const TRACK_NUMBER: u32 = 0xd7;
pub(super) const TRACK_UID: u32 = 0x73c5;
pub(super) const TRACK_TYPE: u32 = 0x83;
pub(super) const TRACK_VIDEO: u32 = 0xe0;
pub(super) const PIXEL_WIDTH: u32 = 0xb0;
pub(super) const PIXEL_HEIGHT: u32 = 0xba;
pub(super) const PROJECTION: u32 = 0x7670;
pub(super) const PROJECTION_TYPE: u32 = 0x7671;
pub(super) const PROJECTION_YAW: u32 = 0x7673;
pub(super) const PROJECTION_ROLL: u32 = 0x7675;
pub(super) const TRACK_AUDIO: u32 = 0xe1;
pub(super) const SAMPLING_FREQ: u32 = 0xb5;
pub(super) const CHANNELS: u32 = 0x9f;
pub(super) const BIT_DEPTH: u32 = 0x6264;
pub(super) const TRACK_CODEC_ID: u32 = 0x86;
pub(super) const CODEC_PRIVATE: u32 = 0x63a2;
pub(super) const CODEC_DELAY: u32 = 0x56aa;
pub(super) const CLUSTER: u32 = 0x1f43b675;
pub(super) const CLUSTER_TC: u32 = 0xe7;
pub(super) const SIMPLE_BLOCK: u32 = 0xa3;
pub(super) fn num_size(num: u64) -> usize {
    let mut n = num.wrapping_add(1);
    let mut size = 0;
    loop {
        n >>= 7;
        size += 1;
        if n == 0 {
            return size;
        }
    }
}
pub(super) fn uint_size(v: u64) -> usize {
    ((64 - v.leading_zeros() as usize).div_ceil(8)).max(1)
}
pub(super) fn id(out: &mut Vec<u8>, id: u32) {
    let b = id.to_be_bytes();
    let first = if id <= 0xff {
        3
    } else if id <= 0xffff {
        2
    } else if id <= 0xffffff {
        1
    } else {
        0
    };
    out.extend_from_slice(&b[first..]);
}
pub(super) fn num(out: &mut Vec<u8>, value: u64, size: usize) {
    let size = if size == 0 { num_size(value) } else { size };
    let value = value | 1u64.wrapping_shl((size * 7) as u32);
    for i in (0..size).rev() {
        out.push(value.checked_shr((i * 8) as u32).unwrap_or(0) as u8);
    }
}
pub(super) fn uint(out: &mut Vec<u8>, value: u64) {
    let size = uint_size(value);
    out.push(0x80 | size as u8);
    for i in (0..size).rev() {
        out.push((value >> (i * 8)) as u8);
    }
}
pub(super) fn float(out: &mut Vec<u8>, value: f64) {
    out.push(0x88);
    out.extend_from_slice(&value.to_bits().to_be_bytes());
}
pub(super) fn bytes(out: &mut Vec<u8>, value: &[u8]) {
    num(out, value.len() as u64, 0);
    out.extend_from_slice(value);
}
pub(super) fn uint_element(out: &mut Vec<u8>, element: u32, value: u64) {
    id(out, element);
    uint(out, value);
}
pub(super) fn master(out: &mut Vec<u8>, element: u32, build: impl FnOnce(&mut Vec<u8>)) {
    id(out, element);
    let at = out.len();
    out.extend_from_slice(&[0; 8]);
    let start = out.len();
    build(out);
    let n = (out.len() - start) as u64;
    let b = n.to_be_bytes();
    out[at] = 1;
    out[at + 1..at + 8].copy_from_slice(&b[1..]);
}
pub fn track_uid_from_uri(uri: &str) -> u64 {
    track_uid_from_uri_bytes(uri.as_bytes())
}
/// The same derivation over raw request-URI bytes. A non-UTF-8 item ID is part
/// of the URI Go hashes, so the byte form must be used to keep the TrackUID
/// identical.
pub fn track_uid_from_uri_bytes(uri: &[u8]) -> u64 {
    let digest = md5::compute(uri);
    u64::from_le_bytes(digest.0[..8].try_into().unwrap())
}
