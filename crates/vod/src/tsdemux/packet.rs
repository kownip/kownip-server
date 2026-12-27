//! Packets, and the headers of the packetized elementary streams in them.

/// The bytes of a packet from its sync byte on.
pub(super) const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// The distances between two sync bytes: plain, with Reed-Solomon bytes after
/// each packet, and with the 4-byte arrival time of Blu-ray before each.
const STRIDES: [usize; 3] = [188, 192, 204];
/// The sync bytes in a row that make a stream.
const SYNC_RUN: usize = 5;

/// Whether `data` has a packet at `at` and at the places after it, as far as
/// `data` goes (`least` of them must be in it).
fn synced(data: &[u8], at: usize, stride: usize, least: usize) -> bool {
    let mut seen = 0;
    for i in 0..SYNC_RUN {
        match data.get(at + i * stride) {
            Some(&SYNC) => seen += 1,
            Some(_) => return false,
            None => break,
        }
    }
    seen >= least
}

/// The distance between the packets of a transport stream and where its first
/// one starts, from the head of a file. A cut file can start inside a packet.
pub fn identify(head: &[u8]) -> Option<(usize, usize)> {
    // Three packets in a file of three; five in any longer one.
    let least = if head.len() >= SYNC_RUN * STRIDES[2] + STRIDES[2] {
        SYNC_RUN
    } else {
        3
    };
    (0..STRIDES[2]).find_map(|at| {
        STRIDES
            .into_iter()
            .find(|&stride| synced(head, at, stride, least))
            .map(|stride| (stride, at))
    })
}

/// The next place in `data` from `from` on where packets start again. Near the
/// end of the file fewer sync bytes are there to look at.
pub(super) fn resync(data: &[u8], from: usize, stride: usize, at_end: bool) -> Option<usize> {
    let whole = SYNC_RUN * stride;
    (from..data.len()).find(|&at| {
        data[at] == SYNC && (at_end || at + whole <= data.len()) && synced(data, at, stride, 1)
    })
}

/// One packet with payload.
#[derive(Clone, Copy, Debug)]
pub(super) struct Packet<'a> {
    pub pid: u16,
    /// A PES packet or a section starts in the payload.
    pub unit_start: bool,
    pub scrambled: bool,
    pub counter: u8,
    /// The stream says that its counter or clock jumps here.
    pub discontinuity: bool,
    pub payload: &'a [u8],
    /// Where the payload starts in the packet.
    pub at: usize,
}

impl<'a> Packet<'a> {
    /// `data` starts at the sync byte. It can be cut (the end of a frame's
    /// range), and the payload is then what is there.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let data = &data[..data.len().min(PACKET)];
        let head = data.first_chunk::<4>()?;
        // A receiver marks the packets it could not repair.
        if head[0] != SYNC || head[1] & 0x80 != 0 || head[3] & 0x10 == 0 {
            return None;
        }
        let (mut at, mut discontinuity) = (4, false);
        if head[3] & 0x20 != 0 {
            let len = usize::from(*data.get(4)?);
            discontinuity = len > 0 && data.get(5).is_some_and(|flags| flags & 0x80 != 0);
            at = 5 + len;
        }
        Some(Self {
            pid: u16::from_be_bytes([head[1] & 0x1f, head[2]]),
            unit_start: head[1] & 0x40 != 0,
            scrambled: head[3] & 0xc0 != 0,
            counter: head[3] & 15,
            discontinuity,
            payload: data.get(at..).unwrap_or(&[]),
            at,
        })
    }
}

/// The start of a PES packet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PesHeader {
    /// The bytes before the data.
    pub len: usize,
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    /// `stream_id_extension`: which of the streams of one PID this is.
    pub extension: Option<u8>,
}

/// Where the 5 bytes of a time stamp are in a PES header: the PTS, then the DTS.
pub(super) const PTS_AT: usize = 9;
pub(super) const DTS_AT: usize = 14;

/// The 33 bits of a time stamp.
pub(super) fn read_stamp(b: &[u8; 5]) -> u64 {
    u64::from(b[0] >> 1 & 7) << 30
        | u64::from(b[1]) << 22
        | u64::from(b[2] >> 1) << 15
        | u64::from(b[3]) << 7
        | u64::from(b[4] >> 1)
}

/// Puts `stamp` in place of another one; the marker bits stay.
pub(super) fn write_stamp(b: &mut [u8; 5], stamp: u64) {
    b[0] = b[0] & 0xf1 | (stamp >> 29) as u8 & 0x0e;
    b[1] = (stamp >> 22) as u8;
    b[2] = b[2] & 1 | (stamp >> 14) as u8 & 0xfe;
    b[3] = (stamp >> 7) as u8;
    b[4] = b[4] & 1 | (stamp << 1) as u8;
}

impl PesHeader {
    /// `None` for a payload that starts no PES packet with data of a stream.
    pub fn parse(payload: &[u8]) -> Option<Self> {
        let head = payload.first_chunk::<9>()?;
        // The other stream ids (padding, tables) have no such header.
        let has_header = matches!(head[3], 0xbd | 0xc0..=0xef | 0xfd);
        if head[..3] != [0, 0, 1] || !has_header || head[6] & 0xc0 != 0x80 {
            return None;
        }
        let flags = head[7];
        let end = 9 + usize::from(head[8]);
        let fields = &payload[..end.min(payload.len())];
        let stamp = |at: usize| {
            let bytes = fields.get(at..at + 5)?;
            bytes.first_chunk().map(read_stamp)
        };
        let pts = (flags & 0x80 != 0).then(|| stamp(PTS_AT)).flatten();
        let dts = (flags & 0xc0 == 0xc0).then(|| stamp(DTS_AT)).flatten();
        Some(Self {
            len: end,
            pts,
            dts,
            extension: stream_id_extension(flags, fields),
        })
    }
}

fn stream_id_extension(flags: u8, fields: &[u8]) -> Option<u8> {
    if flags & 1 == 0 {
        return None;
    }
    let sizes = [
        (0x80, 5),
        (0x40, 5),
        (0x20, 6),
        (0x10, 3),
        (0x08, 1),
        (0x04, 1),
        (0x02, 2),
    ];
    let present = sizes.iter().filter(|(flag, _)| flags & flag != 0);
    let mut at = 9 + present.map(|(_, size)| size).sum::<usize>();
    let more = *fields.get(at)?;
    at += 1;
    if more & 0x80 != 0 {
        at += 16;
    }
    if more & 0x40 != 0 {
        at += 1 + usize::from(*fields.get(at)?);
    }
    for flag in [0x20, 0x10] {
        if more & flag != 0 {
            at += 2;
        }
    }
    if more & 1 == 0 {
        return None;
    }
    let id = *fields.get(at + 1)?;
    (id & 0x80 == 0).then_some(id)
}

/// Which PES packets of a PID belong to a stream. A Blu-ray TrueHD stream has
/// the AC-3 stream for older receivers in the same PID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    All,
    Only(u8),
    Except(u8),
}

impl Part {
    fn has(self, extension: Option<u8>) -> bool {
        match self {
            Part::All => true,
            Part::Only(id) => extension == Some(id),
            Part::Except(id) => extension != Some(id),
        }
    }
}

/// Takes the data of one stream out of the packets of its PID. The scan and the
/// reader of a frame both use it, so they see the same bytes.
#[derive(Debug)]
pub(super) struct PesData {
    part: Part,
    /// The PES packet at hand is one of the stream's.
    wanted: bool,
    /// The bytes of its header still to come.
    header_left: usize,
}

impl PesData {
    /// `inside`: the first packet continues a PES packet of the stream.
    pub fn new(part: Part, inside: bool) -> Self {
        Self {
            part,
            wanted: inside,
            header_left: 0,
        }
    }

    /// The data in `packet` and where it starts in it, and the header of the PES
    /// packet that starts there.
    pub fn take<'a>(&mut self, packet: &Packet<'a>) -> (usize, &'a [u8], Option<PesHeader>) {
        let mut header = None;
        if packet.unit_start {
            header = PesHeader::parse(packet.payload).filter(|h| self.part.has(h.extension));
            self.wanted = header.is_some();
            self.header_left = header.map_or(0, |h| h.len);
        }
        if !self.wanted {
            return (packet.at, &[], None);
        }
        let skip = self.header_left.min(packet.payload.len());
        self.header_left -= skip;
        (packet.at + skip, &packet.payload[skip..], header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_keep_their_33_bits() {
        for stamp in [0, 1, 0x1_2345_6789, (1 << 33) - 1] {
            let mut b = [0x31, 0xff, 0x01, 0xaa, 0x01];
            write_stamp(&mut b, stamp);
            assert_eq!(read_stamp(&b), stamp);
            assert_eq!((b[0] & 0xf1, b[2] & 1, b[4] & 1), (0x31, 1, 1));
        }
    }

    #[test]
    fn the_stride_comes_from_the_sync_bytes() {
        for (stride, lead) in [(188, 0), (192, 4), (204, 0), (188, 77)] {
            let mut data = vec![0u8; lead + stride * 8];
            for i in 0..8 {
                data[lead + i * stride] = SYNC;
            }
            assert_eq!(identify(&data), Some((stride, lead)));
        }
        assert_eq!(identify(&[0; 4096]), None);
        assert_eq!(identify(&[]), None);
    }
}
