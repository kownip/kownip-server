//! Segment timeline planning (vod/segmenter.c).
use crate::{error::Error, media};
sentinel!(pub ERR_BAD_DATA, "segment: bad data");
sentinel!(pub ERR_BAD_REQUEST, "segment: bad request");
sentinel!(pub ERR_BAD_MAPPING, "segment: bad mapping");
sentinel!(pub ERR_FALLBACK_ESTIMATE, "segment: falls back to estimate");
pub const INVALID_SEGMENT_COUNT: u32 = u32::MAX;
pub const INVALID_CLIP_INDEX: u32 = u32::MAX;
pub const MAX_SEGMENT_COUNT: u32 = 100000;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CountPolicy {
    #[default]
    LastShort,
    LastLong,
    LastRounded,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DurationsMode {
    #[default]
    Estimate,
    Accurate,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DurationPolicy {
    #[default]
    Max,
    Min,
}
#[derive(Clone, Debug)]
pub struct Conf {
    pub segment_duration: u64,
    pub bootstrap_durations: Vec<u32>,
    pub align: bool,
    pub count_policy: CountPolicy,
    pub durations_mode: DurationsMode,
    pub manifest_duration_policy: DurationPolicy,
    pub gop_look_behind: u64,
    pub gop_look_ahead: u64,
    pub parse_flags: u32,
    pub bootstrap_count: u32,
    pub bootstrap_start: Vec<u32>,
    pub bootstrap_mid: Vec<u32>,
    pub bootstrap_end: Vec<u32>,
    pub max_segment_duration: u32,
    pub max_bootstrap_segment_duration: u32,
    pub bootstrap_total: u32,
}
impl Default for Conf {
    fn default() -> Self {
        Self {
            segment_duration: 10000,
            bootstrap_durations: vec![],
            align: false,
            count_policy: CountPolicy::LastShort,
            durations_mode: DurationsMode::Estimate,
            manifest_duration_policy: DurationPolicy::Max,
            gop_look_behind: 10000,
            gop_look_ahead: 1000,
            parse_flags: 0,
            bootstrap_count: 0,
            bootstrap_start: vec![],
            bootstrap_mid: vec![],
            bootstrap_end: vec![],
            max_segment_duration: 0,
            max_bootstrap_segment_duration: 0,
            bootstrap_total: 0,
        }
    }
}
impl media::SegmenterConf for Conf {
    fn align_to_key_frames(&self) -> bool {
        self.align
    }
    fn parse_type(&self) -> u32 {
        self.parse_flags
    }
}
impl Conf {
    pub fn init_config(&mut self) -> Result<(), Error> {
        if self.segment_duration < media::MIN_SEGMENT_DURATION as u64
            || self.segment_duration > media::MAX_SEGMENT_DURATION as u64
        {
            return Err(ERR_BAD_DATA.clone());
        }
        self.parse_flags = if self.durations_mode == DurationsMode::Accurate {
            media::PARSE_FLAG_FRAMES_DURATION
                | if self.align {
                    media::PARSE_FLAG_FRAMES_IS_KEY
                } else {
                    0
                }
        } else {
            0
        };
        self.max_bootstrap_segment_duration = 0;
        if self.bootstrap_durations.is_empty() {
            self.max_segment_duration = self.segment_duration as u32;
            self.bootstrap_count = 0;
            self.bootstrap_start.clear();
            self.bootstrap_mid.clear();
            self.bootstrap_end.clear();
            self.bootstrap_total = 0;
            return Ok(());
        }
        self.bootstrap_count = self.bootstrap_durations.len() as u32;
        self.bootstrap_start = vec![0; self.bootstrap_durations.len()];
        self.bootstrap_mid = self.bootstrap_start.clone();
        self.bootstrap_end = self.bootstrap_start.clone();
        let mut pos = 0u32;
        for (i, &d) in self.bootstrap_durations.iter().enumerate() {
            if d < media::MIN_SEGMENT_DURATION {
                return Err(ERR_BAD_DATA.clone());
            }
            self.bootstrap_start[i] = pos;
            self.bootstrap_mid[i] = pos.wrapping_add(d / 2);
            pos = pos.wrapping_add(d);
            self.bootstrap_end[i] = pos;
            self.max_bootstrap_segment_duration = self.max_bootstrap_segment_duration.max(d);
        }
        self.max_segment_duration =
            (self.segment_duration as u32).max(self.max_bootstrap_segment_duration);
        self.bootstrap_total = pos;
        Ok(())
    }
    pub fn segment_count(&self, mut duration: u64) -> u32 {
        if duration == 0 {
            return 0;
        }
        let after = if self.count_policy == CountPolicy::LastShort {
            duration > self.bootstrap_total as u64
        } else {
            duration >= self.bootstrap_total as u64
        };
        if after {
            duration -= self.bootstrap_total as u64;
            if duration
                > self.segment_duration.wrapping_mul(
                    (INVALID_SEGMENT_COUNT as u64)
                        .wrapping_sub(self.bootstrap_count as u64)
                        .wrapping_sub(2),
                )
            {
                return INVALID_SEGMENT_COUNT;
            }
            let n = match self.count_policy {
                CountPolicy::LastShort => {
                    duration.wrapping_add(self.segment_duration).wrapping_sub(1)
                        / self.segment_duration
                }
                CountPolicy::LastLong => duration / self.segment_duration,
                CountPolicy::LastRounded => {
                    duration.wrapping_add(self.segment_duration / 2) / self.segment_duration
                }
            };
            let r = self.bootstrap_count.wrapping_add(n as u32);
            return if self.count_policy == CountPolicy::LastShort {
                r
            } else {
                r.max(1)
            };
        }
        let mut n = 1;
        while n < self.bootstrap_count {
            let i = n as usize;
            let next = match self.count_policy {
                CountPolicy::LastShort => duration > self.bootstrap_start[i] as u64,
                CountPolicy::LastLong => duration >= self.bootstrap_end[i] as u64,
                CountPolicy::LastRounded => duration >= self.bootstrap_mid[i] as u64,
            };
            if !next {
                break;
            }
            n += 1;
        }
        n
    }
    pub fn start_offset(&self, index: u32) -> u64 {
        if index < self.bootstrap_count {
            self.bootstrap_start[index as usize] as u64
        } else {
            (self.bootstrap_total as u64)
                .wrapping_add((index - self.bootstrap_count) as u64 * self.segment_duration)
        }
    }
    pub fn end_offset(&self, index: u32) -> u64 {
        if index < self.bootstrap_count {
            self.bootstrap_end[index as usize] as u64
        } else {
            (self.bootstrap_total as u64).wrapping_add(
                index.wrapping_sub(self.bootstrap_count).wrapping_add(1) as u64
                    * self.segment_duration,
            )
        }
    }
    pub fn start_end_offsets(&self, index: u32) -> (u64, u64) {
        if index < self.bootstrap_count {
            (
                self.bootstrap_start[index as usize] as u64,
                self.bootstrap_end[index as usize] as u64,
            )
        } else {
            let start = self.start_offset(index);
            (start, start.wrapping_add(self.segment_duration))
        }
    }
    pub fn segment_index_no_discontinuity(&self, time: u64) -> u32 {
        if time >= self.bootstrap_total as u64 {
            return self.bootstrap_count.wrapping_add(
                ((time - self.bootstrap_total as u64) / self.segment_duration) as u32,
            );
        }
        let mut n = 0;
        while time >= self.bootstrap_end[n] as u64 {
            n += 1;
        }
        n as u32
    }
}
/// The key frames of a video, where a segment can start, in ms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyFrames {
    /// The decode time of the first one.
    pub first: i64,
    /// From each key frame to the next, the last one to the end.
    pub durations: Vec<u32>,
    /// How long after its decode place each key frame shows: the length of the
    /// pictures that lead it (open GOP), 0 for a closed one. Missing ones are 0.
    pub leads: Vec<u32>,
}
#[derive(Clone, Debug, Default)]
pub struct AlignContext {
    pub offset: i64,
    pub keys: KeyFrames,
    pub pos: usize,
}
impl AlignContext {
    pub fn new(start: i64, keys: KeyFrames) -> Self {
        Self {
            offset: start.wrapping_add(keys.first),
            keys,
            pos: 0,
        }
    }
    /// When the key frame at hand shows.
    fn shown(&self) -> i64 {
        let lead = self.keys.leads.get(self.pos).copied().unwrap_or(0);
        self.offset.wrapping_add(i64::from(lead))
    }
}
/// The decode time of the first key frame that shows at `offset` or later. An
/// open-GOP key decodes a little before it shows: by its decode time it would
/// miss its own goal, and the segment would be a GOP too long.
pub fn align_to_key_frames(ctx: &mut AlignContext, offset: i64, limit: i64) -> i64 {
    while ctx.shown() < offset {
        if ctx.pos >= ctx.keys.durations.len() {
            return limit;
        }
        ctx.offset = ctx.offset.wrapping_add(ctx.keys.durations[ctx.pos] as i64);
        ctx.pos += 1;
        if ctx.offset >= limit {
            return limit;
        }
    }
    ctx.offset.min(limit)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn conf(d: u64, boots: &[u32]) -> Conf {
        let mut c = Conf {
            segment_duration: d,
            bootstrap_durations: boots.to_vec(),
            ..Default::default()
        };
        c.init_config().unwrap();
        c
    }
}
mod ranges;
pub use ranges::*;
mod durations;
pub use durations::*;
#[cfg(test)]
mod matrix_tests;
