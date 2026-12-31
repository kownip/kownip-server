//! The DNS packets: reads questions, writes the one answer.

use std::net::IpAddr;
use std::time::Duration;

use crate::identity::Identity;

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const ANY: u16 = 255;
const IN: u16 = 1;
/// In an answer: this replaces what is kept (RFC 6762, 10.2). In a question:
/// an answer to the sender alone is enough (5.4).
const TOP_BIT: u16 = 0x8000;
/// How long a simple resolver may keep an answer (RFC 6762, 6.7).
const SIMPLE_KEEP: Duration = Duration::from_secs(10);

/// A packet asks a few things; more is not for us.
const MOST_QUESTIONS: u16 = 32;
const MOST_ANSWERS: u16 = 64;
/// The jumps a compressed name may take.
const MOST_JUMPS: u8 = 8;

/// A name as it is in a packet, without compression.
type Name = Vec<u8>;

fn name(labels: &[&str]) -> Name {
    let mut out = Vec::new();
    for label in labels {
        out.push(u8::try_from(label.len()).expect("a label of our own"));
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

/// The records of this server on one interface.
pub(super) struct Service {
    /// `_kownip._tcp.local`.
    service: Name,
    /// `kownip-<id>._kownip._tcp.local`.
    instance: Name,
    /// `kownip-<id>.local`.
    host: Name,
    text: Vec<u8>,
    port: u16,
    addrs: Vec<IpAddr>,
}

/// A question for this server.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Question {
    id: u16,
    name: Name,
    kind: u16,
}

impl Service {
    pub(super) fn new(identity: &Identity, addrs: &[IpAddr]) -> Service {
        let own = format!("kownip-{}", identity.id);
        let mut text = Vec::new();
        for entry in [
            format!("id={}", identity.id),
            format!("name={}", identity.name),
            "v=1".to_string(),
            format!("https={}", u8::from(identity.https)),
        ] {
            text.push(u8::try_from(entry.len()).expect("the name is cut to fit"));
            text.extend_from_slice(entry.as_bytes());
        }
        Service {
            service: name(&["_kownip", "_tcp", "local"]),
            instance: name(&[&own, "_kownip", "_tcp", "local"]),
            host: name(&[&own, "local"]),
            text,
            port: identity.port,
            addrs: addrs.to_vec(),
        }
    }

    /// The answer to the group: every record, whatever was asked, so the one
    /// packet serves all who ask within its pause.
    pub(super) fn answer(&self, keep: Duration) -> Vec<u8> {
        let mut out = header(0, 0, self.records());
        self.write_records(&mut out, keep, TOP_BIT);
        out
    }

    /// The answer to a simple resolver: its question again, with its id.
    pub(super) fn simple_answer(&self, question: &Question) -> Vec<u8> {
        let mut out = header(question.id, 1, self.records());
        out.extend_from_slice(&question.name);
        put(&mut out, question.kind);
        put(&mut out, IN);
        self.write_records(&mut out, SIMPLE_KEEP, 0);
        out
    }

    fn records(&self) -> u16 {
        3 + self.addrs.len() as u16
    }

    fn write_records(&self, out: &mut Vec<u8>, keep: Duration, unique: u16) {
        let mut record = |name: &Name, kind: u16, class: u16, data: &[u8]| {
            out.extend_from_slice(name);
            put(out, kind);
            put(out, class);
            out.extend_from_slice(&(keep.as_secs() as u32).to_be_bytes());
            put(out, data.len() as u16);
            out.extend_from_slice(data);
        };
        // Other servers have a PTR record of the same name.
        record(&self.service, PTR, IN, &self.instance);
        // No priority and no weight.
        let mut target = vec![0, 0, 0, 0];
        put(&mut target, self.port);
        target.extend_from_slice(&self.host);
        record(&self.instance, SRV, IN | unique, &target);
        record(&self.instance, TXT, IN | unique, &self.text);
        for addr in &self.addrs {
            match addr {
                IpAddr::V4(ip) => record(&self.host, A, IN | unique, &ip.octets()),
                IpAddr::V6(ip) => record(&self.host, AAAA, IN | unique, &ip.octets()),
            }
        }
    }

    /// The first question in `packet` for this server; `None` when there is
    /// none, or when the asker has the answer already (RFC 6762, 7.1).
    pub(super) fn question(&self, packet: &[u8], keep: Duration) -> Option<Question> {
        let mut reader = Reader { packet, at: 0 };
        let id = reader.u16()?;
        // A question of the plain kind; answers have the top bit.
        if reader.u16()? & 0xf800 != 0 {
            return None;
        }
        let (questions, answers) = (reader.u16()?, reader.u16()?);
        reader.skip(4)?;
        if questions == 0 || questions > MOST_QUESTIONS || answers > MOST_ANSWERS {
            return None;
        }
        let mut first = None;
        let mut only_search = true;
        for _ in 0..questions {
            let name = reader.name()?;
            let (kind, class) = (reader.u16()?, reader.u16()? & !TOP_BIT);
            if (class != IN && class != ANY) || !self.has(name.bytes(), kind) {
                continue;
            }
            only_search &= name.is(&self.service);
            first.get_or_insert_with(|| Question {
                id,
                name: name.bytes().to_vec(),
                kind,
            });
        }
        let first = first?;
        (!only_search || !self.is_known(&mut reader, answers, keep)).then_some(first)
    }

    fn has(&self, name: &[u8], kind: u16) -> bool {
        let is = |own: &Name| name.eq_ignore_ascii_case(own);
        match kind {
            PTR => is(&self.service),
            SRV | TXT => is(&self.instance),
            A | AAAA => is(&self.host),
            ANY => is(&self.service) || is(&self.instance) || is(&self.host),
            _ => false,
        }
    }

    /// Whether the asker lists our PTR record, with half its time left.
    fn is_known(&self, reader: &mut Reader, answers: u16, keep: Duration) -> bool {
        let mut known = || {
            for _ in 0..answers {
                let name = reader.name()?;
                let kind = reader.u16()?;
                reader.skip(2)?;
                let left = u32::from_be_bytes(reader.take(4)?.try_into().ok()?);
                let len = usize::from(reader.u16()?);
                let mut data = reader.clone();
                reader.skip(len)?;
                if kind == PTR
                    && name.is(&self.service)
                    && u64::from(left) * 2 >= keep.as_secs()
                    && data.name()?.is(&self.instance)
                {
                    return Some(());
                }
            }
            None
        };
        known().is_some()
    }
}

fn put(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// The header of an answer (response, authoritative).
fn header(id: u16, questions: u16, answers: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(512);
    for value in [id, 0x8400, questions, answers, 0, 0] {
        put(&mut out, value);
    }
    out
}

/// A name that was read, with its compression undone.
struct ReadName {
    bytes: [u8; 255],
    len: usize,
}

impl ReadName {
    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn is(&self, name: &Name) -> bool {
        self.bytes().eq_ignore_ascii_case(name)
    }

    fn push(&mut self, bytes: &[u8]) -> Option<()> {
        let end = self.len + bytes.len();
        self.bytes.get_mut(self.len..end)?.copy_from_slice(bytes);
        self.len = end;
        Some(())
    }
}

/// Reads a packet; `None` past its end.
#[derive(Clone)]
struct Reader<'a> {
    packet: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let taken = self.packet.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn skip(&mut self, len: usize) -> Option<()> {
        self.take(len).map(|_| ())
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn name(&mut self) -> Option<ReadName> {
        let mut out = ReadName {
            bytes: [0; 255],
            len: 0,
        };
        let mut jumps = 0;
        // Where the packet goes on after a jump.
        let mut after = None;
        loop {
            let len = self.take(1)?[0];
            match len {
                0 => {
                    out.push(&[0])?;
                    self.at = after.unwrap_or(self.at);
                    return Some(out);
                }
                1..=63 => {
                    out.push(&[len])?;
                    out.push(self.take(usize::from(len))?)?;
                }
                // A jump to an earlier place.
                0xc0.. => {
                    let start = self.at - 1;
                    let to = usize::from(len & 0x3f) << 8 | usize::from(self.take(1)?[0]);
                    jumps += 1;
                    if to >= start || jumps > MOST_JUMPS {
                        return None;
                    }
                    after.get_or_insert(self.at);
                    self.at = to;
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
