// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/vfs/src/reader.rs (PartsReader,
// CryptReader) at aef7af05. See LICENSES/infinidysk-MIT.txt.
//! A stored archive member read straight from its volumes' articles.

use std::io::{self, SeekFrom};
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

use super::crypt::{Cipher, Crypt, BLOCK};
use crate::layout::{self, Layout};
use crate::nntp::{Client, Received};
use crate::reader::{seek_target, Budget, Cache, Gaps, ReaderOpts, Report, SegmentReader};

/// Where a stored (uncompressed) member's bytes are: spans of its volumes, in order,
/// and the encryption when it has one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub parts: Vec<Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crypt: Option<Crypt>,
}

/// Bytes `data` of volume `volume`, as offsets in that volume's file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub volume: usize,
    pub data: Range<u64>,
}

impl Member {
    /// The parts of `range` in volumes of `volume_lens` bytes laid end to end, as a split
    /// 7z set (`.7z.001`, `.002`, ...) is.
    #[must_use]
    pub fn span(range: Range<u64>, volume_lens: &[u64]) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut base = 0_u64;
        for (volume, &len) in volume_lens.iter().enumerate() {
            let end = base.saturating_add(len);
            let (start, stop) = (range.start.max(base), range.end.min(end));
            if start < stop {
                parts.push(Part {
                    volume,
                    data: start - base..stop - base,
                });
            }
            base = end;
        }
        parts
    }

    /// Plaintext size: the encrypted size when encrypted, else the parts' total.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.crypt.as_ref().map_or_else(
            || {
                self.parts
                    .iter()
                    .map(|part| part.data.end - part.data.start)
                    .sum()
            },
            |crypt| crypt.size,
        )
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MemberError {
    #[error("member part names volume {0}, which is not in the set")]
    UnknownVolume(usize),
    #[error("member part {0:?} lies outside its volume")]
    OutsideVolume(Range<u64>),
    #[error("ciphertext is shorter than the member")]
    ShortCiphertext,
    #[error(transparent)]
    Layout(#[from] layout::Error),
}

/// [`AsyncRead`] + [`AsyncSeek`] over a [`Member`]'s plaintext. One [`SegmentReader`]
/// covers every volume the member is in, so read-ahead runs on across volume edges.
pub struct MemberReader(Inner);

enum Inner {
    Parts(Box<PartsReader>),
    Crypt(Box<CryptReader>),
}

impl MemberReader {
    /// A reader of `member`, whose parts index `volumes` (each volume's layout).
    pub fn new(
        client: Arc<Client>,
        volumes: &[Arc<Layout>],
        member: &Member,
        opts: ReaderOpts,
        budget: Budget,
    ) -> Result<Self, MemberError> {
        let mut order: Vec<usize> = Vec::new();
        let mut base = Vec::new();
        let mut at = 0_u64;
        let (mut starts, mut ats) = (Vec::new(), Vec::new());
        let mut len = 0_u64;
        for part in &member.parts {
            let volume = volumes
                .get(part.volume)
                .ok_or(MemberError::UnknownVolume(part.volume))?;
            if part.data.start > part.data.end || part.data.end > volume.len() {
                return Err(MemberError::OutsideVolume(part.data.clone()));
            }
            let volume_at = match order.iter().position(|&v| v == part.volume) {
                Some(i) => base[i],
                None => {
                    order.push(part.volume);
                    base.push(at);
                    at += volume.len();
                    at - volume.len()
                }
            };
            if part.data.is_empty() {
                continue;
            }
            starts.push(len);
            ats.push(volume_at + part.data.start);
            len += part.data.end - part.data.start;
        }
        let layout = Layout::concat(order.iter().map(|&v| volumes[v].as_ref()))?;
        let parts = PartsReader {
            inner: SegmentReader::new(client, Arc::new(layout), opts, budget),
            starts,
            ats,
            len,
            pos: 0,
            inner_pos: 0,
        };
        Ok(Self(match &member.crypt {
            None => Inner::Parts(Box::new(parts)),
            Some(crypt) => {
                if len < crypt.size.next_multiple_of(BLOCK as u64) {
                    return Err(MemberError::ShortCiphertext);
                }
                Inner::Crypt(Box::new(CryptReader {
                    inner: parts,
                    cipher: Cipher::new(&crypt.key),
                    first_iv: crypt.iv,
                    size: crypt.size,
                    pos: 0,
                    plain: Vec::new(),
                    plain_at: 0,
                    chain_at: None,
                    seed: false,
                    iv: crypt.iv,
                    pending: Vec::new(),
                }))
            }
        }))
    }

    /// Plaintext size.
    #[must_use]
    pub fn len(&self) -> u64 {
        match &self.0 {
            Inner::Parts(r) => r.len,
            Inner::Crypt(r) => r.size,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Segments the reader has moved onto to read them (see
    /// [`SegmentReader::segments_read`]).
    #[must_use]
    pub fn segments_read(&self) -> u64 {
        match &self.0 {
            Inner::Parts(r) => r.inner.segments_read(),
            Inner::Crypt(r) => r.inner.inner.segments_read(),
        }
    }

    /// Drops the fetches ahead of the read position (see [`SegmentReader::release_ahead`]).
    pub fn release_ahead(&mut self) {
        self.inner_reader_mut().release_ahead();
    }

    /// See [`SegmentReader::stop_ahead`].
    pub fn stop_ahead(&mut self) {
        self.inner_reader_mut().stop_ahead();
    }

    /// Serves and keeps volume segments through `cache`, shared with other readers.
    #[must_use]
    pub fn with_cache(mut self, cache: Arc<Cache>) -> Self {
        self.inner_reader_mut().set_cache(cache);
        self
    }

    /// Tells `report` about every segment filled, padded or cut for a fault.
    #[must_use]
    pub fn with_report(mut self, report: Report) -> Self {
        self.inner_reader_mut().set_report(report);
        self
    }

    /// Tells `received` the size of every article providers deliver for this reader.
    #[must_use]
    pub fn with_received(mut self, received: Received) -> Self {
        self.inner_reader_mut().set_received(received);
        self
    }

    /// Shares the volume segments' holes with other readers.
    #[must_use]
    pub fn with_gaps(mut self, gaps: Arc<Gaps>) -> Self {
        self.inner_reader_mut().set_gaps(gaps);
        self
    }

    fn inner_reader_mut(&mut self) -> &mut SegmentReader {
        match &mut self.0 {
            Inner::Parts(r) => &mut r.inner,
            Inner::Crypt(r) => &mut r.inner.inner,
        }
    }

    /// The caller reads no further than `end`, so read-ahead stops there.
    pub fn set_end(&mut self, end: u64) {
        match &mut self.0 {
            Inner::Parts(r) => r.set_end(end),
            Inner::Crypt(r) => r
                .inner
                .set_end(end.min(r.size).next_multiple_of(BLOCK as u64)),
        }
    }
}

impl AsyncRead for MemberReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Parts(r) => r.read_into(cx, buf),
            Inner::Crypt(r) => r.read_into(cx, buf),
        }
    }
}

impl AsyncSeek for MemberReader {
    fn start_seek(self: Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        let (pos, len) = match &mut self.get_mut().0 {
            Inner::Parts(r) => (&mut r.pos, r.len),
            Inner::Crypt(r) => (&mut r.pos, r.size),
        };
        *pos = seek_target(*pos, len, position)?;
        Ok(())
    }

    fn poll_complete(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        Poll::Ready(Ok(match &self.0 {
            Inner::Parts(r) => r.pos,
            Inner::Crypt(r) => r.pos,
        }))
    }
}

/// Byte ranges of one segment run read as a single file.
struct PartsReader {
    inner: SegmentReader,
    /// Member offset where each span starts.
    starts: Vec<u64>,
    /// Offset of each span in `inner`.
    ats: Vec<u64>,
    len: u64,
    pos: u64,
    inner_pos: u64,
}

impl PartsReader {
    fn set_end(&mut self, end: u64) {
        let end = end.min(self.len);
        let inner_end = match end.checked_sub(1) {
            Some(last) => {
                let span = self.starts.partition_point(|&s| s <= last) - 1;
                self.ats[span] + (last - self.starts[span]) + 1
            }
            None => 0,
        };
        self.inner.set_end(inner_end);
    }

    fn seek_inner(&mut self, cx: &mut Context<'_>, at: u64) -> Poll<io::Result<()>> {
        if self.inner_pos != at {
            Pin::new(&mut self.inner).start_seek(SeekFrom::Start(at))?;
            self.inner_pos = ready!(Pin::new(&mut self.inner).poll_complete(cx))?;
        }
        Poll::Ready(Ok(()))
    }

    fn read_into(&mut self, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.pos >= self.len || buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let span = self.starts.partition_point(|&s| s <= self.pos) - 1;
        let at = self.ats[span] + (self.pos - self.starts[span]);
        let end = self.starts.get(span + 1).copied().unwrap_or(self.len);
        ready!(self.seek_inner(cx, at))?;
        let remaining = buf.remaining();
        let want = usize::try_from(end - self.pos).map_or(remaining, |left| left.min(remaining));
        let mut part = ReadBuf::new(buf.initialize_unfilled_to(want));
        ready!(Pin::new(&mut self.inner).poll_read(cx, &mut part))?;
        let n = part.filled().len();
        if n == 0 {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "segments end before the part they hold",
            )));
        }
        buf.advance(n);
        self.pos += n as u64;
        self.inner_pos += n as u64;
        Poll::Ready(Ok(()))
    }
}

/// AES-CBC plaintext over a [`PartsReader`] of ciphertext. A seek costs one extra
/// block: the ciphertext block before the target is its IV.
struct CryptReader {
    inner: PartsReader,
    cipher: Cipher,
    first_iv: [u8; BLOCK],
    /// Plaintext length; the ciphertext pads it to whole blocks.
    size: u64,
    pos: u64,
    /// Decrypted bytes starting at member offset `plain_at`.
    plain: Vec<u8>,
    plain_at: u64,
    /// Ciphertext offset `pending` starts at. `None` until the first read positions it.
    chain_at: Option<u64>,
    /// `pending` starts with the block that seeds `iv`, not with data.
    seed: bool,
    /// The ciphertext block before the next one to decrypt.
    iv: [u8; BLOCK],
    /// Ciphertext read but not yet a whole block.
    pending: Vec<u8>,
}

impl CryptReader {
    /// Reads further than the caller asks so small reads still decrypt in batches.
    const MIN_READ: usize = 64 * 1024;

    fn read_into(&mut self, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        loop {
            if self.pos >= self.size || buf.remaining() == 0 {
                return Poll::Ready(Ok(()));
            }
            let within = self
                .pos
                .checked_sub(self.plain_at)
                .and_then(|within| usize::try_from(within).ok())
                .filter(|&within| within < self.plain.len());
            if let Some(within) = within {
                let left = usize::try_from(self.size - self.pos).unwrap_or(usize::MAX);
                let n = (self.plain.len() - within).min(buf.remaining()).min(left);
                buf.put_slice(&self.plain[within..within + n]);
                self.pos += n as u64;
                return Poll::Ready(Ok(()));
            }
            let block = self.pos - self.pos % BLOCK as u64;
            let next = self
                .chain_at
                .map(|at| at + if self.seed { BLOCK as u64 } else { 0 });
            if next != Some(block) {
                self.pending.clear();
                self.seed = block > 0;
                let from = block.saturating_sub(BLOCK as u64);
                if !self.seed {
                    self.iv = self.first_iv;
                }
                self.chain_at = Some(from);
                self.inner.pos = from;
            }
            let have = self.pending.len();
            let want = buf.remaining().max(Self::MIN_READ).next_multiple_of(BLOCK);
            self.pending.resize(have + want, 0);
            let mut read = ReadBuf::new(&mut self.pending[have..]);
            let polled = self.inner.read_into(cx, &mut read);
            let n = read.filled().len();
            self.pending.truncate(have + n);
            ready!(polled)?;
            if n == 0 {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "ciphertext ends before the member",
                )));
            }
            let mut at = self.chain_at.unwrap_or(0);
            if self.seed && self.pending.len() >= BLOCK {
                self.iv.copy_from_slice(&self.pending[..BLOCK]);
                self.pending.drain(..BLOCK);
                self.seed = false;
                at += BLOCK as u64;
            }
            let whole = if self.seed {
                0
            } else {
                self.pending.len() - self.pending.len() % BLOCK
            };
            if whole > 0 {
                self.plain.clear();
                self.plain.extend_from_slice(&self.pending[..whole]);
                self.pending.drain(..whole);
                self.cipher.decrypt(&mut self.iv, &mut self.plain);
                self.plain_at = at;
                at += whole as u64;
            }
            self.chain_at = Some(at);
        }
    }
}
