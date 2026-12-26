//! On-demand files: a catalog file whose bytes come from a download engine as
//! they are read.
//!
//! Nothing is on disk for such a file. Its `stream_sources` row says where its
//! bytes are; the locator turns the row into an [`OnDemand`] and [`super::local`]
//! asks the [`Opener`] for a reader. vod picks the container from the bytes.
//!
//! vod reads synchronously on a blocking thread; the engines are async. Each
//! read is sent to the engine's runtime and waited for with a timeout, so a
//! stalled download fails one segment instead of hanging the request.

use std::io::SeekFrom;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeek, AsyncSeekExt};

/// How long one read may wait for the engine.
pub const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// Where an on-demand file's bytes are: its `stream_sources` row. Also kept as
/// JSON on an import mark until the scan adds the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "engine", rename_all = "snake_case", deny_unknown_fields)]
pub enum OnDemand {
    /// A file of a torrent in the built-in torrent engine.
    Torrent {
        /// The info hash.
        hash: String,
        /// The file's index in the torrent.
        file: usize,
        /// The file's size in bytes.
        size: u64,
        /// The file's path in the torrent.
        name: String,
        /// The built-in torrent client that added it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<String>,
    },
    /// A file of a post, read through the built-in Usenet engine. Its post
    /// list is the Usenet engine's blob of `file_id`.
    Usenet {
        /// The catalog file the blob is named by.
        file_id: String,
        /// The hash of the post list (the blob's `layout_key`).
        layout_key: String,
        /// The file's size in bytes.
        size: u64,
        /// The file's path in the post.
        name: String,
        /// The engine job (download id) the file came from. The PAR2 set
        /// and posted date are stored under it (`usenet_downloads`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<String>,
        /// The built-in Usenet client whose downloader serves it. When that
        /// client is gone or off, any enabled on-demand Usenet client does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client: Option<String>,
    },
}

impl OnDemand {
    /// The download client that serves it, when known.
    pub fn client(&self) -> Option<&str> {
        match self {
            OnDemand::Torrent { client, .. } | OnDemand::Usenet { client, .. } => client.as_deref(),
        }
    }

    /// The file's size.
    pub fn size(&self) -> u64 {
        match self {
            OnDemand::Torrent { size, .. } | OnDemand::Usenet { size, .. } => *size,
        }
    }

    /// The file's path in its release (torrent or post).
    pub fn name(&self) -> &str {
        match self {
            OnDemand::Torrent { name, .. } | OnDemand::Usenet { name, .. } => name,
        }
    }

    /// A stable id of the bytes (vod keys its metadata cache by it).
    pub fn version(&self) -> String {
        match self {
            OnDemand::Torrent {
                hash, file, size, ..
            } => format!("torrent-{hash}-{file}-{size}"),
            OnDemand::Usenet {
                layout_key, size, ..
            } => format!("usenet-{layout_key}-{size}"),
        }
    }
}

/// A seekable byte source an engine hands out (always used pinned).
pub trait Stream: AsyncRead + AsyncSeek + Send {
    /// The caller reads no further than `end` until the next call, so a
    /// stream that reads ahead fetches nothing past it. The default ignores
    /// it (the stream has no read-ahead to bound).
    fn set_end(self: Pin<&mut Self>, end: u64) {
        let _ = end;
    }

    /// The player went elsewhere in the file, so this stream may not be read
    /// on: take back what it asked for ahead and is not under way. A read that
    /// comes after all asks for it again. The default does nothing.
    fn stop_ahead(self: Pin<&mut Self>) {}
}

/// An in-memory stream.
impl<T: AsRef<[u8]> + Unpin + Send> Stream for std::io::Cursor<T> {}

/// A stream whose read-ahead cannot be bounded: `set_end` is ignored.
pub struct Unbounded<T>(pub T);

impl<T: AsyncRead + Unpin> AsyncRead for Unbounded<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl<T: AsyncSeek + Unpin> AsyncSeek for Unbounded<T> {
    fn start_seek(mut self: Pin<&mut Self>, position: SeekFrom) -> std::io::Result<()> {
        Pin::new(&mut self.0).start_seek(position)
    }

    fn poll_complete(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        Pin::new(&mut self.0).poll_complete(cx)
    }
}

impl<T: AsyncRead + AsyncSeek + Unpin + Send> Stream for Unbounded<T> {}

/// Why an on-demand file cannot be read now. The reason is about the
/// file's source (the download engine or provider), not the file: the same
/// file plays again once the source is back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unavailable {
    /// No download engine is running in this process (no opener installed).
    EngineStopped,
    /// The Usenet provider the file streams from is no longer set up.
    ProviderRemoved,
    /// The built-in torrent client is gone, or its engine no longer has the
    /// torrent.
    TorrentRemoved,
    /// Opening failed for a reason that may pass: a connection, a login or a
    /// time-out.
    ProviderUnreachable,
}

impl Unavailable {
    /// The stable key clients steer on (`details.reason` of the API error).
    pub fn reason(self) -> &'static str {
        match self {
            Unavailable::EngineStopped => "engine_stopped",
            Unavailable::ProviderRemoved => "provider_removed",
            Unavailable::TorrentRemoved => "torrent_removed",
            Unavailable::ProviderUnreachable => "provider_unreachable",
        }
    }

    /// A plain sentence for a person. It names no host or secret.
    pub fn message(self) -> &'static str {
        match self {
            Unavailable::EngineStopped => "The download engine that streams this file is not running.",
            Unavailable::ProviderRemoved => {
                "The Usenet provider this file streams from is no longer set up. Add it again to play the file."
            }
            Unavailable::TorrentRemoved => {
                "The torrent this file streams from is no longer in the built-in torrent client."
            }
            Unavailable::ProviderUnreachable => {
                "The source of this file cannot be reached right now. Try again later."
            }
        }
    }
}

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Unavailable {}

/// Why an on-demand file's source or post list cannot play now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// The file's download source is not available (see [`Unavailable`]).
    Unavailable(Unavailable),
    /// The file's post list (its layout blob) is missing or cannot be read by
    /// this build.
    InvalidLayout(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::Unavailable(u) => write!(f, "{}", u.message()),
            CheckError::InvalidLayout(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CheckError {}

impl From<Unavailable> for CheckError {
    fn from(u: Unavailable) -> CheckError {
        CheckError::Unavailable(u)
    }
}

/// Why [`Opener::open`] gave no reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// The file's source is not available (see [`Unavailable`]).
    Unavailable(Unavailable),
    /// Anything else (a bad layout, an engine error). The text names no
    /// secret.
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Unavailable(u) => write!(f, "{}", u.message()),
            OpenError::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<Unavailable> for OpenError {
    fn from(u: Unavailable) -> OpenError {
        OpenError::Unavailable(u)
    }
}

/// Opens readers for on-demand files. The app installs one at start.
#[async_trait::async_trait]
pub trait Opener: Send + Sync {
    /// Whether the file's source is set up and its post list can be read,
    /// without network: a provider that is gone or a bad post list answers
    /// at once instead of after a failed open.
    async fn check(&self, stream: &OnDemand) -> Result<(), CheckError>;

    /// A reader over the file's bytes, and the runtime to drive it on.
    /// It blocks the thread: never call it from an async task.
    fn open(
        &self,
        stream: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError>;

    /// [`open`](Self::open) for a title that a device saves. An engine with an
    /// account that limits connections reads on few of them, behind playback.
    fn open_for_save(
        &self,
        stream: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        self.open(stream)
    }
}

/// An [`Opener`] whose every reader is one [for a save](Opener::open_for_save).
pub struct ForSaves(pub Arc<dyn Opener>);

#[async_trait::async_trait]
impl Opener for ForSaves {
    async fn check(&self, stream: &OnDemand) -> Result<(), CheckError> {
        self.0.check(stream).await
    }

    fn open(
        &self,
        stream: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        self.0.open_for_save(stream)
    }
}

/// [`Opener::check`] on `opener`; no opener is [`Unavailable::EngineStopped`].
pub async fn check(stream: &OnDemand, opener: Option<&Arc<dyn Opener>>) -> Result<(), CheckError> {
    match opener {
        Some(opener) => opener.check(stream).await,
        None => Err(Unavailable::EngineStopped.into()),
    }
}

thread_local! {
    /// The cancellation of the engine call running on this thread, if any.
    static READ_CANCEL: std::cell::RefCell<Option<tokio_util::sync::CancellationToken>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` (a blocking read path) with `cancel` as the cancellation of
/// every on-demand read it makes on this thread, so a reader whose client
/// went away stops a download mid-read. Reads made for vod take vod's read
/// context instead (see `StreamedFile`), which knows when a load several
/// requests share may stop.
pub fn with_read_cancel<R>(
    cancel: tokio_util::sync::CancellationToken,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<tokio_util::sync::CancellationToken>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            READ_CANCEL.with(|slot| *slot.borrow_mut() = previous);
        }
    }
    let previous = READ_CANCEL.with(|slot| slot.borrow_mut().replace(cancel));
    let _restore = Restore(previous);
    f()
}

/// The cancellation [`with_read_cancel`] set for this thread.
pub fn read_cancel() -> Option<tokio_util::sync::CancellationToken> {
    READ_CANCEL.with(|slot| slot.borrow().clone())
}

/// Opens another stream over the same bytes, for [`BlockingReader`]'s pool.
pub type Reopen = Arc<dyn Fn() -> Result<Pin<Box<dyn Stream>>, String> + Send + Sync>;

/// The most streams one on-demand file keeps open.
///
/// vod shares one open file per asset, so every request for the asset reads
/// through the same [`BlockingReader`]. A stream keeps one read-ahead window
/// (`SegmentReader` cancels its fetches on a far seek), so two
/// segment builds at different places would reset each other's window on
/// every read. With a pool each build keeps its own stream. The engines share
/// one download budget, so more streams do not mean more memory in flight.
pub const POOL_STREAMS: usize = 4;

/// A read this far past a stream's last read still goes to that stream (its
/// read-ahead covers it, or reaches it soon).
pub const NEAR_AHEAD: u64 = 64 << 20;

/// A read further than this from every stream's last read is a seek. The
/// readers of one place in the film are nearer each other: a segment build steps
/// back less, and what a reader of one track skips between its samples is less
/// (a film's tracks are interleaved, in Matroska in clusters of about 5 MB).
const SEEK_DISTANCE: u64 = 8 << 20;

/// A read this far before a stream's last read still goes to that stream (a
/// small step back is served from what it already holds).
pub const NEAR_BEHIND: u64 = 1 << 20;

/// A stream of the pool unused this long is closed: it stops reading ahead,
/// lets go of its connections, and its download engine no longer counts it as
/// playing. The next read opens one again. A reader that cannot open another
/// stream (no [`Reopen`]) keeps its last one.
pub const IDLE_CLOSE: Duration = Duration::from_secs(30);

/// A stream of the pool, locked by the read using it.
type SharedStream = Arc<tokio::sync::Mutex<Pin<Box<dyn Stream>>>>;

/// One stream of the pool.
struct Slot {
    id: u64,
    stream: SharedStream,
    /// Where the last read given to it ends; `None` until it is given one. A
    /// stream never read has no read-ahead window yet, so any read may take it.
    end: Option<u64>,
    /// Reads given to it that have not finished.
    busy: usize,
    /// When it was last given a read (for least recently used).
    used: u64,
    /// When its last read finished; when it was opened, before that.
    idle_since: tokio::time::Instant,
}

impl Slot {
    fn new(id: u64, stream: Pin<Box<dyn Stream>>, now: tokio::time::Instant) -> Slot {
        Slot {
            id,
            stream: Arc::new(tokio::sync::Mutex::new(stream)),
            end: None,
            busy: 0,
            used: 0,
            idle_since: now,
        }
    }

    /// When it closes unless a read takes it first; `None` while a read uses it.
    fn closes_at(&self) -> Option<tokio::time::Instant> {
        (self.busy == 0).then(|| self.idle_since + IDLE_CLOSE)
    }
}

#[derive(Default)]
struct Pool {
    slots: Vec<Slot>,
    /// The stream for small reads ([`BlockingReader::read_small`]), apart
    /// from the read-ahead streams so it never resets their windows.
    point: Option<Slot>,
    /// Streams being opened (they count against the limit).
    opening: usize,
    tick: u64,
    next_id: u64,
    closed: bool,
    /// One read-ahead stream stays however long it is idle: the reader cannot
    /// open another.
    keep_one: bool,
}

impl Pool {
    fn push(&mut self, stream: Pin<Box<dyn Stream>>, now: tokio::time::Instant) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.slots.push(Slot::new(id, stream, now));
        id
    }

    /// Gives slot `id` the read `offset..end`.
    fn take(&mut self, id: u64, end: u64) -> SharedStream {
        self.tick += 1;
        let tick = self.tick;
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.id == id)
            .expect("the slot is in the pool");
        slot.busy += 1;
        slot.used = tick;
        slot.end = Some(end);
        Arc::clone(&slot.stream)
    }

    /// The idle slot whose last read ends nearest `offset`, within reach; else an
    /// idle slot never read (it reaches everywhere).
    fn nearest_idle(&self, offset: u64) -> Option<u64> {
        self.slots
            .iter()
            .filter(|s| s.busy == 0)
            .filter_map(|s| {
                let distance = match s.end {
                    None => Some(u64::MAX),
                    Some(end) if offset >= end => {
                        (offset - end <= NEAR_AHEAD).then_some(offset - end)
                    }
                    Some(end) => (end - offset <= NEAR_BEHIND).then_some(end - offset),
                };
                distance.map(|d| (d, s.id))
            })
            .min()
            .map(|(_, id)| id)
    }

    /// Whether a read at `offset` is at a new place: no slot, busy or idle, read
    /// near it last.
    fn is_seek(&self, offset: u64) -> bool {
        self.slots
            .iter()
            .filter_map(|s| s.end)
            .all(|end| end.abs_diff(offset) > SEEK_DISTANCE)
    }

    /// Takes out an idle slot never read, for the point stream.
    fn take_unread(&mut self) -> Option<Slot> {
        let at = self
            .slots
            .iter()
            .position(|s| s.busy == 0 && s.end.is_none())?;
        Some(self.slots.remove(at))
    }

    /// The least recently used slot, idle ones first.
    fn least_recent(&self) -> Option<u64> {
        self.slots
            .iter()
            .min_by_key(|s| (s.busy > 0, s.used))
            .map(|s| s.id)
    }

    /// Takes out the slots idle for [`IDLE_CLOSE`] at `now`, the point stream
    /// too. With `keep_one`, one read-ahead slot stays.
    fn take_stale(&mut self, now: tokio::time::Instant) -> Vec<Slot> {
        let stale = |s: &Slot| s.closes_at().is_some_and(|at| at <= now);
        let mut taken = Vec::new();
        if self.point.as_ref().is_some_and(stale) {
            taken.extend(self.point.take());
        }
        let mut i = 0;
        while i < self.slots.len() {
            if (!self.keep_one || self.slots.len() > 1) && stale(&self.slots[i]) {
                taken.push(self.slots.remove(i));
            } else {
                i += 1;
            }
        }
        taken
    }

    /// When [`take_stale`](Self::take_stale) next has a slot to take, if no
    /// read comes first; `None` while no slot can go.
    fn next_close(&self) -> Option<tokio::time::Instant> {
        let slots = (!self.keep_one || self.slots.len() > 1).then_some(&self.slots);
        slots
            .into_iter()
            .flatten()
            .chain(self.point.as_ref())
            .filter_map(Slot::closes_at)
            .min()
    }
}

/// What a [`BlockingReader`] shares with its reads and its idle timer.
struct Shared {
    pool: std::sync::Mutex<Pool>,
    /// Notified when an open ends, for a read that waits for a stream while
    /// the pool has none and the limit is reached by opens under way.
    opened: std::sync::Condvar,
    /// Wakes the idle timer: a read ended (a slot's close time moved) or the
    /// reader closed.
    wake: Arc<tokio::sync::Notify>,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Pool> {
        self.pool.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Closes the pool's idle streams when their [`IDLE_CLOSE`] is up: one task
/// per reader, asleep until the earliest close and woken again when a read
/// ends. It ends with the reader.
fn spawn_idle_close(shared: &Arc<Shared>, runtime: &tokio::runtime::Handle) {
    let wake = Arc::clone(&shared.wake);
    let shared = Arc::downgrade(shared);
    runtime.spawn(async move {
        loop {
            let next = {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let mut pool = shared.lock();
                if pool.closed {
                    return;
                }
                let stale = pool.take_stale(tokio::time::Instant::now());
                let next = pool.next_close();
                drop(pool);
                // On the engine's runtime, where its streams are dropped.
                drop(stale);
                next
            };
            match next {
                Some(at) => tokio::select! {
                    () = tokio::time::sleep_until(at) => {}
                    () = wake.notified() => {}
                },
                None => wake.notified().await,
            }
        }
    });
}

/// Marks a slot's read as finished when dropped (also when the read task is
/// cancelled or panics), and starts its idle time.
struct Busy {
    shared: Arc<Shared>,
    id: u64,
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut pool = self.shared.lock();
        let Pool { slots, point, .. } = &mut *pool;
        if let Some(slot) = slots
            .iter_mut()
            .chain(point.as_mut())
            .find(|s| s.id == self.id)
        {
            slot.busy = slot.busy.saturating_sub(1);
            slot.idle_since = tokio::time::Instant::now();
        }
        drop(pool);
        self.shared.wake.notify_one();
    }
}

/// A blocking reader over async streams, for vod's `read_at`.
///
/// It holds a small pool of streams over the same bytes (see
/// [`POOL_STREAMS`]): each read goes to the idle stream whose last read ends
/// nearest the offset; failing that an idle stream not read yet (the one the
/// open made, wherever the first read is); failing that a new stream is opened
/// (up to the limit);
/// failing that the least recently used idle stream; and when all are busy,
/// the read waits for the least recently used one.
///
/// A stream idle for [`IDLE_CLOSE`] is closed (with a [`Reopen`], the last
/// one too), so a file that stays open with nobody reading it holds no
/// stream: the engine sees reads, not an open file.
///
/// A read stops when the [`read_cancel`] of the calling thread fires. The
/// token is read at every call, not kept from the open: vod shares one open
/// file across requests, so a token kept from the request that opened it
/// would end the reads of every later request.
pub struct BlockingReader {
    shared: Arc<Shared>,
    reopen: Option<Reopen>,
    max_streams: usize,
    runtime: tokio::runtime::Handle,
    size: u64,
    timeout: Duration,
}

impl BlockingReader {
    /// A reader over `stream` of `size` bytes, driven on `runtime`.
    pub fn new(
        stream: Pin<Box<dyn Stream>>,
        runtime: tokio::runtime::Handle,
        size: u64,
    ) -> BlockingReader {
        let mut pool = Pool {
            keep_one: true,
            ..Pool::default()
        };
        pool.push(stream, now_on(&runtime));
        let shared = Arc::new(Shared {
            pool: std::sync::Mutex::new(pool),
            opened: std::sync::Condvar::new(),
            wake: Arc::new(tokio::sync::Notify::new()),
        });
        spawn_idle_close(&shared, &runtime);
        BlockingReader {
            shared,
            reopen: None,
            max_streams: 1,
            runtime,
            size,
            timeout: READ_TIMEOUT,
        }
    }

    /// Opens up to `max_streams` streams in all with `reopen`, as reads at
    /// different places need them. Its last stream may then close when idle.
    pub fn with_pool(mut self, reopen: Reopen, max_streams: usize) -> BlockingReader {
        self.reopen = Some(reopen);
        self.max_streams = max_streams.max(1);
        self.lock().keep_one = false;
        self.shared.wake.notify_one();
        self
    }

    /// Sets the read timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> BlockingReader {
        self.timeout = timeout;
        self
    }

    /// The size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The number of open read-ahead streams (the stream for small reads is
    /// not counted).
    pub fn streams(&self) -> usize {
        self.lock().slots.len()
    }

    /// Closes every stream; later reads fail.
    pub fn close(&self) {
        let slots = {
            let mut pool = self.lock();
            pool.closed = true;
            let mut slots = std::mem::take(&mut pool.slots);
            slots.extend(pool.point.take());
            slots
        };
        self.shared.opened.notify_all();
        self.shared.wake.notify_one();
        self.drop_on_runtime(slots);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pool> {
        self.shared.lock()
    }

    /// Drops streams on the engine's runtime (an engine's reader may expect
    /// to be dropped there).
    fn drop_on_runtime(&self, slots: Vec<Slot>) {
        if !slots.is_empty() {
            self.runtime.spawn(async move { drop(slots) });
        }
    }

    /// Picks the stream for the read `offset..offset + len` and marks it busy.
    ///
    /// When the read is a seek ([`Pool::is_seek`]), every other stream stops
    /// reading ahead ([`Stream::stop_ahead`]).
    fn pick(&self, offset: u64, len: u64) -> std::io::Result<(u64, SharedStream)> {
        let end = offset + len;
        let mut may_open = self.reopen.is_some();
        let mut pool = self.lock();
        loop {
            if pool.closed {
                return Err(std::io::Error::other("the file is closed"));
            }
            if let Some(id) = pool.nearest_idle(offset) {
                self.stop_others(&pool, id, offset);
                return Ok((id, pool.take(id, end)));
            }
            if may_open && pool.slots.len() + pool.opening < self.max_streams {
                pool.opening += 1;
                drop(pool);
                let reopen = self.reopen.as_ref().expect("may_open needs reopen");
                let opened = reopen();
                pool = self.lock();
                pool.opening -= 1;
                self.shared.opened.notify_all();
                match opened {
                    Ok(stream) if !pool.closed => {
                        let id = pool.push(stream, now_on(&self.runtime));
                        self.stop_others(&pool, id, offset);
                        return Ok((id, pool.take(id, end)));
                    }
                    Ok(_) => continue,
                    Err(error) => {
                        tracing::warn!(%error, "stream: could not open another reader");
                        may_open = false;
                        continue;
                    }
                }
            }
            if let Some(id) = pool.least_recent() {
                self.stop_others(&pool, id, offset);
                return Ok((id, pool.take(id, end)));
            }
            // The pool is empty (its streams closed idle) and may open no
            // more now: wait for the opens under way, if any.
            if pool.opening == 0 {
                return Err(std::io::Error::other("no stream is open"));
            }
            pool = self
                .shared
                .opened
                .wait(pool)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    /// When the read at `offset`, which `id` takes, is a seek: tells every other
    /// read-ahead stream to stop reading ahead, one being read once that read ends.
    fn stop_others(&self, pool: &Pool, id: u64, offset: u64) {
        if !pool.is_seek(offset) {
            return;
        }
        for slot in pool.slots.iter().filter(|s| s.id != id) {
            let stream = Arc::clone(&slot.stream);
            self.runtime
                .spawn(async move { stream.lock().await.as_mut().stop_ahead() });
        }
    }

    /// The point stream, marked busy; on first use an idle stream not read yet,
    /// else a new one. `None` when no stream can be opened for it (no reopen, or
    /// the engine refused).
    fn pick_point(&self) -> std::io::Result<Option<(u64, SharedStream)>> {
        let Some(reopen) = self.reopen.as_ref() else {
            return Ok(None);
        };
        let take = |pool: &mut Pool| {
            pool.tick += 1;
            let tick = pool.tick;
            pool.point.as_mut().map(|p| {
                p.busy += 1;
                p.used = tick;
                (p.id, Arc::clone(&p.stream))
            })
        };
        let mut pool = self.lock();
        if pool.closed {
            return Err(std::io::Error::other("the file is closed"));
        }
        if pool.point.is_none() {
            pool.point = pool.take_unread();
        }
        let found = take(&mut pool);
        drop(pool);
        if found.is_some() {
            return Ok(found);
        }
        let opened = match reopen() {
            Ok(stream) => stream,
            Err(error) => {
                tracing::warn!(%error, "stream: could not open a reader for small reads");
                return Ok(None);
            }
        };
        let mut pool = self.lock();
        if pool.closed {
            return Err(std::io::Error::other("the file is closed"));
        }
        if pool.point.is_none() {
            let id = pool.next_id;
            pool.next_id += 1;
            pool.point = Some(Slot::new(id, opened, now_on(&self.runtime)));
            Ok(take(&mut pool))
        } else {
            // Another small read opened it meanwhile.
            let found = take(&mut pool);
            drop(pool);
            self.runtime.spawn(async move { drop(opened) });
            Ok(found)
        }
    }

    /// Reads `buf.len()` bytes at `offset`, or fewer at the end of the file.
    /// Never call it from an async task: it blocks the thread.
    pub fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        if offset >= self.size {
            return Ok(0);
        }
        let cancel = read_cancel().unwrap_or_default();
        if cancel.is_cancelled() {
            return Err(read_cancelled());
        }
        let want = buf.len().min((self.size - offset) as usize);
        let (id, stream) = self.pick(offset, want as u64)?;
        self.read_on(stream, id, buf, offset, want, false, cancel)
    }

    /// [`read_at`](Self::read_at) for a small read on its own (a subtitle
    /// block, a cluster head): it goes to the point stream, bounded to these
    /// bytes, so the download fetches only the segments they are in and no
    /// read-ahead stream moves. Without a reopen it is a plain `read_at`.
    pub fn read_small(&self, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
        if offset >= self.size {
            return Ok(0);
        }
        let cancel = read_cancel().unwrap_or_default();
        if cancel.is_cancelled() {
            return Err(read_cancelled());
        }
        let want = buf.len().min((self.size - offset) as usize);
        match self.pick_point()? {
            Some((id, stream)) => self.read_on(stream, id, buf, offset, want, true, cancel),
            None => self.read_at(buf, offset),
        }
    }

    /// Reads `want` bytes at `offset` from `stream` (slot `id`, marked busy),
    /// bounded to them when `bounded`.
    #[allow(clippy::too_many_arguments)]
    fn read_on(
        &self,
        stream: SharedStream,
        id: u64,
        buf: &mut [u8],
        offset: u64,
        want: usize,
        bounded: bool,
        cancel: tokio_util::sync::CancellationToken,
    ) -> std::io::Result<usize> {
        let busy = Busy {
            shared: Arc::clone(&self.shared),
            id,
        };
        let timeout = self.timeout;
        let (tx, rx) = std::sync::mpsc::channel();
        self.runtime.spawn(async move {
            let read = tokio::time::timeout(timeout, async move {
                let mut s = stream.lock().await;
                if bounded {
                    s.as_mut().set_end(offset + want as u64);
                }
                s.seek(SeekFrom::Start(offset)).await?;
                let mut out = vec![0u8; want];
                s.read_exact(&mut out).await?;
                Ok::<Vec<u8>, std::io::Error>(out)
            });
            let result = tokio::select! {
                read = read => read.unwrap_or_else(|_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the download did not deliver the bytes in time",
                    ))
                }),
                _ = cancel.cancelled() => Err(read_cancelled()),
            };
            // Free the slot before the caller sees the bytes, so its next
            // (sequential) read finds this stream idle.
            drop(busy);
            let _ = tx.send(result);
        });
        let bytes = rx
            .recv_timeout(timeout + Duration::from_secs(5))
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "the read was lost")
            })??;
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

impl Drop for BlockingReader {
    /// Closes the streams on the engine's runtime and ends the idle timer.
    fn drop(&mut self) {
        self.close();
    }
}

/// Now on `runtime`'s clock (the clock the idle timer and the reads use,
/// which a test may pause), from any thread.
fn now_on(runtime: &tokio::runtime::Handle) -> tokio::time::Instant {
    let _on = runtime.enter();
    tokio::time::Instant::now()
}

/// The error of a read that its cancellation ended (see [`with_read_cancel`]).
#[derive(Debug)]
struct ReadCancelled;

impl std::fmt::Display for ReadCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the read was cancelled")
    }
}

impl std::error::Error for ReadCancelled {}

fn read_cancelled() -> std::io::Error {
    std::io::Error::other(ReadCancelled)
}

/// Whether `error` says that the reader left, not that the source failed.
pub(crate) fn is_read_cancelled(error: &std::io::Error) -> bool {
    error.get_ref().is_some_and(|e| e.is::<ReadCancelled>())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generated file of `size` bytes that counts how often a read had to
    /// jump (seek away from where the previous read on it ended).
    struct Counted {
        pos: u64,
        last_end: Option<u64>,
        jumps: Arc<std::sync::atomic::AtomicUsize>,
        bytes: Arc<std::sync::atomic::AtomicUsize>,
        size: u64,
        closed: Arc<tokio::sync::watch::Sender<usize>>,
        released: Arc<tokio::sync::watch::Sender<usize>>,
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.closed.send_modify(|n| *n += 1);
        }
    }

    impl AsyncRead for Counted {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let n = (buf.remaining() as u64).min(self.size - self.pos) as usize;
            let pos = self.pos;
            let bytes: Vec<u8> = (0..n as u64).map(|i| ((pos + i) % 251) as u8).collect();
            buf.put_slice(&bytes);
            self.pos += n as u64;
            self.last_end = Some(self.pos);
            self.bytes.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
            std::task::Poll::Ready(Ok(()))
        }
    }

    impl AsyncSeek for Counted {
        fn start_seek(mut self: Pin<&mut Self>, to: SeekFrom) -> std::io::Result<()> {
            let SeekFrom::Start(at) = to else {
                unreachable!("only absolute seeks")
            };
            if self.last_end.is_some_and(|end| end != at) {
                self.jumps.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            self.pos = at;
            Ok(())
        }
        fn poll_complete(
            self: Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<u64>> {
            std::task::Poll::Ready(Ok(self.pos))
        }
    }

    impl Stream for Counted {
        fn stop_ahead(self: Pin<&mut Self>) {
            self.released.send_modify(|n| *n += 1);
        }
    }

    struct Counters {
        opened: Arc<std::sync::atomic::AtomicUsize>,
        jumps: Arc<std::sync::atomic::AtomicUsize>,
        bytes: Arc<std::sync::atomic::AtomicUsize>,
        /// Streams dropped so far.
        closed: Arc<tokio::sync::watch::Sender<usize>>,
        /// Times a stream was told to stop reading ahead.
        released: Arc<tokio::sync::watch::Sender<usize>>,
    }

    /// A pooled reader over a [`Counted`] file of `size` bytes.
    fn counted_reader(rt: &tokio::runtime::Runtime, size: u64) -> (BlockingReader, Counters) {
        counted_reader_on(rt.handle().clone(), size)
    }

    /// [`counted_reader`] driven on `runtime`.
    fn counted_reader_on(runtime: tokio::runtime::Handle, size: u64) -> (BlockingReader, Counters) {
        let counters = Counters {
            opened: Arc::default(),
            jumps: Arc::default(),
            bytes: Arc::default(),
            closed: Arc::new(tokio::sync::watch::Sender::new(0)),
            released: Arc::new(tokio::sync::watch::Sender::new(0)),
        };
        let (opened, jumps, bytes, closed, released) = (
            Arc::clone(&counters.opened),
            Arc::clone(&counters.jumps),
            Arc::clone(&counters.bytes),
            Arc::clone(&counters.closed),
            Arc::clone(&counters.released),
        );
        let open = move || -> Pin<Box<dyn Stream>> {
            opened.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(Counted {
                pos: 0,
                last_end: None,
                jumps: Arc::clone(&jumps),
                bytes: Arc::clone(&bytes),
                size,
                closed: Arc::clone(&closed),
                released: Arc::clone(&released),
            })
        };
        let first = open();
        let reader = BlockingReader::new(first, runtime, size)
            .with_pool(Arc::new(move || Ok(open())), POOL_STREAMS);
        (reader, counters)
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    /// Two segment builds far apart in one file, reading in turn: each keeps
    /// its own stream, so neither read ever makes a stream jump (which is what
    /// resets an engine's read-ahead window).
    #[test]
    fn interleaved_far_reads_keep_their_own_stream() {
        use std::sync::atomic::Ordering::SeqCst;
        let rt = runtime();
        let size = 1u64 << 30;
        let (reader, counters) = counted_reader(&rt, size);
        let chunk = 1usize << 20;
        let mut buf = vec![0u8; chunk];
        let (mut a, mut b) = (0u64, 600u64 << 20);
        for _ in 0..20 {
            for at in [&mut a, &mut b] {
                assert_eq!(reader.read_at(&mut buf, *at).unwrap(), chunk);
                assert_eq!(buf[0], (*at % 251) as u8);
                *at += chunk as u64;
            }
        }
        assert_eq!(counters.opened.load(SeqCst), 2, "one stream per build");
        assert_eq!(reader.streams(), 2);
        assert_eq!(counters.jumps.load(SeqCst), 0, "no stream had to jump");

        // A third and fourth place get their own streams; a fifth reuses
        // the least recently used one (the pool never passes its limit).
        for at in [200u64 << 20, 400 << 20, 800 << 20] {
            reader.read_at(&mut buf, at).unwrap();
        }
        assert_eq!(counters.opened.load(SeqCst), POOL_STREAMS);
        assert_eq!(reader.streams(), POOL_STREAMS);
        assert_eq!(
            counters.jumps.load(SeqCst),
            1,
            "only the fifth place jumped"
        );

        // A small step back stays on the same stream.
        let back = (800u64 << 20) + chunk as u64 - 4096;
        reader.read_at(&mut buf, back).unwrap();
        assert_eq!(counters.jumps.load(SeqCst), 2, "a step back is one jump");
        assert_eq!(
            counters.opened.load(SeqCst),
            POOL_STREAMS,
            "and no new stream"
        );

        reader.close();
        assert_eq!(reader.streams(), 0);
        assert!(
            reader.read_at(&mut buf, 0).is_err(),
            "a closed reader fails"
        );
    }

    /// A seek: the read far from every stream makes the others take back what
    /// they asked for ahead, so the old place is not downloaded on. Reading on,
    /// or a step near a stream, tells none.
    #[tokio::test(start_paused = true)]
    async fn a_seek_stops_the_read_ahead_of_the_other_streams() {
        let (reader, counters) = counted_reader_on(tokio::runtime::Handle::current(), 1 << 30);
        let reader = Arc::new(reader);
        let chunk = 1usize << 20;
        let told = |n: usize| {
            let mut released = counters.released.subscribe();
            async move {
                tokio::time::timeout(Duration::from_millis(1), released.wait_for(|r| *r >= n))
                    .await
                    .map(|r| *r.unwrap())
            }
        };
        for at in 0..8 {
            read_checked(&reader, at << 20, chunk, false).await;
        }
        assert!(told(1).await.is_err(), "reading on is no seek");

        read_checked(&reader, 500 << 20, chunk, false).await;
        assert_eq!(told(1).await, Ok(1), "the stream at the old place");
        read_checked(&reader, 900 << 20, chunk, false).await;
        assert_eq!(told(3).await, Ok(3), "both streams before it");
        read_checked(&reader, 503 << 20, chunk, false).await;
        assert!(told(4).await.is_err(), "a stream reads on");
        read_checked(&reader, 530 << 20, chunk, false).await;
        assert_eq!(
            told(5).await,
            Ok(5),
            "a short seek, which a stream near it takes"
        );
        read_checked(&reader, 527 << 20, chunk, false).await;
        assert!(
            told(6).await.is_err(),
            "a step back, though another stream takes it"
        );
    }

    /// A file opened for a read far from its start (a player's range request,
    /// a resume) reads on the stream the open made: no second stream is
    /// opened beside one that was never read.
    #[test]
    fn a_first_read_far_from_the_start_uses_the_stream_the_open_made() {
        use std::sync::atomic::Ordering::SeqCst;
        let rt = runtime();
        let (reader, counters) = counted_reader(&rt, 1 << 30);
        let mut buf = vec![0u8; 1 << 20];
        let at = 500u64 << 20;
        assert_eq!(reader.read_at(&mut buf, at).unwrap(), buf.len());
        assert_eq!(buf[0], (at % 251) as u8);
        assert_eq!(counters.opened.load(SeqCst), 1, "only the open's stream");
        assert_eq!(reader.streams(), 1);
    }

    /// A small read first (a probe) takes the stream the open made as the
    /// point stream: no stream stays open that nothing reads.
    #[test]
    fn a_first_small_read_uses_the_stream_the_open_made() {
        use std::sync::atomic::Ordering::SeqCst;
        let rt = runtime();
        let (reader, counters) = counted_reader(&rt, 1 << 30);
        let mut buf = vec![0u8; 4096];
        let at = 300u64 << 20;
        assert_eq!(reader.read_small(&mut buf, at).unwrap(), buf.len());
        assert_eq!(buf[0], (at % 251) as u8);
        assert_eq!(counters.opened.load(SeqCst), 1, "only the open's stream");

        // The next read in sequence opens the read-ahead stream it needs.
        let mut big = vec![0u8; 1 << 20];
        reader.read_at(&mut big, 0).unwrap();
        assert_eq!(counters.opened.load(SeqCst), 2);
        assert_eq!(reader.streams(), 1);
    }

    /// A fired read cancellation stops the reads of the calling thread at
    /// once, and only of that thread.
    #[test]
    fn a_fired_read_cancel_stops_reading() {
        use std::sync::atomic::Ordering::SeqCst;
        let rt = runtime();
        let (reader, counters) = counted_reader(&rt, 1 << 20);
        let mut buf = vec![0u8; 1024];
        let token = tokio_util::sync::CancellationToken::new();
        let read = with_read_cancel(token.clone(), || reader.read_at(&mut buf, 0));
        assert_eq!(read.unwrap(), 1024, "reads go on until the token fires");
        token.cancel();
        let before = counters.bytes.load(SeqCst);
        let err = with_read_cancel(token.clone(), || reader.read_at(&mut buf, 1024)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
        assert_eq!(err.to_string(), "the read was cancelled");
        assert_eq!(counters.bytes.load(SeqCst), before, "nothing was read");
        // Another request (no token here) still reads the shared file.
        assert_eq!(reader.read_at(&mut buf, 1024).unwrap(), 1024);
    }

    /// A read under way ends when the token fires, before its timeout.
    #[test]
    fn a_read_under_way_stops_when_cancelled() {
        struct Stalled;
        impl AsyncRead for Stalled {
            fn poll_read(
                self: Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
                _: &mut tokio::io::ReadBuf<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Pending
            }
        }
        impl Stream for Stalled {}
        impl AsyncSeek for Stalled {
            fn start_seek(self: Pin<&mut Self>, _: SeekFrom) -> std::io::Result<()> {
                Ok(())
            }
            fn poll_complete(
                self: Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<u64>> {
                std::task::Poll::Ready(Ok(0))
            }
        }
        let rt = runtime();
        let reader = BlockingReader::new(Box::pin(Stalled), rt.handle().clone(), 100);
        let token = tokio_util::sync::CancellationToken::new();
        let firing = token.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            firing.cancel();
        });
        let started = std::time::Instant::now();
        let mut buf = vec![0u8; 10];
        let err = with_read_cancel(token, || reader.read_at(&mut buf, 0)).unwrap_err();
        assert_eq!(err.to_string(), "the read was cancelled");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(reader.streams(), 1, "the pool keeps its stream");
    }

    /// `read_at` (or `read_small` when `small`) of `len` bytes at `at` on a
    /// blocking thread, as vod reads; checks the bytes.
    async fn read_checked(reader: &Arc<BlockingReader>, at: u64, len: usize, small: bool) {
        let reader = Arc::clone(reader);
        let buf = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; len];
            let n = if small {
                reader.read_small(&mut buf, at)
            } else {
                reader.read_at(&mut buf, at)
            };
            assert_eq!(n.unwrap(), len);
            buf
        })
        .await
        .unwrap();
        let want: Vec<u8> = (0..len as u64).map(|i| ((at + i) % 251) as u8).collect();
        assert!(buf == want, "the bytes at {at}");
    }

    /// A viewer stops: [`IDLE_CLOSE`] after its last read every stream of the
    /// pool closes, the last and the one for small reads too, while the
    /// file stays open. The next read opens one stream again and reads the
    /// right bytes.
    #[tokio::test(start_paused = true)]
    async fn idle_streams_close_all_and_a_later_read_opens_one() {
        use std::sync::atomic::Ordering::SeqCst;
        let (reader, counters) = counted_reader_on(tokio::runtime::Handle::current(), 1 << 30);
        let reader = Arc::new(reader);
        let chunk = 1usize << 20;
        for at in [0u64, 200 << 20, 400 << 20, 600 << 20] {
            read_checked(&reader, at, chunk, false).await;
        }
        read_checked(&reader, 800 << 20, 4096, true).await;
        assert_eq!(reader.streams(), POOL_STREAMS);
        assert_eq!(counters.opened.load(SeqCst), POOL_STREAMS + 1);

        tokio::time::advance(IDLE_CLOSE - Duration::from_millis(1)).await;
        assert_eq!(reader.streams(), POOL_STREAMS, "not before IDLE_CLOSE");
        assert_eq!(*counters.closed.borrow(), 0);

        tokio::time::advance(Duration::from_millis(1)).await;
        let mut closed = counters.closed.subscribe();
        tokio::time::timeout(
            Duration::from_millis(1),
            closed.wait_for(|n| *n == POOL_STREAMS + 1),
        )
        .await
        .expect("every stream closes at IDLE_CLOSE, without a read")
        .unwrap();
        assert_eq!(reader.streams(), 0);

        // Playback goes on where it stopped: one stream opens, and the next
        // read in sequence stays on it.
        let at = (600u64 << 20) + chunk as u64;
        read_checked(&reader, at, chunk, false).await;
        read_checked(&reader, at + chunk as u64, chunk, false).await;
        assert_eq!(counters.opened.load(SeqCst), POOL_STREAMS + 2, "one reopen");
        assert_eq!(reader.streams(), 1);
        assert_eq!(counters.jumps.load(SeqCst), 0);
    }

    /// A read keeps its stream open past [`IDLE_CLOSE`] while it lasts, and
    /// the stream's idle time starts when it ends.
    #[tokio::test(start_paused = true)]
    async fn a_stream_idles_from_its_last_read() {
        let (reader, counters) = counted_reader_on(tokio::runtime::Handle::current(), 1 << 30);
        let reader = Arc::new(reader);
        read_checked(&reader, 0, 4096, false).await;
        tokio::time::advance(IDLE_CLOSE - Duration::from_secs(1)).await;
        read_checked(&reader, 4096, 4096, false).await;
        tokio::time::advance(IDLE_CLOSE - Duration::from_secs(1)).await;
        assert_eq!(reader.streams(), 1, "the second read moved its close");
        assert_eq!(*counters.closed.borrow(), 0);
        tokio::time::advance(Duration::from_secs(1)).await;
        let mut closed = counters.closed.subscribe();
        tokio::time::timeout(Duration::from_millis(1), closed.wait_for(|n| *n == 1))
            .await
            .expect("closed IDLE_CLOSE after the last read")
            .unwrap();
    }

    /// A reader that cannot open another stream keeps its last one however
    /// long it is idle.
    #[tokio::test(start_paused = true)]
    async fn a_reader_without_reopen_keeps_its_stream() {
        let reader = BlockingReader::new(
            Box::pin(std::io::Cursor::new(vec![7u8; 100])),
            tokio::runtime::Handle::current(),
            100,
        );
        let reader = Arc::new(reader);
        tokio::time::advance(IDLE_CLOSE * 4).await;
        tokio::task::yield_now().await;
        assert_eq!(reader.streams(), 1);
        let r = Arc::clone(&reader);
        let read = tokio::task::spawn_blocking(move || {
            let mut buf = [0u8; 10];
            r.read_at(&mut buf, 0).map(|n| (n, buf))
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(read, (10, [7u8; 10]));
    }
}
