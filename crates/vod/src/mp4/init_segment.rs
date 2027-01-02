//! MP4 initialization segment writer.
#[derive(Default)]
pub(super) struct BoxWriter {
    pub buf: Vec<u8>,
}
impl BoxWriter {
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }
    pub fn zero(&mut self, n: usize) {
        self.buf.resize(self.buf.len() + n, 0);
    }
}
pub(super) fn put_header(buf: &mut [u8], at: usize, size: u32, name: &[u8]) {
    buf[at..at + 4].copy_from_slice(&size.to_be_bytes());
    buf[at + 4..at + 8].copy_from_slice(name);
}

use super::{stsd_synth, writer::InitSegmentParams};
use crate::{error::Error, media};
const FTYP_V1: &[u8] = b"\0\0\0\x18ftypisom\0\0\0\x01isomavc1";
const FTYP_V2: &[u8] = b"\0\0\0\x1cftypiso5\0\0\0\x01iso5dashmsix";
const HDLR_VIDEO: &[u8] =
    b"\0\0\0\x2dhdlr\0\0\0\0\0\0\0\0vide\0\0\0\0\0\0\0\0\0\0\0\0VideoHandler\0";
const HDLR_AUDIO: &[u8] =
    b"\0\0\0\x2dhdlr\0\0\0\0\0\0\0\0soun\0\0\0\0\0\0\0\0\0\0\0\0SoundHandler\0";
const DINF: &[u8] = b"\0\0\0\x24dinf\0\0\0\x1cdref\0\0\0\0\0\0\0\x01\0\0\0\x0curl \0\0\0\x01";
const VMHD: &[u8] = b"\0\0\0\x14vmhd\0\0\0\x01\0\0\0\0\0\0\0\0";
const SMHD: &[u8] = b"\0\0\0\x10smhd\0\0\0\0\0\0\0\0";
const FIXED_STBL: &[u8] = b"\0\0\0\x10stts\0\0\0\0\0\0\0\0\0\0\0\x10stsc\0\0\0\0\0\0\0\0\0\0\0\x14stsz\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x10stco\0\0\0\0\0\0\0\0";
impl BoxWriter {
    // port of mp4_init_segment_write_matrix (vod/mp4/mp4_init_segment.c:315)
    fn matrix(&mut self) {
        for x in [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 1 << 30] {
            self.u32(x);
        }
    }
    /// The matrix of a track whose picture of `width` x `height` is turned. The
    /// last row moves the turned picture back to the corner.
    fn picture_matrix(&mut self, o: media::Orientation, width: u16, height: u16) {
        let fixed = |n: i8| (i32::from(n) << 16) as u32;
        let back = |across: i8, down: i8| {
            let side = |n: i8, length: u16| if n < 0 { u32::from(length) } else { 0 };
            (side(across, width) + side(down, height)) << 16
        };
        for x in [
            fixed(o.a),
            fixed(o.b),
            0,
            fixed(o.c),
            fixed(o.d),
            0,
            back(o.a, o.c),
            back(o.b, o.d),
            1 << 30,
        ] {
            self.u32(x);
        }
    }
    // port of mp4_init_segment_write_trex_atom (vod/mp4/mp4_init_segment.c:300)
    fn trex(&mut self, id: u32) {
        self.u32(32);
        self.bytes(b"trex");
        for x in [0, id, 1, 0, 0, 0] {
            self.u32(x);
        }
    }
    fn mvhd(&mut self, timescale: u32, duration: u64, wide: bool) {
        if wide {
            self.u32(120);
            self.bytes(b"mvhd");
            self.u32(0x01000000);
            self.u64(0);
            self.u64(0);
            self.u32(timescale);
            self.u64(duration);
        } else {
            self.u32(108);
            self.bytes(b"mvhd");
            self.u32(0);
            self.u32(0);
            self.u32(0);
            self.u32(timescale);
            self.u32(duration as u32);
        }
        self.u32(0x10000);
        self.u16(0x100);
        self.u16(0);
        self.u32(0);
        self.u32(0);
        self.matrix();
        for _ in 0..6 {
            self.u32(0);
        }
        self.u32(u32::MAX);
    }
    fn tkhd(&mut self, id: u32, duration: u64, wide: bool, info: &media::MediaInfo) {
        if wide {
            self.u32(104);
            self.bytes(b"tkhd");
            self.u32(0x01000003);
            self.u64(0);
            self.u64(0);
            self.u32(id);
            self.u32(0);
            self.u64(duration);
        } else {
            self.u32(92);
            self.bytes(b"tkhd");
            self.u32(3);
            self.u32(0);
            self.u32(0);
            self.u32(id);
            self.u32(0);
            self.u32(duration as u32);
        }
        self.u32(0);
        self.u32(0);
        self.u32(0);
        self.u16(if info.media_type == media::MediaType::Audio {
            0x100
        } else {
            0
        });
        self.u16(0);
        let video = info
            .video
            .as_ref()
            .filter(|_| info.media_type == media::MediaType::Video);
        let (width, height) = video.map_or((0, 0), |v| (v.width, v.height));
        self.picture_matrix(
            video.map(|v| v.orientation).unwrap_or_default(),
            width,
            height,
        );
        self.u32((width as u32) << 16);
        self.u32((height as u32) << 16);
    }
    fn mdhd(&mut self, timescale: u32, duration: u64, wide: bool) {
        if wide {
            self.u32(44);
            self.bytes(b"mdhd");
            self.u32(0x01000000);
            self.u64(0);
            self.u64(0);
            self.u32(timescale);
            self.u64(duration);
        } else {
            self.u32(32);
            self.bytes(b"mdhd");
            self.u32(0);
            self.u32(0);
            self.u32(0);
            self.u32(timescale);
            self.u32(duration as u32);
        }
        self.u16(0);
        self.u16(0);
    }
    pub(super) fn begin(&mut self, name: &[u8; 4]) -> usize {
        let at = self.buf.len();
        self.u32(0);
        self.bytes(name);
        at
    }
    pub(super) fn end(&mut self, at: usize, name: &[u8; 4]) {
        let size = (self.buf.len() - at) as u32;
        put_header(&mut self.buf, at, size, name);
    }
}
// port of mp4_init_segment_build (vod/mp4/mp4_init_segment.c:941)
pub fn build_init_segment(p: &InitSegmentParams) -> Result<Vec<u8>, Error> {
    if p.tracks.is_empty() {
        return Err(Error::new("mp4: init segment needs at least one track"));
    }
    let timescale = p.tracks[0].media_info.timescale;
    if timescale == 0 {
        return Err(Error::new("mp4: first track timescale is zero"));
    }
    let duration = p.duration_millis * (timescale / 1000) as u64;
    let wide = duration > u32::MAX as u64;
    let mut blobs = Vec::with_capacity(p.tracks.len());
    for t in &p.tracks {
        if t.media_info.media_type != media::MediaType::Video
            && t.media_info.media_type != media::MediaType::Audio
        {
            return Err(Error::new(format!(
                "mp4: init segment does not support media type {}",
                t.media_info.media_type.0
            )));
        }
        blobs.push(if t.raw_stsd.is_empty() {
            stsd_synth::synth_stsd(&t.media_info)?
        } else {
            t.raw_stsd.clone()
        });
    }
    let mut w = BoxWriter::default();
    w.bytes(if p.version >= 2 { FTYP_V2 } else { FTYP_V1 });
    let moov = w.begin(b"moov");
    w.mvhd(timescale, duration, wide);
    let mvex = w.begin(b"mvex");
    for i in 0..p.tracks.len() {
        w.trex((i + 1) as u32);
    }
    w.end(mvex, b"mvex");
    for (i, t) in p.tracks.iter().enumerate() {
        let trak = w.begin(b"trak");
        w.tkhd((i + 1) as u32, duration, wide, &t.media_info);
        let mdia = w.begin(b"mdia");
        w.mdhd(timescale, duration, wide);
        let video = t.media_info.media_type == media::MediaType::Video;
        w.bytes(if video { HDLR_VIDEO } else { HDLR_AUDIO });
        let minf = w.begin(b"minf");
        w.bytes(if video { VMHD } else { SMHD });
        w.bytes(DINF);
        let stbl = w.begin(b"stbl");
        w.bytes(&blobs[i]);
        w.bytes(FIXED_STBL);
        w.end(stbl, b"stbl");
        w.end(minf, b"minf");
        w.end(mdia, b"mdia");
        w.end(trak, b"trak");
    }
    w.end(moov, b"moov");
    Ok(w.buf)
}
