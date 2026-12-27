//! Metadata cache, source-handle leases, and LRU eviction.
use super::LoadedFile;
use crate::{
    context::CancelFunc,
    gotime::Time,
    media,
    source::{File, Id},
    subtitles,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// Parsed metadata paired with the source identity it came from.
pub struct Asset {
    pub id: Id,
    /// Go's `File.Version()` for the source this asset came from. It is part of
    /// `StreamKey`, so the transcode stream hash and the init-cache key depend
    /// on it (Go's `httpx.AssetVersion`). On unix it is
    /// `size-mtime_nanos-inode`, so it must come from the File, not be rebuilt
    /// from `file_size`/`mod_time` (that would drop the inode and part company
    /// with Go).
    pub version: String,
    pub file_size: i64,
    pub mod_time: Time,
    pub data: Vec<u8>,
    pub frame_window: Vec<u8>,
    pub has_stss: bool,
    pub format: media::FormatId,
    pub doc_type: Vec<u8>,
    pub tracks: Vec<media::Track>,
    pub duration_millis: u64,
    pub subtitle: Option<subtitles::Doc>,
    pub subtitle_docs: HashMap<usize, subtitles::Doc>,
    /// Wire-level nil-vs-empty bits for the index blob. Go's writer
    /// distinguishes a nil slice from an empty one (`Frames != nil`,
    /// `optBytes`, `SubtitleBlocks != nil`); Rust's `Vec` cannot. A cold parse
    /// leaves the default, where presence follows emptiness (the Go readers
    /// build those tables by append, so an unused table is nil). A decoded
    /// blob records exactly what the wire said, so re-encoding it stays
    /// byte-identical.
    pub index_presence: IndexPresence,
    /// Set for a Matroska asset loaded through its Cues (`cues.rs`): `tracks`
    /// then carry metadata only, and segments read their own clusters.
    pub mkv_lazy: Option<Arc<super::MkvLazy>>,
    /// Where segments find their frames in `tracks` (see
    /// [`super::FrameMarks`]).
    pub frame_marks: super::FrameMarks,
}

/// See [`Asset::index_presence`]. `None` means "derive from emptiness".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexPresence {
    pub tracks: Option<bool>,
    /// One entry per track, in track order.
    pub tracks_detail: Vec<IndexTrackPresence>,
}

/// Per-track nil-vs-empty bits, in the order the Go writer emits them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexTrackPresence {
    pub extra_data: Option<bool>,
    pub frames: Option<bool>,
    pub raw_stsd: Option<bool>,
    pub subtitle_blocks: Option<bool>,
}
impl Asset {
    /// What the scan of a transport stream found; `None` for other formats.
    pub fn ts_layout(&self) -> Option<&Arc<crate::tsdemux::TsLayout>> {
        match &self.tracks.first()?.media_info.packing {
            crate::media::Packing::Ts(ts) => Some(&ts.layout),
            _ => None,
        }
    }

    pub fn from_loaded(id: Id, file: &dyn File, loaded: LoadedFile) -> Self {
        let (
            data,
            has_stss,
            format,
            doc_type,
            tracks,
            duration_millis,
            subtitle,
            subtitle_docs,
            mkv_lazy,
        ) = match loaded {
            LoadedFile::Container(c) => (
                Vec::new(),
                c.has_stss,
                c.format,
                c.doc_type,
                c.tracks.tracks,
                c.duration_millis,
                None,
                c.subtitle_docs,
                c.mkv_lazy,
            ),
            LoadedFile::WebVtt { data, doc, track } => {
                let duration = track.media_info.duration_millis as u64;
                (
                    data,
                    false,
                    media::FormatId::WebVTT,
                    Vec::new(),
                    vec![*track],
                    duration,
                    Some(doc),
                    HashMap::new(),
                    None,
                )
            }
        };
        Self {
            id,
            version: file.version(),
            file_size: file.size(),
            mod_time: file.mod_time(),
            data,
            frame_window: Vec::new(),
            has_stss,
            format,
            doc_type,
            tracks,
            duration_millis,
            subtitle,
            subtitle_docs,
            index_presence: IndexPresence::default(),
            mkv_lazy,
            frame_marks: Default::default(),
        }
    }
    /// About the memory of the asset. It grows with the requests for an asset
    /// that is loaded through its Cues.
    pub fn mem_bytes(&self) -> usize {
        self.data.len()
            + self.frame_window.len()
            + track_bytes(&self.tracks)
            + self.subtitle.as_ref().map_or(0, doc_bytes)
            + self.subtitle_docs.values().map(doc_bytes).sum::<usize>()
            + self.mkv_lazy.as_ref().map_or(0, |lazy| lazy.mem_bytes())
            + self.frame_marks.mem_bytes()
    }
}
pub(super) fn doc_bytes(doc: &subtitles::Doc) -> usize {
    let text = |c: &subtitles::Cue| c.id.len() + c.tail.len();
    doc.header.len() + size_of_val(&doc.cues[..]) + doc.cues.iter().map(text).sum::<usize>()
}
pub(super) fn track_bytes(tracks: &[media::Track]) -> usize {
    let tables = |t: &media::Track| {
        size_of_val(&t.frames[..])
            + size_of_val(&t.subtitle_blocks[..])
            + t.media_info.extra_data.len()
            + t.raw_stsd.len()
    };
    tracks.iter().map(tables).sum()
}

pub fn file_key(host: &str, mapped_uri: &str) -> String {
    format!(
        "{:x}",
        md5::compute([host.as_bytes(), mapped_uri.as_bytes()].concat())
    )
}

/// An immutable parsed asset and the exact file handle it was parsed from.
pub struct CacheEntry {
    pub asset: Asset,
    pub file: Arc<dyn File>,
    pub version: String,
    pub(crate) cancel: CancelFunc,
}
struct Row {
    entry: Arc<CacheEntry>,
    checked: Instant,
    size: usize,
    leases: usize,
    retired: bool,
    closed: bool,
}
struct State {
    capacity: usize,
    max_bytes: usize,
    bytes: usize,
    next_id: u64,
    items: HashMap<Id, u64>,
    rows: HashMap<u64, Row>,
    order: VecDeque<u64>,
    hits: u64,
    misses: u64,
    evictions: u64,
    closed: bool,
    leases: usize,
    /// Entries to close once the lock is released: closing cancels the
    /// entry's context (its listeners run) and calls the source's `close`,
    /// and no code but the cache's own runs under its lock (V-R1). The
    /// lock's critical sections are then map and counter updates that
    /// cannot panic, so it is never poisoned and `unwrap` stays.
    closing: Vec<Arc<CacheEntry>>,
}
/// Close what a critical section retired, with the lock released.
fn close_all(closing: Vec<Arc<CacheEntry>>) {
    for entry in closing {
        entry.cancel.cancel();
        let _ = entry.file.close();
    }
}
struct CacheInner {
    state: Mutex<State>,
    cond: Condvar,
}
#[derive(Clone)]
pub struct MetadataCache {
    inner: Arc<CacheInner>,
}

/// An active lease prevents eviction or invalidation from closing its file.
pub struct AssetLease {
    cache: Arc<CacheInner>,
    id: u64,
    entry: Arc<CacheEntry>,
}
impl AssetLease {
    pub fn asset(&self) -> &Asset {
        &self.entry.asset
    }
    pub fn file(&self) -> &dyn File {
        self.entry.file.as_ref()
    }
    /// Clone the leased handle for a caller that must outlive this lease (a
    /// transcode run keeps its own release closure holding the lease).
    pub fn file_arc(&self) -> Arc<dyn File> {
        self.entry.file.clone()
    }
    pub fn version(&self) -> &str {
        &self.entry.version
    }
    /// The leased entry, for background work on its asset (the subtitle
    /// build). It holds no lease: eviction or close still closes the file,
    /// which ends that work's reads.
    pub(crate) fn entry(&self) -> Arc<CacheEntry> {
        self.entry.clone()
    }
}
impl Drop for AssetLease {
    fn drop(&mut self) {
        let grown = self
            .asset()
            .mkv_lazy
            .as_ref()
            .map(|_| self.asset().mem_bytes());
        let mut guard = self.cache.state.lock().unwrap();
        let state = &mut *guard;
        let mut remove = false;
        if let Some(row) = state.rows.get_mut(&self.id) {
            row.leases -= 1;
            remove = row.retired && row.leases == 0;
            if let Some(size) = grown.filter(|_| !row.retired) {
                state.bytes = state.bytes - row.size + size;
                row.size = size;
                evict(state, self.id);
            }
        }
        state.leases -= 1;
        if remove {
            close_row(state, self.id);
        }
        if state.leases == 0 {
            self.cache.cond.notify_all();
        }
        let closing = std::mem::take(&mut state.closing);
        drop(guard);
        close_all(closing);
    }
}
fn close_entry(closing: &mut Vec<Arc<CacheEntry>>, row: &mut Row) {
    if !row.closed {
        row.closed = true;
        closing.push(row.entry.clone());
    }
}
fn close_row(state: &mut State, id: u64) {
    if let Some(mut row) = state.rows.remove(&id) {
        close_entry(&mut state.closing, &mut row);
    }
}
fn touch(state: &mut State, id: u64) {
    if let Some(pos) = state.order.iter().position(|&v| v == id) {
        state.order.remove(pos);
    }
    state.order.push_front(id);
}
fn retire(state: &mut State, id: u64) {
    let Some(row) = state.rows.get_mut(&id) else {
        return;
    };
    state.items.remove(&row.entry.asset.id);
    state.bytes -= row.size;
    row.retired = true;
    let close = row.leases == 0;
    if let Some(pos) = state.order.iter().position(|&v| v == id) {
        state.order.remove(pos);
    }
    if close {
        close_row(state, id);
    }
}
/// Retire the oldest entries while the cache is over a limit, but not `keep`.
fn evict(state: &mut State, keep: u64) {
    while state.items.len() > state.capacity
        || (state.max_bytes > 0 && state.bytes > state.max_bytes)
    {
        let Some(&oldest) = state.order.iter().rev().find(|&&id| id != keep) else {
            break;
        };
        retire(state, oldest);
        state.evictions += 1;
    }
}
impl Drop for CacheInner {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap();
        let mut closing = std::mem::take(&mut state.closing);
        for row in state.rows.values_mut() {
            close_entry(&mut closing, row);
        }
        close_all(closing);
    }
}
impl MetadataCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(CacheInner {
                state: Mutex::new(State {
                    capacity: if capacity == 0 { 64 } else { capacity },
                    max_bytes: 0,
                    bytes: 0,
                    next_id: 0,
                    items: HashMap::new(),
                    rows: HashMap::new(),
                    order: VecDeque::new(),
                    hits: 0,
                    misses: 0,
                    evictions: 0,
                    closed: false,
                    leases: 0,
                    closing: Vec::new(),
                }),
                cond: Condvar::new(),
            }),
        }
    }
    pub fn set_max_bytes(&self, size: usize) {
        self.inner.state.lock().unwrap().max_bytes = size;
    }
    pub fn max_bytes(&self) -> usize {
        self.inner.state.lock().unwrap().max_bytes
    }
    pub fn is_closed(&self) -> bool {
        self.inner.state.lock().unwrap().closed
    }
    /// `None` is the Go negative interval: revalidate on every request.
    pub fn acquire_fresh(
        &self,
        key: &Id,
        interval: Option<Duration>,
        now: Instant,
    ) -> Option<AssetLease> {
        let mut s = self.inner.state.lock().unwrap();
        if s.closed {
            return None;
        }
        let Some(id) = s.items.get(key).copied() else {
            s.misses += 1;
            return None;
        };
        touch(&mut s, id);
        let row = s.rows.get_mut(&id).unwrap();
        if interval.is_none_or(|d| now.saturating_duration_since(row.checked) >= d) {
            s.misses += 1;
            return None;
        }
        row.leases += 1;
        let entry = row.entry.clone();
        s.leases += 1;
        s.hits += 1;
        Some(AssetLease {
            cache: self.inner.clone(),
            id,
            entry,
        })
    }
    /// Look up a live entry for a single-flight leader, without taking a lease.
    pub(crate) fn lookup(&self, key: &Id) -> Option<(u64, Arc<CacheEntry>, Instant)> {
        let mut s = self.inner.state.lock().unwrap();
        let id = *s.items.get(key)?;
        touch(&mut s, id);
        let row = &s.rows[&id];
        Some((id, row.entry.clone(), row.checked))
    }
    pub(crate) fn acquire(&self, id: u64) -> Option<AssetLease> {
        let mut s = self.inner.state.lock().unwrap();
        if s.closed {
            return None;
        }
        let row = s.rows.get_mut(&id)?;
        if row.retired {
            return None;
        }
        row.leases += 1;
        let entry = row.entry.clone();
        s.leases += 1;
        Some(AssetLease {
            cache: self.inner.clone(),
            id,
            entry,
        })
    }
    pub(crate) fn mark_checked(&self, id: u64, now: Instant) {
        let mut s = self.inner.state.lock().unwrap();
        if !s.closed {
            if let Some(row) = s.rows.get_mut(&id) {
                if !row.retired {
                    row.checked = now;
                }
            }
        }
    }
    pub(crate) fn insert(&self, entry: CacheEntry, now: Instant) -> Option<u64> {
        let size = entry.asset.mem_bytes();
        let mut s = self.inner.state.lock().unwrap();
        if s.closed {
            drop(s);
            entry.cancel.cancel();
            let _ = entry.file.close();
            return None;
        }
        if let Some(id) = s.items.get(&entry.asset.id).copied() {
            retire(&mut s, id);
        }
        let id = s.next_id;
        s.next_id = s.next_id.wrapping_add(1);
        s.items.insert(entry.asset.id.clone(), id);
        s.bytes += size;
        s.rows.insert(
            id,
            Row {
                entry: Arc::new(entry),
                checked: now,
                size,
                leases: 0,
                retired: false,
                closed: false,
            },
        );
        s.order.push_front(id);
        evict(&mut s, id);
        let closing = std::mem::take(&mut s.closing);
        drop(s);
        close_all(closing);
        Some(id)
    }
    pub fn invalidate(&self, key: &Id) {
        let mut s = self.inner.state.lock().unwrap();
        if let Some(id) = s.items.get(key).copied() {
            retire(&mut s, id);
        }
        let closing = std::mem::take(&mut s.closing);
        drop(s);
        close_all(closing);
    }
    pub fn stats(&self) -> (u64, u64, u64) {
        let s = self.inner.state.lock().unwrap();
        (s.hits, s.misses, s.evictions)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn current_bytes(&self) -> usize {
        self.inner.state.lock().unwrap().bytes
    }
    /// Refuse new leases and wait for active ones; timeout force-closes their files.
    pub fn close(&self, timeout: Option<Duration>) -> bool {
        let mut s = self.inner.state.lock().unwrap();
        s.closed = true;
        while let Some(id) = s.order.back().copied() {
            retire(&mut s, id);
        }
        let closing = std::mem::take(&mut s.closing);
        drop(s);
        close_all(closing);
        let mut s = self.inner.state.lock().unwrap();
        let deadline = timeout
            .filter(|d| !d.is_zero())
            .and_then(|d| Instant::now().checked_add(d));
        while s.leases > 0 {
            if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let mut closing = Vec::new();
                    for row in s.rows.values_mut() {
                        close_entry(&mut closing, row);
                    }
                    drop(s);
                    close_all(closing);
                    return true;
                }
                s = self.inner.cond.wait_timeout(s, remaining).unwrap().0;
            } else {
                s = self.inner.cond.wait(s).unwrap();
            }
        }
        false
    }
}
