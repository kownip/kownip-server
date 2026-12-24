//! Limit predicates: engine-facing validation for the reference's resource
//! limits (vod/media_format.h:22-37, ngx_http_vod_conf.c:208-210).
//!
//! Every predicate mirrors the C's EXACT comparison so the boundary matches:
//! the reference rejects a sample of exactly 10MB (not 10MB-1), and a duration
//! of exactly MAX_DURATION_SEC (not one tick under). The track count is vod's
//! own ([`track_count_exceeded`]). Each documents the C site, the VOD status it returns, and the
//! HTTP status that status maps to (ngx_http_vod_utils.c:3-14:
//! VOD_BAD_DATA -> 404, VOD_BAD_REQUEST -> 400).
//!
//! There is deliberately NO new error surface here (per the hardening brief):
//! the demuxers keep returning their mp4/mkv/ebml sentinels, and the HTTP
//! layer keeps mapping them. These predicates exist so the engine and future
//! demuxer work can check a boundary without re-deriving it, and so the
//! boundary itself is pinned by one test table.

use super::{Frame, MAX_DURATION_SEC, MAX_FRAME_SIZE};

/// Ports the vod_max_frame_count default (1024*1024, ngx_http_vod_conf.c:209).
/// The engine uses [`max_frame_count`]. vod parses a file once for every
/// request, so the reference's segment caps (vod_segment_max_frame_count,
/// vod_max_frames_size) have no counterpart; a segment is bounded by
/// `httpx::samples` instead.
pub const DEFAULT_MAX_FRAME_COUNT: u32 = 1024 * 1024;
/// The memory of the frame tables of one file. 24 hours of 60 fps video and
/// three 48 kHz AAC tracks have 17.3 million frames, which take 415 MB.
pub const MAX_FRAME_TABLE_BYTES: usize = 512 << 20;
/// The frames that fit in [`MAX_FRAME_TABLE_BYTES`].
pub const MAX_FRAME_COUNT: u32 = (MAX_FRAME_TABLE_BYTES / std::mem::size_of::<Frame>()) as u32;
/// The frames that all tracks of a file can have together. 48 kHz AAC has the
/// reference's limit for one track after 6 h 12 min. A frame takes a byte of
/// the file or more, and the tables of a small file can describe billions.
pub fn max_frame_count(file_size: u64) -> u32 {
    file_size.clamp(DEFAULT_MAX_FRAME_COUNT as u64, MAX_FRAME_COUNT as u64) as u32
}
/// Whether a file with `count` tracks may not have another one. The reference
/// refuses the 66th (`nelts > MAX_TRACK_COUNT`, HTTP 400: vod/mp4/mp4_parser.c:2949,
/// vod/mkv/mkv_format.c:884), so its 65th has no bit in the track mask and no request
/// selects it; vod admits as many as [`super::TrackMask`] has bits.
pub fn track_count_exceeded(count: usize) -> bool {
    count >= super::MAX_TRACK_COUNT
}

/// Ports the per-sample cap `cur_size > MAX_FRAME_SIZE`
/// (vod/mp4/mp4_parser.c:1849) and the uniform-size validator
/// `*uniform_size > MAX_FRAME_SIZE` (vod/mp4/mp4_parser_base.c:319). Both
/// return VOD_BAD_DATA, i.e. HTTP 404.
///
/// Only 32-bit stsz sizes can exceed it: the C notes 16/8-bit sizes need no
/// check (mp4_parser.c:1869,1884), since 65535 / 255 < 10MB.
///
/// The C checks ONLY the MP4 stsz path; MKV blocks carry no equivalent check
/// (there is no MAX_FRAME_SIZE reference in vod/mkv/mkv_format.c), and EBML
/// binary elements are capped separately at 256MB (ebml.MaxBinarySize,
/// vod/mkv/ebml.c:31-38).
pub fn frame_size_exceeded(size: u32) -> bool {
    size > MAX_FRAME_SIZE
}

/// Ports the duration cap `duration > (uint64_t)MAX_DURATION_SEC * timescale`,
/// enforced in three places, all returning VOD_BAD_DATA (HTTP 404):
///
/// ```text
/// mp4 mdhd  (vod/mp4/mp4_parser.c:517)
/// mp4 stts total, mp42-brand files (vod/mp4/mp4_parser.c:608)
/// mkv info  (vod/mkv/mkv_format.c:752)
/// ```
///
/// Exactly MAX_DURATION_SEC seconds is accepted; one tick over is rejected.
pub fn duration_exceeded(duration: u64, timescale: u32) -> bool {
    duration > MAX_DURATION_SEC as u64 * timescale as u64
}

/// Whether a time of a track is past 2^32 ms (49 days). Playlists and segment
/// ranges count in 32 bits of ms, so no such time can be served; and sums and
/// products of the times under it fit 64 bits. The reference has no such check
/// and wraps.
pub fn timeline_exceeded(time: u64, timescale: u32) -> bool {
    time as u128 * 1000 > u32::MAX as u128 * timescale as u128
}
