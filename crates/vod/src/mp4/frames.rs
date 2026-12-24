//! Sample-table validation and frame parsing from internal/mp4/frames.go.
use super::atoms::*;
use crate::{error::Error, media};

fn validate_table(p: &[u8], label: &str, size: u64, nonzero: bool) -> Result<u32, Error> {
    if p.len() < 8 {
        return Err(bad_data!("{}: atom size {} too small", label, p.len()));
    }
    let n = be32(&p[4..8]);
    if nonzero && n == 0 {
        return Err(bad_data!("{}: zero entries", label));
    }
    if n as u64 >= (i32::MAX as u64 - 8) / size {
        return Err(bad_data!("{}: number of entries {} too big", label, n));
    }
    if (p.len() as u64) < 8 + n as u64 * size {
        return Err(bad_data!(
            "{}: atom size {} too small to hold {} entries",
            label,
            p.len(),
            n
        ));
    }
    Ok(n)
}
// port of mp4_parser_validate_stts_data (vod/mp4/mp4_parser_base.c:141)
pub(super) fn validate_stts(p: &[u8]) -> Result<u32, Error> {
    validate_table(p, "validate_stts_data", 8, false)
}
// port of mp4_parser_validate_stss_atom (vod/mp4/mp4_parser_base.c:172)
pub(super) fn validate_stss(p: &[u8]) -> Result<u32, Error> {
    validate_table(p, "validate_stss_atom", 4, false)
}
// port of mp4_parser_validate_ctts_atom (vod/mp4/mp4_parser_base.c:205)
pub(super) fn validate_ctts(p: &[u8]) -> Result<u32, Error> {
    validate_table(p, "validate_ctts_atom", 8, true)
}
// port of mp4_parser_validate_stsc_atom (vod/mp4/mp4_parser_base.c:245)
pub(super) fn validate_stsc(p: &[u8]) -> Result<u32, Error> {
    validate_table(p, "validate_stsc_atom", 12, true)
}

#[derive(Default)]
pub(super) struct StszField {
    pub uniform: u32,
    pub bits: u32,
    pub entries: u32,
}
// port of mp4_parser_validate_stsz_atom (vod/mp4/mp4_parser_base.c:285)
pub(super) fn validate_stsz(name: &str, p: &[u8], last_frame: u32) -> Result<StszField, Error> {
    let mut f = StszField::default();
    if p.len() < 12 {
        return Err(bad_data!(
            "validate_stsz_atom: atom size {} too small",
            p.len()
        ));
    }
    if name == "stz2" {
        f.bits = p[11] as u32;
        if f.bits == 0 {
            return Err(bad_data!("validate_stsz_atom: field size is zero"));
        }
    } else {
        f.uniform = be32(&p[4..8]);
        if f.uniform != 0 {
            if f.uniform > media::MAX_FRAME_SIZE {
                return Err(bad_data!(
                    "validate_stsz_atom: uniform size {} is too big",
                    f.uniform
                ));
            }
            f.entries = be32(&p[8..12]);
            return Ok(f);
        }
        f.bits = 32;
    }
    f.entries = be32(&p[8..12]);
    if f.entries < last_frame {
        return Err(bad_data!(
            "validate_stsz_atom: number of entries {} smaller than last frame {}",
            f.entries,
            last_frame
        ));
    }
    if f.entries as u64 >= i32::MAX as u64 / f.bits as u64 {
        return Err(bad_data!(
            "validate_stsz_atom: number of entries {} too big for size {} bits",
            f.entries,
            f.bits
        ));
    }
    if (p.len() as u64) < 12 + f.entries as u64 * f.bits as u64 / 8 {
        return Err(bad_data!(
            "validate_stsz_atom: atom size {} too small to hold {} entries of {} bits",
            p.len(),
            f.entries,
            f.bits
        ));
    }
    Ok(f)
}
// port of mp4_parser_validate_stco_data (vod/mp4/mp4_parser_base.c:359)
pub(super) fn validate_stco(name: &str, p: &[u8], last_chunk: u32) -> Result<(u32, usize), Error> {
    if p.len() < 8 {
        return Err(bad_data!(
            "validate_stco_data: atom size {} too small",
            p.len()
        ));
    }
    let n = be32(&p[4..8]);
    if n < last_chunk {
        return Err(bad_data!(
            "validate_stco_data: number of entries {} smaller than last chunk {}",
            n,
            last_chunk
        ));
    }
    let size = if name == "co64" { 8 } else { 4 };
    if n as u64 >= (i32::MAX as u64 - 8) / size as u64 {
        return Err(bad_data!(
            "validate_stco_data: number of entries {} too big",
            n
        ));
    }
    if (p.len() as u64) < 8 + n as u64 * size as u64 {
        return Err(bad_data!(
            "validate_stco_data: atom size {} too small to hold {} entries",
            p.len(),
            n
        ));
    }
    Ok((n, size))
}

// port of mp4_parser_find_stss_entry (vod/mp4/mp4_parser_base.c:484)
fn find_stss_entry(frame_index: u32, first: &[u8], entries: u32) -> u32 {
    let target = frame_index.saturating_add(1);
    let mut left = 0i64;
    let mut right = entries as i64 - 1;
    while left <= right {
        let mid = (left + right) / 2;
        let off = mid as usize * 4;
        let v = be32(&first[off..off + 4]);
        if v < target {
            left = mid + 1;
        } else if v > target {
            right = mid - 1;
        } else {
            return mid as u32;
        }
    }
    left as u32
}

/// The frame index of the stss entry at `entry`. An entry of 0 names no frame:
/// it is the last index, which no table reaches.
fn stss_frame(entry: &[u8]) -> u32 {
    be32(entry).wrapping_sub(1)
}

/// The number of frames that an stts table describes, and their ticks.
pub(super) fn stts_totals(payload: &[u8], entries: u32) -> (u64, u128) {
    (0..entries).fold((0, 0), |(frames, ticks), i| {
        let (count, dur) = stts_entry(payload, i);
        (frames + count as u64, ticks + count as u128 * dur as u128)
    })
}

fn stts_entry(payload: &[u8], i: u32) -> (u32, u32) {
    let off = 8 + i as usize * 8;
    (
        be32(&payload[off..off + 4]),
        be32(&payload[off + 4..off + 8]),
    )
}

fn parse_saiz_senc(moov: &[u8], saiz: &AtomInfo, senc: &AtomInfo) -> Result<(), Error> {
    if (!saiz.present() || saiz.payload(moov).is_empty())
        && (!senc.present() || senc.payload(moov).is_empty())
    {
        return Ok(());
    }
    Err(media::ERR_PROTECTED.clone())
}

// port of mp4_parser_compare_tracks (vod/mp4/mp4_parser.c:3176)
fn align_tracks(tracks: &mut [super::tracks::TrackMeta]) {
    tracks.sort_by_key(|t| (t.info.media_type, t.track_index));
}

fn subtitle_blocks_from_frames(
    frames: &[media::Frame],
    first_offset: u64,
    timescale: u32,
) -> (Vec<media::SubtitleBlock>, bool) {
    let truncated = frames.len() > 20000;
    let mut dts = first_offset;
    let mut blocks = Vec::with_capacity(frames.len().min(20000));
    for f in frames.iter().take(20000) {
        let pts = dts + f.pts_delay as u64;
        let ms = |ticks| media::frame_ticks(media::rescale_time(ticks, timescale, 1000));
        blocks.push(media::SubtitleBlock {
            offset: f.offset,
            size: f.size,
            start_ms: ms(pts),
            duration_ms: ms(f.duration as u64),
        });
        dts += f.duration as u64;
    }
    (blocks, truncated)
}

fn raw_stsd(tm: &super::tracks::TrackMeta, moov: &[u8], parse_type: u32) -> Vec<u8> {
    if parse_type & media::PARSE_FLAG_SAVE_RAW_ATOMS == 0 || !tm.trak.stsd.present() {
        return Vec::new();
    }
    let raw = tm.trak.stsd.raw(moov);
    if tm.info.media_type == media::MediaType::Audio && !iso_audio_sample_entry(raw) {
        return Vec::new();
    }
    // The track is served under another entry name (`hevc_entry`), so its entry
    // is written anew.
    if tm.info.codec_id == media::CodecId::HEVC
        && raw.get(20..24) != Some(&tm.info.format.to_le_bytes())
    {
        return Vec::new();
    }
    if tm.info.media_type == media::MediaType::Video {
        return without_quicktime_terminators(raw);
    }
    raw.to_vec()
}

/// A QuickTime video sample entry can end with a 32-bit 0 after its boxes. In
/// an ISO file that is a box of size 0, and Chrome refuses the init segment.
fn without_quicktime_terminators(stsd: &[u8]) -> Vec<u8> {
    const ENTRIES: usize = 16;
    const BOXES: usize = 86;
    const TERMINATOR: usize = 4;
    let mut out = stsd[..ENTRIES.min(stsd.len())].to_vec();
    let mut at = out.len();
    while at + BOXES <= stsd.len() {
        let size = be32(&stsd[at..]) as usize;
        let Some(entry) = stsd.get(at..at + size).filter(|e| e.len() >= BOXES) else {
            break;
        };
        let mut end = BOXES;
        while end + 8 <= size {
            match be32(&entry[end..]) as usize {
                n if n >= 8 && n <= size - end => end += n,
                _ => break,
            }
        }
        if entry[end..] != [0; TERMINATOR] {
            end = size;
        }
        out.extend((end as u32).to_be_bytes());
        out.extend(&entry[4..end]);
        at += size;
    }
    out.extend(&stsd[at..]);
    let size = out.len() as u32;
    out[..4].copy_from_slice(&size.to_be_bytes());
    out
}

fn iso_audio_sample_entry(stsd: &[u8]) -> bool {
    const ENTRY_START: usize = 16;
    const MIN_ENTRY: usize = 36;
    if stsd.len() < ENTRY_START + MIN_ENTRY {
        return false;
    }
    let size = be32(&stsd[ENTRY_START..]) as usize;
    if size < MIN_ENTRY || size > stsd.len() - ENTRY_START {
        return false;
    }
    let entry = &stsd[ENTRY_START..ENTRY_START + size];
    if be16(&entry[16..18]) != 0 {
        return false;
    }
    let mut off = 36;
    while off + 8 <= entry.len() {
        let size = be32(&entry[off..]) as usize;
        if size < 8 || size > entry.len() - off {
            break;
        }
        if &entry[off + 4..off + 8] == b"wave" {
            return false;
        }
        off += size;
    }
    true
}

#[derive(Default)]
struct FramesCtx {
    info: media::MediaInfo,
    /// What the tracks before this one left of the limit.
    max_frame_count: u32,
    clip_from_ms: u32,
    clip_to_ms: u32,
    mvhd_timescale: u32,
    rng: media::Range,
    clip_from: u64,
    stss_pos: Vec<u8>,
    stss_entries: u32,
    /// The first frame to output when an edit list cuts this track (see
    /// `first_kept_frame`).
    start_frame: Option<u32>,
    /// How much earlier ffmpeg's timeline puts the cut track than ours (see
    /// `first_kept_frame`), in the track's ticks.
    ffmpeg_skew: u64,
    clip_to: u32,
    first_time_offset: u64,
    clip_from_frame_offset: i32,
    total_duration: u64,
    first_frame: u32,
    last_frame: u32,
    stss_start_index: u32,
    dts_shift: u32,
    frames: Vec<media::Frame>,
    key_frame_count: u32,
    first_chunk_frame_index: u32,
    first_frame_chunk_offset: u64,
    chunk_equals_sample: bool,
    total_size: u64,
    max_frames_size: u64,
}

/// How far a ctts offset is below 0.
fn negative_offset(offset: i32) -> u32 {
    if offset < 0 {
        offset.unsigned_abs()
    } else {
        0
    }
}

/// A ctts offset raised by the largest [`negative_offset`] of its table. The
/// offset is signed, in two's complement, so the sum wraps to its true value.
fn raised(offset: u32, shift: u32) -> u32 {
    offset.wrapping_add(shift)
}

// port of mp4_parser_parse_ctts_atom (vod/mp4/mp4_parser.c:1216)
fn parse_ctts(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.is_empty() {
        return Ok(());
    }
    let entries = validate_ctts(p)?;
    let offset = |i: u32| -> i32 { be32(&p[12 + i as usize * 8..16 + i as usize * 8]) as i32 };
    let count = |i: u32| -> u32 { be32(&p[8 + i as usize * 8..12 + i as usize * 8]) };
    let mut cur = 0;
    let mut sample_duration = offset(0);
    let mut shift = negative_offset(sample_duration);
    let mut sample_count = count(0);
    let first_frame = c.first_frame as u64;
    let mut frame_index = 0u64;
    while first_frame >= frame_index + sample_count as u64 {
        frame_index += sample_count as u64;
        cur += 1;
        if cur >= entries {
            return Ok(());
        }
        sample_duration = offset(cur);
        shift = shift.max(negative_offset(sample_duration));
        sample_count = count(cur);
    }
    sample_count -= (first_frame - frame_index) as u32;
    let mut pos = 0usize;
    loop {
        let limit = pos
            .saturating_add(sample_count as usize)
            .min(c.frames.len());
        while pos < limit {
            c.frames[pos].pts_delay = sample_duration as u32;
            pos += 1;
        }
        if pos >= c.frames.len() {
            break;
        }
        cur += 1;
        if cur >= entries {
            break;
        }
        sample_duration = offset(cur);
        shift = shift.max(negative_offset(sample_duration));
        sample_count = count(cur);
    }
    c.dts_shift = shift;
    if c.info.media_type == media::MediaType::Video {
        c.info
            .video
            .get_or_insert_with(Default::default)
            .initial_pts_delay = raised(be32(&p[12..16]), shift);
    }
    Ok(())
}

// port of mp4_parser_parse_ctts_atom_initial_pts_delay (vod/mp4/mp4_parser.c:1166)
fn parse_ctts_initial(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.is_empty() || c.info.media_type != media::MediaType::Video {
        return Ok(());
    }
    let entries = validate_ctts(p)?.min(100);
    let mut shift = 0u32;
    for i in 0..entries as usize {
        shift = shift.max(negative_offset(be32(&p[12 + i * 8..16 + i * 8]) as i32));
    }
    c.info
        .video
        .get_or_insert_with(Default::default)
        .initial_pts_delay = raised(be32(&p[12..16]), shift);
    Ok(())
}

// port of mp4_parser_parse_stss_atom (vod/mp4/mp4_parser.c:1903)
fn parse_stss(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    if !a.present() || p.is_empty() {
        for frame in &mut c.frames {
            frame.key_frame = 1;
        }
        c.key_frame_count = c.frames.len() as u32;
        return Ok(());
    }
    let entries = validate_stss(p)?;
    for frame in &mut c.frames {
        frame.key_frame = 0;
    }
    let mut start = c.stss_start_index;
    if start == 0 && c.first_frame > 0 {
        start = find_stss_entry(c.first_frame, &p[8..], entries);
    }
    for i in start as usize..entries as usize {
        let frame_index = stss_frame(&p[8 + i * 4..]);
        if frame_index < c.first_frame {
            return Err(bad_data!("stss frame indexes are not strictly ascending"));
        }
        if frame_index >= c.last_frame {
            break;
        }
        let frame = &mut c.frames[(frame_index - c.first_frame) as usize];
        if frame.key_frame == 0 {
            frame.key_frame = 1;
            c.key_frame_count += 1;
        }
    }
    Ok(())
}

// port of mp4_parser_parse_stsz_atom (vod/mp4/mp4_parser.c:1809)
fn parse_stsz(name: &str, moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    let f = validate_stsz(name, p, c.last_frame)?;
    let first_in_chunk = c.first_frame - c.first_chunk_frame_index;
    if f.uniform != 0 {
        c.first_frame_chunk_offset = first_in_chunk as u64 * f.uniform as u64;
        for frame in &mut c.frames {
            frame.size = f.uniform;
        }
        c.total_size += f.uniform as u64 * c.frames.len() as u64;
    } else {
        let width = match f.bits {
            32 => 4,
            16 => 2,
            8 => 1,
            _ => return Err(bad_data!("stsz unsupported field size {}", f.bits)),
        };
        let mut pos = 12 + c.first_chunk_frame_index as usize * width;
        let read = |pos: usize| -> u32 {
            match width {
                4 => be32(&p[pos..pos + 4]),
                2 => be16(&p[pos..pos + 2]) as u32,
                _ => p[pos] as u32,
            }
        };
        for _ in 0..first_in_chunk {
            c.first_frame_chunk_offset += read(pos) as u64;
            pos += width;
        }
        for frame in &mut c.frames {
            let size = read(pos);
            pos += width;
            if width == 4 && size > media::MAX_FRAME_SIZE {
                return Err(bad_data!("stsz frame size {} too big", size));
            }
            c.total_size += size as u64;
            frame.size = size;
        }
    }
    if c.total_size > c.max_frames_size {
        return Err(bad_data!(
            "stsz total frames size {} exceeds the limit {}",
            c.total_size,
            c.max_frames_size
        ));
    }
    Ok(())
}

// port of mp4_parser_parse_stsz_atom_total_size_estimate_only (vod/mp4/mp4_parser.c:1740)
fn stsz_total_estimate(
    name: &str,
    moov: &[u8],
    a: &AtomInfo,
    c: &mut FramesCtx,
) -> Result<(), Error> {
    let p = a.payload(moov);
    let f = validate_stsz(name, p, c.last_frame)?;
    if f.uniform != 0 {
        c.total_size = f.entries as u64 * f.uniform as u64;
        return Ok(());
    }
    let count = f.entries.min(100000);
    let width = match f.bits {
        32 => 4,
        16 => 2,
        8 => 1,
        _ => return Err(bad_data!("stsz estimate unsupported field size {}", f.bits)),
    };
    for i in 0..count as usize {
        let pos = 12 + i * width;
        let size = match width {
            4 => be32(&p[pos..pos + 4]),
            2 => be16(&p[pos..pos + 2]) as u32,
            _ => p[pos] as u32,
        };
        c.total_size += size as u64;
    }
    if count != f.entries {
        // A frame has 32 bits for its size and the table for its count.
        c.total_size = (c.total_size as u128 * f.entries as u128 / count as u128) as u64;
    }
    Ok(())
}

// port of mp4_parser_parse_stco_atom (vod/mp4/mp4_parser.c:1327)
fn parse_stco(name: &str, moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    let (entries, size) = validate_stco(name, p, 0)?;
    if c.frames.is_empty() {
        return Ok(());
    }
    let chunk_off = |i: u32| -> Result<u64, Error> {
        let pos = 8 + i as usize * size;
        if size != 8 {
            return Ok(be32(&p[pos..pos + 4]) as u64);
        }
        match be64(&p[pos..pos + 8]) {
            off if off > i64::MAX as u64 => Err(bad_data!("co64 chunk offset {} too big", off)),
            off => Ok(off),
        }
    };
    if c.chunk_equals_sample {
        if entries < c.last_frame {
            return Err(bad_data!(
                "stco number of entries {} smaller than last frame {}",
                entries,
                c.last_frame
            ));
        }
        for (i, frame) in c.frames.iter_mut().enumerate() {
            frame.offset = chunk_off(c.first_frame + i as u32)?;
        }
        return Ok(());
    }
    let last_chunk = c.frames.last().unwrap().key_frame;
    if last_chunk >= entries {
        return Err(bad_data!(
            "stco number of entries {} smaller than last chunk {}",
            entries,
            last_chunk
        ));
    }
    let mut cur_chunk = c.frames[0].key_frame;
    let mut file_off = chunk_off(cur_chunk)? + c.first_frame_chunk_offset;
    for frame in &mut c.frames {
        if frame.key_frame != cur_chunk {
            cur_chunk = frame.key_frame;
            file_off = chunk_off(cur_chunk)?;
        }
        frame.offset = file_off;
        file_off += frame.size as u64;
    }
    Ok(())
}

// port of mp4_parser_parse_stsc_atom (vod/mp4/mp4_parser.c:1428)
fn parse_stsc(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    let entries = validate_stsc(p)?;
    if entries == 1 && p.len() >= 16 && &p[8..16] == b"\0\0\0\x01\0\0\0\x01" {
        c.chunk_equals_sample = true;
        c.first_chunk_frame_index = 0;
        return Ok(());
    }
    let get = |i: u32| {
        let o = 8 + i as usize * 12;
        (be32(&p[o..o + 4]), be32(&p[o + 4..o + 8]))
    };
    let (mut next_chunk, _) = get(0);
    if next_chunk != 1 {
        return Err(bad_data!("stsc first chunk index is not 1"));
    }
    let mut frame_index = 0u32;
    let mut cur = 0u32;
    if frame_index < c.first_frame {
        while cur + 1 < entries {
            let cur_chunk = next_chunk;
            next_chunk = get(cur + 1).0;
            if next_chunk <= cur_chunk {
                return Err(bad_data!(
                    "stsc chunk index {} is smaller than the previous index {} (1)",
                    next_chunk,
                    cur_chunk
                ));
            }
            let samples = get(cur).1;
            if samples == 0 {
                return Err(bad_data!("stsc invalid samples per chunk {}", samples));
            }
            let entry_samples = (next_chunk - cur_chunk) as u64 * samples as u64;
            if entry_samples > u32::MAX as u64 - frame_index as u64 {
                return Err(bad_data!(
                    "stsc number of samples per entry {} is too big",
                    entry_samples
                ));
            }
            if frame_index + entry_samples as u32 > c.first_frame {
                next_chunk = cur_chunk;
                break;
            }
            frame_index += entry_samples as u32;
            cur += 1;
        }
    }
    let mut samples = get(cur).1;
    if samples == 0 {
        return Err(bad_data!("stsc samples per chunk is zero"));
    }
    // The first chunk after the ones of entry `cur`, which start at `cur_chunk`.
    let end_chunk = |cur: u32, cur_chunk: u32| -> Result<u32, Error> {
        let next_chunk = if cur + 1 < entries {
            get(cur + 1).0
        } else {
            u32::MAX
        };
        if next_chunk <= cur_chunk {
            return Err(bad_data!(
                "stsc chunk index {} is smaller than the previous index {} (2)",
                next_chunk,
                cur_chunk
            ));
        }
        Ok(next_chunk)
    };
    let mut cur_chunk = next_chunk;
    next_chunk = end_chunk(cur, cur_chunk)?;
    let skip = (c.first_frame - frame_index) / samples;
    if skip >= next_chunk - cur_chunk {
        return Err(bad_data!("stsc failed to find first frame chunk"));
    }
    cur_chunk += skip;
    frame_index += skip * samples;
    c.first_chunk_frame_index = frame_index;
    let mut cur_sample = samples - (c.first_frame - frame_index);
    let mut pos = 0usize;
    loop {
        let chunk_zero = cur_chunk - 1;
        while cur_sample > 0 {
            if pos >= c.frames.len() {
                return Ok(());
            }
            c.frames[pos].key_frame = chunk_zero;
            pos += 1;
            cur_sample -= 1;
        }
        cur_chunk += 1;
        if cur_chunk < next_chunk {
            cur_sample = samples;
            continue;
        }
        cur += 1;
        if cur >= entries {
            break;
        }
        samples = get(cur).1;
        if samples == 0 {
            return Err(bad_data!("stsc samples per chunk is zero"));
        }
        cur_chunk = next_chunk;
        next_chunk = end_chunk(cur, cur_chunk)?;
        cur_sample = samples;
    }
    Err(bad_data!(
        "stsc failed to get the chunk indexes for all frames"
    ))
}

// port of mp4_parser_parse_stts_atom_frame_duration_only (vod/mp4/mp4_parser.c:622)
fn parse_stts_duration_only(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    for i in 0..validate_stts(p)?.min(20) {
        let (_, dur) = stts_entry(p, i);
        if dur != 0 && (c.info.min_frame_duration == 0 || dur < c.info.min_frame_duration) {
            c.info.min_frame_duration = dur;
        }
    }
    if c.info.min_frame_duration == 0 {
        return Err(bad_data!("stts min frame duration is zero"));
    }
    Ok(())
}

/// An edit list that starts a track's media later than this cuts the track:
/// video starts at a key frame, audio at a sample, both at or after the
/// media_time. Up to it the media_time is a codec delay (B-frames, audio
/// priming) and only shifts the track's timestamps.
pub(super) const CUT_THRESHOLD_MS: u64 = 100;

/// The edit list's media_time of a track in its own ticks: the first
/// non-empty edit with a positive start and no empty edit before it. 0 when
/// the track has no such edit.
pub(super) fn edit_media_time(info: &media::MediaInfo) -> u64 {
    if info.empty_duration != 0 || info.start_time <= 0 {
        0
    } else {
        info.start_time as u64
    }
}

/// The first frame whose presentation time (dts plus its ctts offset) is at
/// or after `media_time` ticks. Video only counts key frames. None when no
/// frame qualifies.
///
/// The second value is how much earlier ffmpeg's timeline puts that frame than
/// ours. We place a presentation time `p` at `p - media_time`; ffmpeg starts its
/// timeline at the first frame of any kind that presents at or after
/// `media_time`, so it places `p` at `p - first_pts`. The difference,
/// `first_pts - media_time`, is under one frame, and only a transcode that
/// seeks its input by our timeline needs it.
fn first_kept_frame(
    moov: &[u8],
    trak: &TrakAtoms,
    video: bool,
    media_time: u64,
    max_frame_count: u32,
) -> Result<Option<(u32, u64)>, Error> {
    let sp = trak.stts.payload(moov);
    let entries = validate_stts(sp)?;
    // 12 bytes of stts can describe 2^32 frames, and each is a step here.
    let (frames, ticks) = stts_totals(sp, entries);
    if frames > max_frame_count as u64 || ticks > (1 << 62) {
        return Err(bad_data!(
            "stts with {} frames and {} ticks is over the limit of {} frames",
            frames,
            ticks,
            max_frame_count
        ));
    }
    let cp = if trak.ctts.present() {
        trak.ctts.payload(moov)
    } else {
        &[][..]
    };
    let centries = if cp.is_empty() { 0 } else { validate_ctts(cp)? };
    let c_count = |i: u32| be32(&cp[8 + i as usize * 8..12 + i as usize * 8]);
    let c_off = |i: u32| be32(&cp[12 + i as usize * 8..16 + i as usize * 8]) as i32 as i64;
    let keys = if video && trak.stss.present() {
        let p = trak.stss.payload(moov);
        let count = validate_stss(p)?;
        Some((&p[8..], count))
    } else {
        None
    };
    let (mut ci, mut c_left, mut off) = (0u32, 0u32, 0i64);
    if centries > 0 {
        c_left = c_count(0);
        off = c_off(0);
    }
    let mut ki = 0u32;
    let (mut dts, mut frame) = (0u64, 0u32);
    // The key frame found, and the earliest presentation time at or after
    // `media_time` seen so far.
    let mut kept: Option<(u32, u64)> = None;
    let mut first_pts = u64::MAX;
    for e in 0..entries {
        let (count, dur) = stts_entry(sp, e);
        for _ in 0..count {
            if let Some((f, key_pts)) = kept {
                // Nothing from here presents before the key frame.
                if dts >= key_pts {
                    return Ok(Some((f, first_pts.saturating_sub(media_time))));
                }
            }
            while centries > 0 && c_left == 0 && ci + 1 < centries {
                ci += 1;
                c_left = c_count(ci);
                off = c_off(ci);
            }
            c_left = c_left.saturating_sub(1);
            let key = match keys {
                None => true,
                Some((pos, n)) => {
                    while ki < n && stss_frame(&pos[ki as usize * 4..]) < frame {
                        ki += 1;
                    }
                    ki < n && stss_frame(&pos[ki as usize * 4..]) == frame
                }
            };
            let pts = dts as i64 + off;
            if pts >= media_time as i64 {
                first_pts = first_pts.min(pts as u64);
                if key && kept.is_none() {
                    kept = Some((frame, pts as u64));
                }
            }
            dts += dur as u64;
            frame += 1;
        }
    }
    Ok(kept.map(|(f, _)| (f, first_pts.saturating_sub(media_time))))
}

/// The frames of `dur` ticks from `accum` that start before `end`.
fn frames_until(end: u64, accum: u64, dur: u32) -> u64 {
    match end.saturating_sub(accum) {
        0 => 0,
        _ if dur == 0 => u64::MAX,
        left => left.div_ceil(dur as u64),
    }
}

/// The frames from `from` to `to`, which an unsorted stss can put before it.
fn skip_to(to: u32, from: u32) -> Result<u32, Error> {
    to.checked_sub(from)
        .ok_or_else(|| bad_data!("stss frame indexes are not ascending"))
}

// port of mp4_parser_parse_stts_atom (vod/mp4/mp4_parser.c:670)
fn parse_stts(moov: &[u8], a: &AtomInfo, c: &mut FramesCtx) -> Result<(), Error> {
    let p = a.payload(moov);
    let timescale = c.info.timescale;
    let entries = validate_stts(p)?;
    let empty = media::rescale_time_neg(c.info.empty_duration, c.mvhd_timescale, timescale);
    // `parse_elst` bounds the start time.
    let mut accum = if empty > c.info.start_time {
        empty.abs_diff(c.info.start_time)
    } else {
        0
    };
    // The sums below count frames and ticks of this table, from `accum`.
    let (total_frames, total_ticks) = stts_totals(p, entries);
    if total_frames > u32::MAX as u64 {
        return Err(bad_data!("stts frame count {} too big", total_frames));
    }
    match u64::try_from(accum as u128 + total_ticks) {
        Ok(end) if !media::timeline_exceeded(end, timescale) => {}
        _ => {
            return Err(bad_data!(
                "stts track duration {} too big",
                accum as u128 + total_ticks
            ))
        }
    }
    if entries == 0 {
        if c.stss_entries != 0 {
            c.rng.start = 0;
            c.rng.end = 0;
        }
        return Ok(());
    }
    let mut cur = 0u32;
    let (mut count, mut dur) = stts_entry(p, cur);
    let mut next_accum = accum + dur as u64 * count as u64;
    let mut frame_index = 0u32;
    let mut clip_from_accum = 0u64;
    let mut clip_from = 0u64;
    if c.clip_from_ms > 0 {
        clip_from = c.clip_from_ms as u64 * timescale as u64 / 1000;
        loop {
            if clip_from + dur as u64 <= next_accum {
                break;
            }
            frame_index += count;
            accum = next_accum;
            cur += 1;
            if cur >= entries {
                if c.stss_entries != 0 {
                    c.rng.start = 0;
                    c.rng.end = 0;
                }
                return Ok(());
            }
            (count, dur) = stts_entry(p, cur);
            next_accum = accum + dur as u64 * count as u64;
        }
        if clip_from > accum {
            let skip = div_ceil(clip_from - accum, dur as u64) as u32;
            count -= skip;
            frame_index += skip;
            accum += skip as u64 * dur as u64;
        }
        if c.stss_entries != 0 {
            let idx = find_stss_entry(frame_index, &c.stss_pos, c.stss_entries);
            if idx >= c.stss_entries {
                c.rng.start = 0;
                c.rng.end = 0;
                return Ok(());
            }
            let key = stss_frame(&c.stss_pos[idx as usize * 4..]);
            while key >= frame_index + count {
                frame_index += count;
                accum = next_accum;
                cur += 1;
                if cur >= entries {
                    return Err(bad_data!("stts atom ended before the first key frame"));
                }
                (count, dur) = stts_entry(p, cur);
                next_accum = accum + dur as u64 * count as u64;
            }
            let skip = skip_to(key, frame_index)?;
            count -= skip;
            frame_index = key;
            accum += skip as u64 * dur as u64;
            c.clip_from_ms = media::ticks_to_milliseconds(accum, timescale) as u32;
            clip_from = c.clip_from_ms as u64 * timescale as u64 / 1000;
        }
        clip_from_accum = accum;
        c.clip_from_frame_offset = i32::try_from(clip_from_accum - clip_from)
            .map_err(|_| bad_data!("stts has no frame near the clip start"))?;
    }
    if let Some(target) = c.start_frame.filter(|&t| t > 0) {
        while target >= frame_index + count {
            frame_index += count;
            accum = next_accum;
            cur += 1;
            if cur >= entries {
                return Ok(());
            }
            (count, dur) = stts_entry(p, cur);
            next_accum = accum + dur as u64 * count as u64;
        }
        let skip = skip_to(target, frame_index)?;
        count -= skip;
        frame_index = target;
        accum += skip as u64 * dur as u64;
        // Counted from the frame itself, in the track's own ticks.
        c.rng.start = 0;
        c.rng.timescale = timescale;
        c.clip_from = accum;
    }
    let in_ticks = |time: u64, rng: &media::Range| -> u64 {
        let ticks = (time as u128 + c.clip_from as u128) * timescale as u128;
        u64::try_from(ticks / rng.timescale as u128).unwrap_or(u64::MAX)
    };
    let start = in_ticks(c.rng.start, &c.rng);
    loop {
        if start.saturating_add(dur as u64) <= next_accum {
            break;
        }
        frame_index += count;
        accum = next_accum;
        cur += 1;
        if cur >= entries {
            if c.stss_entries != 0 {
                if c.info.duration > clip_from_accum {
                    c.first_time_offset = c.info.duration - clip_from_accum;
                }
                c.rng.start = 0;
                c.rng.end = 0;
            }
            return Ok(());
        }
        (count, dur) = stts_entry(p, cur);
        next_accum = accum + dur as u64 * count as u64;
    }
    if start > accum {
        let skip = div_ceil(start - accum, dur as u64) as u32;
        count -= skip;
        frame_index += skip;
        accum += skip as u64 * dur as u64;
    }
    if c.stss_entries != 0 {
        c.stss_start_index = find_stss_entry(frame_index, &c.stss_pos, c.stss_entries);
        if c.stss_start_index >= c.stss_entries {
            if c.info.duration > clip_from_accum {
                c.first_time_offset = c.info.duration - clip_from_accum;
            }
            c.rng.start = 0;
            c.rng.end = 0;
            return Ok(());
        }
        let key = stss_frame(&c.stss_pos[c.stss_start_index as usize * 4..]);
        while key >= frame_index + count {
            frame_index += count;
            accum = next_accum;
            cur += 1;
            if cur >= entries {
                return Err(bad_data!("stts atom ended before the first key frame"));
            }
            (count, dur) = stts_entry(p, cur);
            next_accum = accum + dur as u64 * count as u64;
        }
        let skip = skip_to(key, frame_index)?;
        count -= skip;
        frame_index = key;
        accum += skip as u64 * dur as u64;
    }
    let first_frame = frame_index;
    c.first_time_offset = accum;
    let mut initial_alloc = 128u32;
    let mut end = u64::MAX;
    if c.rng.end != u64::MAX {
        end = in_ticks(c.rng.end, &c.rng);
        if entries == 1 {
            if dur == 0 {
                return Err(bad_data!("stts sample duration is zero (1)"));
            }
            let frames = end.saturating_sub(start) / dur as u64 + 1;
            initial_alloc = frames.min(count as u64) as u32;
        }
    } else {
        initial_alloc = total_frames as u32 - frame_index;
    }
    if initial_alloc > c.max_frame_count {
        return Err(bad_data!(
            "stts initial alloc size {} exceeds the max frame count {}",
            initial_alloc,
            c.max_frame_count
        ));
    }
    let mut frames = Vec::with_capacity(initial_alloc as usize);
    let push = |frames: &mut Vec<media::Frame>, n: u32, duration: u32| -> Result<(), Error> {
        if n > c.max_frame_count - frames.len() as u32 {
            return Err(bad_data!(
                "stts frame count exceeds the limit {}",
                c.max_frame_count
            ));
        }
        frames.extend((0..n).map(|_| media::Frame {
            duration,
            ..Default::default()
        }));
        Ok(())
    };
    if accum < end {
        loop {
            let n = frames_until(end, accum, dur).min(count as u64) as u32;
            push(&mut frames, n, dur)?;
            count -= n;
            frame_index += n;
            accum += n as u64 * dur as u64;
            if accum >= end {
                break;
            }
            cur += 1;
            if cur >= entries {
                break;
            }
            (count, dur) = stts_entry(p, cur);
        }
    }
    let clip_to = if c.clip_to_ms != media::UNBOUNDED_CLIP_TO {
        c.clip_to_ms as u64 * timescale as u64 / c.rng.timescale as u64
    } else {
        u64::MAX
    };
    if c.stss_entries != 0 {
        if frames.is_empty() {
            c.first_time_offset -= clip_from_accum;
            c.rng.start = 0;
            c.rng.end = 0;
            return Ok(());
        }
        let key_idx = find_stss_entry(frame_index, &c.stss_pos, c.stss_entries);
        let key = if key_idx < c.stss_entries {
            stss_frame(&c.stss_pos[key_idx as usize * 4..])
        } else {
            u32::MAX
        };
        while frame_index < key {
            let n = frames_until(clip_to, accum, dur)
                .min(count as u64)
                .min((key - frame_index) as u64) as u32;
            push(&mut frames, n, dur)?;
            frame_index += n;
            accum += n as u64 * dur as u64;
            if frame_index >= key || accum >= clip_to {
                break;
            }
            cur += 1;
            if cur >= entries {
                break;
            }
            (count, dur) = stts_entry(p, cur);
        }
        c.rng.timescale = timescale;
        c.rng.start = c.first_time_offset - clip_from_accum;
        c.rng.end = if key != u32::MAX {
            accum - clip_from_accum
        } else {
            u64::MAX
        };
        c.rng.end = c.rng.end.min(clip_to.saturating_sub(clip_from));
        c.clip_from = clip_from_accum;
    }
    c.first_frame = first_frame;
    c.last_frame = first_frame + frames.len() as u32;
    c.total_duration = accum - c.first_time_offset;
    c.first_time_offset -= clip_from_accum;
    c.frames = frames;
    c.clip_to = if clip_to != u64::MAX
        && (cur >= entries || accum - clip_from_accum > clip_to.saturating_sub(clip_from))
    {
        c.clip_to_ms.saturating_sub(c.clip_from_ms)
    } else {
        media::UNBOUNDED_CLIP_TO
    };
    Ok(())
}

impl media::Demuxer for Demuxer {
    fn id(&self) -> media::FormatId {
        media::FormatId::MP4
    }
    fn name(&self) -> &'static str {
        DEMUXER_NAME
    }
    fn init_metadata_reader(
        &self,
        buf: &[u8],
        max: u64,
    ) -> Result<Box<dyn media::MetadataReader>, Error> {
        self.init_metadata_reader_impl(buf, max)
    }
    fn parse_metadata(
        &self,
        p: &media::ParseParams,
        parts: Vec<Vec<u8>>,
    ) -> Result<Box<dyn media::BaseMetadata>, Error> {
        self.parse_metadata_impl(p, parts)
    }
    fn read_frames(
        &self,
        p: &media::ParseParams,
        base: &dyn media::BaseMetadata,
        seg: &dyn media::SegmenterConf,
        _cache: &mut dyn media::ReadCacheState,
        _frame_data: Option<&[u8]>,
    ) -> (media::TrackArray, media::ReadRequest, Result<(), Error>) {
        let mut result = media::TrackArray::default();
        let status = read_frames_impl(p, base, seg, &mut result);
        (result, media::ReadRequest::default(), status)
    }
}

// port of mp4_parser_read_frames (vod/mp4/mp4_parser.c:3201)
fn read_frames_impl(
    p: &media::ParseParams,
    base: &dyn media::BaseMetadata,
    seg: &dyn media::SegmenterConf,
    result: &mut media::TrackArray,
) -> Result<(), Error> {
    let bm = base
        .as_any()
        .downcast_ref::<super::tracks::Mp4BaseMetadata>()
        .ok_or_else(|| bad_data!("mp4 ReadFrames got non-mp4 metadata"))?;
    let mut parse_type = p.parse_type;
    if parse_type & media::PARSE_FLAG_FRAMES_SIZE != 0 {
        parse_type &= !media::PARSE_FLAG_TOTAL_SIZE_ESTIMATE;
    }
    let mut tracks = bm.tracks.lock().unwrap();
    // Per output track: the edit-list shift in its ticks (0 when it has none).
    let mut shifts: Vec<u64> = Vec::new();
    if seg.align_to_key_frames() {
        align_tracks(&mut tracks);
    }
    let rng = p.range.unwrap_or(media::Range {
        timescale: 1000,
        end: u64::MAX,
        ..Default::default()
    });
    let mut fc = FramesCtx {
        max_frame_count: if p.max_frame_count == 0 {
            media::DEFAULT_MAX_FRAME_COUNT
        } else {
            p.max_frame_count
        },
        max_frames_size: if p.max_frames_size == 0 {
            1 << 60
        } else {
            p.max_frames_size
        },
        clip_from_ms: p.clip_from,
        clip_to_ms: p.clip_to,
        mvhd_timescale: bm.mvhd_timescale,
        clip_from: p.clip_from as u64 * rng.timescale as u64 / 1000,
        rng,
        ..Default::default()
    };
    for (ti, tm) in tracks.iter_mut().enumerate() {
        fc.info = tm.info.clone();
        fc.start_frame = None;
        fc.ffmpeg_skew = 0;
        let media_time = edit_media_time(&fc.info);
        if media_time != 0
            && fc.info.timescale != 0
            && media_time > CUT_THRESHOLD_MS * fc.info.timescale as u64 / 1000
            && parse_type & media::PARSE_FLAG_FRAMES_DURATION != 0
        {
            (fc.start_frame, fc.ffmpeg_skew) = match first_kept_frame(
                &bm.moov,
                &tm.trak,
                tm.info.media_type == media::MediaType::Video,
                media_time,
                fc.max_frame_count,
            )? {
                Some((f, skew)) => (Some(f), skew),
                None => (None, 0),
            };
        }
        let saved = (fc.rng, fc.clip_from);
        fc.stss_pos.clear();
        fc.stss_entries = 0;
        fc.stss_start_index = 0;
        fc.dts_shift = 0;
        fc.first_frame = 0;
        fc.last_frame = 0;
        fc.clip_to = media::UNBOUNDED_CLIP_TO;
        fc.first_time_offset = 0;
        fc.clip_from_frame_offset = 0;
        fc.frames.clear();
        fc.total_size = 0;
        fc.total_duration = 0;
        fc.key_frame_count = 0;
        fc.first_chunk_frame_index = 0;
        fc.first_frame_chunk_offset = 0;
        fc.chunk_equals_sample = false;
        let status = (|| -> Result<(), Error> {
            if ti == 0
                && tm.info.media_type == media::MediaType::Video
                && tm.trak.stss.present()
                && seg.align_to_key_frames()
            {
                let data = tm.trak.stss.payload(&bm.moov);
                fc.stss_entries = validate_stss(data)?;
                fc.stss_pos = data[8..].to_vec();
            }
            if parse_type & media::PARSE_FLAG_FRAMES_DURATION != 0 {
                parse_stts(&bm.moov, &tm.trak.stts, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_DURATION_LIMITS != 0 {
                parse_stts_duration_only(&bm.moov, &tm.trak.stts, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_PTS_DELAY != 0 {
                parse_ctts(&bm.moov, &tm.trak.ctts, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_INITIAL_PTS_DELAY != 0 {
                parse_ctts_initial(&bm.moov, &tm.trak.ctts, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_OFFSET != 0 {
                parse_stsc(&bm.moov, &tm.trak.stsc, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_SIZE != 0 {
                parse_stsz(tm.trak.stsz.name_str(), &bm.moov, &tm.trak.stsz, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_TOTAL_SIZE_ESTIMATE != 0 {
                stsz_total_estimate(tm.trak.stsz.name_str(), &bm.moov, &tm.trak.stsz, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_OFFSET != 0 {
                parse_stco(tm.trak.stco.name_str(), &bm.moov, &tm.trak.stco, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_IS_KEY != 0 {
                parse_stss(&bm.moov, &tm.trak.stss, &mut fc)?;
            }
            if parse_type & media::PARSE_FLAG_FRAMES_OFFSET != 0 {
                parse_saiz_senc(&bm.moov, &tm.trak.saiz, &tm.trak.senc)?;
            }
            Ok(())
        })();
        if fc.start_frame.is_some_and(|t| t > 0) {
            (fc.rng, fc.clip_from) = saved;
        }
        tm.info = fc.info.clone();
        status?;
        if tm.info.media_type != media::MediaType::Subtitle
            && tm.info.full_duration > 0
            && tm.info.bitrate == 0
        {
            tm.info.bitrate =
                media::bitrate(fc.total_size, tm.info.full_duration, tm.info.timescale);
        }
        for f in &mut fc.frames {
            f.pts_delay = raised(f.pts_delay, fc.dts_shift);
        }
        let mut out = media::Track {
            media_info: tm.info.clone(),
            index: tm.track_index,
            container_index: tm.container_index,
            frame_count: fc.frames.len() as u32,
            frames: std::mem::take(&mut fc.frames),
            key_frame_count: fc.key_frame_count,
            total_frames_size: fc.total_size,
            total_frames_duration: fc.total_duration,
            first_frame_index: fc.first_frame,
            first_frame_time_offset: fc.first_time_offset,
            ffmpeg_skew: fc.ffmpeg_skew,
            edit_cut: fc.start_frame.is_some_and(|t| t > 0),
            clip_from_frame_offset: fc.clip_from_frame_offset,
            clip_to: fc.clip_to,
            raw_stsd: raw_stsd(tm, &bm.moov, parse_type),
            ..Default::default()
        };
        if tm.info.media_type == media::MediaType::Subtitle {
            if tm.info.codec_id == media::CodecId::MovText {
                (out.subtitle_blocks, out.subtitle_truncated) = subtitle_blocks_from_frames(
                    &out.frames,
                    fc.first_time_offset,
                    tm.info.timescale,
                );
            }
            out.frames = Vec::new();
            out.frame_count = 0;
            out.key_frame_count = 0;
            out.total_frames_size = 0;
            out.total_frames_duration = 0;
        }
        // A negative-cts file raises every pts by `dts_shift` over its true
        // presentation time; undo that whenever edit lists are honoured, even
        // when the track's own media_time is 0.
        shifts.push(if parse_type & media::PARSE_FLAG_EDIT_LIST != 0 {
            media_time + fc.dts_shift as u64
        } else {
            0
        });
        fc.max_frame_count -= out.frame_count;
        result.track_count[tm.info.media_type.0 as usize] += 1;
        result.tracks.push(out);
    }
    media::shift_tracks(&mut result.tracks, &shifts, None);
    result.total_track_count = result.tracks.len() as u32;
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct ParseOptions {
    pub max_moov_size: u64,
    pub parse_type: u32,
    pub codecs_mask: u64,
    pub max_frame_count: u32,
    pub max_frames_size: u64,
    pub align_to_key_frames: bool,
    pub initial_buf_size: usize,
    pub follow_buf_size: usize,
}
pub const DEFAULT_PARSE_TYPE: u32 = media::PARSE_FLAG_FRAMES_ALL
    | media::PARSE_FLAG_INITIAL_PTS_DELAY
    | media::PARSE_FLAG_EDIT_LIST
    | media::PARSE_FLAG_EXTRA_DATA
    | media::PARSE_FLAG_SAVE_RAW_ATOMS;
struct ParseSegConf {
    align: bool,
}
impl media::SegmenterConf for ParseSegConf {
    fn align_to_key_frames(&self) -> bool {
        self.align
    }
    fn parse_type(&self) -> u32 {
        0
    }
}
struct NullCache;
impl media::ReadCacheState for NullCache {
    fn reset(&mut self) {}
}

pub fn parse_file(data: &[u8], mut opts: ParseOptions) -> Result<media::TrackArray, Error> {
    use media::Demuxer as _;
    if super::reader::scan_saw_moof(data) {
        return Err(ERR_FRAGMENTED.clone());
    }
    if opts.max_moov_size == 0 {
        opts.max_moov_size = super::reader::MAX_MOOV_SIZE_DEFAULT;
    }
    if opts.parse_type == 0 {
        opts.parse_type = DEFAULT_PARSE_TYPE;
    }
    if opts.codecs_mask == 0 {
        opts.codecs_mask = u64::MAX;
    }
    if opts.max_frame_count == 0 {
        opts.max_frame_count = media::max_frame_count(data.len() as u64);
    }
    if opts.max_frames_size == 0 {
        opts.max_frames_size = 1 << 60;
    }
    if opts.initial_buf_size == 0 {
        opts.initial_buf_size = 64 << 10;
    }
    if opts.follow_buf_size == 0 {
        opts.follow_buf_size = 256 << 10;
    }
    let d = Demuxer;
    let mut buf = &data[..data.len().min(opts.initial_buf_size)];
    let mut reader = d.init_metadata_reader(buf, opts.max_moov_size)?;
    let mut offset = 0u64;
    let mut parts = None;
    let mut last_err = None;
    for _ in 0..8 {
        let (out, req, result) = reader.read_metadata(offset, buf);
        match result {
            Ok(()) => {
                parts = Some(out);
                break;
            }
            Err(e) if e.is(&media::ERR_AGAIN) => {
                last_err = Some(e);
            }
            Err(e) => return Err(e),
        }
        offset = req.offset;
        let size = (req.size as usize).max(opts.follow_buf_size);
        if offset >= data.len() as u64 {
            buf = &[];
        } else {
            let start = offset as usize;
            buf = &data[start..start.saturating_add(size).min(data.len())];
        }
    }
    let parts = match parts {
        Some(p) => p,
        None => return Err(last_err.expect("metadata read attempted")),
    };
    let params = media::ParseParams {
        clip_to: media::UNBOUNDED_CLIP_TO,
        max_frame_count: opts.max_frame_count,
        max_frames_size: opts.max_frames_size,
        parse_type: opts.parse_type,
        codecs_mask: opts.codecs_mask,
        ..Default::default()
    };
    let base = d.parse_metadata(&params, parts)?;
    let (tracks, _, status) = d.read_frames(
        &params,
        base.as_ref(),
        &ParseSegConf {
            align: opts.align_to_key_frames,
        },
        &mut NullCache,
        None,
    );
    status?;
    Ok(tracks)
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    fn atom(payload: &[u8], name: &[u8; 4]) -> (Vec<u8>, AtomInfo) {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(payload);
        let mut atom = AtomInfo::default();
        walk_atoms(&bytes, 0, true, |a| {
            atom = *a;
            Ok(())
        })
        .unwrap();
        (bytes, atom)
    }
    /// An edit list that cuts between frames: the first kept key frame is the
    /// one at or after media_time, and ffmpeg's timeline starts at the first
    /// frame of any kind that presents at or after it, up to a frame later.
    #[test]
    fn cut_at_a_non_key_frame_records_the_ffmpeg_skew() {
        fn full(name: &[u8; 4], entries: &[[u32; 2]]) -> Vec<u8> {
            let mut p = vec![0u8; 4];
            p.extend((entries.len() as u32).to_be_bytes());
            for e in entries {
                for v in e {
                    p.extend(v.to_be_bytes());
                }
            }
            let mut b = ((p.len() + 8) as u32).to_be_bytes().to_vec();
            b.extend(name);
            b.extend(p);
            b
        }
        // 25 fps in 12800 ticks, a 1024 tick ctts on every frame, key frames
        // at frames 0 and 25 (stss is 1-based).
        let mut moov = full(b"stts", &[[60, 512]]);
        moov.extend(full(b"ctts", &[[60, 1024]]));
        let mut stss = vec![0u8; 4];
        stss.extend(2u32.to_be_bytes());
        stss.extend(1u32.to_be_bytes());
        stss.extend(26u32.to_be_bytes());
        let mut b = ((stss.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(b"stss");
        b.extend(stss);
        moov.extend(b);
        let mut trak = TrakAtoms::default();
        walk_atoms(&moov, 0, true, |a| {
            match a.name_str() {
                "stts" => trak.stts = *a,
                "ctts" => trak.ctts = *a,
                "stss" => trak.stss = *a,
                _ => {}
            }
            Ok(())
        })
        .unwrap();
        // media_time 7424 is 14.5 frames in. Frame 13 is the first to present
        // at or after it (pts 7680); frame 25 is the first key frame (pts 13824).
        let (frame, skew) = first_kept_frame(&moov, &trak, true, 7424, 60)
            .unwrap()
            .unwrap();
        assert_eq!((frame, skew), (25, 256));
        // On a frame boundary there is nothing to correct.
        let (frame, skew) = first_kept_frame(&moov, &trak, true, 7680, 60)
            .unwrap()
            .unwrap();
        assert_eq!((frame, skew), (25, 0));
        // Audio-style: every frame is a key frame, the first at or after media_time.
        let (frame, skew) = first_kept_frame(&moov, &trak, false, 7424, 60)
            .unwrap()
            .unwrap();
        assert_eq!((frame, skew), (13, 256));
        // Nothing qualifies past the end.
        assert!(first_kept_frame(&moov, &trak, true, 1 << 30, 60)
            .unwrap()
            .is_none());
        // An stss shorter than its header.
        let mut moov = full(b"stts", &[[60, 512]]);
        moov.extend([0, 0, 0, 12]);
        moov.extend(b"stss\0\0\0\0");
        walk_atoms(&moov, 0, true, |a| {
            if a.name_str() == "stss" {
                trak.stss = *a;
            }
            Ok(())
        })
        .unwrap();
        trak.ctts = Default::default();
        assert!(first_kept_frame(&moov, &trak, true, 7424, 60).is_err());
    }
}

#[cfg(test)]
mod qt_tests {
    use super::*;
    fn bx(name: &[u8; 4], p: &[u8]) -> Vec<u8> {
        let mut b = ((p.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(name);
        b.extend(p);
        b
    }
    fn audio_stsd(version: u16, wave: bool, child: &[u8; 4]) -> Vec<u8> {
        let mut body = version.to_be_bytes().to_vec();
        body.extend([0; 6]);
        body.extend([0, 6, 0, 16, 0, 0, 0, 0, 0xbb, 0x80, 0, 0]);
        if version != 0 {
            body.extend([0; 16]);
        }
        let mut codec = bx(child, &[0; 4]);
        if wave {
            let mut frma = bx(b"frma", b"mp4a");
            frma.extend(codec);
            codec = bx(b"wave", &frma);
        }
        let mut p = vec![0; 6];
        p.extend([0, 1]);
        p.extend(body);
        p.extend(codec);
        let entry = bx(b"mp4a", &p);
        let mut p = vec![0, 0, 0, 0, 0, 0, 0, 1];
        p.extend(entry);
        bx(b"stsd", &p)
    }
    fn video_stsd() -> Vec<u8> {
        video_stsd_with(&[])
    }
    fn video_stsd_with(tail: &[u8]) -> Vec<u8> {
        let mut p = vec![0; 6];
        p.extend([0, 1]);
        p.extend([0; 70]);
        p.extend(bx(b"avcC", &[1, 2, 3]));
        p.extend(tail);
        let entry = bx(b"avc1", &p);
        let mut p = vec![0, 0, 0, 0, 0, 0, 0, 1];
        p.extend(entry);
        bx(b"stsd", &p)
    }
    /// Big Buck Bunny's own QuickTime file: `colr`, then a 32-bit 0. Any
    /// other tail is kept as it is.
    #[test]
    fn a_quicktime_terminator_is_not_sent() {
        let raw = |stsd: &[u8]| {
            let video = media::MediaType::Video;
            raw_for(video, stsd, media::PARSE_FLAG_SAVE_RAW_ATOMS)
        };
        assert_eq!(raw(&video_stsd_with(&[0; 4])), video_stsd());
        let colr = bx(b"colr", b"nclc\0\x01\0\x01\0\x01");
        let ended = [&colr[..], &[0; 4]].concat();
        assert_eq!(raw(&video_stsd_with(&ended)), video_stsd_with(&colr));
        for tail in [&[][..], &[0; 3], &[0, 0, 0, 1]] {
            let stsd = video_stsd_with(tail);
            assert_eq!(raw(&stsd), stsd);
        }
    }
    fn raw_for(mt: media::MediaType, stsd: &[u8], flags: u32) -> Vec<u8> {
        let mut a = AtomInfo::default();
        walk_atoms(stsd, 0, true, |v| {
            a = *v;
            Ok(())
        })
        .unwrap();
        let tm = super::super::tracks::TrackMeta {
            info: media::MediaInfo {
                media_type: mt,
                ..Default::default()
            },
            trak: TrakAtoms {
                stsd: a,
                ..Default::default()
            },
            track_index: 0,
            container_index: 0,
        };
        raw_stsd(&tm, stsd, flags)
    }
}
