//! Test helper: Matroska files from hand-set numbers.
use super::{
    repack::{element, uint_element},
    *,
};

/// 1 ms ticks.
pub(crate) const MS: u64 = 1_000_000;

pub(crate) fn track(number: u64, typ: u32, codec: &[u8], extra: &[u8]) -> Vec<u8> {
    let entry = [
        uint_element(ID_TRACK_NUMBER, number),
        uint_element(ID_TRACK_TYPE, typ as u64),
        element(ID_TRACK_CODEC_ID, codec),
        extra.to_vec(),
    ];
    element(ID_TRACK_ENTRY, &entry.concat())
}
pub(crate) fn aac(number: u64) -> Vec<u8> {
    let private = element(ID_TRACK_CODEC_PRIVATE, &[0x11, 0x90]);
    track(number, TRACK_TYPE_AUDIO, b"A_AAC", &private)
}
pub(crate) fn srt(number: u64) -> Vec<u8> {
    track(number, TRACK_TYPE_SUBTITLE, b"S_TEXT/UTF8", &[])
}
pub(crate) fn cue(track: u64, time: u64, cluster: u64, relative: u64) -> Vec<u8> {
    let at = [
        uint_element(ID_CUE_TRACK, track),
        uint_element(ID_CUE_CLUSTER_POSITION, cluster),
        uint_element(ID_CUE_RELATIVE_POSITION, relative),
    ];
    let point = [
        uint_element(ID_CUE_TIME, time),
        element(ID_CUE_TRACK_POSITIONS, &at.concat()),
    ];
    element(ID_CUE_POINT, &point.concat())
}
/// A SimpleBlock; `flags` 0x80 is a key frame.
pub(crate) fn block(track: u8, rel: i16, flags: u8, data: &[u8]) -> Vec<u8> {
    let rel = rel.to_be_bytes();
    let head = [0x80 | track, rel[0], rel[1], flags];
    element(ID_SIMPLE_BLOCK, &[&head, data].concat())
}
pub(crate) fn cluster(time: u64, blocks: &[Vec<u8>]) -> Vec<u8> {
    let body = [uint_element(ID_CLUSTER_TIMECODE, time), blocks.concat()];
    element(ID_CLUSTER, &body.concat())
}

#[derive(Default)]
pub(crate) struct File {
    pub scale: u64,
    /// In ticks; 0 is unknown.
    pub duration: f64,
    pub tracks: Vec<u8>,
    /// Positions count from `File::clusters_at`.
    pub cues: Vec<u8>,
    pub clusters: Vec<u8>,
}
impl File {
    fn parts(&self) -> [Vec<u8>; 3] {
        let info = [
            uint_element(ID_TIMECODE_SCALE, self.scale),
            element(ID_DURATION, &self.duration.to_be_bytes()),
        ];
        [
            element(ID_INFO, &info.concat()),
            element(ID_TRACKS, &self.tracks),
            element(ID_CUES, &self.cues),
        ]
    }
    pub fn seek_head(entries: &[(u32, u64)]) -> Vec<u8> {
        let entries = entries.iter().map(|&(id, at)| {
            let seek = [
                uint_element(ID_SEEK_ID, id as u64),
                uint_element(ID_SEEK_POSITION, at),
            ];
            element(ID_SEEK_ENTRY, &seek.concat())
        });
        element(ID_SEEK_HEAD, &entries.collect::<Vec<_>>().concat())
    }
    /// The segment position of the first cluster.
    pub fn clusters_at(&self) -> u64 {
        let [info, tracks, _] = self.parts();
        (Self::seek_head(&[(0, 0); 3]).len() + info.len() + tracks.len()) as u64
    }
    pub fn bytes(&self) -> Vec<u8> {
        self.bytes_with_cues_at((self.clusters_at()) + self.clusters.len() as u64)
    }
    /// `at`: the Cues position in the SeekHead.
    pub fn bytes_with_cues_at(&self, at: u64) -> Vec<u8> {
        let [info, tracks, cues] = self.parts();
        let head = Self::seek_head(&[(0, 0); 3]).len() as u64;
        let mut seek = vec![(ID_INFO, head), (ID_TRACKS, head + info.len() as u64)];
        // Without cues the entry names an element that the reader skips.
        seek.push((
            if self.cues.is_empty() {
                ID_TAGS
            } else {
                ID_CUES
            },
            at,
        ));
        let mut segment = [Self::seek_head(&seek), info, tracks, self.clusters.clone()].concat();
        if !self.cues.is_empty() {
            segment.extend(cues);
        }
        let header = element(IDEBML, &element(0x4282, b"matroska"));
        [header, element(ID_SEGMENT, &segment)].concat()
    }
}
