//! The disk level of the article cache, below its memory.
//!
//! Two viewers of one film further apart than the memory holds would each download all of
//! it. The articles that a provider sent are therefore written to files too, and a fetch
//! reads them from there.
//!
//! **Layout.** Articles are appended to one segment file at a time, and a full one gets no
//! more. Space comes back one whole segment at a time, so nothing is rewritten, no file has
//! holes, and what to let go of is decided once per segment, not once per article. The rule
//! is that of the memory ([`super::cache`]): first the segments with nothing that a reader
//! may still reach, the least recently used first, then the one the readers reach last.
//!
//! An article is written when it arrives, not once the memory lets go of it. The latter
//! writes a memory's worth less per film, but for a moment neither level has the article,
//! and a reader that comes then downloads it again (docs/tla/SegmentCacheSaveLate.cfg).
//! What only opened a film is not written: the memory keeps it as long as the film is open.
//!
//! **Writing** is behind the readers: [`Disk::offer`] queues an article for the one writing
//! thread, and drops it when [`MAX_WAITING`] bytes wait. A slow disk costs the cache some
//! articles, and no reader any time. **Reading** has [`READ_THREADS`] threads of its own,
//! what a read waits for first. A disk that lets a reader wait longer than [`PATIENCE`] is
//! left alone for [`REST`]: the articles come from the providers.
//!
//! **Space.** The files never take more than the limit, nor the last of the volume
//! ([`reserve`]): as other programs fill it, the cache gives its space back.
//!
//! **Nothing outlives the process.** The files are encrypted with a key that is only in
//! memory. The cipher also proves that an article is the one that was written, so a damaged
//! one is a miss. The folder is emptied at the start and at the end.

mod folder;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use bytes::Bytes;
use tokio::sync::oneshot;

use self::folder::{Folder, Space};
use super::cache::{may_reach, Place, Positions, Readers};
use crate::nntp::Need;

/// Bytes of articles that may wait to be written.
const MAX_WAITING: u64 = 64 << 20;
/// A segment file is this part of the limit, within the two bounds after it.
const SEGMENTS: u64 = 128;
const MIN_SEGMENT: u64 = 16 << 20;
const MAX_SEGMENT: u64 = 256 << 20;
/// With room for fewer segments than this the cache keeps nothing.
const FEWEST_SEGMENTS: u64 = 4;
/// Free space the cache leaves on its volume: this part of it, within the two bounds. A
/// tenth of a volume of many terabytes is more than anything else there needs.
const RESERVE_PART: u64 = 10;
const RESERVE_LEAST: u64 = 5 << 30;
const RESERVE_MOST: u64 = 50 << 30;
/// How often the free space is looked at.
const CHECK: Duration = Duration::from_secs(5);
/// How long after an error the disk is tried again.
const RETRY: Duration = Duration::from_secs(60);
/// How long a read waits for the disk before it asks a provider.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long the disk is not read from after it was too slow.
const REST: Duration = Duration::from_secs(30);
const READ_THREADS: usize = 2;
/// How long [`Disk::close`] waits for a disk that does not answer.
const CLOSE: Duration = Duration::from_secs(5);
/// What the cipher adds to an article.
const TAG: u64 = 16;

/// Whether the cache keeps articles on the disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskState {
    /// Switched off: a limit of 0, or a cache without a folder.
    #[default]
    Off,
    On,
    /// The volume has too little free space.
    NoSpace,
    /// The folder cannot be used, or the disk had an error.
    Failed,
}

/// What the disk level holds now, and its hits since start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskStats {
    pub state: DiskState,
    pub used_bytes: u64,
    /// The most it may use now: less than its setting when the volume is nearly full.
    pub limit_bytes: u64,
    /// Articles read from the disk instead of a provider.
    pub hits: u64,
}

type SpaceOf = dyn Fn(&Folder) -> io::Result<Space> + Send + Sync;
type WriteAt = dyn Fn(&File, &[u8], u64) -> io::Result<()> + Send + Sync;
type ReadAt = dyn Fn(&File, &mut [u8], u64) -> io::Result<()> + Send + Sync;

/// What the level asks of the operating system (a test answers for it).
struct Io {
    space: Box<SpaceOf>,
    write: Box<WriteAt>,
    read: Box<ReadAt>,
}

impl Default for Io {
    fn default() -> Self {
        Self {
            space: Box::new(Folder::space),
            write: Box::new(|file, data, at| file.write_all_at(data, at)),
            read: Box::new(|file, data, at| file.read_exact_at(data, at)),
        }
    }
}

/// The sizes and times above, which a test makes smaller.
#[derive(Clone, Copy)]
struct Tuning {
    max_waiting: u64,
    min_segment: u64,
    check: Duration,
    retry: Duration,
    patience: Duration,
    rest: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            max_waiting: MAX_WAITING,
            min_segment: MIN_SEGMENT,
            check: CHECK,
            retry: RETRY,
            patience: PATIENCE,
            rest: REST,
        }
    }
}

impl Tuning {
    /// The size of a segment under `limit`.
    fn segment(&self, limit: u64) -> u64 {
        (limit / SEGMENTS)
            .clamp(self.min_segment, MAX_SEGMENT)
            .min(limit / FEWEST_SEGMENTS)
    }
}

/// The disk level. Dropping it empties the folder, without waiting for that.
pub(super) struct Disk(Arc<Level>);

struct Level {
    path: PathBuf,
    io: Io,
    tuning: Tuning,
    positions: Arc<Positions>,
    key: LessSafeKey,
    hits: AtomicU64,
    state: Mutex<State>,
    /// Wakes the writing thread.
    to_write: Condvar,
    /// Wakes a reading thread.
    to_read: Condvar,
    /// Wakes [`Disk::close`].
    ended: Condvar,
}

struct State {
    /// The setting.
    limit: u64,
    /// The setting changed since the writing thread looked.
    changed: bool,
    /// The most the files may take now: `limit`, or less on a volume that is nearly full.
    room: u64,
    trouble: Option<Trouble>,
    entries: HashMap<Arc<str>, Entry>,
    /// The articles to write, in order, and their bytes.
    queue: VecDeque<Arc<str>>,
    waiting: u64,
    /// By number, in the order they were begun.
    segments: BTreeMap<u64, Segment>,
    used: u64,
    /// Counts uses, for least recently used.
    tick: u64,
    reads: VecDeque<Read>,
    read_threads: usize,
    idle_read_threads: usize,
    /// The disk was too slow: nothing is read from it until then.
    rests_until: Option<Instant>,
    closing: bool,
    /// The writing thread has emptied the folder.
    ended: bool,
}

/// Why nothing is kept, and when that is looked at again.
#[derive(Clone, Copy)]
struct Trouble {
    state: DiskState,
    until: Instant,
}

enum Entry {
    Waiting(Bytes, Place),
    Written(At),
}

/// Where an article is.
#[derive(Clone)]
struct At {
    segment: u64,
    file: Arc<File>,
    start: u64,
    /// Without the [`TAG`] after it.
    len: usize,
    nonce: u64,
}

struct Segment {
    file: Arc<File>,
    len: u64,
    articles: Vec<(Arc<str>, Place)>,
    used: u64,
}

/// An article to read, for a flight that waits for it.
struct Read {
    id: Arc<str>,
    at: At,
    need: Need,
    to: oneshot::Sender<Option<Bytes>>,
}

/// Free space the cache leaves alone on a volume of `total` bytes.
fn reserve(total: u64) -> u64 {
    (total / RESERVE_PART).clamp(RESERVE_LEAST, RESERVE_MOST)
}

fn nonce(count: u64) -> Nonce {
    let mut nonce = [0; NONCE_LEN];
    nonce[..8].copy_from_slice(&count.to_le_bytes());
    Nonce::assume_unique_for_key(nonce)
}

impl Disk {
    /// Keeps up to `limit` bytes in the folder at `path`; none at 0. What an earlier
    /// process left there is deleted either way.
    pub(super) fn start(path: PathBuf, limit: u64, positions: Arc<Positions>) -> Self {
        Self::start_with(path, limit, positions, Io::default(), Tuning::default())
    }

    fn start_with(
        path: PathBuf,
        limit: u64,
        positions: Arc<Positions>,
        io: Io,
        tuning: Tuning,
    ) -> Self {
        let mut key = [0; 32];
        aws_lc_rs::rand::fill(&mut key).expect("the system has random bytes");
        let key = UnboundKey::new(&AES_256_GCM, &key).expect("a key of 32 bytes");
        let level = Arc::new(Level {
            path,
            io,
            tuning,
            positions,
            key: LessSafeKey::new(key),
            hits: AtomicU64::new(0),
            state: Mutex::new(State {
                limit,
                changed: false,
                room: limit,
                trouble: None,
                entries: HashMap::new(),
                queue: VecDeque::new(),
                waiting: 0,
                segments: BTreeMap::new(),
                used: 0,
                tick: 0,
                reads: VecDeque::new(),
                read_threads: 0,
                idle_read_threads: 0,
                rests_until: None,
                closing: false,
                ended: false,
            }),
            to_write: Condvar::new(),
            to_read: Condvar::new(),
            ended: Condvar::new(),
        });
        let writer = Arc::clone(&level);
        let spawned = std::thread::Builder::new()
            .name("usenet-cache".into())
            .spawn(move || Writer::new(&writer).run());
        if let Err(error) = spawned {
            tracing::warn!(%error, "usenet cache: no thread to write with; nothing is saved on the disk");
            let mut state = level.state();
            (state.closing, state.ended) = (true, true);
        }
        Self(level)
    }

    /// Changes the limit. The writing thread follows at once: it deletes what is too much.
    pub(super) fn set_limit(&self, limit: u64) {
        let mut state = self.0.state();
        if state.limit != limit {
            (state.limit, state.changed) = (limit, true);
            self.0.to_write.notify_all();
        }
    }

    /// Queues `data` to be written, unless it is there already, the queue is full or the
    /// disk is not used now. Never waits for the disk.
    pub(super) fn offer(&self, id: &Arc<str>, data: &Bytes, place: &Place) {
        let mut state = self.0.state();
        let len = data.len() as u64;
        if state.closing
            || state.trouble.is_some()
            || len + TAG > self.0.tuning.segment(state.limit)
            || state.waiting + len > self.0.tuning.max_waiting
            || state.entries.contains_key(id)
        {
            return;
        }
        state.waiting += len;
        state.queue.push_back(Arc::clone(id));
        let entry = Entry::Waiting(data.clone(), place.clone());
        state.entries.insert(Arc::clone(id), entry);
        self.0.to_write.notify_all();
    }

    /// The article, when the disk has it (or it waits to be written) and gives it in time.
    /// `need` is raised once a read waits for it: until then it may take as long as it
    /// takes, behind what others need.
    pub(super) async fn read(&self, id: &str, need: &Need) -> Option<Bytes> {
        let (to, read) = oneshot::channel();
        {
            let mut state = self.0.state();
            if state.closing {
                return None;
            }
            let (id, entry) = state.entries.get_key_value(id)?;
            let at = match entry {
                Entry::Waiting(data, _) => {
                    self.0.hits.fetch_add(1, Ordering::Relaxed);
                    return Some(data.clone());
                }
                Entry::Written(at) => at.clone(),
            };
            let id = Arc::clone(id);
            if state
                .rests_until
                .is_some_and(|until| Instant::now() < until)
            {
                return None;
            }
            state.tick += 1;
            let tick = state.tick;
            if let Some(segment) = state.segments.get_mut(&at.segment) {
                segment.used = tick;
            }
            let need = need.clone();
            state.reads.push_back(Read { id, at, need, to });
            self.0.wake_reader(&mut state);
        }
        let too_long = async {
            need.raised().await;
            tokio::time::sleep(self.0.tuning.patience).await;
        };
        let data = tokio::select! {
            biased;
            data = read => data.ok().flatten(),
            () = too_long => {
                self.0.too_slow();
                None
            }
        }?;
        self.0.hits.fetch_add(1, Ordering::Relaxed);
        Some(data)
    }

    pub(super) fn stats(&self) -> DiskStats {
        let state = self.0.state();
        let on = state.limit > 0 && !state.closing;
        DiskStats {
            state: match &state.trouble {
                _ if !on => DiskState::Off,
                Some(trouble) => trouble.state,
                None => DiskState::On,
            },
            used_bytes: state.used,
            limit_bytes: if on { state.room.min(state.limit) } else { 0 },
            hits: self.0.hits.load(Ordering::Relaxed),
        }
    }

    /// Drops what waits to be written, empties the folder and ends the threads. Waits for
    /// that, but not for a disk that does not answer.
    pub(super) fn close(&self) {
        let state = self.0.close();
        let (_state, waited) = self
            .0
            .ended
            .wait_timeout_while(state, CLOSE, |state| !state.ended)
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            tracing::warn!(
                "usenet cache: the disk does not answer; the next start deletes its files"
            );
        }
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        drop(self.0.close());
    }
}

impl Level {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) -> MutexGuard<'_, State> {
        let mut state = self.state();
        state.closing = true;
        state.reads.clear();
        self.to_write.notify_all();
        self.to_read.notify_all();
        state
    }

    /// The disk let a reader wait: whoever waits for it asks a provider, and so does
    /// everybody for a while.
    fn too_slow(&self) {
        let mut state = self.state();
        let now = Instant::now();
        if state.rests_until.is_none_or(|until| until <= now) {
            tracing::warn!(
                "usenet cache: the disk is too slow; articles come from the providers for a while"
            );
        }
        state.rests_until = Some(now + self.tuning.rest);
        // Their flights go on without the disk.
        state.reads.clear();
    }

    /// Has a thread take the read just queued: one that waits, or a new one.
    fn wake_reader(self: &Arc<Self>, state: &mut State) {
        if state.idle_read_threads >= state.reads.len() || state.read_threads == READ_THREADS {
            self.to_read.notify_one();
            return;
        }
        let level = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("usenet-cache-read".into())
            .spawn(move || level.serve_reads());
        match spawned {
            Ok(_) => state.read_threads += 1,
            // The threads there are take it; with none, the flight goes on without the disk.
            Err(_) if state.read_threads > 0 => {}
            Err(_) => state.reads.clear(),
        }
    }

    /// What a reading thread does until the cache closes.
    fn serve_reads(&self) {
        let mut state = self.state();
        while !state.closing {
            // A flight whose readers all left waits no more.
            state.reads.retain(|read| !read.to.is_closed());
            let needed = state.reads.iter().position(|read| read.need.is_now());
            let Some(read) = state.reads.remove(needed.unwrap_or(0)) else {
                state.idle_read_threads += 1;
                state = self
                    .to_read
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                state.idle_read_threads -= 1;
                continue;
            };
            drop(state);
            let data = self.open(&read.id, &read.at);
            if data.is_none() {
                self.forget(&read.id, &read.at);
            }
            let _ = read.to.send(data);
            state = self.state();
        }
    }

    /// Reads and decrypts the article at `at`; `None` when it is not what was written.
    fn open(&self, id: &str, at: &At) -> Option<Bytes> {
        let mut data = vec![0; at.len + TAG as usize];
        let read = (self.io.read)(&at.file, &mut data, at.start).and_then(|()| {
            self.key
                .open_in_place(nonce(at.nonce), Aad::from(id.as_bytes()), &mut data)
                .map(|_| ())
                .map_err(|_| io::Error::other("it is damaged"))
        });
        if let Err(error) = read {
            tracing::warn!(%error, "usenet cache: a saved article cannot be read; a provider sends it again");
            return None;
        }
        data.truncate(at.len);
        Some(data.into())
    }

    /// Forgets the copy at `at`, so that the article is saved again when it comes again.
    fn forget(&self, id: &str, at: &At) {
        let mut state = self.state();
        if state.holds(id, at.segment) {
            state.entries.remove(id);
        }
    }
}

impl State {
    /// Whether the copy of `id` that counts is in `segment`.
    fn holds(&self, id: &str, segment: u64) -> bool {
        matches!(self.entries.get(id), Some(Entry::Written(at)) if at.segment == segment)
    }

    /// Forgets segments, but not `writing`, until the files take `most` bytes at most: the
    /// ones with nothing a reader may reach first, the least recently used first, then the
    /// one the readers reach last. The numbers of those forgotten, to delete.
    fn shrink(&mut self, most: u64, writing: Option<u64>, readers: &Readers) -> Vec<u64> {
        if self.used <= most {
            return Vec::new();
        }
        let mut order: Vec<_> = self
            .segments
            .iter()
            .filter(|(number, _)| Some(**number) != writing)
            .map(|(number, segment)| {
                let nearest = segment
                    .articles
                    .iter()
                    .filter_map(|(_, place)| may_reach(place, readers, self.limit))
                    .min();
                // What nobody reaches is further than anything.
                let distance = nearest.unwrap_or(u64::MAX);
                (Reverse(distance), segment.used, *number)
            })
            .collect();
        order.sort_unstable();
        let mut gone = Vec::new();
        for (_, _, number) in order {
            if self.used <= most {
                break;
            }
            self.remove(number);
            gone.push(number);
        }
        gone
    }

    fn remove(&mut self, number: u64) {
        if let Some(segment) = self.segments.remove(&number) {
            self.used -= segment.len;
            for (id, _) in &segment.articles {
                if self.holds(id, number) {
                    self.entries.remove(id);
                }
            }
        }
    }
}

/// What the writing thread does next.
enum Work {
    Write(Arc<str>, Bytes, Place),
    /// Look at the limit and the free space.
    Check,
    Close,
}

/// The writing thread: the only one that makes, fills and deletes the files.
struct Writer<'a> {
    level: &'a Level,
    folder: Option<Folder>,
    /// The segment being filled.
    writing: Option<u64>,
    /// Segments begun, and articles sealed: each gets a number of its own.
    begun: u64,
    sealed: u64,
    checked: Instant,
    /// What was last logged about the state, so that each change is one line.
    told: DiskState,
    told_smaller: bool,
    buffer: Vec<u8>,
}

impl<'a> Writer<'a> {
    fn new(level: &'a Level) -> Self {
        Self {
            level,
            folder: None,
            writing: None,
            begun: 0,
            sealed: 0,
            checked: Instant::now(),
            told: DiskState::On,
            told_smaller: false,
            buffer: Vec::new(),
        }
    }

    fn run(mut self) {
        self.check();
        loop {
            match self.next() {
                Work::Write(id, data, place) => {
                    if let Err(error) = self.write(&id, &data, place) {
                        self.failed(&error);
                    }
                }
                Work::Check => self.check(),
                Work::Close => break,
            }
        }
        self.empty(None);
        self.level.state().ended = true;
        self.level.ended.notify_all();
    }

    fn next(&self) -> Work {
        let level = self.level;
        let mut state = level.state();
        loop {
            if state.closing {
                return Work::Close;
            }
            if std::mem::take(&mut state.changed) {
                return Work::Check;
            }
            if let Some(id) = state.queue.pop_front() {
                if let Some(Entry::Waiting(data, place)) = state.entries.get(&id) {
                    return Work::Write(id, data.clone(), place.clone());
                }
                continue;
            }
            if state.segments.is_empty() && state.trouble.is_none() {
                state = level
                    .to_write
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let (guard, waited) = level
                .to_write
                .wait_timeout(state, level.tuning.check)
                .unwrap_or_else(PoisonError::into_inner);
            state = guard;
            if waited.timed_out() {
                return Work::Check;
            }
        }
    }

    /// Follows the setting and the free space: forgets what is too much, and ends or
    /// begins a time in which nothing is kept.
    fn check(&mut self) {
        self.checked = Instant::now();
        let (limit, trouble) = {
            let state = self.level.state();
            (state.limit, state.trouble)
        };
        if trouble.is_some_and(|trouble| limit > 0 && self.checked < trouble.until) {
            return;
        }
        if self.folder.is_none() {
            match Folder::open(&self.level.path, limit > 0) {
                Ok(folder) => self.folder = folder,
                Err(error) => return self.failed(&error),
            }
        }
        if limit == 0 {
            self.empty(None);
            self.folder = None;
            (self.told, self.told_smaller) = (DiskState::On, false);
            return;
        }
        if let Err(error) = self.fit(limit, trouble.is_some()) {
            self.failed(&error);
        }
    }

    /// Brings the files within what the volume has room for.
    fn fit(&mut self, limit: u64, was_full: bool) -> io::Result<()> {
        let folder = self.folder.as_ref().expect("a folder to look at");
        let space = (self.level.io.space)(folder)?;
        let used = self.level.state().used;
        let volume = (used + space.free).saturating_sub(reserve(space.total));
        let room = limit.min(volume);
        // A little more to begin again than to go on, so that it does not change to and fro.
        let least = self.level.tuning.segment(limit) * FEWEST_SEGMENTS;
        if room < least || (was_full && room < limit.min(2 * least)) {
            if std::mem::replace(&mut self.told, DiskState::NoSpace) != DiskState::NoSpace {
                tracing::warn!(
                    free = space.free,
                    keeps_free = reserve(space.total),
                    "usenet cache: too little free space; articles are kept in memory only"
                );
            }
            self.empty(Some(Trouble {
                state: DiskState::NoSpace,
                until: self.checked,
            }));
            return Ok(());
        }
        if room < limit && !std::mem::replace(&mut self.told_smaller, true) {
            tracing::info!(
                bytes = room,
                setting = limit,
                "usenet cache: smaller than its setting, to leave free space on the disk"
            );
        }
        {
            let mut state = self.level.state();
            (state.room, state.trouble) = (room, None);
        }
        self.shrink(room)
    }

    /// Deletes segments until the files take `most` bytes at most.
    fn shrink(&mut self, most: u64) -> io::Result<()> {
        let limit = self.level.state().limit;
        let readers = self.level.positions.readers(limit);
        let gone = {
            let mut state = self.level.state();
            let mut gone = state.shrink(most, self.writing, &readers);
            if state.used > most {
                gone.extend(self.writing.take().inspect(|number| state.remove(*number)));
            }
            gone
        };
        if let Some(folder) = &self.folder {
            for number in gone {
                folder.delete(number)?;
            }
        }
        Ok(())
    }

    /// Forgets and deletes everything; with `trouble`, also refuses more from now on.
    fn empty(&mut self, trouble: Option<Trouble>) {
        let gone = {
            let mut state = self.level.state();
            state.queue.clear();
            state.entries.clear();
            (state.waiting, state.used, state.room) = (0, 0, 0);
            state.trouble = trouble;
            std::mem::take(&mut state.segments)
        };
        self.writing = None;
        if let Some(folder) = &self.folder {
            for number in gone.into_keys() {
                if let Err(error) = folder.delete(number) {
                    tracing::warn!(%error, "usenet cache: a file cannot be deleted");
                }
            }
        }
    }

    /// Keeps nothing for a while: the folder cannot be used, or the disk had an error.
    fn failed(&mut self, error: &io::Error) {
        let full = matches!(
            error.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        );
        let state = if full {
            DiskState::NoSpace
        } else {
            DiskState::Failed
        };
        self.empty(Some(Trouble {
            state,
            until: Instant::now() + self.level.tuning.retry,
        }));
        self.folder = None;
        if std::mem::replace(&mut self.told, state) != state {
            tracing::warn!(
                folder = %self.level.path.display(), %error,
                "usenet cache: the folder cannot be used; articles are kept in memory only"
            );
        }
    }

    fn write(&mut self, id: &Arc<str>, data: &[u8], place: Place) -> io::Result<()> {
        if self.checked.elapsed() >= self.level.tuning.check {
            self.check();
        }
        let len = data.len() as u64 + TAG;
        let Some((segment, file, start)) = self.segment_for(len)? else {
            let mut state = self.level.state();
            if state.entries.remove(id).is_some() {
                state.waiting -= data.len() as u64;
            }
            return Ok(());
        };
        self.sealed += 1;
        self.buffer.clear();
        self.buffer.extend_from_slice(data);
        self.level
            .key
            .seal_in_place_append_tag(
                nonce(self.sealed),
                Aad::from(id.as_bytes()),
                &mut self.buffer,
            )
            .map_err(|_| io::Error::other("an article cannot be encrypted"))?;
        (self.level.io.write)(&file, &self.buffer, start)?;
        // Kept from now on: its first good write ends a time of trouble.
        self.told = DiskState::On;

        let mut state = self.level.state();
        state.tick += 1;
        let tick = state.tick;
        state.used += len;
        state.waiting -= data.len() as u64;
        if let Some(segment) = state.segments.get_mut(&segment) {
            segment.len += len;
            segment.used = tick;
            segment.articles.push((Arc::clone(id), place));
        }
        let at = At {
            segment,
            file,
            start,
            len: data.len(),
            nonce: self.sealed,
        };
        state.entries.insert(Arc::clone(id), Entry::Written(at));
        Ok(())
    }

    /// The segment that takes the next `len` bytes, its file and where they go: the one
    /// being filled, or a new one, for which there is room first. `None` when nothing is
    /// kept now, or nothing as large.
    fn segment_for(&mut self, len: u64) -> io::Result<Option<(u64, Arc<File>, u64)>> {
        let (room, size) = {
            let state = self.level.state();
            let size = self.level.tuning.segment(state.limit);
            if state.room == 0 || len > size {
                return Ok(None);
            }
            if let Some(number) = self.writing {
                let segment = &state.segments[&number];
                if segment.len + len <= size {
                    return Ok(Some((number, Arc::clone(&segment.file), segment.len)));
                }
            }
            (state.room, size)
        };
        self.writing = None;
        self.shrink(room.saturating_sub(size))?;
        let folder = self
            .folder
            .as_ref()
            .expect("opened before an article is written");
        self.begun += 1;
        let file = Arc::new(folder.create(self.begun)?);
        let segment = Segment {
            file: Arc::clone(&file),
            len: 0,
            articles: Vec::new(),
            used: 0,
        };
        self.level.state().segments.insert(self.begun, segment);
        self.writing = Some(self.begun);
        Ok(Some((self.begun, file, 0)))
    }
}
