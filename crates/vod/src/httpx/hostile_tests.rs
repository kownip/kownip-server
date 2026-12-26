//! Requests for files that no muxer writes.
use super::*;
use crate::{
    context::Context,
    error::{Error, Result, EOF},
    gotime::Time,
    media,
    mkv::{build::*, repack::*, *},
    source::{File, Id, Source},
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

/// The same file for every id, with zeros after `data` up to `size`.
#[derive(Clone)]
struct Memory {
    data: Arc<Vec<u8>>,
    size: u64,
    read: Arc<AtomicU64>,
    /// The bytes of the largest read.
    largest: Arc<AtomicU64>,
}
impl Source for Memory {
    fn open(&self, _: &Context, _: &Id) -> Result<Box<dyn File>> {
        Ok(Box::new(self.clone()))
    }
}
impl File for Memory {
    fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
        let n = self.size.saturating_sub(off as u64).min(p.len() as u64) as usize;
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        self.largest.fetch_max(n as u64, Ordering::Relaxed);
        p[..n].fill(0);
        let data = self.data.get(off as usize..).unwrap_or_default();
        let kept = data.len().min(n);
        p[..kept].copy_from_slice(&data[..kept]);
        (n, (n < p.len()).then(|| EOF.clone()))
    }
    fn close(&self) -> Result<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.size as i64
    }
    fn mod_time(&self) -> Time {
        Time::zero()
    }
    fn version(&self) -> String {
        "1".into()
    }
}

struct Server {
    engine: Arc<Engine>,
    read: Arc<AtomicU64>,
}
impl Server {
    /// `cues`: load a Matroska file through its Cues.
    fn new(data: Vec<u8>, size: u64, cues: bool) -> Self {
        let memory = Memory {
            data: Arc::new(data),
            size,
            read: Default::default(),
            largest: Default::default(),
        };
        let read = memory.read.clone();
        let mut engine = Engine::new(Arc::new(memory), 4000).unwrap();
        engine.set_mkv_cues_min_size(if cues { 1 } else { u64::MAX });
        Self {
            engine: Arc::new(engine),
            read,
        }
    }
    fn get(&self, path: &str) -> Response {
        self.engine.handle_request(&Request {
            method: "GET".into(),
            path: path.into(),
            ..Default::default()
        })
    }
}

#[test]
fn a_file_of_no_known_format_is_not_read_whole() {
    let size = 1 << 40;
    for data in [vec![], b"WEBVTT".to_vec(), b"\0\0\0\x01mdat".to_vec()] {
        let server = Server::new(data, size, false);
        assert_eq!(server.get("/hls/a/master.m3u8").status, 404);
        let read = server.read.load(Ordering::Relaxed);
        assert!(read < 20 << 20, "{read}");
    }
}

/// 10 s of audio with a block and a cue in each second.
fn audio() -> crate::mkv::build::File {
    let mut file = crate::mkv::build::File {
        scale: MS,
        duration: 10_000.0,
        tracks: aac(1),
        ..Default::default()
    };
    let at = file.clusters_at();
    for time in (0..10_000).step_by(1000) {
        let pos = at + file.clusters.len() as u64;
        file.cues.extend(cue(1, time, pos, 0));
        let blocks = [block(1, 0, 0x80, b"data")];
        file.clusters.extend(cluster(time, &blocks));
    }
    file
}

/// Cues with times that do not fit the timeline are no places to start at.
#[test]
fn cue_times_past_the_timeline() {
    let mut file = audio();
    let good = file.bytes();
    for time in [u32::MAX as u64 + 1, i64::MAX as u64, u64::MAX] {
        file.cues.extend(cue(1, time, file.clusters_at(), 0));
    }
    let bad = file.bytes();
    let [good, bad] = [good, bad].map(|data| {
        let size = data.len() as u64;
        Server::new(data, size, true)
    });
    for (name, status) in [
        ("index.m3u8", 200),
        ("seg-1.m4s", 200),
        ("seg-2.m4s", 200),
        ("seg-3.m4s", 200),
        ("seg-4.m4s", 404),
    ] {
        let path = format!("/hlsfmp4/a/{name}");
        let (want, got) = (good.get(&path), bad.get(&path));
        assert_eq!(want.status, status, "{name}");
        assert_eq!(got.status, status, "{name}");
        assert!(got.body == want.body, "{name}");
    }
}

/// A picture that lasts longer than 32 bits of ticks can say, then many key frames. A
/// segment in that picture ends before each of them, by the clamped length.
#[test]
fn a_segment_does_not_read_the_rest_of_a_film_key_by_key() {
    const KEYS: u64 = 1000;
    const GAP: u64 = 1000 * 1000 * MS;
    let size = [
        uint_element(ID_VIDEO_PIXEL_WIDTH, 640),
        uint_element(ID_VIDEO_PIXEL_HEIGHT, 360),
    ];
    let extra = [
        uint_element(ID_TRACK_DEFAULT_DURATION, 40 * MS),
        element(ID_TRACK_VIDEO, &size.concat()),
    ];
    let mut file = crate::mkv::build::File {
        scale: 1,
        duration: (GAP + KEYS * MS) as f64,
        tracks: track(1, TRACK_TYPE_VIDEO, b"V_VP9", &extra.concat()),
        ..Default::default()
    };
    let at = file.clusters_at();
    for time in std::iter::once(0).chain((0..KEYS).map(|key| GAP + key * MS)) {
        let pos = at + file.clusters.len() as u64;
        file.cues.extend(cue(1, time, pos, 0));
        let picture = block(1, 0, 0x80, &[0x82; 4096]);
        file.clusters.extend(cluster(time, &[picture]));
    }
    let data = file.bytes();
    let size = data.len() as u64;
    let server = Server::new(data, size, true);
    assert_eq!(server.get("/dash/a/manifest.mpd").status, 200);
    let before = server.read.load(Ordering::Relaxed);
    server.get("/dash/a/fragment-125-v1.webm");
    let read = server.read.load(Ordering::Relaxed) - before;
    assert!(read < size / 4, "{read} bytes of a file of {size}");
}

/// A master states rates made of the numbers of the file: the picture size in the
/// first key frame, the frame rate, and the places of the cues.
#[test]
fn a_master_of_numbers_that_do_not_fit() {
    let size = [
        uint_element(ID_VIDEO_PIXEL_WIDTH, 640),
        uint_element(ID_VIDEO_PIXEL_HEIGHT, 360),
    ];
    let film = |frame_ns: u64, picture: &[u8], cluster_of_last_cue: Option<u64>| {
        let extra = [
            uint_element(ID_TRACK_DEFAULT_DURATION, frame_ns),
            element(ID_TRACK_VIDEO, &size.concat()),
        ];
        let mut file = crate::mkv::build::File {
            scale: 1,
            duration: (12_000 * MS) as f64,
            tracks: track(1, TRACK_TYPE_VIDEO, b"V_VP9", &extra.concat()),
            ..Default::default()
        };
        let at = file.clusters_at();
        for second in 0..12 {
            let pos = at + file.clusters.len() as u64;
            let time = second * 1000 * MS;
            let pos = cluster_of_last_cue.filter(|_| second == 11).unwrap_or(pos);
            file.cues.extend(cue(1, time, pos, 0));
            let blocks = [block(1, 0, 0x80, picture)];
            file.clusters.extend(cluster(time, &blocks));
        }
        file.bytes()
    };
    // 640x360 as ffmpeg writes it, and 65536x65536.
    let normal = [0x82, 0x49, 0x83, 0x42, 0, 0x27, 0xf0, 0x16, 0x76, 0, 0, 0];
    let huge = [
        0x82, 0x49, 0x83, 0x42, 0x0f, 0xff, 0xff, 0xff, 0xff, 0, 0, 0,
    ];
    for data in [
        film(40 * MS, &normal, None),
        film(1, &huge, None),
        film(40 * MS, &normal, Some(1 << 60)),
        film(40 * MS, &normal, Some(u64::MAX)),
    ] {
        for cues in [false, true] {
            let server = Server::new(data.clone(), data.len() as u64, cues);
            let master = server.get("/hlsfmp4/a/master.m3u8");
            assert_eq!(master.status, 200, "{:?}", master.status_error);
        }
    }
}

#[test]
fn numbers_over_32_bits_name_no_segment() {
    let data = audio().bytes();
    let size = data.len() as u64;
    let server = Server::new(data, size, false);
    for (name, status) in [
        ("hlsfmp4/a/seg-1-a1.m4s", 200),
        ("hlsfmp4/a/seg-4294967295-a1.m4s", 404),
        ("hlsfmp4/a/seg-4294967297-a1.m4s", 400),
        ("hlsfmp4/a/seg-1-a4294967297.m4s", 400),
        ("dash/a/fragment-4294967297-a1.m4s", 400),
    ] {
        assert_eq!(server.get(&format!("/{name}")).status, status, "{name}");
    }
}

/// The rate of the key frames is that of the segments in the playlist. Key frames
/// further apart than a segment do not count twice, and one that lasts 1 ms has no
/// rate of its own.
#[test]
fn the_key_frame_rate_is_that_of_the_listed_segments() {
    const PICTURE: u64 = 300_000;
    let size = [
        uint_element(ID_VIDEO_PIXEL_WIDTH, 640),
        uint_element(ID_VIDEO_PIXEL_HEIGHT, 360),
    ];
    // The last picture of the first film is no key frame, so that its last segment
    // is as long as the others. It has one key frame in 10 s, the other two in
    // 4001 ms.
    for (times, keys, last_ms, count, ms) in [
        ([0, 10_000, 20_000, 30_000, 39_000], 4, 1000, 1, 10_000),
        ([0, 4000, 8000, 12_000, 16_000], 5, 1, 2, 4001),
    ] {
        let extra = [
            uint_element(ID_TRACK_DEFAULT_DURATION, last_ms * MS),
            element(ID_TRACK_VIDEO, &size.concat()),
        ];
        let mut file = crate::mkv::build::File {
            scale: MS,
            duration: (times[4] + last_ms) as f64,
            tracks: track(1, TRACK_TYPE_VIDEO, b"V_VP9", &extra.concat()),
            ..Default::default()
        };
        for (i, time) in times.into_iter().enumerate() {
            let flags = if i < keys { 0x80 } else { 0 };
            let picture = block(1, 0, flags, &[0x82; PICTURE as usize]);
            file.clusters.extend(cluster(time, &[picture]));
        }
        let data = file.bytes();
        let server = Server::new(data.clone(), data.len() as u64, false);
        let text = |name: &str| {
            let response = server.get(&format!("/hlsfmp4/a/{name}"));
            String::from_utf8(response.body).unwrap()
        };
        let index = text("index-v1.m3u8");
        assert_eq!(index.matches("#EXTINF").count(), keys, "{index}");
        let master = text("master.m3u8");
        let rate = |tag: &str| {
            let line = master.lines().find(|l| l.starts_with(tag)).unwrap();
            let (_, rest) = line.split_once("BANDWIDTH=").unwrap();
            rest.split(',').next().unwrap().parse::<u64>().unwrap()
        };
        let key_frame = crate::mp4::fragment_size_bound(PICTURE, 1);
        let want = (count * key_frame * 8000).div_ceil(ms);
        assert_eq!(rate("#EXT-X-I-FRAME-STREAM-INF"), want, "{master}");
        assert!(rate("#EXT-X-STREAM-INF") >= want, "{master}");
    }
}

/// The rate of a key-frame playlist is a product of the sizes of all key frames.
#[test]
fn key_frame_bitrates() {
    let frame = |size| media::Frame {
        size,
        key_frame: 1,
        ..Default::default()
    };
    let mut track = media::Track::default();
    track.media_info.media_type = media::MediaType::Video;
    track.media_info.video = Some(Default::default());
    track.media_info.timescale = u32::MAX;
    track.media_info.full_duration = 1;
    let mut asset = index_tests::sample_index_asset();
    asset.format = media::FormatId::MP4;
    asset.has_stss = true;
    for frames in [vec![frame(1 << 20); 2000], vec![frame(1), frame(2)]] {
        track.frames = frames;
        assert_eq!(video_key_frame_bitrate(&asset, &track), media::MAX_BITRATE);
    }
    track.media_info.timescale = 1000;
    track.media_info.full_duration = 2000;
    assert_eq!(video_key_frame_bitrate(&asset, &track), 12);
}

/// 10 hours of 48 kHz AAC: over the 1,048,576 frames of `vod_max_frame_count`.
const LONG_FRAMES: u32 = 10 * 3600 * 48_000 / 1024;

fn serves_ten_hours(server: &Server) {
    let playlist = server.get("/hls/a/index-a1.m3u8");
    assert_eq!(playlist.status, 200, "{:?}", playlist.status_error);
    let segments = String::from_utf8_lossy(&playlist.body)
        .matches("#EXTINF")
        .count();
    assert!((8990..=9001).contains(&segments), "{segments}");
    for (index, status) in [(1, 200), (segments - 1, 200), (segments + 2, 404)] {
        for path in ["hls/a/seg-N-a1.ts", "dash/a/fragment-N-a1.m4s"] {
            let path = path.replace('N', &index.to_string());
            let response = server.get(&format!("/{path}"));
            assert_eq!(response.status, status, "{path}");
            assert!(status != 200 || response.body.len() > 100, "{path}");
        }
    }
}
