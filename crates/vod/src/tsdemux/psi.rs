//! The tables that name the programs and their streams.
use std::collections::BTreeMap;

/// The largest section.
const MAX_SECTION: usize = 4096;
/// The programs of one file that are looked at.
const MAX_PROGRAMS: usize = 256;
/// The streams of one program.
const MAX_STREAMS: usize = 64;

/// CRC-32/MPEG-2, which ends every section.
pub(super) fn crc32(data: &[u8]) -> u32 {
    data.iter().fold(!0, |crc, &b| {
        (0..8).fold(crc ^ u32::from(b) << 24, |crc, _| {
            crc << 1 ^ if crc >> 31 != 0 { 0x04c1_1db7 } else { 0 }
        })
    })
}

/// Puts the sections of one PID together.
#[derive(Debug, Default)]
pub(super) struct Sections {
    buf: Vec<u8>,
    open: bool,
}

impl Sections {
    /// Calls `found` with every whole section that ends in `payload`.
    pub fn take(&mut self, payload: &[u8], unit_start: bool, mut found: impl FnMut(&[u8])) {
        let mut rest = payload;
        if unit_start {
            // The first byte says where the first new section starts.
            let Some((&pointer, data)) = payload.split_first() else {
                return;
            };
            let Some((old, new)) = data.split_at_checked(usize::from(pointer)) else {
                self.open = false;
                return;
            };
            if self.open {
                self.buf.extend_from_slice(old);
                self.whole(&mut found);
            }
            self.buf.clear();
            self.open = true;
            rest = new;
        }
        if !self.open {
            return;
        }
        self.buf.extend_from_slice(rest);
        while self.whole(&mut found) {}
    }

    /// Takes one whole section off the buffer.
    fn whole(&mut self, found: &mut impl FnMut(&[u8])) -> bool {
        let Some(head) = self.buf.first_chunk::<3>() else {
            return false;
        };
        let len = 3 + (usize::from(head[1] & 15) << 8 | usize::from(head[2]));
        // 0xff fills the rest of a packet after the last section.
        if head[0] == 0xff || len > MAX_SECTION {
            self.open = false;
            self.buf.clear();
            return false;
        }
        if self.buf.len() < len {
            return false;
        }
        let section: Vec<u8> = self.buf.drain(..len).collect();
        if len >= 12 && crc32(&section) == 0 {
            found(&section);
        }
        true
    }
}

/// The table's number and the bytes between its head and its CRC. A table that
/// is not in use yet does not count.
fn table(section: &[u8], id: u8) -> Option<(u16, &[u8])> {
    (section[0] == id && section[5] & 1 == 1).then(|| {
        let number = u16::from_be_bytes([section[3], section[4]]);
        (number, &section[8..section.len() - 4])
    })
}

/// The programs of a program association table: number and PID of the map.
pub(super) fn programs(section: &[u8]) -> Option<Vec<(u16, u16)>> {
    let (_, body) = table(section, 0)?;
    let entries = body.as_chunks().0.iter().map(|&[a, b, c, d]| {
        let number = u16::from_be_bytes([a, b]);
        (number, u16::from_be_bytes([c & 0x1f, d]))
    });
    // Number 0 is the network table.
    Some(
        entries
            .filter(|(n, _)| *n != 0)
            .take(MAX_PROGRAMS)
            .collect(),
    )
}

/// One entry of a program map.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct StreamEntry {
    pub kind: u8,
    pub pid: u16,
    /// Tag and content.
    pub descriptors: Vec<(u8, Vec<u8>)>,
}

impl StreamEntry {
    pub fn descriptor(&self, tag: u8) -> Option<&[u8]> {
        let found = self.descriptors.iter().find(|(t, _)| *t == tag);
        found.map(|(_, data)| &data[..])
    }
    /// The four letters of the registration descriptor.
    pub fn registration(&self) -> Option<&[u8]> {
        self.descriptor(5)?.get(..4)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ProgramMap {
    pub number: u16,
    /// The program's registration names Blu-ray.
    pub blu_ray: bool,
    pub streams: Vec<StreamEntry>,
}

fn descriptors(mut data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    while let [tag, len, rest @ ..] = data {
        let Some((content, next)) = rest.split_at_checked(usize::from(*len)) else {
            break;
        };
        out.push((*tag, content.to_vec()));
        data = next;
    }
    out
}

pub(super) fn program_map(section: &[u8]) -> Option<ProgramMap> {
    let (number, body) = table(section, 2)?;
    let len = |b: &[u8]| usize::from(b[0] & 15) << 8 | usize::from(b[1]);
    let info = body.get(4..4 + len(body.get(2..4)?))?;
    let registered =
        |(tag, id): &(u8, Vec<u8>)| *tag == 5 && matches!(id.get(..4), Some(b"HDMV" | b"HDPR"));
    let mut map = ProgramMap {
        number,
        blu_ray: descriptors(info).iter().any(registered),
        streams: Vec::new(),
    };
    let mut rest = &body[4 + info.len()..];
    while let Some(head) = rest.get(..5) {
        let pid = u16::from_be_bytes([head[1] & 0x1f, head[2]]);
        let Some(info) = rest.get(5..5 + len(&head[3..5])) else {
            break;
        };
        if map.streams.len() < MAX_STREAMS && map.streams.iter().all(|s| s.pid != pid) {
            map.streams.push(StreamEntry {
                kind: head[0],
                pid,
                descriptors: descriptors(info),
            });
        }
        rest = &rest[5 + info.len()..];
    }
    Some(map)
}

/// The tables of a file, as far as they came.
#[derive(Debug, Default)]
pub(super) struct Tables {
    pat: Sections,
    /// Number and map PID, in the order of the table.
    pub programs: Vec<(u16, u16)>,
    pub maps: BTreeMap<u16, ProgramMap>,
    sections: BTreeMap<u16, Sections>,
}

impl Tables {
    pub fn take(&mut self, pid: u16, payload: &[u8], unit_start: bool) {
        if pid == 0 {
            let programs_seen = &mut self.programs;
            self.pat.take(payload, unit_start, |section| {
                for program in programs(section).unwrap_or_default() {
                    if programs_seen.len() < MAX_PROGRAMS && !programs_seen.contains(&program) {
                        programs_seen.push(program);
                    }
                }
            });
        } else if self.programs.iter().any(|(_, map)| *map == pid) {
            let (programs_seen, maps) = (&self.programs, &mut self.maps);
            let sections = self.sections.entry(pid).or_default();
            sections.take(payload, unit_start, |section| {
                if let Some(map) = program_map(section) {
                    if programs_seen.contains(&(map.number, pid)) {
                        maps.entry(map.number).or_insert(map);
                    }
                }
            });
        }
    }

    /// Every program has its map.
    pub fn complete(&self) -> bool {
        !self.programs.is_empty() && self.maps.len() == self.programs.len()
    }
}

/// A program association table with one program, as the section of one packet.
pub(super) fn one_program(number: u16, map_pid: u16, version: u8) -> Vec<u8> {
    let mut section = vec![0, 0xb0, 13, 0, 1, 0xc1 | version << 1, 0, 0];
    section.extend_from_slice(&number.to_be_bytes());
    section.extend_from_slice(&(map_pid | 0xe000).to_be_bytes());
    let crc = crc32(&section);
    section.extend_from_slice(&crc.to_be_bytes());
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_over_several_packets() {
        let section = one_program(7, 0x100, 0);
        assert_eq!(programs(&section), Some(vec![(7, 0x100)]));
        let mut sections = Sections::default();
        let mut found = Vec::new();
        let first = [&[0][..], &section[..6]].concat();
        sections.take(&first, true, |s| found.push(s.to_vec()));
        assert!(found.is_empty());
        // The rest, before the start of the next one.
        let next = [&[10][..], &section[6..], &section, &[0xff; 9]].concat();
        sections.take(&next, true, |s| found.push(s.to_vec()));
        assert_eq!(found, [section.clone(), section.clone()]);
        // A damaged one does not count.
        let mut damaged = [&[0][..], &section].concat();
        damaged[9] ^= 1;
        sections.take(&damaged, true, |_| panic!("damaged"));
    }
}
