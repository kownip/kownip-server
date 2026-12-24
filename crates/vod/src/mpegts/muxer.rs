use super::{
    assign_streams, pat_pmt_header, write_pcr, write_pts, AnnexB, Stream, INITIAL_DTS, INITIAL_PCR,
    PACKET_SIZE, PCR_PID,
};
use crate::{
    codec,
    error::{Error, Result},
    media::{self, CodecId, MediaType},
};

const HLS_DELAY_HALF: u64 = 63000 / 2;
/// The most bytes of parameter sets that the key frames of one segment repeat.
const MAX_PARAMETER_SET_BYTES: u64 = 64 << 20;
const AUDIO_BUFFER_SIZE: usize = 15 * 184 + 170;

pub struct InTrack<'a> {
    pub info: media::MediaInfo,
    pub frames: Vec<media::Frame>,
    pub base: u64,
    /// The bytes of a frame, borrowed from the segment's samples.
    pub read: Box<dyn Fn(&media::Frame) -> Result<&'a [u8]> + 'a>,
}

struct OutStream {
    stream: Stream,
    cc: u8,
    buf: Vec<u8>,
    flushed: usize,
    cur_dts: u64,
    cur_pts: u64,
    has_group: bool,
    annex: Option<AnnexB>,
    adts: Option<codec::Mp4aConfig>,
}

/// The adaptation field that pads a packet by `stuff` bytes: its length, the
/// flags and 0xff.
fn push_stuffing(out: &mut Vec<u8>, stuff: usize) {
    out.push((stuff - 1) as u8);
    if stuff >= 2 {
        out.push(0);
        out.resize(out.len() + stuff - 2, 0xff);
    }
}

/// Writes one PES packet of `payload` into `out` as TS packets of `stream`.
fn emit_group(
    stream: &Stream,
    cc: &mut u8,
    out: &mut Vec<u8>,
    dts: u64,
    pts: u64,
    payload: &[u8],
    last: bool,
) {
    let video = stream.media_type == MediaType::Video;
    let len = 8 + payload.len() + if video { 5 } else { 0 };
    let pes_len = if len > 0xffff { 0 } else { len };
    let pcr = stream.pid == PCR_PID;
    let pes_header = 9 + 5 + if video { 5 } else { 0 };
    // The first packet: the TS header, the PCR, the PES header, then as much
    // of the payload as fits. The stuffing of a short packet goes into the
    // adaptation field, before the PES header.
    let room = PACKET_SIZE - 4 - if pcr { 8 } else { 0 } - pes_header;
    let n = payload.len().min(room);
    let stuff = room - n;
    out.extend_from_slice(&[
        0x47,
        (stream.pid >> 8) as u8 | 0x40,
        stream.pid as u8,
        0x10 | (*cc & 15) | if pcr || stuff > 0 { 0x20 } else { 0 },
    ]);
    *cc = cc.wrapping_add(1);
    if pcr {
        out.extend_from_slice(&[7 + stuff as u8, 0x10]);
        write_pcr(out, dts + INITIAL_PCR);
        out.resize(out.len() + stuff, 0xff);
    } else if stuff > 0 {
        push_stuffing(out, stuff);
    }
    let flags = if video { 0xc0 } else { 0x80 };
    out.extend_from_slice(&[
        0,
        0,
        1,
        stream.sid,
        (pes_len >> 8) as u8,
        pes_len as u8,
        0x84,
        flags,
        if video { 10 } else { 5 },
    ]);
    write_pts(out, (flags >> 6) as u32, pts + INITIAL_DTS);
    if video {
        write_pts(out, 1, dts + INITIAL_DTS);
    }
    out.extend_from_slice(&payload[..n]);
    for chunk in payload[n..].chunks(PACKET_SIZE - 4) {
        let stuff = PACKET_SIZE - 4 - chunk.len();
        out.extend_from_slice(&[
            0x47,
            (stream.pid >> 8) as u8,
            stream.pid as u8,
            0x10 | (*cc & 15) | if stuff > 0 { 0x20 } else { 0 },
        ]);
        *cc = cc.wrapping_add(1);
        if stuff > 0 {
            push_stuffing(out, stuff);
        }
        out.extend_from_slice(chunk);
    }
    if last {
        while *cc & 15 != 0 {
            let start = out.len();
            out.extend_from_slice(&[
                0x47,
                (stream.pid >> 8) as u8,
                stream.pid as u8,
                0x30 | (*cc & 15),
                183,
                0,
            ]);
            *cc = cc.wrapping_add(1);
            out.resize(start + PACKET_SIZE, 0xff);
        }
    }
}

/// The TS bytes of `payload` bytes of PES payload in `groups` PES packets, at
/// most: every packet carries 184 bytes or more of headers and payload.
fn packets_size(payload: u64, groups: u64) -> u64 {
    (payload + groups * 32).div_ceil(PACKET_SIZE as u64 - 4) * PACKET_SIZE as u64
        + groups * PACKET_SIZE as u64
}

/// The bytes of `frames` frames of one track in a segment, at most: a PES
/// packet for each video frame, and for each 2 KB or so of audio.
pub fn segment_size(payload: u64, frames: u64, video: bool) -> u64 {
    let groups = if video {
        frames
    } else {
        frames.min(payload / 2048 + 1)
    };
    packets_size(payload + frames * 7, groups)
}

impl OutStream {
    fn emit_group(&mut self, out: &mut Vec<u8>, dts: u64, pts: u64, payload: &[u8], last: bool) {
        emit_group(&self.stream, &mut self.cc, out, dts, pts, payload, last);
    }
    fn flush_audio(&mut self, out: &mut Vec<u8>, last: bool) {
        if self.flushed == 0 {
            return;
        }
        emit_group(
            &self.stream,
            &mut self.cc,
            out,
            self.cur_dts,
            self.cur_pts,
            &self.buf[..self.flushed],
            last,
        );
        self.buf.drain(..self.flushed);
        self.flushed = 0;
        if self.buf.is_empty() {
            self.has_group = false;
        }
    }
    fn audio_frame(&mut self, out: &mut Vec<u8>, dts: u64, pts: u64, raw: &[u8], last: bool) {
        let need = raw.len()
            + if self.adts.is_some() {
                codec::SIZEOF_ADTS_FRAME_HEADER
            } else {
                0
            };
        if self.buf.len() + need > AUDIO_BUFFER_SIZE {
            self.flush_audio(out, false);
            if self.buf.len() + need > AUDIO_BUFFER_SIZE {
                let mut payload = if let Some(cfg) = &self.adts {
                    codec::build_adts_header(
                        Vec::new(),
                        cfg,
                        (raw.len() + codec::SIZEOF_ADTS_FRAME_HEADER) as u32,
                    )
                } else {
                    Vec::new()
                };
                payload.extend_from_slice(&self.buf);
                payload.extend_from_slice(raw);
                self.buf.clear();
                self.flushed = 0;
                self.has_group = false;
                self.emit_group(out, dts, pts, &payload, last);
                return;
            }
        }
        if !self.has_group {
            self.cur_dts = dts;
            self.cur_pts = pts;
            self.has_group = true;
        }
        if let Some(cfg) = &self.adts {
            self.buf = codec::build_adts_header(
                std::mem::take(&mut self.buf),
                cfg,
                (raw.len() + codec::SIZEOF_ADTS_FRAME_HEADER) as u32,
            );
        }
        self.buf.extend_from_slice(raw);
        self.flushed = self.buf.len();
        if last {
            self.flush_audio(out, true);
        }
    }
}

pub fn build_segment(tracks: &[InTrack<'_>], segment_index: u32) -> Result<Vec<u8>> {
    let mtracks: Vec<_> = tracks
        .iter()
        .map(|track| media::Track {
            media_info: track.info.clone(),
            ..Default::default()
        })
        .collect();
    let streams = assign_streams(&mtracks);
    let mut out = pat_pmt_header(&streams, segment_index);
    let mut size = out.len() as u64;
    let mut enc = Vec::with_capacity(tracks.len());
    for (track, stream) in tracks.iter().zip(streams) {
        let annex = if track.info.media_type == MediaType::Video {
            let annex = AnnexB::new(&track.info)?;
            let keys = track.frames.iter().filter(|f| f.key_frame != 0).count();
            let parameter_sets = (annex.extra_len() * keys) as u64;
            if parameter_sets > MAX_PARAMETER_SET_BYTES {
                return Err(Error::new("mpegts: the parameter sets are too large"));
            }
            // Each frame gains an access unit delimiter and start codes.
            let frames = track.frames.len() as u64;
            let samples: u64 = track.frames.iter().map(|f| f.size as u64).sum();
            size += packets_size(samples + parameter_sets + frames * 16, frames);
            Some(annex)
        } else {
            None
        };
        let adts =
            if track.info.media_type != MediaType::Video && track.info.codec_id == CodecId::AAC {
                Some(codec::parse_mp4a_config(&track.info.extra_data)?)
            } else {
                None
            };
        if track.info.media_type != MediaType::Video {
            let samples: u64 = track.frames.iter().map(|f| f.size as u64).sum();
            let frames = track.frames.len() as u64;
            let adts = if adts.is_some() { frames * 7 } else { 0 };
            size += packets_size(samples + adts, frames);
        }
        enc.push(OutStream {
            stream,
            cc: 0,
            buf: Vec::new(),
            flushed: 0,
            cur_dts: 0,
            cur_pts: 0,
            has_group: false,
            annex,
            adts,
        });
    }
    // An estimate that is rarely short, so the segment is not copied as it grows.
    out.reserve(size as usize);
    let mut payload = Vec::new();
    let mut indices = vec![0; tracks.len()];
    let mut next: Vec<_> = tracks.iter().map(|track| track.base).collect();
    loop {
        let selected = (0..tracks.len())
            .filter(|&i| indices[i] < tracks[i].frames.len())
            .min_by_key(|&i| next[i]);
        let Some(i) = selected else { break };
        let f = &tracks[i].frames[indices[i]];
        let dts = next[i];
        let pts = dts + f.pts_delay as u64;
        next[i] += f.duration as u64;
        indices[i] += 1;
        let last = indices[i] >= tracks[i].frames.len();
        if tracks[i].info.media_type == MediaType::Video {
            for j in 0..tracks.len() {
                if j != i
                    && tracks[j].info.media_type != MediaType::Video
                    && enc[j].has_group
                    && enc[j].flushed > 0
                    && dts > enc[j].cur_dts + HLS_DELAY_HALF
                {
                    enc[j].flush_audio(&mut out, false);
                }
            }
        }
        let raw = (tracks[i].read)(f)?;
        if tracks[i].info.media_type == MediaType::Video {
            enc[i]
                .annex
                .as_ref()
                .unwrap()
                .transform_into(raw, f.key_frame != 0, &mut payload)?;
            enc[i].emit_group(&mut out, dts, pts, &payload, last);
        } else {
            enc[i].audio_frame(&mut out, dts, pts, raw, last);
        }
    }
    Ok(out)
}
