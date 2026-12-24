//! Fragment writer, port of internal/mp4/fragment.go.
use super::{
    init_segment::BoxWriter,
    writer::{FragmentParams, FragmentTrack, SampleReader},
};
use crate::{error::Error, media};
const STYP_V1: &[u8] = b"\0\0\0\x1cstypiso6\0\0\0\x01isomiso6dash";
const STYP_V2: &[u8] = b"\0\0\0\x18stypmsdh\0\0\0\0msdhmsix";
fn trun_entry_size(video: bool) -> u64 {
    if video {
        16
    } else {
        8
    }
}
// port of dash_packager_write_sidx_atom (vod/dash/dash_packager.c:1681,1702)
fn write_sidx(w: &mut BoxWriter, ept: u64, duration: u64, size: u32) {
    let wide = ept > u32::MAX as u64;
    w.u32(if wide { 52 } else { 44 });
    w.bytes(b"sidx");
    w.u32(if wide { 0x01000000 } else { 0 });
    w.u32(1);
    w.u32(media::DASH_TIMESCALE);
    if wide {
        w.u64(ept);
        w.u64(0);
    } else {
        w.u32(ept as u32);
        w.u32(0);
    }
    w.u32(1);
    w.u32(size);
    w.u32(duration as u32);
    w.u32(0x90000000);
}
fn write_mfhd(w: &mut BoxWriter, index: u32) {
    w.u32(16);
    w.bytes(b"mfhd");
    w.u32(0);
    w.u32(index);
}
fn write_tfhd(w: &mut BoxWriter, id: u32, sdi: u32) {
    w.u32(if sdi > 0 { 20 } else { 16 });
    w.bytes(b"tfhd");
    w.u32(if sdi > 0 { 0x020002 } else { 0x020000 });
    w.u32(id);
    if sdi > 0 {
        w.u32(sdi);
    }
}
fn write_tfdt(w: &mut BoxWriter, ept: u64, force64: bool) {
    let wide = force64 || ept > u32::MAX as u64;
    w.u32(if wide { 20 } else { 16 });
    w.bytes(b"tfdt");
    w.u32(if wide { 0x01000000 } else { 0 });
    if wide {
        w.u64(ept);
    } else {
        w.u32(ept as u32);
    }
}
fn write_trun_header(w: &mut BoxWriter, offset: u64, count: usize, video: bool, version: u32) {
    w.u32((20 + count as u64 * trun_entry_size(video)) as u32);
    w.bytes(b"trun");
    w.u32(if video {
        (if version > 0 { 1 << 24 } else { 0 }) | 0xf01
    } else {
        0x301
    });
    w.u32(count as u32);
    w.u32(offset as u32);
}
/// The trun composition offset, a signed number in two's complement. It is
/// negative for a frame with a smaller delay than the first one (a B-frame),
/// and only a version 1 trun is read as signed (ISO/IEC 14496-12, 8.8.8.3):
/// in version 0, a player reads -1 as 2^32 - 1, which is 13 hours at 90 kHz.
fn composition_offset(f: &media::Frame, initial: u32) -> u32 {
    f.pts_delay.wrapping_sub(initial)
}
/// The boxes have 32 bits for their sizes.
fn fragment_size(moof: u64, mdat: u64) -> Result<u32, Error> {
    u32::try_from(moof + mdat).map_err(|_| {
        Error::new(format!(
            "mp4: a fragment of {} bytes is too big",
            moof + mdat
        ))
    })
}
#[derive(Clone, Copy)]
pub(super) struct Run {
    pub(super) track: usize,
    pub(super) start: usize,
    pub(super) count: usize,
    pub(super) offset: u64,
}
pub(super) fn interleave(tracks: &[FragmentTrack]) -> (Vec<Run>, Vec<(usize, usize)>, u64) {
    let n = tracks.len();
    let mut pos = vec![0usize; n];
    let mut next = vec![0u64; n];
    let mut last_end = vec![0u64; n];
    let mut last_size = vec![u64::MAX; n];
    let mut open_run = vec![0usize; n];
    let mut runs: Vec<Run> = Vec::new();
    let mut order = Vec::new();
    let mut offset = 0u64;
    let mut selected = None;
    loop {
        let mut best = None;
        let mut bar = 0u64;
        for i in 0..n {
            if pos[i] >= tracks[i].frames.len() {
                continue;
            }
            if best.is_none() || next[i] < bar {
                best = Some(i);
                bar = next[i];
                if selected != Some(i) {
                    bar += tracks[i].info.timescale as u64 / 4;
                }
            }
        }
        let Some(i) = best else { break };
        selected = Some(i);
        let f = &tracks[i].frames[pos[i]];
        if last_size[i] == u64::MAX || offset != last_end[i] {
            runs.push(Run {
                track: i,
                start: pos[i],
                count: 0,
                offset,
            });
            open_run[i] = runs.len() - 1;
        }
        runs[open_run[i]].count += 1;
        order.push((i, pos[i]));
        last_size[i] = f.size as u64;
        last_end[i] = offset + f.size as u64;
        offset = last_end[i];
        next[i] += f.duration as u64;
        pos[i] += 1;
    }
    (runs, order, offset)
}
/// About the bytes of a fragment with `samples` bytes in `frames` frames: a
/// `trun` entry has at most 16 bytes, and 4 KB hold the other boxes.
pub fn fragment_size_bound(samples: u64, frames: u64) -> u64 {
    samples + frames * 16 + 4096
}

pub fn build_fragment_header(p: &FragmentParams) -> Result<(Vec<u8>, u64), Error> {
    if p.tracks.is_empty() {
        return Err(Error::new("mp4: fragment needs at least one track"));
    }
    if p.tracks.len() == 1 {
        single_track_header(p)
    } else {
        multi_track_header(p)
    }
}
fn single_track_header(p: &FragmentParams) -> Result<(Vec<u8>, u64), Error> {
    let t = &p.tracks[0];
    let video = t.info.media_type == media::MediaType::Video;
    let mut bytes = 0u64;
    let mut duration = 0u64;
    for f in &t.frames {
        bytes += f.size as u64;
        duration += f.duration as u64;
    }
    let tfdt64 = t.earliest_presentation_time > u32::MAX as u64;
    let tfhd = if p.sample_description_index > 0 {
        20
    } else {
        16
    };
    let tfdt = if tfdt64 { 20 } else { 16 };
    let moof_size = 8 + 16 + 8 + tfhd + tfdt + 20 + t.frames.len() as u64 * trun_entry_size(video);
    let mdat_size = 8 + bytes;
    let size = fragment_size(moof_size, mdat_size)?;
    let mut w = BoxWriter::default();
    w.bytes(if p.version >= 2 { STYP_V2 } else { STYP_V1 });
    write_sidx(&mut w, p.earliest_presentation_time, duration, size);
    let moof = w.begin(b"moof");
    write_mfhd(&mut w, p.segment_index);
    let traf = w.begin(b"traf");
    write_tfhd(&mut w, 1, p.sample_description_index);
    write_tfdt(&mut w, t.earliest_presentation_time, tfdt64);
    let signed =
        video && (p.version >= 2 || t.frames.iter().any(|f| f.pts_delay < p.initial_pts_delay));
    write_trun_header(
        &mut w,
        moof_size + 8,
        t.frames.len(),
        video,
        u32::from(signed),
    );
    for f in &t.frames {
        w.u32(f.duration);
        w.u32(f.size);
        if video {
            w.u32(if f.key_frame != 0 { 0 } else { 0x10000 });
            w.u32(composition_offset(f, p.initial_pts_delay));
        }
    }
    w.end(traf, b"traf");
    w.end(moof, b"moof");
    w.u32(mdat_size as u32);
    w.bytes(b"mdat");
    Ok((w.buf, mdat_size))
}
fn multi_track_header(p: &FragmentParams) -> Result<(Vec<u8>, u64), Error> {
    let (runs, _, bytes) = interleave(&p.tracks);
    let mut by_track = vec![Vec::new(); p.tracks.len()];
    for r in runs {
        by_track[r.track].push(r);
    }
    let mut moof_size = 24u64;
    for (i, list) in by_track.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        let video = p.tracks[i].info.media_type == media::MediaType::Video;
        moof_size += 8 + 16 + 20;
        for r in list {
            moof_size += 20 + r.count as u64 * trun_entry_size(video);
        }
    }
    let mdat_size = 8 + bytes;
    fragment_size(moof_size, mdat_size)?;
    let base = moof_size + 8;
    let mut w = BoxWriter::default();
    let moof = w.begin(b"moof");
    write_mfhd(&mut w, p.segment_index);
    for (i, t) in p.tracks.iter().enumerate() {
        if by_track[i].is_empty() {
            continue;
        }
        let video = t.info.media_type == media::MediaType::Video;
        let initial = if video {
            t.info.video.as_ref().map_or(0, |v| v.initial_pts_delay)
        } else {
            0
        };
        let traf = w.begin(b"traf");
        write_tfhd(&mut w, (i + 1) as u32, 0);
        write_tfdt(&mut w, t.earliest_presentation_time, true);
        for r in &by_track[i] {
            write_trun_header(
                &mut w,
                base + r.offset,
                r.count,
                video,
                if video { 1 } else { 0 },
            );
            for f in &t.frames[r.start..r.start + r.count] {
                w.u32(f.duration);
                w.u32(f.size);
                if video {
                    w.u32(if f.key_frame != 0 {
                        0x02000000
                    } else {
                        0x01010000
                    });
                    w.u32(composition_offset(f, initial));
                }
            }
        }
        w.end(traf, b"traf");
    }
    w.end(moof, b"moof");
    w.u32(mdat_size as u32);
    w.bytes(b"mdat");
    Ok((w.buf, mdat_size))
}
pub fn write_fragment(
    w: &mut media::SegmentWriter<'_>,
    p: &FragmentParams,
    r: &dyn SampleReader,
) -> Result<(), Error> {
    let (header, _) = build_fragment_header(p)?;
    w.write(&header)?;
    if p.tracks.len() == 1 {
        for f in &p.tracks[0].frames {
            w.write(r.read_frame(f)?)?;
        }
    } else {
        let (_, order, _) = interleave(&p.tracks);
        for (t, i) in order {
            w.write(r.read_frame(&p.tracks[t].frames[i])?)?;
        }
    }
    Ok(())
}
