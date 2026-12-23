//! The files streamed from one downloader, for its page: which file, since
//! when, how much the accounts delivered for it, and how many readers it has open.
//!
//! A file being played has up to `POOL_STREAMS` readers (vod's pool, see
//! `moss_vodengine::storage::stream`); the page shows the file once. The pool
//! closes a reader [`IDLE_CLOSE`](moss_vodengine::storage::stream::IDLE_CLOSE)
//! after its last read, so a file nobody reads leaves the list, though vod
//! may keep the file open.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use moss_usenet::nntp::Received;
use moss_vodengine::storage::stream::Stream;

use super::observe::Seconds;

/// Seconds of reads a file's rate keeps: twice the window it is averaged over.
const RATE_SECONDS: usize = 10;

/// One file streamed from the downloader, as its page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSnapshot {
    /// The library file it plays.
    pub file_id: String,
    /// The file's name in its release.
    pub name: String,
    /// When its first reader opened (of those since it last had none).
    pub opened_at: SystemTime,
    /// Bytes the accounts delivered for its readers since then. What a reader gets from
    /// the article cache is not in it.
    pub bytes_read: u64,
    /// Bytes its readers read per second over the last 5 whole seconds.
    pub rate_bytes_per_second: u64,
    /// Its readers open now.
    pub readers: usize,
}

/// A file with at least one open reader.
struct File {
    /// Orders the list: files are listed in the order they were opened.
    seq: u64,
    name: String,
    opened_at: SystemTime,
    readers: usize,
    counts: Arc<Counts>,
}

/// What a file's readers were delivered and have read, shared by them.
struct Counts {
    bytes_read: AtomicU64,
    /// What they read, from the accounts or the cache: a file that plays has a rate also
    /// while nothing is fetched for it.
    rate: Seconds,
}

/// The files streamed from one downloader.
#[derive(Default)]
pub(super) struct OpenStreams {
    next: AtomicU64,
    files: Mutex<HashMap<String, File>>,
}

impl OpenStreams {
    /// Opens a reader of file `file_id` (named `name`) with `open`, which is given what
    /// counts the bytes delivered for it, and lists it in the file's entry while it is open.
    pub(super) fn track<E>(
        self: &Arc<Self>,
        file_id: &str,
        name: &str,
        open: impl FnOnce(Received) -> Result<Pin<Box<dyn Stream>>, E>,
    ) -> Result<Pin<Box<dyn Stream>>, E> {
        let listed = self.list(file_id, name);
        let counts = Arc::clone(&listed.counts);
        let inner = open(Received::new(move |bytes| {
            counts
                .bytes_read
                .fetch_add(u64::from(bytes), Ordering::Relaxed);
        }))?;
        Ok(Box::pin(Tracked { inner, listed }))
    }

    /// Adds a reader to the file's entry.
    fn list(self: &Arc<Self>, file_id: &str, name: &str) -> Listed {
        let mut files = self.files.lock().expect("open streams");
        let file = files.entry(file_id.to_string()).or_insert_with(|| File {
            seq: self.next.fetch_add(1, Ordering::Relaxed),
            name: name.to_string(),
            opened_at: SystemTime::now(),
            readers: 0,
            counts: Arc::new(Counts {
                bytes_read: AtomicU64::new(0),
                rate: Seconds::new(Instant::now(), RATE_SECONDS),
            }),
        });
        file.readers += 1;
        Listed {
            counts: Arc::clone(&file.counts),
            file_id: file_id.to_string(),
            streams: Arc::clone(self),
        }
    }

    /// The files with an open reader, in the order they were opened.
    pub(super) fn snapshot(&self) -> Vec<StreamSnapshot> {
        let now = Instant::now();
        let files = self.files.lock().expect("open streams");
        let mut listed: Vec<(u64, StreamSnapshot)> = files
            .iter()
            .map(|(file_id, f)| {
                (
                    f.seq,
                    StreamSnapshot {
                        file_id: file_id.clone(),
                        name: f.name.clone(),
                        opened_at: f.opened_at,
                        bytes_read: f.counts.bytes_read.load(Ordering::Relaxed),
                        rate_bytes_per_second: f.counts.rate.rate(now),
                        readers: f.readers,
                    },
                )
            })
            .collect();
        listed.sort_by_key(|(seq, _)| *seq);
        listed.into_iter().map(|(_, s)| s).collect()
    }
}

/// A reader's place in its file's entry, until it is dropped.
struct Listed {
    counts: Arc<Counts>,
    file_id: String,
    streams: Arc<OpenStreams>,
}

/// A playback reader listed in its file's entry.
struct Tracked {
    /// Dropped first: the entry goes after the reader closed.
    inner: Pin<Box<dyn Stream>>,
    listed: Listed,
}

impl Drop for Listed {
    fn drop(&mut self) {
        let mut files = self.streams.files.lock().expect("open streams");
        if let Some(file) = files.get_mut(&self.file_id) {
            file.readers -= 1;
            if file.readers == 0 {
                files.remove(&self.file_id);
            }
        }
    }
}

impl tokio::io::AsyncRead for Tracked {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = self.inner.as_mut().poll_read(cx, buf);
        let read = (buf.filled().len() - before) as u64;
        if read > 0 {
            self.listed.counts.rate.add(Instant::now(), read);
        }
        polled
    }
}

impl tokio::io::AsyncSeek for Tracked {
    fn start_seek(mut self: Pin<&mut Self>, position: std::io::SeekFrom) -> std::io::Result<()> {
        self.inner.as_mut().start_seek(position)
    }

    fn poll_complete(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        self.inner.as_mut().poll_complete(cx)
    }
}

impl Stream for Tracked {
    fn set_end(mut self: Pin<&mut Self>, end: u64) {
        self.inner.as_mut().set_end(end);
    }

    fn stop_ahead(mut self: Pin<&mut Self>) {
        self.inner.as_mut().stop_ahead();
    }
}
