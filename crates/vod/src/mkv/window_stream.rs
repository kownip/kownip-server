//! Bounded rolling reads over the planned Matroska frame window.
use super::{
    frames::{FrameParser, ERR_ALL_DONE},
    reader::BaseMetadata,
    *,
};
use crate::{ebml, error::Error};

pub trait WindowReader {
    fn read_window(&mut self, dst: &mut [u8], offset: u64) -> Result<usize, Error>;
    /// A small read on its own (a cluster head, a block peek): the source
    /// should not read ahead past it. Defaults to `read_window`.
    fn read_small(&mut self, dst: &mut [u8], offset: u64) -> Result<usize, Error> {
        self.read_window(dst, offset)
    }
}
const READ_WINDOW_CHUNK: u64 = 8 << 20;
/// The largest block (or block group) that is read: its size comes from the
/// file, and a file can be one block.
pub(super) const MAX_ELEMENT_READ: u64 = 64 << 20;
/// The first read past the planned end of a cue window; each next one is
/// twice as large, up to the window's chunk.
const PAST_PLAN_CHUNK: u64 = 256 << 10;
/// Enough of a block for its track number, time and flags.
const BLOCK_HEAD: u64 = 11;
struct WindowStream<'a> {
    reader: &'a mut dyn WindowReader,
    start: u64,
    /// Where the planner ends the window. Reads go past it, up to `end`, only
    /// for an element that is needed.
    plan: u64,
    end: u64,
    chunk: u64,
    past_chunk: u64,
    buf: Vec<u8>,
    buf_off: u64,
    buf_len: usize,
}
impl<'a> WindowStream<'a> {
    fn new(reader: &'a mut dyn WindowReader, start: u64, size: u64, chunk: u64) -> Self {
        Self {
            reader,
            start,
            plan: start + size,
            end: start + size,
            chunk: if chunk == 0 { READ_WINDOW_CHUNK } else { chunk },
            past_chunk: PAST_PLAN_CHUNK,
            buf: vec![],
            buf_off: 0,
            buf_len: 0,
        }
    }
    fn fill(&mut self, off: u64, need: u64) -> Result<&[u8], Error> {
        if need == 0 {
            return Ok(&[]);
        }
        if need > MAX_ELEMENT_READ {
            return Err(bad("mkv frame window: the element is too large"));
        }
        if off < self.start || off + need > self.end {
            return Err(bad(&format!(
                "mkv frame window: read [{off},+{need}) outside [{},{} )",
                self.start, self.end
            )
            .replace(" )", ")")));
        }
        if self.buf_len > 0
            && off >= self.buf_off
            && off + need <= self.buf_off + self.buf_len as u64
        {
            let rel = (off - self.buf_off) as usize;
            return Ok(&self.buf[rel..rel + need as usize]);
        }
        let keep = if off >= self.buf_off && off < self.buf_off + self.buf_len as u64 {
            let rel = (off - self.buf_off) as usize;
            self.buf.copy_within(rel..self.buf_len, 0);
            self.buf_len - rel
        } else {
            0
        };
        self.buf_off = off;
        let target = if off + need <= self.plan {
            self.chunk.max(need).min(self.plan - off)
        } else {
            let chunk = self.past_chunk.min(self.chunk);
            self.past_chunk = chunk.saturating_mul(2);
            chunk.max(need).min(self.end - off)
        } as usize;
        self.buf.resize(target, 0);
        let n = self
            .reader
            .read_window(&mut self.buf[keep..], off + keep as u64)?;
        self.buf_len = keep + n;
        if (self.buf_len as u64) < need {
            return Err(bad(&format!(
                "mkv frame window: short read at offset {off} ({} of {need} bytes)",
                self.buf_len
            )));
        }
        Ok(&self.buf[..need as usize])
    }
    fn read_id(&mut self, pos: u64, end: u64) -> Result<(u32, usize), Error> {
        let b = self.fill(pos, (end - pos).min(4))?;
        ebml::Cursor::over(b).read_id()
    }
    /// Where the element whose size field is at `pos` ends, by that field
    /// alone: `u64::MAX` for an unknown size.
    fn element_end(&mut self, pos: u64) -> Result<u64, Error> {
        let b = self.fill(pos, (self.end - pos).min(8))?;
        let (val, n) = ebml::Cursor::over(b).read_num(8, true)?;
        Ok(match ebml::is_unknown_size(val, n) {
            true => u64::MAX,
            false => (pos + n as u64).saturating_add(val),
        })
    }
    fn read_size(&mut self, pos: u64, end: u64, truncate: bool) -> Result<(u64, u64), Error> {
        let b = self.fill(pos, (end - pos).min(8))?;
        let (val, n) = ebml::Cursor::over(b).read_num(8, true)?;
        let payload = pos + n as u64;
        let size = if ebml::is_unknown_size(val, n) {
            end - payload
        } else if payload + val > end {
            if !truncate {
                return Err(Error::wrap(format!("ebml: bad data: ebml_read_size: size greater than the remaining stream bytes: {}", *ebml::ERR_BAD_DATA), &ebml::ERR_BAD_DATA));
            }
            end - payload
        } else {
            val
        };
        Ok((size, payload))
    }
}
fn bad(msg: &str) -> Error {
    Error::wrap(format!("{msg}: {}", *ERR_BAD_DATA), &ERR_BAD_DATA)
}

pub(super) fn parse_frame_window_stream(
    md: &mut BaseMetadata,
    reader: &mut dyn WindowReader,
    offset: u64,
    size: u64,
    chunk: u64,
) -> Result<(), Error> {
    let limit = offset + size;
    parse_frame_window_stream_with(md, reader, offset, size, limit, chunk, None, false).map(|_| ())
}

/// What a window parse tells besides the frames (see `CueWindow`).
pub(super) struct WindowTimes {
    pub min_pts_delays: Vec<i64>,
    pub end_keys: Vec<Option<u64>>,
    pub late_us: u64,
}

/// The streamed window parse with the cue-window options of [`FrameParser`]
/// (`pinned_min`, `raw`). `size` is the planner's: a byte count from the Cues,
/// which name a cluster and not always the block in it. A window ends where
/// its tracks do ([`ERR_ALL_DONE`]), so the parse goes on past `size`, up to
/// the file offset `limit`, until the end key and the other tracks' last
/// frames are found, or `FrameParser::past_plan` gives up on them.
#[allow(clippy::too_many_arguments)]
pub(super) fn parse_frame_window_stream_with(
    md: &mut BaseMetadata,
    reader: &mut dyn WindowReader,
    offset: u64,
    size: u64,
    limit: u64,
    chunk: u64,
    pinned_min: Option<Vec<i64>>,
    raw: bool,
) -> Result<WindowTimes, Error> {
    // The planner gives a window inside one cluster no bytes (`limit` holds).
    if limit <= offset {
        return Err(bad("mkv_read_frames: empty frame data"));
    }
    let mut parser = FrameParser::new(md);
    parser.buf_base = offset;
    parser.pinned_min = pinned_min;
    parser.raw = raw;
    let mut stream = WindowStream::new(reader, offset, size, chunk);
    stream.end = limit.max(stream.plan);
    parser.to_end = super::frames::reaches_end(&md.layout, stream.end);
    let mut pos = stream.start;
    while pos < stream.end {
        let (id, n) = stream.read_id(pos, stream.end)?;
        let (size, payload) = stream.read_size(pos + n as u64, stream.end, id == ID_CLUSTER)?;
        if id == ID_CLUSTER {
            // The cluster can go on past `stream.end`.
            let cluster_end = stream.element_end(pos + n as u64)?;
            let mut tc = 0;
            let blocks = (payload, payload + size, cluster_end);
            match parse_cluster_stream(&mut parser, &mut stream, blocks, &mut tc) {
                Ok(()) => parser.cluster_tcs.push(tc),
                Err(e) if e.is(&ERR_ALL_DONE) => {
                    parser.to_end = false;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        pos = payload + size;
    }
    // The end key's leading pictures lie past the window.
    let held = &stream.buf[..stream.buf_len];
    parser.peek_end_lead(md, held, stream.buf_off, Some(&mut *stream.reader))?;
    parser.finish_tracks(&md.default_durs);
    Ok(WindowTimes {
        min_pts_delays: parser.min_pts_delays(),
        end_keys: parser.end_keys(),
        late_us: parser.apply_to(md),
    })
}
fn parse_cluster_stream(
    parser: &mut FrameParser,
    stream: &mut WindowStream<'_>,
    (mut pos, end, cluster_end): (u64, u64, u64),
    tc: &mut u64,
) -> Result<(), Error> {
    while pos < end {
        let (id, n) = stream.read_id(pos, end)?;
        let (size, payload) = stream.read_size(
            pos + n as u64,
            end,
            id == ID_SIMPLE_BLOCK || id == ID_BLOCK_GROUP,
        )?;
        parser.block_end = super::frames::BlockEnd {
            next: payload + size,
            cluster_end,
            cluster_tc: *tc,
        };
        match id {
            ID_CLUSTER_TIMECODE => {
                if size > 8 {
                    return Err(Error::wrap(
                        format!(
                            "ebml: bad data: ebml_parse_element: invalid size for element: {}",
                            *ebml::ERR_BAD_DATA
                        ),
                        &ebml::ERR_BAD_DATA,
                    ));
                }
                *tc = stream
                    .fill(payload, size)?
                    .iter()
                    .fold(0, |v, b| v << 8 | *b as u64);
            }
            ID_SIMPLE_BLOCK => {
                parser.past_plan = payload + size > stream.plan;
                // The end key, and a track that has ended, need only the
                // head: past the plan the rest is not read.
                let head = if parser.past_plan { BLOCK_HEAD } else { size };
                let bytes = stream.fill(payload, size.min(head))?;
                if let Some(block) = parser.open_block(bytes, *tc, -1)? {
                    let bytes = stream.fill(payload, size)?;
                    parser.buf_base = payload;
                    parser.take_block(block, bytes, 0, 0)?;
                }
            }
            ID_BLOCK_GROUP => {
                parser.past_plan = payload + size > stream.plan;
                let bytes = stream.fill(payload, size)?;
                parser.buf_base = payload;
                parser.parse_block_group(&mut ebml::Cursor::over(bytes), bytes.len(), *tc)?;
            }
            _ => {}
        }
        pos = payload + size;
    }
    Ok(())
}

/// The subtitle blocks of the clusters in `[offset, offset + size)`, fed to
/// `parser` as [`parse_cluster_stream`] feeds them. Every element head is
/// read; only a subtitle block's payload is, so `chunk` (the read size) can be
/// small and the payload of a large frame is skipped.
pub(super) fn walk_subtitle_blocks(
    parser: &mut FrameParser,
    reader: &mut dyn WindowReader,
    offset: u64,
    size: u64,
    chunk: u64,
) -> Result<(), Error> {
    let mut stream = WindowStream::new(reader, offset, size, chunk);
    let mut pos = stream.start;
    while pos < stream.end {
        let (id, n) = stream.read_id(pos, stream.end)?;
        let (size, payload) = stream.read_size(pos + n as u64, stream.end, id == ID_CLUSTER)?;
        if id == ID_CLUSTER {
            walk_cluster(parser, &mut stream, payload, payload + size)?;
        }
        pos = payload + size;
    }
    Ok(())
}
fn walk_cluster(
    parser: &mut FrameParser,
    stream: &mut WindowStream<'_>,
    mut pos: u64,
    end: u64,
) -> Result<(), Error> {
    let mut tc = 0;
    let subs: std::collections::HashSet<u64> = parser.subs.keys().copied().collect();
    let subtitle = |stream: &mut WindowStream<'_>, at: u64, size: u64| -> Result<bool, Error> {
        let head = stream.fill(at, size.min(8))?;
        let (track, _) = ebml::Cursor::over(head)
            .read_num(8, true)
            .map_err(|e| Error::wrap(format!("mkv_parse_frame: track number: {e}"), &e))?;
        Ok(subs.contains(&track))
    };
    while pos < end {
        let (id, n) = stream.read_id(pos, end)?;
        let (size, payload) = stream.read_size(
            pos + n as u64,
            end,
            id == ID_SIMPLE_BLOCK || id == ID_BLOCK_GROUP,
        )?;
        match id {
            ID_CLUSTER_TIMECODE => {
                if size > 8 {
                    return Err(Error::wrap(
                        format!(
                            "ebml: bad data: ebml_parse_element: invalid size for element: {}",
                            *ebml::ERR_BAD_DATA
                        ),
                        &ebml::ERR_BAD_DATA,
                    ));
                }
                tc = stream
                    .fill(payload, size)?
                    .iter()
                    .fold(0, |v, b| v << 8 | *b as u64);
            }
            ID_SIMPLE_BLOCK if subtitle(stream, payload, size)? => {
                let bytes = stream.fill(payload, size)?;
                parser.buf_base = payload;
                parser.parse_block(bytes, 0, tc, -1, 0)?;
            }
            ID_BLOCK_GROUP => {
                let group_end = payload + size;
                let mut child = payload;
                let mut wanted = false;
                while child < group_end {
                    let (cid, cn) = stream.read_id(child, group_end)?;
                    let (csize, cpayload) =
                        stream.read_size(child + cn as u64, group_end, cid == ID_BLOCK)?;
                    if cid == ID_BLOCK {
                        wanted = subtitle(stream, cpayload, csize)?;
                        break;
                    }
                    child = cpayload + csize;
                }
                if wanted {
                    let bytes = stream.fill(payload, size)?;
                    parser.buf_base = payload;
                    parser.parse_block_group(&mut ebml::Cursor::over(bytes), bytes.len(), tc)?;
                }
            }
            _ => {}
        }
        pos = payload + size;
    }
    Ok(())
}

/// Reads of `read_first_blocks`: enough for the first blocks of every audio
/// track, and small next to a video frame that is skipped.
const FIRST_BLOCKS_CHUNK: u64 = 64 << 10;

/// Offer the blocks of the clusters in `[offset, offset + size)` to `visit`,
/// in file order, until it returns false: the track number, and a read of the
/// block's first frame (as stored). Only the heads of the others are read.
pub(super) fn read_first_blocks(
    reader: &mut dyn WindowReader,
    offset: u64,
    size: u64,
    mut visit: impl FnMut(u64, &mut dyn FnMut() -> Result<Vec<u8>, Error>) -> Result<bool, Error>,
) -> Result<(), Error> {
    let mut stream = WindowStream::new(reader, offset, size, FIRST_BLOCKS_CHUNK);
    let end = stream.end;
    let mut pos = stream.start;
    while pos < end {
        let (id, n) = stream.read_id(pos, end)?;
        let (size, payload) = stream.read_size(pos + n as u64, end, true)?;
        // The children of a cluster and of a block group come next.
        if id == ID_CLUSTER || id == ID_BLOCK_GROUP {
            pos = payload;
            continue;
        }
        if id == ID_SIMPLE_BLOCK || id == ID_BLOCK {
            let head = stream.fill(payload, size.min(BLOCK_HEAD))?;
            let (track, at) = ebml::Cursor::over(head).read_num(8, true)?;
            let flags = *head
                .get(at + 2)
                .ok_or_else(|| bad("mkv_parse_frame: block too small"))?;
            let more = visit(track, &mut || {
                let limit = u64::from(super::MAX_FIRST_FRAME);
                let block = &stream.fill(payload, size.min(limit))?[at + 3..];
                let (sizes, header) = super::lacing::parse_laces(block, flags)?;
                let first = sizes.first().copied().unwrap_or(0) as usize;
                Ok(block[header..].get(..first).unwrap_or_default().to_vec())
            })?;
            if !more {
                break;
            }
        }
        pos = payload + size;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        media,
        mkv::{
            frames,
            reader::{self, SourceTags},
        },
    };
    struct SliceReader<'a> {
        data: &'a [u8],
        start: u64,
        end: u64,
        calls: usize,
        read: usize,
    }
    impl WindowReader for SliceReader<'_> {
        fn read_window(&mut self, dst: &mut [u8], off: u64) -> Result<usize, Error> {
            if off < self.start || off >= self.end {
                return Err(Error::new(format!(
                    "read at {off} outside window [{},{})",
                    self.start, self.end
                )));
            }
            let n = dst.len().min((self.end - off) as usize);
            dst[..n].copy_from_slice(&self.data[off as usize..off as usize + n]);
            self.calls += 1;
            self.read += n;
            Ok(n)
        }
    }
    fn check_stream(data: &[u8], name: &str, generated: bool) {
        let params = media::ParseParams {
            clip_to: media::UNBOUNDED_CLIP_TO,
            max_frame_count: 1 << 20,
            max_frames_size: 1 << 60,
            parse_type: media::PARSE_FLAG_FRAMES_ALL
                | media::PARSE_FLAG_DURATION_LIMITS
                | media::PARSE_FLAG_INITIAL_PTS_DELAY
                | media::PARSE_FLAG_EXTRA_DATA
                | media::PARSE_FLAG_SAVE_RAW_ATOMS,
            codecs_mask: u64::MAX,
            ..Default::default()
        };
        let layout = reader::get_file_layout(data).unwrap();
        let parts = frames::metadata_parts(data, &layout, u64::MAX).unwrap();
        let mut md = reader::parse_metadata(&params, &parts, &SourceTags::default()).unwrap();
        md.start_time = 0;
        md.end_time = md.duration;
        md.max_frame_count = params.max_frame_count;
        let req = frames::get_read_frames_request(&md, md.start_time, md.end_time).unwrap();
        let size = req.size.min(data.len() as u64 - req.offset);
        if generated {
            let mut c =
                crate::ebml::Cursor::over(&data[req.offset as usize..(req.offset + size) as usize]);
            let mut clusters = 0;
            while c.pos < c.end {
                let Ok((id, _)) = c.read_id() else { break };
                let Ok(sz) = c.read_size(true) else { break };
                if id == ID_CLUSTER {
                    clusters += 1;
                }
                c.pos += sz as usize;
            }
            assert!(clusters >= 2, "{name}: expected multiple clusters");
        }
        let reference = frames::parse_all_impl(data, &params, &SourceTags::default()).unwrap();
        for chunk in [1, 13, 4093, 4094, 4095, 4096, 4097, 65536, 8 << 20] {
            let layout = reader::get_file_layout(data).unwrap();
            let parts = frames::metadata_parts(data, &layout, u64::MAX).unwrap();
            let mut md = reader::parse_metadata(&params, &parts, &SourceTags::default()).unwrap();
            md.start_time = 0;
            md.end_time = md.duration;
            md.max_frame_count = params.max_frame_count;
            let req = frames::get_read_frames_request(&md, md.start_time, md.end_time).unwrap();
            assert!(req.has_frames);
            md.start_time = req.start_time;
            md.end_time = req.end_time;
            md.read_offset = req.offset;
            let want = req.size.min(data.len() as u64 - req.offset);
            let mut r = SliceReader {
                data,
                start: req.offset,
                end: req.offset + want,
                calls: 0,
                read: 0,
            };
            parse_frame_window_stream(&mut md, &mut r, req.offset, want, chunk).unwrap();
            assert_eq!(md.tracks, reference.tracks, "{name} chunk {chunk}");
            assert_eq!(
                (md.duration, md.timescale),
                (reference.duration, reference.timescale)
            );
            assert!(r.read as u64 <= want);
            if chunk == 1 {
                assert!(r.calls > 1);
            }
        }
    }
}
