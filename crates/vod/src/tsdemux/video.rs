//! Finds the pictures of a video stream: where each one starts, which are key
//! frames, and the decoder configuration.
use super::scan::{Entry, Stamp};
use crate::{
    codec::{self, AvcSps, BitReader, BitWriter},
    media::{CodecId, VideoInfo},
};

/// The bytes kept of a parameter set.
const MAX_SET: usize = 4096;
/// The bytes kept of an SEI message, for its recovery point.
const MAX_SEI: usize = 256;
/// Enough of a slice for the fields up to its picture structure.
const SLICE_HEAD: usize = 40;
/// The parameter sets of one kind that a configuration can have.
const MAX_SETS: usize = 16;

/// One field of a picture, for joining the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Field {
    bottom: bool,
    /// The same in both fields of a frame.
    picture: u32,
}

/// A coded picture: a frame, or one field until the second one joins it.
#[derive(Clone, Debug, Default)]
struct Picture {
    offset: u64,
    end: u64,
    stamp: Option<Stamp>,
    /// A slice of it was seen: the next header belongs to the next picture.
    coded: bool,
    /// The stream can be entered here.
    entry: bool,
    /// Every slice so far is intra, and there are parameter sets: recordings
    /// often have nothing else that marks an entry point.
    intra: bool,
    headers: bool,
    /// It needs pictures from before the entry point it follows.
    skipped_after_entry: bool,
    field: Option<Field>,
    joined: bool,
}

/// The unit (NAL unit, or start code segment) at hand.
#[derive(Debug, Default)]
struct Unit {
    /// Where its start code is, and where the unit before it ends.
    offset: u64,
    end: u64,
    stamp: Option<Stamp>,
    buf: Vec<u8>,
    done: bool,
}

#[derive(Debug)]
pub(super) struct Video {
    codec: CodecId,
    zeros: usize,
    /// Behind the last byte of the packet before.
    tail: u64,
    /// The stamp of the PES packet at hand, and where the packet is whose stamp
    /// a picture took last.
    stamp: Option<Stamp>,
    taken: Option<u64>,
    unit: Option<Unit>,
    picture: Option<Picture>,
    held: Option<Picture>,
    sets: [Vec<Vec<u8>>; 3],
    sps: Option<AvcSps>,
    config: Option<Config>,
    pub out: Vec<Entry>,
}

/// What the sample entry of the track says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Config {
    pub extra_data: Vec<u8>,
    pub width: u16,
    pub height: u16,
}

impl Video {
    pub fn new(codec: CodecId) -> Self {
        Self {
            codec,
            zeros: 0,
            tail: 0,
            stamp: None,
            taken: None,
            unit: None,
            picture: None,
            held: None,
            sets: Default::default(),
            sps: None,
            config: None,
            out: Vec::new(),
        }
    }

    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    /// A PES packet starts.
    pub fn stamp(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
    }

    /// The bytes `data` of the stream, which are at `at` in the file.
    pub fn take(&mut self, data: &[u8], at: u64) {
        let mut from = 0;
        let mut i = 0;
        while i < data.len() {
            match data[i] {
                0 => self.zeros += 1,
                1 if self.zeros >= 2 => {
                    // The start code can begin in the packet before.
                    let (offset, end, upto) = if i > 2 {
                        (at + i as u64 - 2, at + i as u64 - 2, i - 2)
                    } else if i == 2 {
                        (at, self.tail, 0)
                    } else {
                        let start = self.tail.saturating_sub(2 - i as u64);
                        (start, start, 0)
                    };
                    self.capture(&data[from.min(upto)..upto]);
                    self.close_unit();
                    self.unit = Some(Unit {
                        offset,
                        end,
                        stamp: self.stamp,
                        ..Unit::default()
                    });
                    from = i + 1;
                    self.zeros = 0;
                }
                _ => {
                    self.zeros = 0;
                    // A start code cannot have a byte over 1 in it.
                    while data.get(i + 2).is_some_and(|&b| b > 1) {
                        i += 2;
                    }
                }
            }
            i += 1;
        }
        self.capture(&data[from.min(data.len())..]);
        self.tail = at + data.len() as u64;
    }

    /// The stream ends.
    pub fn finish(&mut self) {
        self.close_unit();
        self.end_picture(self.tail);
        self.emit(None);
    }

    /// The bytes that are needed of a unit that starts like `buf`.
    fn needed(&self, buf: &[u8]) -> usize {
        match self.codec {
            CodecId::AVC => match buf.first().map(|b| b & 31) {
                None => 1,
                Some(1 | 5) => SLICE_HEAD,
                Some(6) => MAX_SEI,
                Some(7 | 8) => MAX_SET,
                Some(_) => 1,
            },
            CodecId::HEVC => match buf.first().map(|b| b >> 1 & 63) {
                None => 1,
                Some(0..=31) => 3,
                Some(32..=34) => MAX_SET,
                Some(_) => 2,
            },
            // The bytes from the start code's last one on.
            _ => 12,
        }
    }

    fn capture(&mut self, mut data: &[u8]) {
        while let Some(unit) = self.unit.as_ref().filter(|u| !u.done) {
            let room = self.needed(&unit.buf).saturating_sub(unit.buf.len());
            let (now, rest) = data.split_at(room.min(data.len()));
            if room > 0 && now.is_empty() {
                return;
            }
            data = rest;
            if let Some(unit) = &mut self.unit {
                unit.buf.extend_from_slice(now);
                unit.done = room == 0;
            }
            if room == 0 {
                self.read_unit();
            }
        }
    }

    fn close_unit(&mut self) {
        if let Some(unit) = self.unit.as_mut().filter(|u| !u.done) {
            unit.done = true;
            self.read_unit();
        }
        self.unit = None;
    }

    fn read_unit(&mut self) {
        let Some(unit) = self.unit.as_mut() else {
            return;
        };
        let buf = std::mem::take(&mut unit.buf);
        match self.codec {
            CodecId::AVC => self.read_avc(&buf),
            CodecId::HEVC => self.read_hevc(&buf),
            CodecId::VC1 => self.read_vc1(&buf),
            _ => self.read_mpeg2(&buf),
        }
    }

    /// A header that comes before the first slice of its picture.
    fn header(&mut self) -> &mut Picture {
        if self.picture.as_ref().is_some_and(|p| p.coded) {
            let end = self.unit.as_ref().map_or(self.tail, |u| u.end);
            self.end_picture(end);
        }
        if self.picture.is_none() {
            let (offset, stamp) = match &self.unit {
                Some(unit) => (unit.offset, unit.stamp),
                None => (self.tail, None),
            };
            // Only the first picture that starts in a PES packet has its stamp.
            let stamp = stamp.filter(|s| self.taken != Some(s.offset));
            if let Some(stamp) = stamp {
                self.taken = Some(stamp.offset);
            }
            self.picture = Some(Picture {
                offset,
                stamp,
                intra: true,
                ..Picture::default()
            });
        }
        self.picture.get_or_insert_default()
    }

    /// The first slice of a picture, when `first`, or another one.
    fn slice(&mut self, first: bool) -> &mut Picture {
        let picture = if first || self.picture.is_none() {
            self.header()
        } else {
            self.picture.get_or_insert_default()
        };
        picture.coded = true;
        picture
    }

    fn end_picture(&mut self, end: u64) {
        let Some(mut picture) = self.picture.take().filter(|p| p.coded) else {
            return;
        };
        picture.end = end;
        picture.entry |= picture.headers && picture.intra;
        if self.config.is_none() && picture.entry {
            self.config = self.build_config();
        }
        // Nothing before the first entry point can be decoded.
        if self.config.is_some() {
            self.emit(Some(picture));
        }
    }

    /// Lets the picture before go, or joins `next` to it as its second field.
    fn emit(&mut self, next: Option<Picture>) {
        if let (Some(held), Some(next)) = (&mut self.held, &next) {
            if let (Some(a), Some(b), false) = (held.field, next.field, held.joined) {
                if a.picture == b.picture && a.bottom != b.bottom {
                    held.end = next.end;
                    held.joined = true;
                    return;
                }
            }
        }
        if let Some(picture) = std::mem::replace(&mut self.held, next) {
            self.out.push(Entry {
                offset: picture.offset,
                end: picture.end,
                stamp: picture.stamp,
                key: picture.entry,
                needs_earlier: picture.skipped_after_entry,
            });
        }
    }

    fn keep_set(&mut self, kind: usize, set: &[u8]) {
        let end = set.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let (set, sets) = (&set[..end], &mut self.sets[kind]);
        if self.config.is_none() && sets.len() < MAX_SETS && !sets.iter().any(|s| s == set) {
            sets.push(set.to_vec());
        }
    }

    fn read_avc(&mut self, unit: &[u8]) {
        let Some(&head) = unit.first() else { return };
        match head & 31 {
            kind @ (1 | 5) => {
                let sps = self.sps.unwrap_or(AvcSps {
                    frame_num_bits: 4,
                    frame_mbs_only: true,
                    ..Default::default()
                });
                let data = codec::emulation_prevention_decode(&unit[1..]);
                let mut r = BitReader::new(&data);
                let first = r.get_ue() == 0;
                let slice_type = r.get_ue() % 5;
                r.skip_ue(); // pic_parameter_set_id
                if sps.separate_colour_plane {
                    r.skip(2);
                }
                let picture = r.get(i64::from(sps.frame_num_bits));
                let field = (!sps.frame_mbs_only && r.get_one() == 1).then(|| Field {
                    bottom: r.get_one() == 1,
                    picture,
                });
                let slice = self.slice(first);
                slice.intra &= matches!(slice_type, 2 | 4);
                if first {
                    slice.field = field;
                }
                slice.entry |= kind == 5;
            }
            2..=4 => {
                self.slice(false);
            }
            6 => {
                let recovery = has_recovery_point(&unit[1..]);
                let picture = self.header();
                if recovery {
                    picture.entry = true;
                }
            }
            kind @ (7 | 8) => {
                self.header();
                if kind == 7 {
                    let data = codec::emulation_prevention_decode(&unit[1..]);
                    if let Ok(sps) = codec::avc_parse_sps(trimmed(&data)) {
                        self.sps = Some(sps);
                        self.header().headers = true;
                    }
                }
                self.keep_set(usize::from(kind) - 7, unit);
            }
            9 | 14..=18 => {
                self.header();
            }
            _ => {}
        }
    }

    fn read_hevc(&mut self, unit: &[u8]) {
        let &[a, b, ..] = unit else { return };
        // An enhancement layer is not a picture of its own.
        if a & 1 != 0 || b >> 3 != 0 {
            return;
        }
        let kind = a >> 1 & 63;
        match kind {
            0..=31 => {
                let first = unit.get(2).is_some_and(|b| b & 0x80 != 0);
                let picture = self.slice(first);
                picture.entry |= (16..=23).contains(&kind);
                picture.skipped_after_entry |= matches!(kind, 8 | 9);
            }
            32..=34 => {
                self.header();
                self.keep_set(usize::from(kind) - 32, unit);
            }
            35 | 39 | 41..=44 | 48..=55 => {
                self.header();
            }
            _ => {}
        }
    }

    fn read_mpeg2(&mut self, unit: &[u8]) {
        match *unit {
            [0, a, b, ..] => {
                let reference = u32::from(a) << 2 | u32::from(b) >> 6;
                let picture = self.header();
                picture.entry = b >> 3 & 7 == 1;
                picture.field = Some(Field {
                    bottom: false,
                    picture: reference,
                });
            }
            [0xb5, a, _, c, ..] if a >> 4 == 8 => {
                if let Some(picture) = self.picture.as_mut().filter(|p| !p.coded) {
                    picture.field = match (picture.field, c & 3) {
                        (Some(field), structure @ (1 | 2)) => Some(Field {
                            bottom: structure == 2,
                            ..field
                        }),
                        _ => None,
                    };
                }
            }
            [0xb3, a, b, c, ..] => {
                self.header();
                if self.config.is_none() {
                    let width = u16::from(a) << 4 | u16::from(b) >> 4;
                    let height = u16::from(b & 15) << 8 | u16::from(c);
                    self.sets[0] = vec![[width.to_be_bytes(), height.to_be_bytes()].concat()];
                }
            }
            [0xb8, ..] => {
                self.header();
            }
            [1..=0xaf, ..] if self.picture.is_some() => {
                self.slice(false);
            }
            _ => {}
        }
    }

    fn read_vc1(&mut self, unit: &[u8]) {
        match unit.first() {
            Some(0x0f) => {
                self.header();
                // The advanced profile; the sizes count pairs of samples.
                let mut r = BitReader::new(&unit[1..]);
                r.skip(16);
                let (width, height) = ((r.get(12) + 1) * 2, (r.get(12) + 1) * 2);
                if self.config.is_none() && !r.eof {
                    let sizes = [(width as u16).to_be_bytes(), (height as u16).to_be_bytes()];
                    self.sets[0] = vec![sizes.concat()];
                }
            }
            Some(0x0e) => self.header().entry = true,
            Some(0x0d) => {
                self.slice(true);
            }
            _ => {}
        }
    }

    fn build_config(&self) -> Option<Config> {
        let sized = |extra_data, width: u32, height: u32| {
            let (width, height) = (u16::try_from(width).ok()?, u16::try_from(height).ok()?);
            (width > 0 && height > 0).then_some(Config {
                extra_data,
                width,
                height,
            })
        };
        let [first, second, _] = &self.sets;
        match self.codec {
            CodecId::AVC => {
                let sps = self.sps?;
                sized(avc_config(first, second)?, sps.width, sps.height)
            }
            CodecId::HEVC => {
                let data = codec::emulation_prevention_decode(second.first()?.get(2..)?);
                let sps = codec::hevc_parse_sps(trimmed(&data)).ok()?;
                sized(hevc_config(&self.sets, &data, &sps)?, sps.width, sps.height)
            }
            _ => match first.first()?[..] {
                [a, b, c, d] => sized(
                    Vec::new(),
                    u32::from(u16::from_be_bytes([a, b])),
                    u32::from(u16::from_be_bytes([c, d])),
                ),
                _ => None,
            },
        }
    }
}

/// A parameter set can have zeros after its last bit.
fn trimmed(data: &[u8]) -> &[u8] {
    &data[..data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1)]
}

/// Whether an SEI unit has a recovery point: the decoder can start here.
fn has_recovery_point(unit: &[u8]) -> bool {
    let data = codec::emulation_prevention_decode(unit);
    let mut rest = &data[..];
    let number = |rest: &mut &[u8]| {
        let mut n = 0usize;
        while let Some((&b, next)) = rest.split_first() {
            *rest = next;
            n += usize::from(b);
            if b != 0xff {
                return Some(n);
            }
        }
        None
    };
    while rest.len() > 2 {
        let (Some(kind), Some(size)) = (number(&mut rest), number(&mut rest)) else {
            return false;
        };
        if kind == 6 {
            return true;
        }
        rest = rest.get(size..).unwrap_or(&[]);
    }
    false
}

fn put_sets(out: &mut Vec<u8>, sets: &[Vec<u8>]) {
    for set in sets {
        out.extend_from_slice(&(set.len() as u16).to_be_bytes());
        out.extend_from_slice(set);
    }
}

fn avc_config(sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Option<Vec<u8>> {
    let &[_, profile, compatibility, level, ..] = &sps.first()?[..] else {
        return None;
    };
    if pps.is_empty() {
        return None;
    }
    let mut out = vec![1, profile, compatibility, level, 0xff];
    out.push(0xe0 | sps.len() as u8);
    put_sets(&mut out, sps);
    out.push(pps.len() as u8);
    put_sets(&mut out, pps);
    Some(out)
}

/// `data` is the first SPS behind its NAL header, `sps` what it says.
fn hevc_config(sets: &[Vec<Vec<u8>>; 3], data: &[u8], sps: &codec::HevcSps) -> Option<Vec<u8>> {
    if sets.iter().any(Vec::is_empty) {
        return None;
    }
    let mut out = vec![1];
    // The profile, tier and level stand in the SPS as they do here.
    out.extend_from_slice(data.get(1..13)?);
    let mut w = BitWriter::default();
    for (value, bits) in [
        (0xf000, 16), // no spatial segmentation
        (0xfc, 8),    // parallelism not known
        (0xfc | (sps.chroma_format_idc & 3), 8),
        (0xf8 | ((sps.bit_depth_luma - 8) & 7), 8),
        (0xf8 | ((sps.bit_depth_chroma - 8) & 7), 8),
        (0, 16), // the average frame rate is not known
        (0, 2),
        ((sps.max_sub_layers_minus1 + 1) & 7, 3),
        (u32::from(data[0] & 1), 1),
        (3, 2), // a NAL unit has 4 bytes for its length
        (3, 8),
    ] {
        w.put(value, bits);
    }
    out.extend_from_slice(&w.bytes);
    for (kind, units) in (32u8..).zip(sets) {
        out.push(0x80 | kind);
        out.extend_from_slice(&(units.len() as u16).to_be_bytes());
        put_sets(&mut out, units);
    }
    Some(out)
}

impl Config {
    pub fn info(&self) -> VideoInfo {
        VideoInfo {
            width: self.width,
            height: self.height,
            ..VideoInfo::default()
        }
    }
}
