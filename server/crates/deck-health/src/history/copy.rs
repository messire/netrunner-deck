//! What Deck has fetched of one node's history: bounded, in memory. It asks
//! only for what is missing and takes every page only once, also after the
//! link was down and the server began a new run.
//!
//! All times are the node's own clock. One copy is for one node.

use std::collections::BTreeMap;

use super::read::{step_of, SLACK_MS};
use super::{floor, gaps_in_aggs, gaps_in_rows, CALLS};
use crate::wire::{About, Agg, Ask, Event, Page, Row, Top, PAGE_MAX};

/// Step and columns together make a view; so many are kept.
const VIEWS: usize = 6;
/// Of one view: rows or steps, and their cells together.
const ITEMS: usize = 2000;
const CELLS: usize = 40_000;
const EVENTS: usize = 300;

/// A time without data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub from: u64,
    pub to: u64,
    /// It was not asked for yet. Else the node does not have it.
    pub loading: bool,
}

#[derive(Debug, Default)]
pub struct Copy {
    /// The one used last is the last.
    views: Vec<View>,
    events: BTreeMap<String, Event>,
    about: Option<About>,
    top: Option<Top>,
    /// The newest page, without its lists.
    page: Option<Page>,
}

#[derive(Debug, Default)]
struct View {
    step: u64,
    cols: Vec<String>,
    rows: BTreeMap<String, BTreeMap<u64, Row>>,
    aggs: BTreeMap<u64, Agg>,
    /// Times that were told, sorted, none touches another.
    have: Vec<(u64, u64)>,
    /// The node has nothing from before this.
    kept_from: u64,
    /// The newest row: run, seq, at.
    cursor: Option<(String, u64, u64)>,
    /// What was before this can change no more.
    until: u64,
    /// The end of the period when it was last asked for, and for how long
    /// after that nothing new is to be expected.
    asked: Option<(u64, u64)>,
    /// For periods that end here or later there was no room before the second.
    floor: Option<(u64, u64)>,
    /// The rest of a period that had more events than one page.
    rest: Option<(u64, u64)>,
    window: (u64, u64),
}

impl Copy {
    pub fn new() -> Copy {
        Copy::default()
    }

    /// Columns, caps and fixed figures, once a page had them.
    pub fn about(&self) -> Option<&About> {
        self.about.as_ref()
    }

    pub fn top(&self) -> Option<&Top> {
        self.top.as_ref()
    }

    /// The newest page without rows, steps and events: its clock, run, pace
    /// and the durations of the last minute.
    pub fn newest(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    /// What to ask next for this period; `None`: nothing is missing now. Give
    /// the reply to [`Copy::take`] and call again.
    pub fn ask_for(&mut self, from: u64, to: u64, step: u64, cols: &[String]) -> Option<Ask> {
        let step = step_of(step);
        let have = self.about.as_ref().map(|a| a.hash.clone());
        let top_at = self.top.as_ref().map(|t| t.at);
        let view = self.view(step, cols);
        let from = if step > 0 { floor(from, step) } else { from };
        view.window = (from, to);
        let ask = Ask {
            step,
            cols: cols.to_vec(),
            have,
            top_at,
            max: PAGE_MAX,
            ..Ask::default()
        };
        // The newest first.
        if view.floor.is_some_and(|f| to < f.0) {
            view.floor = None;
        }
        let first = view.first(from);
        for (a, b) in view.holes(first, to).into_iter().rev() {
            if b == to && to > view.until {
                // Its end is still being measured.
                if view.is_quiet(to) {
                    continue;
                }
                let known = view.cursor.as_ref().filter(|c| step == 0 && c.2 + 1 >= a);
                if let Some((run, seq, _)) = known {
                    return Some(Ask {
                        run: Some(run.clone()),
                        after: Some(*seq),
                        ..ask
                    });
                }
            }
            // (Events of a step not told yet were more than a page.)
            let b = view.rest.map_or(b, |(_, to)| match a < to && to < b {
                true => to,
                false => b,
            });
            return Some(Ask {
                from: Some(a),
                to: Some(b),
                ..ask
            });
        }
        let (a, b) = view.rest?;
        Some(Ask {
            from: Some(a.max(from)),
            to: Some(b),
            ..ask
        })
    }

    /// Steps tell events without their processes. The ask for those of one
    /// event, until it has them.
    pub fn ask_for_event(&self, id: &str) -> Option<Ask> {
        let event = self.events.get(id)?;
        (event.before.is_none() && event.at_peak.is_none()).then(|| Ask {
            from: Some(event.began),
            to: Some(event.began + 1),
            have: self.about.as_ref().map(|a| a.hash.clone()),
            top_at: self.top.as_ref().map(|t| t.at),
            max: PAGE_MAX,
            ..Ask::default()
        })
    }

    /// Takes the reply to `ask`. Twice the same one changes nothing.
    pub fn take(&mut self, ask: &Ask, mut page: Page) {
        let before = self.page.as_ref().map_or(0, |p| p.now);
        if page.now + 1000 < before {
            // The node's clock was set back: what comes now is new.
            for view in &mut self.views {
                view.have = view.holes_of_have(page.now);
                view.asked = None;
                view.until = 0;
                view.floor = None;
                view.kept_from = 0;
            }
        }
        for event in std::mem::take(&mut page.events) {
            self.take_event(event);
        }
        if let Some(about) = page.about.take() {
            self.about = Some(about);
        }
        if let Some(top) = page.top.take() {
            self.top = Some(top);
        }
        let rows = std::mem::take(&mut page.rows);
        let aggs = std::mem::take(&mut page.aggs);
        self.view(ask.step, &ask.cols).take(ask, &page, rows, aggs);
        // Only the newest page tells the durations of the last minute.
        if page.calls.is_empty() {
            if let Some(old) = &mut self.page {
                page.calls = std::mem::take(&mut old.calls);
            }
        }
        if page.now + 1000 < before || page.now >= before {
            self.page = Some(page);
        }
    }

    /// The rows of the period, the oldest first.
    pub fn rows(&self, from: u64, to: u64, cols: &[String]) -> Vec<&Row> {
        let Some(view) = self.find(0, cols) else {
            return Vec::new();
        };
        let rows = view.rows.values().flat_map(BTreeMap::values);
        let mut all: Vec<&Row> = rows.filter(|r| (from..to).contains(&r.at)).collect();
        all.sort_by_key(|r| r.at);
        all
    }

    /// The steps of the period, the oldest first.
    pub fn aggs(&self, from: u64, to: u64, step: u64, cols: &[String]) -> Vec<Agg> {
        let step = step_of(step.max(1));
        let (Some(view), true) = (self.find(step, cols), from < to) else {
            return Vec::new();
        };
        let its = view.aggs.range(floor(from, step)..to);
        its.map(|(_, a)| a.clone()).collect()
    }

    /// Those that touch the period, the oldest first.
    pub fn events(&self, from: u64, to: u64) -> Vec<&Event> {
        // (Of a run that is over nobody saw the end.)
        let run = self.page.as_ref().map(|p| format!("{}/", p.run));
        let mine = |e: &Event| run.as_ref().is_some_and(|r| e.id.starts_with(r));
        let end = |e: &Event| match e.ended {
            Some(at) => at,
            None if mine(e) => u64::MAX,
            None => e.peak,
        };
        let touches = |e: &&Event| e.began < to && end(e) >= from;
        let mut all: Vec<&Event> = self.events.values().filter(touches).collect();
        all.sort_by_key(|e| e.began);
        all
    }

    /// Where this view has no data, and whether they may still come.
    pub fn gaps(&self, from: u64, to: u64, step: u64, cols: &[String]) -> Vec<Gap> {
        let gap = |from, to, loading| Gap { from, to, loading };
        let every = self.page.as_ref().map_or(0, |p| p.every_ms);
        let Some(view) = self.find(step_of(step), cols) else {
            return vec![gap(from, to, true)];
        };
        let gaps = match step {
            0 => gaps_in_rows(&self.rows(from, to, cols), from, to),
            _ => gaps_in_aggs(&self.aggs(from, to, step, cols), step, from, to),
        };
        let mut all = Vec::new();
        for [a, mut b] in gaps {
            if b == to && to <= a + 2 * every {
                // The next row is not due yet.
                continue;
            }
            if b == to && view.is_quiet(to) {
                b = b.min(view.until.max(a));
            }
            let mut at = a;
            for (x, y) in view.holes(view.first(a), b) {
                // (A row ends a moment before what was told of ends.)
                let x = if x > at + SLACK_MS { x } else { at };
                if x > at {
                    all.push(gap(at, x, false));
                }
                // (What just ended is asked for again soon; it came as it was.)
                all.push(gap(x, y, !(view.is_quiet(to) && x >= view.until)));
                at = y;
            }
            if at < b {
                all.push(gap(at, b, false));
            }
        }
        all
    }

    fn find(&self, step: u64, cols: &[String]) -> Option<&View> {
        let same = |v: &&View| v.step == step && v.cols == cols;
        self.views.iter().find(same)
    }

    fn view(&mut self, step: u64, cols: &[String]) -> &mut View {
        let same = |v: &View| v.step == step && v.cols == cols;
        let view = match self.views.iter().position(same) {
            Some(i) => self.views.remove(i),
            None => View {
                step,
                cols: cols.to_vec(),
                window: (0, u64::MAX),
                ..View::default()
            },
        };
        if self.views.len() == VIEWS {
            self.views.remove(0);
        }
        self.views.push(view);
        let last = self.views.len() - 1;
        &mut self.views[last]
    }

    fn take_event(&mut self, mut event: Event) {
        let state = |e: &Event| (e.again, e.ended.is_some(), e.peak);
        if let Some(there) = self.events.get_mut(&event.id) {
            // A page from before may come after one from later.
            if state(there) > state(&event) {
                return;
            }
            event.before = event.before.or(there.before.take());
            event.at_peak = event.at_peak.or(there.at_peak.take());
        }
        self.events.insert(event.id.clone(), event);
        while self.events.len() > EVENTS {
            let oldest = self.events.values().min_by_key(|e| e.began);
            let Some(id) = oldest.map(|e| e.id.clone()) else {
                break;
            };
            self.events.remove(&id);
        }
    }
}

impl View {
    fn is_quiet(&self, to: u64) -> bool {
        self.asked
            .is_some_and(|(at, pause)| to.abs_diff(at) < pause)
    }

    /// From where on asking makes sense.
    fn first(&self, from: u64) -> u64 {
        let floor = self.floor.map_or(0, |f| f.1);
        let from = from.max(self.kept_from).max(floor);
        // (Between two answers the node's clock is some ms off: what was asked
        // for then began at the same time.)
        let begins = self.have.iter().map(|h| h.0);
        let mut near = begins.filter(|a| (from..=from + SLACK_MS).contains(a));
        near.next().unwrap_or(from)
    }

    /// What of `[a, b)` was not told, the oldest first.
    fn holes(&self, a: u64, b: u64) -> Vec<(u64, u64)> {
        let (mut at, mut holes) = (a, Vec::new());
        for &(x, y) in &self.have {
            if x >= b {
                break;
            }
            if x > at {
                holes.push((at, x));
            }
            at = at.max(y);
        }
        if at < b {
            holes.push((at, b));
        }
        holes
    }

    /// What was told of the time before `to`.
    fn holes_of_have(&self, to: u64) -> Vec<(u64, u64)> {
        let cut = self.have.iter().map(|&(a, b)| (a, b.min(to)));
        cut.filter(|(a, b)| a < b).collect()
    }

    fn told(&mut self, from: u64, to: u64) {
        if from >= to {
            return;
        }
        let (mut from, mut to) = (from, to);
        self.have.retain(|&(a, b)| {
            let apart = b < from || a > to;
            if !apart {
                from = from.min(a);
                to = to.max(b);
            }
            apart
        });
        self.have.push((from, to));
        self.have.sort_unstable();
    }

    fn take(&mut self, ask: &Ask, page: &Page, rows: Vec<Row>, aggs: Vec<Agg>) {
        let newest = rows.iter().max_by_key(|r| r.seq);
        let newest = newest.map(|r| (r.seq, r.at));
        // Until here nothing can come any more, but for what is measured now.
        let sure = page.now.saturating_sub(2 * page.every_ms);
        let sure = match (self.step, newest) {
            (0, Some((_, at))) => sure.max(at + 1),
            (0, None) => sure,
            (step, _) => floor(sure, step),
        };
        // (The rows of an older page say less than the newest one did.)
        let sure = sure.max(self.until);
        self.until = sure;
        // (What is still to come may be before it, by a clock set back.)
        let kept_from = page.kept_from.unwrap_or(0).min(sure);
        let kept_from = match self.step {
            0 => kept_from,
            step => floor(kept_from, step),
        };
        self.kept_from = self.kept_from.max(kept_from);
        let by_cursor = self.step == 0 && ask.run.is_some() && ask.after.is_some();
        let (from, to) = (ask.from.unwrap_or(0), ask.to.unwrap_or(u64::MAX));
        if by_cursor {
            let from = self.cursor.as_ref().map_or(from, |c| c.2);
            let to = match (page.next, newest) {
                (None, _) => sure,
                (Some(_), Some((_, at))) => at + 1,
                (Some(_), None) => from,
            };
            self.told(from, to);
        } else {
            let from = match (page.next, self.step) {
                (Some(next), 0) => next,
                (Some(next), step) => next.div_ceil(step) * step,
                (None, _) => from,
            };
            self.told(from, to.min(sure));
            match page.next {
                Some(next) => self.rest = Some((ask.from.unwrap_or(0), next)),
                None if self.rest.is_some_and(|r| r.1 == to) => self.rest = None,
                None => {}
            }
        }
        let ends = to > sure || by_cursor;
        if ends && (page.next.is_none() || !by_cursor) {
            // The last step changes with each row, but little.
            let pause = page.every_ms.max((self.step / 12).min(super::MINUTE_MS));
            self.asked = Some((self.window.1, pause));
        }
        if let (Some(run), Some((seq, at))) = (&page.of, newest) {
            let later = match &self.cursor {
                Some((r, s, _)) if r == run => seq > *s,
                Some((_, _, t)) => by_cursor || at > *t,
                None => true,
            };
            if later {
                self.cursor = Some((run.clone(), seq, at));
            }
            let there = self.rows.entry(run.clone()).or_default();
            there.extend(rows.into_iter().map(|r| (r.seq, r)));
        }
        self.aggs.extend(aggs.into_iter().map(|a| (a.at, a)));
        self.bound();
    }

    /// Lets go what is outside of the period that is looked at, then the
    /// oldest of it. The latter is not asked for again.
    fn bound(&mut self) {
        let cols = self.cols.iter().filter(|c| *c != CALLS).count();
        let cols = match self.cols.is_empty() {
            true => 43,
            false => cols.max(1),
        };
        let most = ITEMS.min(CELLS / cols);
        let count = |v: &View| v.aggs.len() + v.rows.values().map(BTreeMap::len).sum::<usize>();
        if count(self) <= most {
            return;
        }
        let (from, to) = self.window;
        self.aggs.retain(|at, _| (from..to).contains(at));
        for rows in self.rows.values_mut() {
            rows.retain(|_, r| (from..to).contains(&r.at));
        }
        self.have = self.have.iter().map(|h| (h.0.max(from), h.1)).collect();
        self.have = self.holes_of_have(to);
        let mut gone = 0;
        while count(self) > most {
            let Some((at, _)) = self.aggs.pop_first() else {
                break;
            };
            gone = at + self.step;
        }
        while count(self) > most {
            let first = |r: &BTreeMap<u64, Row>| r.values().next().map(|r| r.at);
            let oldest = self
                .rows
                .values_mut()
                .filter(|r| !r.is_empty())
                .min_by_key(|r| first(r));
            let Some((_, row)) = oldest.and_then(BTreeMap::pop_first) else {
                break;
            };
            gone = row.at + 1;
        }
        if gone > 0 {
            self.floor = Some((to, gone));
            let have = self.have.iter().map(|h| (h.0.max(gone), h.1));
            self.have = have.filter(|(a, b)| a < b).collect();
        }
        self.rows.retain(|_, r| !r.is_empty());
    }
}
