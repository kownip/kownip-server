//! The one read of a file from start to end that makes its frame tables.
use super::{
    audio::{Format, Framing, Step},
    clock::{stamp_distance, Clock},
    packet::{identify, resync, Packet, Part, PesData, PesHeader, PACKET},
    psi::{ProgramMap, StreamEntry, Tables},
    unpack::{Run, TsLayout, TsPacking, Units},
    video::Video,
    TIMESCALE,
};
use crate::{
    codec::{FORMAT_AC3, FORMAT_AVC1, FORMAT_DVH1, FORMAT_EAC3, FORMAT_HVC1, FORMAT_MP4A},
    error::Result,
    httpx::ReadCounters,
    media::{self, ByteString, CodecId, Frame, MediaInfo, MediaType, SubtitleBlock, Track},
    source::File,
};
use std::{collections::HashMap, sync::Arc};

sentinel!(
    /// The file is a transport stream in which no stream can be read.
    pub ERR_NO_STREAMS, "video: the transport stream has no stream that can be played"
);
sentinel!(
    /// The bytes of the file are downloaded as they are read, and a transport
    /// stream has to be read in full.
    pub ERR_ON_DEMAND, "video: a transport stream cannot be played on demand: it has to be downloaded first"
);
sentinel!(ERR_TOO_MANY_FRAMES, "ts: too many frames");
sentinel!(ERR_TOO_LONG, "ts: the time stamps cover too long a time");

/// The size of one read.
const READ: u64 = 4 << 20;
/// The part of a file in which its tables must be.
const TABLES_WITHIN: u64 = 16 << 20;
/// The places at which a file can lose its packets.
const MAX_RUNS: usize = 1 << 16;
/// The largest range of the file that one frame can cover.
const MAX_SPAN: u64 = 64 << 20;
/// The largest distance between decoding and showing a picture.
pub(super) const MAX_DELAY: i64 = 10 * TIMESCALE as i64;
const MAX_SUBTITLE_BLOCKS: usize = crate::mkv::MAX_SUBTITLE_BLOCKS;
/// The start of a PES packet that is kept for the format of its stream.
const PES_HEAD: usize = 256;
/// The pictures that the usual length of a picture is taken from.
const RATE_SAMPLE: usize = 5000;

/// The times of a PES packet, on the line of the file's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    /// The PES packet.
    pub offset: u64,
    pub dts: i64,
    pub delay: u32,
}

/// A frame that was found.
#[derive(Clone, Copy, Debug)]
pub(super) struct Entry {
    pub offset: u64,
    pub end: u64,
    pub stamp: Option<Stamp>,
    pub key: bool,
    /// It cannot be decoded when the stream starts at the entry point before it.
    pub needs_earlier: bool,
}

/// An [`Entry`] in the table, as small as a [`Frame`].
#[derive(Clone, Copy, Debug)]
struct Row {
    offset: u64,
    dts: i64,
    size: u32,
    delay: u32,
}
const KEY: u32 = 1 << 31;
const NEEDS_EARLIER: u32 = 1 << 30;
impl Row {
    fn delay(self) -> u32 {
        self.delay & !(KEY | NEEDS_EARLIER)
    }
    fn pts(self) -> i64 {
        self.dts + i64::from(self.delay())
    }
}

#[derive(Debug, Default)]
struct Table {
    rows: Vec<Row>,
    /// The step from the frame before the last one to the last one.
    step: i64,
}

impl Table {
    fn push(&mut self, entry: &Entry) {
        let size = entry.end.saturating_sub(entry.offset);
        if size == 0 || size > MAX_SPAN {
            return;
        }
        let last = self.rows.last().copied();
        let (dts, delay) = match (entry.stamp, last) {
            (Some(stamp), _) => (stamp.dts, stamp.delay),
            // A frame without a time comes one step after the one before.
            (None, Some(last)) => {
                let step = if self.step > 0 { self.step } else { 3600 };
                (last.dts + step, last.delay())
            }
            (None, None) => return,
        };
        if let Some(step) = last.map(|last| dts - last.dts) {
            if (1..=i64::from(TIMESCALE)).contains(&step) {
                self.step = step;
            }
        }
        let flag = |on, bit| if on { bit } else { 0 };
        self.rows.push(Row {
            offset: entry.offset,
            dts,
            size: size as u32,
            delay: delay | flag(entry.key, KEY) | flag(entry.needs_earlier, NEEDS_EARLIER),
        });
    }

    /// The most frequent step between two frames, and its exact length in ns:
    /// a picture of a 23.976 fps film takes 3753.75 ticks.
    fn usual_step(&self) -> (u32, u64) {
        let steps = || {
            let pairs = self.rows.windows(2).take(RATE_SAMPLE);
            pairs.map(|w| w[1].dts - w[0].dts).filter(|&d| d > 0)
        };
        let mut counts: HashMap<i64, usize> = HashMap::new();
        for step in steps() {
            *counts.entry(step).or_default() += 1;
        }
        let usual = counts.into_iter().max_by_key(|&(step, n)| (n, -step));
        let Some((usual, _)) = usual.filter(|(step, _)| *step <= u32::MAX.into()) else {
            return (3600, 40_000_000);
        };
        let (sum, count) = steps()
            .filter(|step| (step - usual).abs() <= 1)
            .fold((0i64, 0i64), |(sum, n), step| (sum + step, n + 1));
        let ns = sum as u128 * 1_000_000_000 / (u128::from(TIMESCALE) * count.max(1) as u128);
        (usual as u32, ns as u64)
    }

    /// The frames, the time of the first one after `zero`, and the time of all.
    fn frames(self, zero: i64, last: u32) -> (Vec<Frame>, u64, u64) {
        let Some(first) = self.rows.first().map(|row| row.dts) else {
            return Default::default();
        };
        let mut at = first;
        let mut frames = Vec::with_capacity(self.rows.len());
        for (i, row) in self.rows.iter().enumerate() {
            let duration = match self.rows.get(i + 1) {
                Some(next) => u32::try_from((next.dts - at).max(0)).unwrap_or(u32::MAX),
                None => last,
            };
            frames.push(Frame {
                offset: row.offset,
                size: row.size,
                key_frame: u32::from(row.delay & KEY != 0),
                duration,
                pts_delay: u32::try_from((row.pts() - at).max(0)).unwrap_or(u32::MAX),
            });
            at += i64::from(duration);
        }
        (frames, (first - zero).max(0) as u64, (at - first) as u64)
    }
}

/// The bytes of an audio stream, until they are cut into frames.
#[derive(Debug)]
struct Audio {
    framing: Framing,
    codec: CodecId,
    buf: Vec<u8>,
    /// Where the parts of `buf` are in the file.
    places: Vec<(usize, u64)>,
    stamps: Vec<(usize, Stamp)>,
    /// The time of a frame and the samples since.
    from: Option<(Stamp, u64)>,
    format: Option<Format>,
    cut_at: usize,
}

const CUT_STEP: usize = 64 << 10;

impl Audio {
    fn new(framing: Framing, codec: CodecId) -> Self {
        Self {
            framing,
            codec,
            buf: Vec::new(),
            places: Vec::new(),
            stamps: Vec::new(),
            from: None,
            format: None,
            cut_at: CUT_STEP,
        }
    }

    fn take(&mut self, data: &[u8], at: u64, stamp: Option<Stamp>, out: &mut Table) {
        if stamp.is_some() || self.buf.len() >= self.cut_at {
            self.cut(false, out);
        }
        if let Some(stamp) = stamp {
            self.stamps.push((self.buf.len(), stamp));
        }
        if !data.is_empty() {
            self.places.push((self.buf.len(), at));
            self.buf.extend_from_slice(data);
        }
    }

    /// Bytes are missing: a frame that is not whole ends nowhere.
    fn lost(&mut self, out: &mut Table) {
        self.cut(true, out);
        self.from = None;
    }

    fn place(&self, at: usize) -> u64 {
        let i = self.places.partition_point(|(start, _)| *start <= at);
        self.places[i.saturating_sub(1)..]
            .first()
            .map_or(0, |(start, offset)| offset + (at - start) as u64)
    }

    fn cut(&mut self, last: bool, out: &mut Table) {
        let mut pos = 0;
        while pos < self.buf.len() {
            match self.framing.step(&self.buf[pos..], last) {
                Step::More => break,
                Step::Skip(n) => pos += n,
                Step::Frame {
                    head,
                    len,
                    samples,
                    rate,
                } => {
                    self.stamps.retain(|(at, stamp)| {
                        let due = *at <= pos;
                        if due {
                            self.from = Some((*stamp, 0));
                        }
                        !due
                    });
                    if self.format.is_none() {
                        self.format = self.framing.format(self.codec, &self.buf[pos..pos + len]);
                    }
                    let known = self.format.as_ref().map_or(0, |f| f.info.sample_rate);
                    let rate = if rate == 0 { known } else { rate };
                    let place = (self.place(pos + head), self.place(pos + len - 1) + 1);
                    if let (Some((stamp, count)), 1..) = (&mut self.from, rate) {
                        let ticks = *count * u64::from(TIMESCALE) / u64::from(rate);
                        *count += u64::from(samples);
                        out.push(&Entry {
                            offset: place.0,
                            end: place.1,
                            stamp: Some(Stamp {
                                dts: stamp.dts + ticks as i64,
                                delay: 0,
                                ..*stamp
                            }),
                            key: true,
                            needs_earlier: false,
                        });
                    }
                    pos += len;
                }
            }
        }
        let pos = pos.min(self.buf.len());
        let keep = self.places.partition_point(|(start, _)| *start <= pos);
        let first = self.place(pos);
        self.places.drain(..keep);
        for (start, _) in &mut self.places {
            *start -= pos;
        }
        for (start, _) in &mut self.stamps {
            *start = start.saturating_sub(pos);
        }
        // Of the times before the next frame only the last one counts. A stream
        // without a frame would collect them.
        let passed = self.stamps.partition_point(|(start, _)| *start == 0);
        self.stamps.drain(..passed.saturating_sub(1));
        self.buf.drain(..pos);
        if !self.buf.is_empty() {
            self.places.insert(0, (0, first));
        }
        self.cut_at = self.buf.len() + CUT_STEP;
    }
}

/// A stream with one frame for each PES packet.
#[derive(Debug)]
struct Whole {
    codec: CodecId,
    open: Option<Entry>,
    head: Vec<u8>,
    format: Option<Format>,
}

impl Whole {
    fn take(&mut self, data: &[u8], at: u64, start: Option<Option<Stamp>>, out: &mut Table) {
        if let Some(stamp) = start {
            self.close(out);
            self.open = Some(Entry {
                offset: 0,
                end: 0,
                stamp,
                key: true,
                needs_earlier: false,
            });
        }
        let Some(open) = self.open.as_mut().filter(|_| !data.is_empty()) else {
            return;
        };
        if open.end == 0 {
            open.offset = at;
        }
        open.end = at + data.len() as u64;
        if self.format.is_none() && self.head.len() < PES_HEAD {
            self.head.extend_from_slice(data);
        }
    }

    fn close(&mut self, out: &mut Table) {
        if self.format.is_none() {
            self.format = Framing::Pes.format(self.codec, &self.head);
            self.head.clear();
        }
        if let Some(open) = self.open.take() {
            out.push(&open);
        }
    }
}

/// The pictures of a subtitle stream.
#[derive(Debug, Default)]
struct Images {
    /// Blu-ray: a block goes from the segment that opens a picture to the one
    /// that ends it. DVB: a block is a PES packet.
    segments: bool,
    /// The head of the segment at hand and its bytes still to come.
    head: Vec<u8>,
    left: usize,
    open: Option<SubtitleRange>,
    blocks: Vec<SubtitleRange>,
    truncated: bool,
}

#[derive(Clone, Copy, Debug)]
struct SubtitleRange {
    offset: u64,
    end: u64,
    time: i64,
}

const PGS_COMPOSITION: u8 = 0x16;
const PGS_END: u8 = 0x80;

impl Images {
    fn take(&mut self, data: &[u8], at: u64, time: Option<i64>, start: bool) {
        if !self.segments {
            if start {
                self.close();
            }
            self.extend(data, at, time);
            return;
        }
        let mut rest = data;
        while !rest.is_empty() {
            let here = at + (data.len() - rest.len()) as u64;
            if self.left == 0 {
                if self.head.is_empty() && rest[0] == PGS_COMPOSITION {
                    self.close();
                    self.extend(&rest[..1], here, time);
                } else if self.open.is_some() {
                    self.extend(&rest[..1], here, None);
                }
                self.head.push(rest[0]);
                rest = &rest[1..];
                if let [_, a, b] = self.head[..] {
                    self.left = usize::from(u16::from_be_bytes([a, b]));
                }
            } else {
                let n = self.left.min(rest.len());
                if self.open.is_some() {
                    self.extend(&rest[..n], here, None);
                }
                self.left -= n;
                rest = &rest[n..];
            }
            if self.head.len() == 3 && self.left == 0 {
                if self.head[0] == PGS_END {
                    self.close();
                }
                self.head.clear();
            }
        }
    }

    /// Adds `data` to the open block, or opens one at `time`.
    fn extend(&mut self, data: &[u8], at: u64, time: Option<i64>) {
        if data.is_empty() {
            return;
        }
        let end = at + data.len() as u64;
        match (&mut self.open, time) {
            (Some(open), _) => open.end = end,
            (None, Some(time)) => {
                self.open = Some(SubtitleRange {
                    offset: at,
                    end,
                    time,
                });
            }
            (None, None) => {}
        }
    }

    fn close(&mut self) {
        let Some(block) = self.open.take() else {
            return;
        };
        if self.blocks.len() >= MAX_SUBTITLE_BLOCKS {
            self.truncated = true;
        } else if block.end - block.offset <= MAX_SPAN {
            self.blocks.push(block);
        }
    }

    /// Bytes are missing: the picture is not whole.
    fn lost(&mut self) {
        self.open = None;
        self.head.clear();
        self.left = 0;
    }
}

#[derive(Debug)]
enum Content {
    Video(Box<Video>),
    Audio(Audio),
    Whole(Whole),
    Images(Images),
}

/// What a stream is, from its entry in the program map.
#[derive(Clone, Debug)]
struct Stream {
    pid: u16,
    part: Part,
    container_index: i64,
    codec: CodecId,
    framing: Framing,
    language: Vec<u8>,
    hearing_impaired: bool,
    dovi: Option<media::DoviConfig>,
}

#[derive(Debug)]
struct Lane {
    stream: Stream,
    pes: PesData,
    counter: Option<u8>,
    content: Content,
    table: Table,
    /// The data of the stream, without the bytes of the transport.
    bytes: u64,
    scrambled: bool,
}

impl Lane {
    fn new(stream: Stream) -> Self {
        let codec = stream.codec;
        let content = match codec {
            CodecId::AVC | CodecId::HEVC | CodecId::MPEG2 | CodecId::VC1 => {
                Content::Video(Box::new(Video::new(codec)))
            }
            CodecId::PGS | CodecId::DVBSub => Content::Images(Images {
                segments: codec == CodecId::PGS,
                ..Images::default()
            }),
            _ if stream.framing == Framing::Pes => Content::Whole(Whole {
                codec,
                open: None,
                head: Vec::new(),
                format: None,
            }),
            _ => Content::Audio(Audio::new(stream.framing, codec)),
        };
        Self {
            pes: PesData::new(stream.part, false),
            stream,
            counter: None,
            content,
            table: Table::default(),
            bytes: 0,
            scrambled: false,
        }
    }

    fn take(&mut self, packet: &Packet<'_>, packet_at: u64, clock: &mut Clock) {
        if packet.scrambled {
            self.scrambled = true;
            return;
        }
        let expected = self.counter.map(|c| (c + 1) & 15);
        self.counter = Some(packet.counter);
        if expected.is_some_and(|c| c != packet.counter) && !packet.discontinuity {
            match &mut self.content {
                Content::Audio(audio) => audio.lost(&mut self.table),
                Content::Images(images) => images.lost(),
                Content::Video(_) | Content::Whole(_) => {}
            }
        }
        let (skip, data, header) = self.pes.take(packet);
        let at = packet_at + skip as u64;
        self.bytes += data.len() as u64;
        if let Content::Images(images) = &mut self.content {
            let time = header.and_then(|h| h.pts).and_then(|pts| clock.look(pts));
            images.take(data, at, time, header.is_some());
            return;
        }
        let start = header.map(|h| stamp(&h, packet_at, clock));
        match &mut self.content {
            Content::Video(video) => {
                if let Some(stamp) = start {
                    video.stamp(stamp);
                }
                video.take(data, at);
                for entry in video.out.drain(..) {
                    self.table.push(&entry);
                }
            }
            Content::Audio(audio) => audio.take(data, at, start.flatten(), &mut self.table),
            Content::Whole(whole) => whole.take(data, at, start, &mut self.table),
            Content::Images(_) => {}
        }
    }

    fn finish(&mut self) {
        match &mut self.content {
            Content::Video(video) => {
                video.finish();
                for entry in video.out.drain(..) {
                    self.table.push(&entry);
                }
                drop_undecodable(&mut self.table.rows);
            }
            Content::Audio(audio) => audio.cut(true, &mut self.table),
            Content::Whole(whole) => whole.close(&mut self.table),
            Content::Images(images) => images.close(),
        }
    }
}

fn stamp(header: &PesHeader, offset: u64, clock: &mut Clock) -> Option<Stamp> {
    let pts = header.pts?;
    let dts = header.dts.unwrap_or(pts);
    let delay = stamp_distance(dts, pts);
    Some(Stamp {
        offset,
        dts: clock.time(dts, offset),
        // A damaged one shows the picture when it is decoded.
        delay: if (0..=MAX_DELAY).contains(&delay) {
            delay as u32
        } else {
            0
        },
    })
}

/// The pictures between the first entry point and the first one shown after it
/// can need pictures from before the start of the file.
fn drop_undecodable(rows: &mut Vec<Row>) {
    let Some(entry) = rows.first().map(|row| row.pts()) else {
        return;
    };
    let marked = rows
        .iter()
        .take(64)
        .any(|row| row.delay & NEEDS_EARLIER != 0);
    let early = rows[1..].iter().take_while(|row| row.pts() < entry).count();
    let mut i = 0;
    rows.retain(|row| {
        let lead = (1..=early).contains(&i);
        i += 1;
        !lead || marked && row.delay & NEEDS_EARLIER == 0
    });
}

/// What the entry of a program map says, with ffmpeg's number for the stream.
fn streams(map: &ProgramMap, stride: usize) -> Vec<Stream> {
    use CodecId as C;
    let blu_ray = map.blu_ray || stride == 192;
    let mut out = Vec::new();
    let mut index = 0;
    for entry in &map.streams {
        let mut add = |codec, framing, part, container_index| {
            out.push(Stream {
                pid: entry.pid,
                part,
                container_index,
                codec,
                framing,
                language: language(entry),
                hearing_impaired: hearing_impaired(entry),
                dovi: dolby_vision(entry),
            });
        };
        let true_hd = blu_ray && entry.kind == 0x83;
        if true_hd {
            add(C::TrueHD, Framing::Pes, Part::Except(0x76), index);
        } else if let Some((codec, framing)) = codec_of(entry, blu_ray) {
            add(codec, framing, Part::All, index);
        }
        index += 1;
        if true_hd {
            add(C::AC3, Framing::Ac3, Part::Only(0x76), index);
            // ffmpeg gives it a number only when the program says it is Blu-ray.
            index += i64::from(map.blu_ray);
        }
    }
    out
}

fn codec_of(entry: &StreamEntry, blu_ray: bool) -> Option<(CodecId, Framing)> {
    use CodecId as C;
    // The enhancement layer of a Dolby Vision disc is no picture of its own.
    if blu_ray && entry.kind == 0x24 && entry.pid == 0x1015 {
        return None;
    }
    let private = || {
        let has = |tag| entry.descriptor(tag).is_some();
        match entry.registration() {
            Some(b"AC-3") => return Some((C::AC3, Framing::Ac3)),
            Some(b"EAC3") => return Some((C::EAC3, Framing::Ac3)),
            Some(b"HEVC") => return Some((C::HEVC, Framing::Pes)),
            Some(b"VC-1") => return Some((C::VC1, Framing::Pes)),
            Some(b"DTS1" | b"DTS2" | b"DTS3") => return Some((C::DTS, Framing::Dts)),
            _ => {}
        }
        match () {
            () if has(0x6a) => Some((C::AC3, Framing::Ac3)),
            () if has(0x7a) => Some((C::EAC3, Framing::Ac3)),
            () if has(0x7b) => Some((C::DTS, Framing::Dts)),
            () if has(0x59) => Some((C::DVBSub, Framing::Pes)),
            () => None,
        }
    };
    Some(match entry.kind {
        0x01 | 0x02 => (C::MPEG2, Framing::Pes),
        0x03 | 0x04 => (C::MP2, Framing::Mpeg),
        0x0f => (C::AAC, Framing::Adts),
        0x11 => (C::AACLatm, Framing::Latm),
        0x1b => (C::AVC, Framing::Pes),
        0x24 => (C::HEVC, Framing::Pes),
        0xea => (C::VC1, Framing::Pes),
        0x80 if blu_ray => (C::PCM, Framing::Pes),
        0x81 => (C::AC3, Framing::Ac3),
        0x84 | 0x87 | 0xa1 => (C::EAC3, Framing::Ac3),
        0x82 | 0x85 | 0x86 if blu_ray => (C::DTS, Framing::Dts),
        0x8a => (C::DTS, Framing::Dts),
        0x90 if blu_ray => (C::PGS, Framing::Pes),
        _ => return private(),
    })
}

/// The first language of a stream, in three letters.
fn language(entry: &StreamEntry) -> Vec<u8> {
    let named = [0x0a, 0x59, 0x56].into_iter();
    let mut named = named.filter_map(|tag| entry.descriptor(tag)?.get(..3));
    let code = named.next().unwrap_or(b"und");
    match code.iter().all(u8::is_ascii_alphabetic) {
        true => code.to_ascii_lowercase(),
        false => b"und".to_vec(),
    }
}

fn hearing_impaired(entry: &StreamEntry) -> bool {
    let kind = |tag| entry.descriptor(tag).and_then(|d| d.get(3)).copied();
    kind(0x0a) == Some(2) || matches!(kind(0x59), Some(0x20..=0x25))
}

fn dolby_vision(entry: &StreamEntry) -> Option<media::DoviConfig> {
    let record = entry.descriptor(0xb0)?;
    // Without a base layer the byte after the flags names another stream.
    (record.get(3)? & 1 == 1).then(|| media::DoviConfig::parse(record))?
}

/// The tables of a whole file.
#[derive(Debug)]
pub struct Scanned {
    pub tracks: Vec<Track>,
    /// The file is damaged in more places than are kept: its end is missing.
    pub cut_short: bool,
}

/// The state of a scan between two reads.
#[derive(Debug)]
pub struct Scanner {
    size: u64,
    layout: TsLayout,
    lanes: Vec<Lane>,
    /// The lanes of each PID.
    by_pid: HashMap<u16, Vec<usize>>,
    clock: Clock,
    pos: u64,
    /// `pos` is at a packet.
    synced: bool,
    done: bool,
    max_frames: usize,
}

impl Scanner {
    /// Finds the packets and the program of a file whose first bytes are `head`.
    pub fn open(counters: &ReadCounters, file: &dyn File, head: &[u8]) -> Result<Self> {
        let (stride, first) = identify(head).ok_or_else(|| ERR_NO_STREAMS.clone())?;
        let size = file.size().max(0) as u64;
        let (tables, seen) = read_tables(counters, file, size, stride, first as u64)?;
        let (map_pid, map) =
            choose(&tables, &seen, stride).ok_or_else(|| ERR_NO_STREAMS.clone())?;
        let lanes: Vec<_> = streams(map, stride).into_iter().map(Lane::new).collect();
        let mut by_pid: HashMap<u16, Vec<usize>> = HashMap::new();
        for (i, lane) in lanes.iter().enumerate() {
            by_pid.entry(lane.stream.pid).or_default().push(i);
        }
        Ok(Self {
            size,
            layout: TsLayout {
                stride: stride as u16,
                program: (map.number, map_pid),
                others: tables.programs.len() > 1,
                ..TsLayout::default()
            },
            lanes,
            by_pid,
            clock: Clock::default(),
            pos: first as u64,
            synced: false,
            done: false,
            max_frames: media::max_frame_count(size) as usize,
        })
    }

    /// Reads on to the end of the file. After an error it can go on.
    pub fn run(&mut self, counters: &ReadCounters, file: &dyn File) -> Result<()> {
        while !self.done && self.pos < self.size {
            let data = counters.read_at(file, self.pos, READ, false, 0)?;
            let at_end = self.pos + data.len() as u64 >= self.size || (data.len() as u64) < READ;
            let used = self.take(&data, at_end);
            if self.lanes.iter().map(|l| l.table.rows.len()).sum::<usize>() > self.max_frames {
                return Err(ERR_TOO_MANY_FRAMES.clone());
            }
            self.done |= at_end || used == 0;
            self.pos += used as u64;
        }
        self.done = true;
        Ok(())
    }

    /// Takes the packets in `data`, the bytes from `pos` on, and returns the
    /// number of bytes that are done with.
    fn take(&mut self, data: &[u8], at_end: bool) -> usize {
        let stride = usize::from(self.layout.stride);
        let mut i = 0;
        while i + PACKET <= data.len() {
            if self.synced && data[i] != 0x47 {
                // One damaged packet, or the packets are somewhere else.
                let next = (1..=2).all(|n| data.get(i + n * stride).is_none_or(|&b| b == 0x47));
                if next && (at_end || i + 2 * stride < data.len()) {
                    i += stride;
                    continue;
                }
                if i + 2 * stride >= data.len() && !at_end {
                    return i;
                }
                self.synced = false;
                if let Some(run) = self.layout.runs.last_mut() {
                    run.end = self.pos + i as u64;
                }
            }
            if !self.synced {
                let Some(found) = resync(data, i, stride, at_end) else {
                    return data.len().saturating_sub(5 * stride).max(i + 1);
                };
                if self.layout.runs.len() >= MAX_RUNS {
                    self.done = true;
                    return found;
                }
                i = found;
                self.synced = true;
                self.layout.runs.push(Run {
                    start: self.pos + i as u64,
                    end: u64::MAX >> 1,
                });
                continue;
            }
            if let Some(packet) = Packet::parse(&data[i..i + PACKET]) {
                if let Some(lanes) = self.by_pid.get(&packet.pid) {
                    for &lane in lanes {
                        self.lanes[lane].take(&packet, self.pos + i as u64, &mut self.clock);
                    }
                }
            }
            i += stride;
        }
        // The bytes between two packets can be in the next read.
        i
    }

    /// The tables of the whole file.
    pub fn finish(mut self) -> Result<Scanned> {
        if let Some(run) = self.layout.runs.last_mut() {
            run.end = run.end.min(self.size);
        }
        let mut lanes = std::mem::take(&mut self.lanes);
        lanes.iter_mut().for_each(Lane::finish);
        let (kept, empty): (Vec<_>, Vec<_>) =
            lanes.into_iter().partition(|lane| match &lane.content {
                Content::Images(images) => !images.blocks.is_empty(),
                _ => !lane.table.rows.is_empty(),
            });
        let is_video = |lane: &Lane| matches!(lane.content, Content::Video(_));
        // A film whose picture is encrypted is not one with sound only.
        let mut locked = empty.iter().filter(|lane| lane.scrambled);
        let has_video = kept.iter().any(is_video);
        if !has_video && locked.any(|lane| kept.is_empty() || is_video(lane)) {
            return Err(media::ERR_PROTECTED.clone());
        }
        let timed = |lane: &&Lane| !matches!(lane.content, Content::Images(_));
        let av = || kept.iter().filter(timed);
        let first = av().filter_map(|l| Some(l.table.rows.first()?.dts)).min();
        let Some(first) = first else {
            return Err(ERR_NO_STREAMS.clone());
        };
        let last = av().filter_map(|l| Some(l.table.rows.last()?.dts)).max();
        let last = last.unwrap_or(first).max(first);
        let layout = &mut self.layout;
        layout.zero = first - first.rem_euclid(90);
        layout.last = last;
        layout.clocks = std::mem::take(&mut self.clock.starts);
        if media::duration_exceeded((last - layout.zero) as u64, TIMESCALE) {
            return Err(ERR_TOO_LONG.clone());
        }
        let layout = Arc::new(std::mem::take(layout));
        let mut counts = [0u32; media::MEDIA_TYPE_COUNT];
        let mut tracks: Vec<_> = kept
            .into_iter()
            .map(|lane| {
                let mut track = lane.into_track(&layout);
                let count = &mut counts[track.media_info.media_type.0 as usize];
                track.index = *count;
                *count += 1;
                track
            })
            .collect();
        set_durations(&mut tracks);
        Ok(Scanned {
            tracks,
            cut_short: layout.runs.len() >= MAX_RUNS,
        })
    }
}

/// [`media::start_at_first_video_frame`]. A frame's range in the file is larger
/// than the frame, so the bytes that go with the frames are counted here.
pub fn start_at_first_video_frame(tracks: &mut [Track]) {
    let before: Vec<_> = tracks
        .iter()
        .map(|t| (t.frames.len() as u64, t.total_frames_size))
        .collect();
    media::start_at_first_video_frame(tracks);
    for (track, (count, bytes)) in tracks.iter_mut().zip(before) {
        track.total_frames_size = media::mul_div(
            bytes,
            track.frames.len() as u32,
            0,
            u32::try_from(count).unwrap_or(u32::MAX).max(1),
        );
    }
    set_durations(tracks);
}

/// The length of the file is in every track, as in the other containers.
fn set_durations(tracks: &mut [Track]) {
    let end = tracks
        .iter()
        .map(|t| t.first_frame_time_offset + t.total_frames_duration)
        .max()
        .unwrap_or(0);
    for track in tracks {
        let info = &mut track.media_info;
        info.duration = end;
        info.full_duration = end;
        info.duration_millis = media::frame_ticks(media::rescale_time(end, TIMESCALE, 1000));
    }
}

impl Lane {
    fn into_track(self, layout: &Arc<TsLayout>) -> Track {
        let stream = self.stream;
        let mut track = Track {
            container_index: stream.container_index,
            hearing_impaired: stream.hearing_impaired,
            ..Track::default()
        };
        let info = &mut track.media_info;
        *info = MediaInfo {
            codec_id: stream.codec,
            // Two tracks can share a PID.
            track_id: stream.container_index as u32 + 1,
            timescale: TIMESCALE,
            frames_timescale: TIMESCALE,
            packing: media::Packing::Ts(TsPacking {
                layout: layout.clone(),
                pid: stream.pid,
                part: stream.part,
                units: match stream.codec {
                    CodecId::AVC => Units::Avc,
                    CodecId::HEVC => Units::Hevc,
                    _ => Units::Raw,
                },
            }),
            ..MediaInfo::default()
        };
        let language = ByteString(stream.language);
        info.tags.language = crate::mkv::language_id(language.as_bytes());
        info.tags.label = match language.as_bytes() {
            b"eng" => "English".into(),
            _ => language.clone(),
        };
        info.tags.lang_str = language;
        let (step, step_ns) = self.table.usual_step();
        let audio = |info: &mut MediaInfo, format: Option<Format>| {
            info.media_type = MediaType::Audio;
            let format = format.unwrap_or_else(|| Format {
                codec: info.codec_id,
                info: media::AudioInfo {
                    sample_rate: 48000,
                    channels: 2,
                    ..Default::default()
                },
                ..Format::default()
            });
            info.codec_id = format.codec;
            info.extra_data = format.extra_data;
            info.bitrate = format.bitrate;
            info.audio = Some(Box::new(format.info));
        };
        match self.content {
            Content::Video(video) => {
                info.media_type = MediaType::Video;
                info.min_frame_duration = step;
                info.frame_duration_ns = step_ns;
                let config = video.config().cloned().unwrap_or_default();
                let mut picture = config.info();
                picture.dovi = stream.dovi;
                info.extra_data = config.extra_data;
                info.format = match info.codec_id {
                    CodecId::AVC => FORMAT_AVC1,
                    CodecId::HEVC if picture.needs_dovi_decoder() => FORMAT_DVH1,
                    CodecId::HEVC => FORMAT_HVC1,
                    _ => 0,
                };
                info.video = Some(Box::new(picture));
            }
            Content::Audio(found) => audio(info, found.format),
            Content::Whole(found) => audio(info, found.format),
            Content::Images(images) => {
                info.media_type = MediaType::Subtitle;
                let ms = |time: i64| (time - layout.zero).max(0) as u64 / 90;
                let blocks = images.blocks.iter().map(|b| SubtitleBlock {
                    offset: b.offset,
                    size: (b.end - b.offset) as u32,
                    start_ms: media::frame_ticks(ms(b.time)),
                    duration_ms: 0,
                });
                track.subtitle_blocks = blocks.collect();
                track.subtitle_truncated = images.truncated;
                return track;
            }
        }
        if info.media_type == MediaType::Audio {
            info.format = match info.codec_id {
                CodecId::AAC | CodecId::MP3 | CodecId::DTS => FORMAT_MP4A,
                CodecId::AC3 => FORMAT_AC3,
                CodecId::EAC3 => FORMAT_EAC3,
                _ => 0,
            };
        }
        let (frames, first, total) = self.table.frames(layout.zero, step);
        track.frame_count = frames.len() as u32;
        track.key_frame_count = frames.iter().filter(|f| f.key_frame != 0).count() as u32;
        track.first_frame_time_offset = first;
        track.total_frames_duration = total;
        track.total_frames_size = self.bytes;
        track.frames = frames;
        track
    }
}

/// Reads the start of the file until every program has its map, and the picture
/// of one of them came by. Returns the tables and the PIDs with data.
fn read_tables(
    counters: &ReadCounters,
    file: &dyn File,
    size: u64,
    stride: usize,
    first: u64,
) -> Result<(Tables, Vec<bool>)> {
    let mut tables = Tables::default();
    let mut seen = vec![false; 1 << 13];
    let mut starts = HashMap::new();
    let mut pos = first;
    let end = size.min(first + TABLES_WITHIN);
    while pos < end {
        let data = counters.read_at(file, pos, READ / 16, false, 0)?;
        let mut i = 0;
        while i + PACKET <= data.len() {
            if data[i] != 0x47 {
                match resync(&data, i + 1, stride, true) {
                    Some(at) => i = at,
                    None => i = data.len(),
                }
                continue;
            }
            if let Some(packet) = Packet::parse(&data[i..i + PACKET]) {
                tables.take(packet.pid, packet.payload, packet.unit_start);
                seen[usize::from(packet.pid)] |= !packet.scrambled;
                if let Some(header) = PesHeader::parse(packet.payload)
                    .filter(|_| packet.unit_start && !packet.scrambled)
                {
                    let data = packet.payload.get(header.len..).unwrap_or_default();
                    if let Some(first) = data.first_chunk::<2>() {
                        starts.entry(packet.pid).or_insert(*first);
                    }
                }
            }
            i += stride;
        }
        let picture = tables
            .maps
            .values()
            .any(|map| has_picture(map, &seen, stride));
        if i == 0 || tables.complete() && (tables.programs.len() == 1 || picture) {
            break;
        }
        pos += i as u64;
    }
    // Some writers put AAC into a private stream and do not say what it is.
    let maps = tables.maps.values_mut();
    for entry in maps.flat_map(|map| &mut map.streams) {
        let plain = entry.kind == 6 && codec_of(entry, false).is_none();
        if let (true, Some([0xff, 0xf0 | 0xf1 | 0xf8 | 0xf9])) = (plain, starts.get(&entry.pid)) {
            entry.kind = 0x0f;
        }
    }
    Ok((tables, seen))
}

fn is_picture(codec: CodecId) -> bool {
    matches!(
        codec,
        CodecId::AVC | CodecId::HEVC | CodecId::MPEG2 | CodecId::VC1
    )
}

fn has_picture(map: &ProgramMap, seen: &[bool], stride: usize) -> bool {
    let streams = streams(map, stride);
    let mut pictures = streams.iter().filter(|s| is_picture(s.codec));
    pictures.any(|s| seen[usize::from(s.pid)])
}

/// The program that is served, with the PID of its map: the first one with a
/// picture that has data, or else the best there is.
fn choose<'a>(tables: &'a Tables, seen: &[bool], stride: usize) -> Option<(u16, &'a ProgramMap)> {
    let maps = tables
        .programs
        .iter()
        .filter_map(|(number, pid)| Some((*pid, tables.maps.get(number)?)));
    let rank = |map: &ProgramMap| {
        let streams = streams(map, stride);
        if has_picture(map, seen, stride) {
            0
        } else if streams.iter().any(|s| is_picture(s.codec)) {
            1
        } else if streams.is_empty() {
            3
        } else {
            2
        }
    };
    maps.min_by_key(|(_, map)| rank(map))
        .filter(|(_, map)| rank(map) < 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream that says it is sound, and has no frame of it.
    #[test]
    fn sound_without_a_frame_takes_no_memory() {
        let mut audio = Audio::new(Framing::Adts, CodecId::AAC);
        let mut table = Table::default();
        for offset in 0..10_000 {
            let stamp = Stamp {
                offset,
                dts: offset as i64,
                delay: 0,
            };
            audio.take(&[0; 100], offset * 188, Some(stamp), &mut table);
        }
        assert!(table.rows.is_empty());
        assert!(audio.stamps.len() < 10 && audio.places.len() < 10);
        assert!(audio.buf.len() < 1000);
    }
}
