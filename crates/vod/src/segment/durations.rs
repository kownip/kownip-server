use super::*;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SegmentDurationItem {
    pub segment_index: u32,
    pub repeat_count: u32,
    pub time: u64,
    pub duration: u64,
    pub discontinuity: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SegmentDurations {
    pub items: Vec<SegmentDurationItem>,
    pub segment_count: u32,
    pub timescale: u32,
    pub discontinuities: u32,
    pub start_time: u64,
    pub end_time: u64,
    pub duration: u64,
}
#[cfg(test)]
impl SegmentDurations {
    pub fn expand(&self) -> (Vec<u64>, Vec<u64>) {
        let (mut a, mut b) = (vec![], vec![]);
        for it in &self.items {
            let mut t = it.time;
            for _ in 0..it.repeat_count {
                a.push(t);
                t = t.wrapping_add(it.duration);
                b.push(t);
            }
        }
        (a, b)
    }
}
#[derive(Clone, Debug, Default)]
pub struct SequenceInfo {
    pub key_frames: Option<KeyFrames>,
    pub last_key_frame_time: u64,
}
struct DurationsContext {
    result: SegmentDurations,
    discontinuity: bool,
    segment_index: u32,
    align: Option<AlignContext>,
    cur_time: u64,
    clip_end_time: u64,
    aligned_time: u64,
}
impl DurationsContext {
    fn add(&mut self, mut duration: u32, count: u32) {
        let mut cur = self.cur_time;
        self.cur_time = cur.wrapping_add((duration as u64).wrapping_mul(count as u64));
        if let Some(align) = self.align.as_mut() {
            let next =
                align_to_key_frames(align, self.cur_time as i64, self.clip_end_time as i64) as u64;
            cur = self.aligned_time;
            duration = next.wrapping_sub(self.aligned_time) as u32;
            self.aligned_time = next;
        }
        if self
            .result
            .items
            .last()
            .is_none_or(|it| it.duration != duration as u64 || self.discontinuity)
        {
            self.result.items.push(SegmentDurationItem {
                segment_index: self.segment_index,
                time: cur,
                duration: duration as u64,
                repeat_count: count,
                discontinuity: self.discontinuity,
            });
            self.discontinuity = false;
        } else {
            let it = self.result.items.last_mut().unwrap();
            it.repeat_count = it.repeat_count.wrapping_add(count);
        }
        self.result.segment_count = self.result.segment_count.wrapping_add(count);
        self.segment_index = self.segment_index.wrapping_add(count);
    }
}
pub struct EstimateParams<'a> {
    pub conf: &'a Conf,
    pub timing: media::ClipTiming,
    pub cur_clip_duration: u64,
    pub initial_segment_index: u32,
    pub seq: SequenceInfo,
}
pub fn estimate_segment_durations(p: EstimateParams<'_>) -> Result<SegmentDurations, Error> {
    let conf = p.conf;
    let timing = p.timing;
    let count = timing.durations.len();
    if count == 0 {
        return Err(ERR_BAD_DATA.clone());
    }
    let first_time = timing.first_time as i64;
    let align = p
        .seq
        .key_frames
        .map(|keys| AlignContext::new(first_time, keys));
    let mut ctx = DurationsContext {
        result: Default::default(),
        discontinuity: false,
        segment_index: p.initial_segment_index,
        align,
        cur_time: 0,
        clip_end_time: 0,
        aligned_time: 0,
    };
    let mut offset = timing.first_segment_alignment_offset;
    let mut duration = p.cur_clip_duration;
    for i in 0..count {
        let clip_time = timing.times[i];
        ctx.cur_time = clip_time.wrapping_sub(offset as u64);
        ctx.aligned_time = clip_time;
        ctx.clip_end_time = clip_time.wrapping_add(duration);
        let mut limit;
        if timing.segment_base_time != media::SEGMENT_BASE_TIME_RELATIVE {
            let new = conf
                .segment_index_no_discontinuity(clip_time.wrapping_sub(timing.segment_base_time));
            if new < ctx.segment_index {
                return Err(ERR_BAD_MAPPING.clone());
            }
            ctx.segment_index = new;
            limit = conf.segment_count(ctx.clip_end_time.wrapping_sub(timing.segment_base_time));
            if limit == INVALID_SEGMENT_COUNT {
                return Err(ERR_BAD_DATA.clone());
            }
            limit = if limit > ctx.segment_index {
                limit - 1
            } else {
                ctx.segment_index
            };
            if ctx.segment_index < limit {
                let end = conf.end_offset(ctx.segment_index);
                ctx.add(
                    timing
                        .segment_base_time
                        .wrapping_add(end)
                        .wrapping_sub(clip_time) as u32,
                    1,
                );
            }
        } else {
            let start = conf.start_offset(ctx.segment_index);
            limit = conf.segment_count(start.wrapping_add(offset as u64).wrapping_add(duration));
            if limit == INVALID_SEGMENT_COUNT {
                return Err(ERR_BAD_DATA.clone());
            }
            limit = if limit > ctx.segment_index {
                limit - 1
            } else {
                ctx.segment_index
            };
        }
        let boot = conf.bootstrap_count.min(limit);
        while ctx.segment_index < boot {
            ctx.add(conf.bootstrap_durations[ctx.segment_index as usize], 1);
        }
        let mut n = limit - ctx.segment_index;
        if ctx.align.is_some() {
            n = 1;
        }
        while ctx.segment_index < limit {
            ctx.add(conf.segment_duration as u32, n);
        }
        ctx.add(ctx.clip_end_time.wrapping_sub(ctx.cur_time) as u32, 1);
        if let Some(item) = ctx.result.items.pop_if(|it| it.duration == 0) {
            ctx.result.segment_count = ctx.result.segment_count.wrapping_sub(item.repeat_count);
        }
        if i + 1 < count {
            duration = timing.durations[i + 1] as u64;
            ctx.discontinuity = true;
            offset = 0;
        }
    }
    if ctx.result.segment_count > MAX_SEGMENT_COUNT {
        return Err(ERR_BAD_MAPPING.clone());
    }
    ctx.result.timescale = 1000;
    ctx.result.discontinuities = (count - 1) as u32;
    Ok(ctx.result)
}
pub fn estimate_for_set(
    conf: &Conf,
    timing: media::ClipTiming,
    discontinuity: bool,
    initial: u32,
    seq: SequenceInfo,
    single_duration: u64,
) -> Result<SegmentDurations, Error> {
    let start = timing.first_time;
    if !timing.durations.is_empty() && discontinuity {
        let duration = timing.durations[0] as u64;
        let end = timing.times[timing.durations.len() - 1]
            .wrapping_add(*timing.durations.last().unwrap() as u64);
        let total = timing.total_duration;
        let mut r = estimate_segment_durations(EstimateParams {
            conf,
            timing,
            cur_clip_duration: duration,
            initial_segment_index: initial,
            seq,
        })?;
        r.start_time = start;
        r.end_time = end;
        r.duration = total;
        return Ok(r);
    }
    let duration = if timing.durations.is_empty() {
        single_duration
    } else {
        timing.total_duration
    };
    let synth = media::ClipTiming {
        durations: vec![duration as u32],
        times: vec![start],
        segment_base_time: timing.segment_base_time,
        first_time: start,
        ..Default::default()
    };
    let mut r = estimate_segment_durations(EstimateParams {
        conf,
        timing: synth,
        cur_clip_duration: duration,
        initial_segment_index: initial,
        seq,
    })?;
    r.start_time = start;
    r.end_time = start.wrapping_add(duration);
    r.duration = duration;
    Ok(r)
}
#[derive(Clone, Debug, Default)]
pub struct AccurateTrack {
    pub media_type: media::MediaType,
    pub timescale: u32,
    pub duration_millis: u32,
    pub duration: u64,
    pub frames: Vec<media::Frame>,
}
pub fn total_duration(
    seqs: &[Vec<AccurateTrack>],
    policy: DurationPolicy,
    filter: media::MediaType,
) -> u64 {
    let mut result = 0u64;
    let has_av = seqs.iter().flatten().any(|t| {
        t.media_type == media::MediaType::Video || t.media_type == media::MediaType::Audio
    });
    for t in seqs.iter().flatten() {
        if filter != media::MediaType::None && t.media_type != filter {
            continue;
        }
        if filter == media::MediaType::None && has_av && t.media_type == media::MediaType::Subtitle
        {
            continue;
        }
        let d = t.duration_millis as u64;
        if policy == DurationPolicy::Min {
            if d > 0 && (result == 0 || d < result) {
                result = d;
            }
        } else {
            result = result.max(d);
        }
    }
    result
}
struct BoundaryIterator<'a> {
    conf: &'a Conf,
    segment_index: u32,
    segment_count: u32,
    last_boundary: u64,
}
impl<'a> BoundaryIterator<'a> {
    fn new(conf: &'a Conf, count: u32) -> Self {
        Self {
            conf,
            segment_index: 0,
            segment_count: count,
            last_boundary: conf.bootstrap_total as u64,
        }
    }
    fn next(&mut self) -> u64 {
        if self.segment_index.wrapping_add(1) >= self.segment_count {
            return u32::MAX as u64;
        }
        let result = if self.segment_index < self.conf.bootstrap_count {
            self.conf.bootstrap_end[self.segment_index as usize] as u64
        } else {
            self.last_boundary = self.last_boundary.wrapping_add(self.conf.segment_duration);
            self.last_boundary
        };
        self.segment_index += 1;
        result
    }
    fn skip(&mut self, count: u32) {
        self.segment_index = self
            .segment_index
            .wrapping_add(count)
            .min(self.segment_count);
        if self.segment_index > self.conf.bootstrap_count {
            self.last_boundary = (self.conf.bootstrap_total as u64).wrapping_add(
                (self.segment_index - self.conf.bootstrap_count) as u64
                    * self.conf.segment_duration,
            );
        }
    }
}
fn emit(result: &mut SegmentDurations, index: u32, start: u64, duration: u64) {
    if result.items.last().is_none_or(|it| it.duration != duration) {
        result.items.push(SegmentDurationItem {
            segment_index: index,
            time: start,
            duration,
            ..Default::default()
        });
    }
    let it = result.items.last_mut().unwrap();
    it.repeat_count = it.repeat_count.wrapping_add(1);
}
pub fn accurate_segment_durations(
    conf: &Conf,
    seqs: &[Vec<AccurateTrack>],
    filter: media::MediaType,
    timing_present: bool,
    audio_filtering_needed: bool,
) -> Result<SegmentDurations, Error> {
    if timing_present {
        return Err(ERR_FALLBACK_ESTIMATE.clone());
    }
    let mut main: Option<&AccurateTrack> = None;
    let mut reference: Option<&AccurateTrack> = None;
    for t in seqs.iter().flatten() {
        if filter != media::MediaType::None && t.media_type != filter {
            continue;
        }
        if main.is_none_or(|m| t.media_type.0 < m.media_type.0) {
            main = Some(t);
        }
        if reference.is_none_or(|r| {
            if conf.manifest_duration_policy == DurationPolicy::Min {
                t.duration_millis > 0
                    && (r.duration_millis == 0 || t.duration_millis < r.duration_millis)
            } else {
                t.duration_millis > r.duration_millis
            }
        }) {
            reference = Some(t);
        }
    }
    let main = main.ok_or_else(|| ERR_BAD_DATA.clone())?;
    let reference = reference.unwrap();
    if main.media_type != media::MediaType::Video
        && (main.media_type != media::MediaType::Audio || audio_filtering_needed)
    {
        return Err(ERR_FALLBACK_ESTIMATE.clone());
    }
    let duration = reference.duration_millis as u64;
    let mut result = SegmentDurations {
        segment_count: conf.segment_count(duration),
        timescale: main.timescale,
        ..Default::default()
    };
    if result.segment_count > MAX_SEGMENT_COUNT {
        return Err(ERR_BAD_DATA.clone());
    }
    let aligned = conf.align && main.media_type == media::MediaType::Video;
    let (mut index, mut acc, mut start, mut fidx) = (0u32, 0u64, 0u64, 0usize);
    if conf.bootstrap_count > 0 {
        let mut limit = media::rescale_time(conf.bootstrap_end[0] as u64, 1000, result.timescale);
        'boot: while fidx < main.frames.len() {
            let frame = main.frames[fidx];
            while acc >= limit
                && index + 1 < result.segment_count
                && (!aligned || frame.key_frame != 0)
            {
                emit(&mut result, index, start, acc.wrapping_sub(start));
                start = acc;
                index += 1;
                if index >= conf.bootstrap_count {
                    break 'boot;
                }
                limit = media::rescale_time(
                    conf.bootstrap_end[index as usize] as u64,
                    1000,
                    result.timescale,
                );
            }
            acc = acc.wrapping_add(frame.duration as u64);
            fidx += 1;
        }
    }
    let mut limit_ms = (conf.bootstrap_total as u64).wrapping_add(conf.segment_duration);
    let mut limit = media::rescale_time(limit_ms, 1000, result.timescale);
    while fidx < main.frames.len() {
        let frame = main.frames[fidx];
        while acc >= limit && index + 1 < result.segment_count && (!aligned || frame.key_frame != 0)
        {
            emit(&mut result, index, start, acc.wrapping_sub(start));
            index += 1;
            start = acc;
            limit_ms = limit_ms.wrapping_add(conf.segment_duration);
            limit = media::rescale_time(limit_ms, 1000, result.timescale);
        }
        acc = acc.wrapping_add(frame.duration as u64);
        fidx += 1;
    }
    if main.duration_millis < reference.duration_millis && !aligned {
        let mut it = BoundaryIterator::new(conf, result.segment_count);
        it.skip(index);
        let total = media::rescale_time(reference.duration, reference.timescale, result.timescale);
        while acc < total && index + 1 < result.segment_count {
            let limit = media::rescale_time(it.next(), 1000, result.timescale).min(total);
            acc = limit;
            emit(&mut result, index, start, acc.wrapping_sub(start));
            index += 1;
            start = acc;
        }
        acc = total;
    }
    while index < result.segment_count {
        emit(&mut result, index, start, acc.wrapping_sub(start));
        index += 1;
        start = acc;
    }
    if let Some(it) = result.items.pop_if(|it| it.duration == 0) {
        result.segment_count = result.segment_count.wrapping_sub(it.repeat_count);
    }
    result.start_time = 0;
    result.end_time = duration;
    result.duration = duration;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config(d: u64, bootstrap: bool, align: bool, policy: CountPolicy) -> Conf {
        let mut c = Conf {
            segment_duration: if bootstrap { 10000 } else { d },
            bootstrap_durations: if bootstrap {
                vec![1000, 3000, 5000]
            } else {
                vec![]
            },
            align,
            count_policy: policy,
            durations_mode: DurationsMode::Accurate,
            ..Default::default()
        };
        c.init_config().unwrap();
        c
    }
    fn video(gop: bool) -> AccurateTrack {
        AccurateTrack {
            media_type: media::MediaType::Video,
            timescale: 1000,
            duration_millis: 34500,
            duration: 34500,
            frames: (0..69)
                .map(|i| media::Frame {
                    duration: 500,
                    size: 1000,
                    key_frame: if !gop || i % 6 == 0 { 1 } else { 0 },
                    ..Default::default()
                })
                .collect(),
        }
    }
    #[test]
    fn accurate_matrix() {
        let mut cells = 0;
        for (d, boot) in [(9000, false), (3000, false), (0, true)] {
            for align in [false, true] {
                for policy in [
                    CountPolicy::LastShort,
                    CountPolicy::LastLong,
                    CountPolicy::LastRounded,
                ] {
                    for gop in [false, true] {
                        let c = config(d, boot, align, policy);
                        let track = video(gop);
                        let r = accurate_segment_durations(
                            &c,
                            &[vec![track.clone()]],
                            media::MediaType::None,
                            false,
                            false,
                        )
                        .unwrap();
                        cells += 1;
                        let (starts, ends) = r.expand();
                        assert_eq!(starts.len(), r.segment_count as usize);
                        assert_eq!(ends.last().copied(), Some(34500));
                        assert_eq!(starts[0], 0);
                        for i in 1..starts.len() {
                            assert_eq!(starts[i], ends[i - 1]);
                            assert!(starts[i] <= ends[i]);
                        }
                        assert_eq!(
                            ends.iter().zip(&starts).map(|(e, s)| e - s).sum::<u64>(),
                            34500
                        );
                        if !align {
                            assert_eq!(r.segment_count, c.segment_count(34500));
                            let want = estimate_for_set(
                                &c,
                                media::ClipTiming::default(),
                                false,
                                0,
                                SequenceInfo::default(),
                                34500,
                            )
                            .unwrap();
                            assert_eq!((starts, ends), want.expand());
                        } else {
                            assert!(r.segment_count <= c.segment_count(34500));
                            for s in starts.iter().skip(1) {
                                assert!(*s == 34500 || (*s % 500 == 0 && (!gop || *s % 3000 == 0)));
                            }
                            if !gop {
                                let plain = config(d, boot, false, policy);
                                let u = accurate_segment_durations(
                                    &plain,
                                    &[vec![track]],
                                    media::MediaType::None,
                                    false,
                                    false,
                                )
                                .unwrap();
                                assert_eq!((starts, ends), u.expand());
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(cells, 36);
    }
    #[test]
    fn accurate_fallbacks_and_iterator() {
        let c = config(0, true, false, CountPolicy::LastShort);
        let v = video(true);
        assert!(
            accurate_segment_durations(&c, &[vec![v]], media::MediaType::None, true, false)
                .unwrap_err()
                .is(&ERR_FALLBACK_ESTIMATE)
        );
        let a = AccurateTrack {
            media_type: media::MediaType::Audio,
            ..Default::default()
        };
        assert!(
            accurate_segment_durations(&c, &[vec![a]], media::MediaType::None, false, true)
                .unwrap_err()
                .is(&ERR_FALLBACK_ESTIMATE)
        );
        let s = AccurateTrack {
            media_type: media::MediaType::Subtitle,
            ..Default::default()
        };
        assert!(
            accurate_segment_durations(&c, &[vec![s]], media::MediaType::None, false, false)
                .unwrap_err()
                .is(&ERR_FALLBACK_ESTIMATE)
        );
        assert!(accurate_segment_durations(&c, &[], media::MediaType::None, false, false).is_err());
        let mut it = BoundaryIterator::new(&c, 6);
        assert_eq!(
            (0..5).map(|_| it.next()).collect::<Vec<_>>(),
            vec![1000, 4000, 9000, 19000, 29000]
        );
        assert_eq!(it.next(), u32::MAX as u64);
        let mut it = BoundaryIterator::new(&c, 6);
        it.skip(3);
        assert_eq!(it.next(), 19000);
    }
    #[test]
    fn duration_policy() {
        let v = AccurateTrack {
            media_type: media::MediaType::Video,
            duration_millis: 34469,
            ..Default::default()
        };
        let a = AccurateTrack {
            media_type: media::MediaType::Audio,
            duration_millis: 34000,
            ..Default::default()
        };
        let s = AccurateTrack {
            media_type: media::MediaType::Subtitle,
            duration_millis: 99999,
            ..Default::default()
        };
        let seqs = vec![vec![v, a, s.clone()]];
        assert_eq!(
            total_duration(&seqs, DurationPolicy::Max, media::MediaType::None),
            34469
        );
        assert_eq!(
            total_duration(&seqs, DurationPolicy::Min, media::MediaType::None),
            34000
        );
        assert_eq!(
            total_duration(&seqs, DurationPolicy::Max, media::MediaType::Subtitle),
            99999
        );
        assert_eq!(
            total_duration(&[vec![s]], DurationPolicy::Max, media::MediaType::None),
            99999
        );
    }
}
