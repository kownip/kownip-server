//! How often one address gets an answer. The table is cleaned while a packet
//! is handled, so an idle server runs nothing for it.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Answers for one address in any second.
pub(crate) const PER_ADDRESS: u32 = 20;
/// Answers for all addresses together in any second.
pub(crate) const TOGETHER: u32 = 200;
/// The most addresses remembered. While the table is full of busy addresses,
/// a new one waits.
const MAX_ADDRESSES: usize = 1024;

/// At most `n` hits in any second: half of them at once, then one every
/// `2 / n` seconds. It remembers only when the next hit would be on time.
#[derive(Clone, Copy)]
struct Pace {
    every: Duration,
    ahead: Duration,
}

impl Pace {
    fn new(n: u32) -> Pace {
        let every = Duration::from_secs(2) / n;
        Pace {
            every,
            ahead: every * (n / 2 - 1),
        }
    }

    fn is_free(self, next: Instant, now: Instant) -> bool {
        next.saturating_duration_since(now) <= self.ahead
    }

    fn take(self, next: &mut Instant, now: Instant) -> bool {
        let free = self.is_free(*next, now);
        if free {
            *next = (*next).max(now) + self.every;
        }
        free
    }
}

pub(crate) struct Limiter {
    one: Pace,
    all: Pace,
    next: HashMap<IpAddr, Instant>,
    next_of_all: Instant,
    swept: Option<Instant>,
}

impl Limiter {
    pub(crate) fn new(now: Instant) -> Limiter {
        Limiter {
            one: Pace::new(PER_ADDRESS),
            all: Pace::new(TOGETHER),
            next: HashMap::new(),
            next_of_all: now,
            swept: None,
        }
    }

    /// Whether `ip` may have an answer `now`.
    pub(crate) fn take(&mut self, ip: IpAddr, now: Instant) -> bool {
        // First, so a flood of made-up addresses does not fill the table.
        if !self.all.is_free(self.next_of_all, now) {
            return false;
        }
        if self.next.len() >= MAX_ADDRESSES && !self.next.contains_key(&ip) && !self.sweep(now) {
            return false;
        }
        let next = self.next.entry(ip).or_insert(now);
        self.one.take(next, now) && self.all.take(&mut self.next_of_all, now)
    }

    /// Forgets the addresses whose limit is unused again, at most once a
    /// second. `false` when the table is still full.
    fn sweep(&mut self, now: Instant) -> bool {
        if self
            .swept
            .is_some_and(|at| now - at < Duration::from_secs(1))
        {
            return false;
        }
        self.swept = Some(now);
        self.next.retain(|_, next| *next > now);
        self.next.len() < MAX_ADDRESSES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u32) -> IpAddr {
        IpAddr::V4((0x0a00_0000 + n).into())
    }

    /// The most passes in any second of `times`.
    fn busiest(times: &[Duration]) -> usize {
        times
            .iter()
            .map(|from| {
                times
                    .iter()
                    .filter(|at| *at >= from && **at < *from + Duration::from_secs(1))
                    .count()
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn one_address_gets_at_most_its_share_in_any_second() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let passed: Vec<Duration> = (0..5000)
            .map(Duration::from_millis)
            .filter(|at| limiter.take(ip(1), start + *at))
            .collect();
        let most = busiest(&passed);
        assert!((19..=PER_ADDRESS as usize).contains(&most), "{most}");
        // Another address is not held back by it.
        assert!(limiter.take(ip(2), start + Duration::from_secs(5)));
    }

    #[test]
    fn all_addresses_share_one_limit_and_the_table_stays_small() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let passed: Vec<Duration> = (0..300_000u32)
            .map(|n| (n, Duration::from_micros(u64::from(n) * 10)))
            .filter(|(n, at)| limiter.take(ip(*n), start + *at))
            .map(|(_, at)| at)
            .collect();
        let most = busiest(&passed);
        assert!((190..=TOGETHER as usize).contains(&most), "{most}");
        assert!(limiter.next.len() <= MAX_ADDRESSES);
        // The flood is over: a new address is answered again.
        assert!(limiter.take(ip(9_999_999), start + Duration::from_secs(10)));
    }
}
