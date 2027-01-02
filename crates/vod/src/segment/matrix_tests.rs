use super::*;
struct PhpRandom {
    seed: i64,
}
impl PhpRandom {
    fn new(s: i64) -> Self {
        let mut r = Self {
            seed: s.abs() % 9999999 + 1,
        };
        r.num(0, 1);
        r
    }
    fn num(&mut self, min: i64, max: i64) -> i64 {
        self.seed = self.seed * 125 % 2796203;
        self.seed % (max - min + 1) + min
    }
}
fn key_clip(limit: u32) -> (u64, Vec<u32>) {
    let mut r = PhpRandom::new(0);
    let first = r.num(0, 1000) as u64;
    let mut pos = first;
    let mut durs = vec![];
    loop {
        let d = r.num(500, 4000) as u32;
        pos += d as u64;
        if pos > limit as u64 {
            break;
        }
        durs.push(d);
    }
    (first, durs)
}
fn sequence(times: &[u64], durations: &[u32], want: bool) -> SequenceInfo {
    if !want {
        return Default::default();
    }
    let mut out = Vec::new();
    let mut first = 0i64;
    let mut last = 0;
    for (i, (&t, &d)) in times.iter().zip(durations).enumerate() {
        let (offset, keys) = key_clip(d);
        let fk = t + offset;
        if i == 0 {
            first = (fk - times[0]) as i64;
        } else if fk > last {
            out.push((fk - last) as u32);
        }
        let sum: u64 = keys.iter().map(|&n| n as u64).sum();
        out.extend(keys);
        last = fk + sum;
    }
    SequenceInfo {
        key_frames: Some(KeyFrames {
            first,
            durations: out,
            leads: vec![],
        }),
        last_key_frame_time: last,
    }
}
fn timing(d: &[u32], times: &[u64], base: u64) -> media::ClipTiming {
    media::ClipTiming {
        durations: d.to_vec(),
        times: times.to_vec(),
        original_times: times.to_vec(),
        segment_base_time: base,
        total_duration: d.iter().map(|&n| n as u64).sum(),
        first_time: times[0],
        ..Default::default()
    }
}
