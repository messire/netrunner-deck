//! Pages of history (`deck.health.read`), and the same without pages for
//! whoever has the history at hand.
//!
//! A period is from `from` until just before `to`. A page takes whole items
//! until it is full; items of one time are never torn apart, so `next` has
//! nothing twice and leaves nothing out.

use std::ops::Range;

use serde::Serialize;

use super::pack::{add_calls, Sums};
use super::{floor, History, Kept, MINUTE_MS, QUARTER_MS};
use crate::wire::{Agg, Ask, Calls, Cell, Event, Page, Row, PAGE_MAX};
use crate::HEALTH_V;

/// Not a column: asked for among [`Ask::cols`], the [`Agg`]s have the
/// durations of their time. (Without any `cols` they have them too.) They
/// weigh more than the columns of a chart: ask for them with a long step.
/// Asked for alone there are no events either.
pub const CALLS: &str = "calls";

/// No reply is asked to be smaller.
const PAGE_MIN: usize = 4096;
/// The page without its lists, numbers at their longest.
const FRAME: usize = 400;

/// Which columns a reply has.
struct Pick {
    /// `None`: all.
    at: Option<Vec<Option<usize>>>,
    calls: bool,
}

impl Pick {
    fn of(header: &[String], cols: &[String]) -> Pick {
        let place = |c: &String| header.iter().position(|h| h == c);
        let named = cols.iter().filter(|c| *c != CALLS);
        Pick {
            at: (!cols.is_empty()).then(|| named.map(place).collect()),
            calls: cols.is_empty() || cols.iter().any(|c| c == CALLS),
        }
    }

    fn cells<T: Clone>(&self, v: &[Option<T>]) -> Vec<Option<T>> {
        let one = |at: &Option<usize>| v.get((*at)?)?.clone();
        match &self.at {
            None => v.to_vec(),
            Some(at) => at.iter().map(one).collect(),
        }
    }

    fn row(&self, r: &Row) -> Row {
        let v: Vec<Cell> = self.cells(&r.v);
        Row { v, ..*r }
    }
}

/// Where a part of the coarse history lies.
#[derive(Clone, Copy)]
enum Piece {
    Quarter,
    Minute,
    Open,
}

enum Src {
    /// Of which run, and where in it.
    Row(usize, usize),
    /// Some of the pieces.
    Step(Range<usize>),
    Event(String),
}

/// The most bytes the page for `ask` has.
pub fn page_max(ask: &Ask) -> usize {
    match ask.max {
        0 => PAGE_MAX,
        n => n.clamp(PAGE_MIN, PAGE_MAX),
    }
}

/// The bytes a value takes in a list.
fn len(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(0, |v| v.len() + 1)
}

impl History {
    /// Events have their processes only with `step` 0, and only when they
    /// changed in the period: whoever asks for what is new has them already.
    ///
    /// `ask.max` is held, but for less than 4 KiB. By cursor only with
    /// `step` 0; a cursor that is not known, or ahead of this run, begins
    /// with the oldest there is.
    pub fn read(&self, ask: &Ask, now: u64) -> Page {
        let max = page_max(ask);
        let mut page = Page {
            v: HEALTH_V,
            run: self.run().to_string(),
            seq: self.seq(),
            now,
            every_ms: self.every_ms,
            detail_until: self.detail_until,
            kept_from: self.kept_from(ask.step),
            ..Page::default()
        };
        let mut left = max - FRAME;
        if ask.have.as_ref() != Some(&self.about.hash) {
            left = left.saturating_sub(len(&self.about));
            page.about = Some(self.about.clone());
        }
        let pick = Pick::of(&self.about.header, &ask.cols);
        if let (0, Some(run), Some(after)) = (ask.step, &ask.run, ask.after) {
            self.read_after(&mut page, left, &pick, (run, after), ask);
            return page;
        }
        let (from, to) = (ask.from.unwrap_or(0), ask.to.unwrap_or(u64::MAX));
        let newest = self.own().rows.back().map_or(0, |(r, _)| r.at);
        if to > newest.min(now) {
            // Rows have a quarter of the page at least.
            let mut room = left.saturating_sub(max / 4);
            self.add_newest(&mut page, &mut room, ask.top_at);
            left = left.min(room + max / 4);
        }
        let step = step_of(ask.step);
        let pieces = match step {
            0 => Vec::new(),
            _ => self.pieces(floor(from, step), to, step),
        };
        let mut all = match step {
            0 => self.rows_between(from, to),
            _ => steps(&pieces, step),
        };
        let only_calls = matches!(&ask.cols[..], [c] if c == CALLS);
        let touches = self.events.values().filter(|k| {
            let goes_on = k.event.ended.is_none() && k.mark > 0;
            !only_calls && k.event.began < to && (goes_on || k.changed >= from)
        });
        all.extend(touches.map(|k| (k.event.began, Src::Event(k.event.id.clone()))));
        // The newest first.
        all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        // An event of a week costs its few figures, not its processes.
        let whole = if step == 0 { from } else { u64::MAX };
        let make = |at, src: &Src| self.make(at, src, &pick, &pieces, whole);
        page.next = fill(&mut page, left, &all, make);
        page
    }

    /// `whole`: events that did not change since then go without processes.
    fn make(&self, at: u64, src: &Src, pick: &Pick, pieces: &[(u64, Piece)], whole: u64) -> Made {
        match src {
            Src::Row(run, i) => {
                let run = &self.runs[*run];
                Made::Row(run.run.clone(), pick.row(&run.rows[*i].0))
            }
            Src::Step(range) => Made::Agg(self.step(at, &pieces[range.clone()], pick)),
            Src::Event(id) => match self.events.get(id) {
                Some(kept) => Made::Event(Box::new(told(kept, whole))),
                None => Made::Nothing,
            },
        }
    }

    fn kept_from(&self, step: u64) -> Option<u64> {
        if step == 0 {
            let rows = self.runs.iter().flat_map(|r| &r.rows);
            return rows.map(|(r, _)| r.at).min();
        }
        let first = [
            self.minutes.keys().next().copied(),
            self.quarters.keys().next().copied(),
            self.open.as_ref().map(|o| o.at),
        ];
        first.into_iter().flatten().min()
    }

    /// The top and the durations of the last minute, if there is room.
    fn add_newest(&self, page: &mut Page, room: &mut usize, top_at: Option<u64>) {
        if let Some(top) = self.top.as_ref().filter(|t| Some(t.at) != top_at) {
            if let Some(rest) = room.checked_sub(len(top)) {
                *room = rest;
                page.top = Some(top.clone());
            }
        }
        // (The first minute has none before it.)
        let calls = match self.last_calls.is_empty() {
            true => &self.calls,
            false => &self.last_calls,
        };
        if let Some(rest) = room.checked_sub(len(calls)) {
            *room = rest;
            page.calls = calls.clone();
        }
    }

    // ---- by cursor ---------------------------------------------------------------

    fn read_after(
        &self,
        page: &mut Page,
        mut left: usize,
        pick: &Pick,
        (run, after): (&str, u64),
        ask: &Ask,
    ) {
        let from = ask.from.unwrap_or(0);
        let last = self.runs.len() - 1;
        let has = |i: usize, after: u64| {
            let newest = self.runs[i].rows.back();
            newest.is_some_and(|(r, _)| r.seq > after)
        };
        let known = self.runs.iter().position(|r| r.run == run);
        // `fresh`: the asker has nothing yet of the run it gets.
        let (i, after, fresh) = match known {
            Some(i) if i == last && after <= self.seq() => (i, after, false),
            Some(i) if i == last => (i, 0, true),
            Some(i) if has(i, after) => (i, after, false),
            _ => {
                let first = known.map_or(0, |i| i + 1);
                let next = (first..last).find(|i| has(*i, 0));
                (next.unwrap_or(last), 0, true)
            }
        };
        let mut all = Vec::new();
        for (at, (row, _)) in self.runs[i].rows.iter().enumerate() {
            if row.seq > after && row.at >= from {
                all.push((row.seq, Src::Row(i, at)));
            }
        }
        if i == last {
            // Those of earlier runs come with the first page of this one.
            let since = known
                .filter(|k| *k < last)
                .and_then(|k| self.runs[k].rows.front())
                .map_or(from, |(r, _)| r.at);
            let news = self.events.values().filter(|k| match k.mark {
                0 => fresh && k.changed >= since,
                mark => mark > after,
            });
            all.extend(news.map(|k| (k.mark, Src::Event(k.event.id.clone()))));
        }
        all.sort_by_key(|(seq, _)| *seq);
        page.next = fill(page, left, &all, |at, src| {
            self.make(at, src, pick, &[], from)
        });
        page.of = Some(self.runs[i].run.clone());
        if page.next.is_some() {
            return;
        }
        if i < last {
            // The next run goes on after the last row of this one.
            page.next = self.runs[i].rows.back().map(|(r, _)| r.seq);
            return;
        }
        left = left.saturating_sub(len(&page.rows) + len(&page.events));
        self.add_newest(page, &mut left, ask.top_at);
    }

    // ---- by time -----------------------------------------------------------------

    fn rows_between(&self, from: u64, to: u64) -> Vec<(u64, Src)> {
        let mut all = Vec::new();
        // (Of one time the later run and row come first.)
        for (i, run) in self.runs.iter().enumerate().rev() {
            for (at, (row, _)) in run.rows.iter().enumerate().rev() {
                if (from..to).contains(&row.at) {
                    all.push((row.at, Src::Row(i, at)));
                }
            }
        }
        all
    }

    /// The minutes there are, and quarters where there are none any more.
    fn pieces(&self, from: u64, to: u64, step: u64) -> Vec<(u64, Piece)> {
        if from >= to {
            return Vec::new();
        }
        // A step is always whole, wherever in it the period ends.
        let to = to.div_ceil(step).saturating_mul(step);
        let open = self.open.as_ref().map(|o| o.at);
        let quarters = self.quarters.range(floor(from, QUARTER_MS)..to);
        let quarters = quarters.map(|(q, _)| *q).filter(|q| {
            let its = *q..*q + QUARTER_MS;
            *q >= from
                && self.minutes.range(its.clone()).next().is_none()
                && !open.is_some_and(|o| its.contains(&o))
        });
        let mut all: Vec<_> = quarters.map(|q| (q, Piece::Quarter)).collect();
        let minutes = self.minutes.range(from..to);
        all.extend(minutes.map(|(at, _)| (*at, Piece::Minute)));
        let open = open.filter(|at| (from..to).contains(at));
        all.extend(open.map(|at| (at, Piece::Open)));
        all.sort_by_key(|(at, _)| *at);
        all
    }

    fn step(&self, at: u64, pieces: &[(u64, Piece)], pick: &Pick) -> Agg {
        let mut sums = Sums::new(self.about.header.len());
        for (at, piece) in pieces {
            match piece {
                Piece::Quarter => sums.add_agg(&self.quarters[at].agg(*at)),
                Piece::Minute => sums.add_agg(&self.minutes[at].agg(*at)),
                Piece::Open => {
                    if let Some(open) = &self.open {
                        sums.add_agg(&open.sums.agg(*at));
                        sums.add_calls(&self.calls);
                    }
                }
            }
        }
        let mut agg = sums.agg(at);
        agg.v = pick.cells(&agg.v);
        if !pick.calls {
            agg.calls.clear();
        }
        agg
    }

    /// The rows as measured, the oldest first.
    pub fn rows(&self, from: u64, to: u64) -> Vec<&Row> {
        let rows = self.runs.iter().flat_map(|r| &r.rows).map(|(r, _)| r);
        let mut all: Vec<&Row> = rows.filter(|r| (from..to).contains(&r.at)).collect();
        all.sort_by_key(|r| r.at);
        all
    }

    /// The same as pages with this `step` and these `cols`, all at once.
    pub fn aggs(&self, from: u64, to: u64, step: u64, cols: &[String]) -> Vec<Agg> {
        let step = step_of(step.max(1));
        let pieces = self.pieces(floor(from, step), to, step);
        let pick = Pick::of(&self.about.header, cols);
        steps(&pieces, step)
            .into_iter()
            .filter_map(|(at, src)| match src {
                Src::Step(range) => Some(self.step(at, &pieces[range], &pick)),
                _ => None,
            })
            .collect()
    }

    /// All durations of a period.
    pub fn calls(&self, from: u64, to: u64) -> Vec<Calls> {
        let mut all = Vec::new();
        for (at, piece) in self.pieces(floor(from, MINUTE_MS), to, MINUTE_MS) {
            match piece {
                Piece::Quarter => add_calls(&mut all, &self.quarters[&at].agg(at).calls),
                Piece::Minute => add_calls(&mut all, &self.minutes[&at].agg(at).calls),
                Piece::Open => add_calls(&mut all, &self.calls),
            }
        }
        all
    }

    /// Those that touch the period, the oldest first.
    pub fn events(&self, from: u64, to: u64) -> Vec<&Event> {
        let touches = self.events.values().filter(|k| {
            let goes_on = k.event.ended.is_none() && k.mark > 0;
            let end = k.event.ended.unwrap_or(k.event.peak);
            k.event.began < to && (goes_on || end >= from)
        });
        let mut all: Vec<&Event> = touches.map(|k| &k.event).collect();
        all.sort_by_key(|e| e.began);
        all
    }
}

/// A whole number of minutes; 0 stays.
pub(super) fn step_of(step: u64) -> u64 {
    step.div_ceil(MINUTE_MS).saturating_mul(MINUTE_MS)
}

/// The pieces by the step they begin in.
fn steps(pieces: &[(u64, Piece)], step: u64) -> Vec<(u64, Src)> {
    let mut all: Vec<(u64, Src)> = Vec::new();
    for (i, (at, _)) in pieces.iter().enumerate() {
        let at = floor(*at, step);
        match all.last_mut() {
            Some((last, Src::Step(range))) if *last == at => range.end = i + 1,
            _ => all.push((at, Src::Step(i..i + 1))),
        }
    }
    all
}

fn told(kept: &Kept, whole: u64) -> Event {
    let mut event = kept.event.clone();
    if kept.changed < whole {
        event.before = None;
        event.at_peak = None;
    }
    event
}

enum Made {
    Row(String, Row),
    Agg(Agg),
    Event(Box<Event>),
    Nothing,
}

/// Puts items into the page until it is full. The key of the last one, if
/// there are more.
fn fill(
    page: &mut Page,
    mut left: usize,
    all: &[(u64, Src)],
    make: impl Fn(u64, &Src) -> Made,
) -> Option<u64> {
    let mut last = None;
    for group in all.chunk_by(|a, b| a.0 == b.0) {
        let key = group[0].0;
        let mut made: Vec<Made> = group.iter().map(|(at, src)| make(*at, src)).collect();
        let run = made.iter().find_map(|m| match m {
            Made::Row(run, _) => Some(run.clone()),
            _ => None,
        });
        // A page has rows of one run.
        if page.of.is_some() && run.is_some() && page.of != run {
            return last;
        }
        // (Two runs with a row at the same time, by a clock set back: only the
        // later one's can be told.)
        made.retain(|m| !matches!(m, Made::Row(r, _) if Some(r) != run.as_ref()));
        let mut size = made.iter().map(size_of_made).sum::<usize>();
        if size > left {
            if last.is_some() {
                return last;
            }
            // The first one of a page has to go, or nothing ever would.
            shorten(&mut made, left);
            size = made.iter().map(size_of_made).sum();
        }
        left = left.saturating_sub(size);
        for m in made {
            match m {
                Made::Row(_, row) => page.rows.push(row),
                Made::Agg(agg) => page.aggs.push(agg),
                Made::Event(event) => page.events.push(*event),
                Made::Nothing => {}
            }
        }
        page.of = page.of.take().or(run);
        last = Some(key);
    }
    None
}

fn size_of_made(m: &Made) -> usize {
    match m {
        Made::Row(_, r) => len(r),
        Made::Agg(a) => len(a),
        Made::Event(e) => len(e),
        Made::Nothing => 0,
    }
}

/// Leaves out what is least missed: processes of events, durations that took
/// the least time, whole events.
fn shorten(made: &mut Vec<Made>, left: usize) {
    let total = |made: &[Made]| made.iter().map(size_of_made).sum::<usize>();
    for i in 0..made.len() {
        if total(made) <= left {
            return;
        }
        if let Made::Event(event) = &mut made[i] {
            event.before = None;
            event.at_peak = None;
        }
    }
    for i in 0..made.len() {
        let mut over = total(made).saturating_sub(left);
        if let Made::Agg(agg) = &mut made[i] {
            agg.calls.sort_by_key(|c| std::cmp::Reverse(c.hist.sum_us));
            while over > 0 {
                let Some(c) = agg.calls.pop() else {
                    break;
                };
                over = over.saturating_sub(len(&c));
            }
        }
    }
    while total(made) > left {
        let Some(i) = made.iter().rposition(|m| matches!(m, Made::Event(_))) else {
            return;
        };
        made.remove(i);
    }
}

// ---- gaps ------------------------------------------------------------------------

/// Rows tile the time; this much between two is no gap.
pub(super) const SLACK_MS: u64 = 1500;

/// Times in the period no row covers, `[from, to]`. `rows`: the oldest first.
/// At the end of a period that ends now this is only the row that is not due.
pub fn gaps_in_rows(rows: &[&Row], from: u64, to: u64) -> Vec<[u64; 2]> {
    let covered = rows.iter().map(|r| (r.at.saturating_sub(r.span), r.at));
    between(covered, from, to)
}

/// Steps without data, or with less than half of what they would hold.
pub fn gaps_in_aggs(aggs: &[Agg], step: u64, from: u64, to: u64) -> Vec<[u64; 2]> {
    let step = step_of(step.max(1));
    // The last one is not over.
    let holds = |a: &Agg| step.min(to.saturating_sub(a.at));
    let covered = aggs
        .iter()
        .filter(|a| a.span + SLACK_MS >= holds(a) / 2)
        // (A quarter stands for the steps after it.)
        .map(|a| (a.at, a.at + step.max(floor(a.span, MINUTE_MS))));
    between(covered, from, to)
}

fn between(covered: impl Iterator<Item = (u64, u64)>, from: u64, to: u64) -> Vec<[u64; 2]> {
    let mut gaps = Vec::new();
    let mut at = from;
    for (a, b) in covered.chain([(to, to)]) {
        let a = a.min(to);
        if a > at + SLACK_MS {
            gaps.push([at, a]);
        }
        at = at.max(b);
    }
    gaps
}
