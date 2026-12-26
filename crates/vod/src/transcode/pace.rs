//! How fast this server converts video: what the probe measured on a sample,
//! corrected by what real conversions took.
//!
//! A cost is seconds of work for one second of film. Under 1 the server keeps
//! ahead of a viewer.
use super::{ffargs::CODEC_H264, spec::output_size};
use crate::api::capability::old_video_inputs;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, SystemTime},
};

/// The frame rate of a source whose probe has none. That is most Matroska films:
/// one frame of another length is enough.
const DEFAULT_FPS: f64 = 24.0;
/// How long a measured cost counts: a server that was busy with something else
/// is measured again.
const MEMORY: Duration = Duration::from_secs(6 * 3600);
/// A time that holds more than the conversion counts once it is the average of
/// this many seconds of film. A logo, black frames or a quiet scene cost a
/// fraction of the film, and seldom last a minute.
const LIMIT_FILM: f64 = 60.0;
/// The average is of about the last ten minutes: more than the end credits
/// weigh, and still so little that it follows a host that got slower.
const LIMIT_WINDOW: f64 = 600.0;

/// The software cost of one tone-map chain, in seconds for each megapixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// To read and decode the source.
    pub source: f64,
    /// To scale, tone map and encode the output.
    pub picture: f64,
    /// The host was too slow to be timed to the end: it costs this or more.
    pub at_least: bool,
    /// Used until the machine is quiet, and measured again then: something
    /// else worked on the machine meanwhile, so the conversion costs this or
    /// less, or an earlier start of the server measured it.
    #[serde(skip)]
    pub provisional: bool,
}

/// Seconds of work, for a frame or for a second of film.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    pub seconds: f64,
    /// It can be more.
    pub at_least: bool,
}

impl Cost {
    fn exact(seconds: f64) -> Cost {
        Cost {
            seconds,
            at_least: false,
        }
    }
}

impl Rates {
    /// The rates behind two timed conversions of one sample. `source` is the
    /// megapixels both read; `large` and `small` are (megapixels made, seconds).
    pub fn fit(source: f64, large: (f64, f64), small: (f64, f64)) -> Rates {
        let picture = ((large.1 - small.1) / (large.0 - small.0)).max(0.0);
        Rates {
            source: ((small.1 - picture * small.0) / source).max(0.0),
            picture,
            ..Default::default()
        }
    }
}

/// The software rates by tone-map chain; the empty name is SDR. Empty until the
/// probe finished.
pub type Costs = HashMap<String, Rates>;

/// One conversion, as far as its cost depends on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Work {
    /// Empty for software.
    pub backend: String,
    /// The output codec. It also says whether the output keeps HDR.
    pub codec: String,
    pub tone_map: String,
    pub src_codec: String,
    pub src_width: i64,
    pub src_height: i64,
    /// Zero when unknown.
    pub fps: f64,
    /// The height of the output.
    pub height: i64,
}

impl Work {
    fn fps(&self) -> f64 {
        if self.fps > 0.0 {
            self.fps
        } else {
            DEFAULT_FPS
        }
    }

    /// The cost of a frame at the output height `height`, from the probe. It
    /// measures H.264 made in software only: a short clip says little about a
    /// GPU at 4K.
    fn modelled(&self, costs: &Costs, height: i64) -> Option<Cost> {
        if !self.backend.is_empty() || self.codec != CODEC_H264 || self.src_height <= 0 {
            return None;
        }
        let rates = costs.get(&self.tone_map)?;
        let (width, height) = output_size(self.src_width, self.src_height, height);
        let picture = rates.picture * megapixels(width, height);
        // The probe decodes HEVC on many threads. The decoders of these codecs
        // cannot use as many, so what they cost is not known, only the rest.
        let old = old_video_inputs().contains(&self.src_codec.as_str());
        let source = if old {
            0.0
        } else {
            rates.source * megapixels(self.src_width, self.src_height)
        };
        let frame = source + picture;
        (frame > 0.0).then_some(Cost {
            seconds: frame,
            at_least: rates.at_least || old,
        })
    }

    fn key(&self) -> Key {
        (
            self.backend.clone(),
            self.codec.clone(),
            self.tone_map.clone(),
            self.src_codec.clone(),
            self.src_width,
            self.src_height,
        )
    }
}

pub fn megapixels(width: i64, height: i64) -> f64 {
    (width * height) as f64 / 1e6
}

/// Backend, output codec, tone-map chain, source codec, width and height.
type Key = (String, String, String, String, i64, i64);

#[derive(Clone, Copy, Debug)]
struct Measured {
    /// Seconds for each frame.
    frame: f64,
    at: SystemTime,
}

/// What conversions cost at most.
#[derive(Clone, Copy, Debug)]
struct Limit {
    /// Seconds for each frame, on average.
    frame: f64,
    /// The seconds of film behind the average, up to [`LIMIT_WINDOW`].
    film: f64,
    at: SystemTime,
}

/// The conversions of one kind, by output height.
#[derive(Debug, Default)]
struct Kind {
    measured: BTreeMap<i64, Measured>,
    limits: BTreeMap<i64, Limit>,
}

/// What real conversions took.
#[derive(Debug, Default)]
pub struct Ledger(HashMap<Key, Kind>);

impl Ledger {
    /// Adds the time of `film` seconds of `work`, as a `cost`, that holds
    /// something besides the conversion: a download, or other work on the
    /// machine. The conversion costs that or less.
    pub fn record_limit(&mut self, work: &Work, cost: f64, film: f64, now: SystemTime) {
        let frame = cost / work.fps();
        let limits = &mut self.0.entry(work.key()).or_default().limits;
        limits.retain(|_, l| fresh(l.at, now));
        let limit = limits.entry(work.height).or_insert(Limit {
            frame,
            film: 0.0,
            at: now,
        });
        limit.film = (limit.film + film).min(LIMIT_WINDOW);
        limit.frame += (frame - limit.frame) * (film / limit.film).min(1.0);
        limit.at = now;
    }

    /// Adds the measured `cost` of a piece of `work`.
    pub fn record(&mut self, work: &Work, cost: f64, now: SystemTime) {
        let frame = cost / work.fps();
        let heights = &mut self.0.entry(work.key()).or_default().measured;
        heights.retain(|_, m| fresh(m.at, now));
        heights
            .entry(work.height)
            .and_modify(|m| {
                // Scenes differ: one segment moves the average by a quarter.
                m.frame = (3.0 * m.frame + frame) / 4.0;
                m.at = now;
            })
            .or_insert(Measured { frame, at: now });
    }

    /// The expected cost of `work`; `None` when nothing was measured that says
    /// it. A conversion of the same kind at another height corrects the
    /// probe's answer: real films cost more or less than the sample. A limit
    /// only lowers what these say, and never what was measured at the height.
    pub fn cost(&self, work: &Work, costs: &Costs, now: SystemTime) -> Option<Cost> {
        let modelled = work.modelled(costs, work.height);
        // What `frame` at another height means at this one. The ratio of two
        // lower limits says nothing.
        let carried = |height: i64, frame: f64| {
            let here = modelled.filter(|cost| !cost.at_least)?;
            Some(here.seconds * frame / work.modelled(costs, height)?.seconds)
        };
        let kind = self.0.get(&work.key());
        let nearest = kind.and_then(|kind| {
            let known = kind.measured.iter().filter(|(_, m)| fresh(m.at, now));
            known.min_by_key(|(height, _)| (*height - work.height).abs())
        });
        let measured = nearest.and_then(|(height, m)| {
            if *height == work.height {
                return Some(m.frame);
            }
            carried(*height, m.frame)
        });
        let expected = measured.map(Cost::exact).or(modelled)?;
        let limit = kind.into_iter().flat_map(|kind| &kind.limits);
        let limit = limit
            .filter(|(_, l)| l.film >= LIMIT_FILM && fresh(l.at, now))
            .filter_map(|(height, l)| match nearest {
                Some((exact, _)) if *exact == work.height => None,
                _ if *height == work.height => Some(l.frame),
                // What was measured says more than another height's limit.
                Some(_) => None,
                None => carried(*height, l.frame),
            })
            .min_by(f64::total_cmp);
        let frame = match limit {
            Some(limit) if limit < expected.seconds => Cost::exact(limit),
            _ => expected,
        };
        Some(Cost {
            seconds: frame.seconds * work.fps(),
            ..frame
        })
    }
}

fn fresh(at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(at).map_or(true, |age| age < MEMORY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(height: i64) -> Work {
        Work {
            codec: "h264".into(),
            tone_map: "zscale".into(),
            src_codec: "hevc".into(),
            src_width: 3840,
            src_height: 2160,
            fps: 24.0,
            height,
            ..Default::default()
        }
    }

    fn near(got: Option<Cost>, want: f64) {
        let got = got.expect("a cost");
        assert!(!got.at_least, "{got:?}");
        let got = got.seconds;
        assert!((got - want).abs() < 1e-6, "got {got}, want {want}");
    }

    /// 0.4 for the source and 0.8 for a 4K picture, for a second of film.
    fn costs() -> Costs {
        let mp = megapixels(3840, 2160);
        let rates = Rates::fit(24.0 * mp, (24.0 * mp, 1.2), (6.0 * mp, 0.6));
        Costs::from([("zscale".to_string(), rates)])
    }

    #[test]
    fn the_sample_gives_the_cost_of_every_height() {
        let (ledger, now) = (Ledger::default(), SystemTime::now());
        near(ledger.cost(&work(2160), &costs(), now), 1.2);
        near(ledger.cost(&work(1080), &costs(), now), 0.6);
        let twice = Work {
            fps: 48.0,
            ..work(1080)
        };
        near(ledger.cost(&twice, &costs(), now), 1.2);
        // Nothing measured says what these cost.
        assert_eq!(ledger.cost(&work(1080), &Costs::new(), now), None);
        let gpu = Work {
            backend: "qsv".into(),
            ..work(2160)
        };
        assert_eq!(ledger.cost(&gpu, &costs(), now), None);
    }

    #[test]
    fn a_real_conversion_corrects_the_sample() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        ledger.record(&work(2160), 1.8, now);
        near(ledger.cost(&work(2160), &costs(), now), 1.8);
        near(ledger.cost(&work(1080), &costs(), now), 0.9);
        // A measured height counts as it is, and the nearest one corrects.
        ledger.record(&work(1080), 0.7, now);
        near(ledger.cost(&work(1080), &costs(), now), 0.7);
        near(ledger.cost(&work(2160), &costs(), now), 1.8);
        // Another kind of source is not touched.
        let small = Work {
            src_width: 1920,
            src_height: 1080,
            ..work(1080)
        };
        near(ledger.cost(&small, &costs(), now), 0.3);
        // An old measurement no longer counts.
        near(ledger.cost(&work(2160), &costs(), now + MEMORY), 1.2);
    }

    /// A conversion that ran is known. Its ratio to a lower limit is not.
    #[test]
    fn a_lower_limit_stays_one() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let mut costs = costs();
        costs.get_mut("zscale").unwrap().at_least = true;
        let limit = |seconds| Cost {
            seconds,
            at_least: true,
        };
        let close = |got: Option<Cost>, want: Cost| {
            let got = got.expect("a cost");
            assert!(got.at_least == want.at_least, "{got:?}");
            assert!((got.seconds - want.seconds).abs() < 1e-6, "{got:?}");
        };
        close(ledger.cost(&work(2160), &costs, now), limit(1.2));
        ledger.record(&work(1080), 2.0, now);
        near(ledger.cost(&work(1080), &costs, now), 2.0);
        close(ledger.cost(&work(2160), &costs, now), limit(1.2));
    }

    /// A conversion that keeps HDR has no tone map, as an SDR one, and costs
    /// something else. Neither says what the other one costs.
    #[test]
    fn an_output_codec_has_its_own_cost() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let sdr = Costs::from([(String::new(), costs()["zscale"])]);
        let gpu = |codec: &str| Work {
            backend: "qsv".into(),
            codec: codec.into(),
            tone_map: String::new(),
            ..work(2160)
        };
        ledger.record(&gpu("h264"), 0.2, now);
        assert_eq!(ledger.cost(&gpu("hevc10"), &sdr, now), None);
        ledger.record(&gpu("hevc10"), 0.9, now);
        near(ledger.cost(&gpu("hevc10"), &sdr, now), 0.9);
        near(ledger.cost(&gpu("h264"), &sdr, now), 0.2);
        let software = Work {
            backend: String::new(),
            ..gpu("hevc10")
        };
        assert_eq!(ledger.cost(&software, &sdr, now), None);
    }

    /// The probe decodes HEVC. For an older codec only the picture is known,
    /// until a conversion of it ran.
    #[test]
    fn an_old_source_costs_at_least_its_picture() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let old = Work {
            src_codec: "vc1".into(),
            ..work(2160)
        };
        let cost = ledger.cost(&old, &costs(), now).expect("a cost");
        assert!(
            cost.at_least && (cost.seconds - 0.8).abs() < 1e-6,
            "{cost:?}"
        );
        ledger.record(&work(2160), 1.2, now);
        assert_eq!(ledger.cost(&old, &costs(), now), Some(cost));
        ledger.record(&old, 1.5, now);
        near(ledger.cost(&old, &costs(), now), 1.5);
    }

    #[test]
    fn a_gpu_is_known_only_at_the_height_it_was_measured_at() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let gpu = |height| Work {
            backend: "qsv".into(),
            ..work(height)
        };
        ledger.record(&gpu(2160), 1.5, now);
        near(ledger.cost(&gpu(2160), &costs(), now), 1.5);
        assert_eq!(ledger.cost(&gpu(1080), &costs(), now), None);
    }

    /// A minute of film at the cost `cost`, in segments of 4 s.
    fn minute(ledger: &mut Ledger, work: &Work, cost: f64, now: SystemTime) {
        (0..15).for_each(|_| ledger.record_limit(work, cost, 4.0, now));
    }

    #[test]
    fn a_limit_lowers_the_cost_of_every_height_and_never_raises_it() {
        let now = SystemTime::now();
        let mut ledger = Ledger::default();
        minute(&mut ledger, &work(1080), 3.0, now);
        near(ledger.cost(&work(1080), &costs(), now), 0.6);
        near(ledger.cost(&work(2160), &costs(), now), 1.2);

        let mut ledger = Ledger::default();
        (0..14).for_each(|_| ledger.record_limit(&work(1080), 0.3, 4.0, now));
        near(ledger.cost(&work(1080), &costs(), now), 0.6);
        ledger.record_limit(&work(1080), 0.3, 4.0, now);
        near(ledger.cost(&work(1080), &costs(), now), 0.3);
        near(ledger.cost(&work(2160), &costs(), now), 0.6);
        // A slow download at the raised height takes nothing back.
        minute(&mut ledger, &work(2160), 5.0, now);
        near(ledger.cost(&work(2160), &costs(), now), 0.6);
        // It is forgotten as a measurement is.
        near(ledger.cost(&work(1080), &costs(), now + MEMORY), 0.6);
        // Without any figure it says nothing: the cost stays unknown.
        assert_eq!(ledger.cost(&work(1080), &Costs::new(), now), None);
    }

    #[test]
    fn what_was_measured_wins_over_a_limit() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        minute(&mut ledger, &work(1080), 0.3, now);
        ledger.record(&work(2160), 1.8, now);
        near(ledger.cost(&work(2160), &costs(), now), 1.8);
        // 0.9 from the other height, but this height was seen to take less.
        near(ledger.cost(&work(1080), &costs(), now), 0.3);
        near(
            ledger.cost(&work(720), &costs(), now),
            1.5 * (0.4 + 0.8 / 9.0),
        );
        ledger.record(&work(1080), 0.7, now);
        near(ledger.cost(&work(1080), &costs(), now), 0.7);
    }

    /// The host was too slow for the probe: its ratio says nothing, but the
    /// height itself was seen to take less.
    #[test]
    fn a_limit_replaces_a_lower_limit_at_its_height_only() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let mut costs = costs();
        costs.get_mut("zscale").unwrap().at_least = true;
        minute(&mut ledger, &work(1080), 0.3, now);
        near(ledger.cost(&work(1080), &costs, now), 0.3);
        assert!(ledger.cost(&work(2160), &costs, now).unwrap().at_least);
    }

    /// The sample was timed beside a conversion and cost twice as much. The
    /// limit is a time, not a factor: it does not count again on the figure of
    /// the quiet machine.
    #[test]
    fn a_limit_is_not_applied_twice() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        let quiet = costs();
        let mut busy = quiet.clone();
        let rates = busy.get_mut("zscale").unwrap();
        (rates.source, rates.picture) = (2.0 * rates.source, 2.0 * rates.picture);
        near(ledger.cost(&work(1080), &busy, now), 1.2);
        minute(&mut ledger, &work(1080), 0.75, now);
        near(ledger.cost(&work(1080), &busy, now), 0.75);
        near(ledger.cost(&work(2160), &busy, now), 1.5);
        near(ledger.cost(&work(1080), &quiet, now), 0.6);
        near(ledger.cost(&work(2160), &quiet, now), 1.2);
    }

    /// The credits at the end of a film are cheap. After them the next film
    /// is not expected to be.
    #[test]
    fn cheap_minutes_count_for_their_share() {
        let (mut ledger, now) = (Ledger::default(), SystemTime::now());
        (0..30).for_each(|_| minute(&mut ledger, &work(1080), 0.6, now));
        (0..4).for_each(|_| minute(&mut ledger, &work(1080), 0.2, now));
        let cost = ledger.cost(&work(1080), &costs(), now).unwrap().seconds;
        assert!((0.4..0.6).contains(&cost), "{cost}");
    }
}
