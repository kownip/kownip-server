//! Files with chapters, box by box: the ones the encoders write, and damaged
//! ones.
use super::*;

fn bx(name: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (payload.len() as u32 + 8).to_be_bytes();
    [&size, &name[..], payload].concat()
}
fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}
fn table(name: &[u8; 4], rows: &[&[u32]]) -> Vec<u8> {
    let head = words(&[0, rows.len() as u32]);
    bx(name, &[head, words(&rows.concat())].concat())
}

/// `chpl` of version 1, as ffmpeg and HandBrake write it: seconds and titles.
fn chpl(chapters: &[(u64, &str)]) -> Vec<u8> {
    let mut p = words(&[1 << 24, 0]);
    p.push(chapters.len() as u8);
    for (seconds, title) in chapters {
        p.extend((seconds * 10_000_000).to_be_bytes());
        p.push(title.len() as u8);
        p.extend(title.as_bytes());
    }
    bx(b"udta", &bx(b"chpl", &p))
}

fn sample(text: &[u8]) -> Vec<u8> {
    // A text sample can end with style boxes.
    let style = bx(b"encd", &words(&[0x100]));
    [&(text.len() as u16).to_be_bytes(), text, &style].concat()
}

/// A film whose video track names track 9 as its chapters: `samples` with their
/// durations at 600 ticks a second, in chunks of two. `kind` is the handler of that
/// track, and `udta` a box of the moov.
struct Film {
    samples: Vec<(u32, Vec<u8>)>,
    kind: [u8; 4],
    udta: Vec<u8>,
}

impl Film {
    fn new(samples: &[(u32, &[u8])]) -> Self {
        Film {
            samples: samples.iter().map(|(d, t)| (*d, sample(t))).collect(),
            kind: *b"text",
            udta: Vec::new(),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = bx(b"ftyp", b"M4V \0\0\0\0");
        let (mut mdat, mut chunks) = (Vec::new(), Vec::new());
        for pair in self.samples.chunks(2) {
            mdat.extend(b"video between the chunks");
            chunks.push((out.len() + 8 + mdat.len()) as u32);
            pair.iter().for_each(|(_, s)| mdat.extend(s));
        }
        out.extend(bx(b"mdat", &mdat));

        let tkhd = |id| bx(b"tkhd", &[words(&[0, 0, 0, id]), vec![0; 68]].concat());
        let video = [tkhd(1), bx(b"tref", &bx(b"chap", &words(&[7, 9])))].concat();
        let row = |v: &u32| words(&[*v]);
        let sizes: Vec<_> = self.samples.iter().map(|(_, s)| s.len() as u32).collect();
        let durations: Vec<_> = self.samples.iter().map(|(d, _)| [1, *d]).collect();
        let durations: Vec<_> = durations.iter().map(|d| &d[..]).collect();
        let chunks: Vec<_> = chunks.chunks(1).collect();
        let stbl = [
            table(b"stts", &durations),
            table(b"stsc", &[&[1, 2, 1]]),
            bx(
                b"stsz",
                &[
                    words(&[0, 0, sizes.len() as u32]),
                    sizes.iter().flat_map(row).collect(),
                ]
                .concat(),
            ),
            table(b"stco", &chunks),
        ];
        let hdlr = [&[0; 8], &self.kind[..], &[0; 12]].concat();
        let mdia = [
            bx(b"mdhd", &words(&[0, 0, 0, 600, 0, 0])),
            bx(b"hdlr", &hdlr),
            bx(b"minf", &bx(b"stbl", &stbl.concat())),
        ];
        let text = [tkhd(9), bx(b"mdia", &mdia.concat())].concat();
        let moov = [
            bx(b"mvhd", &[0; 100]),
            bx(b"trak", &video),
            bx(b"trak", &text),
            self.udta.clone(),
        ];
        out.extend(bx(b"moov", &moov.concat()));
        out
    }
}

/// The chapters, and the bytes read for them.
fn read(file: &[u8]) -> (Vec<(u64, u64, String)>, usize) {
    let mut bytes = 0;
    let chapters = read_chapters(file.len() as i64, |off, buf| {
        bytes += buf.len();
        buf.copy_from_slice(&file[off as usize..off as usize + buf.len()]);
        true
    });
    let chapters = chapters.into_iter();
    let chapters = chapters.map(|c| {
        (
            c.start_ms,
            c.end_ms,
            String::from_utf8_lossy(&c.title.0).into_owned(),
        )
    });
    (chapters.collect(), bytes)
}

fn want(chapters: &[(u64, u64, &str)]) -> Vec<(u64, u64, String)> {
    let chapters = chapters.iter();
    chapters.map(|(s, e, t)| (*s, *e, t.to_string())).collect()
}

#[test]
fn the_text_track_gives_times_and_titles() {
    let utf16: Vec<u8> = [0xfe, 0xff, 0x4e, 0x8c].to_vec();
    let film = Film::new(&[
        (300, b""),
        (600, b"Opening"),
        (900, "Épisode".as_bytes()),
        (601, &utf16),
        (600, &[0xff, 0xfe, 0x8c, 0x4e]),
    ]);
    assert_eq!(
        read(&film.bytes()).0,
        want(&[
            (500, 1500, "Opening"),
            (1500, 3000, "Épisode"),
            (3000, 4001, "二"),
            (4001, 5001, "二"),
        ])
    );
}

#[test]
fn a_track_of_pictures_is_not_a_chapter_list() {
    let mut film = Film::new(&[(600, b"Opening")]);
    film.kind = *b"vide";
    assert!(read(&film.bytes()).0.is_empty());
}

/// The list has the exact starts; ffmpeg moves the first sample of its text
/// track to 0. It also needs no read of the media data.
#[test]
fn the_list_wins_over_the_text_track() {
    let mut film = Film::new(&[(1200, b"Opening"), (600, b"Credits")]);
    film.udta = chpl(&[(2, "Credits"), (1, "Opening")]);
    let file = film.bytes();
    let (chapters, _) = read(&file);
    assert_eq!(
        chapters,
        want(&[(1000, 0, "Opening"), (2000, 0, "Credits")])
    );
    // The ftyp box has 16 bytes.
    let mdat = 24..16 + i64::from(be32(&file[16..]));
    read_chapters(file.len() as i64, |off, buf| {
        assert!(!mdat.contains(&off), "read the media data at {off}");
        buf.copy_from_slice(&file[off as usize..off as usize + buf.len()]);
        true
    });
}

#[test]
fn a_file_without_chapters_has_none() {
    let mut film = Film::new(&[]);
    assert!(read(&film.bytes()).0.is_empty());
    film.udta = chpl(&[]);
    assert!(read(&film.bytes()).0.is_empty());
    assert!(read(&[]).0.is_empty());
}

/// Every cut and every changed byte ends without a panic, a read outside the
/// file, or a read of more than some copies of it.
#[test]
fn a_damaged_file_is_read_within_bounds() {
    let mut film = Film::new(&[(600, b"One"), (600, b"Two"), (600, b"Three")]);
    let without = film.bytes();
    film.udta = chpl(&[(0, "One"), (1, "Two")]);
    for good in [without, film.bytes()] {
        for at in 0..good.len() {
            read(&good[..at]);
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let (chapters, bytes) = read(&bad);
                assert!(chapters.len() <= MAX_CHAPTERS);
                assert!(bytes < 40 * bad.len() + 64, "byte {at} = {value}: {bytes}");
            }
        }
    }
}
