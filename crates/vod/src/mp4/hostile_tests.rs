//! Numbers in a file that a correct file does not have.
use super::{build::*, *};
use crate::media;

fn parse(track: Track) -> Result<media::Track, crate::error::Error> {
    let data = file(&[track], &[7; 100]);
    parse_file(&data, ParseOptions::default()).map(|mut t| t.tracks.remove(0))
}
fn refused(track: Track) -> String {
    let error = parse(track).unwrap_err();
    assert!(error.is(&ERR_BAD_DATA), "{error}");
    error.to_string()
}

#[test]
fn a_plain_file_parses() {
    let track = parse(Track::new(true, 1000, 100, 40)).unwrap();
    assert_eq!(track.frames.len(), 100);
    assert_eq!(track.total_frames_duration, 4000);
    assert_eq!(track.frames[99].offset, 16 + 8 + 99);
}

#[test]
fn a_frame_table_past_the_timeline_is_refused() {
    let mut t = Track::new(true, 1, 2, u32::MAX);
    assert!(refused(t.clone()).contains("track duration"));
    // 2^33 frames, which a 32-bit sum counts as 0.
    t = Track::new(true, 1000, 1, 1);
    t.stts = vec![[1 << 31, 0]; 4];
    assert!(refused(t).contains("frame count"));
}

#[test]
fn an_edit_list_far_past_the_timeline_is_refused() {
    for elst in [
        vec![(0, i64::MAX)],
        vec![(0, -1), (0, i64::MIN)],
        vec![(i64::MAX as u64, -1)],
    ] {
        let mut t = Track::new(true, 1000, 100, 40);
        t.elst = elst.clone();
        assert!(refused(t).contains("too big"), "{elst:?}");
    }
    // A media time past the last frame is not.
    let mut t = Track::new(true, 1000, 100, 40);
    t.elst = vec![(0, 5000)];
    assert_eq!(parse(t).unwrap().frames.len(), 100);
}

/// A cut by an edit list looks at each frame before the cut.
#[test]
fn an_edit_list_does_not_walk_billions_of_frames() {
    let mut t = Track::new(true, 1000, u32::MAX, 0);
    t.elst = vec![(0, 1000)];
    let start = std::time::Instant::now();
    assert!(refused(t).contains("over the limit"));
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn a_chunk_offset_past_any_file_is_refused() {
    let mut t = Track::new(true, 1000, 100, 40);
    t.chunks = vec![u64::MAX - 3];
    assert!(refused(t.clone()).contains("chunk offset"));
    // One chunk per sample has its own path.
    t.stsc = vec![[1, 1]];
    t.chunks = vec![u64::MAX - 3; 100];
    assert!(refused(t).contains("chunk offset"));
}

/// Offsets are signed; the lowest one raises the others over 0.
#[test]
fn a_composition_offset_of_the_lowest_number_is_undone() {
    let mut t = Track::new(true, 1000, 2, 40);
    t.ctts = vec![[1, 0], [1, i32::MIN as u32]];
    let track = parse(t).unwrap();
    assert_eq!(track.frames[0].pts_delay, 1 << 31);
    assert_eq!(track.frames[1].pts_delay, 0);
    // Counts whose sum is over 32 bits.
    let mut t = Track::new(true, 1000, 2, 40);
    t.ctts = vec![[u32::MAX, 5], [u32::MAX, 5]];
    assert_eq!(parse(t).unwrap().frames[1].pts_delay, 5);
}

/// 10 MB for each of 100 frames and a timescale of 1 GHz is over 64 bits.
#[test]
fn a_bitrate_does_not_wrap() {
    let mut t = Track::new(true, 1_000_000_000, 100, 4_000_000);
    t.uniform = Some((media::MAX_FRAME_SIZE, 100));
    t.duration = 400_000_000;
    // 1.05e9 bytes in 0.4 s.
    assert_eq!(parse(t).unwrap().media_info.bitrate, media::MAX_BITRATE);
}

#[test]
fn every_admitted_track_has_a_bit_in_the_mask() {
    let many = |n| {
        parse_file(
            &file(&vec![Track::new(true, 1000, 1, 40); n], &[0; 10]),
            ParseOptions::default(),
        )
    };
    let tracks = many(media::MAX_TRACK_COUNT).unwrap().tracks;
    assert_eq!(tracks.len(), media::MAX_TRACK_COUNT);
    let mut mask = media::TrackMask::default();
    media::track_mask_set_all(&mut mask);
    assert!(tracks
        .iter()
        .all(|t| media::track_mask_is_bit_set(&mask, t.index)));
    assert!(many(media::MAX_TRACK_COUNT + 1).is_err());
}
