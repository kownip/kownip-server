//! Ranking: which accepted release to take first.
//!
//! Releases are compared by these keys, in order, and the first key that
//! differs decides:
//!
//! 1. quality, by its place in the profile (higher is better), then the
//!    revision (a proper beats the first release), unless the profile does not
//!    prefer propers;
//! 2. the format score (higher);
//! 3. the preferred protocol;
//! 4. episodes (a no-op for a film): a season pack beats single episodes;
//!    otherwise fewer episodes first (more first for anime, where a batch is
//!    the usual release), then the lower first episode number;
//! 5. the indexer priority (a lower number);
//! 6. the indexer flags, when [`Context::prefer_indexer_flags`] is on: the
//!    release with more flags first;
//! 7. torrents only: seeders, then peers, each as a rounded base-10 logarithm,
//!    so 90 and 110 seeders tie, and 10 and 100 do not;
//! 8. Usenet only: age (fresher is better), in buckets of under an hour,
//!    under a day, under a week, then by the logarithm of the days;
//! 9. size: the nearest to the preferred size of the quality, in steps of
//!    200 MB. When the quality has no preferred size, the biggest wins. An
//!    unknown size ranks last.
//!
//! Equal releases keep the order they came in.

use std::cmp::Ordering;

use super::decision::{Context, Decision, Protocol, Release};
use super::size::{distance_from_preferred, total_minutes};
use super::upgrade::Propers;

/// A release with the decision made for it.
#[derive(Debug, Clone, Copy)]
pub struct Decided<'a> {
    /// The release.
    pub release: &'a Release,
    /// What [`decide`](super::decide) said about it.
    pub decision: &'a Decision,
}

const SIZE_STEP_MB: f64 = 200.0;
const BYTES_PER_MB: f64 = 1_048_576.0;

/// A rounded base-10 logarithm; 0 is below every other count.
fn log_bucket(n: u32) -> i32 {
    if n == 0 {
        -1
    } else {
        f64::from(n).log10().round() as i32
    }
}

/// Usenet age as a bucket: the smaller, the fresher.
fn age_bucket(minutes: u64) -> u32 {
    match minutes {
        0..=59 => 0,
        60..=1439 => 1,
        1440..=10079 => 2,
        _ => 3 + ((minutes as f64 / 1440.0).log10().round().max(0.0) as u32),
    }
}

/// Everything compared, taken once per release.
struct Key {
    quality_rank: Option<usize>,
    revision: (u8, u8),
    score: i32,
    preferred_protocol: bool,
    priority: u8,
    protocol: Protocol,
    full_season: bool,
    /// Higher is better: the episode count, turned over unless the title is anime.
    episodes: i64,
    first_episode: Option<u32>,
    flags: usize,
    seeders: Option<i32>,
    peers: Option<i32>,
    age: Option<u32>,
    /// Higher is better; `None` is worst.
    size: Option<i64>,
}

fn key(ctx: &Context<'_>, item: &Decided<'_>) -> Key {
    let (r, d) = (item.release, item.decision);
    let size = r.size_bytes.and_then(|bytes| {
        match ctx.limits_of(d.quality) {
            None => None,
            Some(limits) if limits.preferred.is_some() => {
                // Distance in MB per minute, back to MB for the whole release.
                let episodes = r.episode_count.filter(|n| *n > 0)?;
                let per_minute =
                    distance_from_preferred(limits, Some(bytes), ctx.runtime_minutes, episodes)?;
                let mb = per_minute * total_minutes(ctx.runtime_minutes, episodes);
                Some(-((mb / SIZE_STEP_MB).round() as i64))
            }
            Some(_) => Some(((bytes as f64 / BYTES_PER_MB) / SIZE_STEP_MB).round() as i64),
        }
    });
    Key {
        quality_rank: ctx.profile.rank(d.quality),
        revision: if ctx.propers == Propers::DoNotPrefer {
            (0, 0)
        } else {
            (d.revision.real, d.revision.version)
        },
        score: d.score,
        preferred_protocol: ctx.preferred_protocol == Some(r.protocol),
        priority: r.indexer_priority,
        protocol: r.protocol,
        full_season: r.parsed.episodes.full_season,
        episodes: if ctx.anime {
            i64::from(r.episode_count.unwrap_or(1))
        } else {
            -i64::from(r.episode_count.unwrap_or(1))
        },
        first_episode: r.parsed.episodes.episodes.iter().copied().min(),
        flags: if ctx.prefer_indexer_flags {
            r.flags.len()
        } else {
            0
        },
        seeders: r.seeders.map(log_bucket),
        peers: r.peers.map(log_bucket),
        age: r.age_minutes.map(age_bucket),
        size,
    }
}

/// Orders `a` against `b`: `Greater` when `a` ranks first.
fn better(a: &Key, b: &Key) -> Ordering {
    let both = |p: Protocol| a.protocol == p && b.protocol == p;
    a.quality_rank
        .cmp(&b.quality_rank)
        .then(a.revision.cmp(&b.revision))
        .then(a.score.cmp(&b.score))
        .then(a.preferred_protocol.cmp(&b.preferred_protocol))
        .then(a.full_season.cmp(&b.full_season))
        .then_with(|| {
            if a.full_season {
                Ordering::Equal
            } else {
                // The episode count (already turned for the title), then the
                // earlier episode.
                a.episodes.cmp(&b.episodes).then(
                    b.first_episode
                        .unwrap_or(u32::MAX)
                        .cmp(&a.first_episode.unwrap_or(u32::MAX)),
                )
            }
        })
        .then(b.priority.cmp(&a.priority))
        .then(a.flags.cmp(&b.flags))
        .then_with(|| {
            if both(Protocol::Torrent) {
                a.seeders.cmp(&b.seeders).then(a.peers.cmp(&b.peers))
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| {
            if both(Protocol::Usenet) {
                // Fresher is better; an unknown age is the oldest.
                b.age.unwrap_or(u32::MAX).cmp(&a.age.unwrap_or(u32::MAX))
            } else {
                Ordering::Equal
            }
        })
        .then(a.size.cmp(&b.size))
}

/// The accepted releases, best first, as indexes into `items`. A release that
/// was refused is left out. Releases that rank the same keep their order.
pub fn rank(ctx: &Context<'_>, items: &[Decided<'_>]) -> Vec<usize> {
    let mut keyed: Vec<(usize, Key)> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.decision.accepted())
        .map(|(n, i)| (n, key(ctx, i)))
        .collect();
    keyed.sort_by(|(_, a), (_, b)| better(b, a));
    keyed.into_iter().map(|(n, _)| n).collect()
}
