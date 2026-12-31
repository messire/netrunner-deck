//! System Health on Deck's side (ADR 0020): its own computer, its window and
//! its links, and what the nodes keep, read when the screen is open.
//!
//! Here is what Deck measures of its calls and links; nothing in it dials,
//! waits for a disk or runs by itself. The engine (`health/engine.rs`) asks for
//! a row ([`link_cells`], [`window_cells`]), a minute ([`calls`]) and a beat
//! ([`pulse`]); `health/fetch.rs` reads what a node keeps, and `health/show.rs`
//! lays both sides beside each other for the window.
//!
//! * [`Timed`] is one call as `herdr.rs` goes through it. Its slot is free with
//!   the reply; what the bridge tells of it comes a moment later, to its
//!   [`Split`]. Whichever of the two is last takes the parts from each other
//!   and puts them into the server's [`Meter`].

#[path = "health/engine.rs"]
pub mod engine;
#[path = "health/fetch.rs"]
mod fetch;
#[path = "health/show.rs"]
mod show;

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

use deck_health::meter::{Meter, Open, Outcome};
use deck_health::wire::{group_of, Calls, Cell, Group, Part, Queue, LINK};
use serde_json::{json, Value};

use crate::bridge::flow::{Queues, Told, Waited, PRIOS};
use crate::bridge::{Link, TOLD_WITHIN};
use crate::endpoint::Endpoint;
use crate::herdr::{self, HerdrError};
use crate::lanes::{self, Lane, LaneNow};

/// Servers whose figures are kept; the one not used for longest goes first.
const SERVERS: usize = 64;
/// How often the engine wants a beat.
pub const BEAT: Duration = Duration::from_secs(15);
/// No answer to a beat after this.
const BEAT_TIMEOUT: Duration = Duration::from_secs(10);
/// What a beat told is not of now any more.
const OLD: Duration = Duration::from_secs(40);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn us(d: Duration) -> u64 {
    d.as_micros() as u64
}

fn cell(n: impl TryInto<i64>) -> Cell {
    Some(n.try_into().unwrap_or(i64::MAX))
}

// ---- servers ---------------------------------------------------------------------

/// What Deck measured of one server.
struct Server {
    meter: Arc<Meter>,
    pulse: Mutex<Pulse>,
    /// A beat is under way.
    beating: Mutex<()>,
    row: Mutex<Option<Base>>,
}

type Servers = HashMap<Endpoint, (Arc<Server>, Instant)>;

fn servers() -> MutexGuard<'static, Servers> {
    static ALL: OnceLock<Mutex<Servers>> = OnceLock::new();
    lock(ALL.get_or_init(Default::default))
}

fn server(at: &Endpoint) -> Arc<Server> {
    server_in(&mut servers(), at, Instant::now())
}

fn server_in(all: &mut Servers, at: &Endpoint, now: Instant) -> Arc<Server> {
    if let Some((server, used)) = all.get_mut(at) {
        *used = now;
        return server.clone();
    }
    if all.len() >= SERVERS {
        let oldest = all.iter().min_by_key(|(_, (_, used))| *used);
        if let Some(oldest) = oldest.map(|(at, _)| at.clone()) {
            all.remove(&oldest);
        }
    }
    let server = Arc::new(Server {
        meter: Arc::default(),
        pulse: Mutex::default(),
        beating: Mutex::default(),
        row: Mutex::default(),
    });
    all.insert(at.clone(), (server.clone(), now));
    server
}

/// Deck has nothing to do with that server any more.
pub fn forget(at: &Endpoint) {
    servers().remove(at);
}

/// The durations of Deck's calls to that server since the last time: the
/// engine's minute.
pub fn calls(at: &Endpoint) -> Vec<Calls> {
    server(at).meter.take()
}

/// Those of the minute that is not over.
pub fn calls_now(at: &Endpoint) -> Vec<Calls> {
    server(at).meter.look()
}

// ---- one call --------------------------------------------------------------------

/// One call from its beginning until its reply is read, by the thread that
/// makes it. It is open as long as this is.
pub struct Timed {
    meter: Arc<Meter>,
    _open: Open,
    group: Group,
    began: Instant,
    slot: Option<Duration>,
    dial: Option<Duration>,
    reply: Option<(Duration, Arc<Split>)>,
}

/// A call of `method` to `at` begins, and waits for its slot.
pub fn begin(at: &Endpoint, method: &str) -> Timed {
    let meter = server(at).meter.clone();
    let group = group_of(method);
    Timed {
        _open: meter.open(group),
        meter,
        group,
        began: Instant::now(),
        slot: None,
        dial: None,
        reply: None,
    }
}

impl Timed {
    /// It has a slot, and waits for the lane.
    pub fn has_slot(&mut self) {
        self.slot = Some(self.began.elapsed());
    }

    /// It has a channel, and says its request.
    pub fn has_lane(&mut self) {
        let slot = self.slot.unwrap_or_default();
        self.dial = Some(self.began.elapsed().saturating_sub(slot));
    }

    /// The reply's line is here whole. The bridge's part goes to what comes back.
    pub fn replied(&mut self) -> Arc<Split> {
        let way = self.began.elapsed();
        let split = Arc::new(Split::new(way));
        self.reply = Some((way, split.clone()));
        split
    }

    /// The call is over: with an answer its reply is read too.
    pub fn end(self, how: Outcome) -> Option<Arc<Split>> {
        let whole = self.began.elapsed();
        self.meter.ended(self.group, how, us(whole));
        let Some((way, split)) = self.reply else {
            // How far it came is known all the same.
            let slot = self.slot.unwrap_or(whole);
            let mut parts = vec![(Part::Slot, us(slot))];
            if self.slot.is_some() {
                let dial = self.dial.unwrap_or(whole.saturating_sub(slot));
                parts.push((Part::Dial, us(dial)));
            }
            self.meter.parts(self.group, &parts);
            return None;
        };
        split.read(Ours {
            meter: self.meter,
            group: self.group,
            slot: us(self.slot.unwrap_or_default()),
            dial: us(self.dial.unwrap_or_default()),
            parse: us(whole.saturating_sub(way)),
        });
        Some(split)
    }
}

/// What Deck measured of an answered call.
struct Ours {
    meter: Arc<Meter>,
    group: Group,
    slot: u64,
    dial: u64,
    parse: u64,
}

/// What the bridge tells of a call, after the request's own wait here. `None`:
/// it tells nothing.
type There = Option<(Waited, Told)>;

/// The two halves of an answered call; it waits for both.
pub struct Split {
    /// From the call's beginning to the end of the reply's line.
    way: u64,
    halves: Mutex<(Option<Ours>, Option<There>)>,
    told: Condvar,
}

impl Split {
    pub fn new(way: Duration) -> Split {
        Split {
            way: us(way),
            halves: Mutex::default(),
            told: Condvar::new(),
        }
    }

    #[cfg(test)]
    pub fn is_told(&self) -> bool {
        lock(&self.halves).1.is_some()
    }

    fn read(&self, ours: Ours) {
        let mut halves = lock(&self.halves);
        halves.0 = Some(ours);
        settle(self.way, &mut halves);
    }

    /// The bridge's half.
    pub fn told(&self, there: There) {
        let mut halves = lock(&self.halves);
        halves.1 = Some(there);
        settle(self.way, &mut halves);
        self.told.notify_all();
    }

    /// The bridge's half, waited for so long.
    fn there(&self, longest: Duration) -> There {
        let halves = lock(&self.halves);
        let waiting = |halves: &mut (_, Option<There>)| halves.1.is_none();
        let halves = self.told.wait_timeout_while(halves, longest, waiting);
        halves
            .unwrap_or_else(PoisonError::into_inner)
            .0
             .1
            .flatten()
    }
}

fn settle(way: u64, halves: &mut (Option<Ours>, Option<There>)) {
    let Some(there) = halves.1 else {
        return;
    };
    let Some(ours) = halves.0.take() else {
        return;
    };
    match there {
        Some((here, there)) => ours
            .meter
            .parts(ours.group, &parts(way, &ours, here, there)),
        None => ours.meter.unsplit(ours.group),
    }
}

/// The parts of one call. They never overlap and are never more than the whole:
/// each takes at most what those before it have left.
fn parts(way: u64, ours: &Ours, here: Waited, there: Told) -> [(Part, u64); 8] {
    let mut left = way;
    let mut take = |us: u64| {
        let us = us.min(left);
        left -= us;
        us
    };
    let slot = take(ours.slot);
    let dial = take(ours.dial);
    let send = take(us(here.out));
    let here = take(us(here.credit));
    let serve = take(there.serve_us);
    let out = take(there.out_us);
    let credit = here + take(there.credit_us);
    [
        (Part::Slot, slot),
        (Part::Dial, dial),
        (Part::Send, send),
        (Part::Serve, serve),
        (Part::Out, out),
        (Part::Credit, credit),
        (Part::Rest, left),
        (Part::Parse, ours.parse),
    ]
}

// ---- the pulse -------------------------------------------------------------------

#[derive(Default)]
struct Pulse {
    /// The newest beat that was over.
    last: Option<(Beat, Instant)>,
    /// The connection whose server does not know the pulse.
    old: Option<Weak<Link>>,
}

/// One beat of the pulse.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Beat {
    /// There and back, without what the server took. (From an older bridge,
    /// which does not tell that, with it.) `None`: no answer.
    pub rtt_us: Option<u64>,
    /// How much that differs from the beat before, if this had an answer.
    pub jitter_us: Option<u64>,
    /// Beats without an answer until now, one after the other.
    pub missed: u32,
    /// The `b` of the reply (`wire::Brief`) as it came. `None`: no answer, or an
    /// older server, which is sent `ping`.
    pub brief: Option<Value>,
}

/// One beat to `at` over `talk`. `None`: that lane is not up (nothing is
/// dialled for it), or a beat is still under way. It blocks for 10 s at most,
/// and a moment more for the bridge's times.
pub fn pulse(at: &Endpoint) -> Option<Beat> {
    let link = lanes::talk(&at.machine())?;
    beat(at, &link, BEAT_TIMEOUT)
}

fn beat(at: &Endpoint, link: &Arc<Link>, timeout: Duration) -> Option<Beat> {
    let server = server(at);
    let _one = match server.beating.try_lock() {
        Ok(one) => one,
        // One panicked. It guards nothing but the turn.
        Err(TryLockError::Poisoned(one)) => one.into_inner(),
        Err(TryLockError::WouldBlock) => return None,
    };
    let old = lock(&server.pulse)
        .old
        .as_ref()
        .is_some_and(|w| is(w, link));
    let (method, params) = match link.local().filter(|_| !old) {
        _ if old => ("ping", json!({})),
        Some(local) => ("deck.health.pulse", json!({ "iface": local })),
        None => ("deck.health.pulse", json!({})),
    };
    let (result, split) = herdr::call_over(link, at, method, params, timeout);
    // A refusal is an answer as well.
    let split = split.filter(|_| matches!(result, Ok(_) | Err(HerdrError::Api { .. })));
    let rtt_us = split.map(|split| {
        let there = split.there(TOLD_WITHIN);
        let served = there.map_or(0, |(_, told)| told.serve_us);
        split.way.saturating_sub(served)
    });
    let mut pulse = lock(&server.pulse);
    if !old && result.as_ref().is_err_and(is_unknown) {
        pulse.old = Some(Arc::downgrade(link));
    }
    let before = pulse.last.as_ref().map(|(beat, _)| beat);
    let beat = Beat {
        rtt_us,
        jitter_us: before
            .and_then(|b| b.rtt_us)
            .zip(rtt_us)
            .map(|(a, b)| a.abs_diff(b)),
        missed: match rtt_us {
            Some(_) => 0,
            None => before.map_or(0, |b| b.missed) + 1,
        },
        brief: result
            .ok()
            .and_then(|mut r| r.get_mut("b").map(Value::take)),
    };
    pulse.last = Some((beat.clone(), Instant::now()));
    Some(beat)
}

/// The newest beat of `at` that is over, and when that was.
fn last_beat(at: &Endpoint) -> Option<(Beat, Instant)> {
    lock(&server(at).pulse).last.clone()
}

/// The server at the other end of this connection has said that it does not
/// know `deck.health.*`: it is not asked again before the next one.
fn is_old(at: &Endpoint) -> bool {
    let Some(link) = lanes::talk(&at.machine()) else {
        return false;
    };
    let server = server(at);
    let pulse = lock(&server.pulse);
    pulse.old.as_ref().is_some_and(|w| is(w, &link))
}

/// It said so when it was asked for its history over `link`.
fn note_old(at: &Endpoint, link: &Arc<Link>) {
    lock(&server(at).pulse).old = Some(Arc::downgrade(link));
}

/// The server itself is there anew, perhaps as another build, while the link
/// to its machine has stayed.
fn ask_again(at: &Endpoint) {
    lock(&server(at).pulse).old = None;
}

fn is(weak: &Weak<Link>, link: &Arc<Link>) -> bool {
    std::ptr::eq(weak.as_ptr(), Arc::as_ptr(link))
}

/// The server is of a build without the pulse, or no deck-server at all.
fn is_unknown(err: &HerdrError) -> bool {
    matches!(err, HerdrError::Api { message, .. }
        if message.contains("unknown method") || message.contains("unknown variant"))
}

// ---- a row of `link` -------------------------------------------------------------

/// What the last row counted from.
struct Base {
    at: Instant,
    received: u64,
    sent: u64,
    links: Vec<(Weak<Link>, Queues)>,
    /// Bytes per second by priority, in and out of the outboxes, as of that row.
    rates: [(Cell, Cell); PRIOS],
}

/// One row of `wire::LINK` for the server `at`, in its order: rates are since
/// the last call, so only the engine asks, once per row. `net_*` and `b_*` are
/// the engine's own: `None` here.
pub fn link_cells(at: &Endpoint) -> Vec<Cell> {
    cells(at, &lanes::now(&at.machine()), Instant::now())
}

fn cells(at: &Endpoint, lanes: &[LaneNow], now: Instant) -> Vec<Cell> {
    let server = server(at);
    let queues: Vec<_> = links(lanes).map(|link| (link, link.queues())).collect();
    let (received, sent) = sum(lanes, |lane| (lane.received, lane.sent));
    let mut row = lock(&server.row);
    let base = row.take();
    let span = base.as_ref().map(|b| now.saturating_duration_since(b.at));
    let rate = |then: Option<u64>, now: u64| per_second(now.checked_sub(then?)?, span?);
    // A link that was not there at the last row has counted from 0 since.
    let since = |link: &Arc<Link>| {
        let links = &base.as_ref()?.links;
        let found = links.iter().find(|(weak, _)| is(weak, link));
        Some(found.map_or(Queues::default(), |(_, queues)| *queues))
    };
    let mut rates = [(Some(0), Some(0)); PRIOS];
    let mut blocked = Some(Duration::ZERO);
    for (link, all) in &queues {
        let then = since(link);
        for (i, (came, went)) in rates.iter_mut().enumerate() {
            let then = then.map(|then| then.prio[i]);
            *came = add(*came, rate(then.map(|t| t.bytes_in), all.prio[i].bytes_in));
            *went = add(
                *went,
                rate(then.map(|t| t.bytes_out), all.prio[i].bytes_out),
            );
        }
        blocked = blocked.zip(then).map(|(blocked, then)| {
            let stuck = |q: &Queues| q.credit + q.wrote;
            blocked + stuck(all).saturating_sub(stuck(&then))
        });
    }
    let up = !queues.is_empty();
    let waiting = || queues.iter().flat_map(|(_, all)| all.prio.iter());
    let open = server.meter.open_calls();
    let beat = lock(&server.pulse).last.clone();
    let beat = beat.filter(|(_, at)| now.saturating_duration_since(*at) < OLD);
    let beat = beat.map(|(beat, _)| beat).unwrap_or_default();
    let has_beat = beat != Beat::default();
    let there: Vec<_> = links(lanes)
        .filter_map(|link| link.there())
        .filter(|(_, age)| *age < OLD)
        .map(|(told, _)| told)
        .collect();
    let is_up = |which: Lane| {
        let lane = lanes.iter().find(|lane| lane.lane == which)?;
        Some(i64::from(lane.link.is_some()))
    };
    let row_of = |name: &&str| match *name {
        "talk_up" => is_up(Lane::Talk),
        "feed_up" => is_up(Lane::Feed),
        "connects" if !lanes.is_empty() => cell(
            lanes
                .iter()
                .map(|lane| u64::from(lane.connects))
                .sum::<u64>(),
        ),
        "rtt_us" => beat.rtt_us.and_then(cell),
        "jitter_us" => beat.jitter_us.and_then(cell),
        "beats_missed" if has_beat => cell(beat.missed),
        "out_bytes" if up => cell(waiting().map(|w| w.bytes as u64).sum::<u64>()),
        "out_flying" if up => cell(
            links(lanes)
                .map(|link| link.load().flying as u64)
                .sum::<u64>(),
        ),
        "out_oldest_ms" if up => cell(oldest(waiting().filter_map(|w| w.oldest))),
        "out_blocked_ms" if up => blocked.and_then(|b| cell(b.as_millis())),
        "there_bytes" if !there.is_empty() => cell(
            there
                .iter()
                .fold(0, |n: u64, t| n.saturating_add(t.queued_bytes)),
        ),
        "there_oldest_ms" => there.iter().map(|t| t.oldest_ms).max().and_then(cell),
        "rx_bs" if !lanes.is_empty() => rate(base.as_ref().map(|b| b.received), received),
        "tx_bs" if !lanes.is_empty() => rate(base.as_ref().map(|b| b.sent), sent),
        "calls_open" => cell(open.n),
        "calls_oldest_ms" => cell(open.oldest_ms),
        _ => None,
    };
    let cells = LINK.iter().map(row_of).collect();
    *row = Some(Base {
        at: now,
        received,
        sent,
        links: queues
            .iter()
            .map(|(link, all)| (Arc::downgrade(link), *all))
            .collect(),
        rates,
    });
    cells
}

fn links(lanes: &[LaneNow]) -> impl Iterator<Item = &Arc<Link>> {
    lanes.iter().filter_map(|lane| lane.link.as_ref())
}

fn sum(lanes: &[LaneNow], of: impl Fn(&LaneNow) -> (u64, u64)) -> (u64, u64) {
    let add = |(a, b): (u64, u64), (c, d)| (a + c, b + d);
    lanes.iter().map(of).fold((0, 0), add)
}

fn add(a: Cell, b: Cell) -> Cell {
    Some(a?.saturating_add(b?))
}

fn per_second(bytes: u64, span: Duration) -> Cell {
    let ms = u64::try_from(span.as_millis()).ok().filter(|ms| *ms > 0)?;
    cell(bytes.saturating_mul(1000) / ms)
}

fn oldest(ages: impl Iterator<Item = Duration>) -> u64 {
    ages.max().map_or(0, |age| age.as_millis() as u64)
}

/// Deck's outboxes to the machine of `at` now, all of its links together, by
/// priority. Empty when no lane is up. The rates are those of the last row.
pub fn queues(at: &Endpoint) -> Vec<Queue> {
    let lanes = lanes::now(&at.machine());
    let all: Vec<_> = links(&lanes).map(|link| link.queues()).collect();
    if all.is_empty() {
        return Vec::new();
    }
    let server = server(at);
    let rates = lock(&server.row).as_ref().map(|row| row.rates);
    let of = |prio: usize| {
        let waiting = || all.iter().map(|q| q.prio[prio]);
        Queue {
            prio: prio as u8,
            n: waiting().map(|w| w.channels as u32).sum(),
            bytes: waiting().map(|w| w.bytes as u64).sum(),
            oldest_ms: oldest(waiting().filter_map(|w| w.oldest)),
            in_bs: rates.and_then(|r| r[prio].0),
            out_bs: rates.and_then(|r| r[prio].1),
        }
    };
    (0..PRIOS).map(of).collect()
}

// ---- the window ------------------------------------------------------------------

/// The window tells its worst every 5 s, and so long it is true.
const WINDOW_TELLS: Duration = Duration::from_secs(5);

/// The worst the window told since the last row, and its last report.
#[derive(Default)]
struct Window {
    lag_ms: Cell,
    paint_ms: Cell,
    last: Option<([Cell; 2], Instant)>,
}

static WINDOW: Mutex<Window> = Mutex::new(Window {
    lag_ms: None,
    paint_ms: None,
    last: None,
});

impl Window {
    /// A hidden window's timers are slowed down: what it says is nothing.
    fn note(&mut self, lag_ms: Option<f64>, paint_ms: Option<f64>, hidden: bool, now: Instant) {
        if hidden {
            *self = Window::default();
            return;
        }
        let ms = |n: Option<f64>| Some(n.filter(|n| n.is_finite())?.max(0.0).round() as i64);
        let told = [ms(lag_ms), ms(paint_ms)];
        self.lag_ms = self.lag_ms.max(told[0]);
        self.paint_ms = self.paint_ms.max(told[1]);
        self.last = Some((told, now));
    }

    fn take(&mut self, now: Instant) -> [Cell; 2] {
        let since = [self.lag_ms.take(), self.paint_ms.take()];
        // Rows in detail come more often than reports.
        let holds = |at: &Instant| now.saturating_duration_since(*at) < WINDOW_TELLS;
        let last = self.last.as_ref().filter(|(_, at)| holds(at));
        let [lag, paint] = last.map_or([None; 2], |(told, _)| *told);
        [since[0].or(lag), since[1].or(paint)]
    }
}

/// The window says every few seconds how late its timer and its frames were at
/// worst since it said so last.
pub fn window(lag_ms: Option<f64>, paint_ms: Option<f64>, hidden: bool) {
    lock(&WINDOW).note(lag_ms, paint_ms, hidden, Instant::now());
}

/// `ui_lag_ms` and `ui_paint_ms` (`wire::DESK_OWN`) since the last row. `None`:
/// the window is hidden, or has said nothing for its 5 s.
pub fn window_cells() -> [Cell; 2] {
    lock(&WINDOW).take(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::flow::{Outbox, Terms};
    use crate::bridge::{fake, StartError, Traffic};
    use crate::herdr::{call, call_with, How};
    use deck_health::meter::OpenCalls;

    /// What is made late in a test, and nothing else in it takes so long.
    const LATE: Duration = Duration::from_millis(400);

    type Bridge = fn(Lane, Arc<Traffic>) -> Result<Arc<Link>, StartError>;

    /// A server on a machine of its own, whose lanes `bridge` brings up.
    fn at(name: &str, bridge: Bridge) -> Endpoint {
        let at = Endpoint::parse(&format!("dev@{name}.example.com:/{name}")).unwrap();
        lanes::pretend(&at.machine(), bridge);
        at
    }

    fn open_calls(at: &Endpoint) -> OpenCalls {
        server(at).meter.open_calls()
    }

    fn done(at: &Endpoint) {
        lanes::close(&at.machine());
        forget(at);
    }

    fn settles(what: impl Fn() -> bool) -> bool {
        let began = Instant::now();
        while !what() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        what()
    }

    fn find(at: &Endpoint, group: Group, part: Part) -> Option<Calls> {
        let mut all = calls_now(at).into_iter();
        all.find(|c| c.group == group && c.part == part)
    }

    /// The parts of the one call of `group`, once the bridge has told its own.
    fn split(at: &Endpoint, group: Group) -> HashMap<Part, Duration> {
        let settled = settles(|| find(at, group, Part::Rest).is_some());
        assert!(settled, "{:?}", calls_now(at));
        let all = calls_now(at).into_iter().filter(|c| c.group == group);
        all.map(|c| {
            assert_eq!(c.hist.n, 1, "{c:?}");
            (c.part, Duration::from_micros(c.hist.max_us))
        })
        .collect()
    }

    /// Those parts of the call that took as long as [`LATE`].
    fn late(at: &Endpoint, group: Group) -> Vec<Part> {
        let parts = split(at, group);
        let sum: Duration = parts
            .iter()
            .filter(|(p, _)| **p != Part::Whole)
            .map(|(_, d)| *d)
            .sum();
        let whole = parts[&Part::Whole];
        // (Each part is cut to a microsecond.)
        assert!(
            sum <= whole && whole - sum < Duration::from_millis(50),
            "{parts:?}"
        );
        let mut late: Vec<_> = parts
            .into_iter()
            .filter(|(_, d)| *d >= LATE)
            .map(|(p, _)| p)
            .collect();
        late.sort_unstable();
        late
    }

    #[test]
    fn waiting_for_a_slot_is_the_slots() {
        let at = at("slot", |_, traffic| Ok(fake::link(traffic)));
        let wait = json!({ "wait": LATE.as_millis() as u64 * 3 / 2 });
        let busy: Vec<_> = (0..2)
            .map(|_| {
                let (at, wait) = (at.clone(), wait.clone());
                std::thread::spawn(move || call(&at, "deck.agent.attach", wait).unwrap())
            })
            .collect();
        assert!(settles(|| fake::requests("/slot") == 2));
        assert_eq!(open_calls(&at).n, 2);
        call(&at, "deck.agent.replies", json!({})).unwrap();
        assert_eq!(late(&at, Group::History), [Part::Slot, Part::Whole]);
        busy.into_iter().for_each(|b| drop(b.join().unwrap()));
        done(&at);
    }

    #[test]
    fn waiting_for_the_lane_is_the_dialling() {
        let at = at("dial", |_, traffic| {
            std::thread::sleep(LATE);
            Ok(fake::link(traffic))
        });
        call(&at, "deck.agent.send", json!({})).unwrap();
        assert_eq!(late(&at, Group::Act), [Part::Dial, Part::Whole]);
        done(&at);
    }

    #[test]
    fn a_server_that_is_slow_is_serving() {
        let at = at("serve", |_, traffic| Ok(fake::link(traffic)));
        let wait = json!({ "wait": LATE.as_millis() as u64 });
        call(&at, "deck.agent.send", wait).unwrap();
        assert_eq!(late(&at, Group::Act), [Part::Serve, Part::Whole]);
        done(&at);
    }

    /// Nobody can say which way it was, and nobody does.
    #[test]
    fn a_delay_on_the_way_there_or_back_looks_the_same() {
        let there: Bridge = |_, t| Ok(fake::way_link(t, [LATE, Duration::ZERO], 0));
        let back: Bridge = |_, t| Ok(fake::way_link(t, [Duration::ZERO, LATE], 0));
        for (name, bridge) in [("there", there), ("back", back)] {
            let at = at(name, bridge);
            // (The lane is up before.)
            call(&at, "ping", json!({})).unwrap();
            call(&at, "deck.agent.send", json!({})).unwrap();
            assert_eq!(late(&at, Group::Act), [Part::Rest, Part::Whole], "{name}");
            done(&at);
        }
    }

    #[test]
    fn a_reply_that_waits_for_the_link_is_transport_and_no_queue() {
        // Eight windows, each a round trip; and a link that takes 1 MB/s.
        let far: Bridge = |_, t| Ok(fake::far_link(t, LATE / 8, 0));
        let slow: Bridge = |_, t| Ok(fake::slow_link(t, 1_000_000));
        for (name, bridge, bytes) in [("far", far, 400_000), ("narrow", slow, 700_000)] {
            let at = at(name, bridge);
            call(&at, "deck.transcript.page", json!({ "bytes": bytes })).unwrap();
            let late = late(&at, Group::Open);
            assert_eq!(late, [Part::Credit, Part::Whole], "{name}");
            done(&at);
        }
    }

    #[test]
    fn a_call_without_an_answer_is_open_and_then_counted() {
        let at = at("hangs", |_, traffic| Ok(fake::link(traffic)));
        let calling = {
            let at = at.clone();
            std::thread::spawn(move || {
                let how = How {
                    timeout: Some(LATE),
                    ..How::default()
                };
                call_with(&at, "deck.agent.send", json!({ "hang": true }), how)
            })
        };
        assert!(settles(|| open_calls(&at).oldest_ms > 100));
        assert!(find(&at, Group::Act, Part::Whole).is_none());
        calling.join().unwrap().unwrap_err();
        assert_eq!(open_calls(&at), OpenCalls::default());
        let whole = find(&at, Group::Act, Part::Whole).unwrap();
        assert_eq!((whole.hist.n, whole.timeouts, whole.unsplit), (1, 1, 0));
        assert!(whole.hist.max_us >= us(LATE));
        assert!(find(&at, Group::Act, Part::Rest).is_none());
        // One minute is over.
        assert!(!calls(&at).is_empty() && calls_now(&at).is_empty());
        done(&at);
    }

    #[test]
    fn a_call_that_was_refused_or_given_up_says_so() {
        let at = at("ends", |_, traffic| Ok(fake::link(traffic)));
        let gone = Endpoint::parse("dev@ends.example.com:/nothing").unwrap();
        call(&gone, "deck.agent.send", json!({})).unwrap_err();
        assert_eq!(find(&gone, Group::Act, Part::Whole).unwrap().errors, 1);
        let cancel = crate::bridge::Cancel::default();
        cancel.cancel();
        let how = How {
            cancel: Some(&cancel),
            ..How::default()
        };
        call_with(&at, "deck.agent.send", json!({}), how).unwrap_err();
        assert_eq!(find(&at, Group::Act, Part::Whole).unwrap().cancelled, 1);
        forget(&gone);
        done(&at);
    }

    #[test]
    fn an_older_bridge_and_the_machine_itself_tell_no_parts() {
        let at = at("unsplit", |_, traffic| Ok(fake::older_link(traffic)));
        let itself = at.machine_channel();
        for at in [&at, &itself] {
            call(at, "deck.agent.send", json!({ "bytes": 300_000 })).unwrap();
            let whole = || find(at, Group::Act, Part::Whole).unwrap();
            assert!(settles(|| whole().unsplit == 1));
            assert_eq!((whole().hist.n, whole().errors), (1, 0));
            assert_eq!(calls_now(at).len(), 1);
        }
        let beat = pulse(&at).unwrap();
        assert!(beat.rtt_us.is_some() && beat.brief.is_some());
        assert_eq!(link_cells(&at)[place("there_bytes")], None);
        forget(&itself);
        done(&at);
    }

    #[test]
    fn what_a_bridge_says_never_makes_a_call_longer_than_it_was() {
        let ours = Ours {
            meter: Arc::default(),
            group: Group::Act,
            slot: 10,
            dial: 0,
            parse: 7,
        };
        let here = Waited {
            out: Duration::from_micros(20),
            credit: Duration::from_micros(5),
        };
        let told = Told {
            serve_us: 50,
            out_us: 3,
            credit_us: 4,
            ..Told::default()
        };
        let of = |told| parts(100, &ours, here, told).map(|(_, us)| us);
        assert_eq!(of(told), [10, 0, 20, 50, 3, 9, 8, 7]);
        let wild = Told {
            serve_us: u64::MAX,
            out_us: u64::MAX,
            ..told
        };
        assert_eq!(of(wild), [10, 0, 20, 65, 0, 5, 0, 7]);
    }

    #[test]
    fn servers_do_not_pile_up() {
        let mut all = Servers::new();
        let began = Instant::now();
        let used = Endpoint::Local("/used".into());
        let of_used = server_in(&mut all, &used, began);
        for n in 1..SERVERS as u32 * 2 {
            let now = began + LATE * n;
            server_in(&mut all, &Endpoint::Local(format!("/{n}").into()), now);
            let again = server_in(&mut all, &used, now);
            assert!(Arc::ptr_eq(&of_used, &again));
        }
        assert_eq!(all.len(), SERVERS);
    }

    // ---- the pulse ------------------------------------------------------------

    fn place(name: &str) -> usize {
        LINK.iter().position(|n| *n == name).unwrap()
    }

    fn up(at: &Endpoint) -> Arc<Link> {
        call(at, "deck.agent.send", json!({})).unwrap();
        lanes::talk(&at.machine()).unwrap()
    }

    #[test]
    fn a_pulse_dials_nothing() {
        let never = Endpoint::parse("dev@never.example.com:/never").unwrap();
        assert_eq!(pulse(&never), None);
        assert!(lanes::now(&never.machine()).is_empty());
        let at = at("idle", |_, _| panic!("dialled"));
        assert_eq!(pulse(&at), None);
        let cells = link_cells(&at);
        assert_eq!(
            (cells[place("talk_up")], cells[place("feed_up")]),
            (Some(0), Some(0))
        );
        assert_eq!(cells[place("beats_missed")], None);
        done(&at);
    }

    #[test]
    fn a_pulse_gives_the_round_trip_and_the_brief() {
        let at = at("beats", |_, t| Ok(fake::placed_link(t)));
        up(&at);
        let first = pulse(&at).unwrap();
        assert_eq!((first.jitter_us, first.missed), (None, 0));
        // The server is told which address the bridge is at.
        assert_eq!(first.brief.unwrap()[1], "198.51.100.4");
        let second = pulse(&at).unwrap();
        let differs = first.rtt_us.unwrap().abs_diff(second.rtt_us.unwrap());
        assert_eq!(second.jitter_us, Some(differs));
        let cells = link_cells(&at);
        assert_eq!(cells[place("rtt_us")], second.rtt_us.and_then(cell));
        assert_eq!(cells[place("beats_missed")], Some(0));
        done(&at);
    }

    #[test]
    fn the_round_trip_has_both_ways_and_not_what_the_server_took() {
        let at = at("round", |_, t| Ok(fake::far_link(t, LATE / 2, 0)));
        up(&at);
        let rtt = pulse(&at).unwrap().rtt_us.unwrap();
        assert!(rtt >= us(LATE), "{rtt}");
        done(&at);
    }

    #[test]
    fn a_server_without_the_pulse_is_pinged_until_the_next_connection() {
        let at = at("older-node", |_, traffic| Ok(fake::link(traffic)));
        let link = up(&at);
        let count = || fake::requests("/older-node");
        let before = count();
        for _ in 0..3 {
            let beat = pulse(&at).unwrap();
            assert!(beat.rtt_us.is_some() && beat.brief.is_none() && beat.missed == 0);
        }
        // One for each beat; only the first was refused.
        assert_eq!(count() - before, 3);
        let refused = || find(&at, Group::Pulse, Part::Whole).unwrap().errors;
        assert_eq!(refused(), 1);
        link.kill();
        up(&at);
        pulse(&at).unwrap();
        assert_eq!(refused(), 2);
        done(&at);
    }

    #[test]
    fn beats_without_an_answer_are_counted_and_one_is_under_way_at_a_time() {
        let at = Endpoint::parse("dev@mute.example.com:/quiet-beats").unwrap();
        lanes::pretend(&at.machine(), |_, traffic| Ok(fake::link(traffic)));
        // (`/quiet…` answers nothing, so the lane comes up with another socket.)
        up(&Endpoint::parse("dev@mute.example.com:/mute").unwrap());
        let link = lanes::talk(&at.machine()).unwrap();
        let first = {
            let (at, link) = (at.clone(), link.clone());
            std::thread::spawn(move || beat(&at, &link, LATE))
        };
        assert!(settles(|| open_calls(&at).n == 1));
        assert_eq!(beat(&at, &link, LATE), None);
        assert_eq!(first.join().unwrap().unwrap().missed, 1);
        let second = beat(&at, &link, LATE / 8).unwrap();
        assert_eq!((second.rtt_us, second.missed), (None, 2));
        let cells = link_cells(&at);
        assert_eq!(
            (cells[place("rtt_us")], cells[place("beats_missed")]),
            (None, Some(2))
        );
        done(&at);
    }

    #[test]
    fn a_beat_that_panicked_does_not_end_the_pulse() {
        let at = at("panicked", |_, t| Ok(fake::placed_link(t)));
        up(&at);
        let its = server(&at);
        let panicked = std::thread::spawn(move || {
            let _one = its.beating.lock().unwrap();
            panic!("as a beat may");
        });
        assert!(panicked.join().is_err());
        assert!(pulse(&at).is_some_and(|beat| beat.rtt_us.is_some()));
        done(&at);
    }

    // ---- a row ------------------------------------------------------------------

    #[test]
    fn a_row_has_every_column_and_says_what_it_does_not_know() {
        let at = at("row", |_, traffic| Ok(fake::link(traffic)));
        let never = Endpoint::parse("dev@nowhere.example.com:/nowhere").unwrap();
        let none = link_cells(&never);
        let known: Vec<_> = (0..LINK.len())
            .filter(|i| none[*i].is_some())
            .map(|i| LINK[i])
            .collect();
        assert_eq!(known, ["calls_open", "calls_oldest_ms"]);
        forget(&never);

        let link = up(&at);
        assert!(settles(|| link.there().is_some()));
        let first = link_cells(&at);
        assert_eq!(first.len(), LINK.len());
        let of = |cells: &[Cell], name: &str| cells[place(name)];
        assert_eq!(
            (of(&first, "talk_up"), of(&first, "feed_up")),
            (Some(1), Some(0))
        );
        assert_eq!(
            (of(&first, "connects"), of(&first, "out_bytes")),
            (Some(1), Some(0))
        );
        // Nothing to count from yet.
        for name in [
            "rx_bs",
            "tx_bs",
            "out_blocked_ms",
            "rtt_us",
            "b_cpu_pm",
            "net_err",
        ] {
            assert_eq!(of(&first, name), None, "{name}");
        }
        assert!(queues(&at).iter().all(|q| q.in_bs.is_none()));
        call(
            &at,
            "deck.agent.send",
            json!({ "bytes": 100_000, "filler": "x".repeat(50_000) }),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let second = link_cells(&at);
        assert!(of(&second, "rx_bs") > of(&second, "tx_bs"));
        assert!(of(&second, "tx_bs") > Some(0) && of(&second, "out_blocked_ms").is_some());
        assert_eq!(of(&second, "there_bytes"), Some(0));
        let queues_now = queues(&at);
        assert_eq!(queues_now.len(), PRIOS);
        assert!(queues_now[1].in_bs > Some(0) && queues_now[4].in_bs == Some(0));

        link.kill();
        let third = link_cells(&at);
        assert_eq!(
            (of(&third, "talk_up"), of(&third, "out_bytes")),
            (Some(0), None)
        );
        assert!(queues(&at).is_empty());
        done(&at);
    }

    #[test]
    fn the_window_tells_its_worst_and_nothing_while_it_is_hidden() {
        let mut window = Window::default();
        let now = Instant::now();
        assert_eq!(window.take(now), [None, None]);
        window.note(Some(12.4), None, false, now);
        window.note(Some(80.6), Some(f64::NAN), false, now);
        window.note(Some(3.0), Some(-1.0), false, now);
        assert_eq!(window.take(now), [Some(81), Some(0)]);
        window.note(Some(80.0), Some(9.0), false, now);
        window.note(Some(1000.0), Some(1000.0), true, now);
        assert_eq!(window.take(now), [None, None]);
    }

    /// In detail there are five rows between two reports.
    #[test]
    fn what_the_window_told_holds_for_its_5_s_and_no_longer() {
        let mut window = Window::default();
        let began = Instant::now();
        let at = |ms| began + Duration::from_millis(ms);
        window.note(Some(900.0), None, false, at(0));
        for ms in (100..5000).step_by(1000) {
            assert_eq!(window.take(at(ms)), [Some(900), None], "{ms}");
        }
        // Rows of 5 s have it once: one jerk is not two.
        assert_eq!(window.take(at(5000)), [None, None]);
        window.note(Some(700.0), None, false, at(5100));
        window.note(Some(20.0), None, false, at(10_100));
        assert_eq!(window.take(at(10_200)), [Some(700), None]);
        assert_eq!(window.take(at(11_200)), [Some(20), None]);
        window.note(None, None, true, at(12_000));
        assert_eq!(window.take(at(12_100)), [None, None]);
    }

    /// What it costs to measure one call: `cargo test --release overhead -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn overhead_of_a_call() {
        const N: u32 = 200_000;
        let at = Endpoint::Local("/overhead".into());
        let told = (Waited::default(), Told::default());
        let began = Instant::now();
        for _ in 0..N {
            let mut timed = begin(&at, "deck.agent.send");
            timed.has_slot();
            timed.has_lane();
            let split = timed.replied();
            timed.end(Outcome::Answered);
            split.told(Some(told));
        }
        println!("{:?} for each call", began.elapsed() / N);
        let out = Outbox::default();
        let close = json!({ "c": 1, "close": true });
        for timed in [false, true, false, true] {
            let began = Instant::now();
            for _ in 0..N {
                let terms = Terms {
                    prio: 1,
                    window: None,
                    stream: false,
                };
                out.open(1, terms);
                out.push(1, b"reply\n");
                if timed {
                    out.finish_timed(1, &close, LATE);
                } else {
                    out.finish(1, &close);
                }
                assert!(out.next().is_some() && out.next().is_some());
            }
            println!(
                "{:?} for a reply's frames, timed: {timed}",
                began.elapsed() / N
            );
        }
        forget(&at);
    }
}
