//! What a node keeps of its own history, read while a screen asks for it
//! (ADR 0020, "On the way to Deck"): `deck.health.read` over P4, one page
//! after another on one thread per node, and never a page twice
//! ([`deck_health::history::Copy`] knows what is missing).
//!
//! A view asks and gets at once what is there ([`Fetch::ask`]); the thread
//! goes on for as long as views keep asking. What was fetched stays for the
//! next time, also while the node is not reached.

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use deck_health::engine::{lock, utc_ms};
use deck_health::history::{self, CALLS};
use deck_health::wire::{Ask, Page, Wait, DETAIL_MS};
use serde_json::{json, Value};

use super::show::{is_trouble, stale_after, Period, Told, LINES, MINUTE};
use super::{ask_again, is_old, is_unknown, note_old};
use crate::bridge::Cancel;
use crate::endpoint::Endpoint;
use crate::herdr::{self, HerdrError, How};
use crate::lanes;

/// A view asks every 5 s: without one for so long nobody looks.
const LEASE: Duration = Duration::from_secs(20);
/// The newest rows are asked for no more often than this: each page has the
/// durations of the last minute with it, and a second row costs little more.
const NEWS: Duration = Duration::from_millis(9_500);
/// No server is waited for longer than this at a time.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// After a call that failed, or an answer that brought nothing further.
const PAUSE: Duration = Duration::from_secs(5);
/// The newest rows, for how it is now, when the charts are made of steps.
const LIVE: u64 = 2 * MINUTE;
/// A page with the news: a few rows, the durations and perhaps the top.
const NEWS_MAX: usize = 6 * 1024;
/// So many events are looked at closely: who led when it was worst.
const CLOSELY: usize = 8;

/// What the rules go by, of the newest rows; the charts of a quarter of an hour
/// are made of them too.
const RULES: [&str; 18] = [
    "cpu_pm",
    "psi_cpu_pm",
    "load_c",
    "mem_avail_mib",
    "swap_in_bs",
    "swap_out_bs",
    "psi_mem_pm",
    "disk_lat_us",
    "disk_queue_c",
    "psi_io_pm",
    "disk_free_mib",
    "q_oldest_ms",
    "q_bytes",
    "write_blocked_ms",
    "calls_oldest_ms",
    "calls_open",
    "net_err",
    "net_drop",
];

fn rules() -> Vec<String> {
    RULES.map(String::from).into()
}

/// The columns of the steps: the charts', and what says whether the network's
/// side is known.
fn charts() -> Vec<String> {
    let node = LINES
        .iter()
        .filter(|(side, _)| *side == deck_health::view::Side::Node);
    let cols = node.map(|(_, col)| *col).chain(["net_err", "net_drop"]);
    cols.map(String::from).collect()
}

fn calls_only() -> Vec<String> {
    vec![CALLS.to_string()]
}

/// Durations weigh more than columns: they come in a few long pieces.
fn calls_step(period: &Period) -> u64 {
    let range = period.to - period.from;
    let steps = [5, 15, 60, 180, 360, 1440].map(|m| m * MINUTE);
    let fits = steps.into_iter().find(|step| range <= step * 8);
    fits.unwrap_or(1440 * MINUTE)
}

// ---- the node's clock --------------------------------------------------------------

/// What has to be added to the node's times, as one answer showed it: its
/// `now` was at some moment between asking and answering.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Clock {
    shift_ms: i64,
    error_ms: u64,
    at: Instant,
}

impl Clock {
    fn of(node_now: u64, answered: u64, took: Duration, at: Instant) -> Clock {
        let took = took.as_millis() as u64;
        let middle = answered.saturating_sub(took / 2);
        Clock {
            shift_ms: middle as i64 - node_now as i64,
            // (Both are cut to a millisecond.)
            error_ms: took / 2 + 1,
            at,
        }
    }

    /// Two clocks go apart by a second in some hours at worst.
    fn error_at(&self, now: Instant) -> u64 {
        let age = now.saturating_duration_since(self.at);
        self.error_ms + age.as_millis() as u64 / 10_000
    }

    /// The better one of the two; the new one if they do not agree: one of the
    /// clocks was set.
    fn or(self, new: Clock) -> Clock {
        let old = self.error_at(new.at);
        let apart = self.shift_ms.abs_diff(new.shift_ms);
        if apart > old + new.error_ms || new.error_ms <= old {
            return new;
        }
        self
    }
}

// ---- one node --------------------------------------------------------------------

#[derive(Debug, Default)]
struct State {
    copy: history::Copy,
    clock: Option<Clock>,
    /// The newest page came then.
    came: Option<Instant>,
    want: Option<Want>,
    /// The thread is there.
    running: bool,
    /// Goes up with each view that asks.
    round: u64,
    /// When the newest rows were last complete, for which range.
    news: Option<(Instant, u64)>,
    /// Events whose processes were asked for: a node may have none.
    closely: HashSet<String>,
}

/// What a screen is after.
struct Want {
    ticket: String,
    range: u64,
    until: Instant,
    cancel: Cancel,
}

impl std::fmt::Debug for Want {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Want({}, {} ms)", self.ticket, self.range)
    }
}

pub struct Fetch {
    at: Endpoint,
    state: Mutex<State>,
    changed: Condvar,
}

impl Fetch {
    pub fn new(at: &Endpoint) -> Arc<Fetch> {
        Arc::new(Fetch {
            at: at.clone(),
            state: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    /// A screen wants the last `range` ms, until [`Fetch::cancel`] with this
    /// ticket or until it has not asked for a while. Waits for nothing.
    pub fn ask(self: &Arc<Self>, ticket: &str, range: u64) {
        let mut state = lock(&self.state);
        state.round += 1;
        let going = state.want.take().filter(|w| !w.cancel.is_cancelled());
        state.want = Some(Want {
            ticket: ticket.to_string(),
            range,
            until: Instant::now() + LEASE,
            cancel: going.map(|w| w.cancel).unwrap_or_default(),
        });
        self.changed.notify_all();
        if state.running {
            return;
        }
        let me = self.clone();
        let thread = std::thread::Builder::new().name("deck-health-read".into());
        state.running = thread.spawn(move || me.work()).is_ok();
    }

    /// The screen that gave this ticket last is closed or shows something else.
    pub fn cancel(&self, ticket: &str) -> bool {
        let mut state = lock(&self.state);
        let Some(want) = state.want.take_if(|w| w.ticket == ticket) else {
            return false;
        };
        self.changed.notify_all();
        drop(state);
        want.cancel.cancel();
        true
    }

    pub fn stop(&self) {
        let want = lock(&self.state).want.take();
        self.changed.notify_all();
        if let Some(want) = want {
            want.cancel.cancel();
        }
    }

    /// `deck.health.detail`: until when, by Deck's clock.
    pub fn detail(&self, on: bool) -> Result<Option<u64>, HerdrError> {
        let params = json!({ "on": on });
        let reply = herdr::call(&self.at, "deck.health.detail", params)?;
        let until = reply["until"].as_u64();
        let clock = lock(&self.state).clock;
        let longest = utc_ms() + DETAIL_MS;
        Ok(until.filter(|_| on).map(|until| match clock {
            Some(clock) => until.saturating_add_signed(clock.shift_ms).min(longest),
            None => longest,
        }))
    }

    // ---- the thread ----------------------------------------------------------------

    fn work(&self) {
        let mut state = lock(&self.state);
        let mut last: Option<Ask> = None;
        loop {
            let now = Instant::now();
            let Some(want) = state.want.as_ref().filter(|w| w.until > now) else {
                state.want = None;
                state.running = false;
                return;
            };
            let (until, cancel, round) = (want.until, want.cancel.clone(), state.round);
            // Nothing is dialled for it but what a talk to the node needs.
            let link = lanes::talk(&self.at.machine()).filter(|_| !is_old(&self.at));
            // (An answer that brings nothing further would be asked for without end.)
            let ask = link.and_then(|link| Some((link, state.next()?)));
            let Some((link, ask)) = ask else {
                last = None;
                state = self.wait(state, until, |s| s.round != round);
                continue;
            };
            if last.as_ref() == Some(&ask) {
                last = None;
                state = self.wait(state, now + PAUSE, |_| false);
                continue;
            }
            drop(state);
            let began = Instant::now();
            let params = serde_json::to_value(&ask).unwrap_or_default();
            let how = How {
                cancel: Some(&cancel),
                ..How::default()
            };
            let reply = herdr::call_with(&self.at, "deck.health.read", params, how);
            let took = began.elapsed();
            state = lock(&self.state);
            match reply.map(Reply::of) {
                Ok(Reply::Page(page)) => {
                    let clock = Clock::of(page.now, utc_ms(), took, Instant::now());
                    state.take(&ask, *page, clock);
                    last = Some(ask);
                }
                Ok(Reply::Wait(ms)) => {
                    let wait = Duration::from_millis(ms.max(100)).min(LONGEST_WAIT);
                    // (Another range is behind the same limit; only the end is not.)
                    state = self.wait(state, Instant::now() + wait, |_| false);
                }
                Err(err) if is_unknown(&err) => note_old(&self.at, &link),
                Err(HerdrError::Cancelled { .. }) => {}
                Ok(Reply::Nothing) | Err(_) => {
                    state = self.wait(state, Instant::now() + PAUSE, |_| false);
                }
            }
        }
    }

    /// Until then, or until `enough`, or until nobody wants anything.
    fn wait<'a>(
        &self,
        state: std::sync::MutexGuard<'a, State>,
        until: Instant,
        enough: impl Fn(&State) -> bool,
    ) -> std::sync::MutexGuard<'a, State> {
        let left = until.saturating_duration_since(Instant::now());
        let not_yet = |s: &mut State| s.want.is_some() && !enough(s);
        let waited = self.changed.wait_timeout_while(state, left, not_yet);
        waited.unwrap_or_else(std::sync::PoisonError::into_inner).0
    }

    // ---- what is there ---------------------------------------------------------------

    /// What is there of the period. `reached`: more may still come.
    pub fn told(&self, period: &Period, reached: bool) -> (Told, Option<u64>) {
        lock(&self.state).told(period, reached)
    }

    /// The server there was started anew: it may be another build.
    pub fn again(&self) {
        ask_again(&self.at);
        self.changed.notify_all();
    }
}

enum Reply {
    Page(Box<Page>),
    Wait(u64),
    /// Of a version nobody here can read.
    Nothing,
}

impl Reply {
    fn of(reply: Value) -> Reply {
        if let Some(ms) = reply.get("wait_ms").and_then(Value::as_u64) {
            return Reply::Wait(Wait { wait_ms: ms }.wait_ms);
        }
        match serde_json::from_value::<Page>(reply) {
            Ok(page) if page.v <= deck_health::HEALTH_V => Reply::Page(Box::new(page)),
            Ok(_) => Reply::Nothing,
            Err(err) => {
                tracing::warn!(%err, "a page of health nobody can read");
                Reply::Nothing
            }
        }
    }
}

impl State {
    fn shift(&self) -> i64 {
        self.clock.map_or(0, |clock| clock.shift_ms)
    }

    /// The node's own time now.
    fn there(&self) -> u64 {
        utc_ms().saturating_add_signed(-self.shift())
    }

    fn take(&mut self, ask: &Ask, page: Page, clock: Clock) {
        self.clock = Some(self.clock.map_or(clock, |old| old.or(clock)));
        self.came = Some(Instant::now());
        self.copy.take(ask, page);
    }

    /// The next page to ask for: how it is now, the charts, then the durations
    /// and who led in the last events. `None`: nothing is missing now.
    fn next(&mut self) -> Option<Ask> {
        let range = self.want.as_ref()?.range;
        let period = Period::of(range, utc_ms());
        let (from, to) = (period.on_clock(self.shift()), self.there());
        let newest = self.copy.newest();
        let detail = newest.is_some_and(|page| page.detail_until.is_some());
        let news = self.news.filter(|(_, of)| *of == range);
        if detail || news.is_none_or(|(at, _)| at.elapsed() >= NEWS) {
            let first = match period.is_raw() {
                true => from,
                false => to.saturating_sub(LIVE),
            };
            if let Some(mut ask) = self.copy.ask_for(first, to, 0, &rules()) {
                if ask.after.is_some() {
                    ask.max = NEWS_MAX;
                }
                return Some(ask);
            }
            self.news = Some((Instant::now(), range));
        }
        if !period.is_raw() {
            let ask = self.copy.ask_for(from, to, period.step, &charts());
            if ask.is_some() {
                return ask;
            }
        }
        let step = calls_step(&period);
        if let Some(ask) = self.copy.ask_for(from, to, step, &calls_only()) {
            return Some(ask);
        }
        let events = self.copy.events(from, to);
        let events = events.iter().rev().filter(|e| is_trouble(e.kind));
        let events: Vec<String> = events.take(CLOSELY).map(|e| e.id.clone()).collect();
        for id in events {
            if let Some(ask) = self.copy.ask_for_event(&id) {
                if self.closely.insert(id) {
                    return Some(ask);
                }
            }
        }
        // (Only those that can still be asked about.)
        if self.closely.len() > 1000 {
            self.closely.clear();
        }
        None
    }

    fn told(&self, period: &Period, reached: bool) -> (Told, Option<u64>) {
        let Some(page) = self.copy.newest() else {
            return (
                Told {
                    loading: reached,
                    ..Told::default()
                },
                None,
            );
        };
        let shift = self.shift();
        let (from, now) = (period.on_clock(shift), self.there());
        let every = page.every_ms;
        let (header, cols) = (rules(), charts());
        let first = match period.is_raw() {
            true => from,
            false => now.saturating_sub(LIVE),
        };
        let rows = self.copy.rows(first, u64::MAX, &header);
        let rows: Vec<_> = rows.into_iter().cloned().collect();
        let mut aggs = Vec::new();
        if !period.is_raw() {
            aggs = self.copy.aggs(from, now, period.step, &cols);
            for agg in &mut aggs {
                let place = |col: &String| cols.iter().position(|c| c == col);
                let cell = |col| *agg.v.get(place(col)?)?;
                agg.v = header.iter().map(cell).collect();
            }
        }
        // As it was when the newest page came; what came to it since is a gap
        // only when it is late.
        let (step, chart) = match period.is_raw() {
            true => (0, &header),
            false => (period.step, &cols),
        };
        let until = page.now.min(now).max(from);
        let all = self.copy.gaps(from, until, step, chart);
        let calls = calls_step(period);
        let more = self.copy.gaps(from, until, calls, &calls_only());
        let missing = |gaps: &[history::Gap]| gaps.iter().any(|gap| gap.loading);
        let loading = reached && (missing(&all) || missing(&more));
        // Nobody will bring what is missing of a node that is not reached.
        let known = all.iter().filter(|gap| !(gap.loading && reached));
        let mut gaps: Vec<[u64; 2]> = known.map(|gap| [gap.from, gap.to]).collect();
        let newest = rows.last().map(|row| row.at);
        let end = newest.unwrap_or(until);
        if now.saturating_sub(end) > stale_after(every) {
            gaps.push([end, now]);
        }
        let since = self.came.map(|at| at.elapsed().as_millis() as u64);
        let age = newest.zip(since);
        let age = age.map(|(at, since)| page.now.saturating_sub(at) + since);
        let pieces = self.copy.aggs(from, now, calls, &calls_only());
        let about = self.copy.about().cloned().unwrap_or_default();
        let told = Told {
            run: page.run.clone(),
            header,
            rows,
            aggs,
            events: self.copy.events(from, now).into_iter().cloned().collect(),
            top: self.copy.top().cloned(),
            calls: pieces.into_iter().flat_map(|agg| agg.calls).collect(),
            calls_now: page.calls.clone(),
            caps: about.caps,
            fixed: about.fixed,
            age_ms: age,
            every_ms: Some(every),
            gaps: joined(gaps),
            loading,
            shift_ms: shift,
            error_ms: self.clock.map_or(0, |c| c.error_at(Instant::now())),
            route: false,
        };
        let until = page.detail_until;
        (told, until.map(|at| at.saturating_add_signed(shift)))
    }
}

/// Those that touch are one.
fn joined(mut gaps: Vec<[u64; 2]>) -> Vec<[u64; 2]> {
    gaps.sort_unstable();
    let mut all: Vec<[u64; 2]> = Vec::new();
    for [from, to] in gaps {
        match all.last_mut() {
            Some(last) if from <= last[1] => last[1] = last[1].max(to),
            _ => all.push([from, to]),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_is_as_right_as_the_answer_was_quick() {
        let at = Instant::now();
        let ms = Duration::from_millis;
        // The node is an hour behind; the answer took 200 ms.
        let slow = Clock::of(1_000_000, 4_600_150, ms(200), at);
        assert_eq!((slow.shift_ms, slow.error_ms), (3_600_050, 101));
        let quick = Clock::of(1_010_000, 4_610_010, ms(20), at + ms(10_000));
        assert_eq!(slow.or(quick), quick);
        assert_eq!(quick.or(slow), quick);
        // Somebody has set it: a slow answer that says so counts.
        let set = Clock::of(9_000_000, 4_620_000, ms(900), at + ms(20_000));
        assert_eq!(quick.or(set), set);
        // An old one is worth less each hour.
        let hours = at + Duration::from_secs(3 * 3600);
        let later = Clock::of(1_000_000, 4_600_150, ms(900), hours);
        assert_eq!(quick.or(later), later);
    }

    #[test]
    fn durations_come_in_few_pieces() {
        for range in [
            15 * MINUTE,
            60 * MINUTE,
            24 * 60 * MINUTE,
            super::super::show::LONGEST,
        ] {
            let period = Period::of(range, 1_767_225_600_000);
            let pieces = range.div_ceil(calls_step(&period));
            assert!((1..=8).contains(&pieces), "{range}: {pieces}");
        }
    }
}
