//! The `dac3` and `dec3` boxes of an AC-3 or E-AC-3 stream, from its first
//! access unit (ETSI TS 102 366: 4.3, E.1.2, and F for the boxes). Matroska
//! stores no codec configuration for either.
use super::{BitReader, BitWriter};

const SYNC_WORD: u32 = 0x0b77;
const SAMPLE_RATES: [u32; 4] = [48000, 44100, 32000, 0];
/// The access unit of an 8-channel program has two or three substreams; the
/// boxes have room for 8 independent ones.
const MAX_SUBSTREAMS: usize = 8;

/// What the sample entry of a Dolby Digital track says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DolbyConfig {
    /// The payload of `dac3` or `dec3`.
    pub config: Vec<u8>,
    pub sample_rate: u32,
    /// Bits per second.
    pub bitrate: u32,
}

/// The `dac3` payload and rates of an AC-3 frame.
pub fn parse_ac3_frame(frame: &[u8]) -> Option<DolbyConfig> {
    const BITRATES: [u32; 19] = [
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
    ];
    let mut r = BitReader::new(frame);
    if r.get(16) != SYNC_WORD {
        return None;
    }
    r.skip(16);
    let fscod = r.get(2);
    let frmsizecod = r.get(6);
    let bsid = r.get(5);
    let bsmod = r.get(3);
    let acmod = r.get(3);
    if acmod & 1 != 0 && acmod != 1 {
        r.skip(2); // cmixlev
    }
    if acmod & 4 != 0 {
        r.skip(2); // surmixlev
    }
    if acmod == 2 {
        r.skip(2); // dsurmod
    }
    let lfeon = r.get_one();
    let sample_rate = SAMPLE_RATES[fscod as usize];
    let bitrate = *BITRATES.get(frmsizecod as usize / 2)?;
    if r.eof || sample_rate == 0 || bsid > 10 {
        return None;
    }
    let mut w = BitWriter::default();
    for (value, bits) in [
        (fscod, 2),
        (bsid, 5),
        (bsmod, 3),
        (acmod, 3),
        (lfeon, 1),
        (frmsizecod / 2, 5),
        (0, 5),
    ] {
        w.put(value, bits);
    }
    // bsid 9 and 10 halve and quarter the rate.
    let shift = bsid.saturating_sub(8);
    Some(DolbyConfig {
        config: w.bytes,
        sample_rate: sample_rate >> shift,
        bitrate: (bitrate * 1000) >> shift,
    })
}

#[derive(Default)]
struct Substream {
    fscod: u32,
    bsid: u32,
    bsmod: u32,
    acmod: u32,
    lfeon: u32,
    dependents: u32,
    chan_loc: u32,
}

/// The `dec3` payload and rates of an E-AC-3 access unit: every independent
/// substream and its dependent ones.
pub fn parse_eac3_frame(unit: &[u8]) -> Option<DolbyConfig> {
    let mut subs: Vec<Substream> = Vec::new();
    let mut joc = None;
    let (mut at, mut size, mut samples, mut sample_rate) = (0, 0, 0, 0);
    while unit.len() - at >= 6 {
        let Some(frame) = Eac3Frame::parse(&unit[at..]) else {
            break;
        };
        // The next access unit, when a block holds more than one.
        if frame.strmtyp != 1 && frame.substream == 0 && !subs.is_empty() {
            samples += frame.samples;
        } else if subs.is_empty() {
            samples = frame.samples;
            sample_rate = frame.sample_rate;
        }
        at += frame.size.min(unit.len() - at);
        size += frame.size;
        joc = joc.or(frame.joc);
        if frame.strmtyp == 1 {
            let parent = subs.last_mut()?;
            parent.dependents += 1;
            parent.chan_loc |= frame.chan_loc;
        } else if frame.substream as usize == subs.len() && subs.len() < MAX_SUBSTREAMS {
            subs.push(frame.config);
        }
    }
    if subs.is_empty() || samples == 0 {
        return None;
    }
    let bitrate = (size as u64 * 8 * u64::from(sample_rate) / u64::from(samples)) as u32;
    let mut w = BitWriter::default();
    w.put((bitrate / 1000).min(0x1fff), 13);
    w.put(subs.len() as u32 - 1, 3);
    for s in &subs {
        w.put(s.fscod, 2);
        w.put(s.bsid, 5);
        w.put(0, 2); // reserved, asvc
        w.put(s.bsmod, 3);
        w.put(s.acmod, 3);
        w.put(s.lfeon, 1);
        w.put(0, 3);
        w.put(s.dependents.min(15), 4);
        w.put(s.chan_loc, if s.dependents > 0 { 9 } else { 1 });
    }
    if let Some(complexity) = joc {
        w.put(1, 8);
        w.put(complexity, 8);
    }
    Some(DolbyConfig {
        config: w.bytes,
        sample_rate,
        bitrate,
    })
}

/// The number of objects a `dec3` box says its Atmos stream (joint object
/// coding) has; `None` for a stream without them.
pub fn atmos_objects(dec3: &[u8]) -> Option<u8> {
    let mut r = BitReader::new(dec3);
    r.skip(13);
    for _ in 0..=r.get(3) {
        r.skip(2 + 5 + 2 + 3 + 3 + 1 + 3);
        let dependents = r.get(4);
        r.skip(if dependents > 0 { 9 } else { 1 });
    }
    r.skip(7);
    let flag = r.get_one();
    let objects = r.get(8) as u8;
    (flag == 1 && !r.eof).then_some(objects)
}

struct Eac3Frame {
    strmtyp: u32,
    substream: u32,
    size: usize,
    samples: u32,
    sample_rate: u32,
    chan_loc: u32,
    config: Substream,
    joc: Option<u32>,
}

impl Eac3Frame {
    fn parse(data: &[u8]) -> Option<Self> {
        let mut r = BitReader::new(data);
        if r.get(16) != SYNC_WORD {
            return None;
        }
        let strmtyp = r.get(2);
        let substream = r.get(3);
        let size = (r.get(11) as usize + 1) * 2;
        let fscod = r.get(2);
        let numblkscod = r.get(2);
        let (sample_rate, blocks) = if fscod == 3 {
            (SAMPLE_RATES[numblkscod as usize] / 2, 6)
        } else {
            let blocks = [1, 2, 3, 6][numblkscod as usize];
            (SAMPLE_RATES[fscod as usize], blocks)
        };
        let acmod = r.get(3);
        let lfeon = r.get_one();
        let bsid = r.get(5);
        if r.eof || sample_rate == 0 || strmtyp == 3 || !(11..=16).contains(&bsid) {
            return None;
        }
        let dual = if acmod == 0 { 2 } else { 1 };
        for _ in 0..dual {
            r.skip(5); // dialnorm
            skip_if(&mut r, 8); // compr
        }
        let mut chan_loc = 0;
        if strmtyp == 1 && r.get_one() == 1 {
            let chanmap = r.get(16);
            // `chan_loc` bits 0 to 7 are the map's locations 5 to 12, which
            // count from the most significant bit; bit 8 is LFE2 (14).
            for bit in 0..8 {
                chan_loc |= (chanmap >> (10 - bit) & 1) << bit;
            }
            chan_loc |= (chanmap >> 1 & 1) << 8;
        }
        if r.get_one() == 1 {
            skip_mix_metadata(&mut r, strmtyp, acmod, lfeon, blocks);
        }
        let mut bsmod = 0;
        if r.get_one() == 1 {
            bsmod = r.get(3);
            r.skip(2);
            if acmod == 2 {
                r.skip(4);
            }
            if acmod >= 6 {
                r.skip(2);
            }
            for _ in 0..dual {
                skip_if(&mut r, 8);
            }
            if fscod < 3 {
                r.skip(1);
            }
        }
        if strmtyp == 0 && blocks != 6 {
            r.skip(1);
        }
        if strmtyp == 2 && (blocks == 6 || r.get_one() == 1) {
            r.skip(6);
        }
        let mut joc = None;
        if r.get_one() == 1 {
            let bytes = r.get(6) + 1;
            r.skip(7);
            if r.get_one() == 1 && bytes >= 2 {
                joc = Some(r.get(8));
            }
        }
        Some(Self {
            strmtyp,
            substream,
            size,
            samples: blocks * 256,
            sample_rate,
            chan_loc,
            config: Substream {
                fscod,
                bsid,
                bsmod,
                acmod,
                lfeon,
                ..Default::default()
            },
            // Past the end of a cut frame there is nothing to believe.
            joc: joc.filter(|_| !r.eof),
        })
    }
}

/// Skip a field of `bits` that a flag in front of it announces.
fn skip_if(r: &mut BitReader<'_>, bits: i64) {
    if r.get_one() == 1 {
        r.skip(bits);
    }
}

fn skip_mix_metadata(r: &mut BitReader<'_>, strmtyp: u32, acmod: u32, lfeon: u32, blocks: u32) {
    if acmod > 2 {
        r.skip(2);
        if acmod & 1 != 0 {
            r.skip(6);
        }
    }
    if acmod & 4 != 0 {
        r.skip(6);
    }
    if lfeon == 1 {
        skip_if(r, 5);
    }
    if strmtyp != 0 {
        return;
    }
    let dual = if acmod == 0 { 2 } else { 1 };
    for _ in 0..dual {
        skip_if(r, 6); // pgmscl
    }
    skip_if(r, 6); // extpgmscl
    match r.get(2) {
        1 => r.skip(5),
        2 => r.skip(12),
        3 => {
            let bytes = r.get(5) + 2;
            r.skip(i64::from(bytes) * 8);
        }
        _ => {}
    }
    if acmod < 2 {
        for _ in 0..dual {
            skip_if(r, 14); // paninfo
        }
    }
    if r.get_one() == 1 {
        for _ in 0..blocks {
            if blocks == 1 || r.get_one() == 1 {
                r.skip(5);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let digit = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
        (0..s.len()).step_by(2).map(digit).collect()
    }

    /// Frame heads of ffmpeg's encoders, and the boxes its MP4 muxer writes.
    #[test]
    fn a_frame_gives_the_box_that_ffmpeg_writes() {
        let ac3 = parse_ac3_frame(&hex("0b77d6d81e40ebf8403e")).unwrap();
        assert_eq!(ac3.config, hex("103de0"));
        assert_eq!((ac3.sample_rate, ac3.bitrate), (48000, 448_000));

        let unit = hex("0b77017f3f87c00020f820000200400003e01f007e1e1e01");
        let eac3 = parse_eac3_frame(&unit).unwrap();
        assert_eq!(eac3.config, hex("0600200f00"));
        assert_eq!((eac3.sample_rate, eac3.bitrate), (48000, 192_000));
        assert_eq!(atmos_objects(&eac3.config), None);
    }

    #[test]
    fn a_damaged_frame_gives_nothing() {
        for frame in [
            "",
            "0b",
            "0b77",
            "0b77ffffffffffffffff",
            "0b780000000000000000",
        ] {
            assert_eq!(parse_ac3_frame(&hex(frame)), None, "{frame}");
            assert_eq!(parse_eac3_frame(&hex(frame)), None, "{frame}");
        }
    }

    /// The box of a film with Atmos, as ffmpeg writes it.
    #[test]
    fn the_joc_extension_counts_the_atmos_objects() {
        assert_eq!(atmos_objects(&hex("2000200f000110")), Some(16));
        assert_eq!(atmos_objects(&hex("2000200f000010")), None);
        assert_eq!(atmos_objects(&hex("2000200f00")), None);
        assert_eq!(atmos_objects(&[]), None);
    }
}
