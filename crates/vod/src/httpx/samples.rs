//! Sample span planning and frame slicing for segment writers.
use crate::{
    error::Result,
    media::{self, Frame, Packing},
};

/// Find the smallest contiguous span covering all nonempty, non-overflowing frames.
pub fn sample_span(groups: &[&[Frame]]) -> Option<(u64, u64)> {
    let mut lo = u64::MAX;
    let mut hi = 0;
    for frame in groups.iter().flat_map(|group| group.iter()) {
        if frame.size == 0 {
            continue;
        }
        let Some(end) = frame.offset.checked_add(frame.size as u64) else {
            continue;
        };
        lo = lo.min(frame.offset);
        hi = hi.max(end);
    }
    (hi > lo).then_some((lo, hi))
}

/// The most frames that a track has in one segment.
const MAX_SEGMENT_FRAMES: usize = 1 << 20;
/// The most stored bytes of the frames of one segment. Tables can name the same
/// bytes again and again.
pub(crate) const MAX_SEGMENT_BYTES: u64 = 512 << 20;
/// Bytes between two frames that are read with them: one long read is better
/// than two short ones.
const MAX_SAMPLE_GAP: u64 = 16 << 20;

/// The file ranges to read for the frames of one segment, in order. It is one
/// range, unless the file stores the frames far from each other (the video
/// before all of the audio).
pub fn sample_ranges(groups: &[&[Frame]]) -> Result<Vec<(u64, u64)>> {
    let used: u64 = groups
        .iter()
        .flat_map(|group| group.iter())
        .map(|f| f.size as u64)
        .sum();
    if used > MAX_SEGMENT_BYTES || groups.iter().any(|g| g.len() > MAX_SEGMENT_FRAMES) {
        return Err(super::not_found("the segment is too large"));
    }
    let Some((lo, hi)) = sample_span(groups) else {
        return Ok(Vec::new());
    };
    if hi - lo <= used + MAX_SAMPLE_GAP {
        return Ok(vec![(lo, hi)]);
    }
    let mut frames: Vec<_> = groups
        .iter()
        .flat_map(|group| group.iter())
        .filter(|f| f.size != 0)
        .filter_map(|f| Some((f.offset, f.offset.checked_add(f.size as u64)?)))
        .collect();
    frames.sort_unstable();
    let merge = |gap: u64| {
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        for &(lo, hi) in &frames {
            match ranges.last_mut() {
                Some((_, end)) if lo.saturating_sub(*end) <= gap => *end = hi.max(*end),
                _ => ranges.push((lo, hi)),
            }
        }
        ranges
    };
    let ranges = merge(MAX_SAMPLE_GAP);
    if ranges.iter().map(|(lo, hi)| hi - lo).sum::<u64>() <= MAX_SEGMENT_BYTES {
        return Ok(ranges);
    }
    Ok(merge(0))
}

/// Point `frames` at the bytes of `ranges`, which follow each other in a buffer
/// with the base 0.
pub fn move_frames(ranges: &[(u64, u64)], frames: &mut [Frame]) {
    let mut starts = Vec::with_capacity(ranges.len());
    let mut len = 0;
    for (lo, hi) in ranges {
        starts.push(len);
        len += hi - lo;
    }
    for frame in frames.iter_mut().filter(|f| f.size != 0) {
        let i = ranges.partition_point(|(lo, _)| *lo <= frame.offset) - 1;
        frame.offset = starts[i] + (frame.offset - ranges[i].0);
    }
}

/// Slice a frame from a file span, preserving the Go handler's error messages.
pub fn sample_frame<'a>(src: &'a [u8], base: u64, frame: &Frame) -> Result<&'a [u8]> {
    if frame.offset < base {
        return Err(super::not_found(format!(
            "frame at offset {} below span base {base}",
            frame.offset
        )));
    }
    let lo = frame.offset - base;
    let end = lo
        .checked_add(frame.size as u64)
        .filter(|&end| end <= src.len() as u64)
        .ok_or_else(|| {
            super::not_found(format!(
                "frame at offset {} size {} beyond buffer",
                frame.offset, frame.size
            ))
        })?;
    Ok(&src[lo as usize..end as usize])
}

/// Replace `frames`, which point at stored bytes in `src` (a file span from
/// `base`), with the unpacked frames: their bytes go to the end of `src` and
/// the frames point there. `stored_at` has the place of each frame in the file.
/// `room` is what the segment may still unpack.
pub fn unpack_frames(
    packing: &Packing,
    stored_at: &[u64],
    frames: &mut [Frame],
    src: &mut Vec<u8>,
    base: u64,
    room: &mut usize,
) -> Result<()> {
    if *packing == Packing::None {
        return Ok(());
    }
    for (frame, &at) in frames.iter_mut().zip(stored_at) {
        // `sample_span` skips an empty frame, so `src` may not reach it.
        let stored = if frame.size == 0 {
            &[]
        } else {
            sample_frame(src, base, frame)?
        };
        let data = packing
            .unpack(at, stored, media::MAX_UNPACKED_FRAME.min(*room))
            .map_err(|e| {
                super::not_found(format!("frame at offset {} size {}: {e}", at, frame.size))
            })?
            .into_owned();
        *room -= data.len();
        frame.offset = base + src.len() as u64;
        frame.size = data.len() as u32;
        src.extend_from_slice(&data);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames stored one after the other, and their bytes.
    fn stored(frames: &[&[u8]]) -> (Vec<Frame>, Vec<u8>) {
        let mut src = Vec::new();
        let table = frames
            .iter()
            .map(|stored| {
                src.extend_from_slice(stored);
                Frame {
                    offset: 100 + (src.len() - stored.len()) as u64,
                    size: stored.len() as u32,
                    ..Default::default()
                }
            })
            .collect();
        (table, src)
    }

    fn frame(offset: u64, size: u32) -> Frame {
        Frame {
            offset,
            size,
            ..Default::default()
        }
    }

    #[test]
    fn frames_far_from_each_other_are_read_apart() {
        const GIB: u64 = 1 << 30;
        let near = [frame(10, 5), frame(15 + MAX_SAMPLE_GAP, 5)];
        let ranges = sample_ranges(&[&near]).unwrap();
        assert_eq!(ranges, [(10, 20 + MAX_SAMPLE_GAP)]);

        let video = [frame(10, 5), frame(0, 0), frame(17, 3)];
        let mut audio = [frame(50 * GIB + 2, 2), frame(50 * GIB, 2)];
        let ranges = sample_ranges(&[&video, &audio]).unwrap();
        assert_eq!(ranges, [(10, 20), (50 * GIB, 50 * GIB + 4)]);
        move_frames(&ranges, &mut audio);
        assert_eq!(audio.map(|f| f.offset), [12, 10]);

        // The gaps are small, but there are too many of them.
        let sparse: Vec<_> = (0..1000).map(|i| frame(i * MAX_SAMPLE_GAP, 1)).collect();
        let ranges = sample_ranges(&[&sparse]).unwrap();
        assert_eq!(ranges.len(), 1000);
        assert!(sample_ranges(&[&[]]).unwrap().is_empty());
    }

    #[test]
    fn a_segment_has_a_size_limit() {
        for frames in [
            vec![frame(0, 1 << 20); 513],
            vec![frame(0, 0); (1 << 20) + 1],
        ] {
            let err = sample_ranges(&[&frames]).unwrap_err();
            assert_eq!(super::super::status_code(&err), 404);
            sample_ranges(&[&frames[1..]]).unwrap();
        }
    }
}
