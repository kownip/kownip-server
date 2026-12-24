// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/stream/src/cache.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
//! Segment cache shared by every reader: decoded bodies by message-id in memory, and one
//! fetch in flight per article that concurrent readers join instead of repeating, and
//! one hedge racing it.
//!
//! Readers of one file (a remux and a transcode's ffmpeg, a probe and the playback after
//! it) read the same articles one after the other, some way apart. The memory keeps an
//! article while an open reader of its file is on its way to it: each reader registers
//! where it stands and how far it is expected to read on ([`Cursor`]). When the memory is
//! full it lets go first of the articles no reader is on its way to, the least recently
//! used first, and only then of the article the readers reach last. A frequency-based
//! policy loses here: every article is read once by each reader, so the first reader's
//! articles all look cold and went long before the second reader came for them.
//!
//! In between are the articles a reader may reach: those ahead of it, but further than it
//! is expected to read. A second viewer who starts some way behind the first finds there
//! what the first one read. The one it reaches last goes first. The least recently used
//! is the wrong choice here: it is the one this viewer needs next, so each article it had
//! to fetch pushed out the next, and it fetched all of them again. Two readers get no such
//! room, as they would hold for a long time what others could use: one more than
//! [`FOLLOW`] times the memory behind, and one that has not read while a whole memory of
//! articles came in (a probe, an ffmpeg that has ended, a player that is paused).
//!
//! A reader whose player seems to have left ([`Cursor::stopped`]) reaches what it was
//! expected to read, as the seek may be another viewer's start. But what was used since is
//! not its own, and goes after all of that: it is what the player's first reader read at
//! the new place, and the second one (a new ffmpeg, which opens the file first) comes for
//! it a little later. Until then no reader is on its way to it, and the furthest first
//! would let go of it and keep the place the player left.
//!
//! A reader is expected to read on only as far as it has scheduled, or as far as it has
//! already read in order (the evidence its read-ahead grows on): a reader that read a
//! header or an index and stopped would otherwise claim the whole file after it, and the
//! articles the others just read, which they may step back into, would go first.
//!
//! What was fetched to open a file is read again at every seek of a transcode: a new
//! ffmpeg opens the file, at its head and its index, before it reads the film where the
//! player is. While a reader of the file is open those articles go after the ones nobody
//! is on its way to, and count as [`PROBE_BYTES`] ahead of a reader: before what a reader
//! reaches sooner, after what it reaches later. The stream of an ffmpeg that has ended
//! stays open for a while, and the far end of what it was expected to read must not push
//! out the index. A file is opening until one of its readers reads on past its opening
//! window, so what is kept for it is what the open asked for, a few windows at most.
//!
//! Below the memory is the disk ([`Disk`]), much larger, for a viewer further behind. A
//! fetch looks there first and asks a provider only for what it does not hold, so one
//! read of the disk, too, serves every reader that waits for the article. What a provider
//! sent for a file that plays goes there as it arrives, before the memory can let go of
//! it. What opened a file does not: a probe reads that of each file it looks at, and the
//! memory keeps it while the file is read.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bytes::Bytes;
use futures_util::future::{BoxFuture, FutureExt, Shared, WeakShared};
use tokio::sync::watch;

use super::disk::{Disk, DiskStats};
use super::PROBE_BYTES;
use crate::nntp::{BodyOpts, Client, Error, Need, Step, Workload};

pub(super) type Body = Result<Bytes, Arc<Error>>;
type Flight = Shared<BoxFuture<'static, Body>>;

pub(super) enum FlightLookup {
    Hit(Bytes),
    Join(Flight, watch::Receiver<Step>, Need),
    Start(Flight),
}

/// Where an article sits: the file its reader reads ([`Cursor`]'s key) and its bytes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) file: Arc<str>,
    pub(super) start: u64,
    pub(super) end: u64,
    /// Fetched to open the file ([`Cursor::opening`]).
    pub(super) opening: bool,
}

/// Decoded bodies shared by readers, bounded by bytes.
pub struct Cache {
    memory: Mutex<Memory>,
    pub(super) disk: Option<Disk>,
    pub(super) positions: Arc<Positions>,
    inflight: Mutex<Inflight>,
    memory_hits: AtomicU64,
    joined: AtomicU64,
    misses: AtomicU64,
    bytes_served: AtomicU64,
}

/// The bodies kept, and their bytes against the bound.
struct Memory {
    kept: HashMap<Arc<str>, Kept>,
    weight: u64,
    capacity: u64,
    positions: Arc<Positions>,
}

struct Kept {
    data: Bytes,
    /// `None` for a body kept without a reader (a drained fetch): no reader waits for it.
    place: Option<Place>,
    /// [`Positions::uses`] at its last use.
    used: u64,
}

/// Where the readers stand, for the memory and the disk to choose what they let go of.
#[derive(Default)]
pub(super) struct Positions {
    cursors: Mutex<Cursors>,
    /// Bytes ever kept: how long ago a reader last read ([`Span::read_at`]).
    came_in: AtomicU64,
    /// Counts the uses of articles, for least recently used.
    uses: AtomicU64,
}

/// Where every open reader stands, by id.
#[derive(Default)]
struct Cursors {
    next: u64,
    open: HashMap<u64, Open>,
}

struct Open {
    file: Arc<str>,
    span: Arc<Span>,
    /// Shared by the file's readers.
    opening: Arc<AtomicBool>,
}

/// The bytes `pos..until` of its file a reader is expected to read, and `until..may` it
/// may read after them.
struct Span {
    pos: AtomicU64,
    until: AtomicU64,
    may: AtomicU64,
    /// [`Positions::came_in`] when the reader last read.
    read_at: AtomicU64,
    /// [`Positions::uses`] when it [stopped](Cursor::stopped), or [`READS`].
    stopped_at: AtomicU64,
}

/// In [`Span::stopped_at`]: the reader reads.
const READS: u64 = u64::MAX;

/// What a reader reads next, as its [`Span`] says at one time.
pub(super) struct Reach {
    pos: u64,
    until: u64,
    may: u64,
    /// [`Span::stopped_at`] of a reader that has.
    stopped_at: Option<u64>,
}

/// A reader's place in its file, which the memory keeps the articles ahead of. Dropping it
/// tells the memory that this reader reads no more.
pub(super) struct Cursor {
    positions: Arc<Positions>,
    id: u64,
    file: Arc<str>,
    span: Arc<Span>,
    opening: Arc<AtomicBool>,
}

impl Cursor {
    pub(super) fn file(&self) -> &Arc<str> {
        &self.file
    }

    /// Whether the file is still opening: its readers read its head, its index and the
    /// start of what they play, and none has read on ([`read_on`](Self::read_on)).
    pub(super) fn opening(&self) -> bool {
        self.opening.load(Ordering::Relaxed)
    }

    /// The reader read past its opening window: the file plays.
    pub(super) fn read_on(&self) {
        self.opening.store(false, Ordering::Relaxed);
    }

    /// The reader now stands at byte `pos` of its file, is expected to read on to `until`
    /// and may read on to `may`.
    pub(super) fn moved(&self, pos: u64, until: u64, may: u64) {
        self.span.pos.store(pos, Ordering::Relaxed);
        self.span.until.store(until, Ordering::Relaxed);
        self.span.may.store(may, Ordering::Relaxed);
        let now = self.positions.came_in.load(Ordering::Relaxed);
        self.span.read_at.store(now, Ordering::Relaxed);
        self.span.stopped_at.store(READS, Ordering::Relaxed);
    }

    /// The reader is not expected to read on from byte `pos`. If it does after all, it
    /// reads what it was expected to read until now.
    pub(super) fn stopped(&self, pos: u64) {
        let until = self.span.until.swap(pos, Ordering::Relaxed);
        self.span.pos.store(pos, Ordering::Relaxed);
        // One stopped before has it in `may`.
        if until > pos {
            self.span.may.store(until, Ordering::Relaxed);
            let now = self.positions.uses.load(Ordering::Relaxed);
            self.span.stopped_at.store(now, Ordering::Relaxed);
        }
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.positions.cursors().open.remove(&self.id);
    }
}

#[derive(Default)]
struct Inflight {
    generation: u64,
    /// Weak, so a fetch every reader abandoned is dropped (and its request cancelled).
    flights: HashMap<Arc<str>, WeakFlight>,
    /// Hedges racing a slow flight, likewise.
    hedges: HashMap<Arc<str>, WeakFlight>,
}

impl Inflight {
    fn of(&mut self, kind: Kind) -> &mut HashMap<Arc<str>, WeakFlight> {
        match kind {
            Kind::Fetch => &mut self.flights,
            Kind::Hedge => &mut self.hedges,
        }
    }
}

/// What a flight in [`Inflight`] is.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Fetch,
    Hedge,
}

struct WeakFlight {
    generation: u64,
    flight: WeakShared<BoxFuture<'static, Body>>,
    stage: watch::Receiver<Step>,
    need: Need,
    workload: Workload,
}

/// How far ahead of a reader the articles it may reach are kept for it, in memories (on
/// the disk, in its limits).
const FOLLOW: u64 = 2;

/// Counters since start, and what the cache holds now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub memory_bytes: u64,
    pub memory_capacity: u64,
    pub memory_items: u64,
    pub memory_hits: u64,
    /// Segments taken from a fetch another reader already had in flight.
    pub joined: u64,
    /// Segments fetched from providers.
    pub misses: u64,
    /// Bytes served without a provider request of their own.
    pub bytes_served: u64,
    pub disk: DiskStats,
}

impl Memory {
    fn get(&mut self, message_id: &str) -> Option<Bytes> {
        let used = self.positions.used();
        self.kept.get_mut(message_id).map(|kept| {
            kept.used = used;
            kept.data.clone()
        })
    }

    /// Lets go of one body: the least that is [kept for](KeptFor) a reader, and of those the
    /// least recently used. One that opened a file still read counts as expected, at most
    /// [`PROBE_BYTES`] ahead.
    fn evict(&mut self, readers: &Readers) {
        let victim = self
            .kept
            .iter()
            .min_by_key(|(_, kept)| {
                let Some(place) = &kept.place else {
                    return (KeptFor::Nobody, kept.used);
                };
                let opened =
                    (place.opening && readers.contains_key(&place.file)).then_some(PROBE_BYTES);
                let expected = next_read(place, readers, |reader| reader.until);
                let kept_for = match expected.into_iter().chain(opened).min() {
                    Some(distance) => KeptFor::Expected(Reverse(distance)),
                    None => may_reach(place, kept.used, readers, self.capacity),
                };
                (kept_for, kept.used)
            })
            .map(|(key, _)| Arc::clone(key));
        if let Some(key) = victim {
            if let Some(kept) = self.kept.remove(&key) {
                self.weight -= weight(&kept.data);
            }
        }
    }

    fn fit(&mut self, room: u64) {
        if self.weight + room <= self.capacity {
            return;
        }
        let readers = self.positions.readers(self.capacity);
        while self.weight + room > self.capacity && !self.kept.is_empty() {
            self.evict(&readers);
        }
    }
}

impl Positions {
    fn cursors(&self) -> std::sync::MutexGuard<'_, Cursors> {
        self.cursors.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a use of an article: what [`Positions::uses`] is then.
    pub(super) fn used(&self) -> u64 {
        self.uses.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// What the open readers read next, by file. One that has not read while `capacity`
    /// bytes came in reaches no further than expected.
    pub(super) fn readers(&self, capacity: u64) -> Readers {
        let came_in = self.came_in.load(Ordering::Relaxed);
        let mut by_file: Readers = HashMap::new();
        for open in self.cursors().open.values() {
            let span = &open.span;
            let until = span.until.load(Ordering::Relaxed);
            let since = came_in.saturating_sub(span.read_at.load(Ordering::Relaxed));
            let stopped_at = span.stopped_at.load(Ordering::Relaxed);
            by_file
                .entry(Arc::clone(&open.file))
                .or_default()
                .push(Reach {
                    pos: span.pos.load(Ordering::Relaxed),
                    until,
                    may: if since < capacity {
                        span.may.load(Ordering::Relaxed)
                    } else {
                        until
                    },
                    stopped_at: (since < capacity && stopped_at != READS).then_some(stopped_at),
                });
        }
        by_file
    }
}

pub(super) type Readers = HashMap<Arc<str>, Vec<Reach>>;

/// Bytes to the article from the nearest open reader of `place`'s file that reads on to
/// it; `None` when no reader does (every one has read past it, or its `end` is before it).
fn next_read(place: &Place, readers: &Readers, end: impl Fn(&Reach) -> u64) -> Option<u64> {
    readers
        .get(&place.file)?
        .iter()
        .filter(|reader| reader.pos < place.end && place.start < end(reader))
        .map(|reader| place.start.saturating_sub(reader.pos))
        .min()
}

/// Who an article is kept for, the least first: a full store lets go of that one. Of those a
/// reader comes to, the one it reaches last goes first (the bytes to it).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum KeptFor {
    Nobody,
    /// Only a reader that has [stopped](Cursor::stopped).
    Stopped(Reverse<u64>),
    /// No reader is on its way to it, but it was used after one stopped: at the place a
    /// seek went to, where another reader may follow.
    Seek,
    Reader(Reverse<u64>),
    /// A reader that is expected to read it.
    Expected(Reverse<u64>),
}

/// Who may still reach an article last used at `used` ([`Positions::used`]), in a store of
/// `capacity` bytes. A reader too far behind ([`FOLLOW`]) does not count.
pub(super) fn may_reach(place: &Place, used: u64, readers: &Readers, capacity: u64) -> KeptFor {
    let nearest = |counts: &dyn Fn(&Reach) -> bool| {
        let end = |reader: &Reach| if counts(reader) { reader.may } else { 0 };
        next_read(place, readers, end)
            .filter(|distance| *distance <= capacity.saturating_mul(FOLLOW))
            .map(Reverse)
    };
    // To a reader that stopped, what was used since is not what it left there.
    let after = |reader: &Reach| reader.stopped_at.is_some_and(|at| used > at);
    if let Some(distance) = nearest(&|reader| !after(reader)) {
        return if nearest(&|reader| reader.stopped_at.is_none()).is_some() {
            KeptFor::Reader(distance)
        } else {
            KeptFor::Stopped(distance)
        };
    }
    if readers.get(&place.file).into_iter().flatten().any(after) {
        return KeptFor::Seek;
    }
    KeptFor::Nobody
}

fn weight(data: &Bytes) -> u64 {
    (data.len() as u64).max(1)
}

impl Cache {
    #[must_use]
    pub fn new(capacity: u64) -> Self {
        let positions = Arc::<Positions>::default();
        Self {
            memory: Mutex::new(Memory {
                kept: HashMap::new(),
                weight: 0,
                capacity,
                positions: Arc::clone(&positions),
            }),
            disk: None,
            positions,
            inflight: Mutex::default(),
            memory_hits: AtomicU64::new(0),
            joined: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            bytes_served: AtomicU64::new(0),
        }
    }

    /// Keeps up to `limit` bytes of articles in `folder` too, which is the cache's own:
    /// it is made when first needed, and emptied now and by [`close`](Self::close).
    #[must_use]
    pub fn with_disk(mut self, folder: PathBuf, limit: u64) -> Self {
        self.disk = Some(Disk::start(folder, limit, Arc::clone(&self.positions)));
        self
    }

    /// Changes the byte bound of the disk, 0 for none; takes effect at once.
    pub fn set_disk_limit(&self, limit: u64) {
        if let Some(disk) = &self.disk {
            disk.set_limit(limit);
        }
    }

    /// Empties the cache's folder and stops using it, at the end of the process. Blocks
    /// until that is done, for a few seconds at most.
    pub fn close(&self) {
        if let Some(disk) = &self.disk {
            disk.close();
        }
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the memory holds `message_id`, without using it.
    #[cfg(test)]
    pub(super) fn holds(&self, message_id: &str) -> bool {
        self.memory().kept.contains_key(message_id)
    }

    /// Whether the memory holds `message_id`, using it as a read does.
    #[cfg(test)]
    pub(super) fn touch(&self, message_id: &str) -> bool {
        self.memory().get(message_id).is_some()
    }

    /// Registers a reader of `file` expected to read bytes `pos..until`, until the cursor
    /// is dropped. The file opens with its first reader, unless the memory still holds
    /// what opened it before (its readers close when a player pauses).
    pub(super) fn cursor(&self, file: Arc<str>, pos: u64, until: u64) -> Cursor {
        let opened = self.memory().kept.values().any(|kept| {
            kept.place
                .as_ref()
                .is_some_and(|place| place.opening && place.file == file)
        });
        let span = Arc::new(Span {
            pos: AtomicU64::new(pos),
            until: AtomicU64::new(until),
            may: AtomicU64::new(until),
            read_at: AtomicU64::new(self.positions.came_in.load(Ordering::Relaxed)),
            stopped_at: AtomicU64::new(READS),
        });
        let mut cursors = self.positions.cursors();
        let opening = cursors
            .open
            .values()
            .find(|open| open.file == file)
            .map_or_else(
                || Arc::new(AtomicBool::new(!opened)),
                |open| Arc::clone(&open.opening),
            );
        let id = cursors.next;
        cursors.next += 1;
        cursors.open.insert(
            id,
            Open {
                file: Arc::clone(&file),
                span: Arc::clone(&span),
                opening: Arc::clone(&opening),
            },
        );
        Cursor {
            positions: Arc::clone(&self.positions),
            id,
            file,
            span,
            opening,
        }
    }

    /// Changes the byte bound; a smaller one evicts at once.
    pub fn set_capacity(&self, capacity: u64) {
        let mut memory = self.memory();
        memory.capacity = capacity;
        memory.fit(0);
    }

    /// Keeps a decoded body for later readers, as one no open reader waits for.
    pub fn insert(&self, message_id: &str, data: Bytes) {
        self.keep(message_id, data, None);
    }

    /// Keeps a decoded body read at `place`. A body larger than the whole bound is not kept.
    pub(super) fn keep(&self, message_id: &str, data: Bytes, place: Option<Place>) {
        let mut memory = self.memory();
        let mut place = place;
        if let Some(old) = memory.kept.remove(message_id) {
            memory.weight -= weight(&old.data);
            place = place.or(old.place);
        }
        let room = weight(&data);
        if room > memory.capacity {
            return;
        }
        memory.fit(room);
        self.positions.came_in.fetch_add(room, Ordering::Relaxed);
        let used = self.positions.used();
        memory.weight += room;
        memory
            .kept
            .insert(message_id.into(), Kept { data, place, used });
    }

    #[must_use]
    pub fn stats(&self) -> CacheStats {
        let (memory_bytes, memory_capacity, memory_items) = {
            let memory = self.memory();
            (memory.weight, memory.capacity, memory.kept.len() as u64)
        };
        CacheStats {
            memory_bytes,
            memory_capacity,
            memory_items,
            memory_hits: self.memory_hits.load(Ordering::Relaxed),
            joined: self.joined.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            bytes_served: self.bytes_served.load(Ordering::Relaxed),
            disk: self.disk.as_ref().map(Disk::stats).unwrap_or_default(),
        }
    }

    /// The article's body from memory, another reader's fetch in flight, the disk, or
    /// providers; a fetched body is kept as read at `place`.
    /// Only a fetch this call starts sends to `opts.progress`; a joined one forwards the
    /// leader's stages to `opts.stage`, and is needed once `opts.need` is.
    pub(super) async fn body(
        self: &Arc<Self>,
        client: &Arc<Client>,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
        place: Option<Place>,
    ) -> Body {
        let hit = self.memory().get(message_id);
        if let Some(data) = hit {
            self.served(&self.memory_hits, &data);
            return Ok(data);
        }
        let (stage, need) = (
            opts.stage.clone(),
            opts.need.clone().unwrap_or_else(Need::now),
        );
        let (flight, mut leader, needed) =
            match self.start(client, message_id, workload, Kind::Fetch, opts, place) {
                FlightLookup::Hit(data) => return Ok(data),
                FlightLookup::Start(flight) => return flight.await,
                FlightLookup::Join(flight, leader, needed) => (flight, leader, needed),
            };
        let forward_stage = async {
            if let Some(stage) = &stage {
                loop {
                    stage.send_replace(*leader.borrow_and_update());
                    if leader.changed().await.is_err() {
                        break;
                    }
                }
            }
            std::future::pending::<()>().await;
        };
        let forward_need = async {
            need.raised().await;
            needed.raise();
            std::future::pending::<()>().await;
        };
        let data = tokio::select! {
            // The flight first, so `stage` is what this very poll left it at.
            biased;
            data = flight => data,
            () = forward_stage => unreachable!("forwarding never ends on its own"),
            () = forward_need => unreachable!("forwarding never ends on its own"),
        };
        if let Some(stage) = &stage {
            stage.send_replace(*leader.borrow());
        }
        let data = data?;
        self.served(&self.joined, &data);
        Ok(data)
    }

    /// Races a slow fetch of the article from providers, outside its flight, keeping the
    /// result as read at `place`. One hedge per article: a reader hedging an article
    /// another reader already hedges joins that hedge.
    pub(super) async fn hedge(
        self: &Arc<Self>,
        client: &Arc<Client>,
        message_id: &str,
        workload: Workload,
        opts: BodyOpts,
        place: Option<Place>,
    ) -> Body {
        let hit = self.memory().get(message_id);
        if let Some(data) = hit {
            self.served(&self.memory_hits, &data);
            return Ok(data);
        }
        match self.start(client, message_id, workload, Kind::Hedge, opts, place) {
            FlightLookup::Hit(data) => Ok(data),
            FlightLookup::Start(flight) => flight.await,
            FlightLookup::Join(flight, ..) => {
                let data = flight.await?;
                self.served(&self.joined, &data);
                Ok(data)
            }
        }
    }

    fn served(&self, counter: &AtomicU64, data: &Bytes) {
        counter.fetch_add(1, Ordering::Relaxed);
        self.bytes_served
            .fetch_add(data.len() as u64, Ordering::Relaxed);
    }

    /// The `kind` of flight in progress for `message_id`, joined; a memory hit, also when
    /// another fetch landed after the caller's own look; or a new one, registered for
    /// others to join, whose body is kept as read at `place`.
    /// A flight is joined only when it started at least as urgent as `workload`:
    /// playback never waits behind a health check's admission.
    pub(super) fn start(
        self: &Arc<Self>,
        client: &Arc<Client>,
        message_id: &str,
        workload: Workload,
        kind: Kind,
        opts: BodyOpts,
        place: Option<Place>,
    ) -> FlightLookup {
        let mut inflight = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((flight, leader, need)) = inflight
            .of(kind)
            .get(message_id)
            .filter(|running| running.workload.lane() <= workload.lane())
            .and_then(|running| {
                Some((
                    running.flight.upgrade()?,
                    running.stage.clone(),
                    running.need.clone(),
                ))
            })
        {
            return FlightLookup::Join(flight, leader, need);
        }
        // Re-check memory under `inflight.lock()`: another fetch may have inserted
        // the body and dropped `Landing` after the unlocked check in `body()`.
        let hit = self.memory().get(message_id);
        if let Some(data) = hit {
            self.served(&self.memory_hits, &data);
            return FlightLookup::Hit(data);
        }
        inflight.generation += 1;
        let generation = inflight.generation;
        let stage = opts
            .stage
            .clone()
            .unwrap_or_else(|| Arc::new(watch::channel(Step::default()).0));
        let leader = stage.subscribe();
        let need = opts.need.clone().unwrap_or_else(Need::now);
        let landing = Landing {
            cache: Arc::downgrade(self),
            key: message_id.into(),
            kind,
            generation,
        };
        let (cache, client) = (Arc::clone(self), Arc::clone(client));
        let opts = BodyOpts {
            stage: Some(stage),
            need: Some(need.clone()),
            ..opts
        };
        let joined_need = need.clone();
        let flight = async move {
            if let (Kind::Fetch, Some(disk)) = (kind, &cache.disk) {
                if let Some(data) = disk.read(&landing.key, &need).await {
                    cache
                        .bytes_served
                        .fetch_add(data.len() as u64, Ordering::Relaxed);
                    cache.keep(&landing.key, data.clone(), place);
                    drop(landing);
                    return Ok(data);
                }
            }
            cache.misses.fetch_add(1, Ordering::Relaxed);
            let body = match kind {
                Kind::Fetch => {
                    client
                        .provider_body_with(&landing.key, workload, opts)
                        .await
                }
                Kind::Hedge => client.provider_hedge(&landing.key, workload, opts).await,
            }
            .map_err(Arc::new)
            .map(|body| body.data);
            if let Ok(data) = &body {
                if let (Some(disk), Workload::Stream, Some(place)) = (&cache.disk, workload, &place)
                {
                    if !place.opening {
                        disk.offer(&landing.key, data, place);
                    }
                }
                cache.keep(&landing.key, data.clone(), place);
            }
            drop(landing);
            body
        }
        .boxed()
        .shared();
        if let Some(weak) = flight.downgrade() {
            inflight.of(kind).insert(
                message_id.into(),
                WeakFlight {
                    generation,
                    flight: weak,
                    stage: leader,
                    need: joined_need,
                    workload,
                },
            );
        }
        FlightLookup::Start(flight)
    }
}

/// Removes its flight from the in-flight map when the fetch ends or every reader
/// waiting on it has gone.
struct Landing {
    cache: std::sync::Weak<Cache>,
    key: Arc<str>,
    kind: Kind,
    generation: u64,
}

impl Drop for Landing {
    fn drop(&mut self) {
        let Some(cache) = self.cache.upgrade() else {
            return;
        };
        let mut inflight = cache
            .inflight
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let flights = inflight.of(self.kind);
        if flights
            .get(&self.key)
            .is_some_and(|running| running.generation == self.generation)
        {
            flights.remove(&self.key);
        }
    }
}
