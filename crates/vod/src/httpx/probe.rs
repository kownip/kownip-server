//! Probe: an uncached parse for the public MediaInfo DTO (stage 4).
//!
//! The serving load path (`load_entry`) does three things: open the Source,
//! parse the file, and publish a cache entry with a lease on the held File.
//! Probe needs the middle step only: it reuses the parse half on a File it
//! opens and then closes, and never touches the metadata cache - no insert, no
//! eviction, no lease, and no load counter. A library scan at ingest therefore
//! cannot evict a hot asset (docs/plans/test-plan.md #4).
use super::{not_found, source_failed, unavailable, Asset, Engine};
use crate::{
    context::{CancelFunc, Context},
    error::{Error, Result, EOF},
    source::{File, Id, ERR_CHANGED},
};
use std::sync::Mutex;

/// Probe does not retain the source file in the serving cache. Stop its
/// sequential reads when the caller cancels; a read already in the operating
/// system may still need to return first.
struct ProbeContextFile<'a> {
    file: &'a dyn File,
    ctx: Context,
}
impl File for ProbeContextFile<'_> {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if let Some(err) = self.ctx.err() {
            return (0, Some(err));
        }
        self.file.read_at(buf, off)
    }
    fn read_at_access(
        &self,
        buf: &mut [u8],
        off: i64,
        access: crate::source::Access,
    ) -> (usize, Option<Error>) {
        if let Some(err) = self.ctx.err() {
            return (0, Some(err));
        }
        self.file.read_at_access(buf, off, access)
    }
    fn close(&self) -> Result<()> {
        self.file.close()
    }
    fn size(&self) -> i64 {
        self.file.size()
    }
    fn mod_time(&self) -> crate::gotime::Time {
        self.file.mod_time()
    }
    fn version(&self) -> String {
        self.file.version()
    }
    fn on_demand(&self) -> bool {
        self.file.on_demand()
    }
}

/// maxCachedRead bounds the ranges Probe memoises: the 64 KiB identification
/// head and Matroska metadata sections (Info/Tracks/Cues). The frame window is
/// deliberately not cached - it is already a single large read.
const MAX_CACHED_READ: usize = 1 << 20;

/// Serves reads covered by memoised ranges from memory and the gaps from the
/// File, so a range read twice by the parse path (the head, then the frame
/// window that contains it) crosses the wire once.
struct HeadCachedFile<'a> {
    file: &'a dyn File,
    /// Sorted by offset, non-overlapping.
    ranges: Mutex<Vec<(i64, Vec<u8>)>>,
}
impl<'a> HeadCachedFile<'a> {
    fn new(file: &'a dyn File, head: &[u8]) -> Self {
        Self {
            file,
            ranges: Mutex::new(vec![(0, head.to_vec())]),
        }
    }
    /// The memoised range containing pos, if any. Caller holds the lock.
    fn range_at(ranges: &[(i64, Vec<u8>)], pos: i64) -> Option<&(i64, Vec<u8>)> {
        ranges
            .iter()
            .find(|(off, data)| *off <= pos && pos < *off + data.len() as i64)
    }
    /// addRange memoises data read at off when it is small enough and does not
    /// overlap an existing range (kept sorted).
    fn add_range(ranges: &mut Vec<(i64, Vec<u8>)>, off: i64, data: &[u8]) {
        if data.is_empty() || data.len() > MAX_CACHED_READ {
            return;
        }
        let end = off + data.len() as i64;
        if ranges
            .iter()
            .any(|(r_off, r_data)| off < *r_off + r_data.len() as i64 && *r_off < end)
        {
            return;
        }
        let idx = ranges.partition_point(|(r_off, _)| *r_off < off);
        ranges.insert(idx, (off, data.to_vec()));
    }
}
impl File for HeadCachedFile<'_> {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if buf.is_empty() {
            return (0, None);
        }
        let end = off + buf.len() as i64;
        {
            let ranges = self.ranges.lock().unwrap();
            // Fast path: one cached range covers the whole request.
            if let Some((r_off, data)) = Self::range_at(&ranges, off) {
                if end <= *r_off + data.len() as i64 {
                    let start = (off - *r_off) as usize;
                    let stop = (end - *r_off) as usize;
                    buf.copy_from_slice(&data[start..stop]);
                    return (buf.len(), None);
                }
            }
        }
        let mut pos = off;
        while pos < end {
            let cached = {
                let ranges = self.ranges.lock().unwrap();
                Self::range_at(&ranges, pos).map(|(r_off, data)| (*r_off, data.clone()))
            };
            if let Some((r_off, data)) = cached {
                let take = (r_off + data.len() as i64 - pos).min(end - pos);
                let src = (pos - r_off) as usize;
                buf[(pos - off) as usize..(pos - off + take) as usize]
                    .copy_from_slice(&data[src..src + take as usize]);
                pos += take;
                continue;
            }
            // Read the gap up to the next cached range (or the request end).
            let mut next = end;
            {
                let ranges = self.ranges.lock().unwrap();
                for (r_off, _) in ranges.iter() {
                    if *r_off > pos && *r_off < next {
                        next = *r_off;
                    }
                }
            }
            let (n, err) = self
                .file
                .read_at(&mut buf[(pos - off) as usize..(next - off) as usize], pos);
            if n > 0 {
                let mut ranges = self.ranges.lock().unwrap();
                let start = (pos - off) as usize;
                Self::add_range(&mut ranges, pos, &buf[start..start + n]);
            }
            pos += n as i64;
            if let Some(err) = err {
                return ((pos - off) as usize, Some(err));
            }
            if n == 0 {
                return ((pos - off) as usize, Some(EOF.clone()));
            }
        }
        (buf.len(), None)
    }
    fn close(&self) -> Result<()> {
        self.file.close()
    }
    fn size(&self) -> i64 {
        self.file.size()
    }
    fn mod_time(&self) -> crate::gotime::Time {
        self.file.mod_time()
    }
    fn version(&self) -> String {
        self.file.version()
    }
    fn on_demand(&self) -> bool {
        self.file.on_demand()
    }
}

/// Reads one attachment payload, which is never cached, and releases the File
/// on close.
pub struct AttachmentReader {
    file: std::sync::Arc<dyn File>,
    cancel: CancelFunc,
    offset: i64,
    size: i64,
    pos: i64,
}
impl AttachmentReader {
    pub fn size(&self) -> i64 {
        self.size
    }
    /// Read up to `dst.len()` bytes of the payload from the current position.
    pub fn read(&mut self, dst: &mut [u8]) -> Result<usize> {
        let remaining = self.size - self.pos;
        if remaining <= 0 {
            return Ok(0);
        }
        let want = (dst.len() as i64).min(remaining) as usize;
        let (n, error) = self.file.read_at(&mut dst[..want], self.offset + self.pos);
        if let Some(error) = error {
            if !error.same(&EOF) {
                return Err(error);
            }
            if n == 0 {
                return Err(not_found(format!(
                    "failed to read at offset {}: end of file",
                    self.offset + self.pos
                )));
            }
        }
        self.pos += n as i64;
        Ok(n)
    }
    pub fn read_to_end(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut buf = vec![0; 64 << 10];
        loop {
            let n = self.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        Ok(out)
    }
    pub fn close(&mut self) -> Result<()> {
        self.cancel.cancel();
        self.file.close()
    }
}
impl Drop for AttachmentReader {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Engine {
    /// ProbeAsset parses id without going through the serving cache. It opens
    /// the Source once, parses with the full-parse flags, fills any missing
    /// track bitrates, and closes the File before returning. The version is the
    /// held File's `version()`, i.e. the exact content the DTO describes.
    pub fn probe_asset(&self, ctx: &Context, id: impl AsRef<[u8]>) -> Result<(Asset, String)> {
        self.probe_asset_id(ctx, &Id::new(id.as_ref()))
    }

    /// Byte-exact variant of [`Engine::probe_asset`].
    pub fn probe_asset_id(&self, ctx: &Context, id: &Id) -> Result<(Asset, String)> {
        let (asset, version, _) = self.probe_asset_extra_id(ctx, id, false)?;
        Ok((asset, version))
    }

    /// ProbeAssetExtra is ProbeAsset plus the container extras (task B1), read
    /// from the same open File. They are always Some for a Matroska or WebM
    /// file, Some with the chapters for an MP4 file that has any, and None for
    /// everything else.
    pub fn probe_asset_extra(
        &self,
        ctx: &Context,
        id: impl AsRef<[u8]>,
        with_extra: bool,
    ) -> Result<(Asset, String, Option<crate::mkv::Extra>)> {
        self.probe_asset_extra_id(ctx, &Id::new(id.as_ref()), with_extra)
    }

    /// Byte-exact variant of [`Engine::probe_asset_extra`].
    pub fn probe_asset_extra_id(
        &self,
        ctx: &Context,
        id: &Id,
        with_extra: bool,
    ) -> Result<(Asset, String, Option<crate::mkv::Extra>)> {
        let (file, cancel) = self.open_source(ctx, id)?;
        let result = crate::source::with_read_context(ctx, || {
            self.probe_open_file(ctx, file.as_ref(), id, with_extra)
        });
        cancel.cancel();
        let _ = file.close();
        let (asset, version, extra) = result?;
        Ok((asset, version, extra))
    }

    fn probe_open_file(
        &self,
        ctx: &Context,
        file: &dyn File,
        id: &Id,
        with_extra: bool,
    ) -> Result<(Asset, String, Option<crate::mkv::Extra>)> {
        let version = file.version();
        // parseFile reads a 64 KiB identification head and then re-reads ranges
        // that overlap it (the MKV frame window starts inside the head) plus the
        // metadata sections (the Cues index often sits inside the window). The
        // memoising File keeps Probe's total read at or below the file size
        // (test-plan #11) without changing the streaming parse path.
        let head_len = file.size().clamp(0, 64 << 10);
        let mut head = vec![0; head_len as usize];
        let context_file = ProbeContextFile {
            file,
            ctx: ctx.clone(),
        };
        if head_len > 0 {
            let (n, rerr) = context_file.read_at(&mut head, 0);
            if n == 0 {
                if let Some(err) = rerr {
                    if let Some(ctx_err) = ctx.err() {
                        return Err(ctx_err);
                    }
                    if err.is(&ERR_CHANGED) {
                        return Err(unavailable(format!(
                            "source changed while reading {:?}",
                            id
                        )));
                    }
                    return Err(source_failed(
                        format!("failed to open {:?}", id),
                        Some(&err),
                    ));
                }
            }
            head.truncate(n);
        }
        let cached = HeadCachedFile::new(&context_file, &head);
        let (mut asset, outcome) = self.load_indexed(ctx, &cached, id, &version)?;
        if let Some(job) = outcome.save {
            self.index_writer.submit(job);
        }
        if let Some(ctx_err) = ctx.err() {
            return Err(ctx_err);
        }
        // A Cues load has no frames: the end of the file says where each
        // track's last frame is, which the stored probe carries to a later
        // load (`Engine::set_stored_probe`).
        if let Some(lazy) = asset.mkv_lazy.clone() {
            let measured = lazy.measure_last_frames(&self.counters, &cached, &mut asset.tracks);
            if let Some(ctx_err) = ctx.err() {
                return Err(ctx_err);
            }
            measured?;
        }
        let mut read_at = |offset: i64, buf: &mut [u8]| cached.read_at(buf, offset).0 == buf.len();
        // Neither reader fails: a corrupt section just contributes nothing.
        let extra = match asset.format {
            _ if !with_extra => None,
            crate::media::FormatId::MKV => Some(crate::mkv::read_extra(file.size(), &mut read_at)),
            crate::media::FormatId::MP4 => {
                let chapters = crate::mp4::read_chapters(file.size(), &mut read_at);
                (!chapters.is_empty()).then(|| crate::mkv::Extra {
                    chapters,
                    ..Default::default()
                })
            }
            _ => None,
        };
        if let Some(ctx_err) = ctx.err() {
            return Err(ctx_err);
        }
        Ok((asset, version, extra))
    }

    /// ReadAttachment opens the payload of attachment `index` of id, the
    /// position in Probe's `Extra.attachments`, and reads it straight from the
    /// source File. The payload is never cached. An unknown id or an index out
    /// of range is NotFound.
    pub fn read_attachment(
        &self,
        ctx: &Context,
        id: impl AsRef<[u8]>,
        index: i64,
    ) -> Result<AttachmentReader> {
        self.read_attachment_id(ctx, &Id::new(id.as_ref()), index)
    }

    /// Byte-exact variant of [`Engine::read_attachment`].
    pub fn read_attachment_id(
        &self,
        ctx: &Context,
        id: &Id,
        index: i64,
    ) -> Result<AttachmentReader> {
        let (file, cancel) = self.open_source(ctx, id)?;
        let extra = crate::mkv::read_extra(file.size(), |offset, buf| {
            file.read_at(buf, offset).0 == buf.len()
        });
        let Some(attachment) = usize::try_from(index)
            .ok()
            .and_then(|index| extra.attachments.get(index))
        else {
            cancel.cancel();
            let _ = file.close();
            return Err(not_found(format!("attachment {index} of {:?}", id)));
        };
        Ok(AttachmentReader {
            file,
            cancel,
            offset: attachment.offset,
            size: attachment.size_bytes,
            pos: 0,
        })
    }
}
