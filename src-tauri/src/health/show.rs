//! What the window gets (`view.rs` of deck-health), made of what is there: the
//! node's copy, Deck's own two series and the last brief. Nothing here waits,
//! measures or asks; the same input gives the same [`View`].
//!
//! Each side's times are its own clock's. They are put on Deck's here, by
//! [`Told::shift_ms`].

use std::collections::BTreeMap;

use deck_health::diagnose::{chain, findings, Given, Half};
use deck_health::rules::{end_unseen, Limits};
use deck_health::view::{CallsShown, Cover, EventShown, Line, Side, Support, View};
use deck_health::wire::{
    Agg, Brief, Calls, Caps, Cell, Event, Group, Kind, Part, Queue, Row, Top, LINK,
};
use deck_health::HEALTH_V;

const SECOND: u64 = 1000;
pub const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
/// Points of one line at most.
const POINTS: u64 = 120;
/// How long a point may be. The first is a link's own period; from a minute on
/// they are steps of the history, which are whole minutes, and from a quarter
/// on whole quarters.
const STEPS: [u64; 12] = [
    15 * SECOND,
    30 * SECOND,
    MINUTE,
    2 * MINUTE,
    5 * MINUTE,
    15 * MINUTE,
    30 * MINUTE,
    HOUR,
    90 * MINUTE,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
];
/// Rows as measured are kept for so long; what goes back further is steps.
pub const RAW: u64 = 15 * MINUTE;
pub const LONGEST: u64 = 7 * 24 * HOUR;

/// The lines of the charts, by side.
pub const LINES: [(Side, &str); 14] = [
    (Side::Node, "cpu_pm"),
    (Side::Desk, "cpu_pm"),
    (Side::Node, "mem_avail_mib"),
    (Side::Desk, "mem_avail_mib"),
    (Side::Node, "swap_in_bs"),
    (Side::Node, "swap_out_bs"),
    (Side::Desk, "swap_in_bs"),
    (Side::Desk, "swap_out_bs"),
    (Side::Node, "disk_lat_us"),
    (Side::Desk, "disk_lat_us"),
    (Side::Link, "rtt_us"),
    (Side::Link, "out_oldest_ms"),
    (Side::Node, "q_oldest_ms"),
    (Side::Desk, "ui_lag_ms"),
];

/// The time that is looked at, by Deck's clock, in even steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub from: u64,
    /// The end of the step `now` is in.
    pub to: u64,
    pub step: u64,
}

impl Period {
    pub fn of(range: u64, now: u64) -> Period {
        let range = range.clamp(MINUTE, LONGEST);
        let fits = |step: &&u64| range <= **step * POINTS && (range <= RAW || **step >= MINUTE);
        let step = *STEPS.iter().find(fits).unwrap_or(&STEPS[STEPS.len() - 1]);
        let to = (now / step + 1) * step;
        let points = range.div_ceil(step).min(POINTS);
        Period {
            from: to.saturating_sub(points * step),
            to,
            step,
        }
    }

    fn points(&self) -> usize {
        ((self.to - self.from) / self.step) as usize
    }

    /// Its points are made of rows as measured.
    pub fn is_raw(&self) -> bool {
        self.step < MINUTE
    }

    /// Where it begins by a clock that is `shift` behind Deck's, on that
    /// clock's own even steps: the history has no others.
    pub fn on_clock(&self, shift: i64) -> u64 {
        let there = self.from.saturating_add_signed(-shift);
        match self.is_raw() {
            true => there,
            false => (there + self.step / 2) / self.step * self.step,
        }
    }
}

/// What there is of one side for the period; all of it may be empty.
#[derive(Debug, Clone, Default)]
pub struct Told {
    /// The run now: events of another one that have no end are over.
    pub run: String,
    /// The columns of `rows` and `aggs`.
    pub header: Vec<String>,
    /// As measured, the oldest first: all of the period when that is raw, else
    /// the last ones.
    pub rows: Vec<Row>,
    /// The steps of the period, unless it is raw.
    pub aggs: Vec<Agg>,
    pub events: Vec<Event>,
    pub top: Option<Top>,
    /// Of the period, in any number of pieces, and of the minute now.
    pub calls: Vec<Calls>,
    pub calls_now: Vec<Calls>,
    pub caps: Caps,
    pub fixed: BTreeMap<String, i64>,
    pub age_ms: Option<u64>,
    pub every_ms: Option<u64>,
    /// Times that were not measured, `[from, to]`.
    pub gaps: Vec<[u64; 2]>,
    pub loading: bool,
    /// Added to its times it is Deck's clock, and how wrong that can be.
    pub shift_ms: i64,
    pub error_ms: u64,
    /// Its network figures are of the interface of this way.
    pub route: bool,
}

/// All that a view is made of.
pub struct Input {
    pub now: u64,
    pub period: Period,
    pub connected: bool,
    /// The server does not know `deck.health.*`.
    pub old: bool,
    /// The last brief, and how long ago it came.
    pub brief: Option<(Brief, u64)>,
    /// By Deck's clock.
    pub detail_until: Option<u64>,
    pub node: Told,
    pub desk: Told,
    pub link: Told,
    pub queues: Vec<Queue>,
    pub limits: Limits,
}

pub fn view(mut input: Input) -> View {
    let Input {
        now, period, old, ..
    } = input;
    for told in [&mut input.node, &mut input.desk, &mut input.link] {
        told.settle(now);
    }
    keep_window(&mut input.desk);
    input.node.route = is_route(&input.node, &input.link);
    let (node, desk, link) = (&input.node, &input.desk, &input.link);
    let halves = [node, desk, link].map(|told| (told.last_run(), told));
    let [node_half, desk_half, link_half] = halves.each_ref().map(|(rows, told)| told.half(rows));
    let given = Given {
        now,
        node: node_half,
        desk: desk_half,
        link: link_half,
        brief: input.brief.as_ref().map(|(brief, age)| (brief, *age)),
        connected: input.connected,
        limits: &input.limits,
    };
    let sides = [(Side::Node, node), (Side::Link, link), (Side::Desk, desk)];
    let of = |side: Side| match side {
        Side::Node => node,
        Side::Desk => desk,
        Side::Link => link,
    };
    let kept = |told: &Told| !told.rows.is_empty() || !told.aggs.is_empty();
    let mut events: Vec<EventShown> = Vec::new();
    for (side, told) in sides {
        let shown = told.events.iter().map(|event| EventShown {
            side,
            event: shifted(event, told.shift_ms),
        });
        events.extend(shown.filter(|e| {
            let end = e.event.ended.unwrap_or(u64::MAX);
            e.event.began < period.to && end >= period.from
        }));
    }
    events.sort_by_key(|e| e.event.began);
    let calls = [
        (link, Side::Link, &DECKS[..]),
        (node, Side::Node, &SERVERS[..]),
    ];
    let calls = calls
        .into_iter()
        .flat_map(|(told, side, parts)| shown_calls(&told.calls, side, parts));
    let top = |told: &Told| {
        let top = told.top.clone()?;
        Some(shifted_top(top, told.shift_ms))
    };
    View {
        v: HEALTH_V,
        now,
        from: period.from,
        to: period.to,
        step: period.step,
        support: match () {
            _ if old => Support::Old,
            _ if !input.connected && !kept(node) && !kept(link) && !link.loading => Support::Away,
            _ => Support::Yes,
        },
        connected: input.connected,
        early: given.early(),
        detail_until: input.detail_until.filter(|until| *until > now),
        cover: sides.map(|(side, told)| told.cover(side, &period)).into(),
        chain: chain(&given),
        findings: findings(&given),
        lines: LINES
            .iter()
            .map(|(side, col)| line(&period, of(*side), *side, col))
            .collect(),
        calls: calls.collect(),
        queues: input.queues,
        events,
        top_node: top(node),
        top_desk: top(desk),
    }
}

/// Deck's own parts of a call, and those of the server.
const DECKS: [Part; 9] = [
    Part::Slot,
    Part::Dial,
    Part::Send,
    Part::Serve,
    Part::Out,
    Part::Credit,
    Part::Rest,
    Part::Parse,
    Part::Whole,
];
const SERVERS: [Part; 3] = [Part::Wait, Part::Run, Part::Write];

impl Told {
    /// Nobody will tell the end of what went on when its run ended.
    fn settle(&mut self, now: u64) {
        let mine = format!("{}/", self.run);
        let first = self.last_run().first();
        let back = first.map_or(now.saturating_add_signed(-self.shift_ms), |row| {
            row.at.saturating_sub(row.span)
        });
        for event in &mut self.events {
            if event.ended.is_none() && !event.id.starts_with(&mine) {
                let peak = event.peak;
                end_unseen(event, peak, back);
            }
        }
    }

    /// The rows of the run now.
    fn last_run(&self) -> &[Row] {
        let again = self.rows.windows(2).rposition(|w| w[1].up < w[0].up);
        &self.rows[again.map_or(0, |i| i + 1)..]
    }

    fn half<'a>(&'a self, rows: &'a [Row]) -> Half<'a> {
        Half {
            run: &self.run,
            header: &self.header,
            rows,
            aggs: &self.aggs,
            events: &self.events,
            top: self.top.as_ref(),
            calls: &self.calls_now,
            fixed: &self.fixed,
            age_ms: self.age_ms,
            every_ms: self.every_ms.unwrap_or(5 * SECOND),
            shift_ms: self.shift_ms,
            error_ms: self.error_ms,
            route: self.route,
        }
    }

    fn cover(&self, side: Side, period: &Period) -> Cover {
        let every = self.every_ms.unwrap_or(5 * SECOND);
        let gap = |[a, b]: &[u64; 2]| {
            let there = |at: &u64| at.saturating_add_signed(self.shift_ms);
            let (a, b) = (there(a).max(period.from), there(b).min(period.to));
            (a < b).then_some([a, b])
        };
        Cover {
            side,
            age_ms: self.age_ms,
            // (As the diagnosis has it.)
            stale: self.age_ms.is_some_and(|age| age > stale_after(every)),
            every_ms: self.every_ms,
            gaps: self.gaps.iter().filter_map(gap).collect(),
            loading: self.loading,
            caps: self.caps.clone(),
            fixed: self.fixed.clone(),
        }
    }

    fn place(&self, col: &str) -> Option<usize> {
        self.header.iter().position(|name| name == col)
    }
}

/// A figure this old is not of now any more.
pub fn stale_after(every_ms: u64) -> u64 {
    3 * every_ms + 5 * SECOND
}

/// The window tells its worst every 5 s, and a row may come just before the
/// next time. Of now the row before is still true.
fn keep_window(desk: &mut Told) {
    for col in ["ui_lag_ms", "ui_paint_ms"] {
        let Some(at) = desk.place(col) else {
            continue;
        };
        if let [.., before, last] = &mut desk.rows[..] {
            let (old, new) = (before.v.get(at).copied().flatten(), last.v.get_mut(at));
            if let Some(new) = new.filter(|_| last.at.saturating_sub(before.at) < 8 * SECOND) {
                *new = new.or(old);
            }
        }
    }
}

/// Whether the errors the node counts are those of this way: the briefs have
/// those of the interface Deck comes in by, and the node's rows are of that
/// one or of all. Nearly the same sum: then it is that one.
fn is_route(node: &Told, link: &Told) -> bool {
    let sum = |told: &Told, cols: [&str; 2]| -> Option<i64> {
        let mut sum = None;
        for place in cols.into_iter().filter_map(|col| told.place(col)) {
            let rows = told.rows.iter().filter_map(|r| *r.v.get(place)?);
            let aggs = told.aggs.iter().filter_map(|a| *a.v.get(place)?);
            let aggs = aggs.map(|[_, _, mean, n]| mean.saturating_mul(n));
            let of = |n: i64| *sum.get_or_insert(0) += n;
            match told.aggs.is_empty() {
                true => rows.for_each(of),
                false => aggs.for_each(of),
            }
        }
        sum
    };
    let brief = sum(link, ["b_net_err", "b_net_drop"]);
    let all = sum(node, ["net_err", "net_drop"]);
    brief
        .zip(all)
        .is_some_and(|(brief, all)| brief.saturating_mul(5) >= all.saturating_mul(4))
}

fn shifted_top(mut top: Top, shift: i64) -> Top {
    top.at = top.at.saturating_add_signed(shift);
    top
}

fn shifted(event: &Event, shift: i64) -> Event {
    let at = |at: u64| at.saturating_add_signed(shift);
    Event {
        began: at(event.began),
        peak: at(event.peak),
        ended: event.ended.map(at),
        before: event.before.clone().map(|top| shifted_top(top, shift)),
        at_peak: event.at_peak.clone().map(|top| shifted_top(top, shift)),
        ..event.clone()
    }
}

// ---- lines -----------------------------------------------------------------------

/// One point while it is put together.
#[derive(Clone, Copy, Default)]
struct Point {
    sum: i128,
    weight: i128,
    max: Cell,
}

fn line(period: &Period, told: &Told, side: Side, col: &str) -> Line {
    let mut points = vec![Point::default(); period.points()];
    if let Some(place) = told.place(col) {
        match period.is_raw() {
            true => of_rows(&mut points, period, told, place),
            false => of_aggs(&mut points, period, told, place),
        }
    }
    let mean = |p: &Point| Some((p.sum.checked_div(p.weight)?) as i64);
    Line {
        side,
        col: col.to_string(),
        mean: points.iter().map(mean).collect(),
        max: points.iter().map(|p| p.max).collect(),
    }
}

/// A row counts in each point it covers a part of, by how much: rows as long
/// as a step are never quite in step with it, and that is no gap.
fn of_rows(points: &mut [Point], period: &Period, told: &Told, place: usize) {
    for row in &told.rows {
        let Some(value) = row.v.get(place).copied().flatten() else {
            continue;
        };
        let to = row.at.saturating_add_signed(told.shift_ms);
        // (The first row of a run has no span, and figures of that moment.)
        let from = to.saturating_sub(row.span.max(1));
        let first = from.max(period.from).saturating_sub(period.from) / period.step;
        for (i, point) in points.iter_mut().enumerate().skip(first as usize) {
            let at = period.from + i as u64 * period.step;
            if at >= to {
                break;
            }
            let part = to.min(at + period.step).saturating_sub(from.max(at));
            // A sliver of a long row says nothing of this point.
            if part * 4 < row.span.min(period.step) {
                continue;
            }
            point.sum += i128::from(value) * i128::from(part);
            point.weight += i128::from(part);
            point.max = point.max.max(Some(value));
        }
    }
}

fn of_aggs(points: &mut [Point], period: &Period, told: &Told, place: usize) {
    let from = period.on_clock(told.shift_ms);
    for agg in &told.aggs {
        let Some([_, max, mean, n]) = agg.v.get(place).copied().flatten() else {
            continue;
        };
        let at = agg.at.checked_sub(from).map(|ms| ms / period.step);
        if let Some(point) = at.and_then(|i| points.get_mut(i as usize)) {
            point.sum += i128::from(mean) * i128::from(n);
            point.weight += i128::from(n);
            point.max = point.max.max(Some(max));
        }
    }
}

// ---- calls -----------------------------------------------------------------------

/// All pieces of one part of one group as one.
fn shown_calls(calls: &[Calls], side: Side, parts: &[Part]) -> Vec<CallsShown> {
    let mut all: BTreeMap<(Group, Part), Calls> = BTreeMap::new();
    for more in calls.iter().filter(|c| parts.contains(&c.part)) {
        all.entry((more.group, more.part))
            .and_modify(|there| {
                there.hist.merge(&more.hist);
                there.timeouts += more.timeouts;
                there.cancelled += more.cancelled;
                there.errors += more.errors;
                there.unsplit += more.unsplit;
            })
            .or_insert_with(|| more.clone());
    }
    let shown = |c: Calls| CallsShown {
        side,
        group: c.group,
        part: c.part,
        n: c.hist.n,
        mean_us: c.hist.mean_us(),
        p95_us: c.hist.at_pm(950),
        p99_us: c.hist.at_pm(990),
        max_us: c.hist.max_us,
        timeouts: c.timeouts,
        cancelled: c.cancelled,
        errors: c.errors,
        unsplit: c.unsplit,
    };
    all.into_values().map(shown).collect()
}

// ---- small things the engine needs of a row ----------------------------------------

/// Puts what Deck's engine knows into a row of the series `link`.
pub fn put(cells: &mut [Cell], name: &str, value: Cell) {
    let place = LINK.iter().position(|col| *col == name);
    if let Some(cell) = place.and_then(|at| cells.get_mut(at)) {
        *cell = value;
    }
}

/// An event that a rule has made: the others are only points in time.
pub fn is_trouble(kind: Kind) -> bool {
    !matches!(kind, Kind::Started | Kind::Agents | Kind::Reconnected)
}

#[cfg(test)]
#[path = "show_tests.rs"]
mod tests;
