//! Both sides laid beside each other: where it is slow, what shows it, and
//! what else it could be (ADR 0020, "Diagnosis").
//!
//! [`chain`] is about now, [`findings`] about the whole period, as each side's
//! own rules have told it ([`crate::rules::Watch`]). Old and missing figures
//! prove nothing: neither that something is slow nor that it is fine.

mod half;
mod lead;

use std::collections::BTreeMap;

use crate::rules::{Judged, Level, Limits, Past, GAP};
use crate::view::{Finding, NetSide, Place, Shown, Side, State, Station, Sure};
use crate::wire::{Agg, Brief, Calls, Event, Fact, Kind, Row, Top};

/// A brief older than this proves nothing: three pulses.
pub const BRIEF_OLD_MS: u64 = 45_000;
/// What one thing does is seen elsewhere with the next pulse only.
const SLACK_MS: u64 = 15_000;
/// Figures of one station.
const FACTS: usize = 5;
/// Findings of one period, the most telling ones.
const FINDINGS: usize = 60;

/// What there is of one side for the period; all of it may be empty.
#[derive(Debug, Clone, Copy)]
pub struct Half<'a> {
    /// The run now: events of another one are over. Empty: not known.
    pub run: &'a str,
    /// The columns of `rows` and `aggs`.
    pub header: &'a [String],
    /// Oldest first, of the run now.
    pub rows: &'a [Row],
    /// For the times without rows.
    pub aggs: &'a [Agg],
    pub events: &'a [Event],
    /// The newest.
    pub top: Option<&'a Top>,
    /// Of the last minute.
    pub calls: &'a [Calls],
    /// `cores`, `mem_total_mib`, ...
    pub fixed: &'a BTreeMap<String, i64>,
    /// How old the newest row is, by a clock that does not jump.
    pub age_ms: Option<u64>,
    /// How often a row is made.
    pub every_ms: u64,
    /// Added to its times it is Deck's clock, and how wrong that can be.
    pub shift_ms: i64,
    pub error_ms: u64,
    /// Its `net_err` and `net_drop` are those of the interface the route
    /// leaves by. If not, they name no side. (A link's always are.)
    pub route: bool,
}

/// Nothing is known.
impl Default for Half<'_> {
    fn default() -> Self {
        static NONE: BTreeMap<String, i64> = BTreeMap::new();
        Self {
            run: "",
            header: &[],
            rows: &[],
            aggs: &[],
            events: &[],
            top: None,
            calls: &[],
            fixed: &NONE,
            age_ms: None,
            every_ms: 5_000,
            shift_ms: 0,
            error_ms: 0,
            route: false,
        }
    }
}

/// All that a diagnosis is made of.
#[derive(Debug, Clone, Copy)]
pub struct Given<'a> {
    /// Deck's clock.
    pub now: u64,
    /// Of a server without `deck.health.*`: empty.
    pub node: Half<'a>,
    pub desk: Half<'a>,
    pub link: Half<'a>,
    /// The last brief, and how long ago it came.
    pub brief: Option<(&'a Brief, u64)>,
    /// The link is up now.
    pub connected: bool,
    pub limits: &'a Limits,
}

impl Given<'_> {
    /// Findings of the node are from the brief only: its own figures have not
    /// come or are old, and the brief is fresh.
    pub fn early(&self) -> bool {
        half::Told::of(self).early()
    }
}

// ---- now -------------------------------------------------------------------------

/// The five stations of the way, always all of them and in their order, as
/// they are now.
pub fn chain(given: &Given) -> Vec<Station> {
    let told = half::Told::of(given);
    use Kind::*;
    let machine = [
        (Cpu, "cpu_pm"),
        (Memory, "mem_avail_mib"),
        (DiskSlow, ""),
        (DiskFull, ""),
    ];
    let mut server = told.look(Side::Node, &machine);
    server.extend(told.look(Side::Node, &[(Handler, "")]));
    let mut transport = told.look(Side::Link, &[(LinkLost, "talk_up"), (Transport, "rtt_us")]);
    transport.extend(told.look(Side::Link, &[(Net, "")]));
    transport.extend(told.look(Side::Node, &[(Net, "")]));
    let mut queues = told.look(Side::Node, &[(Queue, "q_oldest_ms")]);
    queues.extend(told.look(Side::Link, &[(Queue, "out_oldest_ms")]));

    let mut chain = vec![
        station(Place::Desk, told.look(Side::Desk, &machine)),
        station(Place::Transport, transport),
        station(Place::Queues, queues),
        station(Place::Server, server),
        station(Place::Window, told.look(Side::Desk, &[(Ui, "ui_lag_ms")])),
    ];
    if !given.connected {
        chain[1].state = State::Bad;
    }
    chain
}

/// What one rule says of the newest figures.
struct Look {
    side: Side,
    judged: Judged,
    /// An event of it goes on.
    open: bool,
    kind: Kind,
    /// Without this figure nobody can say that the place is fine.
    needed: bool,
    known: bool,
}

fn station(place: Place, looks: Vec<Look>) -> Station {
    let state = |look: &Look| match look.judged.level {
        // Losses are a reason to be slow, not yet slowness.
        _ if look.open && look.kind == Kind::Net => State::Slow,
        _ if look.open && look.judged.alone => State::Slow,
        _ if look.open => State::Bad,
        Some(Level::Hard) => State::Bad,
        Some(Level::Over) => State::Slow,
        _ if look.needed && !look.known => State::Unknown,
        _ => State::Ok,
    };
    let weight = |state: State| match state {
        State::Ok => 0,
        State::Unknown => 1,
        State::Slow => 2,
        State::Bad => 3,
    };
    let worst = looks.iter().map(state).max_by_key(|s| weight(*s));
    let mut facts: Vec<_> = looks
        .iter()
        .flat_map(|look| look.judged.readings.iter().map(move |r| (look.side, r)))
        .collect();
    facts.sort_by_key(|(_, r)| std::cmp::Reverse((r.level >= Level::Over, r.ratio)));
    facts.truncate(FACTS);
    Station {
        place,
        state: worst.unwrap_or(State::Unknown),
        facts: facts
            .into_iter()
            .map(|(side, r)| Shown {
                side,
                col: r.col.to_string(),
                value: r.value,
                limit: (r.level >= Level::Over).then_some(r.limit),
            })
            .collect(),
    }
}

// ---- the whole period --------------------------------------------------------------

/// A finding on its way.
#[derive(Debug, Clone)]
struct Item {
    f: Finding,
    /// Something else explains it: it stands after that.
    explained: bool,
}

/// What degraded in the period, first what goes on now, then what its own
/// figures show most directly.
pub fn findings(given: &Given) -> Vec<Finding> {
    let told = half::Told::of(given);
    let mut items = told.items();
    net_sides(&mut items, &told);
    queues(&mut items, &told);
    explain(&mut items, &told);

    let ratio = |f: &Finding| {
        let passed = f.facts.iter().filter_map(|s| Some((s.value, s.limit?)));
        let of = passed.map(|(v, l)| match l {
            0 => i64::MAX,
            l if v < l => l.saturating_mul(1000) / v.max(1),
            l => v.saturating_mul(1000) / l,
        });
        of.max().unwrap_or(0)
    };
    items.sort_by_key(|Item { f, explained }| {
        let sure = match f.sure {
            Sure::Likely => 0,
            Sure::Early => 1,
            Sure::Possible => 2,
        };
        (
            f.ended.is_some(),
            *explained,
            sure,
            std::cmp::Reverse((ratio(f), f.began)),
        )
    });
    items.truncate(FINDINGS);
    items.into_iter().map(|item| item.f).collect()
}

/// One clock for both, with what it can be wrong by, and the time an effect
/// needs to show.
fn meet(a: &Finding, b: &Finding, told: &half::Told) -> bool {
    let two_clocks = (a.side == Side::Node) != (b.side == Side::Node);
    let error = if two_clocks { told.error_ms() } else { 0 };
    apart(a, b) <= error.saturating_add(SLACK_MS)
}

/// The time between two that do not overlap.
fn apart(a: &Finding, b: &Finding) -> u64 {
    let end = |f: &Finding| f.ended.unwrap_or(u64::MAX);
    let late = a.began.max(b.began);
    late.saturating_sub(end(a).min(end(b)))
}

fn wider(a: &mut Finding, b: &Finding) {
    a.began = a.began.min(b.began);
    a.ended = a.ended.zip(b.ended).map(|(a, b)| a.max(b));
}

/// Names a side only by errors of that side's own interface while the other
/// one is known to be fine.
fn net_sides(items: &mut Vec<Item>, told: &half::Told) {
    // The computer's own count stands in for the link's where that has none.
    let here = |f: &Finding| f.kind == Kind::Net && f.side == Side::Link;
    let double: Vec<bool> = items
        .iter()
        .map(|item| {
            item.f.kind == Kind::Net
                && item.f.side == Side::Desk
                && items
                    .iter()
                    .any(|o| here(&o.f) && meet(&o.f, &item.f, told))
        })
        .collect();
    let mut double = double.into_iter();
    items.retain(|_| !double.next().unwrap_or(false));

    let mut i = 0;
    while i < items.len() {
        if items[i].f.kind != Kind::Net {
            i += 1;
            continue;
        }
        let named = told.route(&items[i].f);
        let other = (i + 1..items.len()).find(|j| {
            let (a, b) = (&items[i].f, &items[*j].f);
            b.kind == Kind::Net
                && (a.side == Side::Node) != (b.side == Side::Node)
                && named
                && told.route(b)
                && meet(a, b, told)
        });
        if let Some(j) = other {
            let other = items.remove(j).f;
            let f = &mut items[i].f;
            wider(f, &other);
            f.facts.extend(other.facts);
            f.net = Some(NetSide::Both);
            f.sure = match (f.sure, other.sure) {
                (Sure::Early, _) | (_, Sure::Early) => Sure::Early,
                (Sure::Possible, _) | (_, Sure::Possible) => Sure::Possible,
                _ => Sure::Likely,
            };
            // Again: there may be more than one on the other side.
            continue;
        }
        let f = &mut items[i].f;
        if f.net != Some(NetSide::Both) {
            let there = f.side == Side::Node;
            let fine = match there {
                true => told.net_fine(Side::Link, f),
                false => told.net_fine(Side::Node, f),
            };
            f.net = Some(match (named, fine) {
                (true, Some(early)) => {
                    if early {
                        f.sure = Sure::Early;
                    }
                    if there {
                        NetSide::There
                    } else {
                        NetSide::Here
                    }
                }
                _ => {
                    f.sure = worse(f.sure, Sure::Possible);
                    NetSide::Unknown
                }
            });
        }
        i += 1;
    }
}

/// `Early` stays: it says why nothing more is known.
fn worse(sure: Sure, than: Sure) -> Sure {
    if sure == Sure::Early {
        sure
    } else {
        than
    }
}

/// Events that wait: behind a bad way they are a sign of it; with a good one
/// it is the reader or the server.
fn queues(items: &mut Vec<Item>, told: &half::Told) {
    let mut i = 0;
    while i < items.len() {
        if items[i].f.kind != Kind::Queue {
            i += 1;
            continue;
        }
        let queue = items[i].f.clone();
        let way = |f: &Finding| matches!(f.kind, Kind::Transport | Kind::LinkLost);
        let mostly = |f: &Finding| {
            let end = |f: &Finding| f.ended.unwrap_or(told.now()).max(f.began);
            let both =
                (end(f).min(end(&queue)) + SLACK_MS).saturating_sub(f.began.max(queue.began));
            both >= (end(&queue) - queue.began) / 2
        };
        let other_queue = |f: &Finding| {
            f.kind == Kind::Queue && (f.side == Side::Node) != (queue.side == Side::Node)
        };
        let at = |want: &dyn Fn(&Finding) -> bool| {
            let mut all = items.iter().enumerate().filter(|(j, _)| *j != i);
            all.find(|(_, o)| want(&o.f) && meet(&o.f, &queue, told))
                .map(|(j, _)| j)
        };
        if let Some(j) = at(&|f| way(f) && mostly(f)) {
            // One thing, told once, with the figures of both.
            let f = &mut items[j].f;
            f.facts.extend(queue.facts);
            if f.kind == Kind::Transport {
                add(&mut f.or, Kind::Queue);
                f.sure = if queue.sure == Sure::Early {
                    Sure::Early
                } else {
                    f.sure
                };
            }
            items.remove(i);
            continue;
        }
        let both_wait = at(&other_queue);
        let bad = told.way(&queue);
        if both_wait.is_some() || bad == Some(false) {
            // Both ends wait to send, or the round trip and the credit were
            // bad without having been an event of their own.
            let mut f = queue;
            f.kind = Kind::Transport;
            f.place = Place::Transport;
            f.net = Some(NetSide::Unknown);
            f.sure = worse(f.sure, Sure::Possible);
            add(&mut f.or, Kind::Queue);
            if let Some(j) = both_wait {
                let other = &items[j].f;
                wider(&mut f, other);
                f.facts.extend(other.facts.iter().cloned());
                f.sure = if other.sure == Sure::Early {
                    Sure::Early
                } else {
                    f.sure
                };
            } else {
                f.facts.extend(told.way_facts(&f));
            }
            items[i].f = f;
            if let Some(j) = both_wait {
                items.remove(j);
                i -= usize::from(j < i);
            }
        } else {
            let f = &mut items[i].f;
            let sure = match (bad, f.side) {
                // The way was fine: it is who reads, or who writes.
                (Some(true), Side::Node) => {
                    f.or.extend([Kind::Ui, Kind::Handler]);
                    f.sure
                }
                (_, Side::Node) => {
                    f.or.extend([Kind::Transport, Kind::Ui]);
                    worse(f.sure, Sure::Possible)
                }
                _ => {
                    f.or.push(Kind::Transport);
                    worse(f.sure, Sure::Possible)
                }
            };
            f.sure = sure;
        }
        i += 1;
    }
}

fn add(or: &mut Vec<Kind>, kind: Kind) {
    if !or.contains(&kind) {
        or.push(kind);
    }
}

/// What can be a sign of what else, `side` of the sign and of the cause.
fn causes(sign: &Finding, cause: &Finding) -> bool {
    use Kind::*;
    let same = sign.side == cause.side;
    match sign.kind {
        Handler => same && matches!(cause.kind, Cpu | Memory | DiskSlow | DiskFull),
        Ui => same && matches!(cause.kind, Cpu | Memory | DiskSlow),
        // Swapping is slow reading and writing.
        DiskSlow => same && cause.kind == Memory,
        Queue => {
            let own = matches!(cause.kind, Cpu | Memory) && (same || cause.side == Side::Desk);
            own || matches!(cause.kind, Ui | Transport | LinkLost | Net)
        }
        Transport => matches!(cause.kind, Net | Cpu | Memory),
        LinkLost => cause.kind == Net,
        _ => false,
    }
}

/// Signs of something else that was found name it and stand after it. All
/// causes stay.
fn explain(items: &mut [Item], told: &half::Told) {
    for i in 0..items.len() {
        let sign = &items[i].f;
        let found: Vec<(Kind, Option<NetSide>)> = items
            .iter()
            .filter(|o| causes(sign, &o.f) && meet(sign, &o.f, told))
            .map(|o| (o.f.kind, o.f.net))
            .collect();
        let restarted = sign.kind == Kind::LinkLost && told.restarted(sign);
        let no_cpu = |side| !told.known(side, "cpu_pm", sign);
        let blind = match sign.kind {
            Kind::Transport | Kind::LinkLost => no_cpu(Side::Node) || no_cpu(Side::Desk),
            Kind::Ui | Kind::Handler => no_cpu(sign.side),
            _ => false,
        };

        let item = &mut items[i];
        let guess = std::mem::take(&mut item.f.or);
        if restarted {
            item.f.or.push(Kind::Started);
        }
        for (kind, net) in &found {
            add(&mut item.f.or, *kind);
            if item.f.kind == Kind::Transport && *kind == Kind::Net {
                item.f.net = *net;
            }
        }
        if !found.is_empty() {
            item.explained = true;
            if item.f.kind != Kind::LinkLost {
                item.f.sure = worse(item.f.sure, Sure::Possible);
            }
        }
        if matches!(item.f.kind, Kind::Transport | Kind::LinkLost) {
            add(&mut item.f.or, Kind::Net);
        }
        if blind {
            add(&mut item.f.or, Kind::Cpu);
        }
        for kind in guess {
            add(&mut item.f.or, kind);
        }
        if item.f.kind == Kind::Transport {
            item.f.sure = worse(item.f.sure, Sure::Possible);
        }
    }
}

#[cfg(test)]
#[path = "diagnose/tests.rs"]
mod tests;
