//! What a process spent that no call accounts for: its totals, less where
//! they began, less its calls. Computed when asked, because the calls of a
//! transcript may be read later than the total came.

use std::collections::BTreeSet;

use crate::facts::{Facts, Proc};
use crate::figures::{Figures, Usages};
use crate::record::{plan_of, Kind, Record, Who, TIME_ON_REST};

/// A call as far as the rest needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Light {
    /// Its session, or its run.
    pub of: String,
    pub model: String,
    pub at: u64,
    pub end: u64,
    pub figures: Figures,
}

#[derive(Debug, Default)]
pub struct Rests {
    /// In the total, each at the time it was told.
    pub sure: Vec<Record>,
    /// Beside it: the start of that process is not proven.
    pub unsettled: Vec<Record>,
    /// When a process said nothing usable.
    pub none: Vec<u64>,
    /// Runs whose subagents' calls nobody listed, where no rest says so.
    pub more: Vec<(u64, String, Who)>,
}

/// `calls`: all those of `proc`'s session or run, whatever their time.
pub fn of(facts: &Facts, proc: &Proc, calls: &[&Light], out: &mut Rests) {
    let next = facts.next_start(proc).unwrap_or(u64::MAX);
    let calls: Vec<&&Light> = calls
        .iter()
        .filter(|c| c.at >= proc.at && c.at < next)
        .collect();
    let totals = facts.totals.get(&proc.key).map_or(&[][..], |t| &t[..]);
    let last = totals.last().map_or(0, |t| t.at);
    // It was cut after its last total, or never told one.
    let after = calls.iter().filter(|c| c.end > last).map(|c| c.end).max();
    if let Some(at) = after.filter(|_| next != u64::MAX || proc.sess.is_none()) {
        out.none.push(at);
    }
    let Some(base) = proc.base.as_ref() else {
        if after.is_none() && last > 0 {
            out.none.push(last);
        }
        return;
    };
    // The time of a run with several calls: on a record of its own, once.
    let time = totals
        .last()
        .and_then(|t| t.ms)
        .filter(|_| proc.sess.is_none() && proc.settled);
    let before = out.sure.len();
    let models: BTreeSet<&String> = totals.iter().flat_map(|t| t.usage.keys()).collect();
    for model in models {
        let zero = Figures::default();
        let of = |u: &Usages| u.get(model).copied().unwrap_or(zero).list();
        let base = of(base);
        // What is left at each total.
        let mut left: Vec<[i128; 5]> = totals
            .iter()
            .map(|t| {
                let mut n = of(&t.usage).map(i128::from);
                let mut less = |f: [u64; 5]| {
                    for (n, f) in n.iter_mut().zip(f) {
                        *n -= i128::from(f);
                    }
                };
                less(base);
                let before = calls.iter().filter(|c| c.end <= t.at && c.model == **model);
                before.for_each(|c| less(c.figures.list()));
                n
            })
            .collect();
        // (How much of the writes was for an hour is only for the price.)
        if left.last().is_none_or(|l| l[..4].iter().any(|n| *n < 0)) {
            out.none.push(last);
            continue;
        }
        // It only grows: a call that ended just as a total was made is in the
        // next one at the latest.
        for i in (0..left.len().saturating_sub(1)).rev() {
            let next = left[i + 1];
            left[i] = std::array::from_fn(|n| left[i][n].min(next[n]));
        }
        let mut told = [0; 5];
        for (t, left) in totals.iter().zip(left) {
            let grown: [u64; 5] =
                std::array::from_fn(|n| u64::try_from(left[n] - told[n]).unwrap_or(0));
            told = std::array::from_fn(|n| left[n].max(told[n]));
            let f = Figures::from_list(grown);
            if f.tokens() == 0 {
                continue;
            }
            let id = format!("rest/{}/{model}/{}", proc.key, t.seq);
            let mut r = record(proc, id, t.at, model, f);
            if time.is_some() {
                r.inc.push(TIME_ON_REST.into());
            }
            if proc.settled {
                out.sure.push(r);
            } else {
                out.unsettled.push(r);
            }
        }
    }
    let told = out.sure[before..].iter().any(|r| r.at == last);
    if !told && totals.last().is_some_and(|t| t.sub) {
        out.more
            .push((last, proc.provider().to_string(), proc.who.clone()));
    }
    if let Some(ms) = time {
        let model = totals.last().and_then(|t| t.usage.keys().next());
        let name = model.map_or("", |m| m.as_str());
        let id = format!("rest/{}/time", proc.key);
        let mut r = record(proc, id, last, name, Figures::default());
        r.ms = Some(ms);
        out.sure.push(r);
    }
}

fn record(proc: &Proc, id: String, at: u64, model: &str, f: Figures) -> Record {
    let mut r = Record::new(Kind::Call, id, at);
    r.prov = proc.provider().into();
    r.model = model.to_string();
    r.plan = plan_of(proc.provider());
    r.sess = proc.sess.clone();
    r.run = proc.sess.is_none().then(|| proc.key.clone());
    r.who = proc.who.clone();
    if proc.sess.is_some() {
        // Nobody knows what a chat spent there: no stage, so that it does not
        // pass for overhead.
        (r.who.stage, r.who.task, r.who.src) = (None, None, None);
    }
    (r.input, r.out) = (Some(f.input), Some(f.out));
    (r.cr, r.cw, r.cw1h) = (Some(f.cr), Some(f.cw), Some(f.cw1h));
    r
}

/// What an old conversation says it spent beyond its calls: the same sum
/// without a process, by model.
pub fn gap(cost: &Record, calls: &[&Light]) -> Vec<Record> {
    let mut all = Vec::new();
    for (model, total) in &cost.usage {
        let mut left = total.list();
        for c in calls
            .iter()
            .filter(|c| c.end <= cost.at && c.model == *model)
        {
            for (l, f) in left.iter_mut().zip(c.figures.list()) {
                *l = l.saturating_sub(f);
            }
        }
        let f = Figures::from_list(left);
        if f.tokens() > 0 {
            let mut r = Record::new(Kind::Call, format!("gap/{}/{model}", cost.id), cost.at);
            r.model = model.clone();
            r.sess = cost.sess.clone();
            (r.input, r.out) = (Some(f.input), Some(f.out));
            (r.cr, r.cw, r.cw1h) = (Some(f.cr), Some(f.cw), Some(f.cw1h));
            all.push(r);
        }
    }
    all
}
