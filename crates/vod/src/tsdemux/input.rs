//! A transport stream as ffmpeg gets it for a conversion.
use super::{
    clock::{stamp_distance, time_at},
    packet::{write_stamp, Packet, PesHeader, DTS_AT, PACKET, PTS_AT},
    psi::one_program,
    scan::MAX_DELAY,
    unpack::TsLayout,
    TIMESCALE,
};
use crate::{
    error::{Error, Result},
    gotime::Time,
    source::{Access, File},
};
use std::sync::Arc;

/// The first time stamp of a rewritten file: far enough from 0 that no stamp is
/// before it.
const LEAD: i64 = 10 * TIMESCALE as i64;
/// ffmpeg looks for the wrap of the counter in the last part of its range.
const NEAR_WRAP: i64 = (1 << 33) / 8 * 7;

/// The file with its time stamps on one line and with one program, for a file
/// that ffmpeg would read in another way than [`Scanner`](super::Scanner) did.
/// Every byte stays at its place, so ffmpeg's reads go to the same packets.
pub struct TsInput {
    file: Arc<dyn File>,
    layout: Arc<TsLayout>,
}

impl TsLayout {
    /// ffmpeg reads other times or other streams from the file as it is.
    fn needs_rewrite(&self) -> bool {
        let one_clock = self.clocks.iter().all(|c| c.delta == 0);
        !one_clock || self.others || self.zero < 0 || self.last > NEAR_WRAP
    }

    /// The time in ms of the tracks' tick 0 in the file that ffmpeg gets.
    pub fn input_zero_ms(&self) -> u64 {
        let zero = if self.needs_rewrite() {
            LEAD
        } else {
            self.zero
        };
        zero as u64 / 90
    }
}

impl TsInput {
    /// The file that ffmpeg gets for `file`.
    pub fn wrap(file: Arc<dyn File>, layout: &Arc<TsLayout>) -> Arc<dyn File> {
        if !layout.needs_rewrite() {
            return file;
        }
        let layout = layout.clone();
        Arc::new(Self { file, layout })
    }

    fn time(&self, stamp: u64, at: u64) -> i64 {
        time_at(&self.layout.clocks, stamp, at)
    }

    fn put(&self, bytes: &mut [u8], time: i64) {
        if let Some(bytes) = bytes.first_chunk_mut() {
            let stamp = (time - self.layout.zero + LEAD).rem_euclid(1 << 33);
            write_stamp(bytes, stamp as u64);
        }
    }

    /// Changes the packet at `at` in the file.
    fn rewrite(&self, at: u64, bytes: &mut [u8]) {
        // The program clock is behind the flags of the adaptation field.
        if bytes[3] & 0x20 != 0 && bytes[4] >= 7 && bytes[5] & 0x10 != 0 {
            let pcr = &mut bytes[6..11];
            let high = u32::from_be_bytes([pcr[0], pcr[1], pcr[2], pcr[3]]);
            let time = self.time(u64::from(high) << 1 | u64::from(pcr[4] >> 7), at);
            let time = (time - self.layout.zero + LEAD).rem_euclid(1 << 33) as u64;
            pcr[..4].copy_from_slice(&((time >> 1) as u32).to_be_bytes());
            pcr[4] = pcr[4] & 0x7f | (time as u8) << 7;
        }
        let Some(packet) = Packet::parse(bytes) else {
            return;
        };
        if packet.pid == 0 && self.layout.others {
            self.one_program(packet.unit_start, bytes);
            return;
        }
        if !packet.unit_start || packet.scrambled {
            return;
        }
        let Some(header) = PesHeader::parse(packet.payload) else {
            return;
        };
        let Some(pts) = header.pts else { return };
        let from = packet.at;
        let time = self.time(header.dts.unwrap_or(pts), at);
        let delay = stamp_distance(header.dts.unwrap_or(pts), pts);
        // The same rule as in the scan.
        let delay = if (0..=MAX_DELAY).contains(&delay) {
            delay
        } else {
            0
        };
        self.put(&mut bytes[from + PTS_AT..], time + delay);
        if header.dts.is_some() {
            self.put(&mut bytes[from + DTS_AT..], time);
        }
    }

    fn one_program(&self, first: bool, bytes: &mut [u8]) {
        let (number, map_pid) = self.layout.program;
        if !first {
            // The rest of a long table: an empty packet.
            bytes[1] |= 0x1f;
            bytes[2] = 0xff;
            return;
        }
        let section = one_program(number, map_pid, 0);
        // Data only, from byte 4: a pointer and the section.
        bytes[3] = bytes[3] & 0xcf | 0x10;
        bytes[4] = 0;
        bytes[5..].fill(0xff);
        bytes[5..5 + section.len()].copy_from_slice(&section);
    }

    fn read(&self, out: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
        let Ok(offset) = u64::try_from(off) else {
            return self.file.read_at_access(out, off, access);
        };
        // The packets at both ends are read whole.
        let size = self.file.size().max(0) as u64;
        let margin = PACKET as u64;
        let from = offset.saturating_sub(margin);
        let end = offset + out.len() as u64;
        let to = (end + margin).min(size).max(end);
        let mut data = vec![0; (to - from) as usize];
        let (n, error) = self.file.read_at_access(&mut data, from as i64, access);
        let mut packets = Vec::with_capacity(n / PACKET + 1);
        self.layout.packets(from, &data[..n], |at, bytes| {
            if at >= from && bytes.len() == PACKET {
                packets.push(at);
            }
        });
        for at in packets {
            let start = (at - from) as usize;
            self.rewrite(at, &mut data[start..start + PACKET]);
        }
        let before = (offset - from) as usize;
        let got = n.saturating_sub(before).min(out.len());
        out[..got].copy_from_slice(&data[before..before + got]);
        // An end of the file behind `out` is not an error of this read.
        let error = error.filter(|_| got < out.len());
        (got, error)
    }
}

impl File for TsInput {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.read(buf, off, Access::Sequential)
    }
    fn read_at_access(&self, buf: &mut [u8], off: i64, access: Access) -> (usize, Option<Error>) {
        self.read(buf, off, access)
    }
    fn close(&self) -> Result<()> {
        self.file.close()
    }
    fn size(&self) -> i64 {
        self.file.size()
    }
    fn mod_time(&self) -> Time {
        self.file.mod_time()
    }
    fn version(&self) -> String {
        self.file.version()
    }
    fn on_demand(&self) -> bool {
        self.file.on_demand()
    }
}
