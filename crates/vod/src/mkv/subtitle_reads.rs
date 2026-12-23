//! The subtitle blocks of a Cues-loaded Matroska file (`httpx/cues.rs`).
//!
//! The whole-file parse records every subtitle block while it walks the
//! clusters for the frames. A Cues-loaded file never walks all its clusters,
//! so its subtitle tracks are read here with only the bytes they need:
//!
//! - **Through the Cues** when every text subtitle track has cue entries and every
//!   entry has a CueRelativePosition: the head of each cluster that holds a
//!   cued block (for its Timestamp), then each cued block. mkvmerge and
//!   libavformat write one cue entry for every subtitle block, so this reads
//!   all of them. Each block is checked against its entry (element, track,
//!   time); a mismatch drops the cue reads and the walk runs instead.
//! - **Else a walk** over the clusters of the whole-file window that reads the
//!   head of every element and the payload of subtitle blocks only.
//!
//! A subtitle segment reads the cued blocks of its span only
//! ([`Demuxer::read_cued_subtitle_span`]): the text subtitle tracks' blocks
//! whose CueTime is in the span, on the same precondition and checks. A
//! picture (PGS) segment reads those of its own track only
//! ([`Demuxer::read_cued_track_span`]).
//!
//! Both feed the blocks to the same [`FrameParser`] as the whole-file parse,
//! in file order, so the blocks, their payloads and the caps are the same.
//! The result is on the raw cluster timeline; the caller applies the
//! whole-file shifts.
use super::{
    demuxer::{Demuxer, MkvBaseMetadata},
    frames::{self, FrameParser},
    reader::BaseMetadata,
    window_stream::{self, WindowReader},
    *,
};
use crate::{ebml, error::Error, media};

/// Bytes read at a cluster start: the Cluster ID and size (at most 12 bytes),
/// a CRC-32 (6 bytes) and a Timestamp (at most 10 bytes).
const CLUSTER_HEAD: u64 = 64;
/// EBML elements allowed anywhere: they carry no Matroska data.
const ID_CRC32: u32 = 0xBF;
const ID_VOID: u32 = 0xEC;
/// Bytes read at a cued block that is not in the last read: one read covers
/// a short block and often the next ones (subtitle blocks come in runs); a
/// longer block is read again in full.
const BLOCK_PEEK: u64 = 4 << 10;
/// The longest element head: a 4-byte ID and an 8-byte size.
const BLOCK_HEAD: u64 = 12;
/// The walk's read size: one read covers an element head and the small
/// elements after it, and skips the payload of a large frame.
const WALK_CHUNK: u64 = 4 << 10;

/// How [`Demuxer::read_subtitle_blocks`] found the blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleSource {
    /// No text subtitle track: nothing was read.
    None,
    /// The cued blocks.
    Cues,
    /// A walk over the clusters.
    Walk,
}

impl Demuxer {
    /// Every track of the file in metadata order; the text subtitle tracks
    /// carry their blocks and payloads on the raw cluster timeline, as the
    /// whole-file parse records them before `shift_tracks`. A picture (PGS)
    /// track is served in segments only, so its blocks are not read through
    /// the Cues: its pictures are most of the file's subtitle bytes.
    pub fn read_subtitle_blocks(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn WindowReader,
        file_size: u64,
    ) -> Result<(Vec<media::Track>, SubtitleSource), Error> {
        self.read_subtitles(base, r, file_size, true)
    }

    /// [`Demuxer::read_subtitle_blocks`] by the walk only, for tests.
    #[cfg(test)]
    pub fn walk_subtitle_blocks(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn WindowReader,
        file_size: u64,
    ) -> Result<(Vec<media::Track>, SubtitleSource), Error> {
        self.read_subtitles(base, r, file_size, false)
    }

    fn read_subtitles(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn WindowReader,
        file_size: u64,
        use_cues: bool,
    ) -> Result<(Vec<media::Track>, SubtitleSource), Error> {
        let mut md = fresh(base)?;
        let probe = FrameParser::new(&md);
        if !probe
            .subs
            .values()
            .any(|&i| probe.contexts[i].capture_subtitle)
        {
            return Ok((md.tracks, SubtitleSource::None));
        }
        let cued = if use_cues {
            cued_blocks(&md, r, file_size, Select::Text(0, u64::MAX))?
        } else {
            None
        };
        let (parser, source) = match cued {
            Some(parser) => (parser, SubtitleSource::Cues),
            None => (walk(&mut md, r, file_size)?, SubtitleSource::Walk),
        };
        parser.apply_to(&mut md);
        Ok((md.tracks, source))
    }

    /// The cued blocks of the text subtitle tracks (SRT, ASS, SSA, WebVTT)
    /// whose CueTime, in ms on the raw cluster timeline, is in
    /// `[from_ms, to_ms)`: every track of the file in metadata order, the
    /// text subtitle tracks carrying those blocks and their payloads as
    /// [`Demuxer::read_subtitle_blocks`] has them. The reads are the heads of
    /// the clusters that hold such a block and the blocks themselves.
    ///
    /// `None` when the Cues do not locate every block of the text subtitle
    /// tracks (a track without cue entries, an entry without a
    /// CueRelativePosition) or a block does not match its entry: the caller
    /// reads the clusters instead.
    pub fn read_cued_subtitle_span(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn WindowReader,
        file_size: u64,
        from_ms: u64,
        to_ms: u64,
    ) -> Result<Option<Vec<media::Track>>, Error> {
        let mut md = fresh(base)?;
        let Some(parser) = cued_blocks(&md, r, file_size, Select::Text(from_ms, to_ms))? else {
            return Ok(None);
        };
        parser.apply_to(&mut md);
        Ok(Some(md.tracks))
    }

    /// [`Demuxer::read_cued_subtitle_span`] for the one subtitle track at
    /// `index` of the metadata order, whatever its codec: that track with its
    /// blocks and their payloads. A span whose payloads are over
    /// `MAX_SUBTITLE_PAYLOAD_BYTES` has `subtitle_truncated` set.
    pub fn read_cued_track_span(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn WindowReader,
        file_size: u64,
        index: usize,
        from_ms: u64,
        to_ms: u64,
    ) -> Result<Option<media::Track>, Error> {
        let mut md = fresh(base)?;
        let select = Select::Track(index, from_ms, to_ms);
        let Some(parser) = cued_blocks(&md, r, file_size, select)? else {
            return Ok(None);
        };
        parser.apply_to(&mut md);
        Ok(Some(md.tracks.swap_remove(index)))
    }
}

/// The file's metadata with no frame and no subtitle block, set up for a
/// parse of every frame.
fn fresh(base: &dyn media::BaseMetadata) -> Result<BaseMetadata, Error> {
    let base = base
        .as_any()
        .downcast_ref::<MkvBaseMetadata>()
        .ok_or_else(|| bad("mkv_read_subtitles: bad base metadata"))?;
    let mut md = base.md()?.clone();
    md.frame_window = Vec::new();
    for t in &mut md.tracks {
        t.frames.clear();
        t.subtitle_blocks.clear();
        t.subtitle_payloads = None;
    }
    md.max_frame_count = media::DEFAULT_MAX_FRAME_COUNT;
    md.parse_frames = true;
    Ok(md)
}

/// Which cued blocks [`cued_blocks`] reads.
#[derive(Clone, Copy)]
enum Select {
    /// The blocks of the text subtitle tracks whose CueTime in raw ms is in
    /// `[from, to)`.
    Text(u64, u64),
    /// The blocks of the track at this position whose CueTime is in the range,
    /// with their payloads.
    Track(usize, u64, u64),
}

fn bad(msg: &str) -> Error {
    Error::wrap(format!("{msg}: {}", *ERR_BAD_DATA), &ERR_BAD_DATA)
}

fn read(r: &mut dyn WindowReader, off: u64, len: u64) -> Result<Vec<u8>, Error> {
    let mut buf = vec![0; len as usize];
    let n = r.read_small(&mut buf, off)?;
    if n != buf.len() {
        return Err(bad(&format!(
            "mkv_read_subtitles: short read at offset {off} ({n} of {len} bytes)"
        )));
    }
    Ok(buf)
}

/// The last read of the cued blocks.
#[derive(Default)]
struct Window {
    at: u64,
    buf: Vec<u8>,
}

impl Window {
    /// The `len` bytes at `at`, from the last read when it holds them, else
    /// from a new read of at least [`BLOCK_PEEK`] bytes.
    fn get(
        &mut self,
        r: &mut dyn WindowReader,
        at: u64,
        len: u64,
        file_size: u64,
    ) -> Result<&[u8], Error> {
        let held = at >= self.at && at + len <= self.at + self.buf.len() as u64;
        if !held {
            self.buf = read(r, at, len.max(BLOCK_PEEK).min(file_size - at))?;
            self.at = at;
        }
        let start = (at - self.at) as usize;
        Ok(&self.buf[start..start + len as usize])
    }
}

/// The block's track number and relative time; `bytes` is the payload of a
/// SimpleBlock or BlockGroup element.
fn block_head(id: u32, bytes: &[u8]) -> Option<(u64, i64)> {
    let block = match id {
        ID_SIMPLE_BLOCK => bytes,
        ID_BLOCK_GROUP => {
            let mut c = ebml::Cursor::over(bytes);
            loop {
                if c.pos >= c.end {
                    return None;
                }
                let (child, _) = c.read_id().ok()?;
                let size = c.read_size(child == ID_BLOCK).ok()? as usize;
                if child == ID_BLOCK {
                    break &bytes[c.pos..c.pos + size];
                }
                c.pos += size;
            }
        }
        _ => return None,
    };
    let mut c = ebml::Cursor::over(block);
    let (track, _) = c.read_num(8, true).ok()?;
    let rel = block.get(c.pos..c.pos + 2)?;
    Some((track, i16::from_be_bytes([rel[0], rel[1]]) as i64))
}

/// The cued subtitle blocks `select` names, parsed by a fresh parser, or
/// `None` when the Cues do not locate every block of the selected tracks
/// (the caller reads the clusters instead).
fn cued_blocks(
    md: &BaseMetadata,
    r: &mut dyn WindowReader,
    file_size: u64,
    select: Select,
) -> Result<Option<FrameParser>, Error> {
    let mut parser = FrameParser::new(md);
    parser.raw = true;
    if let Select::Track(index, ..) = select {
        parser.contexts[index].capture_subtitle = true;
    }
    let tracks: Vec<u64> = parser
        .subs
        .iter()
        .filter(|&(_, &i)| match select {
            Select::Text(..) => parser.contexts[i].capture_subtitle,
            Select::Track(index, ..) => i == index,
        })
        .map(|(&n, _)| n)
        .collect();
    let all: Vec<_> = md
        .cues
        .iter()
        .filter(|c| tracks.contains(&c.track))
        .collect();
    if tracks.iter().any(|&n| !all.iter().any(|c| c.track == n))
        || all.iter().any(|c| c.relative_pos == 0)
    {
        return Ok(None);
    }
    // A block's start_ms is its time (cluster Timestamp plus the block's
    // relative time, which the read checks equals the CueTime) in ms,
    // rounded down: the same value picks the cue here.
    let timescale = md.timescale;
    let mut cued: Vec<_> = all
        .into_iter()
        .filter(|c| match select {
            Select::Text(from, to) | Select::Track(_, from, to) => {
                (from..to).contains(&media::rescale_time(c.time, timescale, 1000))
            }
        })
        .collect();
    // In file order, the parser keeps `MAX_SUBTITLE_BLOCKS` of a track and the
    // next one says that there are more: the others need no read.
    cued.sort_by_key(|c| (c.cluster_pos, c.relative_pos));
    cued.dedup_by_key(|c| (c.cluster_pos, c.relative_pos));
    let mut counts = std::collections::HashMap::new();
    cued.retain(|c| {
        let count = counts.entry(c.track).or_insert(0);
        *count += 1;
        *count <= MAX_SUBTITLE_BLOCKS + 1
    });
    let reference = md.layout.position_reference;
    // Cluster start -> (payload start, Timestamp).
    let mut clusters = std::collections::BTreeMap::new();
    for c in &cued {
        let Some(at) = reference.checked_add(c.cluster_pos) else {
            return Ok(None);
        };
        clusters.insert(at, (0u64, 0u64));
    }
    for (&at, head) in clusters.iter_mut() {
        if at >= file_size {
            return Ok(None);
        }
        let buf = read(r, at, CLUSTER_HEAD.min(file_size - at))?;
        let mut c = ebml::Cursor::over(&buf);
        let Ok((ID_CLUSTER, _)) = c.read_id() else {
            return Ok(None);
        };
        if c.read_num(8, true).is_err() {
            return Ok(None);
        }
        let payload = at + c.pos as u64;
        // The Timestamp comes first, after a CRC-32 (libavformat) or a Void.
        let value = loop {
            let Ok((id, _)) = c.read_id() else {
                return Ok(None);
            };
            let Ok((size, n)) = c.read_num(8, true) else {
                return Ok(None);
            };
            if ebml::is_unknown_size(size, n) {
                return Ok(None);
            }
            let Some(value) = buf.get(c.pos..).and_then(|b| b.get(..size as usize)) else {
                return Ok(None);
            };
            match id {
                ID_CLUSTER_TIMECODE if size <= 8 => break value,
                ID_CRC32 | ID_VOID => c.pos += size as usize,
                _ => return Ok(None),
            }
        };
        *head = (payload, value.iter().fold(0, |v, b| v << 8 | *b as u64));
    }
    // Block start -> (cluster Timestamp, cue track, cue time), in file order.
    let mut blocks = std::collections::BTreeMap::new();
    for c in &cued {
        let (payload, tc) = clusters[&(reference + c.cluster_pos)];
        let Some(at) = payload.checked_add(c.relative_pos) else {
            return Ok(None);
        };
        blocks.insert(at, (tc, c.track, c.time));
    }
    let mut window = Window::default();
    for (at, (tc, track, time)) in blocks {
        if at >= file_size {
            return Ok(None);
        }
        let buf = window.get(r, at, BLOCK_HEAD.min(file_size - at), file_size)?;
        let mut c = ebml::Cursor::over(buf);
        let Ok((id, _)) = c.read_id() else {
            return Ok(None);
        };
        let Ok((size, n)) = c.read_num(8, true) else {
            return Ok(None);
        };
        if ebml::is_unknown_size(size, n) {
            return Ok(None);
        }
        let head = c.pos as u64;
        let end = head + size;
        if at + end > file_size || end > window_stream::MAX_ELEMENT_READ {
            return Ok(None);
        }
        let buf = window.get(r, at, end, file_size)?;
        let bytes = &buf[head as usize..];
        match block_head(id, bytes) {
            Some((number, rel)) if number == track && tc.checked_add_signed(rel) == Some(time) => {}
            _ => return Ok(None),
        }
        parser.buf_base = at + head;
        if id == ID_SIMPLE_BLOCK {
            parser.parse_block(bytes, 0, tc, -1, 0)?;
        } else {
            parser.parse_block_group(&mut ebml::Cursor::over(bytes), bytes.len(), tc)?;
        }
        if matches!(select, Select::Track(index, ..) if parser.contexts[index].truncated) {
            break;
        }
    }
    Ok(Some(parser))
}

/// Walk the clusters of the whole-file window (`Demuxer::read_frames`'
/// request for the whole duration), reading subtitle blocks only.
fn walk(
    md: &mut BaseMetadata,
    r: &mut dyn WindowReader,
    file_size: u64,
) -> Result<FrameParser, Error> {
    let end = media::rescale_time(
        media::ticks_to_milliseconds(md.duration, md.timescale),
        1000,
        md.timescale,
    );
    let req = frames::get_read_frames_request(md, 0, end)?;
    md.start_time = req.start_time;
    md.end_time = req.end_time;
    md.read_offset = req.offset;
    let mut parser = FrameParser::new(md);
    parser.raw = true;
    if !req.has_frames || req.offset >= file_size {
        return Ok(parser);
    }
    let size = req.size.min(file_size - req.offset);
    window_stream::walk_subtitle_blocks(&mut parser, r, req.offset, size, WALK_CHUNK)?;
    Ok(parser)
}
