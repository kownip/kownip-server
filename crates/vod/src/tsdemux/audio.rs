//! Finds the frames of an audio stream, and what they say about it.
use crate::{
    codec::{self, BitReader},
    media::{AudioInfo, CodecId},
};

/// The largest DTS frame that is taken with its extensions.
const MAX_DTS: usize = 128 << 10;

/// How a stream is cut into frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Framing {
    Adts,
    Latm,
    Ac3,
    Mpeg,
    Dts,
    /// One frame for each PES packet: the codecs that only ffmpeg reads.
    Pes,
}

/// What is at the start of the bytes at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// More bytes are needed.
    More,
    /// These bytes are in no frame.
    Skip(usize),
    /// A frame of `len` bytes, the first `head` of which are the transport's.
    Frame {
        head: usize,
        len: usize,
        samples: u32,
        rate: u32,
    },
}

/// The bytes that the sizes below look at.
const HEAD: usize = 7;

struct Header {
    head: usize,
    len: usize,
    samples: u32,
    rate: u32,
}

const AAC_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

fn adts_header(b: &[u8]) -> Option<Header> {
    if b[0] != 0xff || b[1] & 0xf6 != 0xf0 {
        return None;
    }
    let len = usize::from(b[3] & 3) << 11 | usize::from(b[4]) << 3 | usize::from(b[5] >> 5);
    let head = if b[1] & 1 == 1 { 7 } else { 9 };
    let rate = *AAC_RATES.get(usize::from(b[2] >> 2 & 15))?;
    (len > head).then_some(Header {
        head,
        len,
        samples: 1024 * (u32::from(b[6] & 3) + 1),
        rate,
    })
}

fn latm_header(b: &[u8]) -> Option<Header> {
    let len = 3 + (usize::from(b[1] & 0x1f) << 8 | usize::from(b[2]));
    // The rate is in the configuration; `Audio` puts it in.
    (b[0] == 0x56 && b[1] & 0xe0 == 0xe0 && len > 3).then_some(Header {
        head: 0,
        len,
        samples: 1024,
        rate: 0,
    })
}

const DOLBY_RATES: [u32; 4] = [48000, 44100, 32000, 0];

/// A syncframe of AC-3 or E-AC-3, and whether it starts an access unit.
fn dolby_header(b: &[u8]) -> Option<(Header, bool)> {
    if b[..2] != [0x0b, 0x77] {
        return None;
    }
    let bsid = b[5] >> 3;
    let code = usize::from(b[4] >> 6);
    if bsid <= 10 {
        const KBITS: [usize; 19] = [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
        ];
        let size = usize::from(b[4] & 63);
        let bits = *KBITS.get(size / 2)?;
        let words = match code {
            0 => bits * 2,
            1 => bits * 96000 / 44100 + size % 2,
            2 => bits * 3,
            _ => return None,
        };
        let header = Header {
            head: 0,
            len: words * 2,
            samples: 1536,
            rate: DOLBY_RATES[code] >> bsid.saturating_sub(8),
        };
        return Some((header, true));
    }
    let (kind, substream) = (b[2] >> 6, b[2] >> 3 & 7);
    if bsid > 16 || kind == 3 {
        return None;
    }
    let blocks = usize::from(b[4] >> 4 & 3);
    let (rate, samples) = if code == 3 {
        (DOLBY_RATES[blocks] / 2, 1536)
    } else {
        (DOLBY_RATES[code], [256, 512, 768, 1536][blocks])
    };
    let header = Header {
        head: 0,
        len: (usize::from(b[2] & 7) << 8 | usize::from(b[3])) * 2 + 2,
        samples,
        rate,
    };
    (rate != 0).then_some((header, kind != 1 && substream == 0))
}

/// The layer of an MPEG audio frame.
fn mpeg_layer(b: &[u8]) -> u8 {
    4 - (b[1] >> 1 & 3)
}

fn mpeg_header(b: &[u8]) -> Option<Header> {
    const V1: [[u32; 15]; 3] = [
        [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ],
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ],
    ];
    const V2: [[u32; 15]; 2] = [
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let (version, layer) = (b[1] >> 3 & 3, usize::from(mpeg_layer(b)));
    if b[0] != 0xff || b[1] & 0xe0 != 0xe0 || version == 1 || layer == 4 {
        return None;
    }
    let shift = match version {
        3 => 0,
        2 => 1,
        _ => 2,
    };
    let rate = *[44100u32, 48000, 32000].get(usize::from(b[2] >> 2 & 3))? >> shift;
    let index = usize::from(b[2] >> 4);
    let kbits = match shift {
        0 => V1[layer - 1].get(index),
        _ => V2[layer.min(2) - 1].get(index),
    };
    let bits = kbits.filter(|&&k| k > 0)? * 1000;
    let padding = u32::from(b[2] >> 1 & 1);
    let (samples, len) = match layer {
        1 => (384, (12 * bits / rate + padding) * 4),
        3 if shift > 0 => (576, 72 * bits / rate + padding),
        _ => (1152, 144 * bits / rate + padding),
    };
    Some(Header {
        head: 0,
        len: len as usize,
        samples,
        rate,
    })
}

/// A DTS frame: the core with the extension substreams behind it.
fn dts_step(data: &[u8], last: bool) -> Step {
    const EXTENSION: [u8; 4] = [0x64, 0x58, 0x20, 0x25];
    if data.len() < 16 {
        return Step::More;
    }
    if data[..4] != [0x7f, 0xfe, 0x80, 0x01] {
        return Step::Skip(1);
    }
    let Ok(core) = codec::parse_dts_core_header(data) else {
        return Step::Skip(1);
    };
    let mut len = core.frame_size as usize;
    loop {
        let rest = data.get(len..).unwrap_or(&[]);
        if rest.len() < 10 {
            if !last {
                return Step::More;
            }
            break;
        }
        if rest[..4] != EXTENSION {
            break;
        }
        let mut r = BitReader::new(&rest[4..10]);
        r.skip(10);
        let (head_bits, size_bits) = if r.get_one() == 1 { (12, 20) } else { (8, 16) };
        r.skip(head_bits);
        len += r.get(size_bits) as usize + 1;
        if len > MAX_DTS {
            return Step::Skip(1);
        }
    }
    if data.len() < len {
        return if last {
            Step::Skip(data.len())
        } else {
            Step::More
        };
    }
    Step::Frame {
        head: 0,
        len,
        samples: core.samples,
        rate: core.sample_rate,
    }
}

impl Framing {
    fn header(self, b: &[u8]) -> Option<Header> {
        match self {
            Framing::Adts => adts_header(b),
            Framing::Latm => latm_header(b),
            Framing::Mpeg => mpeg_header(b),
            Framing::Ac3 => dolby_header(b).map(|(header, _)| header),
            Framing::Dts | Framing::Pes => None,
        }
    }

    /// Looks at the start of `data`. A frame counts when another one follows it:
    /// a sync word is short, and the data can have one anywhere. `last`: no more
    /// data comes.
    pub fn step(self, data: &[u8], last: bool) -> Step {
        if self == Framing::Dts {
            return dts_step(data, last);
        }
        let short = if last {
            Step::Skip(data.len())
        } else {
            Step::More
        };
        if data.len() < HEAD {
            return short;
        }
        let Some(first) = self.header(data) else {
            return Step::Skip(1);
        };
        let ac3 = self == Framing::Ac3 && data[5] >> 3 <= 10;
        let mut len = first.len;
        // What is behind the frame and belongs to it, or not at all.
        let mut behind = 0;
        loop {
            let at = len + behind;
            let Some(next) = data.get(at..at + HEAD) else {
                if last && data.len() >= at {
                    break;
                }
                return short;
            };
            if self == Framing::Ac3 {
                match dolby_header(next) {
                    None => return Step::Skip(1),
                    Some((_, true)) => break,
                    // The channels over 5.1 of a Blu-ray stream follow an AC-3
                    // core. Such a track is the core.
                    Some((part, false)) if ac3 => behind += part.len,
                    Some((part, false)) => len += part.len,
                }
                if len + behind > MAX_DTS {
                    return Step::Skip(1);
                }
                continue;
            }
            if self.header(next).is_none() {
                return Step::Skip(1);
            }
            break;
        }
        Step::Frame {
            head: first.head,
            len,
            samples: first.samples,
            rate: first.rate,
        }
    }
}

/// What the first frame of a stream says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Format {
    pub codec: CodecId,
    pub extra_data: Vec<u8>,
    /// Bits per second; 0 when it is not known.
    pub bitrate: u32,
    pub info: AudioInfo,
}

impl Framing {
    /// `frame` is a whole frame with the bytes of the transport, or the first
    /// ones of a PES packet.
    pub fn format(self, codec: CodecId, frame: &[u8]) -> Option<Format> {
        let mut out = Format {
            codec,
            ..Format::default()
        };
        let info = &mut out.info;
        match self {
            Framing::Adts => {
                let header = adts_header(frame.get(..HEAD)?)?;
                info.sample_rate = header.rate;
                let (profile, rate) = (frame[2] >> 6, frame[2] >> 2 & 15);
                let layout = (frame[2] & 1) << 2 | frame[3] >> 6;
                (info.channels, info.channel_layout) = codec::aac_channels(layout);
                if layout == 0 {
                    // The channels stand in the first frame only, where no
                    // sample entry can say them: only ffmpeg reads that.
                    out.codec = CodecId::AACLatm;
                    info.channels = 2;
                } else {
                    info.object_type_id = 0x40;
                    let object = profile + 1;
                    out.extra_data = vec![object << 3 | rate >> 1, rate << 7 | layout << 3];
                }
            }
            Framing::Latm => {
                let (rate, channels) = latm_config(frame.get(3..)?).unwrap_or((48000, 2));
                (info.sample_rate, info.channels) = (rate, channels);
            }
            Framing::Mpeg => {
                let header = mpeg_header(frame.get(..HEAD)?)?;
                info.sample_rate = header.rate;
                info.channels = if frame[3] >> 6 == 3 { 1 } else { 2 };
                out.codec = if mpeg_layer(frame) == 3 {
                    info.object_type_id = if header.rate > 24000 { 0x6b } else { 0x69 };
                    CodecId::MP3
                } else {
                    CodecId::MP2
                };
            }
            Framing::Ac3 => {
                let ac3 = frame.get(5)? >> 3 <= 10;
                let found;
                if ac3 {
                    out.codec = CodecId::AC3;
                    found = codec::parse_ac3_frame(frame)?;
                    (info.channels, info.channel_layout) = codec::channels_from_dac3(&found.config);
                } else {
                    out.codec = CodecId::EAC3;
                    found = codec::parse_eac3_frame(frame)?;
                    (info.channels, info.channel_layout) = codec::channels_from_dec3(&found.config);
                }
                info.sample_rate = found.sample_rate;
                out.bitrate = found.bitrate;
                out.extra_data = found.config;
            }
            Framing::Dts => {
                let core = codec::parse_dts_core_header(frame).ok()?;
                (info.sample_rate, info.channels) = (core.sample_rate, core.channels);
                info.object_type_id = 0xa9;
            }
            Framing::Pes => {
                let found = match codec {
                    CodecId::TrueHD => truehd_format(frame),
                    CodecId::PCM => pcm_format(frame),
                    _ => None,
                };
                (info.sample_rate, info.channels) = found?;
            }
        }
        Some(out)
    }
}

/// Rate and channels of a LATM stream, from its first frame.
fn latm_config(frame: &[u8]) -> Option<(u32, u16)> {
    let mut r = BitReader::new(frame);
    // Its own configuration, in the version without extras, for one program.
    if r.get(2) != 0 {
        return None;
    }
    r.skip(1 + 6);
    if r.get(4 + 3) != 0 {
        return None;
    }
    let object = r.get(5);
    let index = r.get(4);
    let rate = match index {
        15 => r.get(24),
        _ => *AAC_RATES.get(index as usize)?,
    };
    let (channels, _) = codec::aac_channels(r.get(4) as u8);
    (!r.eof && object != 31 && channels > 0 && rate > 0).then_some((rate, channels))
}

/// Rate and channels of a TrueHD stream, from its major sync.
fn truehd_format(frame: &[u8]) -> Option<(u32, u16)> {
    let at = frame
        .windows(4)
        .position(|w| w == [0xf8, 0x72, 0x6f, 0xba])?;
    let info = u32::from_be_bytes(*frame.get(at + 4..)?.first_chunk()?);
    let base = if info >> 31 == 0 { 48000 } else { 44100 };
    let rate = base << (info >> 28 & 3);
    // The speakers of each bit of the assignment.
    const SPEAKERS: [u16; 13] = [2, 1, 1, 2, 2, 2, 2, 1, 1, 2, 2, 1, 1];
    let count = |bits: u32| {
        let set = SPEAKERS
            .iter()
            .enumerate()
            .filter(|(i, _)| bits >> i & 1 == 1);
        set.map(|(_, n)| n).sum::<u16>()
    };
    let channels = match (count(info & 0x1fff), count(info >> 15 & 31)) {
        (0, six) => six,
        (eight, _) => eight,
    };
    (channels > 0).then_some((rate, channels))
}

/// Rate and channels of Blu-ray PCM, from the header of its PES data.
fn pcm_format(frame: &[u8]) -> Option<(u32, u16)> {
    let head = *frame.get(2)?;
    let rate = match head & 15 {
        1 => 48000,
        4 => 96000,
        5 => 192_000,
        _ => return None,
    };
    let channels = [0, 1, 0, 2, 3, 3, 4, 4, 5, 6, 7, 8]
        .get(usize::from(head >> 4))
        .copied()?;
    (channels > 0).then_some((rate, channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adts(size: usize) -> Vec<u8> {
        let config = codec::parse_mp4a_config(&[0x11, 0x90]).unwrap();
        let mut out = codec::build_adts_header(Vec::new(), &config, size as u32);
        out.resize(size, 0x55);
        out
    }

    #[test]
    fn an_adts_frame_needs_the_next_one() {
        let two = [adts(100), adts(120)].concat();
        let frame = Step::Frame {
            head: 7,
            len: 100,
            samples: 1024,
            rate: 48000,
        };
        assert_eq!(Framing::Adts.step(&two, false), frame);
        assert_eq!(Framing::Adts.step(&two[..100], false), Step::More);
        assert_eq!(Framing::Adts.step(&two[..100], true), frame);
        assert_eq!(Framing::Adts.step(&two[1..], false), Step::Skip(1));
        let format = Framing::Adts.format(CodecId::AAC, &two).unwrap();
        assert_eq!(format.extra_data, [0x11, 0x90]);
        assert_eq!((format.info.channels, format.info.sample_rate), (2, 48000));
    }

    /// Any bytes: no panic, and a step always takes some.
    #[test]
    fn noise_never_stops_the_scan() {
        let mut state = 1u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        let heads: [&[u8]; 6] = [
            &[0xff, 0xf1],
            &[0x56, 0xe0],
            &[0x0b, 0x77],
            &[0xff, 0xfb],
            &[0x7f, 0xfe, 0x80, 0x01],
            &[0xf8, 0x72, 0x6f, 0xba],
        ];
        for round in 0..20_000 {
            let mut data = heads[round % heads.len()].to_vec();
            data.extend((0..round % 90).map(|_| noise()));
            for framing in [
                Framing::Adts,
                Framing::Latm,
                Framing::Ac3,
                Framing::Mpeg,
                Framing::Dts,
                Framing::Pes,
            ] {
                for codec in [CodecId::AAC, CodecId::TrueHD, CodecId::PCM] {
                    framing.format(codec, &data);
                }
                if framing != Framing::Pes {
                    assert_ne!(framing.step(&data, true), Step::Skip(0));
                }
            }
        }
    }
}
