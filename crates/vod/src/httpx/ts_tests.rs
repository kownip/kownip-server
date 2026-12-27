//! Transport streams as sources. The files are the engine's own TS segments of
//! the MP4 corpus, put behind each other, so what a file must give is known.
use super::*;
use crate::{
    context::Context,
    error::{Error, Result, EOF},
    gotime::Time,
    media::{self, CodecId, Packing, Track},
    source::{with_read_context, File, Id, Source},
    tsdemux::{Scanner, TsInput, ERR_NO_STREAMS, ERR_ON_DEMAND},
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

/// The same bytes for every id.
#[derive(Clone)]
struct Memory {
    data: Arc<Vec<u8>>,
    reads: Arc<AtomicU64>,
    /// The bytes handed out.
    bytes: Arc<AtomicU64>,
    on_demand: bool,
    /// What to do at this many reads, which then fails.
    stop: Option<(u64, Arc<dyn Fn() + Send + Sync>)>,
}

impl Memory {
    fn new(data: Vec<u8>) -> Self {
        Self {
            data: Arc::new(data),
            reads: Arc::default(),
            bytes: Arc::default(),
            on_demand: false,
            stop: None,
        }
    }
}

impl Source for Memory {
    fn open(&self, _: &Context, _: &Id) -> Result<Box<dyn File>> {
        Ok(Box::new(self.clone()))
    }
}

impl File for Memory {
    fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
        let count = self.reads.fetch_add(1, Ordering::Relaxed);
        if let Some((at, stop)) = &self.stop {
            if count == *at {
                stop();
                return (0, Some(Error::new("the read was given up")));
            }
        }
        let data = self.data.get(off as usize..).unwrap_or_default();
        let n = data.len().min(p.len());
        p[..n].copy_from_slice(&data[..n]);
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        (n, (n < p.len()).then(|| EOF.clone()))
    }
    fn close(&self) -> Result<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.data.len() as i64
    }
    fn mod_time(&self) -> Time {
        Time::zero()
    }
    fn version(&self) -> String {
        "1".into()
    }
    fn on_demand(&self) -> bool {
        self.on_demand
    }
}

fn engine(source: impl Source + 'static) -> Arc<Engine> {
    Arc::new(Engine::new(Arc::new(source), 4000).unwrap())
}

fn get(engine: &Arc<Engine>, path: &str) -> Response {
    engine.handle_request(&Request {
        method: "GET".into(),
        path: path.into(),
        ..Default::default()
    })
}

/// A corpus file and the transport stream made from it. `None` without the
/// corpus.
fn broadcast(name: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let corpus = std::env::var_os("VOD_TEST_CORPUS")?;
    let mp4 = std::fs::read(std::path::Path::new(&corpus).join(name)).unwrap();
    let engine = engine(Memory::new(mp4.clone()));
    let mut ts = Vec::new();
    for n in 1.. {
        let segment = get(&engine, &format!("/hls/a/seg-{n}-v1-a1.ts"));
        if segment.status != 200 {
            break;
        }
        ts.extend(segment.body);
    }
    assert!(ts.len() > 100_000);
    Some((mp4, ts))
}

fn scan(data: &[u8]) -> Result<Vec<Track>> {
    scan_file(&Memory::new(data.to_vec()))
}

fn scan_file(file: &dyn File) -> Result<Vec<Track>> {
    let counters = ReadCounters::default();
    let mut head = vec![0; 4096.min(file.size() as usize)];
    file.read_at(&mut head, 0);
    let mut scanner = Scanner::open(&counters, file, &head)?;
    scanner.run(&counters, file)?;
    Ok(scanner.finish()?.tracks)
}

/// The frames of a track, without the units of the sample entry (parameter sets,
/// for HEVC also SEI) that a stream repeats.
fn frames(data: &[u8], track: &Track) -> Vec<Vec<u8>> {
    let info = &track.media_info;
    let frames = track.frames.iter().map(|frame| {
        let from = frame.offset as usize;
        let stored = &data[from..from + frame.size as usize];
        let unpacked = info.packing.unpack(frame.offset, stored, usize::MAX);
        let frame = unpacked.unwrap().into_owned();
        match info.codec_id {
            CodecId::AVC | CodecId::HEVC => without_sets(&frame, info.codec_id),
            _ => frame,
        }
    });
    frames.collect()
}

fn without_sets(mut frame: &[u8], codec: CodecId) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some((len, rest)) = frame.split_first_chunk::<4>() {
        let (unit, next) = rest.split_at(u32::from_be_bytes(*len) as usize);
        let set = match codec {
            CodecId::AVC => matches!(unit[0] & 31, 7 | 8),
            _ => matches!(unit[0] >> 1 & 63, 32..=34 | 39),
        };
        if !set {
            out.extend_from_slice(unit);
        }
        frame = next;
    }
    out
}

/// The presentation times of a track in ms, from its first frame on.
fn times(track: &Track) -> Vec<i64> {
    let mut dts = 0;
    let times = track.frames.iter().map(|frame| {
        let at = dts + u64::from(frame.pts_delay);
        dts += u64::from(frame.duration);
        media::rescale_time(at, track.media_info.timescale, 1000) as i64
    });
    let times: Vec<_> = times.collect();
    times.iter().map(|time| time - times[0]).collect()
}

#[test]
fn a_stream_has_the_frames_it_was_made_from() {
    for name in ["avc_aac.mp4", "avc_ac3.mp4", "hevc_aac.mp4"] {
        let Some((mp4, ts)) = broadcast(name) else {
            return;
        };
        // Blu-ray has four bytes before each packet.
        let packets = ts
            .chunks(188)
            .map(|p| [&[0x12, 0x34, 0x56, 0x78], p].concat());
        let m2ts = packets.collect::<Vec<_>>().concat();
        let source = engine(Memory::new(mp4.clone()));
        let source = source
            .load_asset_id(&Context::background(), &"a".into())
            .unwrap();
        for data in [&ts, &m2ts] {
            let tracks = scan(data).unwrap();
            for (want, got) in source.asset().tracks.iter().zip(&tracks) {
                let what = format!("{name} {:?}", want.media_info.media_type);
                assert_eq!(got.media_info.codec_id, want.media_info.codec_id, "{what}");
                assert_eq!(got.key_frame_count, want.key_frame_count, "{what}");
                assert!(frames(data, got) == frames(&mp4, want), "{what}: frames");
                let late = times(got).into_iter().zip(times(want));
                let late = late.map(|(a, b)| (a - b).abs()).max();
                assert!(late.unwrap() <= 1, "{what}: {late:?} ms off");
            }
            assert_eq!(tracks.len(), source.asset().tracks.len());
        }
    }
}

/// The served timeline does not depend on where a file is entered.
#[test]
fn it_plays_from_the_start_to_the_end_and_out_of_order() {
    let Some((_, ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    let engine = engine(Memory::new(ts));
    let playlist = get(&engine, "/hlsfmp4/a/index-v1-a1.m3u8");
    assert_eq!(playlist.status, 200);
    let playlist = String::from_utf8(playlist.body).unwrap();
    assert!(playlist.contains("#EXT-X-ENDLIST"), "{playlist}");
    let count = playlist.matches("#EXTINF").count();
    assert!(count > 1);
    for kind in ["hlsfmp4/a/seg-#-v1-a1.m4s", "hls/a/seg-#-v1-a1.ts"] {
        for n in (1..=count).rev() {
            let path = format!("/{}", kind.replace('#', &n.to_string()));
            assert_eq!(get(&engine, &path).status, 200, "{path}");
        }
        let past = format!("/{}", kind.replace('#', &(count + 1).to_string()));
        assert_eq!(get(&engine, &past).status, 404);
    }
    let master = get(&engine, "/hls/a/master.m3u8").body;
    let master = String::from_utf8(master).unwrap();
    assert!(
        master.contains("avc1.") && master.contains("mp4a.40.2"),
        "{master}"
    );
}

/// Adds `by` to every time stamp and program clock of a stream.
fn shifted(ts: &[u8], by: u64) -> Vec<u8> {
    let mut out = ts.to_vec();
    let add = |b: &mut [u8]| {
        let old = u64::from(b[0] >> 1 & 7) << 30
            | u64::from(b[1]) << 22
            | u64::from(b[2] >> 1) << 15
            | u64::from(b[3]) << 7
            | u64::from(b[4] >> 1);
        let new = (old + by) % (1 << 33);
        b[0] = b[0] & 0xf1 | (new >> 29) as u8 & 0xe;
        b[1] = (new >> 22) as u8;
        b[2] = (new >> 14) as u8 | 1;
        b[3] = (new >> 7) as u8;
        b[4] = (new << 1) as u8 | 1;
    };
    for packet in out.chunks_mut(188).filter(|p| p[1] & 0x40 != 0) {
        let start = match packet[3] >> 4 & 3 {
            1 => 4,
            3 => 5 + usize::from(packet[4]),
            _ => continue,
        };
        let pes = &mut packet[start..];
        if pes.len() > 19 && pes[..3] == [0, 0, 1] && pes[7] & 0x80 != 0 {
            add(&mut pes[9..14]);
            if pes[7] & 0x40 != 0 {
                add(&mut pes[14..19]);
            }
        }
    }
    out
}

/// The engine's segments start at 10 s, so with this the counter starts again 3 s
/// into the file. Whole ms, as the tracks start at one.
const NEARLY_ROUND: u64 = ((1 << 33) - 13 * 90_000) / 90 * 90;

#[test]
fn a_clock_that_starts_again_changes_nothing() {
    let Some((_, ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    let plain = scan(&ts).unwrap();
    let wrapped = shifted(&ts, NEARLY_ROUND);
    let tracks = scan(&wrapped).unwrap();
    let table = |tracks: &[Track]| {
        let of = |t: &Track| (t.first_frame_time_offset, t.frames.clone());
        tracks.iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(table(&tracks), table(&plain));

    // ffmpeg gets a file with one clock and the same frames.
    let Packing::Ts(packing) = &tracks[0].media_info.packing else {
        panic!("a transport stream");
    };
    assert_eq!(packing.layout.input_zero_ms(), 10_000);
    let input = TsInput::wrap(Arc::new(Memory::new(wrapped)), &packing.layout);
    let again = scan_file(&*input).unwrap();
    assert_eq!(table(&again), table(&plain));
    let Packing::Ts(packing) = &again[0].media_info.packing else {
        panic!("a transport stream");
    };
    assert_eq!(packing.layout.zero, 900_000);
    assert!(packing.layout.clocks.iter().all(|c| c.delta == 0));

    // A read gives the same bytes wherever it starts and ends.
    let mut whole = vec![0; input.size() as usize];
    assert_eq!(input.read_at(&mut whole, 0).0, whole.len());
    for (from, len) in [(0, 1), (5, 10), (190, 187), (187, 5000), (376, 188)] {
        let mut part = vec![0; len];
        assert_eq!(input.read_at(&mut part, from as i64).0, len);
        assert!(part == whole[from..from + len], "{from} {len}");
    }
    let mut end = vec![0; 500];
    let (n, error) = input.read_at(&mut end, input.size() - 100);
    assert!(n == 100 && error.is_some());
    assert!(end[..100] == whole[whole.len() - 100..]);
}

#[test]
fn a_file_without_its_start_or_end_plays_what_is_there() {
    let Some((_, ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    let whole = scan(&ts).unwrap();
    for part in [&ts[ts.len() / 3 + 77..], &ts[..ts.len() / 2 + 77]] {
        let tracks = scan(part).unwrap();
        assert_eq!(tracks.len(), whole.len());
        for (track, whole) in tracks.iter().zip(&whole) {
            assert!(track.frames.len() < whole.frames.len());
            assert!(track.frames[0].key_frame != 0);
        }
        let engine = engine(Memory::new(part.to_vec()));
        for n in 1..=2 {
            let path = format!("/hlsfmp4/a/seg-{n}-v1-a1.m4s");
            assert_eq!(get(&engine, &path).status, 200, "{path}");
        }
    }
}

struct Noise(u64);
impl Noise {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % below
    }
}

/// Whatever is in a file, a request ends with an answer.
#[test]
fn damage_gives_an_answer() {
    let Some((_, ts)) = broadcast("avc_ac3.mp4") else {
        return;
    };
    let ts = &ts[..ts.len().min(300_000)];
    let mut noise = Noise(1);
    let mut played = 0;
    for round in 0..60 {
        let mut data = ts.to_vec();
        for _ in 0..[1, 30, 1000][round % 3] {
            let at = noise.next(data.len());
            match noise.next(4) {
                // The headers are the interesting part.
                0 => data[at / 188 * 188 + noise.next(20).min(187)] = noise.next(256) as u8,
                1 => data[at] = noise.next(256) as u8,
                2 => {
                    let end = (at + noise.next(400)).min(data.len());
                    data[at..end].fill([0, 0xff, 0x47][noise.next(3)]);
                }
                _ if data.len() > 1000 => {
                    let end = (at + noise.next(300)).min(data.len());
                    data.drain(at..end);
                }
                _ => {}
            }
        }
        if let Ok(tracks) = scan(&data) {
            for track in &tracks {
                frames_do_not_panic(&data, track);
            }
        }
        let engine = engine(Memory::new(data));
        for path in ["seg-1-v1-a1.ts", "seg-2-v1-a1.ts", "master.m3u8"] {
            let response = get(&engine, &format!("/hls/a/{path}"));
            assert!([200, 400, 404].contains(&response.status), "{round} {path}");
            played += u32::from(response.status == 200);
        }
    }
    assert!(played > 60, "most of them still play: {played}");
}

fn frames_do_not_panic(data: &[u8], track: &Track) {
    for frame in &track.frames {
        let from = frame.offset as usize;
        let stored = &data[from..from + frame.size as usize];
        let limit = media::MAX_UNPACKED_FRAME;
        let _ = track.media_info.packing.unpack(frame.offset, stored, limit);
    }
}

#[test]
fn a_file_without_a_stream_is_refused() {
    // Packets of nothing, and packets of noise.
    let empty = [&[0x47, 0x1f, 0xff, 0x10][..], &[0xff; 184]]
        .concat()
        .repeat(2000);
    let mut noise = Noise(7);
    let random: Vec<u8> = (0..376_000)
        .map(|i| {
            if i % 188 == 0 {
                0x47
            } else {
                noise.next(256) as u8
            }
        })
        .collect();
    for data in [empty, random] {
        assert!(scan(&data).unwrap_err().same(&ERR_NO_STREAMS));
        let response = get(&engine(Memory::new(data)), "/hls/a/master.m3u8");
        let text = String::from_utf8_lossy(&response.body).into_owned();
        assert_eq!(response.status, 404);
        assert!(text.contains("transport stream has no stream"), "{text}");
    }
    let Some((_, mut ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    // The packets of the streams say that they are encrypted; the tables of the
    // engine's segments have the PIDs 0 and 4095.
    for packet in ts.chunks_mut(188) {
        let pid = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        if pid != 0 && pid != 0xfff {
            packet[3] |= 0x80;
        }
    }
    assert!(scan(&ts).unwrap_err().same(&media::ERR_PROTECTED));
}

/// The read of the whole file would download it.
#[test]
fn an_on_demand_file_is_refused_after_its_head() {
    // 20 MB: packets of nothing, which alone would be ERR_NO_STREAMS.
    let packet = [&[0x47, 0x1f, 0xff, 0x10][..], &[0xff; 184]].concat();
    let mut file = Memory::new(packet.repeat(110_000));
    let size = file.size() as u64;
    let refused = |file: &Memory| {
        let engine = engine(file.clone());
        let probe = engine
            .probe_asset(&Context::background(), "a")
            .err()
            .unwrap();
        for path in ["/hls/a/master.m3u8", "/hls/a/seg-1-v1-a1.ts"] {
            assert_eq!(get(&engine, path).status, 404);
        }
        probe
    };
    assert!(refused(&file).is(&crate::verr::ERR_UNSUPPORTED_FORMAT));
    assert!(file.bytes.swap(0, Ordering::Relaxed) >= size);

    file.on_demand = true;
    let error = refused(&file);
    assert!(error.is(&crate::verr::ERR_UNSUPPORTED_FORMAT));
    assert!(error.to_string().contains(&ERR_ON_DEMAND.to_string()));
    let read = file.bytes.load(Ordering::Relaxed);
    assert!(read < 1 << 20, "{read} bytes read");
}

#[test]
fn the_index_keeps_everything() {
    let Some((_, ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    let ts = shifted(&ts, NEARLY_ROUND);
    let engine = engine(Memory::new(ts));
    let lease = engine
        .load_asset_id(&Context::background(), &"a".into())
        .unwrap();
    let asset = lease.asset();
    let back = decode_index(&encode_index(asset).unwrap()).unwrap();
    assert_eq!(back.format, media::FormatId::TS);
    assert_eq!(back.tracks, asset.tracks);
    assert!(back.ts_layout().is_some());
}

/// A probe that runs out of time does not start again.
#[test]
fn a_read_that_was_given_up_goes_on() {
    let Some((_, ts)) = broadcast("avc_aac.mp4") else {
        return;
    };
    // The same stream again, long enough for several reads.
    let ts = ts.repeat(20_000_000 / ts.len() + 1);
    let want = scan(&ts).unwrap();
    let (ctx, cancel) = Context::background().with_cancel();
    let mut file = Memory::new(ts);
    file.stop = Some((5, Arc::new(move || cancel.cancel())));
    let reads = file.reads.clone();
    let engine = engine(file);
    let load = |ctx: &Context| {
        let load = || engine.load_asset_id(ctx, &"a".into());
        with_read_context(ctx, load).map(|lease| lease.asset().tracks[0].frame_count)
    };
    assert!(load(&ctx).is_err());
    let before = reads.load(Ordering::Relaxed);
    assert_eq!(load(&Context::background()).unwrap(), want[0].frame_count);
    let again = reads.load(Ordering::Relaxed) - before;
    assert!(again <= before, "{again} reads after {before}");
}
