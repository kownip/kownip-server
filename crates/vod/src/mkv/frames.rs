//! Matroska frame window planning and cluster parsing.
use super::{
    reader::{BaseMetadata, CueEntry},
    ERR_BAD_DATA, READ_FRAMES_EXTRA_SIZE,
};
use crate::error::Error;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ReadRequest {
    pub offset: u64,
    pub size: u64,
    pub start_time: u64,
    pub end_time: u64,
    pub has_frames: bool,
}
/// Whether the track with Matroska number `track` is a subtitle track.
pub(super) fn is_subtitle_track(md: &BaseMetadata, track: u64) -> bool {
    md.tracks.iter().any(|t| {
        u64::from(t.media_info.track_id) == track
            && t.media_info.media_type == crate::media::MediaType::Subtitle
    })
}
pub(super) fn get_read_frames_request(
    md: &BaseMetadata,
    start_time: u64,
    end_time: u64,
) -> Result<ReadRequest, Error> {
    let mut out = ReadRequest {
        start_time,
        end_time,
        ..Default::default()
    };
    let av_cues = md.cues.iter().any(|c| !is_subtitle_track(md, c.track));
    if !av_cues || md.duration_unknown {
        if md.layout.segment_size == 0 {
            return Ok(out);
        }
        out.offset = md.layout.position_reference;
        out.size = md.layout.segment_size;
        out.start_time = 0;
        out.end_time = if md.duration_unknown {
            u64::MAX
        } else {
            md.duration
        };
        out.has_frames = true;
        return Ok(out);
    }
    let mut read_offset = u64::MAX;
    let mut initial_time = 0u64;
    let mut prev_cluster_pos = u64::MAX;
    let mut prev_time = 0u64;
    let mut seen_mask = 0u64;
    let mut done_mask = 0u64;
    let mut align = true;
    // Subtitle cues do not take part: a window is planned for the video and
    // audio frames, and the clusters it reads are parsed whole, subtitle blocks
    // included. A subtitle cue is sparse (the next one can be an hour away), so
    // waiting for one past the end made a window's read reach GBs.
    let mut planned = md.cues.iter().filter(|c| !is_subtitle_track(md, c.track));
    let index = loop {
        let (index, done, cur_mask) = if let Some(&index) = planned.next() {
            let cur_mask = md
                .tracks
                .iter()
                .position(|t| t.media_info.track_id == index.track as u32)
                .and_then(|n| 1u64.checked_shl(n as u32))
                .unwrap_or(0);
            seen_mask |= cur_mask;
            (index, false, cur_mask)
        } else {
            (
                CueEntry {
                    time: md.duration,
                    cluster_pos: md.layout.segment_size,
                    ..Default::default()
                },
                true,
                0,
            )
        };
        if read_offset == u64::MAX {
            if align && out.start_time <= index.time && !done {
                out.start_time = index.time;
                read_offset = index.cluster_pos;
                initial_time = index.time;
            } else if (out.start_time < index.time || done && out.start_time <= index.time)
                && prev_cluster_pos != u64::MAX
            {
                read_offset = prev_cluster_pos;
                initial_time = prev_time;
            }
        }
        if done {
            break index;
        }
        if out.end_time <= index.time {
            if align {
                out.end_time = index.time;
                align = false;
            }
            done_mask |= cur_mask;
            if seen_mask & !done_mask == 0 {
                break index;
            }
        }
        prev_cluster_pos = index.cluster_pos;
        prev_time = index.time;
    };
    if read_offset == u64::MAX {
        return Ok(out);
    }
    // Both cues can name one cluster, with several key frames in it.
    if index.cluster_pos < read_offset {
        return Err(Error::wrap(
            format!(
                "mkv_get_read_frames_request: end cue pos is less than start cue pos: {}",
                *ERR_BAD_DATA
            ),
            &ERR_BAD_DATA,
        ));
    }
    let past = || frame_bad("mkv_get_read_frames_request: cue past the end of any file");
    out.offset = read_offset
        .checked_add(md.layout.position_reference)
        .ok_or_else(past)?;
    out.size = (index.cluster_pos - read_offset)
        .checked_add(index.relative_pos)
        .ok_or_else(past)?;
    let all_mask = md
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.media_info.media_type != crate::media::MediaType::Subtitle)
        .fold(0u64, |m, (n, _)| {
            m | 1u64.checked_shl(n as u32).unwrap_or(u64::MAX)
        });
    let extra = if all_mask & !seen_mask != 0 {
        let duration = index.time.saturating_sub(initial_time).max(1000);
        (out.size as u128 * 1000 / duration as u128) as u64
    } else {
        READ_FRAMES_EXTRA_SIZE
    };
    out.size = out.size.checked_add(extra).ok_or_else(past)?;
    out.has_frames = true;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{media, mkv::reader::FileLayout};

    // A subtitle track's cues are sparse: one far past the window's end made
    // the planner wait for it (a read of GBs on a real file). The window is
    // planned for video and audio only, and a subtitle cue moves neither its
    // start nor its end.
    #[test]
    fn subtitle_cues_do_not_widen_the_window() {
        let track = |id: u32, media_type| media::Track {
            media_info: media::MediaInfo {
                track_id: id,
                media_type,
                ..Default::default()
            },
            ..Default::default()
        };
        let cue = |track: u64, time: u64, cluster_pos: u64| CueEntry {
            track,
            time,
            cluster_pos,
            ..Default::default()
        };
        let mut md = BaseMetadata {
            tracks: vec![
                track(1, media::MediaType::Video),
                track(2, media::MediaType::Audio),
                track(3, media::MediaType::Subtitle),
            ],
            duration: 100_000,
            layout: FileLayout {
                segment_size: 1_000_000_000,
                ..Default::default()
            },
            ..Default::default()
        };
        for k in 0..100 {
            md.cues.push(cue(1, k * 1000, k * 10_000));
            md.cues.push(cue(2, k * 1000, k * 10_000));
        }
        let av_only = get_read_frames_request(&md, 2000, 4000).unwrap();
        assert_eq!(
            (av_only.offset, av_only.size, av_only.end_time),
            (20_000, 20_000 + READ_FRAMES_EXTRA_SIZE, 4000)
        );
        // Subtitle cues at the start, inside the window (on a cluster that
        // no video cue starts) and an hour of media past its end.
        md.cues.push(cue(3, 0, 0));
        md.cues.push(cue(3, 2500, 25_000));
        md.cues.push(cue(3, 3500, 35_000));
        md.cues.push(cue(3, 90_000, 900_000));
        md.cues.sort_by_key(|c| (c.time, c.track));
        let got = get_read_frames_request(&md, 2000, 4000).unwrap();
        assert_eq!(
            (got.offset, got.size, got.start_time, got.end_time),
            (
                av_only.offset,
                av_only.size,
                av_only.start_time,
                av_only.end_time
            )
        );
        // A start between video cues still aligns to the next video cue, not
        // to the subtitle cue before it.
        let got = get_read_frames_request(&md, 2400, 4000).unwrap();
        assert_eq!((got.offset, got.start_time), (30_000, 3000));
        // Only subtitle cues: planned as a file without Cues.
        md.cues.retain(|c| c.track == 3);
        let got = get_read_frames_request(&md, 2000, 4000).unwrap();
        assert_eq!(
            (got.offset, got.size, got.start_time),
            (0, 1_000_000_000, 0)
        );
    }
}

/// Where a block's element ends, in its cluster (file offsets).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BlockEnd {
    pub next: u64,
    pub cluster_end: u64,
    pub cluster_tc: u64,
}
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GopEntry {
    pub timecode: u64,
    pub unsorted_timecode: u64,
    pub frame_idx: isize,
    pub unsorted_idx: isize,
    pub laces: u32,
    pub cluster_tc: u64,
}
#[derive(Clone, Debug, Default)]
pub(super) struct TrackParseCtx {
    pub track_number: u64,
    pub done: bool,
    pub frames: Vec<crate::media::Frame>,
    pub frame_count: u32,
    pub key_frame_count: u32,
    pub total_size: u64,
    pub total_duration: u64,
    pub first_timecode: u64,
    pub gop: Vec<GopEntry>,
    pub min_pts_delay: i64,
    pub frame_tcs: Vec<u64>,
    pub block_first: Vec<bool>,
    /// The key frame that closed the track (not part of it), when one did.
    pub end_tc: Option<u64>,
    /// Where the file goes on after `end_tc`'s block.
    pub end_at: Option<BlockEnd>,
    /// The lead of `end_tc`'s key frame, read past the window
    /// (`FrameParser::peek_end_lead`); `None` estimates it.
    pub end_lead: Option<u64>,
    pub subtitle: bool,
    pub md_index: usize,
    pub sub_blocks: Vec<crate::media::SubtitleBlock>,
    pub truncated: bool,
    pub capture_subtitle: bool,
    pub sub_data: Vec<Vec<u8>>,
    pub sub_data_bytes: usize,
    pub packing: crate::media::Packing,
}
/// Sort by time all but the last entry, which is the next key frame's. The
/// `unsorted_` fields stay in decode order.
pub(super) fn sort_gop_frames(gop: &mut [GopEntry]) {
    let Some((_, gop)) = gop.split_last_mut() else {
        return;
    };
    let mut sorted = gop.to_vec();
    sorted.sort_by_key(|e| e.timecode);
    for (e, s) in gop.iter_mut().zip(sorted) {
        *e = GopEntry {
            unsorted_timecode: e.unsorted_timecode,
            unsorted_idx: e.unsorted_idx,
            ..s
        };
    }
}
pub(super) fn spread_laces(
    frames: &mut [crate::media::Frame],
    first: usize,
    laces: u32,
    duration: u32,
) {
    let mut prev = 0u32;
    for i in 0..laces {
        let target = (duration as u64 * (i as u64 + 1) / laces as u64) as u32;
        frames[first + i as usize].duration = target - prev;
        prev = target;
    }
}
/// A presentation delay in the 32 bits a frame has for it.
fn delay_ticks(delay: i64) -> i32 {
    delay.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
/// The delays, and the sum of the durations, of a GOP. Its last frame can be
/// later than the next key frame (open GOP), so the sum is modular.
/// `retime_presentations` sets the durations again, but for the frame that
/// presents last.
pub(super) fn update_frame_timestamps(tc: &mut TrackParseCtx) {
    if tc.gop.len() > 2 {
        sort_gop_frames(&mut tc.gop);
    }
    if tc.gop.is_empty() {
        return;
    }
    let last = tc.gop.len() - 1;
    let with_frames = tc.gop[0].frame_idx >= 0;
    for i in 0..last {
        let e = tc.gop[i];
        let delay = e.unsorted_timecode as i64 - e.timecode as i64;
        tc.min_pts_delay = tc.min_pts_delay.min(delay);
        if with_frames {
            tc.frames[e.unsorted_idx as usize].pts_delay = delay_ticks(delay) as u32;
            let duration = tc.gop[i + 1].timecode as i64 - e.timecode as i64;
            let ticks = crate::media::frame_ticks(duration.max(0) as u64);
            spread_laces(&mut tc.frames, e.frame_idx as usize, e.laces, ticks);
            tc.total_duration = tc.total_duration.wrapping_add_signed(duration);
        }
    }
    tc.gop.clear();
}
pub(super) fn retime_presentations(tc: &mut TrackParseCtx) {
    let n = tc.frames.len();
    if n == 0 || tc.frame_tcs.len() != n || tc.block_first.len() != n {
        return;
    }
    let starts: Vec<usize> = (0..n).filter(|i| tc.block_first[*i]).collect();
    if starts.is_empty() {
        return;
    }
    let mut order = starts.clone();
    order.sort_by_key(|&i| tc.frame_tcs[i]);
    let mut span = vec![0u32; n];
    for (i, &s) in starts.iter().enumerate() {
        span[s] = (starts.get(i + 1).copied().unwrap_or(n) - s) as u32;
    }
    let mut total = 0u64;
    for (i, &s) in order.iter().enumerate() {
        if i + 1 == order.len() {
            for frame in &tc.frames[s..s + span[s] as usize] {
                total += frame.duration as u64;
            }
            continue;
        }
        let dur = crate::media::frame_ticks(tc.frame_tcs[order[i + 1]] - tc.frame_tcs[s]);
        spread_laces(&mut tc.frames, s, span[s], dur);
        total += dur as u64;
    }
    tc.total_duration = total;
}

/// Lead of the key frame at `k`: how far its leading pictures (HEVC RASL,
/// H.264 open-GOP B frames, decoded after it up to the next key) present
/// before it. 0 for a closed GOP.
fn key_lead(tc: &TrackParseCtx, k: usize, next: usize) -> u64 {
    let min = tc.frame_tcs[k..next].iter().copied().min().unwrap_or(0);
    tc.frame_tcs[k].saturating_sub(min)
}

/// The lead of the key frame a track's window starts on (0 when it starts on
/// a closed-GOP key, or not on a key).
///
/// Decode times are the presentation times in order: a frame decodes at its
/// track's first time plus the presentation gaps of the frames decoded before
/// it. In the whole-file parse the frames decoded before an open-GOP key
/// (HEVC CRA, H.264 open GOP) end where its leading pictures begin, so the
/// key decodes at its own time less its lead. A window that starts on that
/// key and takes the key's own time as its origin decodes and presents every
/// frame one lead late, and its video runs that much behind its audio. Such a
/// window's origin is the key's time less this lead. A window from the file's
/// start begins on an IDR (lead 0).
///
/// It is measured as `peek_key_lead` measures the end key of the window
/// before (`LeadWalk`), so the two windows of a boundary agree on it.
pub(super) fn open_gop_lead(tc: &TrackParseCtx) -> u64 {
    let n = tc.frames.len();
    if n == 0 || tc.frame_tcs.len() != n || tc.block_first.len() != n || tc.frames[0].key_frame == 0
    {
        return 0;
    }
    let mut walk = LeadWalk::new(tc.frame_tcs[0]);
    for i in (1..n).filter(|&i| tc.block_first[i]) {
        if !walk.next(tc.frame_tcs[i]) {
            break;
        }
    }
    walk.lead()
}

/// The blocks of a track after a key frame that `LeadWalk` looks at, at most:
/// the leading pictures follow their key closely.
const LEAD_MAX_BLOCKS: u32 = 64;

/// How far a key frame's leading pictures present before it, from the times
/// of the track's blocks that follow it in decode order: they come before
/// the key's first trailing picture, so the walk stops at the first block
/// that presents after the key, or after `LEAD_MAX_BLOCKS` blocks. The one
/// rule for both sides of a window boundary (`open_gop_lead` for the window
/// after, `peek_key_lead` for the window before).
struct LeadWalk {
    key: u64,
    min: u64,
    blocks: u32,
}
impl LeadWalk {
    fn new(key: u64) -> Self {
        Self {
            key,
            min: key,
            blocks: 0,
        }
    }
    /// Take the next block's time; `false` when the walk is over.
    fn next(&mut self, tc: u64) -> bool {
        if tc > self.key {
            return false;
        }
        self.min = self.min.min(tc);
        self.blocks += 1;
        self.blocks < LEAD_MAX_BLOCKS
    }
    fn lead(&self) -> u64 {
        self.key - self.min
    }
}

/// A window that ends on a key frame (a cue window) knows that key's time
/// but not its leading pictures (HEVC RASL, H.264 open-GOP B frames), which
/// come after it in decode order and belong to the next window.
/// `update_frame_timestamps` and `retime_presentations` run the window's
/// last presented frame up to the end key, so with open GOPs its decode time
/// overruns the boundary by the first key's lead: `slice_frames` dropped the
/// last decode-order frames, and that frame overlapped the next segment's
/// RASL pictures, which reference it (Chromium/VideoToolbox: -17694). Take
/// the first key's lead off the tail, in presentation order: the window then
/// spans `[first key, end key)` in decode time exactly. Closed GOPs have no
/// lead and are unchanged.
///
/// When the end key leads by more than the first (an IDR window before open
/// GOPs; its lead is taken from the window's last GOP, as open-GOP encoders
/// give every CRA the same), the last presented frame would keep the
/// difference and, sitting mid-way in decode order, push the frames decoded
/// after it past it in presentation. Give the difference to the last frame
/// in decode order instead: nothing after it in the window moves.
///
/// A window that starts past the first cue (`late`; every cue window is
/// served as one) has its decode origin at its first key's time less that
/// key's lead (`open_gop_lead`), as in the whole-file parse. There the frames
/// decoded before the end key end where the end key's leading pictures
/// begin, so such a window loses the end key's lead instead, all of it from
/// the last presented frames: `end_lead` when it was read past the window
/// (`peek_key_lead`), else the estimate above. The window then ends where
/// the whole-file parse decodes the end key.
pub(super) fn trim_open_gop_tail(tc: &mut TrackParseCtx, late: bool, end_lead: Option<u64>) {
    let n = tc.frames.len();
    if tc.end_tc.is_none() || n == 0 || tc.frame_tcs.len() != n || tc.block_first.len() != n {
        return;
    }
    let keys: Vec<usize> = (0..n)
        .filter(|&i| tc.block_first[i] && tc.frames[i].key_frame != 0)
        .collect();
    let Some(&last_key) = keys.last() else {
        return;
    };
    let first_next = keys.get(1).copied().unwrap_or(n);
    let estimate = key_lead(tc, last_key, n);
    let first_lead = key_lead(tc, keys[0], first_next);
    // Not late: net, the tail loses `first_lead`; the presented-last frame
    // loses the larger lead and the decoded-last frame gets back the
    // difference.
    let (mut lead, slack) = if late {
        (end_lead.unwrap_or(estimate), 0)
    } else {
        (
            estimate.max(first_lead),
            estimate.saturating_sub(first_lead),
        )
    };
    if lead == 0 {
        return;
    }
    if slack > 0 {
        let f = &mut tc.frames[n - 1];
        let longer = crate::media::frame_ticks(f.duration as u64 + slack);
        tc.total_duration += (longer - f.duration) as u64;
        f.duration = longer;
    }
    let starts: Vec<usize> = (0..n).filter(|i| tc.block_first[*i]).collect();
    let mut order = starts.clone();
    order.sort_by_key(|&i| tc.frame_tcs[i]);
    for &s in order.iter().rev() {
        if lead == 0 {
            break;
        }
        let next = starts.partition_point(|&b| b <= s);
        let end = starts.get(next).copied().unwrap_or(n);
        let laces = (end - s) as u64;
        let dur: u64 = tc.frames[s..end].iter().map(|f| f.duration as u64).sum();
        // Keep at least one tick per frame.
        let cut = lead.min(dur.saturating_sub(laces));
        if cut == 0 {
            continue;
        }
        spread_laces(&mut tc.frames, s, laces as u32, (dur - cut) as u32);
        tc.total_duration -= cut;
        lead -= cut;
    }
}

#[cfg(test)]
mod retime_tests {
    use super::*;
    use crate::media;
    fn entry(tc: u64, index: isize) -> GopEntry {
        GopEntry {
            timecode: tc,
            unsorted_timecode: tc,
            frame_idx: index,
            unsorted_idx: index,
            laces: 1,
            ..Default::default()
        }
    }
    fn feed(tc: &mut TrackParseCtx, timecode: u64, key: bool) {
        tc.gop.push(entry(timecode, -1));
        if key {
            update_frame_timestamps(tc);
            tc.gop.push(entry(timecode, -1));
        }
        tc.frames.push(media::Frame {
            key_frame: key as u32,
            ..Default::default()
        });
        tc.frame_tcs.push(timecode);
        tc.block_first.push(true);
        let last = tc.gop.last_mut().unwrap();
        last.frame_idx = tc.frames.len() as isize - 1;
        last.unsorted_idx = last.frame_idx;
        last.laces = 1;
        if tc.frame_count == 0 {
            tc.first_timecode = timecode;
        }
        tc.frame_count += 1;
    }
    /// A cue window of an open-GOP stream: CRA 30 with RASL 24 and 27 in
    /// front of it, closed by the next CRA at 57 (whose own RASL present at
    /// 51 and 54). The window must span 57 - 30 in decode time, and its last
    /// presented frame (48) must end at 51, not run to the end key.
    #[test]
    fn open_gop_window_ends_at_the_next_key() {
        let mut tc = TrackParseCtx::default();
        for (n, key) in [
            (30, true),
            (24, false),
            (27, false),
            (39, false),
            (33, false),
            (36, false),
            (48, false),
            (42, false),
            (45, false),
        ] {
            feed(&mut tc, n, key);
        }
        tc.gop.push(entry(57, -1));
        update_frame_timestamps(&mut tc);
        retime_presentations(&mut tc);
        assert_eq!(tc.total_duration, 33);
        tc.end_tc = Some(57);
        trim_open_gop_tail(&mut tc, false, None);
        assert_eq!(
            tc.frames.iter().map(|f| f.duration).collect::<Vec<_>>(),
            [3; 9]
        );
        assert_eq!(tc.total_duration, 57 - 30);
        // An IDR window (no lead) with an open GOP inside: the end key's
        // lead is the inner CRA's (15 - 9), so 21 (the last presented) ends
        // at 24, where the next window's first RASL presents.
        let mut idr = TrackParseCtx::default();
        for (n, key) in [
            (0, true),
            (6, false),
            (3, false),
            (15, true),
            (9, false),
            (12, false),
            (21, false),
            (18, false),
        ] {
            feed(&mut idr, n, key);
        }
        idr.gop.push(entry(30, -1));
        update_frame_timestamps(&mut idr);
        retime_presentations(&mut idr);
        idr.end_tc = Some(30);
        trim_open_gop_tail(&mut idr, false, None);
        // The window still spans 30 - 0 in decode time: the 6 the IDR does
        // not lead by goes to the last frame in decode order (18).
        assert_eq!(
            idr.frames.iter().map(|f| f.duration).collect::<Vec<_>>(),
            [3, 3, 3, 3, 3, 3, 3, 9]
        );
        assert_eq!(idr.total_duration, 30);
        // Closed GOP (no lead) or no end key: unchanged.
        let mut closed = TrackParseCtx::default();
        for (n, key) in [(30, true), (39, false), (33, false), (36, false)] {
            feed(&mut closed, n, key);
        }
        closed.gop.push(entry(42, -1));
        update_frame_timestamps(&mut closed);
        retime_presentations(&mut closed);
        closed.end_tc = Some(42);
        let before = closed.frames.clone();
        trim_open_gop_tail(&mut closed, false, None);
        assert_eq!(closed.frames, before);
        assert_eq!(closed.total_duration, 12);
    }
    /// The CRA window above, read as one that starts past the first cue: its
    /// origin moves back by the CRA's lead (30 - 24) and it loses the end
    /// key's lead (6, as read past the window), so it spans [24, 51) in
    /// decode time, where the whole-file parse decodes 30 and 57.
    #[test]
    fn late_open_gop_window_is_on_the_file_timeline() {
        let window = |end_lead| {
            let mut tc = TrackParseCtx::default();
            for (n, key) in [
                (30, true),
                (24, false),
                (27, false),
                (39, false),
                (33, false),
                (36, false),
                (48, false),
                (42, false),
                (45, false),
            ] {
                feed(&mut tc, n, key);
            }
            tc.gop.push(entry(57, -1));
            update_frame_timestamps(&mut tc);
            retime_presentations(&mut tc);
            tc.end_tc = Some(57);
            assert_eq!(open_gop_lead(&tc), 6);
            trim_open_gop_tail(&mut tc, true, end_lead);
            tc
        };
        let tc = window(Some(6));
        assert_eq!(
            tc.frames.iter().map(|f| f.duration).collect::<Vec<_>>(),
            [3; 9]
        );
        assert_eq!(tc.total_duration, 51 - 24);
        // Not read past the window: the estimate is the window's last key's
        // lead, the same here.
        assert_eq!(window(None).frames, tc.frames);
        // An end key that leads by less (an IDR) takes less off.
        let idr_end = window(Some(0));
        assert_eq!(idr_end.total_duration, 57 - 24);
    }
}

sentinel!(pub(super) ERR_ALL_DONE, "mkv: all tracks done");
const WAIT_START: u8 = 0;
const WAIT_END: u8 = 1;
const DONE: u8 = 2;

pub(super) struct FrameParser {
    pub buf_base: u64,
    pub contexts: Vec<TrackParseCtx>,
    pub av: Vec<usize>,
    pub subs: std::collections::HashMap<u64, usize>,
    pub timescale: u32,
    pub state: u8,
    pub start_time: u64,
    pub end_time: u64,
    /// How many more frames the tracks can have together.
    pub frames_left: u32,
    /// The last time a block can have (see `media::timeline_exceeded`).
    pub max_time: u64,
    pub cluster_tcs: Vec<u64>,
    /// Where the block being parsed ends.
    pub block_end: BlockEnd,
    /// Cue-window mode (see `Demuxer::read_cue_window`): per-track minimum
    /// presentation delays fixed for the whole file, used instead of the
    /// window's own so a window's `pts_delay`s match the full parse.
    pub pinned_min: Option<Vec<i64>>,
    /// Cue-window mode: `apply_to` leaves the raw cluster timeline (no
    /// `shift_tracks`); the caller applies the file's fixed offsets.
    pub raw: bool,
    /// The window starts past the first cue (`window_starts_late`): its
    /// decode origin moves back by its first key's open-GOP lead
    /// (`open_gop_lead`).
    pub starts_late: bool,
    /// The window reaches the end of the Segment ([`reaches_end`]): a track
    /// with no further block has ended.
    pub to_end: bool,
    /// The block at hand is past the bytes the planner gave a cue window: a
    /// block `PAST_END_MS` after `end_time` ends the parse. The tracks that
    /// have not reached `end_time` by then have no frame near it.
    pub past_plan: bool,
}
/// How much later than a window's end the file is read for the tracks that
/// have not ended: a muxer interleaves the tracks closer than this.
const PAST_END_MS: u64 = 1000;

/// A block whose payload is needed (`FrameParser::open_block`).
pub(super) enum OpenBlock {
    Frames {
        idx: usize,
        time: u64,
        key: bool,
        flags: u8,
        /// Where the laces start.
        pos: usize,
    },
    Subtitle {
        idx: usize,
        time: u64,
        pos: usize,
    },
}
/// Whether a window that ends at file offset `end` holds every cluster to the
/// end of the Segment.
pub(super) fn reaches_end(layout: &super::reader::FileLayout, end: u64) -> bool {
    end >= layout
        .position_reference
        .saturating_add(layout.segment_size)
}
fn frame_bad(s: &str) -> Error {
    Error::wrap(format!("{s}: {}", *ERR_BAD_DATA), &ERR_BAD_DATA)
}
impl FrameParser {
    /// The time of a block whose payload after the track number is `head`.
    fn block_time(&self, head: &[u8], cluster_tc: u64) -> Result<u64, Error> {
        let rel = i16::from_be_bytes([head[0], head[1]]) as i64;
        if cluster_tc > self.max_time {
            return Err(frame_bad("mkv_parse_frame: timecode too big"));
        }
        cluster_tc
            .checked_add_signed(rel)
            .ok_or_else(|| frame_bad("mkv_parse_frame: negative timecode"))
    }
    pub fn parse_block(
        &mut self,
        buf: &[u8],
        buf_off: usize,
        cluster_tc: u64,
        key_param: i32,
        block_duration: u64,
    ) -> Result<(), Error> {
        match self.open_block(buf, cluster_tc, key_param)? {
            Some(block) => self.take_block(block, buf, buf_off, block_duration),
            None => Ok(()),
        }
    }
    /// Take the head of a block (`buf` holds at least that): where it is in
    /// the window. `None` when the window does not need its payload.
    pub(super) fn open_block(
        &mut self,
        buf: &[u8],
        cluster_tc: u64,
        key_param: i32,
    ) -> Result<Option<OpenBlock>, Error> {
        let mut c = crate::ebml::Cursor::over(buf);
        let (track_num, _) = c
            .read_num(8, true)
            .map_err(|e| Error::wrap(format!("mkv_parse_frame: track number: {e}"), &e))?;
        let idx = self
            .av
            .iter()
            .copied()
            .find(|&i| self.contexts[i].track_number == track_num);
        let sub = self.subs.get(&track_num).copied();
        let Some(track) = idx.or(sub) else {
            return Ok(None);
        };
        if self.contexts[track].done && !self.past_plan {
            return Ok(None);
        }
        if buf.len() - c.pos < 3 {
            return Err(frame_bad("mkv_parse_frame: block too small"));
        }
        let flags = buf[c.pos + 2];
        let frame_tc = self.block_time(&buf[c.pos..], cluster_tc)?;
        let margin = crate::media::milliseconds_to_ticks(PAST_END_MS, self.timescale);
        if self.past_plan && frame_tc >= self.end_time.saturating_add(margin) {
            return Err(ERR_ALL_DONE.clone());
        }
        let Some(idx) = idx else {
            return Ok(Some(OpenBlock::Subtitle {
                idx: track,
                time: frame_tc,
                pos: c.pos + 3,
            }));
        };
        if self.contexts[idx].done {
            return Ok(None);
        }
        let tc = &mut self.contexts[idx];
        if crate::media::gop_size_exceeded(tc.gop.len()) {
            return Err(frame_bad("mkv_parse_frame: gop size exceeds the limit"));
        }
        tc.gop.push(GopEntry {
            timecode: frame_tc,
            unsorted_timecode: frame_tc,
            frame_idx: -1,
            unsorted_idx: -1,
            cluster_tc,
            ..Default::default()
        });
        let key = if key_param == -1 {
            i32::from(flags & 0x80 != 0)
        } else {
            key_param
        };
        if key == 0 {
            // A frame of a GOP whose key frame was left out. A track that is
            // not the first can start its GOPs before the first track does.
            if self.state == WAIT_START && tc.gop[0].frame_idx < 0 {
                return Ok(None);
            }
        } else {
            update_frame_timestamps(tc);
            tc.gop.push(GopEntry {
                timecode: frame_tc,
                unsorted_timecode: frame_tc,
                frame_idx: -1,
                unsorted_idx: -1,
                cluster_tc,
                ..Default::default()
            });
            match self.state {
                WAIT_START => {
                    // A cue window (`raw`) keeps the other tracks' frames from
                    // the start of the read: a laced audio block can start
                    // before the start cue and still hold frames the segment
                    // needs (the caller slices every track by decode time).
                    let lead = self.av.first() == Some(&idx);
                    if frame_tc < self.start_time && (lead || !self.raw) {
                        return Ok(None);
                    }
                    if lead {
                        self.state = WAIT_END;
                    }
                }
                WAIT_END if frame_tc >= self.end_time && self.av.first() == Some(&idx) => {
                    self.state = DONE;
                    self.contexts[idx].done = true;
                    self.contexts[idx].end_tc = Some(frame_tc);
                    self.contexts[idx].end_at = Some(self.block_end);
                    if self.av.iter().all(|&i| self.contexts[i].done) {
                        return Err(ERR_ALL_DONE.clone());
                    }
                    return Ok(None);
                }
                // A cue window (`raw`) keeps every other track until its own
                // frames reach `end_time`: a muxer interleaves by decode
                // time, so audio up to the end key's presentation time is
                // stored after that key, in the next cluster. Stopping there
                // drops a frame and the next window's audio starts late.
                DONE if !self.raw || frame_tc >= self.end_time => {
                    self.contexts[idx].done = true;
                    self.contexts[idx].end_tc = Some(frame_tc);
                    self.contexts[idx].end_at = Some(self.block_end);
                    if self.av.iter().all(|&i| self.contexts[i].done) {
                        return Err(ERR_ALL_DONE.clone());
                    }
                    return Ok(None);
                }
                _ => {}
            }
        }
        Ok(Some(OpenBlock::Frames {
            idx,
            time: frame_tc,
            key: key != 0,
            flags,
            pos: c.pos + 3,
        }))
    }
    /// Add the frames of a block that `open_block` wants. `buf` is the whole
    /// block.
    pub(super) fn take_block(
        &mut self,
        block: OpenBlock,
        buf: &[u8],
        buf_off: usize,
        block_duration: u64,
    ) -> Result<(), Error> {
        let (idx, frame_tc, key, flags, pos) = match block {
            OpenBlock::Subtitle { idx, time, pos } => {
                return self.parse_subtitle_block(idx, buf, pos, buf_off, time, block_duration);
            }
            OpenBlock::Frames {
                idx,
                time,
                key,
                flags,
                pos,
            } => (idx, time, key, flags, pos),
        };
        let (sizes, header) = super::lacing::parse_laces(&buf[pos..], flags)?;
        if sizes.len() > super::MAX_LACES {
            return Err(frame_bad("mkv_parse_frame: too many laces"));
        }
        let tc = &mut self.contexts[idx];
        let mut off = buf_off + pos + header;
        for (i, &size) in sizes.iter().enumerate() {
            self.frames_left = self
                .frames_left
                .checked_sub(1)
                .ok_or_else(|| frame_bad("mkv_parse_frame: frame count exceeds the limit"))?;
            tc.frames.push(crate::media::Frame {
                offset: self.buf_base + off as u64,
                size,
                key_frame: key as u32,
                ..Default::default()
            });
            tc.frame_tcs.push(frame_tc);
            tc.block_first.push(i == 0);
            off += size as usize;
            if i == 0 {
                let gop = tc.gop.last_mut().unwrap();
                gop.frame_idx = tc.frames.len() as isize - 1;
                gop.unsorted_idx = gop.frame_idx;
                gop.laces = sizes.len() as u32;
                if tc.frame_count == 0 {
                    tc.first_timecode = frame_tc;
                }
            }
            tc.frame_count += 1;
            tc.key_frame_count += key as u32;
            tc.total_size += size as u64;
        }
        Ok(())
    }
    fn parse_subtitle_block(
        &mut self,
        idx: usize,
        buf: &[u8],
        pos: usize,
        buf_off: usize,
        time: u64,
        block_duration: u64,
    ) -> Result<(), Error> {
        let ms = |t| crate::media::frame_ticks(crate::media::rescale_time(t, self.timescale, 1000));
        let (start_ms, duration_ms) = (ms(time), ms(block_duration));
        let (sizes, header) = super::lacing::parse_laces(&buf[pos..], buf[pos - 1])?;
        let mut off = buf_off + pos + header;
        let tc = &mut self.contexts[idx];
        for size in sizes {
            if tc.sub_blocks.len() >= super::MAX_SUBTITLE_BLOCKS {
                tc.truncated = true;
                return Ok(());
            }
            tc.sub_blocks.push(crate::media::SubtitleBlock {
                offset: self.buf_base + off as u64,
                size,
                start_ms,
                duration_ms,
            });
            if tc.capture_subtitle {
                let rel = off - buf_off;
                let stored = rel
                    .checked_add(size as usize)
                    .and_then(|end| buf.get(rel..end));
                let room = super::MAX_SUBTITLE_PAYLOAD_BYTES - tc.sub_data_bytes;
                match stored.map(|stored| tc.packing.unpack_block(stored, room)) {
                    Some(Ok(data)) => {
                        tc.sub_data_bytes += data.len();
                        tc.sub_data.push(data);
                    }
                    failed => {
                        tc.truncated |= failed.is_some();
                        tc.capture_subtitle = false;
                        tc.sub_data.clear();
                    }
                }
            }
            off += size as usize;
        }
        Ok(())
    }
}

impl FrameParser {
    pub fn new(md: &BaseMetadata) -> Self {
        use crate::media::{CodecId as C, MediaType as M};
        let mut contexts = Vec::new();
        let mut av = Vec::new();
        let mut subs = std::collections::HashMap::new();
        for (i, track) in md.tracks.iter().enumerate() {
            let subtitle = track.media_info.media_type == M::Subtitle;
            let number = track.media_info.track_id as u64;
            let capture_subtitle = subtitle
                && matches!(
                    track.media_info.codec_id,
                    C::SRT | C::ASS | C::SSA | C::WebVTT
                );
            contexts.push(TrackParseCtx {
                track_number: number,
                md_index: i,
                subtitle,
                capture_subtitle,
                packing: track.media_info.packing.clone(),
                ..Default::default()
            });
            if subtitle {
                subs.insert(number, i);
            } else {
                av.push(i);
            }
        }
        Self {
            buf_base: 0,
            contexts,
            av,
            subs,
            timescale: md.timescale,
            state: WAIT_START,
            start_time: md.start_time,
            end_time: md.end_time,
            frames_left: md.max_frame_count,
            max_time: crate::media::milliseconds_to_ticks(u32::MAX as u64, md.timescale),
            cluster_tcs: vec![],
            block_end: BlockEnd::default(),
            pinned_min: None,
            raw: false,
            starts_late: window_starts_late(md),
            to_end: false,
            past_plan: false,
        }
    }
    pub(super) fn parse_block_group(
        &mut self,
        c: &mut crate::ebml::Cursor<'_>,
        end: usize,
        cluster_tc: u64,
    ) -> Result<(), Error> {
        use std::cell::Cell;
        let block_off = Cell::new(0usize);
        let block_end = Cell::new(0usize);
        let references = Cell::new(0u32);
        let duration = Cell::new(0u64);
        {
            let mut fields = [
                crate::ebml::Spec::custom(super::ID_BLOCK, |c, end| {
                    block_off.set(c.pos);
                    block_end.set(end);
                    Ok(())
                })
                .truncated(),
                crate::ebml::Spec::custom(super::ID_REFERENCE_BLOCK, |_, _| {
                    references.set(references.get() + 1);
                    Ok(())
                }),
                crate::ebml::Spec::uint(super::ID_BLOCK_DURATION, |v| duration.set(v.uint)),
            ];
            crate::ebml::Cursor::new(c.buf, c.pos, end - c.pos).parse_master(&mut fields)?;
        }
        if block_off.get() == block_end.get() {
            return Err(frame_bad(
                "mkv_block_group: block group without block element",
            ));
        }
        self.parse_block(
            &c.buf[block_off.get()..block_end.get()],
            block_off.get(),
            cluster_tc,
            i32::from(references.get() == 0),
            duration.get(),
        )
    }
    pub(super) fn finish_tracks(&mut self, default_durs: &[u64]) {
        for &i in &self.av {
            let tc = &mut self.contexts[i];
            if tc.frame_count == 0 {
                continue;
            }
            let default_dur = default_durs.get(tc.md_index).copied().unwrap_or(0);
            if !tc.done && !tc.gop.is_empty() {
                let mut last = tc.gop.last().unwrap().timecode;
                for e in &tc.gop {
                    if e.frame_idx >= 0 && e.timecode > last {
                        last = e.timecode;
                    }
                }
                let mut last_cluster = 0;
                let mut max_time = 0;
                for e in tc.gop.iter().rev() {
                    if e.frame_idx >= 0 {
                        max_time = max_time.max(e.timecode);
                    }
                }
                for e in tc.gop.iter().rev() {
                    if e.frame_idx >= 0 {
                        last_cluster = e.cluster_tc;
                        break;
                    }
                }
                let own = match default_dur {
                    0 => {
                        // The modular sum is negative when the GOPs run backwards.
                        let total = (tc.total_duration as i64).max(0) as u64;
                        total / tc.frame_count as u64
                    }
                    dur => dur,
                };
                // The track's next frame is past the window, and the next
                // cluster's time is the closest to it. At the end of the file
                // there is none: a later cluster holds only other tracks (a
                // longer audio track, a subtitle), and up to it the last
                // picture lasted seconds and the B-frames decoded after it
                // moved with its end.
                let next = self
                    .cluster_tcs
                    .iter()
                    .copied()
                    .find(|&v| v > last_cluster && v > max_time && v <= self.max_time)
                    .filter(|_| !self.to_end || own == 0);
                let dummy = next.unwrap_or(last + own);
                tc.gop.push(GopEntry {
                    timecode: dummy,
                    unsorted_timecode: dummy,
                    frame_idx: -1,
                    unsorted_idx: -1,
                    ..Default::default()
                });
                update_frame_timestamps(tc);
            }
            retime_presentations(tc);
            trim_open_gop_tail(tc, self.starts_late || self.raw, tc.end_lead);
            if self.starts_late {
                // The lead is the first frame's time less a later frame's,
                // and the first frame's time is `first_timecode`.
                let lead = open_gop_lead(tc);
                debug_assert!(lead <= tc.first_timecode);
                tc.first_timecode -= lead;
            }
            if let Some(pinned) = &self.pinned_min {
                // Never above the window's own minimum: a delay below the
                // subtracted value would wrap.
                let fixed = pinned.get(i).copied().unwrap_or(0);
                tc.min_pts_delay = tc.min_pts_delay.min(fixed);
            }
            if tc.min_pts_delay != 0 {
                let min = delay_ticks(tc.min_pts_delay) as i64;
                for frame in &mut tc.frames {
                    frame.pts_delay = (frame.pts_delay as i32 as i64 - min) as u32;
                }
            }
            (tc.frame_tcs, tc.block_first) = Default::default();
            tc.frames.shrink_to_fit();
        }
    }
    pub fn parse_clusters(&mut self, buf: &[u8], default_durs: &[u64]) -> Result<(), Error> {
        self.parse_cluster_elements(buf)?;
        self.finish_tracks(default_durs);
        Ok(())
    }
    /// Read the lead of the key frame that ended each video track's window
    /// (see `trim_open_gop_tail`) from the block headers after it. `window`
    /// holds the bytes at `window_off` already read (the window, or the whole
    /// file); `r` reads the rest. Call it before `finish_tracks`. Only a
    /// window that starts past the first cue, or a cue window, loses that
    /// lead. Every video track ends on its own key (the first track can be
    /// audio, or another video track); audio has no leading frames.
    pub(super) fn peek_end_lead(
        &mut self,
        md: &BaseMetadata,
        window: &[u8],
        window_off: u64,
        r: Option<&mut dyn super::window_stream::WindowReader>,
    ) -> Result<(), Error> {
        if !self.starts_late && !self.raw {
            return Ok(());
        }
        let mut p = Peek::new(md, window, window_off, r);
        for &i in &self.av {
            let tc = &mut self.contexts[i];
            let video = md
                .tracks
                .get(tc.md_index)
                .is_some_and(|t| t.media_info.media_type == crate::media::MediaType::Video);
            let (true, Some(key), Some(at)) = (video, tc.end_tc, tc.end_at) else {
                continue;
            };
            tc.end_lead = peek_key_lead(&mut p, at, tc.track_number, key)?;
        }
        Ok(())
    }
    fn parse_cluster_elements(&mut self, buf: &[u8]) -> Result<(), Error> {
        use std::cell::{Cell, RefCell};
        let mut c = crate::ebml::Cursor::over(buf);
        while c.pos < c.end {
            let (id, _) = c.read_id()?;
            if id != super::ID_CLUSTER {
                c.parse_element(None)?;
                continue;
            }
            // The cluster can go on past `buf`.
            let cluster_end = crate::ebml::Cursor::over(&buf[c.pos..])
                .read_num(8, true)
                .map_or(u64::MAX, |(size, n)| {
                    let payload = self.buf_base + (c.pos + n) as u64;
                    match crate::ebml::is_unknown_size(size, n) {
                        true => u64::MAX,
                        false => payload.saturating_add(size),
                    }
                });
            let size = c.read_size(true)?;
            let end = c.pos + size as usize;
            if end > c.end {
                return Err(frame_bad("mkv cluster overflows scope"));
            }
            let timecode = Cell::new(0u64);
            let block_end = |end: usize, base: u64| BlockEnd {
                next: base + end as u64,
                cluster_end,
                cluster_tc: timecode.get(),
            };
            let parser = RefCell::new(&mut *self);
            let result = {
                let mut fields = [
                    crate::ebml::Spec::uint(super::ID_CLUSTER_TIMECODE, |v| timecode.set(v.uint)),
                    crate::ebml::Spec::custom(super::ID_SIMPLE_BLOCK, |c, end| {
                        let mut parser = parser.borrow_mut();
                        parser.block_end = block_end(end, parser.buf_base);
                        parser.parse_block(&c.buf[c.pos..end], c.pos, timecode.get(), -1, 0)
                    })
                    .truncated(),
                    crate::ebml::Spec::custom(super::ID_BLOCK_GROUP, |c, end| {
                        let mut parser = parser.borrow_mut();
                        parser.block_end = block_end(end, parser.buf_base);
                        parser.parse_block_group(c, end, timecode.get())
                    })
                    .truncated(),
                ];
                crate::ebml::Cursor::new(c.buf, c.pos, end - c.pos).parse_master(&mut fields)
            };
            c.pos = end;
            match result {
                Ok(()) => self.cluster_tcs.push(timecode.get()),
                Err(e) if e.is(&ERR_ALL_DONE) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    /// Per-track minimum presentation delay the window used (0 for subtitles).
    pub fn min_pts_delays(&self) -> Vec<i64> {
        self.contexts
            .iter()
            .map(|tc| if tc.subtitle { 0 } else { tc.min_pts_delay })
            .collect()
    }
    /// Returns `shift_tracks`' late start in microseconds (0 in raw mode).
    pub fn apply_to(mut self, md: &mut BaseMetadata) -> u64 {
        for (i, tc) in self.contexts.iter_mut().enumerate() {
            let t = &mut md.tracks[i];
            if tc.subtitle {
                t.subtitle_blocks = std::mem::take(&mut tc.sub_blocks);
                t.subtitle_truncated = tc.truncated;
                if !tc.sub_data.is_empty() && tc.sub_data.len() == t.subtitle_blocks.len() {
                    t.subtitle_payloads = Some(std::mem::take(&mut tc.sub_data));
                }
            } else {
                t.frames = std::mem::take(&mut tc.frames);
                t.frame_count = tc.frame_count;
                t.key_frame_count = tc.key_frame_count;
                t.total_frames_size = tc.total_size;
                t.total_frames_duration = tc.total_duration;
                t.first_frame_time_offset = tc.first_timecode;
            }
        }
        if self.raw {
            return 0;
        }
        // The demuxer raised every presentation time by the largest negative
        // delay; the timestamps move back by it (see `media::shift_tracks`).
        let shifts: Vec<u64> = self
            .contexts
            .iter()
            .map(|tc| {
                if tc.subtitle {
                    0
                } else {
                    tc.min_pts_delay.min(0).unsigned_abs()
                }
            })
            .collect();
        let origin = window_origin(md);
        let late_us = crate::media::shift_tracks(&mut md.tracks, &shifts, origin.as_deref());
        if md.duration_unknown {
            let end = self
                .av
                .iter()
                .map(|&i| &self.contexts[i])
                .filter(|tc| tc.frame_count != 0)
                .map(|tc| tc.first_timecode + tc.total_duration)
                .max()
                .unwrap_or(0);
            if end != 0 {
                md.duration = end;
                md.duration_unknown = false;
                let millis = crate::media::rescale_time(end, md.timescale, 1000);
                let millis = crate::media::frame_ticks(millis);
                for t in &mut md.tracks {
                    t.media_info.duration = end;
                    t.media_info.full_duration = end;
                    t.media_info.duration_millis = millis;
                }
            }
        }
        late_us
    }
}

pub(super) fn metadata_parts(
    data: &[u8],
    layout: &super::reader::FileLayout,
    mut limit: u64,
) -> Result<Vec<Vec<u8>>, Error> {
    use super::reader::*;
    let mut parts = vec![vec![]; SECTION_COUNT];
    for sp in &layout.positions {
        let want = [super::ID_INFO, super::ID_TRACKS, super::ID_CUES][sp.index];
        let (payload, _) = section_data(data, sp.pos, want, limit)?;
        parts[sp.index] = payload.to_vec();
        limit -= payload.len() as u64;
    }
    parts[SECTION_LAYOUT].extend_from_slice(&layout.position_reference.to_le_bytes());
    parts[SECTION_LAYOUT].extend_from_slice(&layout.segment_size.to_le_bytes());
    Ok(parts)
}
pub(super) fn parse_frame_window(
    window: &[u8],
    md: &mut BaseMetadata,
    window_base: u64,
) -> Result<(), Error> {
    parse_frame_window_in(window, md, window_base, None)
}
/// `parse_frame_window` with the whole file at hand (`file`): a window that
/// starts past the first cue reads its end key's lead from it (see
/// `trim_open_gop_tail`).
pub(super) fn parse_frame_window_in(
    window: &[u8],
    md: &mut BaseMetadata,
    window_base: u64,
    file: Option<&[u8]>,
) -> Result<(), Error> {
    let mut parser = FrameParser::new(md);
    parser.buf_base = window_base;
    parser.to_end = reaches_end(&md.layout, window_base + window.len() as u64);
    parser.parse_cluster_elements(window)?;
    if let Some(data) = file {
        parser.peek_end_lead(md, data, 0, None)?;
    }
    parser.finish_tracks(&md.default_durs);
    parser.apply_to(md);
    for track in &mut md.tracks {
        super::dts_derive::derive_dts_in_window(track, window, window_base);
    }
    Ok(())
}

/// The size of a read past the bytes at hand (`Peek`): enough for the
/// headers of a few leading pictures of a 1080p stream at once.
const PEEK_READ: usize = 64 << 10;
/// The source reads `peek_key_lead` makes at most. A walk that needs more is
/// refused: its lead would not be the one the next window measures.
const PEEK_MAX_READS: u32 = 16;

fn peek_bad(s: &str) -> Error {
    frame_bad(&format!("mkv end key peek: {s}"))
}

/// Reads for `peek_key_lead`: from the bytes at hand (`window` at
/// `window_off`) when they hold the range, else from the source (`r`), in
/// reads of `PEEK_READ` bytes. Only source reads count against
/// `PEEK_MAX_READS`. Nothing is read past the Segment (`end`).
struct Peek<'a, 'r> {
    window: &'a [u8],
    window_off: u64,
    r: Option<&'r mut dyn super::window_stream::WindowReader>,
    buf: Vec<u8>,
    off: u64,
    reads: u32,
    end: u64,
    /// A read needed the source and there is none.
    no_source: bool,
}
impl<'a, 'r> Peek<'a, 'r> {
    fn new(
        md: &BaseMetadata,
        window: &'a [u8],
        window_off: u64,
        r: Option<&'r mut dyn super::window_stream::WindowReader>,
    ) -> Self {
        let layout = &md.layout;
        Self {
            window,
            window_off,
            r,
            buf: Vec::new(),
            off: 0,
            reads: 0,
            end: layout
                .position_reference
                .saturating_add(layout.segment_size),
            no_source: false,
        }
    }
    /// `n` bytes at `off`. `Ok(None)` past the Segment or the file's end, or
    /// with no source (`no_source`); a source error is an error.
    fn get(&mut self, off: u64, n: usize) -> Result<Option<&[u8]>, Error> {
        let Some(end) = off.checked_add(n as u64).filter(|&e| e <= self.end) else {
            return Ok(None);
        };
        let held = |at: u64, len: usize| off >= at && end <= at + len as u64;
        if held(self.window_off, self.window.len()) {
            let rel = (off - self.window_off) as usize;
            return Ok(Some(&self.window[rel..rel + n]));
        }
        if !held(self.off, self.buf.len()) {
            let Some(r) = self.r.as_mut() else {
                self.no_source = true;
                return Ok(None);
            };
            if self.reads >= PEEK_MAX_READS {
                return Err(peek_bad("the leading pictures are past the read budget"));
            }
            self.reads += 1;
            let len = (PEEK_READ.max(n) as u64).min(self.end - off) as usize;
            self.buf.resize(len, 0);
            let got = r.read_small(&mut self.buf, off)?;
            self.buf.truncate(got);
            self.off = off;
            if got < n {
                return Ok(None);
            }
        }
        let rel = (off - self.off) as usize;
        Ok(Some(&self.buf[rel..rel + n]))
    }
    /// The element header at `pos` (before `end`): its ID, payload start and
    /// size (`None` for an unknown size). `Ok(None)` as `get`.
    fn header(&mut self, pos: u64, end: u64) -> Result<Option<(u32, u64, Option<u64>)>, Error> {
        let Some(want) = end.checked_sub(pos).filter(|&w| w > 0) else {
            return Ok(None);
        };
        let Some(b) = self.get(pos, want.min(12) as usize)? else {
            return Ok(None);
        };
        let mut c = crate::ebml::Cursor::over(b);
        let (id, _) = c.read_id()?;
        let at = c.pos;
        let (val, n) = c.read_num(8, true)?;
        let size = (!crate::ebml::is_unknown_size(val, n)).then_some(val);
        Ok(Some((id, pos + (at + n) as u64, size)))
    }
}

/// The lead of track `track`'s key frame at `key` (cluster ticks), whose block
/// ends at `after`, read from the block headers that follow it in the file
/// (the payloads are skipped) by the rule the next window measures it with
/// (`LeadWalk`). A window that ends on that key holds none of its leading
/// pictures (HEVC RASL, H.264 open-GOP B frames). The Segment's or the file's
/// end ends the walk, as it ends the next window. `Ok(None)` only when the
/// bytes past the window are not at hand (no source): the caller estimates
/// the lead. A source error, a broken element or a walk past `PEEK_MAX_READS`
/// is an error.
fn peek_key_lead(
    p: &mut Peek<'_, '_>,
    after: BlockEnd,
    track: u64,
    key: u64,
) -> Result<Option<u64>, Error> {
    use super::{ID_BLOCK, ID_BLOCK_GROUP, ID_CLUSTER, ID_CLUSTER_TIMECODE, ID_SIMPLE_BLOCK};
    let segment_end = p.end;
    let mut walk = LeadWalk::new(key);
    let mut at = after.next;
    let mut end = after.cluster_end.min(segment_end);
    let mut cluster_tc = Some(after.cluster_tc);
    // As the window parse, the walk crosses clusters and skips the other
    // top-level elements; `LeadWalk` or the Segment's end stops it.
    'clusters: loop {
        while at < end {
            let Some((id, body, size)) = p.header(at, end)? else {
                break 'clusters;
            };
            let size = size.ok_or_else(|| peek_bad("an element of unknown size"))?;
            let mut block = None;
            match id {
                ID_CLUSTER_TIMECODE if size <= 8 => {
                    let Some(b) = p.get(body, size as usize)? else {
                        break 'clusters;
                    };
                    cluster_tc = Some(b.iter().fold(0u64, |v, x| v << 8 | *x as u64));
                }
                ID_SIMPLE_BLOCK => block = Some(body),
                ID_BLOCK_GROUP => {
                    let group_end = body.saturating_add(size).min(end);
                    let mut g = body;
                    while g < group_end {
                        let Some((id, inner, size)) = p.header(g, group_end)? else {
                            break 'clusters;
                        };
                        if id == ID_BLOCK {
                            block = Some(inner);
                            break;
                        }
                        let size = size.ok_or_else(|| peek_bad("an element of unknown size"))?;
                        g = inner.saturating_add(size);
                    }
                }
                _ => {}
            }
            if let Some(b) = block {
                let Some(h) = p.get(b, end.saturating_sub(b).min(11) as usize)? else {
                    break 'clusters;
                };
                let mut c = crate::ebml::Cursor::over(h);
                let (number, _) = c.read_num(8, true)?;
                let (Some(&hi), Some(&lo)) = (h.get(c.pos), h.get(c.pos + 1)) else {
                    return Err(peek_bad("a block header is cut short"));
                };
                if number == track {
                    let rel = i16::from_be_bytes([hi, lo]) as i64;
                    let tc = cluster_tc
                        .and_then(|t| t.checked_add_signed(rel))
                        .ok_or_else(|| peek_bad("a block time is out of range"))?;
                    if !walk.next(tc) {
                        break 'clusters;
                    }
                }
            }
            at = body.saturating_add(size);
        }
        // The next cluster.
        at = end;
        loop {
            let Some((id, payload, size)) = p.header(at, segment_end)? else {
                break 'clusters;
            };
            if id == ID_CLUSTER {
                at = payload;
                end = size.map_or(segment_end, |s| payload.saturating_add(s).min(segment_end));
                cluster_tc = None;
                break;
            }
            let size = size.ok_or_else(|| peek_bad("an element of unknown size"))?;
            at = payload.saturating_add(size);
        }
    }
    Ok((!p.no_source).then(|| walk.lead()))
}

/// Whether a window starts later in the file than the whole-file parse: its
/// start time is past the first cue's time (`get_read_frames_request` sets a
/// window from the file's start to exactly that time). Never for a file
/// without cues (every window is then the whole segment).
fn window_starts_late(md: &BaseMetadata) -> bool {
    md.cues
        .iter()
        .find(|c| !is_subtitle_track(md, c.track))
        .is_some_and(|first| md.start_time > first.time)
}
/// The timeline origin `shift_tracks` must use for a window that starts later
/// in the file (`window_starts_late`): the first cue's time in each track's
/// ticks, so the constant that keeps timestamps non-negative is the one the
/// whole-file parse computes (from its first frames, which sit at the first
/// cue) and not one from the window's own, later, first frames. `None` (each
/// track's own first frame) for any other window.
fn window_origin(md: &BaseMetadata) -> Option<Vec<u64>> {
    if !window_starts_late(md) {
        return None;
    }
    let first = md.cues.iter().find(|c| !is_subtitle_track(md, c.track))?;
    Some(
        md.tracks
            .iter()
            .map(|t| crate::media::rescale_time(first.time, md.timescale, t.media_info.timescale))
            .collect(),
    )
}
pub(super) fn parse_all_impl(
    data: &[u8],
    params: &crate::media::ParseParams,
    src: &super::reader::SourceTags,
) -> Result<BaseMetadata, Error> {
    use crate::media;
    let layout = super::reader::get_file_layout(data)?;
    let parts = metadata_parts(data, &layout, u64::MAX)?;
    let mut md = super::reader::parse_metadata(params, &parts, src)?;
    md.layout = layout;
    if let Some(range) = params.range {
        let scale = if range.timescale == 0 {
            1000
        } else {
            range.timescale
        };
        md.start_time = media::rescale_time(range.start, scale, md.timescale);
        md.end_time = media::rescale_time(range.end, scale, md.timescale);
    } else {
        md.start_time = 0;
        md.end_time = md.duration;
    }
    md.max_frame_count = if params.max_frame_count == 0 {
        u32::MAX
    } else {
        params.max_frame_count
    };
    let req = get_read_frames_request(&md, md.start_time, md.end_time)?;
    if !req.has_frames {
        return Ok(md);
    }
    md.start_time = req.start_time;
    md.end_time = req.end_time;
    md.read_offset = req.offset;
    if req.offset >= data.len() as u64 {
        return Err(frame_bad("mkv frame window beyond buffer"));
    }
    let size = req.size.min(data.len() as u64 - req.offset);
    let window = &data[req.offset as usize..(req.offset + size) as usize];
    parse_frame_window_in(window, &mut md, req.offset, Some(data))?;
    md.frame_window = window.to_vec();
    Ok(md)
}
pub fn parse_all(
    data: &[u8],
    params: &crate::media::ParseParams,
) -> Result<Vec<crate::media::Track>, Error> {
    Ok(parse_all_impl(data, params, &super::reader::SourceTags::default())?.tracks)
}

#[cfg(test)]
mod golden_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    fn corpus() -> std::path::PathBuf {
        std::env::var_os("VOD_TEST_CORPUS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/files")
            })
    }
    fn params() -> crate::media::ParseParams {
        crate::media::ParseParams {
            codecs_mask: u64::MAX,
            ..Default::default()
        }
    }
    // TestLastFrameDurationD1 and TestCuesLessAccepted from mkv_test.go.
    #[test]
    fn last_frame_duration_d1() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/mkv-frames");
        for name in ["avc_aac.mkv", "vp9_opus.mkv", "avc_flac.mkv"] {
            let data = std::fs::read(corpus().join(name)).unwrap();
            let g: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join(format!("{name}.json"))).unwrap())
                    .unwrap();
            let tracks = parse_all(&data, &params()).unwrap();
            for (track, want) in tracks.iter().zip(g["tracks"].as_array().unwrap()) {
                let frames = &track.frames;
                let expected = want["frames"].as_array().unwrap();
                let got_last = frames.last().unwrap().duration as i64;
                let want_last = expected.last().unwrap()["duration"].as_i64().unwrap();
                let one_frame = expected[expected.len() - 2]["duration"].as_i64().unwrap();
                assert!((got_last - want_last).abs() <= one_frame);
                assert_ne!(got_last, 990);
                let total: u64 = frames.iter().map(|f| f.duration as u64).sum();
                assert!(
                    (total as i64 - want["total_duration"].as_i64().unwrap()).abs() <= one_frame
                );
            }
        }
    }
    #[test]
    fn cues_less_accepted() {
        let data = std::fs::read(corpus().join("avc_aac_nocues.mkv")).unwrap();
        let md = parse_all_impl(
            &data,
            &params(),
            &super::super::reader::SourceTags::default(),
        )
        .unwrap();
        assert!(!md.tracks.is_empty());
        assert_ne!(md.duration, 0);
    }
    // TestGoldens from internal/mkv/mkv_test.go.
    #[test]
    fn ffprobe_goldens() {
        let corpus = std::env::var_os("VOD_TEST_CORPUS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/files")
            });
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/mkv-frames");
        for name in ["avc_aac.mkv", "vp9_opus.mkv", "avc_flac.mkv"] {
            let data = std::fs::read(corpus.join(name)).unwrap();
            let g: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join(format!("{name}.json"))).unwrap())
                    .unwrap();
            assert_eq!(g["source"], "ffprobe");
            assert_eq!(
                format!("{:x}", Sha256::digest(&data)),
                g["input_sha256"].as_str().unwrap()
            );
            let tracks = parse_all(
                &data,
                &crate::media::ParseParams {
                    codecs_mask: u64::MAX,
                    ..Default::default()
                },
            )
            .unwrap();
            let expected = g["tracks"].as_array().unwrap();
            assert_eq!(tracks.len(), expected.len(), "{name}");
            for (i, (track, want)) in tracks.iter().zip(expected).enumerate() {
                let mt = if want["media_type"] == "video" {
                    crate::media::MediaType::Video
                } else {
                    crate::media::MediaType::Audio
                };
                assert_eq!(track.media_info.media_type, mt);
                assert_eq!(track.media_info.timescale, 1000);
                let frames = want["frames"].as_array().unwrap();
                assert_eq!(
                    track.frames.len() as u64,
                    want["packet_count"].as_u64().unwrap(),
                    "{name} track {i}"
                );
                let mut keys = 0u64;
                for (j, (f, w)) in track.frames.iter().zip(frames).enumerate() {
                    assert_eq!(
                        f.size as u64,
                        w["size"].as_u64().unwrap(),
                        "{name} track {i} frame {j}"
                    );
                    assert_eq!(
                        f.key_frame as u64,
                        w["key"].as_u64().unwrap(),
                        "{name} track {i} frame {j}"
                    );
                    assert_eq!(
                        f.pts_delay as u64,
                        w["pts_delay"].as_u64().unwrap(),
                        "{name} track {i} frame {j}"
                    );
                    let d = w["duration"].as_u64().unwrap();
                    if j + 1 == track.frames.len() && f.duration as u64 != d {
                        assert!(!(f.duration as u64 > d * 2 && f.duration as u64 > 10 * (d + 1)));
                    } else {
                        assert_eq!(f.duration as u64, d, "{name} track {i} frame {j}");
                    }
                    if f.key_frame != 0 {
                        keys += 1;
                    }
                }
                assert_eq!(keys, want["key_frames"].as_u64().unwrap());
            }
        }
    }
}
