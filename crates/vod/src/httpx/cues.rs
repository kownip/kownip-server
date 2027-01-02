//! Cues-driven ("lazy") Matroska serving.
//!
//! The whole-file path (`load_container_tracks`) parses every cluster once to
//! build exact per-track frame tables. For a large Matroska file that is a read
//! of the whole file before the first byte is served (a 59 GB remux never
//! finishes probing). Above `Engine::set_mkv_cues_min_size` a Matroska file
//! with Cues is served the way nginx-vod-module serves Matroska instead:
//!
//! - **Load (probe, master and index playlists, DASH manifest, init):** the
//!   EBML header, SeekHead, Info, Tracks and Cues only. The tracks carry no
//!   frames; their timeline is the Info duration. A track whose codec
//!   parameters are not in the container (`first_frame_need`) also reads its
//!   first frame: block heads up to it, in the first two cue intervals.
//! - **Timeline constants (once per asset, on the first segment, init-free
//!   fMP4 index or transcode request):** the first two cue intervals are parsed
//!   as the whole-file path parses its window, and the per-track constants the
//!   whole-file path applies (the minimum presentation delay, `shift_tracks`'
//!   late start, `start_at_first_video_frame`'s shift and its dropped leading
//!   audio) are kept, so later windows land on the same timeline.
//! - **Segment:** the clusters from the cue at or before the segment start to
//!   the first cue at or after its end, plus the planner's extra bytes, planned
//!   through the Cues (`mkv_get_read_frames_request`). The extra bytes reach
//!   the frames after the end, which give the last frames their durations.
//!   They are an estimate: the read goes on until every track has its last
//!   frame (a key frame can be far into the cluster its cue names).
//!   The bytes the window read are kept with it (`WindowBytes`, up to
//!   `MAX_KEPT_WINDOW_BYTES`): the end-key peek and the segment's frames come
//!   from them, so a streamed source sends the window once.
//!
//! Policy for the files this cannot serve exactly:
//!
//! - **No Cues, unknown duration or unknown Segment size:** always the
//!   whole-file scan (there is nothing to plan a window from). Fine on local
//!   disk; a huge remote file without Cues stays slow to load.
//! - **Small files (below the threshold):** always the whole-file scan, so
//!   every output stays byte-identical to the goldens.
//! - **An index-store hit** (B2) is a whole-file asset and still wins.
//!
//! What a Cues-loaded asset loses against the whole-file scan:
//!
//! - Track bitrates are estimates (Segment size over duration, split by
//!   track) instead of the frame-table sum; the probe frame rate is 0.
//! - The init segments carry a 0 esds bitrate.
//! - The Info element's duration is the longest track's, which can be a
//!   subtitle or an audio track that is not served. A stream that long ends
//!   with a segment without frames: a player waits there and never ends, and
//!   a transcode answers 404 for it. So the probe reads the end of the file
//!   for each track's last frame (`MkvLazy::measure_last_frames`), the media
//!   server stores it with the probe, and a load to serve reads it back
//!   (`Engine::set_stored_probe`) and ends each track there
//!   (`MkvLazy::end_at_last_frames`). A file probed before that is served with
//!   the Info duration.
//! - The I-frames playlist needs every key frame: it answers 400.
//! - Embedded subtitles live in the clusters, so none is read at load. The
//!   manifests and the subtitle playlists offer every text track (SRT,
//!   ASS/SSA, WebVTT) by its codec, and an ASS/SSA head
//!   (`sub-tN-head.ass`) is its CodecPrivate, all with no read.
//!   - **Segments** (`seg-K-tN.vtt`, `seg-K-tN.ass`): every window read
//!     (`MkvLazy::window`) keeps the text subtitle blocks of the clusters it
//!     parsed, with their payloads, in the asset's harvest. A subtitle
//!     segment fills the harvest for its span from the cheapest source: the
//!     harvest already holds it (its video segment was read: no read), or
//!     the read of its video segment's window that is running (joined);
//!     else only the cued subtitle blocks whose CueTime is in the span and
//!     the heads of their clusters (`MkvLazy::read_cued_span`, a few small
//!     reads, once per span); else, when the Cues do not locate every text
//!     subtitle block, the window of the video segment with the same index.
//!     It serves the blocks that start in it, on the
//!     whole-file timeline: ASS rows as `ass_events` builds them, WebVTT as
//!     the whole-file load converts the blocks. A cue that started in an
//!     earlier segment is in that segment only (the whole-file WebVTT
//!     segments repeat it), so a client that seeks fetches the segments of
//!     `SUBTITLE_LOOKBACK_MS` before the target too; each of those reads its
//!     own cued blocks. A block without a duration ends at the next start
//!     in its segment. A segment of a transcode rendition uses the spans
//!     and windows of its own grid. The whole-file caps do not apply; a window whose
//!     payloads are over the per-window cap makes its track answer errors.
//!   - **PGS segments** (`seg-K-tN.sup`): the pictures of a track are too
//!     large to harvest from every window, so a segment reads its own track
//!     (`pictures.rs`).
//!   - **Whole documents** (`sub-tN.ass`, the DASH `sub-tN.vtt`): every
//!     block of the text subtitle tracks is read once
//!     (`mkv::Demuxer::read_subtitle_blocks`: the cued blocks, else a walk
//!     that reads only subtitle payloads), put on the whole-file timeline
//!     with the timeline constants, and converted as the whole-file load
//!     converts them; a request waits up to the subtitle wait for that build
//!     (then 503) and a failed read answers its error. Once built, a track
//!     the caps drop is no longer offered.
//! - Exactness assumes every key frame of the first track has a cue; a file
//!   that breaks this still plays, with boundaries on cue times.
use super::{FrameWindowReader, ReadCounters, WindowBytes};
use crate::{
    error::Result,
    media,
    source::{File, Id},
    subtitles::Doc,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    time::Instant,
};

/// The default `Engine::set_mkv_cues_min_size`: Matroska files at or above
/// this size load through their Cues.
pub const DEFAULT_MKV_CUES_MIN_SIZE: u64 = 256 << 20;

/// The default `Engine::set_subtitle_wait`: as long as a request waits for a
/// transcoded segment (`TranscodeOptions.segment_timeout`'s default).
pub const DEFAULT_SUBTITLE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The Cues-loaded state of a Matroska asset.
pub struct MkvLazy {
    pub base: Box<dyn media::BaseMetadata>,
    pub cues: crate::mkv::CueIndex,
    pub timeline: OnceLock<LazyTimeline>,
    /// Held while the timeline loads, so concurrent requests (a player asks
    /// for the video and subtitle playlists and segments at once) share one
    /// startup read instead of each reading the opening window. It guards no
    /// data, so a panicked load leaves nothing to repair: the lock is taken
    /// through its poison and the next caller loads again.
    timeline_load: Mutex<()>,
    /// The subtitle tracks, once built (see [`MkvLazy::claim_subtitles`]).
    pub subtitles: OnceLock<LazySubtitles>,
    /// Whether a build is running or the last one failed, so one build runs
    /// at a time and waiters join it. Each critical section replaces the
    /// value whole and runs nothing that can panic, so the value is
    /// consistent even through a poison; a build that panics is recorded as
    /// failed (`Engine::start_subtitle_build`).
    subtitle_build: Mutex<SubtitleBuild>,
    subtitle_built: Condvar,
    /// The windows being read, the last few read, and the text subtitle
    /// blocks every window read so far (see [`MkvLazy::window`]).
    windows: Mutex<WindowState>,
    window_read: Condvar,
    /// The picture subtitle segments being read and last read.
    pub pictures: super::PictureSpans,
}

/// How many window results an asset keeps: a video segment and the subtitle
/// requests of the same segment (and a player's retry) share one read.
const RECENT_WINDOWS: usize = 4;

/// The most file bytes the recent windows of one asset keep together, and
/// the most one window read holds while it runs: nothing is buffered that
/// could not be kept. They count in `MkvLazy::mem_bytes`, which the asset
/// cache measures again when each lease ends, so its byte cap sees them. The
/// newest window is kept first. A larger window (Cues far apart) keeps
/// nothing, and its segment reads its frames from the source again.
const MAX_KEPT_WINDOW_BYTES: usize = 64 << 20;

/// A window: its start and end in ms on the whole-file timeline (`None`: to
/// the end), as `segment_tracks` asks for it.
type WindowKey = (u64, Option<u64>);

#[derive(Default)]
struct WindowState {
    running: HashSet<WindowKey>,
    recent: VecDeque<(WindowKey, LazyWindow)>,
    harvest: Harvest,
    /// The cued subtitle reads running ([`MkvLazy::read_cued_span`]), by raw
    /// ms range.
    cue_reads: HashSet<(u64, u64)>,
    /// The Cues do not locate every text subtitle block: subtitle segments
    /// read windows.
    cues_unusable: bool,
}

/// A read that [`WindowState`] marks as running.
enum Mark {
    Window(WindowKey),
    CueRead((u64, u64)),
}

/// Clears the mark of a read that ends without clearing it itself: a read
/// that panicked. Its waiters wake and read again, as after a failed read;
/// without this they waited for a read that no longer runs.
struct RunningMark<'a> {
    lazy: &'a MkvLazy,
    mark: Option<Mark>,
}

impl Drop for RunningMark<'_> {
    fn drop(&mut self) {
        let Some(mark) = self.mark.take() else {
            return;
        };
        let mut state = self.lazy.windows();
        match mark {
            Mark::Window(key) => state.running.remove(&key),
            Mark::CueRead(key) => state.cue_reads.remove(&key),
        };
        drop(state);
        self.lazy.window_read.notify_all();
    }
}

/// The text subtitle blocks (SRT, ASS, SSA, WebVTT) the windows parsed, with
/// their payloads, on the raw cluster timeline.
#[derive(Default)]
struct Harvest {
    /// The raw ms ranges the windows parsed whole: sorted, disjoint.
    covered: Vec<(u64, u64)>,
    /// By track position: the blocks by file offset.
    tracks: HashMap<usize, BTreeMap<u64, HarvestBlock>>,
    /// About the memory of the blocks.
    bytes: usize,
    /// Tracks a window could not keep the payloads of (over the per-window
    /// payload cap): their segments answer an error.
    unreadable: HashSet<usize>,
}

struct HarvestBlock {
    start_ms: u32,
    duration_ms: u32,
    data: Vec<u8>,
}

/// What one window read found for the harvest.
struct WindowSubtitles {
    /// The raw ms range parsed whole: from the start cue to the end cue.
    covered: (u64, u64),
    tracks: Vec<(usize, media::Track)>,
}

/// The size at which the next window drops what the others left: a
/// segment reads it again. A 24-hour ASS track has a few MB; compressed blocks
/// can unpack to a thousand times their size.
const MAX_HARVEST_BYTES: usize = 64 << 20;

impl Harvest {
    fn add(&mut self, found: WindowSubtitles) {
        if self.bytes > MAX_HARVEST_BYTES {
            self.covered.clear();
            self.tracks.clear();
            self.bytes = 0;
        }
        for (pos, track) in found.tracks {
            let payloads = track
                .subtitle_payloads
                .filter(|p| p.len() == track.subtitle_blocks.len());
            let Some(payloads) =
                payloads.or_else(|| track.subtitle_blocks.is_empty().then(Vec::new))
            else {
                self.unreadable.insert(pos);
                continue;
            };
            if track.subtitle_truncated {
                self.unreadable.insert(pos);
                continue;
            }
            let blocks = self.tracks.entry(pos).or_default();
            for (b, data) in track.subtitle_blocks.into_iter().zip(payloads) {
                blocks.entry(b.offset).or_insert_with(|| {
                    self.bytes += data.len() + std::mem::size_of::<HarvestBlock>();
                    HarvestBlock {
                        start_ms: b.start_ms,
                        duration_ms: b.duration_ms,
                        data,
                    }
                });
            }
        }
        let (mut from, mut to) = found.covered;
        let mut merged = Vec::with_capacity(self.covered.len() + 1);
        for &(a, b) in &self.covered {
            if b < from || a > to {
                merged.push((a, b));
            } else {
                from = from.min(a);
                to = to.max(b);
            }
        }
        merged.push((from, to));
        merged.sort_unstable();
        self.covered = merged;
    }
}

/// The state of an asset's subtitle build before it succeeds.
#[derive(Debug, Default)]
enum SubtitleBuild {
    /// None has run, or a failure was answered to a waiter.
    #[default]
    Idle,
    Running,
    /// The last build failed; the next waiter answers this error.
    Failed(crate::error::Error),
}

/// What [`MkvLazy::wait_subtitles`] found.
pub enum SubtitleWait<'a> {
    Built(&'a LazySubtitles),
    /// No build is running: the caller starts one and waits again.
    Idle,
    /// The deadline passed while a build was still running.
    TimedOut,
}

/// The embedded subtitles of a Cues-loaded asset, as the whole-file load has
/// them.
#[derive(Debug)]
pub struct LazySubtitles {
    /// The asset's tracks; subtitle tracks carry their blocks on the
    /// whole-file timeline (no payloads).
    pub tracks: Vec<media::Track>,
    /// The converted text tracks (`extract_subtitle_docs`), by track index.
    pub docs: HashMap<usize, Doc>,
    /// How the blocks were found.
    pub source: crate::mkv::SubtitleSource,
}

impl WindowState {
    fn mem_bytes(&self) -> usize {
        let window = |(_, w): &(WindowKey, LazyWindow)| {
            super::track_bytes(&w.segment.tracks)
                + w.segment.pictures.mem_bytes()
                + w.bytes.as_ref().map_or(0, |b| b.len())
        };
        self.recent.iter().map(window).sum::<usize>() + self.harvest.bytes
    }

    /// Keep a window read as the newest, within `RECENT_WINDOWS` and, for
    /// the bytes, `limit`: older windows lose theirs first.
    fn keep(&mut self, key: WindowKey, window: LazyWindow, limit: usize) {
        self.recent.push_front((key, window));
        self.recent.truncate(RECENT_WINDOWS);
        let mut total = 0;
        for (_, w) in &mut self.recent {
            let Some(len) = w.bytes.as_ref().map(|b| b.len()) else {
                continue;
            };
            if total + len > limit {
                w.bytes = None;
            } else {
                total += len;
            }
        }
    }
}

impl std::fmt::Debug for MkvLazy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MkvLazy")
            .field("cues", &self.cues)
            .field("timeline", &self.timeline.get())
            .field("subtitles", &self.subtitles.get())
            .finish()
    }
}

/// Per-track constants that put a window's raw cluster timeline on the
/// whole-file timeline (all in the track's ticks).
#[derive(Clone, Debug, Default)]
pub struct LazyTimeline {
    /// Added to a raw decode time: `timeline_late - shift - start_shift`.
    pub offsets: Vec<i64>,
    /// The first decode time on the final timeline; earlier frames (audio
    /// before the first video frame) are dropped, as the whole-file path does.
    pub first_dts: Vec<u64>,
    /// The minimum presentation delay the whole-file path subtracts.
    pub min_pts: Vec<i64>,
    /// `presentation_origin_millis` of the whole-file tracks.
    pub origin_ms: u64,
    /// `served_start_millis` of the whole-file tracks.
    pub served_start_ms: u64,
    /// `timeline_late` / `start_shift` per track, for the served tracks.
    pub late: Vec<u64>,
    pub start_shift: Vec<u64>,
    /// The duration of each track's last frame, which no block follows: the
    /// track's DefaultDuration, or without one the mean of its first frames.
    pub last_durations: Vec<u64>,
    /// What the whole-file path adds to a subtitle block's `start_ms`
    /// (`shift_tracks`' late start, rounded up to ms) and then subtracts
    /// (`start_at_first_video_frame`'s shift, in ms).
    pub subtitle_late_ms: u64,
    pub subtitle_shift_ms: u64,
}

fn av(track: &media::Track) -> bool {
    track.media_info.media_type == media::MediaType::Video
        || track.media_info.media_type == media::MediaType::Audio
}

/// A subtitle track whose blocks a window keeps with their payloads.
fn text_subtitle(track: &media::Track) -> bool {
    track.media_info.media_type == media::MediaType::Subtitle
        && matches!(
            track.media_info.codec_id,
            media::CodecId::SRT
                | media::CodecId::ASS
                | media::CodecId::SSA
                | media::CodecId::WebVTT
        )
}

/// A subtitle block's raw cluster time in ms on the whole-file timeline, as
/// the whole-file load moves it: `shift_tracks`' late start, then
/// `start_at_first_video_frame`'s shift.
fn subtitle_time(tl: &LazyTimeline, timescale: u32, raw_ms: u64) -> u64 {
    let mut ms = raw_ms.min(u32::MAX as u64) as i64;
    if timescale != 0 {
        ms = (ms + tl.subtitle_late_ms as i64).max(0);
    }
    (ms as u64).saturating_sub(tl.subtitle_shift_ms)
}

/// The least raw cluster time in ms that [`subtitle_time`] maps to `ms` or
/// later: a block is in `[from, to)` on the subtitle timeline exactly when
/// its raw time is in `[raw_subtitle_ms(from), raw_subtitle_ms(to))`.
fn raw_subtitle_ms(tl: &LazyTimeline, timescale: u32, ms: u64) -> u64 {
    if ms == 0 {
        return 0;
    }
    let late = if timescale != 0 {
        tl.subtitle_late_ms
    } else {
        0
    };
    ms.saturating_add(tl.subtitle_shift_ms).saturating_sub(late)
}

/// The first time in `[from, to)` on the subtitle timeline of a track with
/// `timescale` that no range of `covered` (raw cluster ms, sorted and merged)
/// reaches. A range read from the start of the file covers from 0: the
/// late-start move can map raw 0 past 0, but no block is stored before the
/// first cluster, so nothing lies in between.
fn first_gap(
    covered: &[(u64, u64)],
    tl: &LazyTimeline,
    timescale: u32,
    from: u64,
    to: u64,
) -> Option<u64> {
    let mut at = from;
    for &(a, b) in covered {
        let a = if a == 0 {
            0
        } else {
            subtitle_time(tl, timescale, a)
        };
        let b = subtitle_time(tl, timescale, b);
        if at >= to {
            break;
        }
        if a > at {
            return Some(at);
        }
        at = at.max(b);
    }
    (at < to).then_some(at)
}

/// Build the frameless tracks of a Cues load. `tracks` are the metadata tracks.
#[allow(clippy::too_many_arguments)]
pub fn load_lazy(
    counters: &ReadCounters,
    logger: &crate::transcode::log::Logger,
    file: &dyn File,
    base: Box<dyn media::BaseMetadata>,
    cues: crate::mkv::CueIndex,
    mut tracks: media::TrackArray,
) -> Result<(media::TrackArray, MkvLazy)> {
    let lazy = MkvLazy {
        base,
        cues,
        timeline: OnceLock::new(),
        timeline_load: Mutex::new(()),
        subtitles: OnceLock::new(),
        subtitle_build: Mutex::new(SubtitleBuild::Idle),
        subtitle_built: Condvar::new(),
        windows: Mutex::default(),
        window_read: Condvar::new(),
        pictures: super::PictureSpans::default(),
    };
    let first = crate::mkv::Demuxer
        .read_first_frames(
            lazy.base.as_ref(),
            &mut reader(counters, file),
            file.size().max(0) as u64,
            lazy.cues.key_times.get(2).copied().unwrap_or(u64::MAX),
        )
        .map_err(super::map_demuxer_error)?;
    for (track, stored) in tracks.tracks.iter_mut().zip(first) {
        if let Some(stored) = stored {
            super::enrich_mkv_track(logger, track, &stored);
        }
    }
    for track in &mut tracks.tracks {
        track.frames.clear();
        track.subtitle_blocks.clear();
        track.subtitle_payloads = None;
        if av(track) {
            track.first_frame_time_offset = 0;
            track.total_frames_duration = lazy.cues.duration;
        }
    }
    estimate_bitrates(&mut tracks.tracks, &lazy.cues);
    Ok((tracks, lazy))
}

/// Split the Segment's average bitrate over the tracks that carry none.
fn estimate_bitrates(tracks: &mut [media::Track], cues: &crate::mkv::CueIndex) {
    if cues.duration == 0 || cues.timescale == 0 {
        return;
    }
    let total = (cues.segment_size as u128 * 8 * cues.timescale as u128 / cues.duration as u128)
        .min(u32::MAX as u128) as u64;
    let known: u64 = tracks
        .iter()
        .filter(|t| av(t))
        .map(|t| t.media_info.bitrate as u64)
        .sum();
    let mut rest = total.saturating_sub(known);
    // Audio without a declared rate: a nominal 128 kbit/s per channel pair.
    for track in tracks.iter_mut() {
        let info = &mut track.media_info;
        if info.media_type == media::MediaType::Audio && info.bitrate == 0 {
            let channels = info.audio.as_ref().map_or(2, |a| a.channels.max(1)) as u64;
            let guess = (128_000 * channels.div_ceil(2)).min(rest / 2);
            info.bitrate = guess as u32;
            rest -= guess;
        }
    }
    let unknown = tracks
        .iter()
        .filter(|t| t.media_info.media_type == media::MediaType::Video && t.media_info.bitrate == 0)
        .count() as u64;
    for track in tracks.iter_mut() {
        let info = &mut track.media_info;
        if info.media_type == media::MediaType::Video && info.bitrate == 0 {
            info.bitrate = (rest / unknown.max(1)) as u32;
        }
    }
}

fn reader<'a>(counters: &'a ReadCounters, file: &'a dyn File) -> FrameWindowReader<'a> {
    FrameWindowReader {
        counters,
        file,
        offset: 0,
        size: file.size().max(0) as u64,
        head: &[],
        kept: None,
    }
}

/// Parse the first two cue intervals exactly as the whole-file path parses
/// its window, and derive the timeline constants from them.
fn startup(
    counters: &ReadCounters,
    file: &dyn File,
    lazy: &MkvLazy,
    ignore_edit_list: bool,
) -> Result<(LazyTimeline, Vec<media::Track>)> {
    let keys = &lazy.cues.key_times;
    let end = keys.get(2).copied().unwrap_or(lazy.cues.duration);
    let mut r = reader(counters, file);
    let window = crate::mkv::Demuxer
        .read_cue_window(
            lazy.base.as_ref(),
            &mut r,
            0,
            end,
            file.size().max(0) as u64,
            None,
            false,
        )
        .map_err(super::map_demuxer_error)?;
    let mut tracks = window.tracks;
    if super::start_at_first_video_frame_applies(ignore_edit_list) {
        media::start_at_first_video_frame(&mut tracks);
    }
    let mut tl = LazyTimeline {
        origin_ms: super::presentation_origin_millis(&tracks),
        served_start_ms: super::served_start_millis(&tracks),
        subtitle_late_ms: window.late_us.div_ceil(1000),
        ..Default::default()
    };
    // The video track `start_at_first_video_frame` moved the set by: its
    // `start_shift` is the shift, in its own ticks.
    if let Some(video) = tracks.iter().find(|t| {
        t.media_info.media_type == media::MediaType::Video
            && !t.frames.is_empty()
            && t.media_info.timescale != 0
    }) {
        tl.subtitle_shift_ms =
            media::rescale_time(video.start_shift, video.media_info.timescale, 1000);
    }
    for (i, t) in tracks.iter().enumerate() {
        let min = window.min_pts_delays.get(i).copied().unwrap_or(0);
        let shift = min.min(0).unsigned_abs();
        tl.min_pts.push(min);
        tl.offsets
            .push(t.timeline_late as i64 - shift as i64 - t.start_shift as i64);
        tl.first_dts.push(if t.frames.is_empty() {
            0
        } else {
            t.first_frame_time_offset
        });
        tl.late.push(t.timeline_late);
        tl.start_shift.push(t.start_shift);
        let default = window.default_durs.get(i).copied().unwrap_or(0);
        let mean = t.total_frames_duration / (t.frames.len() as u64).max(1);
        tl.last_durations
            .push(if default != 0 { default } else { mean });
    }
    Ok((tl, tracks))
}

impl MkvLazy {
    /// The window state. A panic under this lock drops it (V-R1): it holds
    /// only the recent windows and the harvest, which a segment reads again,
    /// and the marks of running reads, whose waiters then read themselves.
    fn windows(&self) -> MutexGuard<'_, WindowState> {
        crate::poison::lock_or_reset(&self.windows)
    }

    /// Wait for `window_read` (at most `left`), with [`MkvLazy::windows`]'s
    /// handling of a poisoned lock.
    fn wait_windows<'a>(
        &'a self,
        state: MutexGuard<'a, WindowState>,
        left: Option<std::time::Duration>,
    ) -> MutexGuard<'a, WindowState> {
        let woken = match left {
            None => self.window_read.wait(state),
            Some(left) => match self.window_read.wait_timeout(state, left) {
                Ok((state, _)) => Ok(state),
                Err(poisoned) => Err(PoisonError::new(poisoned.into_inner().0)),
            },
        };
        crate::poison::reset_poisoned(&self.windows, woken)
    }

    /// About the memory of the Cues, the windows and the subtitles.
    pub fn mem_bytes(&self) -> usize {
        let windows = self.windows();
        self.cues.mem_bytes
            + windows.mem_bytes()
            + self.pictures.mem_bytes()
            + self.subtitles.get().map_or(0, |s| {
                super::track_bytes(&s.tracks) + s.docs.values().map(super::doc_bytes).sum::<usize>()
            })
    }

    /// The timeline constants, parsing the first cue intervals once.
    pub fn timeline(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        ignore_edit_list: bool,
    ) -> Result<&LazyTimeline> {
        if let Some(tl) = self.timeline.get() {
            return Ok(tl);
        }
        // One load at a time; a waiter finds the timeline set. A failed load
        // sets nothing, so the next caller tries again.
        let _loading = self.timeline_load.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tl) = self.timeline.get() {
            return Ok(tl);
        }
        let (tl, _) = startup(counters, file, self, ignore_edit_list)?;
        let _ = self.timeline.set(tl);
        Ok(self.timeline.get().expect("timeline was just set"))
    }

    /// Measure where the last frame of each video and audio track of
    /// `tracks` (this asset's frameless tracks) starts, into
    /// `media::Track::last_frame`: the transcode grid counts its segments from
    /// it ([`super::transcode_total_millis`]), as the Info duration can end
    /// past a segment boundary that no frame reaches. A probe measures it and
    /// the media server stores it with the probe.
    ///
    /// It reads the clusters of the last cue interval to the end of the file,
    /// then, for a track with no frame there (an audio track that ends early),
    /// earlier spans of cue intervals, each twice as long as the one before,
    /// until every track has a frame; a track with none in the whole file is
    /// `NoFrames`. The time is the block's own (the raw cluster timeline),
    /// which is the source's own timeline of a Matroska track.
    ///
    /// A file shorter than its Segment (cut off, or still being written), or
    /// a read that fails, is an error: nothing is measured.
    pub fn measure_last_frames(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        tracks: &mut [media::Track],
    ) -> Result<()> {
        let size = file.size().max(0) as u64;
        if size < self.cues.segment_end {
            return Err(super::source_failed(
                format!(
                    "the file is {size} bytes, shorter than its Matroska Segment ({} bytes): \
                     it was cut off",
                    self.cues.segment_end
                ),
                None,
            ));
        }
        let mut missing: Vec<usize> = (0..tracks.len()).filter(|&i| av(&tracks[i])).collect();
        let times = &self.cues.times;
        // The span read is `[times[lo], times[hi])`; `hi == times.len()` reads
        // to the end of the file.
        let mut hi = times.len();
        let mut span = 1usize;
        while !missing.is_empty() {
            let lo = hi.saturating_sub(span);
            let start = if lo == 0 { 0 } else { times[lo] };
            let end = times.get(hi).copied().unwrap_or(u64::MAX);
            let mut r = reader(counters, file);
            let window = crate::mkv::Demuxer
                .read_cue_window(self.base.as_ref(), &mut r, start, end, size, None, true)
                .map_err(super::map_demuxer_error)?;
            let mut left = Vec::with_capacity(missing.len());
            for i in missing {
                let min = window.min_pts_delays.get(i).copied().unwrap_or(0);
                match window.tracks.get(i) {
                    Some(raw) if !raw.frames.is_empty() => {
                        let start = raw_last_start(raw, min)?;
                        tracks[i].last_frame = Some(media::LastFrame::Starts(start));
                    }
                    _ => left.push(i),
                }
            }
            missing = left;
            if lo == 0 {
                break;
            }
            hi = lo;
            span = span.saturating_mul(2);
        }
        for i in missing {
            tracks[i].last_frame = Some(media::LastFrame::NoFrames);
        }
        Ok(())
    }

    /// End each video and audio track of `tracks` (this asset's frameless
    /// tracks) with its last frame, where `media::Track::last_frame` says it
    /// is, on the timeline the tracks are served on. Until then a track ends
    /// where the Info duration does, which counts every track of the file: a
    /// subtitle past the end of the film, or an audio track nobody selected,
    /// gave the stream an end without frames that a player waits for.
    ///
    /// The last frame in decode order starts at the last block's time plus the
    /// track's offset: a Matroska track's decode times are its blocks' times
    /// in order. A track whose `last_frame` is not known keeps the Info
    /// duration.
    pub fn end_at_last_frames(&self, tl: &LazyTimeline, tracks: &mut [media::Track]) {
        let at = |values: &[u64], i: usize| values.get(i).copied().unwrap_or(0);
        for (i, track) in tracks.iter_mut().enumerate().filter(|(_, t)| av(t)) {
            let Some(last) = track.last_frame else {
                continue;
            };
            let duration = media::frame_ticks(at(&tl.last_durations, i)).max(1);
            let served = match last {
                media::LastFrame::NoFrames => None,
                media::LastFrame::Starts(start) => start
                    .checked_add(tl.offsets.get(i).copied().unwrap_or(0))
                    .and_then(|start| u64::try_from(start).ok())
                    // The frames before the first served one are dropped.
                    .filter(|&start| start >= at(&tl.first_dts, i)),
            };
            track.timeline_late = at(&tl.late, i);
            track.start_shift = at(&tl.start_shift, i);
            match served.and_then(|start| start.checked_add(u64::from(duration))) {
                Some(end) => {
                    track.total_frames_duration = end;
                    track.last_frame_duration = duration;
                }
                None => {
                    track.total_frames_duration = 0;
                    track.last_frame = Some(media::LastFrame::NoFrames);
                }
            }
        }
    }

    /// Claim the subtitle build: true when the caller must run
    /// [`MkvLazy::build_subtitles`] and hand the result to
    /// [`MkvLazy::finish_subtitles`]; false when the tracks are built or a
    /// build is already running (the caller joins it with
    /// [`MkvLazy::wait_subtitles`]). A failed build is started again.
    pub fn claim_subtitles(&self) -> bool {
        if self.subtitles.get().is_some() {
            return false;
        }
        let mut state = self
            .subtitle_build
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.subtitles.get().is_some() || matches!(*state, SubtitleBuild::Running) {
            return false;
        }
        *state = SubtitleBuild::Running;
        true
    }

    /// Record the result of a claimed build and wake its waiters.
    pub fn finish_subtitles(&self, result: Result<LazySubtitles>) {
        let mut state = self
            .subtitle_build
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *state = match result {
            Ok(subs) => {
                let _ = self.subtitles.set(subs);
                SubtitleBuild::Idle
            }
            Err(error) => SubtitleBuild::Failed(error),
        };
        self.subtitle_built.notify_all();
    }

    /// Wait until `deadline` for the running build. A failed build answers
    /// its error once; the next caller starts a new build.
    pub fn wait_subtitles(&self, deadline: Instant) -> Result<SubtitleWait<'_>> {
        let mut state = self
            .subtitle_build
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(subs) = self.subtitles.get() {
                return Ok(SubtitleWait::Built(subs));
            }
            match std::mem::take(&mut *state) {
                SubtitleBuild::Idle => return Ok(SubtitleWait::Idle),
                SubtitleBuild::Failed(error) => return Err(error),
                SubtitleBuild::Running => *state = SubtitleBuild::Running,
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(SubtitleWait::TimedOut);
            }
            state = self
                .subtitle_built
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Read and convert the subtitle tracks (see the module notes). `skeleton`
    /// is the asset's tracks. Call it only after a successful
    /// [`MkvLazy::claim_subtitles`].
    #[allow(clippy::too_many_arguments)]
    pub fn build_subtitles(
        &self,
        counters: &ReadCounters,
        logger: &crate::transcode::log::Logger,
        file: &dyn File,
        id: &Id,
        skeleton: &[media::Track],
        ignore_edit_list: bool,
    ) -> Result<LazySubtitles> {
        let tl = self.timeline(counters, file, ignore_edit_list)?;
        let mut r = reader(counters, file);
        let (raw, source) = crate::mkv::Demuxer
            .read_subtitle_blocks(self.base.as_ref(), &mut r, file.size().max(0) as u64)
            .map_err(super::map_demuxer_error)?;
        let mut tracks = skeleton.to_vec();
        for (track, raw) in tracks.iter_mut().zip(raw) {
            if track.media_info.media_type != media::MediaType::Subtitle {
                continue;
            }
            track.subtitle_blocks = raw.subtitle_blocks;
            track.subtitle_truncated = raw.subtitle_truncated;
            track.subtitle_payloads = raw.subtitle_payloads;
            // The whole-file order: `shift_tracks`, then
            // `start_at_first_video_frame`.
            let scale = track.media_info.timescale;
            for b in &mut track.subtitle_blocks {
                b.start_ms = media::frame_ticks(subtitle_time(tl, scale, b.start_ms as u64));
            }
        }
        let docs = super::extract_subtitle_docs(counters, logger, file, id, &tracks);
        // The raw route (`sub-tN.ass`) builds its body from the ASS and SSA
        // payloads: they were read here, so they stay (each track is under
        // the byte cap or not served). Reading them again costs a second pass
        // over the file, which on an on-demand file is a second download.
        for track in &mut tracks {
            if !matches!(
                track.media_info.codec_id,
                media::CodecId::ASS | media::CodecId::SSA
            ) {
                track.subtitle_payloads = None;
            }
        }
        Ok(LazySubtitles {
            tracks,
            docs,
            source,
        })
    }

    /// The spans between the key cues, in ms, and about how many bytes of video
    /// a playlist has for each: the clusters there, less the nominal rate of
    /// the other tracks, and 3 % for the container.
    pub fn key_spans(&self, tracks: &[media::Track]) -> (Vec<u64>, Vec<u64>) {
        let cues = &self.cues;
        let ms = |ticks| media::rescale_time(ticks, cues.timescale.max(1), 1000);
        let others: u64 = tracks
            .iter()
            .filter(|t| t.media_info.media_type == media::MediaType::Audio)
            .map(|t| u64::from(t.media_info.bitrate))
            .sum();
        // A cue can name any place: one before its predecessor's or past the
        // Segment has no bytes, so the sizes add up to the file's at most.
        let mut last = 0;
        let places = cues.key_positions.iter().map(|&at| {
            last = at.min(cues.segment_size).max(last);
            last
        });
        let mut keys: Vec<(u64, u64)> = cues.key_times.iter().copied().zip(places).collect();
        keys.push((cues.duration, cues.segment_size));
        keys.windows(2)
            .map(|pair| {
                let [(start, from), (end, to)] = [pair[0], pair[1]];
                let (span, bytes) = (ms(end).saturating_sub(ms(start)), to - from);
                let audio = others.saturating_mul(span) / 8000;
                let video = bytes.saturating_sub(audio).max(bytes / 2);
                (span, video * 103 / 100)
            })
            .unzip()
    }

    /// The key-frame grid (`key_frame_grid`'s shape) from the cue times of
    /// the first video track, on the final timeline.
    pub fn key_frame_grid(&self, tracks: &[media::Track]) -> Option<crate::segment::KeyFrames> {
        let tl = self.timeline.get()?;
        let (vi, video) = tracks
            .iter()
            .enumerate()
            .find(|(_, t)| t.media_info.media_type == media::MediaType::Video)?;
        let scale = video.media_info.timescale;
        let offset = *tl.offsets.get(vi)?;
        let at = |raw: u64| (raw as i64 + offset).max(0) as u64;
        let at_ms = |raw: u64| grid_ms(raw, offset, scale);
        let first = *self.cues.key_times.first()?;
        if scale == 0 || at(first) != 0 {
            return None;
        }
        let bounds: Vec<u64> = self.cues.key_times.iter().map(|&k| at_ms(k)).collect();
        if bounds.len() < 2 {
            return None;
        }
        let mut durations: Vec<u32> = bounds.windows(2).map(|p| (p[1] - p[0]) as u32).collect();
        let end = match video.last_frame {
            Some(_) => media::ticks_to_milliseconds(video.total_frames_duration, scale),
            None => at_ms(self.cues.duration),
        };
        durations.push(end.saturating_sub(*bounds.last().unwrap()) as u32);
        // These are the times that the keys show at, so none has a lead.
        Some(crate::segment::KeyFrames {
            first: bounds[0] as i64,
            durations,
            leads: Vec::new(),
        })
    }

    /// The key cue (raw ticks) whose key-frame grid boundary is `ms`, for the
    /// video track with timeline offset `offset`: `ms` comes from the grid,
    /// which rounds each cue the same way, so a grid boundary always finds
    /// its cue. `None` for a time that is not a grid boundary.
    fn grid_key(&self, offset: i64, scale: u32, ms: u64) -> Option<u64> {
        let keys = &self.cues.key_times;
        let at = keys.partition_point(|&k| grid_ms(k, offset, scale) < ms);
        keys.get(at)
            .copied()
            .filter(|&k| grid_ms(k, offset, scale) == ms)
    }

    /// The frames of `[start_ms, end_ms)` (`None`: to the end) for every
    /// track, read once per window: a request for a window another request is
    /// reading waits for that read (until `deadline`, then 503), and the last
    /// `RECENT_WINDOWS` results are kept. Every read adds its text subtitle
    /// blocks to the asset's harvest ([`MkvLazy::harvested`]). A failed read
    /// answers its error to the reader; its waiters read again.
    #[allow(clippy::too_many_arguments)]
    pub fn window(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        tl: &LazyTimeline,
        skeleton: &[media::Track],
        start_ms: u64,
        end_ms: Option<u64>,
        deadline: Option<Instant>,
    ) -> Result<LazyWindow> {
        let key = (start_ms, end_ms);
        let mut state = self.windows();
        loop {
            if let Some(at) = state.recent.iter().position(|(k, _)| *k == key) {
                let hit = state.recent.remove(at).expect("position is in range");
                let tracks = hit.1.clone();
                state.recent.push_front(hit);
                return Ok(tracks);
            }
            if !state.running.contains(&key) {
                break;
            }
            state = match deadline {
                None => self.wait_windows(state, None),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(super::still_reading(format!(
                            "the window at {start_ms} ms is still being read"
                        )));
                    }
                    self.wait_windows(state, Some(left))
                }
            };
        }
        state.running.insert(key);
        drop(state);
        let mut mark = RunningMark {
            lazy: self,
            mark: Some(Mark::Window(key)),
        };
        let result = self.read_window(counters, file, tl, skeleton, start_ms, end_ms);
        let mut state = self.windows();
        state.running.remove(&key);
        mark.mark = None;
        let out = result.map(|(segment, found, bytes)| {
            #[cfg(test)]
            crate::poison::hooks::fire("mkv window harvest");
            state.harvest.add(found);
            let window = LazyWindow {
                segment: Arc::new(segment),
                bytes: bytes.map(Arc::new),
            };
            state.keep(key, window.clone(), MAX_KEPT_WINDOW_BYTES);
            window
        });
        drop(state);
        self.window_read.notify_all();
        out
    }

    /// The bytes each recent window keeps, newest first, and their limit.
    #[cfg(test)]
    pub fn kept_window_bytes(&self) -> (Vec<usize>, usize) {
        let state = self.windows();
        let kept = state.recent.iter();
        let kept = kept.map(|(_, w)| w.bytes.as_ref().map_or(0, |b| b.len()));
        (kept.collect(), MAX_KEPT_WINDOW_BYTES)
    }

    /// Whether a read of the window `[start_ms, end_ms)` is running.
    pub fn window_running(&self, start_ms: u64, end_ms: Option<u64>) -> bool {
        let state = self.windows();
        state.running.contains(&(start_ms, end_ms))
    }

    /// Add the text subtitle blocks whose start on the whole-file timeline of
    /// `track` is in `[from, to)` to the harvest by reading only those blocks
    /// through the Cues (and the heads of their clusters), once: a request for
    /// a span another request is reading waits for that read (until
    /// `deadline`, then 503). The harvest then answers exactly what a window
    /// read over the span would. `Ok(false)` when the Cues do not locate
    /// every text subtitle block of the file (remembered: the caller reads
    /// windows).
    #[allow(clippy::too_many_arguments)]
    pub fn read_cued_span(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        tl: &LazyTimeline,
        skeleton: &[media::Track],
        track: &media::Track,
        from: u64,
        to: u64,
        deadline: Instant,
    ) -> Result<bool> {
        let timescale = track.media_info.timescale;
        let key = (
            raw_subtitle_ms(tl, timescale, from),
            raw_subtitle_ms(tl, timescale, to),
        );
        let mut state = self.windows();
        loop {
            if state.cues_unusable {
                return Ok(false);
            }
            if first_gap(&state.harvest.covered, tl, timescale, from, to).is_none() {
                return Ok(true);
            }
            if !state.cue_reads.contains(&key) {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(super::still_reading(format!(
                    "the subtitle blocks at {from} ms are still being read"
                )));
            }
            state = self.wait_windows(state, Some(left));
        }
        state.cue_reads.insert(key);
        drop(state);
        let mut mark = RunningMark {
            lazy: self,
            mark: Some(Mark::CueRead(key)),
        };
        let mut r = reader(counters, file);
        let result = crate::mkv::Demuxer
            .read_cued_subtitle_span(
                self.base.as_ref(),
                &mut r,
                file.size().max(0) as u64,
                key.0,
                key.1,
            )
            .map_err(super::map_demuxer_error);
        let mut state = self.windows();
        state.cue_reads.remove(&key);
        mark.mark = None;
        let out = match result {
            Ok(Some(raw)) => {
                let tracks = skeleton
                    .iter()
                    .zip(raw)
                    .enumerate()
                    .filter(|(_, (t, _))| text_subtitle(t))
                    .map(|(i, (_, raw))| (i, raw))
                    .collect();
                state.harvest.add(WindowSubtitles {
                    covered: key,
                    tracks,
                });
                Ok(true)
            }
            Ok(None) => {
                state.cues_unusable = true;
                Ok(false)
            }
            Err(e) => Err(e),
        };
        drop(state);
        self.window_read.notify_all();
        out
    }

    /// The windows kept, newest first.
    pub fn recent_windows(&self) -> Vec<LazyWindow> {
        let state = self.windows();
        state.recent.iter().map(|(_, w)| w.clone()).collect()
    }

    /// The first time in `[from, to)` (whole-file timeline of `track`) that
    /// none of `windows` parsed.
    pub fn picture_gap(
        tl: &LazyTimeline,
        track: &media::Track,
        windows: &[LazyWindow],
        from: u64,
        to: u64,
    ) -> Option<u64> {
        let mut covered: Vec<_> = windows.iter().map(|w| w.segment.pictures.covered).collect();
        covered.sort_unstable();
        first_gap(&covered, tl, track.media_info.timescale, from, to)
    }

    /// Where the blocks of the PGS track at `position` that start in
    /// `[from, to)` on the whole-file timeline are, in file order, on that
    /// timeline, as `windows` found them. `None` when one of them has more
    /// than a parse records.
    pub fn placed_pictures(
        tl: &LazyTimeline,
        track: &media::Track,
        position: usize,
        windows: &[LazyWindow],
        from: u64,
        to: u64,
    ) -> Option<Vec<media::SubtitleBlock>> {
        let mut found = BTreeMap::new();
        let tracks = windows.iter().flat_map(|w| &w.segment.pictures.tracks);
        for placed in tracks.filter(|t| t.position == position) {
            if placed.truncated {
                return None;
            }
            for b in &placed.blocks {
                let start = subtitle_time(tl, track.media_info.timescale, u64::from(b.start_ms));
                if (from..to).contains(&start) {
                    let start_ms = media::frame_ticks(start);
                    found.insert(b.offset, media::SubtitleBlock { start_ms, ..*b });
                }
            }
        }
        Some(found.into_values().collect())
    }

    /// The blocks of the PGS track at `position` that start in `[from, to)` on
    /// the whole-file timeline, read through the Cues alone: the blocks and
    /// the heads of their clusters. `None` when the Cues do not locate them
    /// (remembered: the caller reads windows).
    pub fn read_cued_pictures(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        tl: &LazyTimeline,
        track: &media::Track,
        position: usize,
        (from, to): (u64, u64),
    ) -> Result<Option<super::Pictures>> {
        let timescale = track.media_info.timescale;
        let raw = crate::mkv::Demuxer
            .read_cued_track_span(
                self.base.as_ref(),
                &mut reader(counters, file),
                file.size().max(0) as u64,
                position,
                raw_subtitle_ms(tl, timescale, from),
                raw_subtitle_ms(tl, timescale, to),
            )
            // A status is the source's own. The rest is a block that does not
            // parse: the track is there, so it is no 404.
            .map_err(|e| match super::status_code(&e) {
                500 => crate::error::Error::new(format!("subtitle track {}: {e}", track.index + 1)),
                _ => e,
            })?;
        let Some(raw) = raw else {
            self.pictures.set_uncued(position);
            return Ok(None);
        };
        if raw.subtitle_truncated {
            return Ok(Some(super::Pictures::OverCap));
        }
        let payloads = raw.subtitle_payloads.unwrap_or_default();
        if payloads.len() != raw.subtitle_blocks.len() {
            return Err(crate::error::Error::new(format!(
                "subtitle track {}: a block is cut short",
                track.index + 1
            )));
        }
        let blocks = raw.subtitle_blocks.iter().zip(payloads);
        Ok(Some(super::Pictures::Blocks(Arc::new(
            blocks
                .map(|(b, data)| crate::subtitles::Block {
                    start_ms: subtitle_time(tl, timescale, u64::from(b.start_ms)) as i64,
                    duration_ms: i64::from(b.duration_ms),
                    data,
                })
                .collect(),
        ))))
    }

    /// The harvested blocks of the subtitle track at `pos` whose start on the
    /// whole-file timeline is in `[from, to)`, in file order, on that
    /// timeline. `Err` when a window could not keep the track's payloads.
    pub fn harvested(
        &self,
        tl: &LazyTimeline,
        track: &media::Track,
        pos: usize,
        from: u64,
        to: u64,
    ) -> Result<Vec<crate::subtitles::Block>> {
        let state = self.windows();
        if state.harvest.unreadable.contains(&pos) {
            return Err(crate::error::Error::new(format!(
                "subtitle track {}: a window's subtitle payloads are over the cap",
                track.index + 1
            )));
        }
        let end = to.min(self.subtitle_end(tl, track));
        let timescale = track.media_info.timescale;
        if first_gap(&state.harvest.covered, tl, timescale, from, end).is_some() {
            return Err(super::still_reading(
                "the subtitle blocks made room for another segment's",
            ));
        }
        let Some(blocks) = state.harvest.tracks.get(&pos) else {
            return Ok(Vec::new());
        };
        Ok(blocks
            .values()
            .filter_map(|b| {
                let start = subtitle_time(tl, track.media_info.timescale, b.start_ms as u64);
                (from..to)
                    .contains(&start)
                    .then(|| crate::subtitles::Block {
                        start_ms: start as i64,
                        duration_ms: b.duration_ms as i64,
                        data: b.data.clone(),
                    })
            })
            .collect())
    }

    /// The first time in `[from, to)` (whole-file timeline of `track`) no
    /// window has parsed, or `None` when the windows read so far cover it.
    pub fn harvest_gap(
        &self,
        tl: &LazyTimeline,
        track: &media::Track,
        from: u64,
        to: u64,
    ) -> Option<u64> {
        let state = self.windows();
        first_gap(
            &state.harvest.covered,
            tl,
            track.media_info.timescale,
            from,
            to,
        )
    }

    /// The end of the file in ms on the whole-file timeline of `track`.
    pub fn subtitle_end(&self, tl: &LazyTimeline, track: &media::Track) -> u64 {
        let end = media::rescale_time(self.cues.duration, self.cues.timescale, 1000);
        subtitle_time(tl, track.media_info.timescale, end)
    }

    /// Read and normalise the frames of `[start_ms, end_ms)` (`None`: to the
    /// end) for every track. Tracks keep the metadata of `skeleton`; the text
    /// subtitle blocks of the clusters read come back apart.
    ///
    /// `start_ms` and `end_ms` are key cue times (on the key-frame grid) or
    /// nominal times. The key-frame grid puts a boundary at a key's
    /// presentation time (its cue); the whole-file grid puts it at the key's
    /// decode time, earlier by the key's open-GOP lead. The segment also
    /// carries the decode times of the keys at `start_ms` and `end_ms` (see
    /// [`CueSegment`]).
    fn read_window(
        &self,
        counters: &ReadCounters,
        file: &dyn File,
        tl: &LazyTimeline,
        skeleton: &[media::Track],
        start_ms: u64,
        end_ms: Option<u64>,
    ) -> Result<(CueSegment, WindowSubtitles, Option<WindowBytes>)> {
        let scale = self.cues.timescale;
        let to_ticks = |ms: u64| media::milliseconds_to_ticks(ms, scale);
        #[cfg(test)]
        crate::poison::hooks::fire("mkv window read");
        let offsets: Vec<i64> = skeleton
            .iter()
            .enumerate()
            .filter(|(_, t)| av(t))
            .map(|(i, _)| tl.offsets.get(i).copied().unwrap_or(0))
            .collect();
        let max_off = offsets.iter().copied().max().unwrap_or(0);
        let min_off = offsets.iter().copied().min().unwrap_or(0);
        // The earliest raw time any track needs (`to_ticks` rounds down).
        let s_raw = (to_ticks(start_ms) as i64 - max_off).max(0) as u64;
        let times = &self.cues.times;
        let at = times.iter().rposition(|&t| t <= s_raw);
        // The planner reads up to the first cue at or after the latest raw
        // time any track needs (rounded up), plus its extra bytes: enough for
        // the successor of the segment's last frame, which gives its duration.
        let end = match end_ms {
            None => u64::MAX,
            Some(e) => {
                let ticks = (e * scale as u64).div_ceil(1000) as i64;
                (ticks - min_off).max(0) as u64
            }
        };
        let mut end = end.min(self.cues.duration);
        // One read of the window serves the parse, the end-key peek and the
        // segment's frames (and the second parse of a late start or an early
        // end).
        let mut r = FrameWindowReader {
            kept: Some(WindowBytes::new(MAX_KEPT_WINDOW_BYTES)),
            ..reader(counters, file)
        };
        let mut read = |start, end| {
            crate::mkv::Demuxer
                .read_cue_window(
                    self.base.as_ref(),
                    &mut r,
                    start,
                    end,
                    file.size().max(0) as u64,
                    Some(tl.min_pts.clone()),
                    true,
                )
                .map_err(super::map_demuxer_error)
        };
        let mut read_from = at.map_or(0, |i| times[i]);
        let mut window = read(read_from, end)?;
        // A track other than the first whose window starts a frame or more
        // (and under a second) after the raw time the segment needs from it
        // lost frames stored before the start cue's cluster (a laced audio
        // block that began in the previous cluster): read once more from the
        // cue before.
        let late = |window: &crate::mkv::CueWindow| {
            let start = to_ticks(start_ms) as i64;
            let av_tracks = skeleton.iter().zip(&window.tracks).enumerate();
            av_tracks
                .filter(|(_, (t, _))| av(t))
                .skip(1)
                .any(|(i, (_, raw))| {
                    let need = start - tl.offsets.get(i).copied().unwrap_or(0);
                    let first = raw.first_frame_time_offset as i64;
                    raw.frames.first().is_some_and(|f| {
                        (f.duration as i64..scale as i64).contains(&(first - need))
                    })
                })
        };
        if let Some(i) = at.filter(|&i| i > 0 && late(&window)) {
            read_from = times[i - 1];
            window = read(read_from, end)?;
        }
        // An open-GOP key decodes before the time its cue names, by its lead.
        // The window ends at such a key, and the segment (not on the
        // key-frame grid, which ends at that key too) can go on past the time
        // the key decodes at: read on to the next key. That window holds a
        // picture at or after `end`, so it is long enough, but for a picture
        // whose length does not fit 32 bits: reading on would not end there.
        let video = skeleton
            .iter()
            .position(|t| t.media_info.media_type == media::MediaType::Video);
        let on_grid = |e| {
            video.is_some_and(|i| {
                let offset = tl.offsets.get(i).copied().unwrap_or(0);
                let scale = skeleton[i].media_info.timescale;
                self.grid_key(offset, scale, e).is_some()
            })
        };
        if let Some(e) = end_ms.filter(|&e| !on_grid(e)) {
            let need = (e * scale as u64).div_ceil(1000) as i64;
            let closed_early = |window: &crate::mkv::CueWindow| {
                let keys = window.tracks.iter().zip(&window.end_keys).enumerate();
                keys.filter_map(|(i, (raw, key))| {
                    let to = raw.first_frame_time_offset + raw.total_frames_duration;
                    let offset = tl.offsets.get(i).copied().unwrap_or(0);
                    key.filter(|_| !raw.frames.is_empty() && to as i64 + offset < need)
                })
                .max()
            };
            if let Some(key) = closed_early(&window).filter(|&k| k >= end) {
                end = key + 1;
                window = read(read_from, end)?;
            }
        }
        let bytes = r.kept.take().filter(|b| !b.is_empty());
        // The planner reads every cluster up to the first cue at or after
        // `end`: those clusters are parsed whole, so the harvest is complete
        // for the raw range from the start cue to that cue.
        let read_to = times
            .iter()
            .copied()
            .find(|&t| t >= end)
            .unwrap_or(self.cues.duration)
            .min(self.cues.duration);
        let to_ms = |t: u64| media::rescale_time(t, self.cues.timescale, 1000);
        let mut found = WindowSubtitles {
            covered: (to_ms(read_from), to_ms(read_to)),
            tracks: Vec::new(),
        };
        let mut pictures = super::WindowPictures {
            covered: found.covered,
            tracks: Vec::new(),
        };
        let mut out = Vec::with_capacity(skeleton.len());
        let mut keys = None;
        let mins = std::mem::take(&mut window.min_pts_delays);
        for (i, (base, raw)) in skeleton.iter().zip(window.tracks).enumerate() {
            let mut track = base.clone();
            track.frames.clear();
            track.last_frame = None;
            track.last_frame_duration = 0;
            track.timeline_late = tl.late.get(i).copied().unwrap_or(0);
            track.start_shift = tl.start_shift.get(i).copied().unwrap_or(0);
            if text_subtitle(base) {
                found.tracks.push((i, raw));
                track.total_frames_duration = 0;
                out.push(track);
                continue;
            }
            if base.media_info.codec_id == media::CodecId::PGS {
                pictures.tracks.push(super::PlacedTrack {
                    position: i,
                    blocks: raw.subtitle_blocks,
                    truncated: raw.subtitle_truncated,
                });
                track.total_frames_duration = 0;
                out.push(track);
                continue;
            }
            if !av(base) || raw.frames.is_empty() {
                track.total_frames_duration = 0;
                out.push(track);
                continue;
            }
            let offset = tl.offsets.get(i).copied().unwrap_or(0);
            let floor = tl.first_dts.get(i).copied().unwrap_or(0);
            if keys.is_none() && base.media_info.media_type == media::MediaType::Video {
                let min = mins.get(i).copied().unwrap_or(0);
                let scale = base.media_info.timescale;
                let start_key = self.grid_key(offset, scale, start_ms);
                let end_key = end_ms.and_then(|e| self.grid_key(offset, scale, e));
                keys = Some(KeyBounds::of(
                    &raw,
                    offset,
                    min,
                    start_key,
                    end_key,
                    end_ms.is_some(),
                )?);
            }
            let mut dts = raw.first_frame_time_offset as i64 + offset;
            let mut frames = raw.frames.into_iter().peekable();
            while let Some(f) = frames.peek() {
                if dts >= floor as i64 {
                    break;
                }
                dts += f.duration as i64;
                frames.next();
            }
            track.frames = frames.collect();
            track.first_frame_time_offset = dts.max(0) as u64;
            track.total_frames_duration = track.frames.iter().map(|f| f.duration as u64).sum();
            // A track that ends inside the window has no frame after its last
            // one, whose duration the parse then takes from the next cluster:
            // it ends where the track does.
            if base.last_frame_duration != 0 {
                let end = track.first_frame_time_offset + track.total_frames_duration;
                let past = end.saturating_sub(base.total_frames_duration);
                if let Some(last) = track.frames.last_mut() {
                    if past > 0 && past < u64::from(last.duration) {
                        last.duration -= past as u32;
                        track.total_frames_duration -= past;
                    }
                }
            }
            track.frame_count = track.frames.len() as u32;
            track.key_frame_count = track.frames.iter().filter(|f| f.key_frame != 0).count() as u32;
            track.total_frames_size = track.frames.iter().map(|f| f.size as u64).sum();
            out.push(track);
        }
        let keys = keys.unwrap_or_default();
        let segment = CueSegment {
            tracks: out,
            key_start_ms: keys.start,
            key_end_ms: keys.end,
            pictures,
        };
        Ok((segment, found, bytes))
    }
}

/// Where the frame of a raw window track (`read_cue_window` with `raw` and no
/// pinned minimum) that presents last starts, in the track's ticks: a
/// frame's raw presentation time, the block's timestamp, is its decode time
/// plus its delay plus `min`, the delay the window took off every frame (see
/// [`KeyBounds::of`]). The track has frames; a time that does not fit an
/// `i64` comes from a broken file: a bad-data error.
fn raw_last_start(raw: &media::Track, min: i64) -> Result<i64> {
    let mut dts = i128::from(raw.first_frame_time_offset);
    let mut last = i128::MIN;
    for f in &raw.frames {
        last = last.max(dts + i128::from(f.pts_delay as i32) + i128::from(min));
        dts += i128::from(f.duration);
    }
    i64::try_from(last).map_err(|_| {
        super::map_demuxer_error(crate::error::Error::wrap(
            format!(
                "mkv window: the last frame's time overflows: {}",
                *crate::mkv::ERR_BAD_DATA
            ),
            &crate::mkv::ERR_BAD_DATA,
        ))
    })
}

/// A raw cue time (ticks of `scale`) on the key-frame grid, in ms: plus the
/// video track's timeline offset, never below 0.
fn grid_ms(raw: u64, offset: i64, scale: u32) -> u64 {
    media::ticks_to_milliseconds((raw as i64 + offset).max(0) as u64, scale)
}

/// The frames of one Cues window ([`MkvLazy::window`]), and the decode
/// times (ms, on the final timeline) of the video key frames at its start and
/// end key cues: where the whole-file key-frame grid bounds the same segment.
/// `None` when the window holds no such key (`start_ms` and `end_ms` were not
/// key cue times); `key_end_ms` is also `None` for a window to the end.
/// A window read: its frames and, while kept, the file bytes it read.
#[derive(Clone, Debug)]
pub struct LazyWindow {
    pub segment: Arc<CueSegment>,
    pub bytes: Option<Arc<WindowBytes>>,
}

#[derive(Debug, Default)]
pub struct CueSegment {
    pub tracks: Vec<media::Track>,
    pub key_start_ms: Option<u64>,
    pub key_end_ms: Option<u64>,
    /// Where the PGS blocks of the clusters read are.
    pub pictures: super::WindowPictures,
}

#[derive(Default)]
struct KeyBounds {
    start: Option<u64>,
    end: Option<u64>,
}

impl KeyBounds {
    /// Find the key frames of a raw video window whose presentation time is
    /// the key cue `start_key` or `end_key` (raw ticks, `MkvLazy::grid_key`),
    /// and return their decode times in ms on the final timeline (`offset`
    /// added). The match is on ticks, so no rounding can miss it. A key's raw
    /// presentation time, the cluster time its cue holds, is its decode time
    /// plus its delay plus `min`, the delay the window took off every frame. A window ends just
    /// before its end key, so when that key is not in it, its decode time is
    /// where the window's frames end (`place_frames`).
    /// Times that do not fit an `i64` come from a broken file: a bad-data
    /// error.
    fn of(
        raw: &media::Track,
        offset: i64,
        min: i64,
        start_key: Option<u64>,
        end_key: Option<u64>,
        bounded: bool,
    ) -> Result<Self> {
        let bad = || {
            super::map_demuxer_error(crate::error::Error::wrap(
                format!(
                    "mkv window: a key frame time overflows: {}",
                    *crate::mkv::ERR_BAD_DATA
                ),
                &crate::mkv::ERR_BAD_DATA,
            ))
        };
        let scale = raw.media_info.timescale;
        let ms = |t: i64| media::ticks_to_milliseconds(t.max(0) as u64, scale);
        let mut out = Self::default();
        let mut dts = i64::try_from(raw.first_frame_time_offset).map_err(|_| bad())?;
        for f in &raw.frames {
            if f.key_frame != 0 {
                let pts = dts
                    .checked_add(f.pts_delay as i32 as i64)
                    .and_then(|t| t.checked_add(min))
                    .ok_or_else(bad)?;
                let pts = u64::try_from(pts).ok();
                let decode = ms(dts.checked_add(offset).ok_or_else(bad)?);
                if pts.is_some() && pts == start_key && out.start.is_none() {
                    out.start = Some(decode);
                } else if pts.is_some() && pts == end_key && out.end.is_none() {
                    out.end = Some(decode);
                }
            }
            dts = dts.checked_add(f.duration as i64).ok_or_else(bad)?;
        }
        if out.start.is_some() && out.end.is_none() && bounded {
            out.end = Some(ms(dts.checked_add(offset).ok_or_else(bad)?));
        }
        Ok(out)
    }
}

/// `presentation_origin_millis` for any asset. A Cues-loaded asset has no
/// frames at load, and the value must not change once its timeline is read
/// (it is part of the transcode stream key), so it is the first key cue: the
/// first video frame to present, for a closed first GOP.
pub fn asset_presentation_origin_millis(asset: &super::Asset) -> u64 {
    match &asset.mkv_lazy {
        Some(lazy) if lazy.cues.timescale != 0 => lazy
            .cues
            .key_times
            .first()
            .map_or(0, |&t| media::rescale_time(t, lazy.cues.timescale, 1000)),
        Some(_) => 0,
        None => super::presentation_origin_millis(&asset.tracks),
    }
}

#[cfg(test)]
mod harvest_tests {
    use super::*;

    fn track(blocks: &[(u64, u32)], payloads: Option<usize>, truncated: bool) -> media::Track {
        media::Track {
            subtitle_blocks: blocks
                .iter()
                .map(|&(offset, start_ms)| media::SubtitleBlock {
                    offset,
                    size: 1,
                    start_ms,
                    duration_ms: 100,
                })
                .collect(),
            subtitle_payloads: payloads.map(|n| vec![b"x".to_vec(); n]),
            subtitle_truncated: truncated,
            ..Default::default()
        }
    }

    /// A key frame time past `i64` (a broken file) is a bad-data error, not
    /// an overflow panic.
    #[test]
    fn key_bounds_overflow_is_bad_data() {
        let mut raw = media::Track::default();
        raw.media_info.timescale = 1000;
        raw.frames = vec![media::Frame {
            key_frame: 1,
            duration: 40,
            ..Default::default()
        }];
        raw.first_frame_time_offset = i64::MAX as u64;
        assert!(KeyBounds::of(&raw, 1, 0, None, None, false).is_err());
        raw.first_frame_time_offset = u64::MAX;
        assert!(KeyBounds::of(&raw, 0, 0, None, None, false).is_err());
        raw.first_frame_time_offset = 1000;
        let keys = KeyBounds::of(&raw, 0, 0, Some(1000), Some(2000), true).unwrap();
        assert_eq!((keys.start, keys.end), (Some(1000), Some(1040)));
    }
    fn window(bytes: usize) -> LazyWindow {
        let mut kept = WindowBytes::new(usize::MAX);
        kept.add(0, &vec![0; bytes]);
        LazyWindow {
            segment: Arc::new(CueSegment::default()),
            bytes: Some(Arc::new(kept)),
        }
    }

    #[test]
    fn gap_from_the_start_of_the_file() {
        let tl = LazyTimeline {
            subtitle_late_ms: 42,
            ..Default::default()
        };
        assert_eq!(first_gap(&[(0, 4000)], &tl, 1000, 0, 4000), None);
        assert_eq!(first_gap(&[(0, 4000)], &tl, 1000, 0, 5000), Some(4042));
        assert_eq!(first_gap(&[(100, 4000)], &tl, 1000, 0, 4000), Some(0));
        assert_eq!(
            first_gap(&[(0, 2000), (3000, 6000)], &tl, 1000, 0, 6000),
            Some(2042)
        );
        let shifted = LazyTimeline {
            subtitle_late_ms: 42,
            subtitle_shift_ms: 42,
            ..Default::default()
        };
        assert_eq!(first_gap(&[(0, 4000)], &shifted, 1000, 0, 4000), None);
    }

    /// Windows add their blocks once each (by file offset) and merge what
    /// they cover; a track a window could not keep the payloads of is
    /// unreadable from then on.
    #[test]
    fn windows_merge_into_the_harvest() {
        let mut h = Harvest::default();
        h.add(WindowSubtitles {
            covered: (0, 4000),
            tracks: vec![(2, track(&[(10, 500), (20, 3000)], Some(2), false))],
        });
        h.add(WindowSubtitles {
            covered: (3000, 8000),
            tracks: vec![
                (2, track(&[(20, 3000), (30, 6000)], Some(2), false)),
                (3, track(&[(40, 6500)], None, false)),
                (4, track(&[(50, 7000)], Some(1), true)),
                (5, track(&[], None, false)),
            ],
        });
        h.add(WindowSubtitles {
            covered: (12000, 16000),
            tracks: Vec::new(),
        });
        assert_eq!(h.covered, vec![(0, 8000), (12000, 16000)]);
        let offsets: Vec<_> = h.tracks[&2].keys().copied().collect();
        assert_eq!(offsets, vec![10, 20, 30]);
        assert!(h.tracks[&5].is_empty());
        let mut unreadable: Vec<_> = h.unreadable.iter().copied().collect();
        unreadable.sort_unstable();
        assert_eq!(unreadable, vec![3, 4]);
    }

    #[test]
    fn a_full_harvest_starts_again() {
        let window = |from: u64, len: usize| {
            let mut t = track(&[(from, 0)], Some(1), false);
            t.subtitle_payloads = Some(vec![vec![0; len]]);
            WindowSubtitles {
                covered: (from, from + 10),
                tracks: vec![(2, t)],
            }
        };
        let mut h = Harvest::default();
        h.add(window(0, MAX_HARVEST_BYTES));
        h.add(window(20, 1));
        assert_eq!(h.covered, [(20, 30)]);
        h.add(window(40, 1));
        assert_eq!(h.covered, [(20, 30), (40, 50)]);
        assert_eq!(h.tracks[&2].len(), 2);
    }
}
