//! The chapters of an MP4 or MOV file, for the probe only. A file has them in
//! one or both of two forms: Nero's list in `moov/udta/chpl`, and QuickTime's
//! text track, which a `tref/chap` of another track names.
use super::atoms::*;
use crate::mkv::Chapter;

/// Bounds the box headers one file can make the probe read.
const MAX_BOXES: usize = 10_000;
/// The list's count is one byte, and so is the length of each title.
const MAX_CHPL: u64 = 9 + 255 * (9 + 255);
/// Bounds the box of the text track, which has some words for each chapter.
const MAX_TRAK: u64 = 1 << 20;
/// Bounds the samples of the text track; each is a read.
const MAX_CHAPTERS: usize = 1000;
/// Bounds the part of a sample that is read for its title.
const MAX_TITLE: u32 = 4 << 10;

/// Reads the chapters in time order; none when the file has none or they are
/// damaged. The callback returns true only if it filled the whole buffer. The
/// media data is read only for the titles of a text track, and only when there
/// is no list, which has the exact times and needs no more reads. An `end_ms`
/// of 0 is not known.
pub fn read_chapters<F: FnMut(i64, &mut [u8]) -> bool>(size: i64, read_at: F) -> Vec<Chapter> {
    let mut file = Boxes {
        read_at,
        size: u64::try_from(size).unwrap_or(0),
        visits: 0,
    };
    file.chapters().unwrap_or_default()
}

/// One box of the file: where it starts, and where its payload does.
#[derive(Clone, Copy)]
struct FileBox {
    name: [u8; 4],
    start: u64,
    payload: u64,
    end: u64,
}

struct Boxes<F> {
    read_at: F,
    size: u64,
    visits: usize,
}

impl<F: FnMut(i64, &mut [u8]) -> bool> Boxes<F> {
    fn read(&mut self, start: u64, end: u64) -> Option<Vec<u8>> {
        if end > self.size {
            return None;
        }
        let mut buf = vec![0; usize::try_from(end.checked_sub(start)?).ok()?];
        (self.read_at)(i64::try_from(start).ok()?, &mut buf).then_some(buf)
    }

    /// The boxes from `pos` to `end`, up to the first damaged one.
    fn list(&mut self, mut pos: u64, end: u64) -> Vec<FileBox> {
        let mut out = Vec::new();
        while self.visits < MAX_BOXES && pos + 8 <= end {
            self.visits += 1;
            let Some(head) = self.read(pos, end.min(pos + 16)) else {
                break;
            };
            let (header, size) = match be32(&head) {
                0 => (8, end - pos),
                1 if head.len() == 16 => (16, be64(&head[8..])),
                size => (8, u64::from(size)),
            };
            if size < header || size > end - pos {
                break;
            }
            out.push(FileBox {
                name: [head[4], head[5], head[6], head[7]],
                start: pos,
                payload: pos + header,
                end: pos + size,
            });
            pos += size;
        }
        out
    }

    fn children(&mut self, parent: FileBox) -> Vec<FileBox> {
        self.list(parent.payload, parent.end)
    }

    fn child(&mut self, parent: FileBox, name: &[u8; 4]) -> Option<FileBox> {
        self.children(parent).into_iter().find(|b| b.name == *name)
    }

    fn chapters(&mut self) -> Option<Vec<Chapter>> {
        let top = self.list(0, self.size);
        let moov = top.into_iter().find(|b| b.name == *b"moov")?;
        let moov = self.children(moov);
        for udta in moov.iter().filter(|b| b.name == *b"udta") {
            let Some(chpl) = self.child(*udta, b"chpl") else {
                continue;
            };
            let end = chpl.end.min(chpl.payload + MAX_CHPL);
            let listed = nero_list(&self.read(chpl.payload, end)?);
            if !listed.is_empty() {
                return Some(listed);
            }
        }
        let traks: Vec<_> = moov.into_iter().filter(|b| b.name == *b"trak").collect();
        // The ids of the tracks that hold chapters: the titles, and sometimes
        // pictures.
        let mut ids = Vec::new();
        for trak in &traks {
            let Some(tref) = self.child(*trak, b"tref") else {
                continue;
            };
            if let Some(chap) = self.child(tref, b"chap") {
                ids = self.read(chap.payload, chap.end.min(chap.payload + 64))?;
                break;
            }
        }
        let ids: Vec<u32> = ids.as_chunks::<4>().0.iter().map(|id| be32(id)).collect();
        if ids.is_empty() {
            return None;
        }
        traks.into_iter().find_map(|trak| {
            let tkhd = self.child(trak, b"tkhd")?;
            let tkhd = self.read(tkhd.payload, tkhd.end.min(tkhd.payload + 24))?;
            if !ids.contains(&after_dates(&tkhd)?) || trak.end - trak.start > MAX_TRAK {
                return None;
            }
            let trak = self.read(trak.start, trak.end)?;
            self.text_track(&trak)
        })
    }

    /// The chapters of the track in `buf`, a whole `trak` box, if it is a text
    /// track.
    fn text_track(&mut self, buf: &[u8]) -> Option<Vec<Chapter>> {
        let mut trak = AtomInfo::default();
        walk_atoms(buf, 0, true, |a| {
            trak = *a;
            Ok(())
        })
        .ok()?;
        let trak = collect_trak_atoms(buf, &trak).ok()?;
        let kind = trak.hdlr.payload(buf).get(8..12)?;
        let timescale = u64::from(after_dates(trak.mdhd.payload(buf))?);
        if !matches!(kind, b"text" | b"sbtl") || timescale == 0 {
            return None;
        }

        let durations = rows::<2>(trak.stts.payload(buf))
            .flat_map(|[count, ticks]| std::iter::repeat_n(ticks, count as usize));
        let stsz = trak.stsz.payload(buf);
        let (uniform, count) = (be32(stsz.get(4..8)?), be32(stsz.get(8..12)?));
        let sizes = (0..count as usize).map_while(|i| match uniform {
            0 => stsz.get(12 + i * 4..16 + i * 4).map(be32),
            _ => Some(uniform),
        });
        let mut samples = durations.zip(sizes).take(MAX_CHAPTERS);

        let stco = trak.stco.payload(buf);
        let chunks: Vec<u64> = match &trak.stco.name {
            b"co64" => rows::<2>(stco)
                .map(|[high, low]| u64::from(high) << 32 | u64::from(low))
                .collect(),
            _ => rows::<1>(stco).map(|[offset]| offset.into()).collect(),
        };
        let runs: Vec<_> = rows::<3>(trak.stsc.payload(buf)).collect();

        let mut out = Vec::new();
        let mut ticks = 0;
        for (chunk, &offset) in (1..).zip(&chunks) {
            let run = runs.iter().rev().find(|[first, ..]| *first <= chunk);
            let mut offset = offset;
            for (duration, size) in samples.by_ref().take(run?[1] as usize) {
                let start = ticks;
                ticks += u64::from(duration);
                let sample = self.read(offset, offset.checked_add(size.min(MAX_TITLE).into())?)?;
                offset = offset.checked_add(size.into())?;
                let title = sample_title(&sample);
                // Text without a word is the time before the first chapter.
                if !title.is_empty() {
                    out.push(Chapter {
                        start_ms: millis(start, timescale),
                        end_ms: millis(ticks, timescale),
                        title: title.into(),
                        ..Chapter::default()
                    });
                }
            }
        }
        Some(out)
    }
}

/// The word of a `tkhd` (the track's id) or an `mdhd` (its timescale) after the
/// two dates, which have 64 bits in version 1.
fn after_dates(payload: &[u8]) -> Option<u32> {
    let at = if *payload.first()? == 1 { 20 } else { 12 };
    payload.get(at..at + 4).map(be32)
}

/// The rows of a full box with a count: `N` words each.
fn rows<const N: usize>(payload: &[u8]) -> impl Iterator<Item = [u32; N]> + '_ {
    let count = payload.get(4..8).map_or(0, be32) as usize;
    let words = payload.get(8..).unwrap_or_default();
    words
        .chunks_exact(4 * N)
        .take(count)
        .map(|row| std::array::from_fn(|i| be32(&row[i * 4..])))
}

fn millis(ticks: u64, timescale: u64) -> u64 {
    (u128::from(ticks) * 1000 / u128::from(timescale)) as u64
}

/// `chpl`: version and flags, in version 1 a reserved word, the count, and for
/// each chapter its start in 100 ns and its title.
fn nero_list(payload: &[u8]) -> Vec<Chapter> {
    let head = if payload.first() == Some(&0) { 4 } else { 8 };
    let Some((&count, mut rest)) = payload.get(head..).and_then(<[u8]>::split_first) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for _ in 0..count {
        let Some((start, tail)) = rest.split_first_chunk::<8>() else {
            break;
        };
        let Some((&length, tail)) = tail.split_first() else {
            break;
        };
        let Some((title, tail)) = tail.split_at_checked(length.into()) else {
            break;
        };
        rest = tail;
        out.push(Chapter {
            start_ms: u64::from_be_bytes(*start) / 10_000,
            title: title.to_vec().into(),
            ..Chapter::default()
        });
    }
    out.sort_by_key(|chapter| chapter.start_ms);
    out
}

/// The text of a sample: its length in two bytes, then UTF-8, or UTF-16 after a
/// byte order mark. Style boxes can follow.
fn sample_title(sample: &[u8]) -> Vec<u8> {
    let Some((length, rest)) = sample.split_first_chunk::<2>() else {
        return Vec::new();
    };
    let text = &rest[..rest.len().min(u16::from_be_bytes(*length).into())];
    let utf16 = |text: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = text.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units).into_bytes()
    };
    match text {
        [0xfe, 0xff, text @ ..] => utf16(text, u16::from_be_bytes),
        [0xff, 0xfe, text @ ..] => utf16(text, u16::from_le_bytes),
        text => text.to_vec(),
    }
}

#[cfg(test)]
#[path = "chapters_tests.rs"]
mod chapters_tests;
