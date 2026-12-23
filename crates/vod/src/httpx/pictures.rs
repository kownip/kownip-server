//! The picture (PGS) subtitle segments of a Cues-loaded Matroska asset
//! (`cues.rs`), `seg-K-tN.sup`.
//!
//! Text blocks are small, so every window keeps those of all tracks in the
//! asset's harvest. A PGS track has tens of MB and a film can have thirty of
//! them, so only the track a request names is read, one segment at a time,
//! from the cheapest source (`Engine::read_pictures`):
//!
//! 1. the video windows kept or being read: a window records where the PGS
//!    blocks of its clusters are ([`WindowPictures`]), and their bytes are in
//!    the kept window;
//! 2. else the track's own cued blocks (`MkvLazy::read_cued_pictures`);
//! 3. else, when the Cues do not locate them, the window of the video segment
//!    with the same index.
//!
//! The last segments read stay in [`PictureSpans`], so viewers of one file and
//! a player's retry share one read.
use super::WindowBytes;
use crate::{
    error::{Error, Result},
    media,
    source::{Access, File},
    subtitles::Block,
};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

/// The most memory the kept segments of one asset take together; the newest
/// one always stays.
const MAX_KEPT_PICTURE_BYTES: usize = 16 << 20;

/// A segment of a track: its position in the asset's tracks and the segment's
/// start and end in ms on the whole-file timeline.
type SpanKey = (usize, u64, u64);

/// The PGS blocks that start in one segment, on the whole-file timeline.
#[derive(Clone)]
pub enum Pictures {
    Blocks(Arc<Vec<Block>>),
    /// They are over `subtitles::MAX_CUE_BYTES`: this segment cannot be
    /// served, which says nothing about the others.
    OverCap,
}

impl Pictures {
    fn bytes(&self) -> usize {
        match self {
            Self::Blocks(blocks) => blocks
                .iter()
                .map(|b| b.data.len() + std::mem::size_of::<Block>())
                .sum(),
            Self::OverCap => 0,
        }
    }
}

#[derive(Default)]
struct State {
    running: HashSet<SpanKey>,
    /// Newest first.
    kept: VecDeque<(SpanKey, Pictures)>,
    /// The tracks whose blocks the Cues do not locate.
    uncued: HashSet<usize>,
}

/// The PGS segments of an asset that are being read, and the last ones read.
#[derive(Default)]
pub struct PictureSpans {
    state: Mutex<State>,
    read: Condvar,
}

/// Ends a running read however it ends, also by a panic: its waiters wake and
/// find the kept segment, or read again.
struct Running<'a>(&'a PictureSpans, SpanKey);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.state().running.remove(&self.1);
        self.0.read.notify_all();
    }
}

impl PictureSpans {
    fn state(&self) -> MutexGuard<'_, State> {
        crate::poison::lock_or_reset(&self.state)
    }

    /// The segment `key`, kept or from `read`, which one request at a time
    /// runs: the others wait for it until `deadline` (then 503). A failed read
    /// answers its error to the reader; its waiters read again.
    pub fn shared(
        &self,
        key: SpanKey,
        deadline: Instant,
        read: impl FnOnce() -> Result<Pictures>,
    ) -> Result<Pictures> {
        let mut state = self.state();
        loop {
            if let Some(at) = state.kept.iter().position(|(k, _)| *k == key) {
                let hit = state.kept.remove(at).expect("position is in range");
                let out = hit.1.clone();
                state.kept.push_front(hit);
                return Ok(out);
            }
            if !state.running.contains(&key) {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(super::still_reading(format!(
                    "the subtitle pictures at {} ms are still being read",
                    key.1
                )));
            }
            let woken = match self.read.wait_timeout(state, left) {
                Ok((state, _)) => Ok(state),
                Err(poisoned) => Err(PoisonError::new(poisoned.into_inner().0)),
            };
            state = crate::poison::reset_poisoned(&self.state, woken);
        }
        state.running.insert(key);
        drop(state);
        let _running = Running(self, key);
        let out = read()?;
        let mut state = self.state();
        state.kept.push_front((key, out.clone()));
        let mut total = 0;
        let fit = state
            .kept
            .iter()
            .take_while(|(_, p)| {
                total += p.bytes();
                total <= MAX_KEPT_PICTURE_BYTES
            })
            .count();
        state.kept.truncate(fit.max(1));
        Ok(out)
    }

    pub fn mem_bytes(&self) -> usize {
        self.state().kept.iter().map(|(_, p)| p.bytes()).sum()
    }

    /// Whether the Cues may locate the blocks of the track at `position`.
    pub fn cued(&self, position: usize) -> bool {
        !self.state().uncued.contains(&position)
    }

    pub fn set_uncued(&self, position: usize) {
        self.state().uncued.insert(position);
    }
}

/// Where the PGS blocks are that one window parsed, on the raw cluster
/// timeline.
#[derive(Debug, Default)]
pub struct WindowPictures {
    /// The raw ms range parsed whole (`WindowSubtitles::covered`).
    pub covered: (u64, u64),
    pub tracks: Vec<PlacedTrack>,
}

#[derive(Debug)]
pub struct PlacedTrack {
    pub position: usize,
    pub blocks: Vec<media::SubtitleBlock>,
    /// The track has more blocks in the window than a parse records.
    pub truncated: bool,
}

impl WindowPictures {
    pub fn mem_bytes(&self) -> usize {
        self.tracks
            .iter()
            .map(|t| t.blocks.len() * std::mem::size_of::<media::SubtitleBlock>())
            .sum()
    }
}

/// A file read through the windows that are kept: only the bytes no window
/// holds come from the file, as small reads beside the video's.
pub struct KeptFile<'a> {
    pub file: &'a dyn File,
    pub kept: Vec<Arc<WindowBytes>>,
}

impl File for KeptFile<'_> {
    fn read_at(&self, p: &mut [u8], off: i64) -> (usize, Option<Error>) {
        let mut done = 0;
        while done < p.len() {
            let at = off as u64 + done as u64;
            if let Some(held) = self.kept.iter().find_map(|k| k.from(at)) {
                let n = held.len().min(p.len() - done);
                p[done..done + n].copy_from_slice(&held[..n]);
                done += n;
                continue;
            }
            let next = self.kept.iter().filter_map(|k| k.next_start(at)).min();
            let stop = next.map_or(p.len(), |next| p.len().min(done + (next - at) as usize));
            let (n, error) = self
                .file
                .read_at_access(&mut p[done..stop], at as i64, Access::Small);
            done += n;
            if error.is_some() || n == 0 {
                return (done, error);
            }
        }
        (done, None)
    }
    fn close(&self) -> Result<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.file.size()
    }
    fn mod_time(&self) -> crate::gotime::Time {
        self.file.mod_time()
    }
    fn version(&self) -> String {
        self.file.version()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(size: usize) -> Pictures {
        Pictures::Blocks(Arc::new(vec![Block {
            data: vec![0; size],
            ..Default::default()
        }]))
    }

    fn soon() -> Instant {
        Instant::now() + std::time::Duration::from_secs(5)
    }

    /// The oldest segments make room; the newest stays, whatever its size.
    #[test]
    fn kept_segments_are_bounded() {
        let spans = PictureSpans::default();
        for start in 0..5 {
            spans
                .shared((1, start, start + 1), soon(), || Ok(blocks(5 << 20)))
                .unwrap();
        }
        assert!(spans.mem_bytes() <= MAX_KEPT_PICTURE_BYTES);
        let kept: Vec<_> = spans.state().kept.iter().map(|(k, _)| k.1).collect();
        assert_eq!(kept, [4, 3, 2]);
        spans
            .shared((1, 9, 10), soon(), || Ok(blocks(17 << 20)))
            .unwrap();
        assert_eq!(spans.state().kept.len(), 1);
        spans
            .shared((1, 9, 10), soon(), || panic!("it is kept"))
            .unwrap();
    }

    /// A failed read and a panicked read let the next request read; neither
    /// leaves a mark that others wait on.
    #[test]
    fn an_ended_read_is_not_waited_on() {
        let spans = PictureSpans::default();
        let key = (0, 0, 6000);
        assert!(spans
            .shared(key, soon(), || Err(Error::new("no bytes")))
            .is_err());
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            spans
                .shared(key, soon(), || panic!("in the read"))
                .map(drop)
        }));
        assert!(panicked.is_err());
        assert!(spans.state().running.is_empty());
        spans.shared(key, soon(), || Ok(blocks(1))).unwrap();
    }
}
