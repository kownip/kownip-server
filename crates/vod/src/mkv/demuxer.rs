use super::{frames, reader, window_stream, ERR_BAD_DATA, ERR_BAD_REQUEST};
use crate::{error::Error, media};

pub struct Demuxer;
pub struct MkvBaseMetadata {
    pub(super) inner: std::sync::Mutex<reader::BaseMetadata>,
}
impl MkvBaseMetadata {
    /// The metadata. Frames are parsed under this lock only into the metadata
    /// of a load that is running, which nothing else holds: a panic there ends
    /// that load, and the metadata with it. The metadata a Cues-loaded asset
    /// keeps is only read and cloned under the lock. So a poisoned lock means
    /// a half-parsed metadata set (V-R1): answer an error, never its contents.
    pub(super) fn md(&self) -> Result<std::sync::MutexGuard<'_, reader::BaseMetadata>, Error> {
        self.inner.lock().map_err(|_| {
            err_bad(
                "mkv: the metadata is unusable after a panic in its parse",
                &ERR_BAD_DATA,
            )
        })
    }
}
impl media::BaseMetadata for MkvBaseMetadata {
    // No tracks and no duration for a poisoned set (see `md`): the caller
    // then refuses the file.
    fn tracks(&self) -> Vec<media::Track> {
        self.md().map(|md| md.tracks.clone()).unwrap_or_default()
    }
    fn duration_and_timescale(&self) -> (u64, u32) {
        self.md()
            .map(|md| (md.duration, md.timescale))
            .unwrap_or_default()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
fn err_bad(message: &str, kind: &Error) -> Error {
    Error::wrap(format!("{message}: {kind}"), kind)
}
fn track_array(tracks: Vec<media::Track>) -> media::TrackArray {
    let mut out = media::TrackArray {
        total_track_count: tracks.len() as u32,
        tracks,
        ..Default::default()
    };
    for t in &out.tracks {
        out.track_count[t.media_info.media_type.0 as usize] += 1;
    }
    out
}
impl media::Demuxer for Demuxer {
    fn id(&self) -> media::FormatId {
        media::FormatId::MKV
    }
    fn name(&self) -> &'static str {
        "mkv"
    }
    fn init_metadata_reader(
        &self,
        buf: &[u8],
        max: u64,
    ) -> Result<Box<dyn media::MetadataReader>, Error> {
        Ok(Box::new(reader::MetadataReader::new(buf, max)?))
    }
    fn parse_metadata(
        &self,
        p: &media::ParseParams,
        parts: Vec<Vec<u8>>,
    ) -> Result<Box<dyn media::BaseMetadata>, Error> {
        Ok(Box::new(MkvBaseMetadata {
            inner: std::sync::Mutex::new(reader::parse_metadata(
                p,
                &parts,
                &reader::SourceTags::default(),
            )?),
        }))
    }
    fn read_frames(
        &self,
        p: &media::ParseParams,
        base: &dyn media::BaseMetadata,
        _seg: &dyn media::SegmenterConf,
        _cache: &mut dyn media::ReadCacheState,
        frame_data: Option<&[u8]>,
    ) -> (media::TrackArray, media::ReadRequest, Result<(), Error>) {
        let empty = media::TrackArray::default();
        let request = media::ReadRequest::default();
        let Some(base) = base.as_any().downcast_ref::<MkvBaseMetadata>() else {
            return (
                empty,
                request,
                Err(err_bad("mkv_read_frames: bad base metadata", &ERR_BAD_DATA)),
            );
        };
        let mut md = match base.md() {
            Ok(md) => md,
            Err(e) => return (empty, request, Err(e)),
        };
        if let Some(window) = frame_data {
            if window.is_empty() {
                return (
                    empty,
                    request,
                    Err(err_bad("mkv_read_frames: empty frame data", &ERR_BAD_DATA)),
                );
            }
            let offset = md.read_offset;
            if let Err(e) = frames::parse_frame_window(window, &mut md, offset) {
                return (empty, request, Err(e));
            }
            md.frame_window = window.to_vec();
            return (track_array(md.tracks.clone()), request, Ok(()));
        }
        if md.parse_frames {
            return (
                empty,
                request,
                Err(err_bad(
                    "mkv_read_frames: missing frame data",
                    &ERR_BAD_DATA,
                )),
            );
        }
        let (scale, start, end) = if let Some(r) = p.range {
            (
                if r.timescale == 0 { 1000 } else { r.timescale },
                r.start,
                r.end,
            )
        } else {
            (
                1000,
                0,
                media::ticks_to_milliseconds(md.duration, md.timescale),
            )
        };
        md.start_time = media::rescale_time(start, scale, md.timescale);
        md.end_time = media::rescale_time(end, scale, md.timescale);
        md.max_frame_count = if p.max_frame_count == 0 {
            u32::MAX
        } else {
            p.max_frame_count
        };
        md.parse_frames = true;
        let req = match frames::get_read_frames_request(&md, md.start_time, md.end_time) {
            Ok(v) => v,
            Err(e) => return (empty, request, Err(e)),
        };
        if !req.has_frames {
            return (track_array(md.tracks.clone()), request, Ok(()));
        }
        md.start_time = req.start_time;
        md.end_time = req.end_time;
        md.read_offset = req.offset;
        if p.max_frames_size != 0 && req.size > p.max_frames_size {
            return (
                empty,
                request,
                Err(err_bad(
                    "mkv_prepare_read_frames_request: read size exceeds the limit",
                    &ERR_BAD_REQUEST,
                )),
            );
        }
        (
            empty,
            media::ReadRequest {
                offset: req.offset,
                size: req.size,
                ..Default::default()
            },
            Err(media::ERR_AGAIN.clone()),
        )
    }
}
impl Demuxer {
    /// Takes the tracks out of `base`: their frame tables can have 500 MB.
    pub fn read_frames_window(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn window_stream::WindowReader,
        offset: u64,
        size: u64,
    ) -> Result<media::TrackArray, Error> {
        let base = base
            .as_any()
            .downcast_ref::<MkvBaseMetadata>()
            .ok_or_else(|| err_bad("mkv_read_frames: bad base metadata", &ERR_BAD_DATA))?;
        let mut md = base.md()?;
        #[cfg(test)]
        crate::poison::hooks::fire("mkv frame parse");
        md.read_offset = offset;
        window_stream::parse_frame_window_stream(&mut md, r, offset, size, 0)?;
        Ok(track_array(std::mem::take(&mut md.tracks)))
    }
}

/// What a Cues-driven load needs from the Matroska metadata alone: the Info
/// duration and the cue points, with no cluster read.
#[derive(Clone, Debug, Default)]
pub struct CueIndex {
    /// Ticks per second of every track's timeline.
    pub timescale: u32,
    /// The Info duration, in `timescale` ticks.
    pub duration: u64,
    /// The Segment payload size (the clusters plus the metadata sections).
    pub segment_size: u64,
    /// Where the Segment ends in the file: a file shorter than this was cut
    /// off (or is still being written).
    pub segment_end: u64,
    /// Cue times of the first video track (or `times` when no video track
    /// has cues), sorted and deduplicated, in `timescale` ticks.
    pub key_times: Vec<u64>,
    /// Where the cluster of each of `key_times` starts in the Segment.
    pub key_positions: Vec<u64>,
    /// Every cue time of a video or audio track, sorted and deduplicated.
    pub times: Vec<u64>,
    /// The memory of the cue points, here and in the metadata.
    pub mem_bytes: usize,
}

/// One planned and parsed cue window (see [`Demuxer::read_cue_window`]).
#[derive(Clone, Debug, Default)]
pub struct CueWindow {
    /// Every track of the file, in metadata order; only frames inside the
    /// window are present.
    pub tracks: Vec<media::Track>,
    /// The minimum presentation delay each track's window used.
    pub min_pts_delays: Vec<i64>,
    /// The key frame after each track's last frame (source ticks). `None`
    /// for a track that the window holds to its end.
    pub end_keys: Vec<Option<u64>>,
    /// Each track's DefaultDuration in its ticks; 0 when it has none.
    pub default_durs: Vec<u64>,
    /// The byte range read.
    pub offset: u64,
    pub size: u64,
    /// `shift_tracks`' late start in microseconds (0 for a raw window).
    pub late_us: u64,
}

impl Demuxer {
    /// The cue points and duration of a parsed metadata set. `None` when the
    /// file has no Cues of a video or audio track, its duration is unknown,
    /// or its Segment size is unknown: such a file can only be served from a
    /// whole-file scan.
    pub fn cue_index(&self, base: &dyn media::BaseMetadata) -> Option<CueIndex> {
        let base = base.as_any().downcast_ref::<MkvBaseMetadata>()?;
        let md = base.md().ok()?;
        if md.cues.is_empty() || md.duration_unknown || md.layout.segment_size == 0 {
            return None;
        }
        let video = md
            .tracks
            .iter()
            .filter(|t| t.media_info.media_type == media::MediaType::Video)
            .map(|t| t.media_info.track_id as u64)
            .find(|id| md.cues.iter().any(|c| c.track == *id));
        // Subtitle cues are left out, as the planner leaves them out
        // (`frames::get_read_frames_request`): a window starts and ends on a
        // video or audio cue.
        let mut times: Vec<u64> = md
            .cues
            .iter()
            .filter(|c| !frames::is_subtitle_track(&md, c.track))
            .map(|c| c.time)
            .collect();
        if times.is_empty() {
            return None;
        }
        times.sort_unstable();
        times.dedup();
        let mut keys: Vec<(u64, u64)> = md
            .cues
            .iter()
            .filter(|c| match video {
                Some(id) => c.track == id,
                None => !frames::is_subtitle_track(&md, c.track),
            })
            .map(|c| (c.time, c.cluster_pos))
            .collect();
        keys.sort_unstable();
        keys.dedup_by_key(|k| k.0);
        let (key_times, key_positions): (Vec<_>, Vec<_>) = keys.into_iter().unzip();
        Some(CueIndex {
            mem_bytes: size_of_val(&md.cues[..])
                + size_of_val(&key_times[..])
                + size_of_val(&key_positions[..])
                + size_of_val(&times[..]),
            timescale: md.timescale,
            duration: md.duration,
            segment_size: md.layout.segment_size,
            segment_end: md
                .layout
                .position_reference
                .saturating_add(md.layout.segment_size),
            key_times,
            key_positions,
            times,
        })
    }

    /// The first frame, as stored, of every track that needs it
    /// (`first_frame_need`), in metadata order: read from the clusters before
    /// the cue at or after `end`. `None` for the other tracks, and for one with
    /// no frame there.
    pub fn read_first_frames(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn window_stream::WindowReader,
        file_size: u64,
        end: u64,
    ) -> Result<Vec<Option<Vec<u8>>>, Error> {
        let base = base
            .as_any()
            .downcast_ref::<MkvBaseMetadata>()
            .ok_or_else(|| err_bad("mkv_read_frames: bad base metadata", &ERR_BAD_DATA))?;
        let mut md = base.md()?.clone();
        md.max_frame_count = media::max_frame_count(file_size);
        md.parse_frames = true;
        let mut wanted: Vec<_> = md
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| super::first_frame_need(&t.media_info) > 0)
            .map(|(i, t)| (u64::from(t.media_info.track_id), i))
            .collect();
        let mut out = vec![None; md.tracks.len()];
        if wanted.is_empty() {
            return Ok(out);
        }
        let req = frames::get_read_frames_request(&md, 0, end)?;
        if req.has_frames && req.offset < file_size {
            let size = req.size.min(file_size - req.offset);
            window_stream::read_first_blocks(r, req.offset, size, |track, frame| {
                if let Some(at) = wanted.iter().position(|w| w.0 == track) {
                    out[wanted.swap_remove(at).1] = Some(frame()?);
                }
                Ok(!wanted.is_empty())
            })?;
        }
        Ok(out)
    }

    /// Plan a frame window for `[start, end)` (source ticks) through the Cues,
    /// as nginx-vod-module's `mkv_get_read_frames_request` does, and parse
    /// only those clusters. The window starts at the first cue at or after
    /// `start` and stops at the first key frame of the first track at or
    /// after the first cue at or after `end`.
    ///
    /// `pinned_min` replaces each track's window-local minimum presentation
    /// delay (`place_frames`); `raw` leaves the cluster timeline
    /// unshifted. With neither, the window is parsed exactly as the
    /// whole-file path parses its (single) window. `base` is not modified.
    pub fn read_cue_window(
        &self,
        base: &dyn media::BaseMetadata,
        r: &mut dyn window_stream::WindowReader,
        start: u64,
        end: u64,
        file_size: u64,
        pinned_min: Option<Vec<i64>>,
        raw: bool,
    ) -> Result<CueWindow, Error> {
        let base = base
            .as_any()
            .downcast_ref::<MkvBaseMetadata>()
            .ok_or_else(|| err_bad("mkv_read_frames: bad base metadata", &ERR_BAD_DATA))?;
        let mut md = base.md()?.clone();
        md.frame_window = Vec::new();
        for t in &mut md.tracks {
            t.frames.clear();
            t.subtitle_blocks.clear();
        }
        md.max_frame_count = media::max_frame_count(file_size);
        md.parse_frames = true;
        let req = frames::get_read_frames_request(&md, start, end)?;
        if !req.has_frames || req.offset >= file_size {
            return Ok(CueWindow {
                tracks: md.tracks,
                min_pts_delays: Vec::new(),
                end_keys: Vec::new(),
                default_durs: md.default_durs,
                offset: req.offset,
                size: 0,
                late_us: 0,
            });
        }
        let size = req.size.min(file_size - req.offset);
        md.start_time = req.start_time;
        md.end_time = req.end_time;
        md.read_offset = req.offset;
        let segment_end = md
            .layout
            .position_reference
            .saturating_add(md.layout.segment_size);
        let times = window_stream::parse_frame_window_stream_with(
            &mut md,
            r,
            req.offset,
            size,
            segment_end.min(file_size),
            0,
            pinned_min,
            raw,
        )?;
        Ok(CueWindow {
            tracks: md.tracks,
            min_pts_delays: times.min_pts_delays,
            end_keys: times.end_keys,
            default_durs: md.default_durs,
            offset: req.offset,
            size,
            late_us: times.late_us,
        })
    }
}

pub struct MemoryReader<'a> {
    buf: &'a [u8],
    base: u64,
    off: usize,
    size: usize,
    remaining: u32,
    reuse_ok: bool,
}
impl<'a> MemoryReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self::new_at(buf, 0)
    }
    pub fn new_at(buf: &'a [u8], base: u64) -> Self {
        Self {
            buf,
            base,
            off: 0,
            size: 0,
            remaining: 0,
            reuse_ok: true,
        }
    }
}
impl media::FrameReader for MemoryReader<'_> {
    fn start_frame(&mut self, f: &media::Frame, _hint: i32) {
        // Before the buffer is past its end: `read` refuses it.
        self.off = f
            .offset
            .checked_sub(self.base)
            .map_or(usize::MAX, |off| off as usize);
        self.size = f.size as usize;
        self.remaining = f.size;
    }
    fn read(&mut self) -> Result<(Vec<u8>, bool), Error> {
        if self.remaining == 0 {
            return Ok((vec![], true));
        }
        let Some(end) = self.off.checked_add(self.size) else {
            return Err(err_bad("mkv memory read out of range", &ERR_BAD_DATA));
        };
        if end > self.buf.len() {
            return Err(err_bad("mkv memory read out of range", &ERR_BAD_DATA));
        }
        self.remaining = 0;
        Ok((self.buf[self.off..end].to_vec(), true))
    }
    fn disable_buffer_reuse(&mut self) {
        self.reuse_ok = false;
    }
    fn skip_frames(&mut self, _n: u32) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus(name: &str) -> Vec<u8> {
        let root = std::env::var_os("VOD_TEST_CORPUS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/files")
            });
        std::fs::read(root.join(name)).unwrap()
    }
    struct Seg;
    impl media::SegmenterConf for Seg {
        fn align_to_key_frames(&self) -> bool {
            false
        }
        fn parse_type(&self) -> u32 {
            0
        }
    }
    struct Cache;
    impl media::ReadCacheState for Cache {
        fn reset(&mut self) {}
    }
}
