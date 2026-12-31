//! What each side has told, on Deck's clock, and what is not known of it.

use super::*;
use crate::rules::{cell, end_unseen, Series};

/// The columns of a brief as a row's; the same with `b_` stand in a link's.
const BRIEF: [&str; 7] = [
    "cpu_pm",
    "mem_avail_pm",
    "psi_mem_pm",
    "q_oldest_ms",
    "q_bytes",
    "net_err",
    "net_drop",
];

pub(super) struct Told<'a> {
    given: &'a Given<'a>,
    /// A fresh brief as a row, when the node's own figures are not there.
    brief: Option<Quick>,
    node: Option<Past>,
    desk: Option<Past>,
    link: Option<Past>,
    /// Whether the way was fine at each row of the link.
    ways: Vec<Way>,
}

struct Way {
    from: u64,
    to: u64,
    fine: Option<bool>,
    /// What shows it, when it was not.
    facts: Vec<Fact>,
}

struct Quick {
    past: Past,
    row: Row,
    /// When it was made, on Deck's clock.
    at: u64,
}

impl Half<'_> {
    pub(super) fn stale(&self) -> bool {
        let old = 3 * self.every_ms + 5_000;
        self.rows.is_empty() || self.age_ms.is_none_or(|age| age > old)
    }

    /// It goes on. One that a run before the one now left open does not.
    fn goes_on(&self, event: &Event) -> bool {
        let mine = event.id.strip_prefix(self.run);
        let mine = mine.is_some_and(|n| self.run.is_empty() || n.starts_with('/'));
        event.ended.is_none() && mine
    }

    fn at(&self, at: u64) -> u64 {
        at.saturating_add_signed(self.shift_ms)
    }

    /// What the rules need of its rows, when the newest is fresh.
    fn past(&self) -> Past {
        let mut past = Past::default();
        past.fixed(self.fixed);
        for (i, row) in self.rows.iter().enumerate() {
            let calls = if i + 1 == self.rows.len() {
                self.calls
            } else {
                &[]
            };
            past.add(self.header, row, calls);
        }
        past
    }

    /// From when to when a step has data, by the reader's clock: unlike a row it
    /// is told by its beginning.
    fn step(&self, agg: &Agg) -> (u64, u64) {
        let begin = self.at(agg.at);
        (begin, begin.saturating_add(agg.span))
    }

    /// Whether these columns were known for half of the time of `f` at least.
    fn knows(&self, cols: &[&str], f: &Finding, now: u64) -> bool {
        let (from, to) = (f.began, f.ended.unwrap_or(now).max(f.began));
        let within = |(begin, end): (u64, u64)| {
            let to = to.saturating_add(self.error_ms);
            let from = from.saturating_sub(self.error_ms);
            // Something of it, also when `f` is but a moment.
            (end.min(to) + 1).saturating_sub(begin.max(from))
        };
        let places: Vec<_> = cols
            .iter()
            .map(|col| self.header.iter().position(|name| name == col))
            .collect();
        let all = |has: &dyn Fn(usize) -> bool| places.iter().all(|at| at.is_some_and(has));
        let rows = self.rows.iter();
        let rows = rows.filter(|r| all(&|i| r.v.get(i).is_some_and(|c| c.is_some())));
        let aggs = self.aggs.iter();
        let aggs = aggs.filter(|a| all(&|i| a.v.get(i).is_some_and(|c| c.is_some())));
        let rows: u64 = rows
            .map(|r| within((self.at(r.at).saturating_sub(r.span), self.at(r.at))))
            .sum();
        let aggs: u64 = aggs.map(|a| within(self.step(a))).sum();
        // They may be of the same time.
        rows.max(aggs) > (to - from) / 2
    }
}

impl<'a> Told<'a> {
    pub fn of(given: &'a Given<'a>) -> Self {
        let past = |half: &Half| (!half.stale()).then(|| half.past());
        let mut told = Self {
            given,
            brief: None,
            node: past(&given.node),
            desk: past(&given.desk),
            link: past(&given.link),
            ways: Vec::new(),
        };
        if told.node.is_none() {
            told.brief = quick(given);
        }
        let (link, mut past) = (&given.link, Past::default());
        for row in link.rows {
            past.add(link.header, row, &[]);
            let kind = Kind::Transport;
            let judged = past.judge(kind, link.header, row, given.limits, &[]);
            let known = judged.knows("rtt_us") || judged.level >= Some(Level::Over);
            let at = link.at(row.at);
            let mut facts = judged.facts();
            facts.retain(|f| f.limit.is_some());
            // (A lost packet now and then makes the answers uneven; that alone
            // holds up no queue.)
            let uneven = !facts.is_empty() && facts.iter().all(|f| f.col == "jitter_us");
            let level = judged.level.filter(|_| known);
            let fine = level.map(|l| l < Level::Over || uneven);
            told.ways.push(Way {
                from: at.saturating_sub(row.span),
                to: at,
                fine,
                facts,
            });
        }
        told
    }

    pub fn early(&self) -> bool {
        self.brief.is_some()
    }

    pub fn now(&self) -> u64 {
        self.given.now
    }

    pub fn error_ms(&self) -> u64 {
        self.given.node.error_ms
    }

    fn half(&self, side: Side) -> (&'a Half<'a>, Option<&Past>) {
        match side {
            Side::Node => (&self.given.node, self.node.as_ref()),
            Side::Desk => (&self.given.desk, self.desk.as_ref()),
            Side::Link => (&self.given.link, self.link.as_ref()),
        }
    }

    /// The newest figures of `side` under these rules, each with the column
    /// it cannot do without ("": none).
    pub fn look(&self, side: Side, kinds: &[(Kind, &str)]) -> Vec<Look> {
        let (half, past) = self.half(side);
        let limits = self.given.limits;
        let look = |&(kind, need): &(Kind, &str)| {
            let mut look = Look {
                side,
                judged: Judged::default(),
                open: false,
                kind,
                needed: !need.is_empty(),
                known: false,
            };
            if let (Some(past), Some(row)) = (past, half.rows.last()) {
                look.judged = past.judge(kind, half.header, row, limits, &[]);
                look.known = look.judged.level.is_some() && look.judged.knows(need);
                // Little, and nothing that could say whether it is too little.
                look.known &= !look.judged.alone || look.judged.level == Some(Level::Under);
                let mut events = half.events.iter();
                look.open = events.any(|e| e.kind == kind && half.goes_on(e));
            } else if let (Side::Node, Some(brief)) = (side, &self.brief) {
                look.judged = brief.past.judge(kind, &BRIEF, &brief.row, limits, &[]);
                // It has all there is of a queue, not all of a machine.
                look.known = kind == Kind::Queue && look.judged.knows(need);
                look.side = Side::Link;
                for reading in &mut look.judged.readings {
                    reading.col = format!("b_{}", reading.col).into();
                }
            }
            look
        };
        kinds.iter().map(look).collect()
    }

    /// All events that are a degradation, and what the brief shows.
    pub fn items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        for side in [Side::Node, Side::Desk, Side::Link] {
            let (half, past) = self.half(side);
            items.extend(
                half.events
                    .iter()
                    .filter_map(|e| item(side, half, past.is_none(), e)),
            );
        }
        let Some(brief) = &self.brief else {
            return items;
        };
        for kind in Series::Node.kinds() {
            let judged = brief
                .past
                .judge(*kind, &BRIEF, &brief.row, self.given.limits, &[]);
            if judged.level < Some(Level::Over) {
                continue;
            }
            let facts = judged.facts().into_iter().map(|f| Fact {
                col: format!("b_{}", f.col),
                ..f
            });
            items.push(Item {
                f: Finding {
                    kind: *kind,
                    place: place(*kind, Side::Node),
                    side: Side::Node,
                    sure: Sure::Early,
                    net: None,
                    began: brief.at,
                    ended: None,
                    facts: shown(Side::Link, facts),
                    or: Vec::new(),
                    lead: None,
                },
                explained: false,
            });
        }
        items
    }

    /// Whether the counters behind `f` are those of the route.
    pub fn route(&self, f: &Finding) -> bool {
        match f.side {
            // The brief's always are.
            Side::Node => f.sure == Sure::Early || self.given.node.route,
            Side::Desk => self.given.desk.route,
            Side::Link => true,
        }
    }

    /// The interface of `side` is known to have been fine during `f`; `true`
    /// in it: by the brief only. (With errors of its own there would be a
    /// finding, and this is not asked.)
    pub fn net_fine(&self, side: Side, f: &Finding) -> Option<bool> {
        let cols = ["net_err", "net_drop"];
        // Of now only what is fresh can tell.
        let knows =
            |half: &Half| (f.ended.is_some() || !half.stale()) && half.knows(&cols, f, self.now());
        if side == Side::Node {
            let node = &self.given.node;
            if node.route && knows(node) {
                return Some(false);
            }
            let brief = self.brief.as_ref().filter(|_| f.ended.is_none())?;
            let judged = brief
                .past
                .judge(Kind::Net, &BRIEF, &brief.row, self.given.limits, &[]);
            let known = cols.iter().all(|col| judged.knows(col));
            return (known && judged.level < Some(Level::Over)).then_some(true);
        }
        let desk = &self.given.desk;
        let fine = knows(&self.given.link) || (desk.route && knows(desk));
        fine.then_some(false)
    }

    pub fn known(&self, side: Side, col: &str, f: &Finding) -> bool {
        let brief = || {
            let brief = self.brief.as_ref().filter(|_| f.ended.is_none());
            brief.is_some_and(|b| cell(&BRIEF, &b.row, col).is_some())
        };
        self.half(side).0.knows(&[col], f, self.now()) || (side == Side::Node && brief())
    }

    /// How the way was during `f`: `Some(true)` fine, `Some(false)` slow or
    /// full for a third of the time, `None` not known.
    pub fn way(&self, f: &Finding) -> Option<bool> {
        let error = self.error_ms();
        let from = f.began.saturating_sub(error);
        let to = f.ended.unwrap_or(self.now()).saturating_add(error);
        let (mut good, mut bad) = (0, 0);
        for way in &self.ways {
            let ms = (to.min(way.to) + 1).saturating_sub(from.max(way.from));
            match way.fine {
                Some(true) => good += ms,
                Some(false) => bad += ms,
                None => {}
            }
        }
        let long = f.ended.unwrap_or(self.now()).saturating_sub(f.began);
        if good + bad > 0 && bad * 2 >= good {
            return Some(false);
        }
        if good > long / 2 {
            return Some(true);
        }
        // Older than the rows: only what is slow on any link can be told.
        let link = &self.given.link;
        let at = link.header.iter().position(|name| name == "rtt_us")?;
        let worst = self.given.limits.rtt_worst_us.over;
        let aggs = link.aggs.iter().filter(|a| {
            let (begin, end) = link.step(a);
            end >= from && begin <= to
        });
        let means = aggs.filter_map(|a| a.v.get(at).copied().flatten());
        let slow = means.map(|[_, _, mean, _]| mean >= worst).max()?;
        if slow {
            return Some(false);
        }
        link.knows(&["rtt_us"], f, self.now()).then_some(true)
    }

    /// The last figures that show a bad way during `f`.
    pub fn way_facts(&self, f: &Finding) -> Vec<Shown> {
        let error = self.error_ms();
        let until = f.ended.unwrap_or(self.now()).saturating_add(error);
        let mut ways = self.ways.iter().rev();
        let bad = ways.find(|way| {
            way.fine == Some(false) && way.from <= until && way.to >= f.began.saturating_sub(error)
        });
        shown(
            Side::Link,
            bad.into_iter().flat_map(|way| way.facts.clone()),
        )
    }

    /// The server began a run while `f` went on.
    pub fn restarted(&self, f: &Finding) -> bool {
        let half = &self.given.node;
        half.events.iter().any(|e| {
            let at = half.at(e.began);
            let slack = half.error_ms.saturating_add(SLACK_MS);
            e.kind == Kind::Started
                && at.saturating_add(slack) >= f.began
                && f.ended.is_none_or(|end| at <= end.saturating_add(slack))
        })
    }
}

fn quick(given: &Given) -> Option<Quick> {
    let (brief, since) = given.brief?;
    // One that does not say how old it is proves nothing.
    let age = since.checked_add(u64::try_from(brief.age_ms?).ok()?)?;
    if age > BRIEF_OLD_MS {
        return None;
    }
    let row = Row {
        seq: 1,
        at: given.now.saturating_sub(age),
        up: 0,
        span: brief
            .span_ms
            .and_then(|ms| u64::try_from(ms).ok())
            .unwrap_or(0),
        v: vec![
            brief.cpu_pm,
            brief.mem_avail_pm,
            brief.psi_mem_pm,
            brief.q_oldest_ms,
            brief.q_bytes,
            // Counts of an unknown time are no rate.
            brief.net_err.filter(|_| brief.span_ms.is_some()),
            brief.net_drop.filter(|_| brief.span_ms.is_some()),
        ],
    };
    let mut past = Past::default();
    past.add(&BRIEF, &row, &[]);
    let at = row.at;
    Some(Quick { past, row, at })
}

fn shown(side: Side, facts: impl IntoIterator<Item = Fact>) -> Vec<Shown> {
    let one = |f: Fact| Shown {
        side,
        col: f.col,
        value: f.value,
        limit: f.limit,
    };
    facts.into_iter().map(one).collect()
}

fn place(kind: Kind, side: Side) -> Place {
    match (kind, side) {
        (Kind::Queue, _) => Place::Queues,
        (Kind::Net | Kind::Transport | Kind::LinkLost, _) => Place::Transport,
        (Kind::Ui, _) => Place::Window,
        (_, Side::Node) => Place::Server,
        _ => Place::Desk,
    }
}

fn item(side: Side, half: &Half, stale: bool, event: &Event) -> Option<Item> {
    if matches!(event.kind, Kind::Started | Kind::Agents | Kind::Reconnected) {
        return None;
    }
    let mut event = event.clone();
    if event.ended.is_none() && !half.goes_on(&event) {
        // Its run ended first. That is all this side was told.
        let first = half.rows.first();
        let back = first.map_or(event.peak, |row| row.at.saturating_sub(row.span));
        let peak = event.peak;
        end_unseen(&mut event, peak, back);
    }
    let began = half.at(event.began);
    let mut facts = event.facts.clone();
    let mut ended = event.ended.map(|at| half.at(at));
    let mut open_end = facts.iter().any(|f| f.col == GAP);
    if ended.is_none() && stale {
        // It went on when the figures stopped. Nobody knows of now.
        let last = half.rows.last().map_or(event.peak, |row| row.at);
        ended = Some(half.at(last.max(event.peak)));
        open_end = true;
        facts.extend(half.age_ms.map(|ms| Fact {
            col: GAP.into(),
            value: ms as i64,
            limit: None,
        }));
    }
    // Little memory that neither swapping nor waiting has confirmed.
    let shown_by = |f: &Fact| f.limit.is_some() && !f.col.starts_with("mem_avail");
    let alone = event.kind == Kind::Memory && !facts.iter().any(shown_by);
    let sure = match open_end || alone {
        true => Sure::Possible,
        false => Sure::Likely,
    };
    let top = half.top.filter(|_| ended.is_none());
    let net = matches!(event.kind, Kind::Net | Kind::Transport).then_some(NetSide::Unknown);
    Some(Item {
        f: Finding {
            kind: event.kind,
            place: place(event.kind, side),
            side,
            sure,
            net,
            began,
            ended,
            facts: shown(side, facts),
            or: Vec::new(),
            lead: lead::lead(&event, top, half.fixed),
        },
        explained: false,
    })
}
