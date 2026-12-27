//! One time line from the time stamps of a file.
use super::TIMESCALE;

/// The time stamps count modulo this.
const WRAP: i64 = 1 << 33;
/// A stamp this far from the ones before it is on another clock. The streams of
/// one program are never this far apart: a decoder holds one second of data.
const JUMP: i64 = 5 * TIMESCALE as i64;
/// Where a new clock goes on after the last time: one picture later.
const STEP: i64 = TIMESCALE as i64 / 25;
/// A stamp at this distance from the start of its clock gets a new entry, so a
/// lookup never has to choose between two turns of the counter.
const CHECKPOINT: i64 = 3600 * TIMESCALE as i64;
/// The entries of one file. A stream that needs more has no usable clock.
pub(super) const MAX_CLOCKS: usize = 1 << 16;
/// Stamps of the clock before in a row that show that the last jump was one
/// damaged stamp.
const RETURN: u32 = 8;

/// From `offset` in the file on, `delta` added to a stamp gives its time, which
/// is `at` for the first one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockStart {
    pub offset: u64,
    pub delta: i64,
    pub at: i64,
}

/// The time of `stamp` on the clock `delta` that is nearest to `reference`.
fn near(stamp: u64, delta: i64, reference: i64) -> i64 {
    let ahead = (stamp as i64)
        .wrapping_add(delta)
        .wrapping_sub(reference)
        .rem_euclid(WRAP);
    reference
        + if ahead > WRAP / 2 {
            ahead - WRAP
        } else {
            ahead
        }
}

/// The signed distance between two stamps.
pub(super) fn stamp_distance(from: u64, to: u64) -> i64 {
    near(to, 0, from as i64) - from as i64
}

/// Reads the stamps of a file in order.
#[derive(Debug, Default)]
pub(super) struct Clock {
    pub starts: Vec<ClockStart>,
    /// The latest time.
    last: i64,
    /// The clock before the one in use.
    before: Option<i64>,
    returns: u32,
}

impl Clock {
    /// The time of a stamp of a video or audio stream at `offset`.
    pub fn time(&mut self, stamp: u64, offset: u64) -> i64 {
        let Some(&now) = self.starts.last() else {
            self.last = stamp as i64;
            self.starts.push(ClockStart {
                offset: 0,
                delta: 0,
                at: self.last,
            });
            return self.last;
        };
        let time = near(stamp, now.delta, self.last);
        if (time - self.last).abs() <= JUMP {
            self.returns = 0;
            self.last = self.last.max(time);
            if time - now.at > CHECKPOINT {
                self.start(offset, now.delta, time);
            }
            return time;
        }
        // After a jump the other streams still have packets of the old clock.
        if let Some(delta) = self.before {
            let time = near(stamp, delta, self.last);
            if (time - self.last).abs() <= JUMP {
                self.returns += 1;
                if self.returns >= RETURN {
                    self.before = Some(now.delta);
                    self.start(offset, delta, time);
                }
                return time;
            }
        }
        let time = self.last + STEP;
        self.before = Some(now.delta);
        self.start(offset, time - stamp as i64, time);
        self.last = time;
        time
    }

    /// The time of a stamp that may be far from the others (a subtitle).
    pub fn look(&self, stamp: u64) -> Option<i64> {
        let now = self.starts.last()?;
        let times = [Some(now.delta), self.before];
        let times = times.into_iter().flatten();
        times
            .map(|delta| near(stamp, delta, self.last))
            .min_by_key(|time| (time - self.last).abs() > 12 * JUMP)
    }

    fn start(&mut self, offset: u64, delta: i64, at: i64) {
        self.returns = 0;
        if self.starts.len() < MAX_CLOCKS {
            self.starts.push(ClockStart { offset, delta, at });
        }
    }
}

/// The time of a stamp at `offset`, from what [`Clock`] found: the streams do
/// not change to a new clock at the same place, so the one before and the one
/// after count too.
pub(super) fn time_at(starts: &[ClockStart], stamp: u64, offset: u64) -> i64 {
    let after = starts.partition_point(|s| s.offset <= offset);
    let here = after.saturating_sub(1);
    let fits = |i: usize| {
        let start = starts.get(i)?;
        let time = near(stamp, start.delta, start.at);
        let end = starts.get(i + 1).map_or(i64::MAX, |next| next.at + JUMP);
        (time >= start.at - JUMP && time <= end).then_some(time)
    };
    [Some(here), here.checked_sub(1), Some(here + 1)]
        .into_iter()
        .flatten()
        .find_map(fits)
        .or_else(|| starts.get(here).map(|s| near(stamp, s.delta, s.at)))
        .unwrap_or(stamp as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = TIMESCALE as i64;

    #[test]
    fn a_wrap_goes_on() {
        let mut clock = Clock::default();
        let first = (1u64 << 33) - 3 * S as u64;
        let times: Vec<_> = (0..10)
            .map(|i| clock.time((first + i * S as u64) % (1 << 33), i * 1000))
            .collect();
        assert!(times.windows(2).all(|t| t[1] - t[0] == S), "{times:?}");
        assert_eq!(clock.starts.len(), 1);
        for (i, time) in times.iter().enumerate() {
            let stamp = (first + i as u64 * S as u64) % (1 << 33);
            assert_eq!(time_at(&clock.starts, stamp, i as u64 * 1000), *time);
        }
    }

    #[test]
    fn a_splice_goes_on_and_the_streams_stay_together() {
        let mut clock = Clock::default();
        assert_eq!(clock.time(900_000, 0), 900_000);
        assert_eq!(clock.time(900_100, 1), 900_100);
        // The video jumps, the audio has one old packet more, then follows.
        let video = clock.time(50 * S as u64, 2);
        assert_eq!(video, 900_100 + STEP);
        assert_eq!(clock.time(900_200, 3), 900_200);
        assert_eq!(clock.time(50 * S as u64 + 90, 4), video + 90);
        assert_eq!(clock.starts.len(), 2);
        assert_eq!(time_at(&clock.starts, 900_200, 3), 900_200);
        assert_eq!(time_at(&clock.starts, 50 * S as u64 + 90, 4), video + 90);
    }

    #[test]
    fn one_damaged_stamp_does_not_move_the_rest() {
        let mut clock = Clock::default();
        for i in 0..5 {
            clock.time(i * 3600, i);
        }
        clock.time(1 << 32, 5);
        for i in 6..100 {
            assert_eq!(clock.time(i * 3600, i), i as i64 * 3600);
        }
        assert_eq!(clock.starts.last().unwrap().delta, 0);
    }

    #[test]
    fn noise_has_a_limit() {
        let mut clock = Clock::default();
        let mut stamp = 7u64;
        for i in 0..3 * MAX_CLOCKS as u64 {
            stamp = stamp
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            clock.time(stamp >> 31, i);
        }
        assert!(clock.starts.len() <= MAX_CLOCKS);
    }
}
