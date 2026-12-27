//! Where the packets of a file are, and the way from a range of the file to the
//! frame in it.
use super::{
    clock::ClockStart,
    packet::{Packet, Part, PesData, PACKET},
};
use std::sync::Arc;

/// Packets that follow each other at the file's stride: from the sync byte at
/// `start` to `end`, where the next one is not a packet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub start: u64,
    pub end: u64,
}

/// What the scan of a file found out about it as a whole.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TsLayout {
    /// The distance between two packets.
    pub stride: u16,
    pub runs: Vec<Run>,
    pub clocks: Vec<ClockStart>,
    /// The number and the map PID of the program that is served.
    pub program: (u16, u16),
    /// The file has other programs.
    pub others: bool,
    /// The time of the tracks' tick 0 and the latest time of the file, on the
    /// line of [`Clock`](super::Clock). The first is a whole millisecond.
    pub zero: i64,
    pub last: i64,
}

impl TsLayout {
    /// Calls `each` with every packet that has bytes in `data`, the bytes of the
    /// file from `offset` on: the packet's place in the file, its first byte in
    /// `data`, and the bytes (a packet can be cut at both ends of `data`).
    pub(super) fn packets(&self, offset: u64, data: &[u8], mut each: impl FnMut(u64, &[u8])) {
        let stride = u64::from(self.stride).max(PACKET as u64);
        let data_end = offset + data.len() as u64;
        let first = self.runs.partition_point(|run| run.end <= offset);
        for run in &self.runs[first..] {
            if run.start >= data_end {
                break;
            }
            let skipped = offset.saturating_sub(run.start) / stride;
            let mut at = run.start + skipped * stride;
            while at < run.end.min(data_end) {
                let from = at.max(offset);
                let to = (at + PACKET as u64).min(data_end);
                if from < to {
                    each(at, &data[(from - offset) as usize..(to - offset) as usize]);
                }
                at += stride;
            }
        }
    }
}

/// How a NAL unit names its type; the frames of an MP4 have lengths instead of
/// start codes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Units {
    /// The frame is as it is in the stream.
    #[default]
    Raw,
    Avc,
    Hevc,
}

/// How the frames of one track are stored: [`Frame`](crate::media::Frame) holds
/// the range from a frame's first to its last byte, with the headers and the
/// packets of other streams in between.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TsPacking {
    pub layout: Arc<TsLayout>,
    pub pid: u16,
    pub part: Part,
    pub units: Units,
}

impl TsPacking {
    /// The frame in `stored`, the bytes of the file from `offset` on.
    pub fn unpack(&self, offset: u64, stored: &[u8]) -> Vec<u8> {
        // A frame starts in the data of a packet.
        let mut pes = PesData::new(self.part, true);
        let mut data = Vec::with_capacity(stored.len());
        self.layout.packets(offset, stored, |at, bytes| {
            if at < offset {
                data.extend_from_slice(bytes);
            } else if let Some(packet) = Packet::parse(bytes) {
                if packet.pid == self.pid && !packet.scrambled {
                    data.extend_from_slice(pes.take(&packet).1);
                }
            }
        });
        match self.units {
            Units::Raw => data,
            units => with_lengths(&data, units),
        }
    }
}

/// The NAL units of `data`, which has start codes, each behind its length. The
/// units that only a stream with start codes needs are left out.
fn with_lengths(data: &[u8], units: Units) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let mut start = start_code(data, 0).map(|at| at + 3);
    while let Some(from) = start {
        let next = start_code(data, from);
        let unit = &data[from..next.unwrap_or(data.len())];
        start = next.map(|at| at + 3);
        let end = unit.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let unit = &unit[..end];
        let wanted = match (units, unit) {
            // Delimiters and filler.
            (Units::Avc, [head, ..]) => !matches!(head & 31, 9 | 12),
            // An enhancement layer has a number over 0.
            (Units::Hevc, [a, b, ..]) => {
                !matches!(a >> 1 & 63, 35 | 38) && a & 1 == 0 && b >> 3 == 0
            }
            _ => false,
        };
        if wanted {
            out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            out.extend_from_slice(unit);
        }
    }
    out
}

/// The next `00 00 01` from `from` on.
fn start_code(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while let Some(&[a, b, c]) = data.get(i..i + 3).and_then(|w| w.first_chunk()) {
        match (a, b, c) {
            (0, 0, 1) => return Some(i),
            (_, _, 2..) => i += 3,
            (_, 1.., _) => i += 2,
            _ => i += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_codes_become_lengths() {
        let data = [
            &[0xff, 0, 0, 0, 1, 9, 0x10][..], // garbage, a delimiter
            &[0, 0, 0, 1, 0x67, 1, 2, 0, 0],  // zeros after the unit
            &[0, 0, 1, 0x65, 0, 0, 2, 1],
        ]
        .concat();
        let want = [
            &[0, 0, 0, 3, 0x67, 1, 2][..],
            &[0, 0, 0, 5, 0x65, 0, 0, 2, 1],
        ]
        .concat();
        assert_eq!(with_lengths(&data, Units::Avc), want);
        assert!(with_lengths(&[0, 0, 1], Units::Avc).is_empty());
    }

    #[test]
    fn packets_are_found_across_runs() {
        let layout = TsLayout {
            stride: 192,
            runs: vec![
                Run { start: 4, end: 388 },
                Run {
                    start: 500,
                    end: 9999,
                },
            ],
            ..Default::default()
        };
        let data = vec![0; 1000];
        let found = |offset: u64, len: usize| {
            let mut out = Vec::new();
            layout.packets(offset, &data[..len], |at, bytes| {
                out.push((at, bytes.len()))
            });
            out
        };
        assert_eq!(found(4, 700), [(4, 188), (196, 188), (500, 188), (692, 12)]);
        assert_eq!(found(100, 100), [(4, 92), (196, 4)]);
        assert_eq!(found(193, 2), []);
    }
}
