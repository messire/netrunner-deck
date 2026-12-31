//! When a figure is an event: limits, for how long, and when it is over
//! (ADR 0020, "Diagnosis").
//!
//! A [`Watch`] goes along the rows of one series of one run. A figure over
//! its upper limit for a while begins an event, one under the lower limit for
//! a while ends it, and a new beginning soon after joins the last. What is
//! not known neither begins nor ends anything. Time is what the rows cover,
//! so rows of 1 s and of 5 s give the same.

mod limits;
mod read;

use std::collections::{BTreeMap, VecDeque};

pub use limits::{High, Hold, Limits, Low};
pub use read::WAY;
pub(crate) use read::{cell, long, series, Judged, Level, Past, Series};

use crate::wire::{Calls, Event, Fact, Kind, Row, Top};

/// `Fact::col` of an event that ended because the figures did, with how long
/// there were none, ms: nobody knows that it had recovered.
pub const GAP: &str = "gap_ms";

/// Ends `event` at `at` because the figures did; there are some again since `back`.
pub fn end_unseen(event: &mut Event, at: u64, back: u64) {
    let at = at.max(event.began);
    event.ended = Some(at);
    event.facts.push(Fact {
        col: GAP.into(),
        value: back.saturating_sub(at) as i64,
        limit: None,
    });
}

/// Tops kept, for the one before an event: detail brings one in 5 s.
const TOPS: usize = 8;
/// A top this far from the peak still tells who it was.
const TOP_NEAR_MS: u64 = 30_000;
/// The start of many agents is looked for in this time.
const AGENTS_MS: u64 = 60_000;

/// How long a kind has to last, and to be over.
fn hold(limits: &Limits, kind: Kind) -> Hold {
    match kind {
        Kind::Cpu => limits.cpu_for,
        Kind::Memory => limits.memory_for,
        Kind::DiskSlow => limits.disk_for,
        Kind::DiskFull => limits.full_for,
        Kind::Queue => limits.queue_for,
        Kind::Handler => limits.handler_for,
        Kind::Net => limits.net_for,
        Kind::Ui => limits.ui_for,
        Kind::Transport => limits.transport_for,
        _ => limits.lost_for,
    }
}

/// The rules over one series of one run.
#[derive(Debug, Clone)]
pub struct Watch {
    run: String,
    limits: Limits,
    /// Events so far; their ids.
    n: u64,
    past: Past,
    tops: VecDeque<Top>,
    /// `up` and `at` of the last row.
    last: Option<(u64, u64)>,
    tracks: Vec<Track>,
    /// `talk_up` and `connects` as last known.
    talk: Option<i64>,
    connects: Option<i64>,
    /// Was up in this run.
    been_up: bool,
    /// Agents at work, by `up`.
    agents: VecDeque<(u64, i64)>,
}

/// One kind.
#[derive(Debug, Clone)]
struct Track {
    kind: Kind,
    /// A beginning that has not lasted yet: since when, how long it was over,
    /// how long since.
    first: Option<u64>,
    over_ms: u64,
    idle_ms: u64,
    /// The worst since `first`.
    peak: Peak,
    open: Option<Event>,
    /// Its columns that were over.
    by: Vec<String>,
    /// `up` and `at` when it was last known.
    known: (u64, u64),
    /// Under the lower limit: since when, how long.
    under: Option<(u64, u64)>,
    /// The score that was told.
    told: i64,
    /// The last one that ended, its score, and the `up` of its end.
    closed: Option<(Event, i64, u64)>,
}

#[derive(Debug, Clone, Default)]
struct Peak {
    score: i64,
    at: u64,
    facts: Vec<Fact>,
}

/// The top of the time of `at`: the one that covers it, else the nearest.
fn top_at(tops: &VecDeque<Top>, at: u64) -> Option<&Top> {
    let covers = |top: &&Top| top.at.saturating_sub(top.span) <= at && at <= top.at;
    let near = || {
        let near = tops.iter().filter(|top| top.at.abs_diff(at) <= TOP_NEAR_MS);
        near.min_by_key(|top| top.at.abs_diff(at))
    };
    tops.iter().find(covers).or_else(near)
}

/// What a step has for each kind.
struct Now<'a> {
    row: &'a Row,
    limits: &'a Limits,
    hold: Hold,
    tops: &'a VecDeque<Top>,
    /// There is a new one among them.
    new_top: bool,
}

impl Track {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            first: None,
            over_ms: 0,
            idle_ms: 0,
            peak: Peak::default(),
            open: None,
            by: Vec::new(),
            known: (0, 0),
            under: None,
            told: 0,
            closed: None,
        }
    }

    fn forget_first(&mut self) {
        self.first = None;
        (self.over_ms, self.idle_ms) = (0, 0);
        self.peak = Peak::default();
        self.by.clear();
    }

    /// Ends the open one at `ended`.
    fn close(&mut self, ended: u64, up: u64, gap: Option<u64>) -> Option<Event> {
        let mut event = self.open.take()?;
        event.ended = Some(ended.max(event.began));
        if let Some(ms) = gap {
            event.facts.push(Fact {
                col: GAP.into(),
                value: ms as i64,
                limit: None,
            });
        }
        self.closed = Some((event.clone(), self.peak.score, up));
        self.forget_first();
        self.under = None;
        Some(event)
    }

    /// The figures are gone since it was last known.
    fn lose(&mut self, now_up: u64) -> Option<Event> {
        if self.open.is_none() {
            self.forget_first();
        }
        let (up, at) = self.known;
        self.close(at, up, Some(now_up.saturating_sub(up)))
    }

    fn begin(&mut self, now: &Now, id: impl FnOnce() -> String) -> Event {
        let began = self.first.unwrap_or(now.row.at);
        let started = now.row.up.saturating_sub(self.over_ms + self.idle_ms);
        let last = self.closed.take().filter(|(event, _, up)| {
            started.saturating_sub(*up) <= now.limits.join_ms && event.ended <= Some(began)
        });
        let event = match last {
            Some((mut event, score, _)) => {
                event.ended = None;
                event.again += 1;
                event.facts.retain(|fact| fact.col != GAP);
                if score < self.peak.score {
                    self.show_peak(&mut event, now.tops);
                } else {
                    self.peak = Peak {
                        score,
                        at: event.peak,
                        facts: event.facts.clone(),
                    };
                }
                event
            }
            None => {
                let mut event = Event {
                    id: id(),
                    kind: self.kind,
                    began,
                    peak: began,
                    ended: None,
                    again: 0,
                    facts: Vec::new(),
                    before: now.tops.iter().rfind(|top| top.at <= began).cloned(),
                    at_peak: None,
                };
                self.show_peak(&mut event, now.tops);
                event
            }
        };
        self.first = None;
        self.told = self.peak.score;
        self.open = Some(event.clone());
        event
    }

    fn show_peak(&self, event: &mut Event, tops: &VecDeque<Top>) {
        event.peak = self.peak.at;
        event.facts = self.peak.facts.clone();
        event.at_peak = top_at(tops, self.peak.at).cloned();
    }

    /// `Some` when an event began or changed.
    fn step(&mut self, judged: Judged, now: &Now, id: impl FnOnce() -> String) -> Option<Event> {
        let (row, hold) = (now.row, now.hold);
        let since = row.at.saturating_sub(row.span);
        // Rows are never quite as long as they should be.
        let lasted = |ms: u64, of: u64| ms >= of - of / 10;
        let over = judged.level >= Some(Level::Over);
        if over {
            let score = judged.score();
            if self.first.is_none() && self.open.is_none() {
                self.first = Some(since);
            }
            if score > self.peak.score {
                self.peak = Peak {
                    score,
                    at: row.at,
                    facts: judged.facts(),
                };
            }
            for reading in &judged.readings {
                if reading.level >= Level::Over && !self.by.iter().any(|col| *col == reading.col) {
                    self.by.push(reading.col.to_string());
                }
            }
        }
        if judged.level.is_some() {
            self.known = (row.up, row.at);
        }

        let Some(event) = &mut self.open else {
            match judged.level {
                Some(Level::Under) => self.forget_first(),
                Some(Level::Over | Level::Hard) => {
                    self.over_ms += row.span;
                    if judged.level == Some(Level::Hard) || lasted(self.over_ms, hold.on) {
                        return Some(self.begin(now, id));
                    }
                }
                _ if self.first.is_some() => {
                    self.idle_ms += row.span;
                    if self.idle_ms > now.limits.gap_ms {
                        self.forget_first();
                    }
                }
                _ => {}
            }
            return None;
        };

        match judged.level {
            Some(Level::Under) => {
                let (from, ms) = self.under.unwrap_or((since, 0));
                self.under = Some((from, ms + row.span));
                if lasted(ms + row.span, hold.off) {
                    return self.close(from, row.up, None);
                }
            }
            Some(_) => self.under = None,
            None => {
                let gap = match self.kind {
                    Kind::Handler => now.limits.calls_gap_ms,
                    _ => now.limits.gap_ms,
                };
                if row.up.saturating_sub(self.known.0) > gap {
                    return self.lose(row.up);
                }
            }
        }

        // Not each little rise is told.
        let mut changed = false;
        if self.peak.score > self.told.saturating_add(self.told / 10) {
            self.told = self.peak.score;
            event.peak = self.peak.at;
            event.facts = self.peak.facts.clone();
            event.at_peak = None;
            changed = true;
        }
        if changed || now.new_top {
            let top = top_at(now.tops, event.peak);
            if top.is_some() && top.map(|t| t.at) != event.at_peak.as_ref().map(|t| t.at) {
                event.at_peak = top.cloned();
                changed = true;
            }
        }
        changed.then(|| event.clone())
    }
}

impl Watch {
    /// For the rows of the run `run`. Which rules apply is seen by the columns.
    pub fn new(run: impl Into<String>, limits: Limits) -> Self {
        Self {
            run: run.into(),
            limits,
            n: 0,
            past: Past::default(),
            tops: VecDeque::new(),
            last: None,
            tracks: Vec::new(),
            talk: None,
            connects: None,
            been_up: false,
            agents: VecDeque::new(),
        }
    }

    /// The figures that hardly change ([`crate::wire::FIXED`]): how much is
    /// little memory depends on them. Without them it is a fixed number of MiB.
    pub fn fixed(&mut self, fixed: &BTreeMap<String, i64>) {
        self.past.fixed(fixed);
    }

    /// The next row, the durations of this minute so far, the newest top.
    /// Gives the events that began or changed, each whole; the same id again
    /// takes the place of the one before.
    pub fn step<S: AsRef<str>>(
        &mut self,
        header: &[S],
        row: &Row,
        calls: &[Calls],
        top: Option<&Top>,
    ) -> Vec<Event> {
        let mut told = Vec::new();
        let series = series(header);
        match self.last {
            None => {
                self.tracks = series.kinds().iter().map(|k| Track::new(*k)).collect();
                if series != Series::Link {
                    let began = row.at.saturating_sub(row.up);
                    told.push(self.point(Kind::Started, began, Vec::new()));
                }
            }
            // Not a row of after the last one.
            Some((up, _)) if row.up <= up => return told,
            Some((up, at)) => {
                let missing = (row.up - row.span.min(row.up)).saturating_sub(up);
                let clock = row.at as i64 - at as i64 - (row.up - up) as i64;
                // The clock went on without the run: the computer slept. Or it
                // was set, and the times do not fit together any more.
                if missing.max(clock.unsigned_abs()) > self.limits.gap_ms {
                    self.lose(row.up, &mut told);
                    if clock.unsigned_abs() > self.limits.gap_ms {
                        self.tracks.iter_mut().for_each(|t| t.closed = None);
                    }
                }
            }
        }
        self.last = Some((row.up, row.at));
        let new_top = top.filter(|top| self.tops.back().is_none_or(|last| last.at != top.at));
        if let Some(top) = new_top {
            self.tops.push_back(top.clone());
            if self.tops.len() > TOPS {
                self.tops.pop_front();
            }
        }
        // One figure for so long says nothing of any time in it.
        if row.span > 2 * self.limits.gap_ms {
            self.lose(row.up, &mut told);
            return told;
        }

        self.past.add(header, row, calls);
        self.points(header, row, &mut told);
        for track in &mut self.tracks {
            let by = if track.open.is_some() {
                &track.by[..]
            } else {
                &[]
            };
            let judged = self.past.judge(track.kind, header, row, &self.limits, by);
            let now = Now {
                row,
                limits: &self.limits,
                hold: match track.kind {
                    Kind::LinkLost if !self.been_up => self.limits.dial_for,
                    Kind::Memory if judged.alone => self.limits.memory_alone_for,
                    kind => hold(&self.limits, kind),
                },
                tops: &self.tops,
                new_top: new_top.is_some(),
            };
            let id = || {
                self.n += 1;
                format!("{}/{}", self.run, self.n)
            };
            told.extend(track.step(judged, &now, id));
        }
        told
    }

    /// The events that have not ended.
    pub fn open(&self) -> impl Iterator<Item = &Event> {
        self.tracks.iter().filter_map(|track| track.open.as_ref())
    }

    fn lose(&mut self, up: u64, told: &mut Vec<Event>) {
        self.past.forget();
        self.agents.clear();
        told.extend(self.tracks.iter_mut().filter_map(|t| t.lose(up)));
    }

    /// Something that happened, and is no degradation.
    fn point(&mut self, kind: Kind, at: u64, facts: Vec<Fact>) -> Event {
        self.n += 1;
        Event {
            id: format!("{}/{}", self.run, self.n),
            kind,
            began: at,
            peak: at,
            ended: Some(at),
            again: 0,
            facts,
            before: None,
            at_peak: None,
        }
    }

    fn points<S: AsRef<str>>(&mut self, header: &[S], row: &Row, told: &mut Vec<Event>) {
        let fact = |col: &str, value| Fact {
            col: col.into(),
            value,
            limit: None,
        };
        let talk = cell(header, row, "talk_up");
        let connects = cell(header, row, "connects");
        // A quick one is over between two rows: only the count shows it.
        let counted = self.been_up && self.connects.is_some() && connects > self.connects;
        let back = self.been_up && self.talk == Some(0);
        if talk == Some(1) && (counted || back) {
            let facts = connects.map(|n| fact("connects", n)).into_iter().collect();
            told.push(self.point(Kind::Reconnected, row.at, facts));
        }
        self.been_up |= talk == Some(1);
        self.talk = talk.or(self.talk);
        self.connects = connects.or(self.connects);

        if let Some(n) = cell(header, row, "agents_active") {
            let from = row.up.saturating_sub(AGENTS_MS);
            self.agents.retain(|(up, _)| *up >= from);
            let least = self.agents.iter().map(|(_, n)| *n).min();
            if least.is_some_and(|least| n - least >= self.limits.agents_more as i64) {
                told.push(self.point(Kind::Agents, row.at, vec![fact("agents_active", n)]));
                self.agents.clear();
            }
            self.agents.push_back((row.up, n));
        }
    }
}

#[cfg(test)]
pub(crate) mod feed;
#[cfg(test)]
#[path = "rules/tests.rs"]
mod tests;
