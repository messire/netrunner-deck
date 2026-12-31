//! Sums of rows, and how a minute lies in memory: a full history is some
//! 2,100 of them, each a few hundred bytes in place of a few thousand.

use crate::hist::Hist;
use crate::wire::{Agg, Calls, Cell, Group, Part};

#[derive(Debug, Clone, Copy)]
struct Sum {
    min: i64,
    max: i64,
    sum: i128,
    n: i64,
}

/// Rows and parts of history while they are added up.
#[derive(Debug, Clone, Default)]
pub(super) struct Sums {
    span: u64,
    pub(super) rows: u32,
    v: Vec<Option<Sum>>,
    calls: Vec<Calls>,
}

impl Sums {
    pub(super) fn new(cols: usize) -> Sums {
        Sums {
            v: vec![None; cols],
            ..Sums::default()
        }
    }

    pub(super) fn add_row(&mut self, span: u64, v: &[Cell]) {
        self.span = self.span.saturating_add(span);
        self.rows = self.rows.saturating_add(1);
        for (at, cell) in self.v.iter_mut().zip(v) {
            if let Some(v) = *cell {
                add(at, [v, v, v, 1]);
            }
        }
    }

    pub(super) fn add_agg(&mut self, agg: &Agg) {
        self.span = self.span.saturating_add(agg.span);
        self.rows = self.rows.saturating_add(agg.rows);
        for (at, cell) in self.v.iter_mut().zip(&agg.v) {
            if let Some(cell) = *cell {
                add(at, cell);
            }
        }
        self.add_calls(&agg.calls);
    }

    pub(super) fn add_calls(&mut self, calls: &[Calls]) {
        add_calls(&mut self.calls, calls);
    }

    pub(super) fn agg(&self, at: u64) -> Agg {
        let mean = |s: &Sum| {
            let n = i128::from(s.n);
            (2 * s.sum + n).div_euclid(2 * n) as i64
        };
        Agg {
            at,
            span: self.span,
            rows: self.rows,
            v: self
                .v
                .iter()
                .map(|s| s.as_ref().map(|s| [s.min, s.max, mean(s), s.n]))
                .collect(),
            calls: self.calls.clone(),
        }
    }
}

fn add(at: &mut Option<Sum>, [min, max, mean, n]: [i64; 4]) {
    // (Never by nothing: it would divide by it.)
    if n <= 0 {
        return;
    }
    let sum = i128::from(mean) * i128::from(n);
    match at {
        Some(s) => {
            s.min = s.min.min(min);
            s.max = s.max.max(max);
            s.sum += sum;
            s.n = s.n.saturating_add(n);
        }
        None => *at = Some(Sum { min, max, sum, n }),
    }
}

/// Adds up what is of the same group and part.
pub(super) fn add_calls(all: &mut Vec<Calls>, more: &[Calls]) {
    for c in more {
        match all
            .iter_mut()
            .find(|a| (a.group, a.part) == (c.group, c.part))
        {
            Some(a) => {
                a.hist.merge(&c.hist);
                a.timeouts = a.timeouts.saturating_add(c.timeouts);
                a.cancelled = a.cancelled.saturating_add(c.cancelled);
                a.errors = a.errors.saturating_add(c.errors);
                a.unsplit = a.unsplit.saturating_add(c.unsplit);
            }
            None => all.push(c.clone()),
        }
    }
}

/// An [`Agg`] without its time, in as few bytes as is simple.
#[derive(Debug, Clone)]
pub(super) struct Packed {
    bytes: Box<[u8]>,
    /// Whose the durations are, in their order.
    who: Box<[(Group, Part)]>,
}

const NONE: u8 = 0;
/// All rows had the same.
const SAME: u8 = 1;
/// Known in every row.
const ALL: u8 = 2;
const SOME: u8 = 3;

impl Packed {
    pub(super) fn of(agg: &Agg) -> Packed {
        let mut out = Vec::with_capacity(4 * agg.v.len());
        put(&mut out, agg.span);
        put(&mut out, u64::from(agg.rows));
        put(&mut out, agg.v.len() as u64);
        for cell in &agg.v {
            let Some([min, max, mean, n]) = *cell else {
                out.push(NONE);
                continue;
            };
            let all = n == i64::from(agg.rows);
            out.push(match () {
                () if all && min == max && min == mean => SAME,
                () if all => ALL,
                () => SOME,
            });
            put(&mut out, zigzag(min));
            if !all || min != max || min != mean {
                put(&mut out, zigzag(max.wrapping_sub(min)));
                put(&mut out, zigzag(mean.wrapping_sub(min)));
            }
            if !all {
                put(&mut out, zigzag(n));
            }
        }
        for c in &agg.calls {
            for n in [c.hist.n, c.hist.sum_us, c.hist.max_us] {
                put(&mut out, n);
            }
            for n in [c.timeouts, c.cancelled, c.errors, c.unsplit] {
                put(&mut out, u64::from(n));
            }
            put(&mut out, c.hist.b.len() as u64);
            for (bucket, n) in &c.hist.b {
                out.push(*bucket);
                put(&mut out, u64::from(*n));
            }
        }
        Packed {
            bytes: out.into_boxed_slice(),
            who: agg.calls.iter().map(|c| (c.group, c.part)).collect(),
        }
    }

    pub(super) fn agg(&self, at: u64) -> Agg {
        let mut r = Bytes(&self.bytes);
        let span = r.num();
        let rows = r.num() as u32;
        let cols = r.num();
        let v = (0..cols)
            .map(|_| {
                let tag = r.byte();
                if tag == NONE {
                    return None;
                }
                let min = r.int();
                let (max, mean) = match tag {
                    SAME => (min, min),
                    _ => (min.wrapping_add(r.int()), min.wrapping_add(r.int())),
                };
                let n = if tag == SOME {
                    r.int()
                } else {
                    i64::from(rows)
                };
                Some([min, max, mean, n])
            })
            .collect();
        let calls = self.who.iter().map(|&(group, part)| {
            let (n, sum_us, max_us) = (r.num(), r.num(), r.num());
            let [timeouts, cancelled, errors, unsplit] = [(); 4].map(|()| r.num() as u32);
            let len = r.num();
            let b = (0..len).map(|_| (r.byte(), r.num() as u32)).collect();
            Calls {
                group,
                part,
                hist: Hist {
                    n,
                    sum_us,
                    max_us,
                    b,
                },
                timeouts,
                cancelled,
                errors,
                unsplit,
            }
        });
        let calls = calls.collect();
        Agg {
            at,
            span,
            rows,
            v,
            calls,
        }
    }
}

fn zigzag(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// Reads what [`put`] wrote.
struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn byte(&mut self) -> u8 {
        match self.0.split_first() {
            Some((b, rest)) => {
                self.0 = rest;
                *b
            }
            None => 0,
        }
    }

    fn num(&mut self) -> u64 {
        let (mut n, mut shift) = (0, 0);
        loop {
            let b = self.byte();
            n |= u64::from(b & 0x7f) << shift;
            shift += 7;
            if b < 0x80 || shift > 63 {
                return n;
            }
        }
    }

    fn int(&mut self) -> i64 {
        let n = self.num();
        (n >> 1) as i64 ^ -((n & 1) as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_minute_comes_back_as_it_was() {
        let mut calls = Calls {
            group: Group::Act,
            part: Part::Run,
            hist: Hist::default(),
            timeouts: 3,
            cancelled: 0,
            errors: u32::MAX,
            unsplit: 1,
        };
        [1, 5_000, 90_000_000]
            .iter()
            .for_each(|us| calls.hist.add(*us));
        let agg = Agg {
            at: 60_000,
            span: 60_000,
            rows: 12,
            v: vec![
                None,
                Some([0, 0, 0, 12]),
                Some([-5, 900, 40, 12]),
                Some([7, 7, 7, 3]),
                Some([i64::MIN, i64::MAX, -1, 12]),
            ],
            calls: vec![
                calls.clone(),
                Calls {
                    group: Group::Git,
                    ..calls
                },
            ],
        };
        assert_eq!(Packed::of(&agg).agg(60_000), agg);
        assert_eq!(Packed::of(&Agg::default()).agg(0), Agg::default());
    }

    #[test]
    fn a_column_nobody_knew_stays_unknown_and_a_mean_goes_by_its_number() {
        let mut a = Sums::new(3);
        a.add_row(5000, &[Some(10), None, None]);
        a.add_row(5000, &[Some(20), None, Some(0)]);
        a.add_agg(&Agg {
            span: 20_000,
            rows: 4,
            v: vec![Some([100, 100, 100, 4]), None, None],
            ..Agg::default()
        });
        let agg = a.agg(0);
        assert_eq!((agg.span, agg.rows), (30_000, 6));
        assert_eq!(agg.v, [Some([10, 100, 72, 6]), None, Some([0, 0, 0, 1])]);
    }
}
