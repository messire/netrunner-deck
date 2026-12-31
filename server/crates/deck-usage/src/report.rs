//! The sums Deck asks for. A day is read once and kept as sums by quarter of
//! an hour, so days of every zone come out of it without reading it again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::bots::{self, Out, Running, Why};
use crate::facts::Facts;
use crate::record::{Kind, Record, Who};
use crate::rest::{self, Light, Rests};
use crate::store::{Status, Store};
use crate::whose::{self, Gap};
use crate::wire::{
    Bot, BotAsk, BotRow, By, Call, Calls, CallsAsk, Cell, Coverage, Detail, DetailAsk, Group,
    Groups, Other, Overhead, Report, ReportAsk, Row, Share, Slice, Sort, Unlisted, Where,
    CALLS_MOST, DETAIL_MOST, HEADER, MAX_BUCKETS, MAX_GROUPS, UNKNOWN, VERSION,
};
use crate::{day_of, stage, DAY_MS, QUARTER_MS};

/// The longest report.
pub const REPLY_MAX: usize = 48 * 1024;
/// The longest period.
const PERIOD_MAX: u64 = 800 * DAY_MS;

/// `in, out, cr, cw, ms, est, paid`: the classes that can be missing.
const CLASSES: usize = 7;
const MS: usize = 4;
const EST: usize = 5;

/// One sum. Money is in billionths here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    sum: [u64; CLASSES],
    /// Records whose figure is known, and calls that lack it.
    known: [u32; CLASSES],
    missing: [u32; CLASSES],
    /// Something is there that is not known, a call or a rest.
    unknown: [bool; CLASSES],
    calls: u64,
    more: u64,
    rest: [u64; 3],
}

impl Tally {
    pub(crate) fn of(r: &Record, is_rest: bool) -> Tally {
        let est = r.estimate(!is_rest);
        let values = [
            r.input,
            r.out,
            r.cr,
            r.cw,
            r.ms,
            est,
            r.paid.map(|p| p * 1000),
        ];
        let tokens = r.figures().tokens();
        let mut t = Tally::default();
        for (i, v) in values.into_iter().enumerate() {
            t.sum[i] = v.unwrap_or(0);
            t.known[i] = u32::from(v.is_some());
            t.unknown[i] = v.is_none();
            // (Its time is on the rest of its run.)
            let elsewhere = i == MS && r.inc.iter().any(|i| i == crate::record::TIME_ON_REST);
            // A rest lacks its time and its price like a call; a record with
            // only the time of a run lacks nothing.
            let counts = !is_rest || (tokens > 0 && (i == MS || i == EST));
            t.missing[i] = u32::from(v.is_none() && counts && !elsewhere);
        }
        if is_rest {
            // Calls nobody listed.
            t.more = u64::from(tokens > 0);
            t.rest = [tokens, r.ms.unwrap_or(0), est.unwrap_or(0)];
        } else {
            t.calls = 1;
        }
        t
    }

    pub fn add(&mut self, o: &Tally) {
        for i in 0..CLASSES {
            self.sum[i] += o.sum[i];
            self.known[i] += o.known[i];
            self.missing[i] += o.missing[i];
            self.unknown[i] |= o.unknown[i];
        }
        self.calls += o.calls;
        self.more += o.more;
        for (a, b) in self.rest.iter_mut().zip(o.rest) {
            *a += b;
        }
    }

    fn tokens(&self) -> u64 {
        self.sum[..4].iter().sum()
    }

    fn by(&self, sort: Sort) -> u64 {
        match sort {
            Sort::Tokens => self.tokens(),
            Sort::Est => self.sum[EST],
            Sort::Calls => self.calls,
            Sort::Ms => self.sum[MS],
        }
    }

    /// In the order of [`HEADER`].
    pub fn cell(&self) -> Cell {
        let v = |i: usize| {
            let n = self.sum[i];
            let n = if i >= EST { (n + 500) / 1000 } else { n };
            (self.known[i] > 0 || !self.unknown[i]).then_some(n)
        };
        let m = |i: usize| Some(u64::from(self.missing[i]));
        [
            v(0),
            v(1),
            v(2),
            v(3),
            Some(self.calls),
            v(MS),
            v(EST),
            v(6),
            m(0),
            m(1),
            m(2),
            m(3),
            m(MS),
            m(EST),
            m(6),
            Some(self.more),
            Some(self.rest[0]),
            Some(self.rest[1]),
            Some((self.rest[2] + 500) / 1000),
        ]
    }
}

/// The parts of one whole: their money is rounded so that they still add up
/// to the whole's.
fn cells<'a>(parts: impl Iterator<Item = &'a Tally>) -> Vec<Cell> {
    let mut all = Tally::default();
    let part = |t: &Tally| {
        let before = all.cell();
        all.add(t);
        let (now, mut cell) = (all.cell(), t.cell());
        for (i, name) in HEADER.iter().enumerate() {
            if let ("est" | "paid" | "rest_est", Some(n)) = (*name, &mut cell[i]) {
                *n = now[i].unwrap_or(0) - before[i].unwrap_or(0);
            }
        }
        cell
    };
    parts.map(part).collect()
}

/// What the slices tell apart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Dims {
    acct: Option<String>,
    prov: Option<String>,
    model: Option<String>,
    cons: Option<String>,
    src: Option<String>,
    stage: Option<String>,
    mark: Option<String>,
}

fn dims(r: &Record) -> Dims {
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
    Dims {
        acct: r.who.acct.clone(),
        prov: some(&r.prov),
        model: some(&r.model),
        cons: r.who.cons.clone(),
        src: r.who.src.clone(),
        stage: r.who.stage.clone(),
        mark: r.mark.clone(),
    }
}

#[derive(Debug, Default)]
struct Day {
    /// What the files were like: with another line it is read again.
    from: [(u64, usize); 3],
    sums: HashMap<(u64, usize), Tally>,
    light: Vec<Light>,
    /// Everything that is no call.
    notes: Vec<Record>,
    incomplete: Vec<u64>,
    /// What lacks its consumer, task or stage.
    gaps: Vec<Gap>,
    first: Option<u64>,
    bad: u64,
}

/// What the node calls things; looked up when asked and never kept.
pub trait Names {
    fn account(&self, uuid: &str) -> Option<String>;
    /// Its title and the name of its folder.
    fn session(&self, id: &str) -> (Option<String>, Option<String>);
    fn construct(&self, bot: &str) -> Option<String>;
    /// The title of one of its tasks.
    fn bot_task(&self, bot: &str, key: &str) -> Option<String>;
}

pub type Failure = (&'static str, String);

fn refuse<T>(why: &str) -> Result<T, Failure> {
    Err(("invalid_params", why.to_string()))
}

#[derive(Debug, Default)]
pub struct Reports {
    days: HashMap<String, Day>,
    /// The dimensions there have been, by number.
    dims: Vec<Dims>,
    numbers: HashMap<Dims, usize>,
}

fn days_between(from: u64, to: u64) -> impl Iterator<Item = String> {
    (from / DAY_MS..=to.saturating_sub(1).max(from) / DAY_MS).map(|d| day_of(d * DAY_MS))
}

/// Everything of `day`, each call once: a part of it may stand with the day
/// before or after.
fn merged(store: &Store, facts: &Facts, day: &str, raw: &mut Raw) -> (Vec<Record>, u64) {
    let noon = crate::ms_of(&format!("{day}T12:00:00Z")).unwrap_or(0);
    let mut all: HashMap<String, Record> = HashMap::new();
    let mut bad = 0;
    for near in [noon.saturating_sub(DAY_MS), noon, noon + DAY_MS].map(day_of) {
        let (records, broken) = raw
            .entry(near.clone())
            .or_insert_with(|| store.day(&near))
            .clone();
        bad += if near == day { broken } else { 0 };
        let own = facts.calls.get(&near).into_iter().flatten().cloned();
        for r in records.into_iter().chain(own) {
            let one = match all.remove(&r.id) {
                Some(old) => old.merge(r),
                None => r,
            };
            all.insert(one.id.clone(), one);
        }
    }
    raw.retain(|d, _| d.as_str() >= day);
    let mut here: Vec<Record> = all.into_values().filter(|r| day_of(r.at) == day).collect();
    here.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    (here, bad)
}

/// The consumer of a bot: this and its id.
const CONSTRUCT: &str = "construct/";

type Raw = BTreeMap<String, (Vec<Record>, u64)>;

/// When, and whose, there were calls that no record tells of.
type Unseen = (u64, Who);

struct Period {
    from: u64,
    to: u64,
}

impl Period {
    fn has(&self, at: u64) -> bool {
        (self.from..self.to).contains(&at)
    }
}

fn period(from: u64, to: u64) -> Result<Period, Failure> {
    if from >= to || to - from > PERIOD_MAX {
        return refuse("a period begins before it ends and is at most 800 days long");
    }
    if !from.is_multiple_of(QUARTER_MS) || !to.is_multiple_of(QUARTER_MS) {
        return refuse("times are full quarters of an hour");
    }
    Ok(Period { from, to })
}

impl Reports {
    fn number(&mut self, d: Dims) -> usize {
        if let Some(n) = self.numbers.get(&d) {
            return *n;
        }
        self.dims.push(d.clone());
        self.numbers.insert(d, self.dims.len() - 1);
        self.dims.len() - 1
    }

    fn load(&mut self, store: &Store, facts: &Facts, from: u64, to: u64) {
        let mut raw = Raw::new();
        for day in days_between(from, to) {
            let noon = crate::ms_of(&format!("{day}T12:00:00Z")).unwrap_or(0);
            let is = [noon.saturating_sub(DAY_MS), noon, noon + DAY_MS]
                .map(day_of)
                .map(|d| (store.day_len(&d), facts.calls.get(&d).map_or(0, Vec::len)));
            if self.days.get(&day).is_some_and(|d| d.from == is) {
                continue;
            }
            let (records, bad) = merged(store, facts, &day, &mut raw);
            let mut d = Day {
                from: is,
                bad,
                ..Default::default()
            };
            for r in records {
                if r.k != Kind::Call {
                    d.notes.push(r);
                    continue;
                }
                d.first.get_or_insert(r.at);
                if !r.incomplete().is_empty() {
                    d.incomplete.push(r.at);
                }
                d.gaps.extend(whose::gap(&r, false));
                let n = self.number(dims(&r));
                let sum = d.sums.entry((r.at / QUARTER_MS, n)).or_default();
                sum.add(&Tally::of(&r, false));
                if let Some(of) = r.sess.clone().or(r.run.clone()) {
                    d.light.push(Light {
                        of,
                        figures: r.figures(),
                        model: r.model,
                        at: r.at,
                        end: r.end,
                    });
                }
            }
            self.days.insert(day, d);
        }
    }

    /// What the processes of the period spent beyond their calls, and what
    /// old conversations did.
    fn rests(&mut self, store: &Store, facts: &Facts, p: &Period) -> (Rests, Vec<Record>) {
        let ends = |key: &str| facts.totals.get(key).and_then(|t| Some(t.last()?.at));
        let procs: Vec<_> = facts
            .procs
            .values()
            .filter(|c| c.at < p.to)
            .filter(|c| match ends(&c.key) {
                Some(end) if end >= p.from => true,
                // Its calls after the last total, or without one, are looked
                // for near the period only.
                _ => {
                    let over = facts.next_start(c).unwrap_or(c.at + 2 * DAY_MS);
                    over >= p.from
                }
            })
            .collect();
        // Each says all that was spent so far: the newest of a conversation.
        let mut newest: HashMap<String, Record> = HashMap::new();
        let told = days_between(p.from, p.to)
            .filter_map(|d| self.days.get(&d))
            .flat_map(|d| &d.notes)
            .filter(|r| r.k == Kind::Cost && p.has(r.at));
        for r in told {
            let sess = r.sess.clone().unwrap_or_default();
            if facts.has_process(&sess) {
                continue;
            }
            let r = match newest.remove(&sess) {
                Some(other) => other.merge(r.clone()),
                None => r.clone(),
            };
            newest.insert(sess, r);
        }
        let costs: Vec<Record> = newest.into_values().collect();
        // Their calls may lie before the period, or just after it.
        let begins = procs
            .iter()
            .filter(|c| ends(&c.key).is_some())
            .map(|c| c.at);
        let costs_begin = costs.iter().filter_map(|c| c.from);
        let since = begins
            .chain(costs_begin)
            .min()
            .unwrap_or(p.from)
            .min(p.from);
        let until = procs.iter().filter_map(|c| ends(&c.key)).max().unwrap_or(0);
        self.load(store, facts, since, until.max(p.to));
        let of: BTreeSet<&str> = procs
            .iter()
            .map(|c| c.sess.as_deref().unwrap_or(&c.key))
            .chain(costs.iter().filter_map(|c| c.sess.as_deref()))
            .collect();
        let mut light: HashMap<&str, Vec<&Light>> = HashMap::new();
        for day in days_between(since, until.max(p.to)) {
            for l in self.days.get(&day).into_iter().flat_map(|d| &d.light) {
                if of.contains(l.of.as_str()) {
                    light.entry(&l.of).or_default().push(l);
                }
            }
        }
        let calls = |of: &str| light.get(of).map_or(&[][..], |l| &l[..]);
        let mut rests = Rests::default();
        for c in procs {
            let of = c.sess.as_deref().unwrap_or(&c.key);
            rest::of(facts, c, calls(of), &mut rests);
        }
        rests.sure.retain(|r| p.has(r.at));
        rests.unsettled.retain(|r| p.has(r.at));
        rests.none.retain(|at| p.has(*at));
        rests.more.retain(|(at, ..)| p.has(*at));
        let gaps = costs
            .iter()
            .flat_map(|c| rest::gap(c, calls(c.sess.as_deref().unwrap_or(""))))
            .collect();
        (rests, gaps)
    }

    pub fn report(
        &mut self,
        store: &Store,
        facts: &Facts,
        ask: &ReportAsk,
        names: &dyn Names,
        now: u64,
    ) -> Result<Report, Failure> {
        let edges = &ask.edges;
        if edges.len() < 2 || edges.len() > MAX_BUCKETS + 1 || !edges.is_sorted_by(|a, b| a < b) {
            return refuse("edges are 2 to 94 rising times");
        }
        let p = period(edges[0], edges[edges.len() - 1])?;
        if edges.iter().any(|e| !e.is_multiple_of(QUARTER_MS)) {
            return refuse("times are full quarters of an hour");
        }
        self.load(store, facts, p.from, p.to);
        let (rests, gaps) = self.rests(store, facts, &p);

        // By time and dimensions, the rests among them.
        let mut parts: Vec<(u64, usize, Tally)> = Vec::new();
        for day in days_between(p.from, p.to) {
            let sums = self.days.get(&day).into_iter().flat_map(|d| &d.sums);
            for ((quarter, n), t) in sums {
                parts.push((quarter * QUARTER_MS, *n, *t));
            }
        }
        for r in &rests.sure {
            let n = self.number(dims(r));
            parts.push((r.at, n, Tally::of(r, true)));
        }
        for (at, prov, who) in &rests.more {
            let mut r = Record::new(Kind::Call, String::new(), *at);
            r.who = who.clone();
            r.prov = prov.clone();
            let t = Tally {
                more: 1,
                ..Default::default()
            };
            // To the group its rest is in, whichever model that has.
            let near = rests.sure.iter().find(|s| s.at == *at && s.who == *who);
            r.model = near.map(|s| s.model.clone()).unwrap_or_default();
            r.mark = None;
            let n = self.number(dims(&r));
            parts.push((*at, n, t));
        }

        let mut total = Tally::default();
        let mut buckets = vec![Tally::default(); edges.len() - 1];
        let mut by_dims: HashMap<usize, Tally> = HashMap::new();
        for (at, n, t) in parts.iter().filter(|(at, ..)| p.has(*at)) {
            total.add(t);
            buckets[edges.partition_point(|e| e <= at) - 1].add(t);
            by_dims.entry(*n).or_default().add(t);
        }
        let mut overhead = (Tally::default(), Tally::default());
        for (n, t) in &by_dims {
            match self.dims[*n].stage.as_deref() {
                None => overhead.1.add(t),
                Some(stage::EXECUTION) => {}
                Some(_) => overhead.0.add(t),
            }
        }
        let status: Status = store.load("status.json");
        let sum = |all: &[Record]| {
            let mut t = Tally::default();
            all.iter().for_each(|r| t.add(&Tally::of(r, true)));
            (!all.is_empty()).then(|| t.cell())
        };
        let mut coverage = Coverage {
            from: self.first(store, facts),
            importing: status.importing,
            behind: status.behind,
            foreign: 0,
            unlisted: Unlisted::default(),
            rest: sum(&rests.sure),
            history_gap: sum(&gaps),
            unsettled: sum(&rests.unsettled),
            no_total: rests.none.len() as u64,
            undecided: status.undecided,
            incomplete: 0,
            bad_lines: facts.bad,
            attribution: None,
        };
        let mut lacks: Vec<Gap> = Vec::new();
        lacks.extend(rests.sure.iter().filter_map(|r| whose::gap(r, true)));
        for day in days_between(p.from, p.to) {
            let Some(d) = self.days.get(&day) else {
                continue;
            };
            coverage.bad_lines += d.bad;
            lacks.extend(d.gaps.iter().filter(|g| p.has(g.at)));
            coverage.incomplete += d.incomplete.iter().filter(|at| p.has(**at)).count() as u64;
            for r in d.notes.iter().filter(|r| p.has(r.at)) {
                match r.k {
                    Kind::Foreign => coverage.foreign += 1,
                    Kind::Compact => coverage.unlisted.compact += 1,
                    Kind::Request => coverage.unlisted.requests += 1,
                    Kind::Bad => coverage.bad_lines += 1,
                    Kind::Call | Kind::Cost => {}
                }
            }
        }
        let whole = Share {
            calls: total.calls,
            tokens: total.tokens(),
        };
        coverage.attribution = Some(whose::attribution(whole, &lacks, facts.began()));
        let mut report = Report {
            v: VERSION,
            store_id: store.id().to_string(),
            now,
            header: HEADER.map(str::to_string).to_vec(),
            coverage,
            total: total.cell(),
            overhead: Overhead {
                known: overhead.0.cell(),
                unknown: overhead.1.cell(),
            },
            buckets: buckets.iter().map(Tally::cell).collect(),
            groups: self.groups(&by_dims, &total, store.id(), names, MAX_GROUPS),
        };
        // Long names of many groups: rather fewer of them.
        for most in [20, 12, 6] {
            if serde_json::to_string(&report).map_or(0, |s| s.len()) <= REPLY_MAX {
                break;
            }
            report.groups = self.groups(&by_dims, &total, store.id(), names, most);
        }
        Ok(report)
    }

    fn first(&mut self, store: &Store, facts: &Facts) -> Option<u64> {
        let days = store.days();
        let of_runs = facts.calls.keys().next().cloned();
        let mut days: Vec<String> = days.into_iter().chain(of_runs).collect();
        days.sort();
        days.dedup();
        for day in days {
            let at = crate::ms_of(&format!("{day}T00:00:00Z"))?;
            self.load(store, facts, at, at + DAY_MS);
            if let Some(first) = self.days.get(&day).and_then(|d| d.first) {
                return Some(first);
            }
        }
        None
    }

    fn groups(
        &self,
        by_dims: &HashMap<usize, Tally>,
        total: &Tally,
        store_id: &str,
        names: &dyn Names,
        most: usize,
    ) -> Groups {
        let slice = |of: &dyn Fn(&Dims) -> Option<String>, marks: bool| {
            let mut all: BTreeMap<String, Tally> = BTreeMap::new();
            for (n, t) in by_dims {
                let key = of(&self.dims[*n]);
                if marks && key.is_none() {
                    continue;
                }
                all.entry(key.unwrap_or_else(|| UNKNOWN.into()))
                    .or_default()
                    .add(t);
            }
            let mut all: Vec<(String, Tally)> = all.into_iter().collect();
            // The unknown is never folded away.
            all.sort_by_key(|(k, t)| std::cmp::Reverse((k == UNKNOWN, t.tokens(), t.calls)));
            let rest = all.split_off(all.len().min(most));
            all.sort_by_key(|(_, t)| std::cmp::Reverse((t.tokens(), t.calls)));
            Slice {
                rows: all
                    .into_iter()
                    .map(|(key, t)| Group {
                        name: None,
                        cell: t.cell(),
                        key,
                    })
                    .collect(),
                other: (!rest.is_empty()).then(|| {
                    let mut sum = Tally::default();
                    rest.iter().for_each(|(_, t)| sum.add(t));
                    Other {
                        groups: rest.len() as u64,
                        cell: sum.cell(),
                    }
                }),
            }
        };
        let mut identities = slice(&|d| d.acct.clone(), false);
        for row in &mut identities.rows {
            row.name = names.account(&row.key);
        }
        let mut consumers = slice(&|d| d.cons.clone(), false);
        for row in &mut consumers.rows {
            let bot = row.key.strip_prefix(CONSTRUCT);
            row.name = bot.and_then(|b| names.construct(b));
        }
        Groups {
            nodes: Slice {
                rows: vec![Group {
                    key: store_id.to_string(),
                    name: None,
                    cell: total.cell(),
                }],
                other: None,
            },
            identities,
            providers: slice(&|d| d.prov.clone(), false),
            models: slice(&|d| d.model.clone(), false),
            consumers,
            sources: slice(&|d| d.src.clone(), false),
            stages: slice(&|d| d.stage.clone(), false),
            marks: slice(&|d| d.mark.clone(), true),
        }
    }

    /// Every record of the period that fits; `true`: a rest. And
    /// [`Rests::more`], whatever is asked for.
    fn records(
        &mut self,
        store: &Store,
        facts: &Facts,
        p: &Period,
        only: &Where,
    ) -> (Vec<(Record, bool)>, Vec<Unseen>) {
        self.load(store, facts, p.from, p.to);
        let (rests, _) = self.rests(store, facts, p);
        let mut raw = Raw::new();
        let mut all: Vec<(Record, bool)> = Vec::new();
        for day in days_between(p.from, p.to) {
            // (Nothing to read where the sums have nothing.)
            if self.days.get(&day).is_none_or(|d| d.sums.is_empty()) {
                continue;
            }
            let (records, _) = merged(store, facts, &day, &mut raw);
            let calls = records.into_iter().filter(|r| r.k == Kind::Call);
            all.extend(calls.map(|r| (r, false)));
        }
        all.extend(rests.sure.into_iter().map(|r| (r, true)));
        all.retain(|(r, _)| p.has(r.at) && fits(only, r));
        let more = rests.more.into_iter().filter(|(at, ..)| p.has(*at));
        (all, more.map(|(at, _, who)| (at, who)).collect())
    }

    /// What a bot's spend was for. `running`: its runs that go on.
    pub fn bot(
        &mut self,
        store: &Store,
        facts: &Facts,
        ask: &BotAsk,
        names: &dyn Names,
        running: &[Running],
        now: u64,
    ) -> Result<Bot, Failure> {
        let p = period(ask.from, ask.to)?;
        let bot = ask.bot.as_str();
        let consumer = Some(format!("{CONSTRUCT}{bot}"));
        let only = Where {
            consumer: consumer.clone(),
            ..Default::default()
        };
        let (records, more) = self.records(store, facts, &p, &only);
        // Its own word first; a call an older server wrote down has none.
        let by = |r: &Record| {
            let of_message = || facts.origin(r.msg.as_deref()?)?.who.by.clone();
            let of_process = || facts.procs.get(r.run.as_deref()?)?.who.by.clone();
            let own = r.who.by.clone();
            own.or_else(of_message).or_else(of_process)
        };
        let listed = records
            .iter()
            .map(|(r, is_rest)| (by(r), r.at, Tally::of(r, *is_rest)));
        let unlisted = more.into_iter().filter(|(_, who)| who.cons == consumer);
        let unlisted = unlisted.map(|(at, who)| {
            let t = Tally {
                more: 1,
                ..Default::default()
            };
            (who.by, at, t)
        });

        let (mut total, mut untied) = (Tally::default(), Tally::default());
        // What each run spent here, and since when.
        let mut spent: HashMap<String, (Tally, u64)> = HashMap::new();
        for (by, at, t) in listed.chain(unlisted) {
            total.add(&t);
            let run = by.as_deref().and_then(|b| b.strip_prefix(bot));
            let Some(run) = run.and_then(|r| r.strip_prefix('/')) else {
                untied.add(&t);
                continue;
            };
            let one = spent.entry(run.into()).or_insert((Tally::default(), at));
            one.0.add(&t);
            one.1 = one.1.min(at);
        }

        type Kind = (Option<Why>, bool, Out);
        let mut rows: BTreeMap<Kind, (u64, u64, Tally)> = BTreeMap::new();
        let mut count = |kind: Kind, at: u64, asked: bool| {
            if p.has(at) {
                let row = rows.entry(kind).or_default();
                row.0 += 1;
                row.1 += u64::from(asked);
            }
        };
        let running: HashMap<&str, &Running> = running
            .iter()
            .filter(|r| facts.bots.run(bot, &r.run).is_none())
            .map(|r| (r.run.as_str(), r))
            .collect();
        let kind = |run: &str| match (facts.bots.run(bot, run), running.get(run)) {
            (Some(r), _) => (r.why, r.again, r.out),
            (None, Some(r)) => (r.why, r.again, Out::Running),
            (None, None) => (None, false, Out::Unknown),
        };
        for r in facts.bots.runs(bot) {
            count(kind(&r.run), r.at, r.ask > 0);
        }
        for r in running.values() {
            count(kind(&r.run), r.at, r.asked);
        }
        for (run, (_, first)) in &spent {
            if kind(run).2 == Out::Unknown {
                count(kind(run), bots::began(run).unwrap_or(*first), true);
            }
        }
        for (run, (t, _)) in &spent {
            rows.entry(kind(run)).or_default().2.add(t);
        }

        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_by_key(|(_, (.., t))| std::cmp::Reverse((t.tokens(), t.calls)));
        let mut cells = cells(rows.iter().map(|(_, (.., t))| t).chain([&untied]));
        let untied = cells.pop().unwrap_or_default();
        let rows = rows.into_iter().zip(cells);
        let rows = rows.map(|(((why, again, out), (runs, asked, _)), cell)| BotRow {
            why,
            again,
            out,
            runs,
            asked,
            cell,
        });
        Ok(Bot {
            v: VERSION,
            store_id: store.id().to_string(),
            now,
            header: HEADER.map(str::to_string).to_vec(),
            bot: bot.to_string(),
            name: names.construct(bot),
            total: total.cell(),
            untied,
            rows: rows.collect(),
            looks: facts.bots.looks(bot, p.from, p.to),
            since: facts.bots.since(),
            results: facts.bots.results(bot, p.from, p.to),
            proofs: facts.bots.proofs(bot, p.from, p.to),
        })
    }

    pub fn detail(
        &mut self,
        store: &Store,
        facts: &Facts,
        ask: &DetailAsk,
        names: &dyn Names,
        now: u64,
    ) -> Result<Detail, Failure> {
        let p = period(ask.from, ask.to)?;
        let after = match ask.cursor.as_deref().map(|c| c.split_once(':')) {
            None => None,
            Some(Some((n, key))) if n.parse::<u64>().is_ok() => {
                Some((n.parse::<u64>().unwrap_or(0), key.to_string()))
            }
            Some(_) => return refuse("cursor is not one of ours"),
        };
        let mut all: BTreeMap<String, (Tally, u64, u64)> = BTreeMap::new();
        for (r, is_rest) in self.records(store, facts, &p, &ask.only).0 {
            let key = match ask.by {
                By::Task => r.who.task.clone(),
                By::Session => r.sess.clone(),
                // The conversation itself is no subagent.
                By::Agent => Some(r.agent.clone().unwrap_or_else(|| "main".into())),
                By::Stage => r.who.stage.clone(),
                By::Mark => match r.mark.clone() {
                    None => continue,
                    mark => mark,
                },
            };
            let one = all.entry(key.unwrap_or_else(|| UNKNOWN.into())).or_insert((
                Tally::default(),
                r.at,
                r.at,
            ));
            one.0.add(&Tally::of(&r, is_rest));
            one.1 = one.1.min(r.at);
            one.2 = one.2.max(r.at);
        }
        let mut all: Vec<_> = all.into_iter().collect();
        all.sort_by_key(|(_, (t, ..))| std::cmp::Reverse(t.by(ask.sort)));
        if let Some((n, key)) = after {
            all.retain(|(k, (t, ..))| t.by(ask.sort) < n || (t.by(ask.sort) == n && *k > key));
        }
        let limit = ask.limit.unwrap_or(DETAIL_MOST).clamp(1, DETAIL_MOST);
        let more = all.len() > limit;
        all.truncate(limit);
        let next = all
            .last()
            .filter(|_| more)
            .map(|(k, (t, ..))| format!("{}:{k}", t.by(ask.sort)));
        let rows = all
            .into_iter()
            .map(|(key, (t, first, last))| {
                let session = match ask.by {
                    By::Session => Some(key.clone()),
                    // By the conversation its first message went to.
                    By::Task => facts.origin(&key).map(|o| o.sess.clone()),
                    _ => None,
                };
                let (title, project) = session.map_or((None, None), |s| names.session(&s));
                // `bot/<id>/<key>`; whatever a source calls its events, `/` too.
                let of_bot = key.strip_prefix("bot/").and_then(|k| k.split_once('/'));
                let of_bot = of_bot.filter(|_| ask.by == By::Task);
                let title = title.or_else(|| of_bot.and_then(|(b, k)| names.bot_task(b, k)));
                Row {
                    key,
                    title,
                    project,
                    first,
                    last,
                    cell: t.cell(),
                }
            })
            .collect();
        Ok(Detail {
            v: VERSION,
            store_id: store.id().to_string(),
            now,
            header: HEADER.map(str::to_string).to_vec(),
            by: ask.by,
            sort: ask.sort,
            rows,
            next,
        })
    }

    pub fn calls(
        &mut self,
        store: &Store,
        facts: &Facts,
        ask: &CallsAsk,
        now: u64,
    ) -> Result<Calls, Failure> {
        let p = period(ask.from, ask.to)?;
        let (mut all, _) = self.records(store, facts, &p, &ask.only);
        all.sort_by(|(a, _), (b, _)| (b.at, &b.id).cmp(&(a.at, &a.id)));
        if let Some(cursor) = ask.cursor.as_deref() {
            let parsed = cursor.split_once(':');
            let Some((at, id)) = parsed.and_then(|(at, id)| Some((at.parse::<u64>().ok()?, id)))
            else {
                return refuse("cursor is not one of ours");
            };
            all.retain(|(r, _)| (r.at, r.id.as_str()) < (at, id));
        }
        let limit = ask.limit.unwrap_or(CALLS_MOST).clamp(1, CALLS_MOST);
        let more = all.len() > limit;
        all.truncate(limit);
        let last = all.last().filter(|_| more);
        let next = last.map(|(r, _)| format!("{}:{}", r.at, r.id));
        Ok(Calls {
            v: VERSION,
            store_id: store.id().to_string(),
            now,
            rows: all.into_iter().map(|(r, rest)| call(r, rest)).collect(),
            next,
        })
    }
}

fn fits(only: &Where, r: &Record) -> bool {
    let is = |want: &Option<String>, have: Option<&str>| {
        want.as_deref()
            .is_none_or(|w| w == have.filter(|h| !h.is_empty()).unwrap_or(UNKNOWN))
    };
    is(&only.identity, r.who.acct.as_deref())
        && is(&only.provider, Some(&r.prov))
        && is(&only.model, Some(&r.model))
        && is(&only.consumer, r.who.cons.as_deref())
        && is(&only.source, r.who.src.as_deref())
        && is(&only.stage, r.who.stage.as_deref())
        && is(&only.mark, r.mark.as_deref())
        && is(&only.task, r.who.task.as_deref())
        && is(&only.session, r.sess.as_deref())
        && is(&only.agent, Some(r.agent.as_deref().unwrap_or("main")))
}

fn call(r: Record, rest: bool) -> Call {
    Call {
        est: r.estimate(!rest).map(|e| (e + 500) / 1000),
        inc: if rest { Vec::new() } else { r.incomplete() },
        rest,
        id: r.id,
        at: r.at,
        provider: r.prov,
        model: r.model,
        plan: r.plan,
        identity: r.who.acct,
        session: r.sess,
        agent: r.agent,
        task: r.who.task,
        consumer: r.who.cons,
        source: r.who.src,
        stage: r.who.stage,
        mark: r.mark,
        input: r.input,
        out: r.out,
        cr: r.cr,
        cw: r.cw,
        ms: r.ms,
        paid: r.paid,
    }
}
