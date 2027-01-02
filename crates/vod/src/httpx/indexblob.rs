//! Versioned, checksummed index representation.
use super::{Asset, IndexPresence, IndexTrackPresence};
use crate::{
    error::Result,
    gotime::Time,
    media::{
        self, AudioInfo, ByteString, Frame, MediaInfo, Packing, SubtitleBlock, Tags, Track,
        VideoInfo,
    },
    subtitles::{self, Cue, Doc},
    tsdemux::{ClockStart, Part, Run, TsLayout, TsPacking, Units},
};
use std::{collections::HashMap, io::Read, sync::Arc};

sentinel!(pub ERR_INDEX_MISS, "httpx: index blob miss");
sentinel!(pub ERR_INDEX_UNSUPPORTED, "httpx: index blob supports MKV and TS assets only");
pub const INDEX_FORMAT_VERSION: u16 = 7;
pub const INDEX_PARSER_VERSION: u16 = 9;
pub const INDEX_MAGIC: &[u8; 8] = b"VODIDX\r\n";

#[derive(Default)]
struct Writer(Vec<u8>);
impl Writer {
    fn u8(&mut self, n: u8) {
        self.0.push(n);
    }
    fn bool(&mut self, b: bool) {
        self.u8(b as u8);
    }
    fn u16(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u32(&mut self, n: u32) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn u64(&mut self, n: u64) {
        self.0.extend_from_slice(&n.to_le_bytes());
    }
    fn uv(&mut self, mut n: u64) {
        while n >= 128 {
            self.u8(n as u8 | 128);
            n >>= 7;
        }
        self.u8(n as u8);
    }
    fn iv(&mut self, n: i64) {
        self.uv(((n << 1) ^ (n >> 63)) as u64);
    }
    fn bytes(&mut self, b: &[u8]) {
        self.uv(b.len() as u64);
        self.0.extend_from_slice(b);
    }
    fn opt_bytes_present(&mut self, b: &[u8], present: bool) {
        self.bool(present);
        if present {
            self.bytes(b);
        }
    }
    fn info(&mut self, m: &MediaInfo, extra_data_present: bool) {
        for n in [
            m.media_type.0,
            m.format,
            m.track_id,
            m.timescale,
            m.frames_timescale,
        ] {
            self.u32(n);
        }
        self.u64(m.full_duration);
        self.u64(m.duration);
        for n in [
            m.duration_millis,
            m.bitrate,
            m.avg_bitrate,
            m.min_frame_duration,
            m.codec_id.0,
        ] {
            self.u32(n);
        }
        self.u64(m.frame_duration_ns);
        self.bytes(m.codec_name.as_bytes());
        self.opt_bytes_present(&m.extra_data, extra_data_present);
        self.iv(m.empty_duration);
        self.iv(m.start_time);
        self.u64(m.codec_delay);
        self.u32(m.tags.language);
        self.bytes(m.tags.lang_str.as_bytes());
        self.bytes(m.tags.label.as_bytes());
        self.bool(m.tags.is_default);
        self.bytes(m.tags.title.as_bytes());
        self.bool(m.video.is_some());
        if let Some(v) = &m.video {
            self.u16(v.width);
            self.u16(v.height);
            self.u32(v.nal_packet_size_length);
            self.u32(v.initial_pts_delay);
            self.u32(v.key_frame_bitrate);
            self.u8(v.transfer_chr);
            self.bool(v.dovi.is_some());
            if let Some(dovi) = &v.dovi {
                self.bytes(&dovi.record());
            }
            self.u8(v.colour_transfer);
            let media::Orientation { a, b, c, d } = v.orientation;
            for n in [a, b, c, d] {
                self.u8(n as u8);
            }
            for n in [v.crop.left, v.crop.top, v.crop.right, v.crop.bottom] {
                self.u16(n);
            }
        }
        self.bool(m.audio.is_some());
        if let Some(a) = &m.audio {
            self.u8(a.object_type_id);
            self.u16(a.channels);
            self.u64(a.channel_layout);
            self.u16(a.bits_per_sample);
            self.u16(a.packet_size);
            self.u32(a.sample_rate);
        }
        match &m.packing {
            Packing::None => self.u8(0),
            Packing::Strip(prefix) => {
                self.u8(1);
                self.bytes(prefix);
            }
            Packing::Zlib => self.u8(2),
            // The layout, which all tracks share, is at the end of the index.
            Packing::Ts(ts) => {
                self.u8(3);
                self.uv(ts.pid.into());
                let (part, extension) = match ts.part {
                    Part::All => (0, 0),
                    Part::Only(id) => (1, id),
                    Part::Except(id) => (2, id),
                };
                self.u8(part);
                self.u8(extension);
                self.u8(match ts.units {
                    Units::Raw => 0,
                    Units::Avc => 1,
                    Units::Hevc => 2,
                });
            }
        }
    }
    fn track(&mut self, t: &Track, presence: Option<&IndexTrackPresence>) {
        let flag = |want: Option<bool>, empty: bool| want.unwrap_or(!empty);
        let extra_data_present = flag(
            presence.and_then(|p| p.extra_data),
            t.media_info.extra_data.is_empty(),
        );
        self.info(&t.media_info, extra_data_present);
        self.bytes(t.uri.as_bytes());
        self.u32(t.index);
        self.u32(t.container_index as u32);
        self.bool(t.forced);
        self.bool(t.hearing_impaired);
        self.bool(flag(presence.and_then(|p| p.frames), t.frames.is_empty()));
        self.uv(t.frames.len() as u64);
        let mut end = 0i64;
        for f in &t.frames {
            self.iv((f.offset as i64).wrapping_sub(end));
            self.uv(f.size as u64);
            self.uv(f.duration as u64);
            self.uv(f.pts_delay as u64);
            self.bool(f.key_frame != 0);
            end = (f.offset as i64).wrapping_add(f.size as i64);
        }
        self.u32(t.frame_count);
        self.u32(t.key_frame_count);
        self.u64(t.total_frames_size);
        self.u64(t.total_frames_duration);
        self.u32(t.first_frame_index);
        self.u64(t.first_frame_time_offset);
        self.u64(t.start_shift);
        self.u64(t.timeline_late);
        self.u64(t.ffmpeg_skew);
        self.bool(t.edit_cut);
        self.iv(t.clip_start_time);
        self.iv(t.original_clip_time);
        self.iv(t.clip_from_frame_offset as i64);
        self.u32(t.clip_to);
        self.opt_bytes_present(
            &t.raw_stsd,
            flag(presence.and_then(|p| p.raw_stsd), t.raw_stsd.is_empty()),
        );
        self.bool(t.subtitle_truncated);
        self.bool(flag(
            presence.and_then(|p| p.subtitle_blocks),
            t.subtitle_blocks.is_empty(),
        ));
        self.uv(t.subtitle_blocks.len() as u64);
        end = 0;
        for b in &t.subtitle_blocks {
            self.iv((b.offset as i64).wrapping_sub(end));
            self.uv(b.size as u64);
            self.uv(b.start_ms as u64);
            self.uv(b.duration_ms as u64);
            end = (b.offset as i64).wrapping_add(b.size as i64);
        }
    }
    fn docs(&mut self, docs: &HashMap<usize, Doc>) {
        self.uv(docs.len() as u64);
        let mut keys: Vec<_> = docs.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let doc = &docs[&key];
            self.iv(key as i64);
            self.bytes(&doc.header);
            self.uv(doc.duration_ms);
            self.uv(doc.cues.len() as u64);
            for c in &doc.cues {
                self.bytes(&c.id);
                self.iv(c.start_ms);
                self.iv(c.end_ms);
                self.bytes(&c.tail);
            }
        }
    }
}
/// Level 3 takes about a third of the time of 6 for at most 5% more bytes, and
/// the load of a file waits for it.
const COMPRESSION: u32 = 3;

/// The largest field stream. A frame takes about 10 bytes of it.
const MAX_PAYLOAD: usize = 512 << 20;

/// Encode a Matroska asset.
pub fn encode_index(asset: &Asset) -> Result<Vec<u8>> {
    let payload = encode_index_payload(asset)?;
    if payload.len() > MAX_PAYLOAD {
        return Err(crate::error::Error::new("the index is too large"));
    }
    let mut compressed = Vec::new();
    flate2::read::ZlibEncoder::new(&payload[..], flate2::Compression::new(COMPRESSION))
        .read_to_end(&mut compressed)
        .map_err(|e| crate::error::Error::new(format!("compress the index: {e}")))?;
    let mut out = Vec::with_capacity(20 + compressed.len());
    out.extend_from_slice(INDEX_MAGIC);
    out.extend_from_slice(&INDEX_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&INDEX_PARSER_VERSION.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&compressed).to_le_bytes());
    out.extend_from_slice(&compressed);
    Ok(out)
}

/// The field stream that `encode_index` compresses.
pub(crate) fn encode_index_payload(asset: &Asset) -> Result<Vec<u8>> {
    if !indexed(asset.format) {
        return Err(ERR_INDEX_UNSUPPORTED.clone());
    }
    let mut w = Writer::default();
    w.bytes(asset.id.as_bytes());
    w.iv(asset.file_size);
    w.u32(asset.format.0);
    w.bytes(&asset.doc_type);
    let tracks_present = asset
        .index_presence
        .tracks
        .unwrap_or(!asset.tracks.is_empty());
    w.bool(tracks_present);
    w.uv(asset.tracks.len() as u64);
    for (i, track) in asset.tracks.iter().enumerate() {
        w.track(track, asset.index_presence.tracks_detail.get(i));
    }
    w.u64(asset.duration_millis);
    w.bool(!asset.mod_time.is_zero());
    if !asset.mod_time.is_zero() {
        w.iv(asset.mod_time.unix_nano());
    }
    w.docs(&asset.subtitle_docs);
    if asset.format == media::FormatId::TS {
        w.ts_layout(
            asset
                .ts_layout()
                .ok_or_else(|| ERR_INDEX_UNSUPPORTED.clone())?,
        );
    }
    Ok(w.0)
}
impl Writer {
    fn ts_layout(&mut self, layout: &TsLayout) {
        self.u16(layout.stride);
        self.uv(layout.runs.len() as u64);
        let mut at = 0;
        for run in &layout.runs {
            self.uv(run.start - at);
            self.uv(run.end - run.start);
            at = run.end;
        }
        self.uv(layout.clocks.len() as u64);
        let mut offset = 0;
        for clock in &layout.clocks {
            self.uv(clock.offset - offset);
            self.iv(clock.delta);
            self.iv(clock.at);
            offset = clock.offset;
        }
        self.u16(layout.program.0);
        self.u16(layout.program.1);
        self.bool(layout.others);
        self.iv(layout.zero);
        self.iv(layout.last);
    }
}

/// The formats whose whole-file parse is kept in the index store.
pub fn indexed(format: media::FormatId) -> bool {
    matches!(format, media::FormatId::MKV | media::FormatId::TS)
}

type PResult<T> = std::result::Result<T, ()>;
struct Reader<'a> {
    buf: &'a [u8],
    off: usize,
    /// How many more frames the tracks can have (see `media::MAX_FRAME_COUNT`).
    frames_left: usize,
}
impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            off: 0,
            frames_left: media::MAX_FRAME_COUNT as usize,
        }
    }
    fn take(&mut self, len: usize) -> PResult<&[u8]> {
        let end = self.off.checked_add(len).ok_or(())?;
        let slice = self.buf.get(self.off..end).ok_or(())?;
        self.off = end;
        Ok(slice)
    }
    fn remaining(&self) -> usize {
        self.buf.len() - self.off
    }
    fn u8(&mut self) -> PResult<u8> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> PResult<bool> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> PResult<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> PResult<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> PResult<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn uv(&mut self) -> PResult<u64> {
        let mut x = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            if i == 9 && b > 1 {
                return Err(());
            }
            x |= ((b & 127) as u64) << (i * 7);
            if b < 128 {
                return Ok(x);
            }
        }
        Err(())
    }
    /// A varint of at most 32 bits.
    fn uv32(&mut self) -> PResult<u32> {
        u32::try_from(self.uv()?).map_err(|_| ())
    }
    /// The count of a table whose entries take at least `min` bytes.
    fn count(&mut self, min: usize) -> PResult<usize> {
        let count = usize::try_from(self.uv()?).map_err(|_| ())?;
        (count <= self.remaining() / min).then_some(count).ok_or(())
    }
    /// An offset, stored as the distance from `end`, and the size after it. It
    /// leaves the end of the range in `end`.
    fn range(&mut self, end: &mut i64) -> PResult<(u64, u32)> {
        let offset = end.checked_add(self.iv()?).ok_or(())?;
        let size = self.uv32()?;
        *end = offset.checked_add(size as i64).ok_or(())?;
        Ok((u64::try_from(offset).map_err(|_| ())?, size))
    }
    fn iv(&mut self) -> PResult<i64> {
        let u = self.uv()?;
        Ok(((u >> 1) as i64) ^ -((u & 1) as i64))
    }
    fn bytes(&mut self) -> PResult<Vec<u8>> {
        let n = usize::try_from(self.uv()?).map_err(|_| ())?;
        Ok(self.take(n)?.to_vec())
    }
    fn string(&mut self) -> PResult<String> {
        String::from_utf8(self.bytes()?).map_err(|_| ())
    }
    fn info(&mut self) -> PResult<(MediaInfo, bool)> {
        let media_type = media::MediaType(self.u32()?);
        if media_type.0 as usize >= media::MEDIA_TYPE_COUNT {
            return Err(());
        }
        let format = self.u32()?;
        let track_id = self.u32()?;
        let timescale = self.u32()?;
        let frames_timescale = self.u32()?;
        let full_duration = self.u64()?;
        let duration = self.u64()?;
        let duration_millis = self.u32()?;
        let bitrate = self.u32()?;
        let avg_bitrate = self.u32()?;
        let min_frame_duration = self.u32()?;
        let codec_id = media::CodecId(self.u32()?);
        let frame_duration_ns = self.u64()?;
        let codec_name = self.string()?;
        let extra_data_present = self.bool()?;
        let extra_data = if extra_data_present {
            self.bytes()?
        } else {
            Vec::new()
        };
        let empty_duration = self.iv()?;
        let start_time = self.iv()?;
        let codec_delay = self.u64()?;
        let tags = Tags {
            language: self.u32()?,
            lang_str: ByteString(self.bytes()?),
            label: ByteString(self.bytes()?),
            is_default: self.bool()?,
            title: ByteString(self.bytes()?),
        };
        let video = if self.bool()? {
            Some(Box::new(VideoInfo {
                width: self.u16()?,
                height: self.u16()?,
                nal_packet_size_length: self.u32()?,
                initial_pts_delay: self.u32()?,
                key_frame_bitrate: self.u32()?,
                transfer_chr: self.u8()?,
                dovi: match self.bool()? {
                    true => media::DoviConfig::parse(&self.bytes()?),
                    false => None,
                },
                colour_transfer: self.u8()?,
                orientation: media::Orientation {
                    a: self.u8()? as i8,
                    b: self.u8()? as i8,
                    c: self.u8()? as i8,
                    d: self.u8()? as i8,
                },
                crop: media::Crop {
                    left: self.u16()?,
                    top: self.u16()?,
                    right: self.u16()?,
                    bottom: self.u16()?,
                },
            }))
        } else {
            None
        };
        let audio = if self.bool()? {
            Some(Box::new(AudioInfo {
                object_type_id: self.u8()?,
                channels: self.u16()?,
                channel_layout: self.u64()?,
                bits_per_sample: self.u16()?,
                packet_size: self.u16()?,
                sample_rate: self.u32()?,
            }))
        } else {
            None
        };
        let packing = match self.u8()? {
            0 => Packing::None,
            1 => Packing::Strip(self.bytes()?),
            2 => Packing::Zlib,
            3 => Packing::Ts(TsPacking {
                layout: Default::default(),
                pid: u16::try_from(self.uv()?).map_err(|_| ())?,
                part: match (self.u8()?, self.u8()?) {
                    (0, _) => Part::All,
                    (1, id) => Part::Only(id),
                    (2, id) => Part::Except(id),
                    _ => return Err(()),
                },
                units: match self.u8()? {
                    0 => Units::Raw,
                    1 => Units::Avc,
                    2 => Units::Hevc,
                    _ => return Err(()),
                },
            }),
            _ => return Err(()),
        };
        Ok((
            MediaInfo {
                media_type,
                format,
                track_id,
                timescale,
                frames_timescale,
                full_duration,
                duration,
                duration_millis,
                bitrate,
                avg_bitrate,
                min_frame_duration,
                frame_duration_ns,
                codec_id,
                codec_name,
                extra_data,
                packing,
                empty_duration,
                start_time,
                codec_delay,
                tags,
                video,
                audio,
            },
            extra_data_present,
        ))
    }
    fn track(&mut self) -> PResult<(Track, IndexTrackPresence)> {
        let (media_info, extra_data_present) = self.info()?;
        let uri = self.string()?;
        let index = self.u32()?;
        let container_index = self.u32()? as i64;
        let forced = self.bool()?;
        let hearing_impaired = self.bool()?;
        let frames_present = self.bool()?;
        let count = self.count(5)?;
        if !frames_present && count != 0 {
            return Err(());
        }
        self.frames_left = self.frames_left.checked_sub(count).ok_or(())?;
        let mut frames = Vec::with_capacity(count);
        let mut end = 0i64;
        for _ in 0..count {
            let (offset, size) = self.range(&mut end)?;
            frames.push(Frame {
                offset,
                size,
                duration: self.uv32()?,
                pts_delay: self.uv32()?,
                key_frame: self.bool()? as u32,
            });
        }
        let frame_count = self.u32()?;
        let key_frame_count = self.u32()?;
        let total_frames_size = self.u64()?;
        let total_frames_duration = self.u64()?;
        let first_frame_index = self.u32()?;
        let first_frame_time_offset = self.u64()?;
        let start_shift = self.u64()?;
        let timeline_late = self.u64()?;
        let ffmpeg_skew = self.u64()?;
        let edit_cut = self.bool()?;
        // The parser bounds the times of a track, and sums and differences of
        // them rely on it.
        let times = [
            first_frame_time_offset,
            total_frames_duration,
            start_shift,
            timeline_late,
            ffmpeg_skew,
            media_info.duration,
            media_info.full_duration,
        ];
        if times.iter().any(|&t| t > i64::MAX as u64 / 4) {
            return Err(());
        }
        let clip_start_time = self.iv()?;
        let original_clip_time = self.iv()?;
        let clip_from_frame_offset = i32::try_from(self.iv()?).map_err(|_| ())?;
        let clip_to = self.u32()?;
        let raw_stsd_present = self.bool()?;
        let raw_stsd = if raw_stsd_present {
            self.bytes()?
        } else {
            Vec::new()
        };
        let subtitle_truncated = self.bool()?;
        let subtitle_blocks_present = self.bool()?;
        let count = self.count(4)?;
        if !subtitle_blocks_present && count != 0 {
            return Err(());
        }
        let mut subtitle_blocks = Vec::with_capacity(count);
        end = 0;
        for _ in 0..count {
            let (offset, size) = self.range(&mut end)?;
            subtitle_blocks.push(SubtitleBlock {
                offset,
                size,
                start_ms: self.uv32()?,
                duration_ms: self.uv32()?,
            });
        }
        Ok((
            Track {
                media_info,
                uri,
                index,
                container_index,
                forced,
                hearing_impaired,
                frames,
                frame_count,
                key_frame_count,
                total_frames_size,
                total_frames_duration,
                first_frame_index,
                first_frame_time_offset,
                start_shift,
                timeline_late,
                ffmpeg_skew,
                edit_cut,
                // The index holds whole-file assets, whose tracks read their
                // frames.
                last_frame: None,
                last_frame_duration: 0,
                clip_start_time,
                original_clip_time,
                clip_from_frame_offset,
                clip_to,
                raw_stsd,
                subtitle_blocks,
                subtitle_truncated,
                subtitle_payloads: None,
            },
            IndexTrackPresence {
                extra_data: Some(extra_data_present),
                frames: Some(frames_present),
                raw_stsd: Some(raw_stsd_present),
                subtitle_blocks: Some(subtitle_blocks_present),
            },
        ))
    }
    fn docs(&mut self) -> PResult<HashMap<usize, Doc>> {
        let count = self.count(4)?;
        let mut docs = HashMap::new();
        for _ in 0..count {
            let key = usize::try_from(self.iv()?).map_err(|_| ())?;
            let header = self.bytes()?;
            let duration_ms = self.uv()?;
            let count = self.count(4)?;
            if count > subtitles::MAX_EVENTS {
                return Err(());
            }
            let mut cues = Vec::with_capacity(count);
            for _ in 0..count {
                cues.push(Cue {
                    id: self.bytes()?,
                    start_ms: self.iv()?,
                    end_ms: self.iv()?,
                    tail: self.bytes()?,
                });
            }
            docs.insert(
                key,
                Doc {
                    header,
                    duration_ms,
                    cues,
                },
            );
        }
        Ok(docs)
    }
    fn ts_layout(&mut self) -> PResult<TsLayout> {
        let stride = self.u16()?;
        let mut runs = Vec::new();
        let mut at = 0u64;
        for _ in 0..self.count(2)? {
            let start = at.checked_add(self.uv()?).ok_or(())?;
            at = start.checked_add(self.uv()?).ok_or(())?;
            runs.push(Run { start, end: at });
        }
        // Offsets and times are in the range that the scan makes, so sums of
        // them are too.
        let mut clocks = Vec::new();
        let mut offset = 0u64;
        for _ in 0..self.count(3)? {
            offset = offset.checked_add(self.uv()?).ok_or(())?;
            clocks.push(ClockStart {
                offset,
                delta: self.time()?,
                at: self.time()?,
            });
        }
        if stride < 188 || at > i64::MAX as u64 {
            return Err(());
        }
        Ok(TsLayout {
            stride,
            runs,
            clocks,
            program: (self.u16()?, self.u16()?),
            others: self.bool()?,
            zero: self.time()?,
            last: self.time()?,
        })
    }
    fn time(&mut self) -> PResult<i64> {
        let time = self.iv()?;
        (time.unsigned_abs() <= i64::MAX as u64 / 4)
            .then_some(time)
            .ok_or(())
    }
    fn asset(&mut self) -> PResult<Asset> {
        let id = crate::source::Id::from(self.bytes()?);
        let file_size = self.iv()?;
        let format = media::FormatId(self.u32()?);
        let doc_type = self.bytes()?;
        let present = self.bool()?;
        let count = usize::try_from(self.uv()?).map_err(|_| ())?;
        let mut tracks = Vec::new();
        let mut tracks_detail = Vec::new();
        if present {
            for _ in 0..count {
                if media::track_count_exceeded(tracks.len()) {
                    return Err(());
                }
                let (track, presence) = self.track()?;
                tracks.push(track);
                tracks_detail.push(presence);
            }
        }
        let duration_millis = self.u64()?;
        let mod_time = if self.bool()? {
            Time::from_unix_nano(self.iv()?)
        } else {
            Time::zero()
        };
        let subtitle_docs = self.docs()?;
        if !indexed(format) {
            return Err(());
        }
        if format == media::FormatId::TS {
            let layout = Arc::new(self.ts_layout()?);
            for track in &mut tracks {
                let Packing::Ts(ts) = &mut track.media_info.packing else {
                    return Err(());
                };
                ts.layout = layout.clone();
            }
        }
        Ok(Asset {
            id,
            version: String::new(),
            file_size,
            mod_time,
            data: Vec::new(),
            frame_window: Vec::new(),
            has_stss: false,
            format,
            doc_type,
            tracks,
            duration_millis,
            subtitle: None,
            subtitle_docs,
            index_presence: IndexPresence {
                tracks: Some(present),
                tracks_detail,
            },
            mkv_lazy: None,
            frame_marks: Default::default(),
        })
    }
}
fn inflate(data: &[u8], limit: usize) -> PResult<Vec<u8>> {
    let mut raw = Vec::new();
    let mut decoder = flate2::read::ZlibDecoder::new(data).take(limit as u64 + 1);
    decoder.read_to_end(&mut raw).map_err(|_| ())?;
    (raw.len() <= limit).then_some(raw).ok_or(())
}
/// Any invalid or stale index is a cache miss.
pub fn decode_index(blob: &[u8]) -> Result<Asset> {
    fn decode(blob: &[u8]) -> PResult<Asset> {
        if blob.len() < 20
            || &blob[..8] != INDEX_MAGIC
            || u16::from_le_bytes(blob[8..10].try_into().unwrap()) != INDEX_FORMAT_VERSION
            || u16::from_le_bytes(blob[10..12].try_into().unwrap()) != INDEX_PARSER_VERSION
        {
            return Err(());
        }
        let size = u32::from_le_bytes(blob[12..16].try_into().unwrap()) as usize;
        let crc = u32::from_le_bytes(blob[16..20].try_into().unwrap());
        let payload = &blob[20..];
        if size != payload.len() || crc32fast::hash(payload) != crc {
            return Err(());
        }
        let raw = inflate(payload, MAX_PAYLOAD)?;
        let mut reader = Reader::new(&raw);
        let asset = reader.asset()?;
        if reader.remaining() != 0 {
            return Err(());
        }
        Ok(asset)
    }
    decode(blob).map_err(|_| ERR_INDEX_MISS.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(tracks: Vec<Track>) -> Asset {
        Asset {
            id: "a".into(),
            version: String::new(),
            file_size: 123,
            mod_time: Time::zero(),
            data: vec![],
            frame_window: vec![],
            has_stss: false,
            format: media::FormatId::MKV,
            doc_type: b"matroska".to_vec(),
            tracks,
            duration_millis: 0,
            subtitle: None,
            subtitle_docs: HashMap::new(),
            index_presence: Default::default(),
            mkv_lazy: None,
            frame_marks: Default::default(),
        }
    }
    #[test]
    fn keeps_the_dolby_vision_configuration() {
        for dovi in [None, media::DoviConfig::parse(&[1, 0, 0x10, 0x37, 0x40])] {
            let mut track = Track::default();
            track.media_info.media_type = media::MediaType::Video;
            track.media_info.video = Some(Box::new(VideoInfo {
                dovi,
                colour_transfer: 9,
                ..Default::default()
            }));
            let back = decode_index(&encode_index(&asset(vec![track])).unwrap()).unwrap();
            let video = back.tracks[0].media_info.video.as_ref().unwrap();
            assert_eq!((video.dovi, video.colour_transfer), (dovi, 9));
        }
    }
    #[test]
    fn keeps_how_the_picture_is_shown() {
        let crop = media::Crop {
            left: 1,
            top: 2,
            right: 3,
            bottom: 400,
        };
        let orientation = media::Orientation::from_matrix([0, 1 << 16, -1 << 16, 0]);
        assert!(orientation.swaps_sides());
        let mut track = Track::default();
        track.media_info.media_type = media::MediaType::Video;
        track.media_info.video = Some(Box::new(VideoInfo {
            orientation,
            crop,
            ..Default::default()
        }));
        let back = decode_index(&encode_index(&asset(vec![track])).unwrap()).unwrap();
        let video = back.tracks[0].media_info.video.as_ref().unwrap();
        assert_eq!((video.orientation, video.crop), (orientation, crop));
    }
    #[test]
    fn rejects_numbers_the_parser_cannot_make() {
        let track = Track {
            frames: vec![
                Frame {
                    offset: 100,
                    size: 5,
                    duration: 20,
                    ..Default::default()
                };
                2
            ],
            total_frames_duration: 40,
            ..Default::default()
        };
        let decodes = |tracks| {
            let blob = encode_index(&asset(tracks)).unwrap();
            decode_index(&blob).is_ok()
        };
        assert!(decodes(vec![track.clone(); media::MAX_TRACK_COUNT]));
        assert!(!decodes(vec![track.clone(); media::MAX_TRACK_COUNT + 1]));
        let changed = |f: &dyn Fn(&mut Track)| {
            let mut t = track.clone();
            f(&mut t);
            decodes(vec![t])
        };
        assert!(changed(&|_| ()));
        assert!(!changed(
            &|t| t.media_info.media_type = media::MediaType::None
        ));
        assert!(!changed(&|t| t.total_frames_duration = u64::MAX));
        assert!(!changed(&|t| t.first_frame_time_offset = u64::MAX));
        assert!(!changed(&|t| t.start_shift = 1 << 62));
        assert!(!changed(&|t| t.frames[1].offset = i64::MAX as u64));
        assert!(!changed(&|t| t.frames[0].offset = u64::MAX));

        let zeros = crate::mkv::repack::zlib(&[0; 1000]);
        assert!(inflate(&zeros, 1000).is_ok());
        assert!(inflate(&zeros, 999).is_err());
    }
}
