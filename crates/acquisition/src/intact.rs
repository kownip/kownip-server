//! Whether a downloaded file is a whole video: its first bytes are those of a
//! video container, and the data reaches as far as the container says.
//!
//! The container is read from the content, not from the extension (an MP4
//! named `.mkv` plays). The length is never compared with the title's
//! runtime: a short file can be right. Containers that state no length
//! (MPEG-TS, MPEG-PS, WMV, a Matroska file written as a live stream) are
//! checked by their first bytes only.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// What is read of the start of a file.
const HEAD: usize = 64 * 1024;

/// Why a file is not a whole video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broken {
    /// No video container known to kownip starts like it.
    NotVideo,
    /// The container says there is more data than the file holds.
    CutOff,
}

/// Checks the file at `path`: `Some` when it is not a whole video.
pub fn check(path: &Path) -> std::io::Result<Option<Broken>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut head = Vec::with_capacity(HEAD);
    file.by_ref().take(HEAD as u64).read_to_end(&mut head)?;
    if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Ok(matroska(&head, len));
    }
    if head
        .get(4..8)
        .is_some_and(|kind| MP4_FIRST.iter().any(|k| *k == kind))
    {
        return mp4(&mut file, len);
    }
    if head.starts_with(b"RIFF") {
        return Ok(riff(&head, len));
    }
    let known = head.starts_with(&[0x30, 0x26, 0xb2, 0x75]) // ASF (WMV)
        || (head.starts_with(&[0, 0, 1]) && head.get(3).is_some_and(|b| *b >= 0xb0)) // MPEG
        || is_transport_stream(&head);
    Ok((!known).then_some(Broken::NotVideo))
}

/// The boxes an MP4 or MOV file can start with.
const MP4_FIRST: [&[u8]; 8] = [
    b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot", b"styp",
];

/// An EBML size at `at`: its value (`None`: unknown, a live stream) and where
/// it ends.
fn ebml_size(head: &[u8], at: usize) -> Option<(Option<u64>, usize)> {
    let first = *head.get(at)?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 {
        return None;
    }
    let bytes = head.get(at..at + width)?;
    let value = bytes[1..]
        .iter()
        .fold(u64::from(first) & ((1 << (8 - width)) - 1), |v, b| {
            (v << 8) | u64::from(*b)
        });
    let unknown = value == (1 << (7 * width)) - 1;
    Some(((!unknown).then_some(value), at + width))
}

/// A Matroska or WebM file: an EBML header, then one segment with the rest.
fn matroska(head: &[u8], len: u64) -> Option<Broken> {
    let Some((Some(header), at)) = ebml_size(head, 4) else {
        return Some(Broken::CutOff);
    };
    let Some(mut at) = usize::try_from(header).ok().and_then(|h| at.checked_add(h)) else {
        return Some(Broken::NotVideo);
    };
    // A `Void` or `CRC-32` element may stand before the segment.
    while matches!(head.get(at), Some(0xec | 0xbf)) {
        let Some((Some(size), next)) = ebml_size(head, at + 1) else {
            return Some(Broken::CutOff);
        };
        at = next.saturating_add(usize::try_from(size).unwrap_or(usize::MAX));
    }
    if at >= head.len() {
        return Some(Broken::CutOff);
    }
    if !head[at..].starts_with(&[0x18, 0x53, 0x80, 0x67]) {
        return Some(Broken::NotVideo);
    }
    match ebml_size(head, at + 4) {
        None => Some(Broken::CutOff),
        Some((None, _)) => None,
        Some((Some(size), at)) => (size.saturating_add(at as u64) > len).then_some(Broken::CutOff),
    }
}

/// An MP4 or MOV file: top-level boxes to the end, with an index (`moov`).
fn mp4(file: &mut File, len: u64) -> std::io::Result<Option<Broken>> {
    let mut at = 0u64;
    let mut index = false;
    while len - at >= 8 {
        file.seek(SeekFrom::Start(at))?;
        let mut head = Vec::with_capacity(16);
        file.by_ref().take(16).read_to_end(&mut head)?;
        let kind = &head[4..8];
        // Bytes after the last box (padding, a tag) are no box.
        if !kind
            .iter()
            .all(|b| b.is_ascii_graphic() || *b == b' ' || *b == 0xa9)
        {
            break;
        }
        index |= kind == b"moov";
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => break, // To the end of the file.
            1 => match head.get(8..16).and_then(|b| b.try_into().ok()) {
                Some(size) => u64::from_be_bytes(size),
                None => return Ok(Some(Broken::CutOff)),
            },
            size => u64::from(size),
        };
        if size < 8 {
            break;
        }
        at = match at.checked_add(size) {
            Some(end) if end <= len => end,
            _ => return Ok(Some(Broken::CutOff)),
        };
    }
    Ok((!index).then_some(Broken::CutOff))
}

/// An AVI file (or an MPEG in a RIFF wrapper). Writers that never went back
/// to fill in the size leave 0.
fn riff(head: &[u8], len: u64) -> Option<Broken> {
    let (Some(size), Some(kind)) = (head.get(4..8), head.get(8..12)) else {
        return Some(Broken::CutOff);
    };
    if kind != b"AVI " && kind != b"CDXA" {
        return Some(Broken::NotVideo);
    }
    let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]);
    (u64::from(size) + 8 > len).then_some(Broken::CutOff)
}

/// Whether five packets in a row start with the sync byte: packets of 188
/// bytes, or those with a time code (192, M2TS) or error correction (204).
fn is_transport_stream(head: &[u8]) -> bool {
    [188, 192, 204].into_iter().any(|packet| {
        (0..packet).any(|start| (0..5).all(|n| head.get(start + n * packet) == Some(&0x47)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(bytes: &[u8]) -> Option<Broken> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, bytes).unwrap();
        check(&path).unwrap()
    }

    fn mkv(size: &[u8], data: usize) -> Vec<u8> {
        let mut out = vec![0x1a, 0x45, 0xdf, 0xa3, 0x82, 1, 2, 0x18, 0x53, 0x80, 0x67];
        out.extend_from_slice(size);
        out.resize(out.len() + data, 0);
        out
    }

    fn mp4_box(kind: &[u8; 4], data: usize) -> Vec<u8> {
        let mut out = u32::try_from(data + 8).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.resize(data + 8, 0);
        out
    }

    #[test]
    fn a_matroska_file_must_reach_its_stated_length() {
        // 0x4064: two bytes wide, 100.
        assert_eq!(of(&mkv(&[0x40, 0x64], 100)), None);
        assert_eq!(of(&mkv(&[0x40, 0x64], 120)), None, "bytes after the end");
        assert_eq!(of(&mkv(&[0x40, 0x64], 99)), Some(Broken::CutOff));
        assert_eq!(of(&mkv(&[0xff], 5)), None, "a live stream states none");
        assert_eq!(
            of(&mkv(&[1, 255, 255, 255, 255, 255, 255, 255], 5)),
            None,
            "the same in eight bytes"
        );
        assert_eq!(of(&mkv(&[], 0)), Some(Broken::CutOff));
    }

    #[test]
    fn an_mp4_file_needs_whole_boxes_and_an_index() {
        let (ftyp, moov, mdat) = (
            mp4_box(b"ftyp", 16),
            mp4_box(b"moov", 50),
            mp4_box(b"mdat", 500),
        );
        let whole = [ftyp.clone(), moov.clone(), mdat.clone()].concat();
        assert_eq!(of(&whole), None);
        assert_eq!(of(&[whole.clone(), vec![0; 20]].concat()), None, "padding");
        assert_eq!(of(&whole[..whole.len() - 1]), Some(Broken::CutOff));
        assert_eq!(
            of(&[ftyp, mdat].concat()),
            Some(Broken::CutOff),
            "cut off before the index at the end"
        );
        let real =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/media/two-audio.mp4");
        assert_eq!(check(&real).unwrap(), None);
    }

    #[test]
    fn the_other_containers_are_known_by_their_first_bytes() {
        let avi = |size: u32| [b"RIFF", &size.to_le_bytes()[..], b"AVI ", &[0; 88]].concat();
        assert_eq!(of(&avi(92)), None);
        assert_eq!(of(&avi(0)), None, "never filled in");
        assert_eq!(of(&avi(93)), Some(Broken::CutOff));
        for (packet, start) in [(188, 0), (192, 4), (188, 77)] {
            let mut ts = vec![0u8; packet * 6];
            for at in (start..ts.len()).step_by(packet) {
                ts[at] = 0x47;
            }
            assert_eq!(of(&ts), None, "{packet} at {start}");
        }
        assert_eq!(of(&[0, 0, 1, 0xba, 9, 9]), None, "MPEG program stream");
        assert_eq!(of(&[0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66]), None, "WMV");
        assert_eq!(of(&[7; 4000]), Some(Broken::NotVideo));
        assert_eq!(of(b"RIFF\x04\0\0\0WAVE"), Some(Broken::NotVideo));
        assert_eq!(of(b""), Some(Broken::NotVideo));
    }
}
