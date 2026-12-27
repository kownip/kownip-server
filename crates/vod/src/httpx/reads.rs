use super::{not_found, source_failed};
use crate::{
    error::{Error, Result, EOF},
    media::READ_FLAG_ALLOW_EMPTY_READ,
    source::{Access, File, ERR_CHANGED},
};
use std::sync::atomic::{AtomicU64, Ordering};

/// Counts bytes read for metadata and media samples independently.
#[derive(Default)]
pub struct ReadCounters {
    metadata: AtomicU64,
    sample: AtomicU64,
}
impl ReadCounters {
    pub fn read_at(
        &self,
        file: &dyn File,
        offset: u64,
        size: u64,
        sample: bool,
        flags: u32,
    ) -> Result<Vec<u8>> {
        let allow_empty = flags & READ_FLAG_ALLOW_EMPTY_READ != 0;
        if size == 0 {
            return if allow_empty {
                Ok(Vec::new())
            } else {
                Err(not_found(format!("empty read at offset {offset}")))
            };
        }
        // `size` can come from the file: no more than what is there, and one
        // byte past the end, for the file to answer.
        let left = (file.size().max(0) as u64).saturating_sub(offset);
        let mut buf = vec![0; size.min(left.max(1)) as usize];
        // No file reaches an offset over `i64::MAX`.
        let (n, error) = match i64::try_from(offset) {
            Ok(offset) => file.read_at(&mut buf, offset),
            Err(_) => (0, Some(EOF.clone())),
        };
        if let Some(error) = error.as_ref() {
            if !error.same(&EOF) {
                if error.is(&ERR_CHANGED) {
                    return Err(error.clone());
                }
                return Err(source_failed(
                    format!("failed to read at offset {offset}: {error}"),
                    Some(error),
                ));
            }
            if n == 0 && !allow_empty {
                return Err(not_found(format!(
                    "failed to read at offset {offset}: end of file"
                )));
            }
        }
        buf.truncate(n);
        if sample {
            self.sample.fetch_add(n as u64, Ordering::Relaxed);
        } else {
            self.metadata.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(buf)
    }
    pub fn read_head(&self, file: &dyn File, id: &crate::source::Id) -> Result<Vec<u8>> {
        let mut head = vec![0; file.size().min(64 << 10) as usize];
        if !head.is_empty() {
            let (n, error) = file.read_at(&mut head, 0);
            if n == 0 {
                if let Some(error) = error {
                    if error.is(&ERR_CHANGED) {
                        return Err(error);
                    }
                    return Err(source_failed(
                        format!("failed to open {:?}", id),
                        Some(&error),
                    ));
                }
            }
            head.truncate(n);
        }
        self.metadata
            .fetch_add(head.len() as u64, Ordering::Relaxed);
        Ok(head)
    }
    #[cfg(test)]
    pub fn read_bytes(&self) -> (u64, u64) {
        (
            self.metadata.load(Ordering::Relaxed),
            self.sample.load(Ordering::Relaxed),
        )
    }
    #[cfg(test)]
    pub fn reset(&self) {
        self.metadata.store(0, Ordering::Relaxed);
        self.sample.store(0, Ordering::Relaxed);
    }
}

/// The file bytes one Cues window read (`MkvLazy::window`): disjoint spans by
/// offset. The segment's frames and the end-key peek are served from them, so
/// a streamed source (FUSE, Usenet) downloads the window once, not once for
/// the parse and again for the frames.
#[derive(Debug, Default)]
pub struct WindowBytes {
    /// Sorted, disjoint and not touching.
    pub(super) spans: Vec<(u64, Vec<u8>)>,
    len: usize,
    limit: usize,
    /// The read went past `limit`: nothing is kept.
    over: bool,
}
impl WindowBytes {
    /// Keeps at most `limit` bytes; a read past it drops them all and keeps
    /// nothing more.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// The bytes `[lo, hi)` when they are kept.
    pub fn get(&self, lo: u64, hi: u64) -> Option<&[u8]> {
        let rest = self.from(lo)?;
        let n = usize::try_from(hi.checked_sub(lo)?).ok()?;
        rest.get(..n)
    }
    /// The kept bytes from `off` to the end of their span.
    pub(super) fn from(&self, off: u64) -> Option<&[u8]> {
        let i = self
            .spans
            .partition_point(|(at, _)| *at <= off)
            .checked_sub(1)?;
        let (at, data) = &self.spans[i];
        let rel = (off - at) as usize;
        (rel < data.len()).then(|| &data[rel..])
    }
    /// The start of the first span after `off`.
    pub(super) fn next_start(&self, off: u64) -> Option<u64> {
        let i = self.spans.partition_point(|(at, _)| *at <= off);
        self.spans.get(i).map(|(at, _)| *at)
    }
    /// Keep `data`, read at `off`, where no span holds a byte of it.
    pub(super) fn add(&mut self, off: u64, data: &[u8]) {
        if self.over || data.is_empty() {
            return;
        }
        if self.len + data.len() > self.limit {
            self.over = true;
            self.spans = Vec::new();
            self.len = 0;
            return;
        }
        self.len += data.len();
        let end = off + data.len() as u64;
        let i = self.spans.partition_point(|(at, _)| *at < off);
        let joins_before = i > 0 && {
            let (at, prev) = &self.spans[i - 1];
            at + prev.len() as u64 == off
        };
        let joins_after = self.spans.get(i).is_some_and(|(at, _)| *at == end);
        match (joins_before, joins_after) {
            (true, true) => {
                let (_, next) = self.spans.remove(i);
                let prev = &mut self.spans[i - 1].1;
                prev.extend_from_slice(data);
                prev.extend_from_slice(&next);
            }
            (true, false) => self.spans[i - 1].1.extend_from_slice(data),
            (false, true) => {
                let next = &mut self.spans[i];
                let mut joined = Vec::with_capacity(data.len() + next.1.len());
                joined.extend_from_slice(data);
                joined.extend_from_slice(&next.1);
                *next = (off, joined);
            }
            (false, false) => self.spans.insert(i, (off, data.to_vec())),
        }
    }
}

/// Supplies an MKV frame window while reusing bytes from the identification head.
pub struct FrameWindowReader<'a> {
    pub counters: &'a ReadCounters,
    pub file: &'a dyn File,
    pub offset: u64,
    pub size: u64,
    pub head: &'a [u8],
    /// Serves what it holds and keeps what is read from the file.
    pub kept: Option<WindowBytes>,
}
impl FrameWindowReader<'_> {
    fn read(&mut self, dst: &mut [u8], offset: u64, access: Access) -> Result<usize> {
        let end = self.offset + self.size;
        if offset < self.offset || offset > end {
            return Err(not_found(format!(
                "frame window read at {offset} outside [{},+{})",
                self.offset, self.size
            )));
        }
        let size = (dst.len() as u64).min(end - offset) as usize;
        if size == 0 {
            return Ok(0);
        }
        let from_head = if offset < self.head.len() as u64 {
            size.min(self.head.len() - offset as usize)
        } else {
            0
        };
        if from_head > 0 {
            dst[..from_head]
                .copy_from_slice(&self.head[offset as usize..offset as usize + from_head]);
        }
        let mut done = from_head;
        while done < size {
            let at = offset + done as u64;
            if let Some(held) = self.kept.as_ref().and_then(|k| k.from(at)) {
                let n = held.len().min(size - done);
                dst[done..done + n].copy_from_slice(&held[..n]);
                done += n;
                continue;
            }
            // Up to the next kept span: that part is served from it.
            let stop = self
                .kept
                .as_ref()
                .and_then(|k| k.next_start(at))
                .map_or(size, |next| size.min((next - offset) as usize));
            let n = self.read_file(&mut dst[done..stop], at, access, done > from_head)?;
            if let Some(kept) = self.kept.as_mut() {
                kept.add(at, &dst[done..done + n]);
            }
            done += n;
            if done < stop {
                break;
            }
        }
        Ok(done)
    }
    /// One source read. The end of the file is an error when nothing was
    /// read, unless `have`: the kept bytes already filled the start of the
    /// caller's buffer, which one file read would have returned short.
    fn read_file(&mut self, dst: &mut [u8], at: u64, access: Access, have: bool) -> Result<usize> {
        let (n, error) = self.file.read_at_access(dst, at as i64, access);
        self.counters
            .metadata
            .fetch_add(n as u64, Ordering::Relaxed);
        if let Some(error) = error {
            if !error.same(&EOF) {
                if error.is(&ERR_CHANGED) {
                    return Err(error);
                }
                return Err(source_failed(
                    format!("failed to read at offset {at}: {error}"),
                    Some(&error),
                ));
            }
            if n == 0 && !have {
                return Err(not_found(format!(
                    "failed to read at offset {at}: end of file"
                )));
            }
        }
        Ok(n)
    }
}
impl crate::mkv::WindowReader for FrameWindowReader<'_> {
    fn read_window(&mut self, dst: &mut [u8], offset: u64) -> Result<usize> {
        self.read(dst, offset, Access::Sequential)
    }
    fn read_small(&mut self, dst: &mut [u8], offset: u64) -> Result<usize> {
        self.read(dst, offset, Access::Small)
    }
}

pub fn map_demuxer_error(error: Error) -> Error {
    if error.direct_value::<super::StatusError>().is_some() {
        error
    } else if error.is(&crate::mkv::ERR_BAD_REQUEST) || error.is(&crate::mp4::ERR_BAD_REQUEST) {
        super::bad_request(error.to_string())
    } else if error.is(&crate::mp4::ERR_FRAGMENTED)
        || error.is(&crate::media::ERR_PROTECTED)
        || error.is(&crate::media::ERR_UNSUPPORTED_COMPRESSION)
        || error.is(&crate::tsdemux::ERR_NO_STREAMS)
        || error.is(&crate::tsdemux::ERR_ON_DEMAND)
    {
        super::unsupported_format(error.to_string())
    } else {
        super::not_found(error.to_string())
    }
}

/// Identify MP4 first and then MKV, leaving unknown input to the subtitle path.
/// `max_metadata_size` is for MKV. An MP4 has its frame tables in its metadata
/// (`mp4::MAX_MOOV_SIZE_DEFAULT`).
pub fn identify_container(
    head: &[u8],
    max_metadata_size: u64,
) -> Result<
    Option<(
        crate::media::FormatId,
        Box<dyn crate::media::MetadataReader>,
    )>,
> {
    use crate::media::Demuxer;
    let demuxers: [(&dyn Demuxer, u64); 2] = [
        (&crate::mp4::Demuxer, crate::mp4::MAX_MOOV_SIZE_DEFAULT),
        (&crate::mkv::Demuxer, max_metadata_size),
    ];
    for (demuxer, limit) in demuxers {
        match demuxer.init_metadata_reader(head, limit) {
            Ok(reader) => return Ok(Some((demuxer.id(), reader))),
            Err(error) if error.same(&crate::media::ERR_NOT_THIS_FORMAT) => {}
            Err(error) => return Err(map_demuxer_error(error)),
        }
    }
    Ok(None)
}

/// Drives a container metadata reader through its requested file windows.
pub fn read_container_metadata(
    counters: &ReadCounters,
    file: &dyn File,
    reader: &mut dyn crate::media::MetadataReader,
    head: &[u8],
    is_mkv: bool,
) -> Result<Vec<Vec<u8>>> {
    if is_mkv {
        if let Some(reader) = reader
            .as_any_mut()
            .downcast_mut::<crate::mkv::MetadataReader>()
        {
            reader.set_file_size(file.size());
        }
    }
    let mut offset = 0;
    let mut buf = head.to_vec();
    let mut previous_offset = 0;
    let mut previous_size: u64 = 0;
    let metadata_limit = if is_mkv {
        reader
            .as_any_mut()
            .downcast_mut::<crate::mkv::MetadataReader>()
            .map(|reader| reader.metadata_limit())
            .unwrap_or(file.size().max(0) as u64)
    } else {
        0
    };
    let max_rounds = if is_mkv {
        // Each of the three sections can require at most a geometric series
        // of windows up to the metadata budget, plus the initial layout read.
        4 + 3 * (64 - metadata_limit.max(1).leading_zeros() as usize)
    } else {
        8
    };
    let mut last_parts = Vec::new();
    for i in 0..max_rounds {
        let (parts, request, status) = reader.read_metadata(offset, &buf);
        let error = match status {
            Ok(()) => return Ok(parts),
            Err(error) => error,
        };
        last_parts = parts;
        if !error.same(&crate::media::ERR_AGAIN) {
            return Err(map_demuxer_error(error));
        }
        offset = request.offset;
        let mut size = if request.size == 0 {
            64 << 10
        } else {
            request.size
        };
        if is_mkv && offset == previous_offset && i > 0 {
            size = previous_size.saturating_mul(2).min(metadata_limit);
        }
        if offset >= file.size() as u64 {
            return Err(super::unsupported_format(if is_mkv {
                "MKV metadata read requested an offset beyond the file"
            } else {
                "failed to identify the file format"
            }));
        }
        if is_mkv {
            size = size.min(metadata_limit);
        }
        size = size.min(file.size() as u64 - offset);
        if is_mkv && i > 0 && offset == previous_offset && size <= previous_size {
            return Err(super::unsupported_format(format!(
                "MKV metadata read made no progress at offset {offset} ({size} bytes)"
            )));
        }
        previous_offset = offset;
        previous_size = size;
        buf = counters.read_at(file, offset, size, false, request.flags)?;
    }
    if !is_mkv {
        return Ok(last_parts);
    }
    Err(super::unsupported_format(format!(
        "MKV metadata exceeded the bounded read limit ({max_rounds} rounds)"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{error::EOF, gotime::Time};
    struct MemoryFile(Vec<u8>);
    impl File for MemoryFile {
        fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
            let off = off as usize;
            let n = self.0.len().saturating_sub(off).min(buf.len());
            if n > 0 {
                buf[..n].copy_from_slice(&self.0[off..off + n]);
            }
            (
                n,
                if n < buf.len() {
                    Some(EOF.clone())
                } else {
                    None
                },
            )
        }
        fn close(&self) -> Result<()> {
            Ok(())
        }
        fn size(&self) -> i64 {
            self.0.len() as i64
        }
        fn mod_time(&self) -> Time {
            Time::default()
        }
        fn version(&self) -> String {
            String::new()
        }
    }
    struct ScriptedReader {
        requests: Vec<crate::media::ReadRequest>,
        calls: Vec<(u64, usize)>,
    }
    impl crate::media::MetadataReader for ScriptedReader {
        fn read_metadata(
            &mut self,
            offset: u64,
            buf: &[u8],
        ) -> (Vec<Vec<u8>>, crate::media::ReadRequest, Result<()>) {
            self.calls.push((offset, buf.len()));
            if self.calls.len() <= self.requests.len() {
                (
                    vec![],
                    self.requests[self.calls.len() - 1],
                    Err(crate::media::ERR_AGAIN.clone()),
                )
            } else {
                (vec![buf.to_vec()], Default::default(), Ok(()))
            }
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    #[test]
    fn exhausted_metadata_rounds_return_error() {
        let file = MemoryFile(vec![7; 200_000]);
        let counters = ReadCounters::default();
        let request = crate::media::ReadRequest {
            offset: 100,
            size: 10,
            flags: 0,
        };
        for is_mkv in [false, true] {
            let mut reader = ScriptedReader {
                requests: vec![request; 200],
                calls: vec![],
            };
            let result = read_container_metadata(&counters, &file, &mut reader, &[], is_mkv);
            if is_mkv {
                assert!(result.is_err());
                assert!(reader.calls.len() > 8 && reader.calls.len() < 200);
            } else {
                assert!(result.unwrap().is_empty());
                assert_eq!(reader.calls.len(), 8);
            }
        }
    }
    #[test]
    fn mkv_large_tracks_window_then_distant_cues() {
        let file = MemoryFile(vec![7; 2_883_712]);
        let counters = ReadCounters::default();
        let tracks = crate::media::ReadRequest {
            offset: 128,
            size: 0,
            flags: 0,
        };
        let cues = crate::media::ReadRequest {
            offset: 2_750_000,
            size: 65_536,
            flags: 0,
        };
        let mut reader = ScriptedReader {
            requests: vec![tracks; 7].into_iter().chain([cues]).collect(),
            calls: vec![],
        };
        let parts = read_container_metadata(&counters, &file, &mut reader, &[], true).unwrap();
        assert!(reader.calls.len() > 8);
        assert_eq!(reader.calls[8], (2_750_000, 65_536));
        assert!(!parts.is_empty());
        assert_eq!(reader.calls[7], (128, 2_883_584));
        assert!(reader
            .calls
            .iter()
            .all(|(_, size)| *size <= file.size() as usize));
    }
}
