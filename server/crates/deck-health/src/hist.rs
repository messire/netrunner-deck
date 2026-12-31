//! Durations that add up: a fixed number of buckets, four per octave, so a
//! percentile is right to a fifth (ADR 0020).

use serde::{Deserialize, Serialize};

/// The first bucket ends here; the last one has all that took longer than
/// about two minutes.
const FIRST_US: f64 = 64.0;
pub const BUCKETS: usize = 85;
/// No percentile is told of fewer.
pub const ENOUGH: u64 = 5;

/// What bucket `i` ends with (us, itself included).
pub fn edge(i: usize) -> u64 {
    (FIRST_US * 2f64.powf(i as f64 / 4.0)).round() as u64
}

fn bucket(us: u64) -> usize {
    if us <= FIRST_US as u64 {
        return 0;
    }
    let near = ((us as f64 / FIRST_US).log2() * 4.0).ceil() as usize;
    // (The edges are rounded.)
    let near = near.min(BUCKETS - 1);
    match near {
        n if n > 0 && us <= edge(n - 1) => n - 1,
        n if n < BUCKETS - 1 && us > edge(n) => n + 1,
        n => n,
    }
}

/// On the wire only the buckets that have something: `[[bucket, n], …]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hist {
    pub n: u64,
    pub sum_us: u64,
    pub max_us: u64,
    /// Sorted by bucket.
    pub b: Vec<(u8, u32)>,
}

impl Hist {
    pub fn add(&mut self, us: u64) {
        self.n += 1;
        self.sum_us = self.sum_us.saturating_add(us);
        self.max_us = self.max_us.max(us);
        self.put(bucket(us) as u8, 1);
    }

    fn put(&mut self, i: u8, n: u32) {
        match self.b.binary_search_by_key(&i, |(b, _)| *b) {
            Ok(at) => self.b[at].1 = self.b[at].1.saturating_add(n),
            Err(at) => self.b.insert(at, (i, n)),
        }
    }

    pub fn merge(&mut self, other: &Hist) {
        self.n += other.n;
        self.sum_us = self.sum_us.saturating_add(other.sum_us);
        self.max_us = self.max_us.max(other.max_us);
        for (i, n) in &other.b {
            self.put(*i, *n);
        }
    }

    pub fn mean_us(&self) -> Option<u64> {
        (self.n > 0).then(|| self.sum_us / self.n)
    }

    /// The upper edge of the bucket the `pm` per mille smallest ends in, never
    /// above the longest. `None` for fewer than [`ENOUGH`].
    pub fn at_pm(&self, pm: u64) -> Option<u64> {
        if self.n < ENOUGH {
            return None;
        }
        let rank = (self.n * pm).div_ceil(1000).max(1);
        let mut seen = 0;
        for (i, n) in &self.b {
            seen += u64::from(*n);
            if seen >= rank {
                return Some(edge(usize::from(*i)).min(self.max_us));
            }
        }
        Some(self.max_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_duration_is_in_the_bucket_that_ends_after_it() {
        for us in (0..5000).chain((1..200).map(|i| i * 777_777)) {
            let i = bucket(us);
            assert!(i == BUCKETS - 1 || us <= edge(i), "{us} in {i}");
            assert!(i == 0 || us > edge(i - 1), "{us} in {i}");
        }
    }

    #[test]
    fn a_percentile_of_a_known_distribution_is_right_to_a_fifth() {
        // 1 to 1000 ms, evenly, told in two halves.
        let (mut a, mut b) = (Hist::default(), Hist::default());
        for ms in 1..=1000u64 {
            if ms % 2 == 0 { &mut a } else { &mut b }.add(ms * 1000);
        }
        a.merge(&b);
        assert_eq!(
            (a.n, a.max_us, a.mean_us()),
            (1000, 1_000_000, Some(500_500))
        );
        for (pm, exact) in [(500, 500_000), (950, 950_000), (990, 990_000)] {
            let got = a.at_pm(pm).unwrap() as f64 / f64::from(exact);
            assert!((1.0..1.2).contains(&got), "p{pm}: {got}");
        }
        let few = Hist { n: 4, ..a };
        assert_eq!(few.at_pm(950), None);
    }
}
