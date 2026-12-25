//! Segment cache for transcoded output. Readers hold references across eviction.
use crate::error::{Error, Result};
use crate::lru::LruMap;
use crate::transcode::log::Logger;
use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, LazyLock, Mutex,
    },
};

pub static ERR_CLOSED: LazyLock<Error> = LazyLock::new(|| Error::new("transcode store: closed"));
pub static ERR_TOO_LARGE: LazyLock<Error> =
    LazyLock::new(|| Error::new("transcode store: segment exceeds the per-upload limit"));
pub static ERR_BAD_NAME: LazyLock<Error> =
    LazyLock::new(|| Error::new("transcode store: invalid stream name or segment index"));
const DEFAULT_MAX_SEGMENT: i64 = 64 << 20;
const MEMORY_CACHE_BYTES: i64 = 512 << 20;
const DISK_CACHE_MAX: i64 = 4 << 30;
const MARKER: &str = ".vod-transcode";
const MARKER_TEXT: &[u8] =
    b"kownip transcode work directory: its contents are deleted at start and at close\n";

/// Filesystem size, whether it is RAM-backed, and the error. It is overridable
/// so the startup-line test can measure a synthetic filesystem.
pub type Statfs = fn(&Path) -> (u64, bool, Option<io::Error>);

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub storage: String,
    pub work_dir: PathBuf,
    pub cache_bytes: i64,
    pub max_segment: i64,
    pub logger: Option<Logger>,
    pub statfs: Option<Statfs>,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Key {
    stream: String,
    index: i64,
}
struct Entry {
    size: i64,
    refs: usize,
    memory: Option<Arc<[u8]>>,
    generation: u64,
}
struct State {
    entries: LruMap<Key, Entry>,
    bytes: i64,
    closed: bool,
    /// Set while over the cap with nothing evictable, so the warning fires once
    /// per crossing.
    over: bool,
    next_generation: u64,
}
struct Inner {
    dir: Option<PathBuf>,
    max_segment: i64,
    cap_bytes: AtomicI64,
    logger: Logger,
    state: Mutex<State>,
}
#[derive(Clone)]
pub struct Cache {
    inner: Arc<Inner>,
}

/// A segment read by [`Cache::stage`] and not visible yet.
pub struct Upload {
    key: Key,
    staged: Staged,
}

enum Staged {
    /// The cache had the segment before the body was read.
    Duplicate(i64),
    Memory(Vec<u8>),
    Disk(tempfile::NamedTempFile, i64),
}
impl Staged {
    fn size(&self) -> i64 {
        match self {
            Self::Memory(d) => d.len() as i64,
            Self::Duplicate(n) | Self::Disk(_, n) => *n,
        }
    }
}
fn ioerr(e: io::Error) -> Error {
    Error::new(format!("transcode store: {e}"))
}
fn raw_ioerr(e: io::Error) -> Error {
    Error::new(e.to_string())
}
fn check_name(stream: &str, index: i64) -> Result<()> {
    if index < 0
        || stream.is_empty()
        || stream.starts_with('.')
        || stream.contains(['/', '\\', ':', '\0'])
    {
        Err(ERR_BAD_NAME.clone())
    } else {
        Ok(())
    }
}
fn path(root: &Path, key: &Key) -> PathBuf {
    root.join(&key.stream).join(format!("seg-{}.ts", key.index))
}
fn remove_child(p: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    if m.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}
fn mkdir_all(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}
fn clear_dir(dir: &Path) -> Result<()> {
    let mut errors = Vec::new();
    for entry in fs::read_dir(dir).map_err(ioerr)? {
        let entry = entry.map_err(ioerr)?;
        if entry.file_name() != MARKER {
            if let Err(e) = remove_child(&entry.path()) {
                errors.push(Error::new(e.to_string()));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::wrap_all(
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            &errors,
        ))
    }
}
fn prepare_dir(dir: &Path) -> Result<()> {
    match fs::metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            mkdir_all(dir).map_err(ioerr)?;
            write_marker(dir)?;
            return Ok(());
        }
        Err(e) => return Err(ioerr(e)),
        Ok(m) if !m.is_dir() => {
            return Err(Error::new(format!(
                "transcode store: {} is not a directory",
                dir.display()
            )))
        }
        _ => (),
    }
    let mut entries = fs::read_dir(dir).map_err(ioerr)?;
    if fs::metadata(dir.join(MARKER)).is_ok() {
        return clear_dir(dir);
    }
    if entries.next().transpose().map_err(ioerr)?.is_some() {
        return Err(Error::new(format!(
            "transcode store: {} is not empty and has no {MARKER} marker; refusing to use it",
            dir.display()
        )));
    }
    write_marker(dir)
}
fn write_marker(dir: &Path) -> Result<()> {
    use std::fs::OpenOptions;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
        .open(dir.join(MARKER))
        .and_then(|mut f| f.write_all(MARKER_TEXT))
        .map_err(ioerr)
}
fn disk_default_cap(total: Option<u64>) -> i64 {
    total
        .map(|n| (n / 4).min(DISK_CACHE_MAX as u64) as i64)
        .unwrap_or(DISK_CACHE_MAX)
}

fn slog_value(value: &str) -> String {
    crate::transcode::log::text_value(value.as_bytes())
}
/// Filesystem magic numbers from linux/magic.h. Some distributions mount /tmp
/// as tmpfs, so a disk cache there is RAM in practice.
// statfs's `f_type` is i32, u32, i64 or u64 depending on the target
// (`rustix::fs::FsWord`); the magic numbers are 32-bit patterns, so they are
// declared in that type and `f_type` is compared as it comes.
#[cfg(target_os = "linux")]
const TMPFS_MAGIC: rustix::fs::FsWord = 0x0102_1994_u32 as rustix::fs::FsWord;
#[cfg(target_os = "linux")]
const RAMFS_MAGIC: rustix::fs::FsWord = 0x8584_58f6_u32 as rustix::fs::FsWord;

/// statfs reports the size of the filesystem holding path and whether it is
/// RAM-backed. Only Linux sets the RAM flag.
#[cfg(unix)]
fn filesystem_stat(dir: &Path) -> (u64, bool, Option<io::Error>) {
    match rustix::fs::statfs(dir) {
        Ok(s) => {
            let total = s.f_blocks.wrapping_mul(s.f_bsize as u64);
            #[cfg(target_os = "linux")]
            let ram = s.f_type == TMPFS_MAGIC || s.f_type == RAMFS_MAGIC;
            #[cfg(not(target_os = "linux"))]
            let ram = false;
            (total, ram, None)
        }
        Err(err) => (
            0,
            false,
            Some(io::Error::from_raw_os_error(err.raw_os_error())),
        ),
    }
}
#[cfg(not(unix))]
fn filesystem_stat(_dir: &Path) -> (u64, bool, Option<io::Error>) {
    (0, false, None)
}
impl Cache {
    pub fn new(cfg: Config) -> Result<Self> {
        if cfg.cache_bytes < 0 {
            return Err(Error::new(format!(
                "transcode store: negative CacheBytes {}",
                cfg.cache_bytes
            )));
        }
        let max_segment = if cfg.max_segment == 0 {
            DEFAULT_MAX_SEGMENT
        } else {
            cfg.max_segment
        };
        if max_segment < 0 {
            return Err(Error::new(format!(
                "transcode store: negative MaxSegment {max_segment}"
            )));
        }
        let (dir, default_cap, ram_backed) = match cfg.storage.as_str() {
            "memory" => (None, MEMORY_CACHE_BYTES, true),
            "disk" => {
                if cfg.work_dir.as_os_str().is_empty() {
                    return Err(Error::new("transcode store: disk storage needs WorkDir"));
                }
                let dir = if cfg.work_dir.is_absolute() {
                    cfg.work_dir
                } else {
                    std::env::current_dir().map_err(ioerr)?.join(cfg.work_dir)
                };
                prepare_dir(&dir)?;
                let stat = cfg.statfs.unwrap_or(filesystem_stat);
                let (total, ram, err) = stat(&dir);
                let cap = disk_default_cap(if err.is_some() { None } else { Some(total) });
                (Some(dir), cap, ram)
            }
            _ => {
                return Err(Error::new(format!(
                    "transcode store: unknown storage {:?}",
                    cfg.storage
                )))
            }
        };
        let cap_bytes = if cfg.cache_bytes == 0 {
            default_cap
        } else {
            cfg.cache_bytes
        };
        let logger = cfg.logger.clone().unwrap_or_default();
        let dir_text = dir
            .as_ref()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        logger.info(
            "transcode segments",
            &format!(
                "storage={} dir={} ram_backed={} cap_bytes={}",
                cfg.storage,
                slog_value(&dir_text),
                ram_backed,
                cap_bytes
            ),
        );
        Ok(Self {
            inner: Arc::new(Inner {
                dir,
                max_segment,
                cap_bytes: AtomicI64::new(cap_bytes),
                logger,
                state: Mutex::new(State {
                    entries: LruMap::default(),
                    bytes: 0,
                    closed: false,
                    over: false,
                    next_generation: 0,
                }),
            }),
        })
    }
    /// Reads a segment's body without making the segment visible. Dropping the
    /// result discards it.
    pub fn stage(&self, stream: &str, index: i64, reader: &mut dyn Read) -> Result<Upload> {
        check_name(stream, index)?;
        let key = Key {
            stream: stream.into(),
            index,
        };
        let cached = {
            let state = self.inner.state.lock().unwrap();
            if state.closed {
                return Err(ERR_CLOSED.clone());
            }
            state.entries.contains_key(&key)
        };
        let max = self.inner.max_segment as u64;
        let mut reader = reader.take(max + 1);
        let staged = if cached {
            let n = io::copy(&mut reader, &mut io::sink()).map_err(raw_ioerr)?;
            Staged::Duplicate(n as i64)
        } else if let Some(dir) = &self.inner.dir {
            let dir = dir.join(stream);
            mkdir_all(&dir).map_err(ioerr)?;
            let mut tmp = tempfile::Builder::new()
                .prefix(".tmp-")
                .tempfile_in(dir)
                .map_err(ioerr)?;
            let n = io::copy(&mut reader, &mut tmp).map_err(raw_ioerr)?;
            tmp.flush().map_err(raw_ioerr)?;
            Staged::Disk(tmp, n as i64)
        } else {
            let mut data = Vec::new();
            reader.read_to_end(&mut data).map_err(raw_ioerr)?;
            Staged::Memory(data)
        };
        if staged.size() as u64 > max {
            return Err(ERR_TOO_LARGE.clone());
        }
        Ok(Upload { key, staged })
    }
    /// Makes a staged segment visible. False means the cache already has the
    /// segment, and keeps its first copy.
    pub fn commit(&self, upload: Upload) -> Result<bool> {
        let Upload { key, staged } = upload;
        let size = staged.size();
        let mut state = self.inner.state.lock().unwrap();
        if state.closed {
            return Err(ERR_CLOSED.clone());
        }
        if state.entries.contains_key(&key) {
            return Ok(false);
        }
        let memory = match staged {
            Staged::Duplicate(_) => return Ok(false),
            Staged::Memory(data) => Some(Arc::from(data)),
            Staged::Disk(tmp, _) => {
                match fs::hard_link(tmp.path(), path(self.inner.dir.as_ref().unwrap(), &key)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                    Err(e) => return Err(ioerr(e)),
                }
                None
            }
        };
        let generation = state.next_generation;
        state.next_generation = state.next_generation.wrapping_add(1);
        state.bytes += size;
        state.entries.insert(
            key.clone(),
            Entry {
                size,
                refs: 1,
                memory,
                generation,
            },
        );
        self.inner.evict(&mut state);
        if let Some(e) = state.entries.peek_mut(&key) {
            e.refs -= 1;
        }
        Ok(true)
    }
    pub fn has(&self, stream: &str, index: i64) -> bool {
        self.inner.state.lock().unwrap().entries.contains_key(&Key {
            stream: stream.into(),
            index,
        })
    }
    pub fn open(&self, stream: &str, index: i64) -> Option<Segment> {
        check_name(stream, index).ok()?;
        let key = Key {
            stream: stream.into(),
            index,
        };
        let mut state = self.inner.state.lock().unwrap();
        let entry = state.entries.touch(&key)?;
        entry.refs += 1;
        let generation = entry.generation;
        let size = entry.size;
        let memory = entry.memory.clone();
        // Open while holding the reference and lock so a concurrent close cannot clear the file first.
        let reader = match memory {
            Some(data) => Reader::Memory(Cursor::new(data)),
            None => match File::open(path(self.inner.dir.as_ref().unwrap(), &key)) {
                Ok(f) => Reader::Disk(f),
                Err(err) => {
                    state.entries.peek_mut(&key).unwrap().refs -= 1;
                    self.inner.evict(&mut state);
                    self.inner.logger.warn(
                        "transcode segment open",
                        &format!(
                            "stream={} k={} err={}",
                            slog_value(stream),
                            index,
                            slog_value(&err.to_string())
                        ),
                    );
                    return None;
                }
            },
        };
        drop(state);
        Some(Segment {
            inner: self.inner.clone(),
            key,
            generation,
            size,
            reader,
            closed: false,
        })
    }
    #[cfg(test)]
    pub fn drop_stream(&self, stream: &str) {
        let mut s = self.inner.state.lock().unwrap();
        let keys: Vec<_> = s
            .entries
            .iter()
            .rev()
            .filter(|(k, e)| k.stream == stream && e.refs == 0)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.inner.remove(&mut s, &key);
        }
    }
    pub fn bytes(&self) -> i64 {
        self.inner.state.lock().unwrap().bytes
    }
    /// The cap cannot be lowered through the public API.
    #[cfg(test)]
    fn set_cap(&self, bytes: i64) {
        self.inner.cap_bytes.store(bytes, Ordering::Relaxed);
    }
    pub fn close(&self) -> Result<()> {
        let mut s = self.inner.state.lock().unwrap();
        if s.closed {
            return Ok(());
        }
        s.closed = true;
        s.entries.clear();
        s.bytes = 0;
        drop(s);
        if let Some(dir) = &self.inner.dir {
            clear_dir(dir)?;
        }
        Ok(())
    }
}
impl Inner {
    fn remove(&self, state: &mut State, key: &Key) {
        if let Some(e) = state.entries.remove(key) {
            state.bytes -= e.size;
            if let Some(dir) = &self.dir {
                if let Err(err) = fs::remove_file(path(dir, key)) {
                    self.logger.warn(
                        "transcode segment remove",
                        &format!(
                            "stream={} k={} err={}",
                            slog_value(&key.stream),
                            key.index,
                            slog_value(&err.to_string())
                        ),
                    );
                }
            }
        }
    }
    fn evict(&self, state: &mut State) {
        let cap = self.cap_bytes.load(Ordering::Relaxed);
        while state.bytes > cap {
            let key = state
                .entries
                .iter()
                .find(|(_, e)| e.refs == 0)
                .map(|(k, _)| k.clone());
            match key {
                Some(k) => self.remove(state, &k),
                None => {
                    // A reader must not lose a segment it is using; staying
                    // over the cap logs once for the crossing.
                    if !state.over {
                        state.over = true;
                        self.logger.warn(
                            "transcode segments over cap, every segment is in use",
                            &format!("bytes={} cap_bytes={}", state.bytes, cap),
                        );
                    }
                    return;
                }
            }
        }
        state.over = false;
    }
}
enum Reader {
    Memory(Cursor<Arc<[u8]>>),
    Disk(File),
}
pub struct Segment {
    inner: Arc<Inner>,
    key: Key,
    generation: u64,
    size: i64,
    reader: Reader,
    closed: bool,
}
impl Segment {
    pub fn size(&self) -> i64 {
        self.size
    }
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Drop disk file before releasing the reference, including on Windows.
        if matches!(self.reader, Reader::Disk(_)) {
            self.reader = Reader::Memory(Cursor::new(Arc::from([])));
        }
        let mut s = self.inner.state.lock().unwrap();
        if let Some(e) = s.entries.peek_mut(&self.key) {
            if e.generation == self.generation {
                e.refs -= 1;
            }
        }
        self.inner.evict(&mut s);
    }
}
impl Drop for Segment {
    fn drop(&mut self) {
        self.close();
    }
}
impl Read for Segment {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.reader {
            Reader::Memory(r) => r.read(buf),
            Reader::Disk(r) => r.read(buf),
        }
    }
}
impl Seek for Segment {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match &mut self.reader {
            Reader::Memory(r) => r.seek(pos),
            Reader::Disk(r) => r.seek(pos),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, sync::Arc};
    fn each(cfg: Config, test: impl Fn(&Cache, &Path)) {
        for storage in ["memory", "disk"] {
            let temp = tempfile::tempdir().unwrap();
            let mut cfg = cfg.clone();
            cfg.storage = storage.into();
            cfg.work_dir = temp.path().join("work");
            let c = Cache::new(cfg).unwrap();
            test(&c, temp.path());
            c.close().unwrap();
        }
    }
    fn put(c: &Cache, stream: &str, k: i64, mut body: impl Read) -> Result<bool> {
        c.commit(c.stage(stream, k, &mut body)?)
    }
    fn read(c: &Cache, stream: &str, k: i64) -> Vec<u8> {
        let mut seg = c.open(stream, k).unwrap();
        let mut bytes = Vec::new();
        seg.read_to_end(&mut bytes).unwrap();
        bytes
    }
    #[test]
    fn limits_and_failed_reads_remove_staging() {
        struct Fail(bool);
        impl Read for Fail {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if !self.0 {
                    self.0 = true;
                    buf[..7].copy_from_slice(b"partial");
                    Ok(7)
                } else {
                    Err(io::Error::other("connection reset"))
                }
            }
        }
        each(
            Config {
                max_segment: 8,
                ..Default::default()
            },
            |c, root| {
                let too_large = |c| put(c, "s", 0, &b"123456789"[..]).unwrap_err();
                assert!(too_large(c).is(&ERR_TOO_LARGE));
                assert!(!c.has("s", 0));
                assert_eq!(c.bytes(), 0);
                assert!(put(c, "s", 0, Fail(false)).is_err());
                assert!(!c.has("s", 0));
                let staged = c.stage("s", 0, &mut &b"cut"[..]).unwrap();
                assert!(!c.has("s", 0), "a staged segment is visible");
                drop(staged);
                let dir = root.join("work/s");
                if dir.exists() {
                    assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
                }
                assert!(put(c, "s", 0, &b"first"[..]).unwrap());
                assert!(!put(c, "s", 0, &b"second"[..]).unwrap());
                assert_eq!(read(c, "s", 0), b"first");
                assert!(too_large(c).is(&ERR_TOO_LARGE));
                let err = put(c, "s", 0, Fail(false)).unwrap_err();
                assert_eq!(err.to_string(), "connection reset");
            },
        );
    }
    struct Held {
        key: (usize, i64),
        size: i64,
        refs: usize,
    }
    /// The order as one list, newest first, searched from end to end.
    fn evict_model(model: &mut Vec<Held>, cap: i64) {
        while model.iter().map(|e| e.size).sum::<i64>() > cap {
            match model.iter().rposition(|e| e.refs == 0) {
                Some(at) => drop(model.remove(at)),
                None => return,
            }
        }
    }

    fn capture_logs() -> (Logger, Arc<Mutex<String>>) {
        let logs = Arc::new(Mutex::new(String::new()));
        let sink = logs.clone();
        let logger = Logger::new(Arc::new(move |_level: &str, message: &str| {
            let mut text = sink.lock().unwrap();
            text.push_str(message);
            text.push('\n');
        }));
        (logger, logs)
    }
}
