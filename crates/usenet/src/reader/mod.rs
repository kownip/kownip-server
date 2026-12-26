// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/stream/src/lib.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
//! Seekable reads over a file's Usenet segments, fetched ahead of the reader in order.
//!
//! [`SegmentReader`] is `AsyncRead + AsyncSeek` over a [`Layout`]; [`BlockingReader`]
//! drives one from a plain thread with a cancel token, for vod.

mod blocking;
mod cache;
mod disk;
mod gaps;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::future::Future;
use std::io::{self, SeekFrom};
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};
use tokio::sync::{mpsc, oneshot, watch, Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, Instant, Sleep};

pub use blocking::BlockingReader;
pub use cache::{Cache, CacheStats};
use cache::{Cursor, Place};
pub use disk::{DiskState, DiskStats};
pub use gaps::Gaps;

use crate::layout::{Layout, Segment};
use crate::nntp::{BodyOpts, Client, Error, Need, Progress, Received, Stage, Step, Workload};

/// What ffmpeg reads at most to open a file (its default `probesize`).
const PROBE_BYTES: u64 = 5_000_000;
/// Cap on initial segment bytes queued before sequential reading ramps up.
const INITIAL_AHEAD_BYTES: u64 = 16 * 1024 * 1024;
/// Segments at least this large ramp the window up per segment read.
const RAMP_SEGMENT_BYTES: u64 = 1024 * 1024;
/// Reads shorter than this (to end of file) do not prewarm connections.
const MIN_PREWARM_BYTES: u64 = 8 * 1024 * 1024;
/// A head fetch whose request has not moved on its connection (no reply ahead of it
/// ended, no byte of its own came) for this multiple of the median fetch time, and at
/// least [`MIN_HEDGE_DELAY`], is raced by a duplicate once a later segment has arrived, or
/// sooner while it still waits for a response and the preferred provider has room. A
/// fetch still waiting for budget or a connection is not slow: its clock starts when its
/// request is sent. A body still coming in is not slow either, unless it trickles: on its
/// connection for [`TRICKLE_FACTOR`] times that threshold.
const HEDGE_FACTOR: u32 = 2;
const MIN_HEDGE_DELAY: Duration = Duration::from_millis(500);
const TRICKLE_FACTOR: u32 = 4;
/// Fetch times kept for the median: from the request's send to its end.
const LATENCY_SAMPLES: usize = 32;
/// How often a late head checks again for a later arrival or spare capacity.
const HEDGE_RECHECK: Duration = Duration::from_millis(50);
/// Fetches at the front of the window whose bodies stream in as they arrive, so the
/// next segment's first bytes are ready when the reader gets there. The rest arrive
/// whole: streaming them too would hold a second copy of each body, outside the
/// budget, until it is read.
const STREAMED_FETCHES: usize = 2;

/// The most provider connections that reads for titles saved on devices use, over all
/// readers and all downloaders of this process. An account allows a fixed number for
/// everything that uses it, and a save takes hours.
pub const SAVE_CONNECTIONS: usize = 8;

/// The slots of [`SAVE_CONNECTIONS`]: a request holds one until it left its connection.
static SAVE_SLOTS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(SAVE_CONNECTIONS)));

/// How a [`SegmentReader`] fetches: how far ahead, at what priority, and what it does
/// with an article no provider can serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReaderOpts {
    /// Segments in flight right after opening or a far seek, so a probe-sized read stays
    /// cheap. Large articles (1 MiB and up) start at 16 MiB worth instead, when lower.
    pub initial_ahead: usize,
    /// The most segments in flight: the window grows to it as the reader reads on.
    pub max_ahead: usize,
    /// Race a slow head segment with a second request.
    pub hedge: bool,
    /// Fail instead of serving any byte that is not exactly as posted: no filler, no
    /// padding, no bytes before an article's CRC is checked.
    pub strict: bool,
    /// What stands in for a missing article when not `strict`.
    pub filler: Filler,
    pub priority: Workload,
    /// Its requests count in [`SAVE_CONNECTIONS`].
    pub save: bool,
}

impl ReaderOpts {
    /// Playback: a window that grows to 64 segments as the reader reads on, hedged, and
    /// missing articles filled so the player carries on.
    #[must_use]
    pub const fn playback() -> Self {
        Self {
            initial_ahead: 8,
            max_ahead: 64,
            hedge: true,
            strict: false,
            filler: Filler::Zeros,
            priority: Workload::Stream,
            save: false,
        }
    }

    /// A media probe or an archive header: a small window, exact bytes.
    #[must_use]
    pub const fn probe() -> Self {
        Self {
            initial_ahead: 4,
            max_ahead: 8,
            hedge: true,
            strict: true,
            filler: Filler::Zeros,
            priority: Workload::Probe,
            save: false,
        }
    }

    /// Download to disk: a wide window from the start, exact bytes, behind playback.
    #[must_use]
    pub const fn download() -> Self {
        Self {
            initial_ahead: 64,
            max_ahead: 64,
            hedge: false,
            strict: true,
            filler: Filler::Zeros,
            priority: Workload::Queue,
            save: false,
        }
    }

    /// A title that a device saves: behind playback, on a few connections, and filled as
    /// playback fills, so that a title that plays can also be saved.
    #[must_use]
    pub const fn save() -> Self {
        Self {
            initial_ahead: 4,
            max_ahead: SAVE_CONNECTIONS,
            hedge: false,
            strict: false,
            filler: Filler::Zeros,
            priority: Workload::Queue,
            save: true,
        }
    }

    #[must_use]
    pub const fn with_filler(mut self, filler: Filler) -> Self {
        self.filler = filler;
        self
    }
}

/// Why a segment is not served as posted: no provider has it, or every copy fails to
/// decode or decodes to a size other than the layout's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Missing,
    Corrupt,
}

/// Told the layout index of every segment filled, or padded or cut to the layout size,
/// for a [`Fault`], and of every segment whose first bytes were read from a copy that
/// turned out corrupt. A strict read, which fills nothing, tells it of the segment it
/// fails on.
pub type Report = Arc<dyn Fn(usize, Fault) + Send + Sync>;

/// Bytes standing in for a segment no provider can serve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filler {
    #[default]
    Zeros,
    /// MPEG-TS null packets, which demuxers drop and resync after.
    Ts188,
    /// M2TS null packets: a zero 4-byte timestamp before each MPEG-TS packet.
    Ts192,
}

const TS_NULL_HEADER: [u8; 4] = [0x47, 0x1F, 0xFF, 0x10];

impl Filler {
    /// The filler for a file named `name`, by extension.
    #[must_use]
    pub fn for_name(name: &str) -> Self {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        if ext.eq_ignore_ascii_case("ts") {
            Self::Ts188
        } else if ext.eq_ignore_ascii_case("m2ts") || ext.eq_ignore_ascii_case("mts") {
            Self::Ts192
        } else {
            Self::Zeros
        }
    }

    /// `size` bytes for a gap at file offset `at`. Packets cut by the gap's edges stay
    /// zero: marking them null would make a demuxer drop real bytes around the gap.
    #[must_use]
    pub fn fill(self, at: u64, size: usize) -> Vec<u8> {
        let mut out = vec![0; size];
        let (packet, prefix) = match self {
            Self::Zeros => return out,
            Self::Ts188 => (188_usize, 0),
            Self::Ts192 => (192, 4),
        };
        let skew = usize::try_from(at % packet as u64).expect("below the packet size");
        let first = (packet - skew) % packet;
        for start in (first..).step_by(packet).take_while(|s| s + packet <= size) {
            let header = start + prefix;
            out[header..header + 4].copy_from_slice(&TS_NULL_HEADER);
            out[header + 4..start + packet].fill(0xFF);
        }
        out
    }
}

/// Decoded bytes all readers sharing it may hold, from before a segment's request until
/// the reader moves past it. Waiters are served first come, first served; a segment
/// larger than the whole budget waits until nothing else is held.
///
/// Only read-ahead waits: a segment a read is blocked on stops waiting and goes over
/// budget, so readers that hold their read-ahead without reading (an idle handle, a
/// client blocked on another file) can slow others but never freeze them.
#[derive(Debug, Clone)]
pub struct Budget {
    semaphore: Arc<Semaphore>,
    bytes: u32,
    waiting: Arc<AtomicUsize>,
}

impl Budget {
    #[must_use]
    pub fn new(bytes: usize) -> Self {
        let bytes = bytes.clamp(1, Semaphore::MAX_PERMITS);
        Self {
            semaphore: Arc::new(Semaphore::new(bytes)),
            bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
            waiting: Arc::default(),
        }
    }

    /// Bytes not held by any reader.
    #[must_use]
    pub fn available(&self) -> usize {
        self.semaphore.available_permits()
    }

    #[must_use]
    pub const fn capacity(&self) -> u32 {
        self.bytes
    }

    /// Readers waiting for bytes to free up.
    #[must_use]
    pub fn waiters(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }
}

/// Counts a reader waiting on the [`Budget`] until dropped.
struct Waiting<'a>(&'a AtomicUsize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One fetch's claim on the [`Budget`], taken only after the previous fetch of the same
/// reader took its own, so a reader's segments acquire in order and its head is never
/// starved by segments queued behind it.
struct Lease {
    budget: Budget,
    bytes: u32,
    previous: Option<oneshot::Receiver<()>>,
    acquired: oneshot::Sender<()>,
    /// Fires when the reader blocks on this segment: stop waiting, fetch unbudgeted.
    urgent: Arc<Notify>,
}

impl Lease {
    async fn acquire(self) -> Option<OwnedSemaphorePermit> {
        let Self {
            budget,
            bytes,
            previous,
            acquired,
            urgent,
        } = self;
        let wait = async {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let semaphore = Arc::clone(&budget.semaphore);
            if let Ok(permit) = Arc::clone(&semaphore).try_acquire_many_owned(bytes) {
                return Some(permit);
            }
            budget.waiting.fetch_add(1, Ordering::Relaxed);
            let _waiting = Waiting(&budget.waiting);
            semaphore.acquire_many_owned(bytes).await.ok()
        };
        let permit = tokio::select! {
            biased;
            permit = wait => permit,
            () = urgent.notified() => None,
        };
        let _ = acquired.send(());
        permit
    }
}

/// A segment's bytes, their budget lease, and whether they are filler.
type Fetched = (Bytes, Option<OwnedSemaphorePermit>, bool);

struct Fetch {
    task: JoinHandle<io::Result<Fetched>>,
    /// The reader has needed this fetch as its head.
    waited: bool,
    /// A hedge raced it: it is not raced again.
    hedged: bool,
    /// Bytes of a fetch the reader was already waiting on when it started, served
    /// before the whole article is in.
    partial: Option<Partial>,
    /// Its lease's [`Lease::urgent`], until fired.
    urgent: Option<Arc<Notify>>,
    /// Tells its task that the reader left ([`unless_left`]); a fetch without one is
    /// aborted.
    left: Option<Arc<Notify>>,
    /// Where its request is and since when, for hedging.
    stage: Option<watch::Receiver<Step>>,
    /// Raised once a read waits for it.
    need: Need,
}

impl Fetch {
    /// Whether its request is on a provider connection, or was.
    fn sent(&self) -> bool {
        self.stage.as_ref().is_some_and(asked)
    }
}

/// Whether a provider was asked: the request is on a connection, or answered. A body just
/// answered is not in the cache before its fetch runs once more.
fn asked(stage: &watch::Receiver<Step>) -> bool {
    let stage = stage.borrow().stage;
    stage.sent() || stage == Stage::Done
}

/// Runs `fetch`, and gives it up once its reader `left`, unless a provider was asked by
/// then. Only the task that runs the fetch can tell: it is the one that hands the request
/// to a connection. Aborted from the reader's thread, a fetch could hand it over at that
/// moment, and the next reader asked again.
///
/// It looks whether the reader left before it runs the fetch on. The seek away frees the
/// budget of the segment read last, and the first fetch that waits for it may be one the
/// seek gives up: run on once more, that fetch was sent, and the seek's own request waited
/// behind it, or behind a slow reply on another connection.
async fn unless_left<T>(
    fetch: impl Future<Output = io::Result<T>>,
    left: &Notify,
    stage: &watch::Receiver<Step>,
) -> io::Result<T> {
    let mut fetch = pin!(fetch);
    tokio::select! {
        biased;
        // `stage` is where the last poll of the fetch, also by this task, left it.
        () = left.notified() => {}
        result = &mut fetch => return result,
    }
    if asked(stage) {
        return fetch.await;
    }
    Err(io::Error::other(
        "the reader left before the request was sent",
    ))
}

struct Partial {
    rx: mpsc::UnboundedReceiver<(usize, Vec<u8>)>,
    data: Vec<u8>,
    /// The fetch's [`Progress::wanted`], set once it is among the first
    /// [`STREAMED_FETCHES`] of the window.
    wanted: Arc<AtomicBool>,
    served: Arc<Mutex<Served>>,
}

/// The start of a segment as the reader got it, before the article's CRC was checked.
#[derive(Default)]
struct Served {
    bytes: Vec<u8>,
    /// Compared with the checked article: no more unchecked bytes may be served.
    checked: bool,
}

/// Reports a segment that was served in part from a copy unlike the checked `data`.
fn check_served(served: &Mutex<Served>, data: &[u8], hole: &Hole) {
    let mut served = served.lock().unwrap_or_else(PoisonError::into_inner);
    if !std::mem::replace(&mut served.checked, true) && !data.starts_with(&served.bytes) {
        if let Some(report) = &hole.report {
            report(hole.index, Fault::Corrupt);
        }
    }
}

impl Partial {
    /// `served` holds what an earlier fetch of the segment already gave the reader.
    fn new(served: Vec<u8>) -> (Progress, Self) {
        let wanted = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::unbounded_channel();
        let progress = Progress {
            tx,
            wanted: Arc::clone(&wanted),
        };
        let partial = Self {
            rx,
            data: Vec::new(),
            wanted,
            served: Arc::new(Mutex::new(Served {
                bytes: served,
                checked: false,
            })),
        };
        (progress, partial)
    }

    /// Bytes received so far.
    fn poll(&mut self, cx: &mut Context<'_>) -> &[u8] {
        while let Poll::Ready(Some((at, chunk))) = self.rx.poll_recv(cx) {
            // A retry on another provider resends from offset 0; keep only new bytes.
            if let Some(new) = self
                .data
                .len()
                .checked_sub(at)
                .and_then(|seen| chunk.get(seen..))
            {
                self.data.extend_from_slice(new);
            }
        }
        &self.data
    }
}

/// [`AsyncRead`] + [`AsyncSeek`] over a [`Layout`]. Keeps up to
/// [`ReaderOpts::max_ahead`] segments in flight ahead of the read position; a seek
/// inside that window, or a short step back from it, keeps them.
pub struct SegmentReader {
    client: Arc<Client>,
    layout: Arc<Layout>,
    opts: ReaderOpts,
    budget: Budget,
    cache: Option<Arc<Cache>>,
    /// Where the reader stands, for the cache to keep what it has still to read.
    cursor: Option<Cursor>,
    /// Segments from here on are fetched only when read: the caller's range ends before.
    end: usize,
    /// The caller's range ends before the file does, so it is read whole: the window
    /// opens fully at once.
    bounded: bool,
    /// Fires once the newest scheduled fetch holds its budget.
    acquired: Option<oneshot::Receiver<()>>,
    pos: u64,
    /// Fetches for segments `head..next`, in order.
    pending: VecDeque<Fetch>,
    head: usize,
    next: usize,
    /// Segments read or skipped since the window last reset, up to the head.
    consumed: usize,
    /// Where the reader's run of in-order reads began: the window last reset there.
    run: u64,
    /// The longest step back the reader has made, in bytes.
    back: u64,
    /// Segments the reader has moved onto to read them, over its whole life.
    read: u64,
    current: Option<(usize, Fetched)>,
    /// The segment read before `current`, kept outside the budget so reads that arrive
    /// slightly out of order (kernel readahead) do not reset the window.
    previous: Option<(usize, Bytes)>,
    latencies: VecDeque<Duration>,
    /// Duplicate request racing a slow head fetch; unbudgeted.
    hedge: Option<JoinHandle<io::Result<(Bytes, bool)>>>,
    recheck: Option<Pin<Box<Sleep>>>,
    report: Option<Report>,
    received: Option<Received>,
    gaps: Option<Arc<Gaps>>,
}

impl SegmentReader {
    /// A reader at offset 0 of `layout`. `budget` bounds the decoded bytes it and every
    /// reader sharing the budget hold.
    #[must_use]
    pub fn new(client: Arc<Client>, layout: Arc<Layout>, opts: ReaderOpts, budget: Budget) -> Self {
        let max_ahead = opts.max_ahead.max(1);
        let opts = ReaderOpts {
            max_ahead,
            initial_ahead: opts.initial_ahead.clamp(1, max_ahead),
            ..opts
        };
        let end = layout.segments().len();
        Self {
            client,
            layout,
            opts,
            budget,
            cache: None,
            cursor: None,
            end,
            bounded: false,
            acquired: None,
            pos: 0,
            pending: VecDeque::new(),
            head: usize::MAX,
            next: usize::MAX,
            consumed: 0,
            run: 0,
            back: 0,
            read: 0,
            current: None,
            previous: None,
            latencies: VecDeque::with_capacity(LATENCY_SAMPLES),
            hedge: None,
            recheck: None,
            report: None,
            received: None,
            gaps: None,
        }
    }

    /// Serves and keeps segments through `cache`, shared with other readers.
    #[must_use]
    pub fn with_cache(mut self, cache: Arc<Cache>) -> Self {
        self.set_cache(cache);
        self
    }

    /// Tells `report` about every segment filled, padded or cut for a [`Fault`].
    #[must_use]
    pub fn with_report(mut self, report: Report) -> Self {
        self.set_report(report);
        self
    }

    /// Tells `received` the size of every article providers deliver for this reader. One
    /// that comes from the cache, or from a fetch another reader started, is not counted.
    #[must_use]
    pub fn with_received(mut self, received: Received) -> Self {
        self.set_received(received);
        self
    }

    /// Shares the file's holes with its other readers: known holes are filled without
    /// asking providers, and reads fail once [`Gaps`] says the damage is too much.
    #[must_use]
    pub fn with_gaps(mut self, gaps: Arc<Gaps>) -> Self {
        self.set_gaps(gaps);
        self
    }

    pub(crate) fn set_cache(&mut self, cache: Arc<Cache>) {
        self.cursor = Some(cache.cursor(file_key(&self.layout), self.pos, self.pos));
        self.cache = Some(cache);
    }

    /// Moves the read position, telling the cache what the reader is expected to read: from
    /// as far back as it has stepped back before, to the end of its window or as far again
    /// as it has read in order, whichever is further. It may read on from there, unless
    /// its caller's range ends.
    fn set_pos(&mut self, pos: u64) {
        self.pos = pos;
        if let Some(cursor) = &self.cursor {
            let window = match self.next {
                usize::MAX => pos,
                next => self.layout.start(next.min(self.layout.segments().len())),
            };
            let read = pos.saturating_sub(self.run);
            let until = window.max(pos.saturating_add(read));
            let may = if self.bounded { until } else { u64::MAX };
            cursor.moved(pos.saturating_sub(self.back), until, may);
        }
    }

    pub(crate) fn set_report(&mut self, report: Report) {
        self.report = Some(report);
    }

    pub(crate) fn set_received(&mut self, received: Received) {
        self.received = Some(received);
    }

    pub(crate) fn set_gaps(&mut self, gaps: Arc<Gaps>) {
        self.gaps = Some(gaps);
    }

    /// File size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.layout.len()
    }

    /// How many segments the reader has moved onto to read them (one that failed does
    /// not count). A segment skipped by a
    /// seek does not count; one read again after [`release_ahead`](Self::release_ahead)
    /// or a seek back counts again.
    #[must_use]
    pub const fn segments_read(&self) -> u64 {
        self.read
    }

    /// Drops every fetch ahead of the read position and the budget they hold, for a
    /// reader that will not read for a while (through a cache, those a provider is
    /// already sending hold theirs until they land there). The next read fetches again
    /// from where it stands.
    pub fn release_ahead(&mut self) {
        self.abort_all();
        (self.head, self.next, self.consumed) = (usize::MAX, usize::MAX, 0);
        self.run = self.pos;
    }

    /// Takes back the fetches at the end of the window that no provider was asked for yet,
    /// for a reader whose player seems to have left. What it has, or a provider is sending,
    /// stays, so one that does read on has lost nothing: its next read asks again.
    ///
    /// Its run starts again here: the cache no longer expects it to read on, and the window
    /// grows from its opening size as it reads on. A reader that stands still, also after
    /// the last read its player had asked for, would hold in the cache what it was expected
    /// to read for as long as it is open, and the readers at the new place would fetch twice
    /// what had no room. What it was expected to read goes after what no reader needs: the
    /// seek may be another viewer's start, and then this one reads on.
    ///
    /// A reader that has read no more than it takes to open a file ([`PROBE_BYTES`]) keeps
    /// all: others soon read on from there, and its window is still short.
    pub fn stop_ahead(&mut self) {
        if self.pos.saturating_sub(self.run) < PROBE_BYTES {
            return;
        }
        while let Some(last) = self.pending.back() {
            if last.task.is_finished() || last.sent() {
                break;
            }
            self.cancel(last);
            self.pending.pop_back();
            self.next -= 1;
        }
        (self.run, self.consumed) = (self.pos, 0);
        if let Some(cursor) = &self.cursor {
            cursor.stopped(self.pos);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layout.is_empty()
    }

    /// Limits read-ahead to bytes before `end`, where the caller's range stops. Reads
    /// past it still work, one segment at a time.
    pub fn set_end(&mut self, end: u64) {
        self.bounded = end < self.layout.len();
        self.end = match end.min(self.layout.len()).checked_sub(1) {
            None => 0,
            Some(last) => self.layout.locate(last).map_or(0, |index| index + 1),
        };
    }

    fn hole(&self, index: usize) -> Hole {
        Hole {
            index,
            at: self.layout.start(index),
            filler: self.opts.filler,
            report: self.report.clone(),
            gaps: self.gaps.clone(),
        }
    }

    fn spec(&self) -> Spec {
        Spec {
            client: Arc::clone(&self.client),
            layout: Arc::clone(&self.layout),
            cache: self.cache.clone(),
            file: self.cursor.as_ref().map(|cursor| Arc::clone(cursor.file())),
            opening: !self.bounded && self.cursor.as_ref().is_some_and(Cursor::opening),
            workload: self.opts.priority,
            strict: self.opts.strict,
            save: self.opts.save,
            received: self.received.clone(),
        }
    }

    /// Makes `index` the window's head: drops the fetches before it, queues again the
    /// segments a step back reads a second time, or starts a new window at `index` when it
    /// is outside this one.
    fn align(&mut self, index: usize) {
        if self.steps_back(index) {
            self.step_back(index);
        } else if index < self.head || index > self.next {
            self.abort_all();
            (self.head, self.next, self.consumed) = (index, index, 0);
            self.run = self.layout.start(index);
            self.start_prewarm(index);
        } else if index > self.head {
            self.consumed = self.consumed.saturating_add(index - self.head);
        }
        while self.head < index {
            if let Some(fetch) = self.pending.pop_front() {
                self.cancel(&fetch);
            }
            self.drop_hedge();
            self.head += 1;
        }
    }

    /// Whether `index` is a short step back: to a segment this run already moved past, no
    /// further back than the window reaches ahead. The reader is then about to read up to
    /// its window again, as vod's remux does at every segment: each read of it ends a
    /// second of film past where the next one starts.
    fn steps_back(&self, index: usize) -> bool {
        index < self.head && self.head - index <= self.consumed.min(self.opts.max_ahead)
    }

    /// Puts the segments from `index` to the head in front of the window, which stays.
    fn step_back(&mut self, index: usize) {
        self.drop_hedge();
        if let Some(head) = self.pending.front_mut() {
            (head.waited, head.hedged) = (false, false);
        }
        let mut previous = None;
        let mut again = VecDeque::with_capacity(self.head - index + self.pending.len());
        for index in index..self.head {
            again.push_back(self.start_fetch(index, &mut previous));
        }
        again.append(&mut self.pending);
        self.pending = again;
        let back = self.layout.start(self.head) - self.layout.start(index);
        self.back = self.back.max(back);
        self.consumed -= self.head - index;
        self.head = index;
    }

    /// Gives `fetch` up, unless it finishes in the background: when the reader already
    /// streamed some of it, so a CRC failure is still reported; and, through a cache,
    /// when its request is on a provider connection, whose reply is read anyway
    /// ([`unless_left`]). Then the body lands in the cache, and a reader that comes for it
    /// meanwhile joins it instead of asking the provider again.
    fn cancel(&self, fetch: &Fetch) {
        let streamed = fetch.partial.as_ref().is_some_and(|partial| {
            let served = partial
                .served
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            !served.bytes.is_empty()
        });
        match &fetch.left {
            _ if streamed => {}
            Some(left) if self.cache.is_some() => left.notify_one(),
            _ => fetch.task.abort(),
        }
    }

    /// Opens connections in the background so the opening burst skips handshakes.
    fn start_prewarm(&self, index: usize) {
        let end = self.end.max(index + 1);
        let after = end - index - 1;
        let target = after.min(self.opts.max_ahead);
        if self.opts.save
            || self.opts.priority == Workload::Health
            || target < 2
            || self.layout.start(end) - self.layout.start(index) < MIN_PREWARM_BYTES
        {
            return;
        }
        let client = Arc::clone(&self.client);
        tokio::spawn(async move { client.prewarm(target).await });
    }

    /// Segments to keep in flight ahead of the reader. The window grows as the reader
    /// reads on: large articles by the opening size per segment read, others by one
    /// segment per segment read, so an open does not queue the whole window, and a
    /// reader that stops (a playlist's or an index's read, a seek away) has fetched
    /// ahead at most the opening window plus about what it read. A reader that keeps
    /// reading has the whole window once it read that much.
    fn ahead(&self) -> usize {
        let ReaderOpts {
            initial_ahead,
            max_ahead,
            ..
        } = self.opts;
        if self.bounded {
            return max_ahead;
        }
        let step = self.layout.segments().first().map_or(1, |s| s.size.max(1));
        if step >= RAMP_SEGMENT_BYTES {
            let base = usize::try_from((INITIAL_AHEAD_BYTES / step).max(4))
                .unwrap_or(usize::MAX)
                .min(initial_ahead);
            return base
                .saturating_add(self.consumed.saturating_mul(base))
                .min(max_ahead);
        }
        initial_ahead.saturating_add(self.consumed).min(max_ahead)
    }

    /// Starts fetching segment `index`. Its budget is claimed after the one `previous`
    /// waits for, and `previous` then waits for this one.
    fn start_fetch(&self, index: usize, previous: &mut Option<oneshot::Receiver<()>>) -> Fetch {
        let (spec, hole) = (self.spec(), self.hole(index));
        if !spec.strict
            && !spec
                .client
                .may_repair(&spec.layout.segments()[index].message_id)
            && hole.gaps.as_ref().is_some_and(|g| g.is_hole(index))
        {
            return Fetch {
                task: tokio::spawn(async move {
                    let (data, filled) =
                        fetch(&spec, index, Mode::Direct, BodyOpts::default(), &hole).await?;
                    Ok((data, None, filled))
                }),
                waited: false,
                hedged: false,
                partial: None,
                urgent: None,
                left: None,
                stage: None,
                need: Need::now(),
            };
        }
        let urgent = Arc::new(Notify::new());
        let (acquired, next) = oneshot::channel();
        let lease = Lease {
            budget: self.budget.clone(),
            bytes: u32::try_from(spec.layout.segments()[index].size)
                .unwrap_or(u32::MAX)
                .min(self.budget.bytes),
            previous: previous.replace(next),
            acquired,
            urgent: Arc::clone(&urgent),
        };
        let (stage, watching) = watch::channel(Step::default());
        let stage = Arc::new(stage);
        let (progress, partial) = if spec.strict {
            (None, None)
        } else {
            let (progress, partial) = Partial::new(Vec::new());
            (Some(progress), Some(partial))
        };
        let served = partial.as_ref().map(|partial| Arc::clone(&partial.served));
        let need = Need::default();
        let opts = BodyOpts {
            progress,
            stage: Some(stage),
            need: Some(need.clone()),
            ..BodyOpts::default()
        };
        let left = Arc::new(Notify::new());
        let (gone, stage) = (Arc::clone(&left), watching.clone());
        let fetch = async move {
            let permit = lease.acquire().await;
            let (data, filled) = fetch(&spec, index, Mode::Shared, opts, &hole).await?;
            if let Some(served) = served {
                check_served(&served, &data, &hole);
            }
            Ok((data, permit, filled))
        };
        Fetch {
            need,
            task: tokio::spawn(async move { unless_left(fetch, &gone, &stage).await }),
            left: Some(left),
            waited: false,
            hedged: false,
            partial,
            urgent: Some(urgent),
            stage: Some(watching),
        }
    }

    /// Keeps the window full for a read of segments `read_index..=last`, which go before
    /// any read-ahead.
    fn schedule(&mut self, read_index: usize, last: usize) {
        if self.consumed > self.opts.initial_ahead {
            if let Some(cursor) = &self.cursor {
                cursor.read_on();
            }
        }
        let ahead = self
            .ahead()
            .max((last + 1).saturating_sub(self.head))
            .min(self.opts.max_ahead);
        let end = self
            .end
            .max(read_index + 1)
            .min(self.layout.segments().len());
        while self.next < end && self.next - self.head < ahead {
            let mut previous = self.acquired.take();
            let fetch = self.start_fetch(self.next, &mut previous);
            self.acquired = previous;
            self.pending.push_back(fetch);
            self.next += 1;
        }
        for fetch in self
            .pending
            .iter()
            .take((last + 1).saturating_sub(self.head))
        {
            fetch.need.raise();
        }
        for fetch in self.pending.iter_mut().skip(1) {
            if fetch.partial.is_some() && fetch.task.is_finished() {
                fetch.partial = None;
            }
        }
        for partial in self
            .pending
            .iter()
            .take(STREAMED_FETCHES)
            .filter_map(|fetch| fetch.partial.as_ref())
        {
            partial.wanted.store(true, Ordering::Relaxed);
        }
    }

    fn abort_all(&mut self) {
        for fetch in std::mem::take(&mut self.pending) {
            self.cancel(&fetch);
        }
        self.drop_hedge();
        self.acquired = None;
    }

    fn drop_hedge(&mut self) {
        if let Some(hedge) = self.hedge.take() {
            hedge.abort();
        }
    }

    fn hedge_delay(&self) -> Duration {
        let mut sorted: Vec<Duration> = self.latencies.iter().copied().collect();
        sorted.sort_unstable();
        sorted
            .get(sorted.len() / 2)
            .map_or(MIN_HEDGE_DELAY, |median| {
                (*median * HEDGE_FACTOR).max(MIN_HEDGE_DELAY)
            })
    }

    /// The bytes the head fetch already served.
    fn take_served(&self) -> Vec<u8> {
        let partial = self.pending.front().and_then(|head| head.partial.as_ref());
        partial.map_or_else(Vec::new, |partial| {
            let mut served = partial
                .served
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut served.bytes)
        })
    }

    /// Replaces the head fetch with one that skips the budget, as a fetch the reader
    /// waits on may, and streams in unless strict.
    fn refetch_head(&mut self) {
        let (spec, hole, index) = (self.spec(), self.hole(self.head), self.head);
        let (stage, watching) = watch::channel(Step::default());
        let stage = Arc::new(stage);
        let (progress, partial) = if spec.strict {
            (None, None)
        } else {
            let (progress, partial) = Partial::new(self.take_served());
            partial.wanted.store(true, Ordering::Relaxed);
            (Some(progress), Some(partial))
        };
        let served = partial.as_ref().map(|partial| Arc::clone(&partial.served));
        let opts = BodyOpts {
            progress,
            stage: Some(stage),
            ..BodyOpts::default()
        };
        let left = Arc::new(Notify::new());
        let (gone, stage) = (Arc::clone(&left), watching.clone());
        let fetch = async move {
            let (data, filled) = fetch(&spec, index, Mode::Shared, opts, &hole).await?;
            if let Some(served) = served {
                check_served(&served, &data, &hole);
            }
            Ok((data, None, filled))
        };
        let task = tokio::spawn(async move { unless_left(fetch, &gone, &stage).await });
        self.drop_hedge();
        self.recheck = None;
        let head = self
            .pending
            .front_mut()
            .expect("called with the failed head fetch still queued");
        *head = Fetch {
            task,
            waited: true,
            hedged: false,
            partial,
            urgent: None,
            left: Some(left),
            stage: Some(watching),
            need: Need::now(),
        };
    }

    /// The head segment, from its fetch or from a hedge that beat it.
    fn poll_head(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Fetched>> {
        let now = Instant::now();
        let head = self
            .pending
            .front_mut()
            .expect("index is below the segment count, so schedule queued it");
        if let Some(urgent) = head.urgent.take() {
            urgent.notify_one();
        }
        let first = !head.waited;
        head.waited = true;
        let step = head.stage.as_ref().map(|stage| *stage.borrow());
        let hedged = head.hedged;
        if let Poll::Ready(result) = Pin::new(&mut head.task).poll(cx) {
            let transient = matches!(&result, Ok(Err(error)) if is_transient(error));
            if first && transient {
                self.refetch_head();
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            let ended = self
                .pending
                .pop_front()
                .and_then(|head| head.stage?.borrow().took());
            self.drop_hedge();
            let fetched = result.map_err(io::Error::other)??;
            if let Some(took) = ended.filter(|_| !fetched.2) {
                if self.latencies.len() == LATENCY_SAMPLES {
                    self.latencies.pop_front();
                }
                self.latencies.push_back(took);
            }
            return Poll::Ready(Ok(fetched));
        }
        if !self.opts.hedge {
            return Poll::Pending;
        }
        if let Some(hedge) = &mut self.hedge {
            match Pin::new(hedge).poll(cx) {
                Poll::Ready(Ok(Ok((data, filled)))) => {
                    self.hedge = None;
                    if let Some(head) = self.pending.pop_front() {
                        head.task.abort();
                        if let Some(partial) = &head.partial {
                            check_served(&partial.served, &data, &self.hole(self.head));
                        }
                    }
                    return Poll::Ready(Ok((data, None, filled)));
                }
                Poll::Ready(_) => self.hedge = None,
                Poll::Pending => {}
            }
            return Poll::Pending;
        }
        if hedged {
            return Poll::Pending;
        }
        // A request not on a connection yet is not slow; checked again once it can be.
        let delay = self.hedge_delay();
        let sent = step.filter(|step| step.stage.sent());
        let due = sent.map_or(now + delay, |step| {
            let on = step.sent.unwrap_or(step.moved);
            (step.moved + delay).min(on + delay * TRICKLE_FACTOR)
        });
        let later =
            self.pending.len() == 1 || self.pending.iter().skip(1).any(|f| f.task.is_finished());
        let size = u32::try_from(self.layout.segments()[self.head].size).unwrap_or(u32::MAX);
        let waiting_for_response = sent.is_some_and(|step| step.stage.awaiting_reply());
        if sent.is_some()
            && now >= due
            && (later || (waiting_for_response && self.client.can_hedge(size)))
        {
            let (spec, hole, index) = (self.spec(), self.hole(self.head), self.head);
            tracing::debug!(segment = index, "hedging slow segment");
            self.pending
                .front_mut()
                .expect("the head fetch is still queued")
                .hedged = true;
            self.hedge = Some(tokio::spawn(async move {
                fetch(&spec, index, Mode::Hedge, BodyOpts::default(), &hole).await
            }));
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let at = if now >= due { now + HEDGE_RECHECK } else { due };
        let recheck = self
            .recheck
            .get_or_insert_with(|| Box::pin(sleep_until(at)));
        recheck.as_mut().reset(at);
        if recheck.as_mut().poll(cx).is_ready() {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }

    fn read_into(&mut self, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let Some(index) = self.layout.locate(self.pos) else {
            return Poll::Ready(Ok(()));
        };
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let data = match (&self.current, &self.previous) {
            (Some((held, (data, _, _))), _) | (_, Some((held, data))) if *held == index => data,
            _ => {
                if let Some((held, (data, _, _))) = self.current.take() {
                    self.previous = Some((held, data));
                }
                let last = self.last_wanted(buf.remaining());
                self.align(index);
                self.schedule(index, last);
                // Before the fetches land: the cache makes room for them.
                self.set_pos(self.pos);
                let Poll::Ready(result) = self.poll_head(cx) else {
                    if self.read_partial(cx, index, buf) {
                        return Poll::Ready(Ok(()));
                    }
                    return Poll::Pending;
                };
                self.head += 1;
                self.consumed = self.consumed.saturating_add(1);
                let data = result?;
                self.read += 1;
                self.account(index, data.2)?;
                self.current = Some((index, data));
                self.schedule(index, last);
                &self.current.as_ref().expect("held segment set above").1 .0
            }
        };
        let offset = usize::try_from(self.pos - self.layout.start(index))
            .expect("offset lies within a segment held in memory");
        let n = buf.remaining().min(data.len() - offset);
        buf.put_slice(&data[offset..offset + n]);
        self.set_pos(self.pos + n as u64);
        Poll::Ready(Ok(()))
    }

    /// The last segment a read of `want` bytes from the read position takes.
    fn last_wanted(&self, want: usize) -> usize {
        let end = self.pos.saturating_add(want as u64).min(self.layout.len());
        self.layout
            .locate(end.saturating_sub(1))
            .expect("a read within the file ends in a segment")
    }

    /// Tells [`Gaps`] the reader moved onto segment `index`; fails once the file has more
    /// damage than playback should paper over.
    fn account(&self, index: usize, filled: bool) -> io::Result<()> {
        let Some(gaps) = self.gaps.as_ref().filter(|_| !self.opts.strict) else {
            return Ok(());
        };
        if !filled {
            gaps.good();
            return Ok(());
        }
        let segments = self.layout.segments();
        let sizes = || segments.iter().map(|s| s.size).collect();
        let may_repair = |i: usize| {
            segments
                .get(i)
                .is_some_and(|segment| self.client.may_repair(&segment.message_id))
        };
        gaps.filled(index, sizes, may_repair).inspect_err(|error| {
            if let Some(suppressed) = gaps.log() {
                tracing::warn!(reason = %error, suppressed, "stopping a read over too much damage");
            }
        })
    }

    /// Serves the head segment's bytes already received; `false` when none are new.
    /// Streamed bytes are served before the article's CRC is checked, so a corrupt copy
    /// a later provider replaces leaves its prefix served, and reported once the checked
    /// article is in; strict reads never stream.
    fn read_partial(&mut self, cx: &mut Context<'_>, index: usize, buf: &mut ReadBuf<'_>) -> bool {
        let Some(partial) = self.pending.front_mut().and_then(|f| f.partial.as_mut()) else {
            return false;
        };
        let received = partial.poll(cx).len();
        let size = usize::try_from(self.layout.segments()[index].size).unwrap_or(usize::MAX);
        let offset = usize::try_from(self.pos - self.layout.start(index))
            .expect("offset lies within a segment held in memory");
        let available = received.min(size);
        if available <= offset {
            return false;
        }
        let end = offset + buf.remaining().min(available - offset);
        let mut served = partial
            .served
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if served.checked {
            return false;
        }
        let kept = served.bytes.len();
        if end > kept {
            served.bytes.extend_from_slice(&partial.data[kept..end]);
        }
        buf.put_slice(&partial.data[offset..end]);
        let pos = self.pos + (end - offset) as u64;
        drop(served);
        self.set_pos(pos);
        true
    }
}

impl AsyncRead for SegmentReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.get_mut().read_into(cx, buf)
    }
}

impl AsyncSeek for SegmentReader {
    fn start_seek(mut self: Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        self.pos = seek_target(self.pos, self.layout.len(), position)?;
        Ok(())
    }

    fn poll_complete(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Poll::Ready(Ok(self.pos))
    }
}

impl Drop for SegmentReader {
    fn drop(&mut self) {
        self.abort_all();
    }
}

/// The offset `position` names, from `pos` in a file of `len` bytes.
pub(crate) fn seek_target(pos: u64, len: u64, position: SeekFrom) -> io::Result<u64> {
    match position {
        SeekFrom::Start(pos) => Some(pos),
        SeekFrom::End(delta) => len.checked_add_signed(delta),
        SeekFrom::Current(delta) => pos.checked_add_signed(delta),
    }
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before start of file"))
}

/// A failure another request may not repeat: a dropped or stalled connection, or no
/// provider free in time.
fn is_transient(error: &io::Error) -> bool {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Failure>())
        .is_some_and(|failure| {
            matches!(
                *failure.0,
                Error::Closed | Error::Io(_) | Error::Timeout | Error::Unavailable
            )
        })
}

/// A client error as an [`io::Error`]'s source.
#[derive(Debug)]
struct Failure(Arc<Error>);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.0)
    }
}

fn failure(error: Arc<Error>) -> io::Error {
    io::Error::other(Failure(error))
}

/// What a fetch needs from its reader.
struct Spec {
    client: Arc<Client>,
    layout: Arc<Layout>,
    cache: Option<Arc<Cache>>,
    /// The file's [`file_key`], when it reads through the cache.
    file: Option<Arc<str>>,
    /// Fetches to open the file ([`Cursor::opening`]).
    opening: bool,
    workload: Workload,
    strict: bool,
    save: bool,
    received: Option<Received>,
}

/// Names the file `layout` posts, the same for every reader of it (also over a post
/// list loaded again): its first article, size and article count.
fn file_key(layout: &Layout) -> Arc<str> {
    let first = layout
        .segments()
        .first()
        .map_or("", |segment| segment.message_id.as_str());
    format!("{first}:{}:{}", layout.len(), layout.segments().len()).into()
}

/// How [`fetch`] asks providers.
#[derive(Clone, Copy)]
enum Mode {
    /// On its own, outside the cache.
    Direct,
    /// Through the cache when there is one, joining a fetch already in flight.
    Shared,
    /// Racing a slow fetch: from providers even when a fetch is in flight, keeping the
    /// result when cached; through the cache, one hedge per article.
    Hedge,
}

/// Where a segment sits, should it need filling.
struct Hole {
    index: usize,
    /// File offset of the segment's first byte.
    at: u64,
    filler: Filler,
    report: Option<Report>,
    gaps: Option<Arc<Gaps>>,
}

/// One copy of a segment's article, by message-id, read at `place`.
async fn body(
    spec: &Spec,
    message_id: &str,
    place: Option<Place>,
    mode: Mode,
    opts: BodyOpts,
) -> Result<Bytes, Arc<Error>> {
    let (client, workload) = (&spec.client, spec.workload);
    match (mode, &spec.cache) {
        (Mode::Shared, Some(cache)) => cache.body(client, message_id, workload, opts, place).await,
        (Mode::Hedge, Some(cache)) => cache.hedge(client, message_id, workload, opts, place).await,
        (Mode::Hedge, None) => client
            .provider_hedge(message_id, workload, opts)
            .await
            .map(|body| body.data)
            .map_err(Arc::new),
        (Mode::Direct | Mode::Shared, _) => client
            .provider_body_with(message_id, workload, opts)
            .await
            .map(|body| body.data)
            .map_err(Arc::new),
    }
}

/// Waits for one of the [`SAVE_CONNECTIONS`] when the reader's requests count in them.
async fn save_slot(spec: &Spec) -> Option<Arc<OwnedSemaphorePermit>> {
    if !spec.save {
        return None;
    }
    let slot = Arc::clone(&SAVE_SLOTS).acquire_owned().await;
    Some(Arc::new(slot.expect("the slots are never closed")))
}

/// Segment `index`'s body, sized exactly to the layout, and whether it is filler. Tries
/// the posted message-id, then each repost in [`Segment::alternates`]. Articles unusable
/// everywhere are filled so playback continues and later offsets stay right, and
/// reported; a strict read fails instead. A copy of the wrong size is padded or cut to
/// the layout and reported, but counts as provider bytes, not filler.
async fn fetch(
    spec: &Spec,
    index: usize,
    mode: Mode,
    opts: BodyOpts,
    hole: &Hole,
) -> io::Result<(Bytes, bool)> {
    let segment: &Segment = &spec.layout.segments()[index];
    let size = usize::try_from(segment.size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "segment too large"))?;
    let begin = segment.begin;
    let opts = BodyOpts {
        begin,
        received: spec.received.clone(),
        ..opts
    };
    let repaired = spec
        .client
        .repaired(&segment.message_id, begin)
        .await
        .map_err(|error| failure(Arc::new(error)))?;
    if let Some(body) = repaired {
        if body.data.len() != size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "repair size differs from layout",
            ));
        }
        if let Some(gaps) = &hole.gaps {
            gaps.repaired(hole.index);
        }
        return Ok((body.data, false));
    }
    if !spec.strict && hole.gaps.as_ref().is_some_and(|g| g.is_hole(hole.index)) {
        return Ok((hole.filler.fill(hole.at, size).into(), true));
    }
    let ids = std::iter::once(&segment.message_id)
        .chain(&segment.alternates)
        .filter(|id| !id.is_empty());
    let place = spec.file.as_ref().map(|file| Place {
        file: Arc::clone(file),
        start: hole.at,
        end: hole.at + segment.size,
        opening: spec.opening,
    });
    let opts = BodyOpts {
        slot: save_slot(spec).await,
        ..opts
    };
    let mut misfit = None;
    let mut last = Arc::new(Error::NotFound);
    for id in ids {
        let place = place.clone();
        match body(spec, id, place, mode, opts.clone()).await {
            Ok(data) if data.len() == size => return Ok((data, false)),
            Ok(data) => misfit = Some((id, data)),
            Err(error) if is_unusable(&error) => last = error,
            Err(error) => return Err(failure(error)),
        }
    }
    if let Some((id, data)) = misfit {
        if spec.strict {
            if let Some(report) = &hole.report {
                report(hole.index, Fault::Corrupt);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "decoded size differs from layout",
            ));
        }
        if let Some(suppressed) = hole.gaps.as_ref().map_or(Some(0), |gaps| gaps.log()) {
            tracing::warn!(
                message_id = %id,
                size,
                decoded = data.len(),
                reason = "decoded size differs from layout",
                suppressed,
                "aligning segment to layout size"
            );
        }
        if let Some(report) = &hole.report {
            report(hole.index, Fault::Corrupt);
        }
        let mut data = data.to_vec();
        data.resize(size, 0);
        return Ok((data.into(), false));
    }
    if spec.strict {
        if let Some(report) = &hole.report {
            report(hole.index, fault_of(&last));
        }
        return Err(failure(last));
    }
    let suppressed = hole.gaps.as_ref().map_or(Some(0), |gaps| {
        gaps.found(hole.index);
        gaps.log()
    });
    if let Some(suppressed) = suppressed {
        tracing::warn!(
            message_id = %segment.message_id,
            size,
            reason = %last,
            suppressed,
            "filling unavailable segment"
        );
    }
    if let Some(report) = &hole.report {
        report(hole.index, fault_of(&last));
    }
    Ok((hole.filler.fill(hole.at, size).into(), true))
}

/// Why no provider could serve a segment, given the last error.
fn fault_of(last: &Error) -> Fault {
    match last {
        Error::NotFound => Fault::Missing,
        _ => Fault::Corrupt,
    }
}

/// No provider has an intact copy of this message-id: a repost may.
fn is_unusable(error: &Error) -> bool {
    matches!(
        error,
        Error::NotFound | Error::CrcMismatch { .. } | Error::Yenc(_)
    )
}
