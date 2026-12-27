//! Compressed Matroska tracks: what is served equals what the same file
//! without compression gives.
use super::*;
use crate::{
    media::{self, Packing},
    mkv::repack::{zlib, PackedTrack, Repack},
};
use std::sync::Arc;

type Served = (u16, Vec<u8>);

/// A folder with rewritten corpus files. `None` without the corpus.
struct Files {
    corpus: String,
    dir: tempfile::TempDir,
}
impl Files {
    fn new() -> Option<Self> {
        Some(Self {
            corpus: std::env::var_os("VOD_TEST_CORPUS")?
                .to_string_lossy()
                .into_owned(),
            dir: tempfile::tempdir().unwrap(),
        })
    }
    /// Writes the corpus file `from`, rewritten by `repack`, as `name`.
    fn add(&self, name: &str, from: &str, repack: &Repack) {
        let data = std::fs::read(format!("{}/{from}", self.corpus)).unwrap();
        std::fs::write(self.dir.path().join(name), repack.run(&data)).unwrap();
    }
    /// The `paths` of `name`, loaded whole or through its Cues.
    fn serve(&self, name: &str, through_cues: bool, paths: &[String]) -> Vec<Served> {
        let engine = self.engine(through_cues);
        let get = |path: &String| get(&engine, &path.replace("{}", name));
        paths.iter().map(get).collect()
    }
    fn engine(&self, through_cues: bool) -> Arc<Engine> {
        let root = self.dir.path().to_string_lossy().into_owned();
        let source = Arc::new(crate::source::DirSource::new(root));
        let mut engine = Engine::new(source, 4000).unwrap();
        engine.set_mkv_cues_min_size(if through_cues { 0 } else { u64::MAX });
        Arc::new(engine)
    }
}
fn get(engine: &Arc<Engine>, path: &str) -> Served {
    let response = engine.handle_request(&Request {
        method: "GET".into(),
        path: path.into(),
        ..Default::default()
    });
    (response.status, response.body)
}

const PLAIN: Repack = Repack {
    tracks: &[],
    cues: true,
    lace: None,
    edit: &|_, _, stored| stored,
};

/// The segments 1 to 3 (12 s files, 4 s segments) of each path.
fn segments(paths: &[&str]) -> Vec<String> {
    let of = |path: &&str| (1..=3).map(|n| path.replace('#', &n.to_string())).collect();
    paths.iter().flat_map::<Vec<_>, _>(of).collect()
}

/// `from` packed as `tracks` serves the bytes it serves when it is not packed,
/// with Cues (read whole and through them) and without.
fn assert_serves_the_same(
    files: &Files,
    from: &str,
    tracks: &[PackedTrack],
    lace: Option<u64>,
    paths: &[String],
) {
    for (cues, through_cues) in [(true, true), (true, false), (false, false)] {
        let plain = Repack {
            cues,
            lace,
            ..PLAIN
        };
        files.add("plain.mkv", from, &plain);
        files.add("packed.mkv", from, &Repack { tracks, ..plain });
        let want = files.serve("plain.mkv", through_cues, paths);
        let got = files.serve("packed.mkv", through_cues, paths);
        for ((path, want), got) in paths.iter().zip(want).zip(got) {
            let what = format!("{from} {path} cues={cues} through_cues={through_cues}");
            assert_eq!(want.0, 200, "{what}");
            assert_eq!(got.0, 200, "{what}: {}", String::from_utf8_lossy(&got.1));
            assert!(want.1 == got.1, "{what}: the bytes differ");
        }
    }
}

/// [`assert_serves_the_same`] for a whole-file load only: the init segments of
/// a Cues load hold a bitrate estimate from the file size.
fn assert_serves_the_same_whole(
    files: &Files,
    from: &str,
    tracks: &[PackedTrack],
    paths: &[String],
) {
    files.add("plain.mkv", from, &PLAIN);
    files.add("packed.mkv", from, &Repack { tracks, ..PLAIN });
    let want = files.serve("plain.mkv", false, paths);
    assert!(want.iter().all(|r| r.0 == 200));
    assert!(want == files.serve("packed.mkv", false, paths));
}

#[test]
fn a_damaged_subtitle_block_costs_one_cue() {
    let Some(files) = Files::new() else { return };
    let damage = |track, n, stored: Vec<u8>| match (track, n) {
        (3 | 5, 1) => b"damaged".to_vec(),
        _ => stored,
    };
    let tracks = [PackedTrack::zlib(3), PackedTrack::zlib(5)];
    let repack = Repack {
        tracks: &tracks,
        edit: &damage,
        ..PLAIN
    };
    files.add("plain.mkv", "avc_aac_subs.mkv", &PLAIN);
    files.add("damaged.mkv", "avc_aac_subs.mkv", &repack);
    let paths = ["/dash/{}/sub-t1.vtt", "/hls/{}/sub-t3.ass"].map(String::from);
    for through_cues in [false, true] {
        let rows = |name| {
            files
                .serve(name, through_cues, &paths)
                .into_iter()
                .map(|r| {
                    assert_eq!(r.0, 200);
                    let text = String::from_utf8(r.1).unwrap();
                    let row = |l: &&str| l.contains(" --> ") || l.starts_with("Dialogue:");
                    text.lines().filter(row).count()
                })
        };
        for (plain, damaged) in rows("plain.mkv").zip(rows("damaged.mkv")) {
            assert!(plain > 1);
            assert_eq!(damaged, plain - 1);
        }
    }
}

struct MemoryFile(Vec<u8>);
impl crate::source::File for MemoryFile {
    fn read_at(&self, dst: &mut [u8], off: i64) -> (usize, Option<crate::error::Error>) {
        let rest = &self.0[(off as usize).min(self.0.len())..];
        let n = rest.len().min(dst.len());
        dst[..n].copy_from_slice(&rest[..n]);
        (n, (n < dst.len()).then(|| crate::error::EOF.clone()))
    }
    fn close(&self) -> crate::error::Result<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.0.len() as i64
    }
    fn mod_time(&self) -> crate::gotime::Time {
        crate::gotime::Time::zero()
    }
    fn version(&self) -> String {
        "memory".into()
    }
}

#[test]
fn first_frame_repairs_use_the_unpacked_frame() {
    let logger = crate::transcode::log::Logger::default();
    let repaired = |codec_id, extra_data: &[u8], frame: &[u8], packing: Packing| {
        let stored = match &packing {
            Packing::None => frame.to_vec(),
            Packing::Strip(prefix) => frame.strip_prefix(&prefix[..]).unwrap().to_vec(),
            Packing::Zlib => zlib(frame),
            Packing::Ts(_) => unreachable!("not in Matroska"),
        };
        let mut track = media::Track {
            frames: vec![media::Frame {
                size: stored.len() as u32,
                ..Default::default()
            }],
            ..Default::default()
        };
        track.media_info.codec_id = codec_id;
        track.media_info.extra_data = extra_data.to_vec();
        track.media_info.audio = Some(Default::default());
        track.media_info.packing = packing;
        let mut tracks = [track];
        enrich_mkv_tracks(
            &Default::default(),
            &logger,
            &MemoryFile(stored),
            &mut tracks,
        );
        let [track] = tracks;
        (track.media_info.extra_data, track.media_info.audio)
    };
    let dts = crate::mkv::dts_test_frame();
    let mut hvcc = vec![0; 23];
    (hvcc[0], hvcc[21]) = (1, 3);
    let units: [&[u8]; 4] = [&[64, 1, 11], &[66, 1, 22], &[68, 1, 33], &[38, 1, 44]];
    let hevc: Vec<u8> = units
        .iter()
        .flat_map(|u| [&(u.len() as u32).to_be_bytes()[..], u].concat())
        .collect();
    for (codec_id, extra, frame) in [
        (media::CodecId::DTS, &[][..], &dts),
        (media::CodecId::HEVC, &hvcc, &hevc),
    ] {
        let clear = repaired(codec_id, extra, frame, Packing::None);
        let fresh = (extra.to_vec(), Some(Default::default()));
        assert_ne!(clear, fresh, "the frame repairs the track");
        for packing in [Packing::Zlib, Packing::Strip(frame[..2].to_vec())] {
            assert_eq!(repaired(codec_id, extra, frame, packing), clear);
        }
    }
}
