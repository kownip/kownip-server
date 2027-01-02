//! The order of a row: mostly the better rated titles in front, and some of the
//! others between them. It is another one each day.

use std::hash::{DefaultHasher, Hash, Hasher};

/// The titles that a row is chosen from: its best, by its own ranking.
pub(super) const POOL: usize = 30;

const TEN: usize = 10;
/// How many of the first ten places, and of the second ten, go to the better
/// rated part of the pool.
const BETTER: [usize; 2] = [8, 6];

/// Random numbers that are the same for the same seed.
#[derive(Clone)]
pub(super) struct Dice(DefaultHasher);

impl Dice {
    pub(super) fn new(seed: impl Hash) -> Dice {
        let mut hasher = DefaultHasher::new();
        seed.hash(&mut hasher);
        Dice(hasher)
    }

    /// The dice of a part of what these are for, such as one row of a page.
    pub(super) fn of(&self, part: &str) -> Dice {
        let mut dice = self.clone();
        part.hash(&mut dice.0);
        dice
    }

    /// Puts `items` in a random order. The same two stand in the same order,
    /// whatever other items there are.
    pub(super) fn shuffle<T, K: Hash>(&self, items: &mut [T], name: impl Fn(&T) -> K) {
        items.sort_by_cached_key(|item| {
            let mut hasher = self.0.clone();
            name(item).hash(&mut hasher);
            hasher.finish()
        });
    }
}

/// How many of `places`, which begin at the place `from`, go to the better rated.
fn better(from: usize, places: usize) -> usize {
    let share = BETTER[(from / TEN).min(BETTER.len() - 1)];
    (places * share + TEN / 2) / TEN
}

/// A row of `places` titles out of `pool`, and the titles that it does not take.
/// A pool that is no larger than the row is in it whole.
pub(super) fn mixed<K: Hash + Clone, T>(
    mut pool: Vec<(K, T)>,
    places: usize,
    quality: impl Fn(&T) -> f64,
    dice: &Dice,
) -> (Vec<(K, T)>, Vec<(K, T)>) {
    let places = places.min(pool.len());
    let tens = |from: usize| (from, TEN.min(places - from));
    let tens: Vec<(usize, usize)> = (0..places).step_by(TEN).map(tens).collect();
    let needed: usize = tens.iter().map(|&(from, n)| better(from, n)).sum();
    pool.sort_by(|a, b| quality(&b.1).total_cmp(&quality(&a.1)));
    // The better half, or more where a row takes nearly all of its pool.
    let others = (pool.len() / 2).min(pool.len() - needed);
    let mut lower = pool.split_off(pool.len() - others);
    let mut upper = pool;
    let name = |(key, _): &(K, T)| key.clone();
    dice.of("who").shuffle(&mut upper, name);
    dice.of("who").shuffle(&mut lower, name);
    let mut row: Vec<(K, T)> = Vec::with_capacity(places);
    for (from, n) in tens {
        let of_upper = better(from, n);
        let mut ten: Vec<(K, T)> = upper.drain(..of_upper).collect();
        ten.extend(lower.drain(..n - of_upper));
        dice.of("where").shuffle(&mut ten, name);
        row.append(&mut ten);
    }
    upper.append(&mut lower);
    (row, upper)
}

/// `rows` with the `extra` ones between them: the first one after two rows, and
/// then one after every second row, or after each when they are many.
pub(super) fn woven<T>(rows: Vec<T>, extra: Vec<T>) -> Vec<T> {
    let step = if extra.len() * 2 > rows.len() { 1 } else { 2 };
    let mut out = Vec::with_capacity(rows.len() + extra.len());
    let mut extra = extra.into_iter();
    for (i, row) in rows.into_iter().enumerate() {
        out.push(row);
        if i >= 1 && (i - 1) % step == 0 {
            out.extend(extra.next());
        }
    }
    out.extend(extra);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool whose titles are named by their rating: 0 is the lowest.
    fn row(pool: usize, places: usize, seed: &str) -> (Vec<usize>, Vec<usize>) {
        let titles = (0..pool).map(|i| (i, i as f64)).collect();
        let (row, left) = mixed(titles, places, |quality| *quality, &Dice::new(seed));
        let names = |titles: Vec<(usize, f64)>| titles.into_iter().map(|(name, _)| name).collect();
        (names(row), names(left))
    }

    #[test]
    fn eight_of_the_first_ten_are_well_rated_and_six_of_the_next() {
        for seed in 0..200 {
            let (row, left) = row(30, 20, &seed.to_string());
            let good = |places: &[usize]| places.iter().filter(|&&title| title >= 15).count();
            assert_eq!((good(&row[..10]), good(&row[10..])), (8, 6));
            let mut all = [row, left].concat();
            all.sort();
            assert_eq!(all, (0..30).collect::<Vec<_>>(), "no title is lost");
        }
    }

    #[test]
    fn a_small_pool_is_in_the_row_whole() {
        for pool in 0..=20 {
            for seed in 0..50 {
                let (mut row, left) = row(pool, 20, &seed.to_string());
                let front = row.len().min(10);
                let needed = better(0, front) + better(10, row.len() - front);
                let good = |title: &&usize| **title >= pool - needed;
                let first = row[..front].iter().filter(good).count();
                assert_eq!(first, better(0, front), "{pool}: {row:?}");
                row.sort();
                assert_eq!(row, (0..pool).collect::<Vec<_>>());
                assert!(left.is_empty());
            }
        }
    }

    #[test]
    fn the_order_is_the_same_for_a_seed_and_another_for_the_next() {
        assert_eq!(row(30, 20, "monday"), row(30, 20, "monday"));
        let (monday, tuesday) = (row(30, 20, "monday").0, row(30, 20, "tuesday").0);
        assert_ne!(monday, tuesday);
        let (mut who, mut others) = (monday, tuesday);
        who.sort();
        others.sort();
        assert_ne!(who, others, "other titles too");
    }

    #[test]
    fn extra_rows_stand_between_the_others() {
        let places = |rows: usize, extra: usize| -> String {
            woven(vec!['-'; rows], vec!['s'; extra]).iter().collect()
        };
        assert_eq!(places(12, 6), "--s--s--s--s--s--s");
        assert_eq!(places(6, 2), "--s--s--");
        assert_eq!(places(6, 6), "--s-s-s-s-ss");
        assert_eq!(places(2, 2), "--ss");
        assert_eq!(places(0, 0), "");
    }
}
