//! Package source defines how vod reads media: a Source opens an item by ID
//! and returns a File. The engine never touches the filesystem directly.
//!
//! The types here are re-exported by the root crate, so a media server
//! implements `vod::Source` and `vod::File` without reaching into internals.
//! See docs/api.md §1.

use std::borrow::Borrow;
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::RwLock;

use crate::context::Context;
use crate::error::{Error, Result, EOF, ERR_CLOSED};
use crate::gotime::Time;

#[cfg(any(test, feature = "test-support"))]
pub mod sourcetest;

thread_local! {
    /// The context of the work the reads on this thread serve, if any.
    static READ_CONTEXT: std::cell::RefCell<Option<Context>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` with `ctx` as this thread's read context: the context whose work
/// every [`File`] read made inside `f`, on this thread, serves. vod opens files
/// detached from the request (one open file serves many requests), so a
/// `File` cannot see a request's cancellation through `Source::open`; a `File`
/// whose reads can block (an on-demand download) asks [`read_context`] instead
/// and stops a read when that context is done.
///
/// The engine sets it around each request and probe. A load shared by
/// concurrent requests runs under a context of its own, which ends only when
/// no request waits for the load any more. The previous read context is put
/// back when `f` returns or unwinds.
pub fn with_read_context<R>(ctx: &Context, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Context>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            READ_CONTEXT.with(|slot| *slot.borrow_mut() = previous);
        }
    }
    let previous = READ_CONTEXT.with(|slot| slot.borrow_mut().replace(ctx.clone()));
    let _restore = Restore(previous);
    f()
}

/// This thread's read context (see [`with_read_context`]). `None` outside the
/// engine's request and probe paths, for example on a background build.
pub fn read_context() -> Option<Context> {
    READ_CONTEXT.with(|slot| slot.borrow().clone())
}

/// An opaque media item ID: the exact bytes the request path carried. A Unix
/// file name can be non-UTF-8, so it is not a `String`.
///
/// vod never interprets it, and a `Source` decides what it means. [`DirSource`]
/// treats it as one Unix file name.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(Box<[u8]>);

impl Id {
    /// The ID's bytes, unchanged. Accepts `&str`, `&[u8]`, `Vec<u8>`, `Id`,
    /// ... so a UTF-8 caller needs no explicit conversion.
    pub fn new(bytes: impl AsRef<[u8]>) -> Id {
        Id(bytes.as_ref().into())
    }

    /// The raw ID bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The ID as UTF-8, or None when it is not valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Borrow<[u8]> for Id {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for Id {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl From<&str> for Id {
    fn from(id: &str) -> Id {
        Id(id.as_bytes().into())
    }
}

impl From<String> for Id {
    fn from(id: String) -> Id {
        Id(id.into_bytes().into_boxed_slice())
    }
}

impl From<&[u8]> for Id {
    fn from(id: &[u8]) -> Id {
        Id(id.into())
    }
}

impl From<Vec<u8>> for Id {
    fn from(id: Vec<u8>) -> Id {
        Id(id.into_boxed_slice())
    }
}

impl From<Box<[u8]>> for Id {
    fn from(id: Box<[u8]>) -> Id {
        Id(id)
    }
}

impl From<Id> for Vec<u8> {
    fn from(id: Id) -> Vec<u8> {
        id.0.into_vec()
    }
}

impl PartialEq<str> for Id {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for Id {
    fn eq(&self, other: &&str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<String> for Id {
    fn eq(&self, other: &String) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<[u8]> for Id {
    fn eq(&self, other: &[u8]) -> bool {
        self.as_bytes() == other
    }
}

impl PartialEq<Vec<u8>> for Id {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_bytes() == other.as_slice()
    }
}

/// For messages and logs: control characters are escaped, and bytes that are
/// not UTF-8 are written as `\xNN`. Different IDs have different texts.
impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(OsStr::from_bytes(&self.0), f)
    }
}

/// The ID as text, with invalid UTF-8 replaced and nothing escaped. Messages
/// and logs use `{:?}`.
impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// A JSON string. Invalid UTF-8 is replaced, as in [`fmt::Display`].
impl serde::Serialize for Id {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&String::from_utf8_lossy(&self.0))
    }
}

impl<'de> serde::Deserialize<'de> for Id {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Id, D::Error> {
        let s = <String as serde::Deserialize>::deserialize(deserializer)?;
        Ok(Id::from(s))
    }
}

sentinel!(
    /// ErrNotFound is returned (wrapped is fine; callers use `is`) by
    /// `Source::open` for an unknown or unreadable ID.
    pub ERR_NOT_FOUND, "video: not found"
);

sentinel!(
    /// ErrChanged is returned (wrapped is fine; callers use `is`) when a File
    /// detects that the object changed while it was being read: a remote ETag no
    /// longer matches, or the size moved. The engine drops that ID from its cache
    /// and answers 503, never a truncated or mixed body; the next request reparses.
    pub ERR_CHANGED, "video: source changed while reading"
);

/// Source opens media items by ID. The ID is opaque to vod.
pub trait Source: Send + Sync {
    /// Returns ERR_NOT_FOUND (`is`) for an unknown ID. `id` carries the exact
    /// request bytes, including non-UTF-8 names on Unix.
    fn open(&self, ctx: &Context, id: &Id) -> Result<Box<dyn File>>;
}

/// How a read relates to the reads around it, for a source that reads ahead
/// (a download fetches the bytes after a read before they are asked for).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// The next reads continue near this one (a segment's media, a frame
    /// window): reading ahead pays off.
    Sequential,
    /// A small read on its own (a subtitle block, a cluster head): the bytes
    /// after it are not wanted, so reading ahead only costs.
    Small,
}

/// File is one opened media item. Implementations must be safe for concurrent
/// `read_at`, and `read_at` must return an error on a short read (n < buf.len()
/// implies an error; EOF at end of file is the expected form). vod never serves
/// a truncated segment.
///
/// `read_at` can deliver bytes together with an error (`n == buf.len()` with
/// EOF at the end of the file, or a short read).
pub trait File: Send + Sync {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>);
    /// `read_at` with what the read is for. A source that reads ahead reads
    /// only these bytes for [`Access::Small`]; the default ignores the hint.
    /// Wrappers forward it.
    fn read_at_access(&self, buf: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
        let _ = access;
        self.read_at(buf, off)
    }
    fn close(&self) -> Result<()>;
    fn size(&self) -> i64;
    fn mod_time(&self) -> Time;
    /// Version identifies this exact content (ETag, or size+mtime+inode).
    /// Equal Version => identical bytes. It keys the metadata cache.
    fn version(&self) -> String;
    /// The bytes are downloaded as they are read (an on-demand file): work
    /// that reads before a client asks for it (a transcode run ahead of the
    /// player) costs a download, not a disk read. The default is false.
    /// Wrappers forward it.
    fn on_demand(&self) -> bool {
        false
    }
}

/// `f.ReadAt` for callers that need all of `buf` or an error (`io.ReadFull`
/// over a ReaderAt, as the parsers do): a short read is an error even when the
/// implementation returned none.
pub fn read_full_at(f: &dyn File, buf: &mut [u8], off: i64) -> Result<()> {
    let (n, err) = f.read_at(buf, off);
    if n == buf.len() {
        return Ok(());
    }
    Err(err.unwrap_or_else(|| crate::error::ERR_UNEXPECTED_EOF.clone()))
}

/// DirSource serves files directly under Root. The ID is a plain file name:
/// empty, ".", "..", path separators, NUL and anything that escapes Root are
/// rejected. Only regular files are served.
#[derive(Clone, Debug, Default)]
pub struct DirSource {
    pub root: String,
}

impl DirSource {
    pub fn new(root: impl Into<String>) -> DirSource {
        DirSource { root: root.into() }
    }
}

impl Source for DirSource {
    /// Every failure to produce an open regular file is reported as
    /// ERR_NOT_FOUND, so callers never see filesystem error details.
    fn open(&self, _ctx: &Context, id: &Id) -> Result<Box<dyn File>> {
        let not_found =
            |detail: String| Error::wrap(format!("{}: {}", *ERR_NOT_FOUND, detail), &ERR_NOT_FOUND);
        if !valid_id(id.as_bytes()) {
            return Err(not_found(format!("bad id {id:?}")));
        }
        // valid_id leaves a single clean path element, so the joined path is
        // always directly under Root.
        let path = self.path_for(id);
        let f = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(_) => return Err(not_found(format!("{id:?}"))),
        };
        let fi = match f.metadata() {
            Ok(fi) => fi,
            Err(_) => return Err(not_found(format!("{id:?}"))),
        };
        if !fi.file_type().is_file() {
            return Err(not_found(format!("{id:?}")));
        }
        let mod_time = Time::from(fi.modified().map_err(|_| not_found(format!("{id:?}")))?);
        Ok(Box::new(DirFile {
            path,
            file: RwLock::new(Some(f)),
            size: fi.len() as i64,
            mod_time,
            version: file_version(&fi),
        }))
    }
}

impl DirSource {
    /// Join Root with the raw ID bytes. Unix filesystems allow names that are
    /// not UTF-8.
    fn path_for(&self, id: &Id) -> PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(&self.root).join(std::ffi::OsStr::from_bytes(id.as_bytes()))
        }
        #[cfg(not(unix))]
        {
            PathBuf::from(&self.root).join(String::from_utf8_lossy(id.as_bytes()).as_ref())
        }
    }
}

/// valid_id keeps an ID to one file name on every platform. Backslashes are
/// rejected even on unix so a Windows deployment cannot turn an ID into a path.
fn valid_id(id: &[u8]) -> bool {
    if id.is_empty() || id == b"." || id == b".." {
        return false;
    }
    if id.contains(&0) {
        return false;
    }
    if id.contains(&b'/') || id.contains(&b'\\') {
        return false;
    }
    // A drive prefix counts even without a separator.
    #[cfg(windows)]
    if id.len() >= 2 && id[1] == b':' && id[0].is_ascii_alphabetic() {
        return false;
    }
    // filepath.IsAbs, VolumeName and Clean(id) == id: with no separator left
    // in id, none of them can reject what the checks above let through.
    true
}

/// DirFile is an open file plus the metadata captured at open time. Size and
/// ModTime stay those of the opened file even if the path is later replaced.
struct DirFile {
    path: PathBuf,
    file: RwLock<Option<std::fs::File>>,
    size: i64,
    mod_time: Time,
    version: String,
}

impl File for DirFile {
    /// `(*os.File).ReadAt`: loops until `buf` is full; EOF when the file ends
    /// first.
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        let guard = self.file.read().unwrap();
        let Some(f) = guard.as_ref() else {
            return (0, Some(self.closed_err("read")));
        };
        if off < 0 {
            return (0, Some(errorf!("read {:?}: negative offset", self.path)));
        }
        let mut n = 0usize;
        let mut off = off as u64;
        while n < buf.len() {
            match read_at_raw(f, &mut buf[n..], off) {
                Ok(0) => return (n, Some(EOF.clone())),
                Ok(m) => {
                    n += m;
                    off += m as u64;
                }
                Err(e) => {
                    let msg = format!("read {:?}: {e}", self.path);
                    return (n, Some(Error::wrap(msg, &Error::from_io(&e))));
                }
            }
        }
        (n, None)
    }

    fn close(&self) -> Result<()> {
        match self.file.write().unwrap().take() {
            Some(_) => Ok(()),
            None => Err(self.closed_err("close")),
        }
    }

    fn size(&self) -> i64 {
        self.size
    }

    fn mod_time(&self) -> Time {
        self.mod_time
    }

    fn version(&self) -> String {
        self.version.clone()
    }
}

impl DirFile {
    fn closed_err(&self, op: &str) -> Error {
        Error::wrap(
            format!("{op} {:?}: file already closed", self.path),
            &ERR_CLOSED,
        )
    }
}

#[cfg(unix)]
fn read_at_raw(f: &std::fs::File, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    loop {
        match f.read_at(buf, off) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            r => return r,
        }
    }
}

#[cfg(not(unix))]
fn read_at_raw(f: &std::fs::File, buf: &mut [u8], off: u64) -> std::io::Result<usize> {
    use std::os::windows::fs::FileExt;
    f.seek_read(buf, off)
}

/// fileVersion identifies content by size, modification time and inode. The
/// inode catches a replaced file whose size and mtime happen to match.
#[cfg(unix)]
fn file_version(fi: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    let nanos = fi
        .mtime()
        .wrapping_mul(1_000_000_000)
        .wrapping_add(fi.mtime_nsec());
    format!("{}-{}-{}", fi.len() as i64, nanos, fi.ino())
}

/// fileVersion identifies content by size and modification time; this platform
/// exposes no portable inode number.
#[cfg(not(unix))]
fn file_version(fi: &std::fs::Metadata) -> String {
    let t = Time::from(fi.modified().unwrap());
    format!("{}-{}", fi.len() as i64, t.unix_nano())
}

#[cfg(test)]
mod dirsource_tests;
#[cfg(test)]
mod sourcetest_tests;
