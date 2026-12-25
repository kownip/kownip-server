//! How fast this server converts video: what the probe measured on a sample,
//! corrected by what real conversions took.
//!
//! A cost is seconds of work for one second of film. Under 1 the server keeps
//! ahead of a viewer.
use super::{ffargs::CODEC_H264, spec::output_size};
use crate::api::capability::old_video_inputs;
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

/// The software cost of one tone-map chain, in seconds for each megapixel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    /// To read and decode the source.
    pub source: f64,
    /// To scale, tone map and encode the output.
    pub picture: f64,
    /// The host was too slow to be timed to the end: it costs this or more.
    pub at_least: bool,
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
            at_least: false,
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

/// What real conversions took, by kind and output height.
#[derive(Debug, Default)]
pub struct Ledger(HashMap<Key, BTreeMap<i64, Measured>>);

impl Ledger {
    /// Adds the measured `cost` of a piece of `work`.
    pub fn record(&mut self, work: &Work, cost: f64, now: SystemTime) {
        let frame = cost / work.fps();
        let heights = self.0.entry(work.key()).or_default();
        heights.retain(|_, m| fresh(m, now));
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
    /// probe's answer: real films cost more or less than the sample.
    pub fn cost(&self, work: &Work, costs: &Costs, now: SystemTime) -> Option<Cost> {
        let modelled = work.modelled(costs, work.height);
        let nearest = self.0.get(&work.key()).and_then(|heights| {
            heights
                .iter()
                .filter(|(_, m)| fresh(m, now))
                .min_by_key(|(height, _)| (*height - work.height).abs())
        });
        let frame = match nearest {
            Some((height, m)) if *height == work.height => Cost::exact(m.frame),
            Some((height, m)) if modelled.is_some_and(|cost| !cost.at_least) => {
                Cost::exact(modelled?.seconds * m.frame / work.modelled(costs, *height)?.seconds)
            }
            // The ratio of two lower limits says nothing.
            _ => modelled?,
        };
        Some(Cost {
            seconds: frame.seconds * work.fps(),
            ..frame
        })
    }
}

fn fresh(m: &Measured, now: SystemTime) -> bool {
    now.duration_since(m.at).map_or(true, |age| age < MEMORY)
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
}
