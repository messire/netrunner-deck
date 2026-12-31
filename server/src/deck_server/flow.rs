//! What one side of a bridge still has to say (ADR 0017, "Two lanes"): the
//! frames of every channel in the order the other side needs them, and no
//! more of them on their way than the link can take back.
//!
//! Both ends use it, `deck-server bridge` for the replies and Deck for the
//! requests (`src-tauri/src/bridge.rs` includes this file). What a writer has
//! given to `ssh` cannot be overtaken any more, so an [`Outbox`] gives it at
//! most [`LANE`] bytes the other side has not confirmed (`credit`), the lowest
//! `prio` first. Bytes are those of the text in `d`, on both sides.
//!
//! It also knows how long what waited did so, and how much of that no channel
//! could send (ADR 0020): [`Waited`], [`Queues`], [`Told`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The longest text of one frame.
pub const FRAME: usize = 8 * 1024;
/// Bytes without credit, for a lane and a direction.
pub const LANE: usize = 64 * 1024;
/// The part of [`LANE`] only channels opened as `stream` may use.
pub const KEPT: usize = 16 * 1024;
/// Every so many frames the one that waited longest goes, whatever its `prio`.
const FAIR: u64 = 8;
/// The priorities there are.
pub const PRIOS: usize = 5;
/// The age of waiting bytes is known to so much, and for so many pieces of a
/// channel; what comes after counts with the last of them.
const GRAIN: Duration = Duration::from_millis(10);
const GRAINS: usize = 64;

/// What a channel was opened with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Terms {
    /// 0 (what cannot wait, needs no credit) to 4.
    pub prio: u8,
    /// Bytes without credit in each direction; `None`: the other side knows
    /// nothing of credit, so there is no limit.
    pub window: Option<usize>,
    /// A `deck.agent.node` or `deck.agent.chat`: read only as fast as it goes out.
    pub stream: bool,
}

impl Terms {
    fn limited(&self) -> bool {
        self.window.is_some() && self.prio > 0
    }
}

/// Bytes that come at one end and go at the other; the memory of what has
/// gone is given back.
#[derive(Default)]
struct Bytes {
    data: Vec<u8>,
    from: usize,
}

impl Bytes {
    fn rest(&self) -> &[u8] {
        &self.data[self.from..]
    }

    fn len(&self) -> usize {
        self.data.len() - self.from
    }

    fn skip(&mut self, n: usize) {
        self.from += n;
        if self.from == self.data.len() {
            *self = Bytes::default();
        } else if self.from >= LANE && self.from >= self.data.len() / 2 {
            self.data.drain(..self.from);
            self.data.shrink_to_fit();
            self.from = 0;
        }
    }

    /// Up to `max` bytes as text, cut between characters. `None`: nothing, or
    /// only the beginning of a character whose rest is to come (`ended`: it
    /// will not come).
    fn cut(&mut self, max: usize, ended: bool) -> Option<String> {
        let rest = self.rest();
        let part = &rest[..rest.len().min(max)];
        let (n, text) = match std::str::from_utf8(part) {
            Ok(text) => (part.len(), text.to_string()),
            Err(err) => {
                let good = err.valid_up_to();
                let n = match err.error_len() {
                    None if good > 0 => good,
                    None if !ended || part.len() < rest.len() => return None,
                    None => part.len(),
                    // Not text at all: only then a replacement character.
                    Some(bad) => good + bad,
                };
                (n, String::from_utf8_lossy(&part[..n]).into_owned())
            }
        };
        self.skip(n);
        (!text.is_empty()).then_some(text)
    }

    /// Is there a whole character?
    fn ready(&self, ended: bool) -> bool {
        let head = &self.rest()[..self.len().min(4)];
        match std::str::from_utf8(head) {
            Ok(text) => !text.is_empty(),
            Err(err) => ended || err.valid_up_to() > 0 || err.error_len().is_some(),
        }
    }
}

/// How long a channel's last bytes waited here.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Waited {
    /// Behind other channels.
    pub out: Duration,
    /// Nothing could go: the other side had not confirmed enough, or the link
    /// had not taken this channel's own frame before.
    pub credit: Duration,
}

/// What a bridge tells of a call in its closing frame:
/// `"t":[serve_us,out_us,credit_us,queued_bytes,oldest_ms]`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Told {
    pub serve_us: u64,
    pub out_us: u64,
    pub credit_us: u64,
    /// The bridge's whole outbox after this channel's last byte.
    pub queued_bytes: u64,
    pub oldest_ms: u64,
}

impl Told {
    fn to_json(self) -> Value {
        json!([
            self.serve_us,
            self.out_us,
            self.credit_us,
            self.queued_bytes,
            self.oldest_ms
        ])
    }

    /// `None`: a bridge of an older build tells nothing.
    pub fn of(frame: &Value) -> Option<Told> {
        let t = frame.get("t")?.as_array()?;
        let at = |i: usize| t.get(i).and_then(Value::as_u64);
        Some(Told {
            serve_us: at(0)?,
            out_us: at(1)?,
            credit_us: at(2)?,
            queued_bytes: at(3)?,
            oldest_ms: at(4)?,
        })
    }
}

/// The frame after the last byte.
struct Last {
    frame: Value,
    /// What the server took, when the frame is to tell the call's times.
    serve: Option<Duration>,
}

/// Where the clocks stood when a channel's newest bytes came.
#[derive(Clone, Copy)]
struct Mark {
    at: Instant,
    credit: Duration,
    wrote: Duration,
}

struct Queue {
    terms: Terms,
    bytes: Bytes,
    /// When those that wait came, and how many; oldest first.
    came: VecDeque<(Instant, usize)>,
    mark: Mark,
    /// The writer's time with this channel's frames.
    wrote: Duration,
    /// Of the newest bytes, once they are all sent.
    waited: Option<Waited>,
    /// Sent and not confirmed yet.
    flying: usize,
    /// Its place among those that wait: the smaller the longer.
    since: u64,
    /// Once there will be no more bytes.
    last: Option<Last>,
    ended: bool,
}

impl Queue {
    fn came(&mut self, n: usize, now: Instant) {
        if n == 0 {
            return;
        }
        let full = self.came.len() >= GRAINS;
        match self.came.back_mut() {
            Some((at, more)) if full || now.saturating_duration_since(*at) < GRAIN => *more += n,
            _ => self.came.push_back((now, n)),
        }
    }

    fn went(&mut self, mut n: usize) {
        while let Some((_, waits)) = self.came.front_mut() {
            if *waits > n {
                *waits -= n;
                return;
            }
            n -= *waits;
            self.came.pop_front();
        }
    }

    fn oldest(&self) -> Option<Instant> {
        self.came.front().map(|(at, _)| *at)
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    came: u64,
    went: u64,
    credit: Duration,
}

#[derive(Default)]
struct State {
    /// Opens, closes, errors and credit: small, first and not counted.
    control: VecDeque<String>,
    queues: BTreeMap<u64, Queue>,
    /// Sent without credit by all channels, and by those that are no streams.
    flying: usize,
    flying_plain: usize,
    frames: u64,
    turn: u64,
    closed: bool,
    counts: [Counts; PRIOS],
    /// How long bytes waited and nothing had room: until now, and since when
    /// they do again, with the priorities of those that wait.
    credit: Duration,
    stalled: Option<(Instant, [bool; PRIOS])>,
    /// The same of the writer in its frames; and the channel of this one.
    wrote: Duration,
    writing: Option<(Option<u64>, Instant)>,
}

fn since(then: Instant, now: Instant) -> Duration {
    now.saturating_duration_since(then)
}

impl State {
    fn credit_at(&self, now: Instant) -> Duration {
        self.credit
            + self
                .stalled
                .map_or(Duration::ZERO, |(at, _)| since(at, now))
    }

    /// The writer's time with frames of channel `c`, whose is `q`.
    fn wrote_at(&self, c: u64, q: &Queue, now: Instant) -> Duration {
        match self.writing {
            Some((Some(own), at)) if own == c => q.wrote + since(at, now),
            _ => q.wrote,
        }
    }

    fn mark(&self, c: u64, q: &Queue, now: Instant) -> Mark {
        Mark {
            at: now,
            credit: self.credit_at(now),
            wrote: self.wrote_at(c, q, now),
        }
    }

    /// How long the newest bytes of `c` waited up to `now`.
    fn waited(&self, c: u64, q: &Queue, now: Instant) -> Waited {
        let (from, to) = (q.mark, self.mark(c, q, now));
        let whole = since(from.at, now);
        let credit = to.credit.saturating_sub(from.credit) + to.wrote.saturating_sub(from.wrote);
        let credit = credit.min(whole);
        Waited {
            out: whole - credit,
            credit,
        }
    }

    /// The writer is back for the next frame.
    fn written(&mut self, now: Instant) {
        if let Some((c, at)) = self.writing.take() {
            let took = since(at, now);
            self.wrote += took;
            if let Some(q) = c.and_then(|c| self.queues.get_mut(&c)) {
                q.wrote += took;
            }
        }
    }

    /// What waits can go again.
    fn flows(&mut self, now: Instant) {
        if let Some((at, prios)) = self.stalled.take() {
            let took = since(at, now);
            self.credit += took;
            for (counts, _) in self.counts.iter_mut().zip(prios).filter(|(_, p)| *p) {
                counts.credit += took;
            }
        }
    }

    /// There is nothing to write; is it for want of room?
    fn stalls(&mut self, now: Instant) {
        self.flows(now);
        let mut prios = [false; PRIOS];
        for q in self.queues.values().filter(|q| q.bytes.ready(q.ended)) {
            prios[place(q.terms)] = true;
        }
        self.stalled = prios.contains(&true).then_some((now, prios));
    }

    /// The closing frame of a channel whose last byte is sent.
    fn end(&self, last: Last, waited: Waited, now: Instant) -> String {
        let Last { mut frame, serve } = last;
        if let Some(serve) = serve {
            let us = |d: Duration| d.as_micros() as u64;
            let oldest = self.queues.values().filter_map(Queue::oldest).min();
            let told = Told {
                serve_us: us(serve),
                out_us: us(waited.out),
                credit_us: us(waited.credit),
                queued_bytes: self.queues.values().map(|q| q.bytes.len() as u64).sum(),
                oldest_ms: oldest.map_or(0, |at| since(at, now).as_millis() as u64),
            };
            frame["t"] = told.to_json();
        }
        frame.to_string()
    }

    /// How much channel `q` may send now.
    fn room(&self, q: &Queue) -> usize {
        let Some(window) = q.terms.window.filter(|_| q.terms.limited()) else {
            return FRAME;
        };
        let lane = LANE.saturating_sub(self.flying);
        let lane = if q.terms.stream {
            lane
        } else {
            lane.min((LANE - KEPT).saturating_sub(self.flying_plain))
        };
        FRAME.min(window.saturating_sub(q.flying)).min(lane)
    }

    fn flew(&mut self, terms: Terms, n: usize) {
        self.flying += n;
        if !terms.stream {
            self.flying_plain += n;
        }
    }

    fn landed(&mut self, terms: Terms, n: usize) {
        self.flying -= n;
        if !terms.stream {
            self.flying_plain -= n;
        }
    }

    fn pick(&mut self) -> Option<Frame> {
        let ready = |q: &Queue| q.bytes.ready(q.ended) && self.room(q) >= 4;
        let waiting = self.queues.iter().filter(|(_, q)| ready(q));
        let fair = (self.frames + 1).is_multiple_of(FAIR);
        let (&c, _) =
            waiting.min_by_key(|(_, q)| (if fair { 0 } else { q.terms.prio }, q.since))?;
        let room = self.room(&self.queues[&c]);
        self.frames += 1;
        self.turn += 1;
        let q = self.queues.get_mut(&c)?;
        let before = q.bytes.len();
        let text = q.bytes.cut(room, q.ended)?;
        let gone = before - q.bytes.len();
        q.went(gone);
        q.since = self.turn;
        let terms = q.terms;
        self.counts[place(terms)].went += gone as u64;
        if gone == before {
            self.emptied(c);
        }
        let q = self.queues.get_mut(&c)?;
        if terms.limited() {
            q.flying += text.len();
            self.flew(terms, text.len());
        }
        self.sweep(c);
        Some(Frame::Data(c, text))
    }

    /// The last of what channel `c` has now is cut.
    fn emptied(&mut self, c: u64) {
        let now = Instant::now();
        let Some(q) = self.queues.get(&c) else {
            return;
        };
        let waited = self.waited(c, q, now);
        let last = self.queues.get_mut(&c).and_then(|q| {
            q.waited = Some(waited);
            q.last.take()
        });
        if let Some(last) = last {
            let line = self.end(last, waited, now);
            self.control.push_back(line);
        }
    }

    /// Forget a channel that has said everything and got all its credit.
    fn sweep(&mut self, c: u64) {
        let over = |q: &Queue| q.ended && q.bytes.len() == 0 && q.flying == 0;
        if self.queues.get(&c).is_some_and(over) {
            self.queues.remove(&c);
        }
    }
}

fn place(terms: Terms) -> usize {
    usize::from(terms.prio).min(PRIOS - 1)
}

/// What [`Outbox::next_in`] has for the writer.
pub enum Next {
    Frame(Frame),
    /// Nothing for so long.
    Nothing,
    Closed,
}

/// One frame, turned into its line outside every lock.
pub enum Frame {
    Control(String),
    Data(u64, String),
}

impl Frame {
    fn channel(&self) -> Option<u64> {
        match self {
            Frame::Control(_) => None,
            Frame::Data(c, _) => Some(*c),
        }
    }

    /// The line for the wire, with its newline.
    pub fn line(self) -> String {
        match self {
            Frame::Control(line) => line + "\n",
            Frame::Data(c, text) => format!("{}\n", json!({ "c": c, "d": text })),
        }
    }
}

/// How much waits in an [`Outbox`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Load {
    /// Channels it still keeps.
    pub channels: usize,
    /// Bytes sent and not confirmed.
    pub flying: usize,
    /// Bytes not sent yet.
    pub queued: usize,
}

/// What waits in an [`Outbox`] of one priority, and what went through it since
/// the outbox began.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Waiting {
    /// Channels with something to send, and how much.
    pub channels: usize,
    pub bytes: usize,
    pub oldest: Option<Duration>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// The time bytes of it waited and no channel had room.
    pub credit: Duration,
}

/// All of an [`Outbox`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Queues {
    /// By priority.
    pub prio: [Waiting; PRIOS],
    /// The time bytes waited and no channel had room.
    pub credit: Duration,
    /// The time the writer was in its writes: the link took nothing more.
    pub wrote: Duration,
}

/// The frames one side of a bridge still has to write. Any thread puts in;
/// one writer takes out with [`Outbox::next`].
#[derive(Default)]
pub struct Outbox {
    state: Mutex<State>,
    /// Something to write, or closed.
    work: Condvar,
    /// A stream's window has room again, or its channel is gone.
    space: Condvar,
}

impl Outbox {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next frame to write; waits for one. `None`: closed.
    pub fn next(&self) -> Option<Frame> {
        loop {
            match self.next_in(None) {
                Next::Frame(frame) => return Some(frame),
                Next::Nothing => {}
                Next::Closed => return None,
            }
        }
    }

    /// The next frame to write, waited for no longer than `longest`. Only the
    /// writer asks, when it has written the one before.
    pub fn next_in(&self, longest: Option<Duration>) -> Next {
        let mut state = self.lock();
        let began = Instant::now();
        state.written(began);
        loop {
            if state.closed {
                return Next::Closed;
            }
            let frame = state.control.pop_front().map(Frame::Control);
            let frame = frame.or_else(|| state.pick());
            let now = Instant::now();
            if let Some(frame) = frame {
                state.flows(now);
                state.writing = Some((frame.channel(), now));
                return Next::Frame(frame);
            }
            state.stalls(now);
            state = match longest.map(|longest| longest.saturating_sub(since(began, now))) {
                None => self
                    .work
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(left) if left.is_zero() => return Next::Nothing,
                Some(left) => {
                    let woken = self.work.wait_timeout(state, left);
                    woken.unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
    }

    /// A frame that is not a channel's data.
    pub fn control(&self, frame: &Value) {
        let mut state = self.lock();
        if !state.closed {
            state.control.push_back(frame.to_string());
            self.work.notify_one();
        }
    }

    pub fn open(&self, c: u64, terms: Terms) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        let since = state.turn;
        let queue = Queue {
            terms,
            bytes: Bytes::default(),
            came: VecDeque::new(),
            mark: Mark {
                at: Instant::now(),
                credit: Duration::ZERO,
                wrote: Duration::ZERO,
            },
            wrote: Duration::ZERO,
            waited: None,
            flying: 0,
            since,
            last: None,
            ended: false,
        };
        state.queues.insert(c, queue);
    }

    /// Bytes for channel `c`; how many of it wait now, `None` when it is gone.
    pub fn push(&self, c: u64, bytes: &[u8]) -> Option<usize> {
        let mut state = self.lock();
        let turn = state.turn + 1;
        let q = state.queues.get(&c).filter(|q| !q.ended)?;
        let (now, prio) = (Instant::now(), place(q.terms));
        let mark = state.mark(c, q, now);
        state.counts[prio].came += bytes.len() as u64;
        let q = state.queues.get_mut(&c)?;
        q.mark = mark;
        q.came(bytes.len(), now);
        if q.bytes.len() == 0 {
            q.since = turn;
        }
        q.bytes.data.extend_from_slice(bytes);
        let waiting = q.bytes.len();
        state.turn = turn;
        self.work.notify_one();
        Some(waiting)
    }

    /// Wait until a stream's window has room for more than what waits and is
    /// on its way, and say for how much. `None`: the channel is gone.
    pub fn space(&self, c: u64) -> Option<usize> {
        let mut state = self.lock();
        loop {
            let q = state.queues.get(&c)?;
            let window = q.terms.window.unwrap_or(LANE);
            let room = window.saturating_sub(q.bytes.len() + q.flying);
            if room > 0 {
                return Some(room);
            }
            state = self
                .space
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Channel `c` has no more bytes: `last` goes after those that wait. What
    /// is on its way counts until its credit comes.
    pub fn finish(&self, c: u64, last: &Value) {
        self.end(c, last, None);
    }

    /// The same, and `last` tells the call's times ([`Told`]): `serve` is what
    /// the server took.
    pub fn finish_timed(&self, c: u64, last: &Value, serve: Duration) {
        self.end(c, last, Some(serve));
    }

    fn end(&self, c: u64, last: &Value, serve: Option<Duration>) {
        let mut state = self.lock();
        let Some(q) = state.queues.get_mut(&c) else {
            return;
        };
        let last = Last {
            frame: last.clone(),
            serve,
        };
        q.ended = true;
        if q.bytes.len() == 0 {
            let waited = q.waited.unwrap_or_default();
            let line = state.end(last, waited, Instant::now());
            state.control.push_back(line);
            state.sweep(c);
        } else {
            q.last = Some(last);
        }
        self.work.notify_one();
    }

    /// How long the newest bytes of channel `c` waited, until now if some still
    /// do. `None`: it is gone.
    pub fn waited(&self, c: u64) -> Option<Waited> {
        let state = self.lock();
        let q = state.queues.get(&c)?;
        let now = Instant::now();
        let waits = q.bytes.len() > 0;
        Some(match q.waited.filter(|_| !waits) {
            Some(waited) => waited,
            None if waits => state.waited(c, q, now),
            None => Waited::default(),
        })
    }

    /// Channel `c` ends now: what waits is dropped and what was on its way no
    /// longer counts. `last` is told to the other side.
    pub fn cancel(&self, c: u64, last: Option<&Value>) {
        let mut state = self.lock();
        if let Some(q) = state.queues.remove(&c) {
            state.landed(q.terms, q.flying);
        }
        if !state.closed {
            state.control.extend(last.map(Value::to_string));
        }
        self.work.notify_one();
        self.space.notify_all();
    }

    /// The other side has passed on `n` bytes of channel `c`. For a channel
    /// that is gone nothing happens: its bytes came back when it went.
    pub fn credit(&self, c: u64, n: usize) {
        let mut state = self.lock();
        let Some(q) = state.queues.get_mut(&c) else {
            return;
        };
        let n = n.min(q.flying);
        q.flying -= n;
        let terms = q.terms;
        state.landed(terms, n);
        state.sweep(c);
        self.work.notify_one();
        self.space.notify_all();
    }

    /// Nothing more is written; everything that waits is dropped.
    pub fn close(&self) {
        *self.lock() = State {
            closed: true,
            ..State::default()
        };
        self.work.notify_all();
        self.space.notify_all();
    }

    /// What waits now, and what went through, by priority.
    pub fn queues(&self) -> Queues {
        let state = self.lock();
        let now = Instant::now();
        let mut all = Queues {
            credit: state.credit_at(now),
            wrote: state.wrote
                + state
                    .writing
                    .map_or(Duration::ZERO, |(_, at)| since(at, now)),
            ..Queues::default()
        };
        for (prio, (waiting, counts)) in all.prio.iter_mut().zip(state.counts).enumerate() {
            waiting.bytes_in = counts.came;
            waiting.bytes_out = counts.went;
            waiting.credit = counts.credit;
            if let Some((at, _)) = state.stalled.filter(|(_, prios)| prios[prio]) {
                waiting.credit += since(at, now);
            }
        }
        for q in state.queues.values().filter(|q| q.bytes.len() > 0) {
            let waiting = &mut all.prio[place(q.terms)];
            waiting.channels += 1;
            waiting.bytes += q.bytes.len();
            waiting.oldest = waiting.oldest.max(q.oldest().map(|at| since(at, now)));
        }
        all
    }

    pub fn load(&self) -> Load {
        let state = self.lock();
        Load {
            channels: state.queues.len(),
            flying: state.flying,
            queued: state.queues.values().map(|q| q.bytes.len()).sum(),
        }
    }
}

/// The frame that gives credit for `n` bytes of channel `c`.
pub fn credit(c: u64, n: usize) -> Value {
    json!({ "c": c, "credit": n })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(prio: u8, window: usize) -> Terms {
        Terms {
            prio,
            window: Some(window),
            stream: false,
        }
    }

    fn stream(window: usize) -> Terms {
        Terms {
            stream: true,
            ..terms(2, window)
        }
    }

    /// The next frame if there is one now.
    fn now(out: &Outbox) -> Option<Frame> {
        let mut state = out.lock();
        let control = state.control.pop_front().map(Frame::Control);
        control.or_else(|| state.pick())
    }

    fn data(out: &Outbox) -> Option<(u64, String)> {
        match now(out)? {
            Frame::Data(c, text) => Some((c, text)),
            Frame::Control(line) => panic!("control {line}"),
        }
    }

    /// Everything that may go now: bytes by channel.
    fn drain(out: &Outbox) -> BTreeMap<u64, usize> {
        let mut sent = BTreeMap::new();
        while let Some(frame) = now(out) {
            if let Frame::Data(c, text) = frame {
                assert!(text.len() <= FRAME);
                *sent.entry(c).or_default() += text.len();
            }
        }
        sent
    }

    #[test]
    fn the_lowest_prio_goes_first_in_a_long_transfer() {
        let out = Outbox::default();
        out.open(1, terms(3, LANE));
        out.push(1, &vec![b'x'; 4 << 20]);
        assert_eq!(data(&out).unwrap().0, 1);
        out.open(2, terms(1, LANE));
        out.push(2, b"message\n");
        assert_eq!(data(&out).unwrap(), (2, "message\n".into()));
        // With no credit left P1 waits like the rest; P0 does not.
        drain(&out);
        out.push(2, b"later\n");
        out.open(3, terms(0, LANE));
        out.push(3, b"ping\n");
        assert_eq!(data(&out).unwrap(), (3, "ping\n".into()));
        assert!(now(&out).is_none());
        out.credit(1, 100);
        assert_eq!(data(&out).unwrap(), (2, "later\n".into()));
    }

    #[test]
    fn every_eighth_frame_is_the_longest_waiting_ones() {
        let out = Outbox::default();
        out.open(1, terms(4, LANE));
        out.push(1, &vec![b'x'; 1 << 20]);
        out.open(2, terms(1, LANE));
        out.open(3, terms(1, LANE));
        out.push(2, &vec![b'y'; 1 << 20]);
        out.push(3, &vec![b'z'; 1 << 20]);
        let mut order = Vec::new();
        for _ in 0..32 {
            let (c, text) = data(&out).unwrap();
            out.credit(c, text.len());
            order.push(c);
        }
        // Equals take turns; the archive's transfer moves on all the same.
        assert_eq!(order[..8], [2, 3, 2, 3, 2, 3, 2, 1]);
        assert_eq!(order.iter().filter(|c| **c == 1).count(), 4);
        assert_eq!(order.iter().filter(|c| **c == 2).count(), 14);
    }

    #[test]
    fn a_lane_keeps_a_part_for_the_streams() {
        let out = Outbox::default();
        out.open(1, terms(1, LANE));
        out.open(2, terms(3, LANE));
        out.push(1, &vec![b'x'; 1 << 20]);
        out.push(2, &vec![b'y'; 1 << 20]);
        assert_eq!(drain(&out).values().sum::<usize>(), LANE - KEPT);
        out.open(3, stream(32 * 1024));
        out.push(3, &vec![b'z'; 1 << 20]);
        assert_eq!(drain(&out), BTreeMap::from([(3, KEPT)]));
        assert_eq!(out.load().flying, LANE);
    }

    #[test]
    fn a_window_holds_one_channel_and_credit_opens_it() {
        let out = Outbox::default();
        out.open(1, terms(3, 10_000));
        out.push(1, &vec![b'x'; 25_000]);
        assert_eq!(drain(&out), BTreeMap::from([(1, 10_000)]));
        out.credit(1, 4_000);
        assert_eq!(drain(&out), BTreeMap::from([(1, 4_000)]));
        out.credit(1, 10_000);
        assert_eq!(drain(&out), BTreeMap::from([(1, 10_000)]));
        out.credit(1, 1 << 30);
        assert_eq!(drain(&out), BTreeMap::from([(1, 1_000)]));
        out.credit(1, 1_000);
        assert_eq!(out.load().flying, 0);
    }

    #[test]
    fn a_side_without_credit_has_no_limits() {
        let out = Outbox::default();
        let old = Terms {
            prio: 1,
            window: None,
            stream: false,
        };
        out.open(1, old);
        out.push(1, &vec![b'x'; 3 << 20]);
        assert_eq!(drain(&out), BTreeMap::from([(1, 3 << 20)]));
        assert_eq!(out.load().flying, 0);
    }

    #[test]
    fn thousands_of_cancelled_calls_leave_nothing_counted() {
        let out = Outbox::default();
        for c in 0..5_000u64 {
            out.open(
                c,
                if c % 5 == 0 {
                    stream(LANE)
                } else {
                    terms(3, LANE)
                },
            );
            out.push(c, &vec![b'x'; 20_000]);
            for _ in 0..c % 3 {
                now(&out);
            }
            out.credit(c, 1_000);
            // Ended by the other side, by this one, or both; the credit of
            // the bytes that were on their way still comes.
            if c % 2 == 0 {
                out.cancel(c, None);
                out.credit(c, 20_000);
            } else {
                out.finish(c, &json!({ "c": c, "close": true }));
                while let Some(frame) = now(&out) {
                    if let Frame::Data(c, text) = frame {
                        out.credit(c, text.len());
                    }
                }
                out.credit(c, 20_000);
            }
        }
        assert_eq!(out.load(), Load::default());
        assert_eq!(out.lock().flying_plain, 0);
    }

    #[test]
    fn a_finished_channel_counts_until_its_credit_comes() {
        let out = Outbox::default();
        out.open(1, terms(3, LANE));
        out.push(1, b"reply\n");
        out.finish(1, &json!({ "c": 1, "close": true }));
        assert_eq!(data(&out).unwrap(), (1, "reply\n".into()));
        assert!(matches!(now(&out), Some(Frame::Control(l)) if l.contains("close")));
        assert_eq!(out.load().flying, 6);
        out.credit(1, 6);
        assert_eq!(out.load(), Load::default());
    }

    #[test]
    fn text_is_cut_between_characters() {
        let text = "ab\u{44f}\u{20ac}\u{1f600}".repeat(4_000);
        for shift in 0..4 {
            let whole = format!("{}{text}", "x".repeat(shift));
            let out = Outbox::default();
            out.open(1, terms(3, LANE));
            let mut got = String::new();
            // Comes in pieces that know nothing of characters, too.
            for piece in whole.as_bytes().chunks(777) {
                out.push(1, piece);
                while let Some((_, part)) = data(&out) {
                    assert!(part.len() <= FRAME);
                    out.credit(1, part.len());
                    got.push_str(&part);
                }
            }
            assert_eq!(got, whole);
        }
    }

    #[test]
    fn half_a_character_waits_for_its_rest_or_the_end() {
        let out = Outbox::default();
        out.open(1, terms(3, LANE));
        let euro = "\u{20ac}".as_bytes();
        out.push(1, &euro[..2]);
        assert!(now(&out).is_none());
        out.push(1, &euro[2..]);
        assert_eq!(data(&out).unwrap().1, "\u{20ac}");
        out.credit(1, 3);
        out.push(1, &euro[..1]);
        out.finish(1, &json!({ "c": 1, "close": true }));
        assert_eq!(data(&out).unwrap().1, "\u{fffd}");
        out.open(2, terms(3, LANE));
        out.push(2, b"a\xffb");
        assert!(matches!(now(&out), Some(Frame::Control(_))));
        assert_eq!(data(&out).unwrap().1, "a\u{fffd}");
        assert_eq!(data(&out).unwrap().1, "b");
    }

    #[test]
    fn a_drained_buffer_gives_its_memory_back() {
        let mut bytes = Bytes {
            data: vec![b'x'; 8 << 20],
            from: 0,
        };
        while bytes.len() > 1 << 20 {
            bytes.cut(FRAME, false);
        }
        assert!(bytes.data.capacity() <= 4 << 20);
        while bytes.len() > 0 {
            bytes.cut(FRAME, false);
        }
        assert_eq!(bytes.data.capacity(), 0);
    }

    const STEP: Duration = Duration::from_millis(60);

    /// The writer asks for a frame and gets one at once.
    fn written(out: &Outbox) -> Frame {
        match out.next_in(Some(Duration::ZERO)) {
            Next::Frame(frame) => frame,
            _ => panic!("nothing to write"),
        }
    }

    fn nothing(out: &Outbox) {
        assert!(matches!(out.next_in(Some(Duration::ZERO)), Next::Nothing));
    }

    fn told(frame: Frame) -> Told {
        let v: Value = serde_json::from_str(&frame.line()).unwrap();
        assert_eq!(v["close"], true, "{v}");
        Told::of(&v).unwrap()
    }

    const CLOSE: fn(u64) -> Value = |c| json!({ "c": c, "close": true });

    #[test]
    fn waiting_behind_another_channel_is_out_and_for_room_is_credit() {
        let out = Outbox::default();
        out.open(1, terms(1, LANE));
        out.open(2, terms(3, LANE));
        // Behind a frame of another channel, which the link takes slowly.
        out.push(1, &vec![b'x'; FRAME]);
        assert!(matches!(written(&out), Frame::Data(1, _)));
        out.push(2, b"reply\n");
        std::thread::sleep(STEP);
        assert!(matches!(written(&out), Frame::Data(2, _)));
        let waited = out.waited(2).unwrap();
        assert!(waited.out >= STEP && waited.credit < STEP, "{waited:?}");
        // The lane is full, and nobody confirms.
        out.push(1, &vec![b'x'; LANE]);
        while matches!(out.next_in(Some(Duration::ZERO)), Next::Frame(_)) {}
        out.push(2, b"reply\n");
        out.finish_timed(2, &CLOSE(2), STEP * 7);
        nothing(&out);
        std::thread::sleep(STEP);
        let now = out.queues();
        assert!(now.credit >= STEP && now.prio[1].credit >= STEP, "{now:?}");
        assert!(now.prio[3].credit >= STEP && now.prio[0].credit.is_zero());
        assert!(now.prio[3].oldest >= Some(STEP) && now.prio[3].channels == 1);
        out.credit(1, LANE);
        assert!(matches!(written(&out), Frame::Data(1, _)));
        out.cancel(1, None);
        assert!(matches!(written(&out), Frame::Data(2, _)));
        let told = told(written(&out));
        let step = STEP.as_micros() as u64;
        assert_eq!((told.serve_us, told.queued_bytes), (step * 7, 0));
        assert!(told.credit_us >= step && told.out_us < step, "{told:?}");
    }

    /// The link itself is slow: its own frames before are transport, those of
    /// others are the queue.
    #[test]
    fn a_channels_own_frames_on_a_slow_link_are_no_queue() {
        let out = Outbox::default();
        out.open(1, terms(1, LANE));
        out.push(1, &vec![b'x'; 3 * FRAME]);
        out.finish_timed(1, &CLOSE(1), Duration::ZERO);
        for _ in 0..3 {
            assert!(matches!(written(&out), Frame::Data(1, _)));
            std::thread::sleep(STEP);
        }
        let told = told(written(&out));
        let step = STEP.as_micros() as u64;
        assert!(told.credit_us >= 2 * step && told.out_us < step, "{told:?}");
        assert!(out.queues().wrote >= 3 * STEP);
    }

    #[test]
    fn the_closing_frame_tells_of_the_last_byte_also_when_the_end_comes_later() {
        let out = Outbox::default();
        out.open(1, terms(1, LANE));
        out.push(1, b"reply\n");
        assert!(matches!(written(&out), Frame::Data(1, _)));
        nothing(&out);
        std::thread::sleep(STEP);
        out.open(2, terms(4, LANE));
        out.push(2, b"other\n");
        out.finish_timed(1, &CLOSE(1), Duration::from_micros(5));
        let told = told(written(&out));
        let step = STEP.as_micros() as u64;
        assert!(told.out_us + told.credit_us < step, "{told:?}");
        assert_eq!((told.serve_us, told.queued_bytes), (5, 6));
        // Without times there are none.
        out.finish(2, &CLOSE(2));
        written(&out);
        assert_eq!(written(&out).line(), "{\"c\":2,\"close\":true}\n");
    }

    #[test]
    fn what_waits_is_counted_by_priority_and_its_age_is_that_of_the_oldest_byte() {
        let out = Outbox::default();
        out.open(1, terms(2, LANE));
        out.push(1, &vec![b'x'; FRAME]);
        std::thread::sleep(STEP);
        out.push(1, b"new\n");
        let of = |out: &Outbox| out.queues().prio[2];
        assert_eq!((of(&out).channels, of(&out).bytes), (1, FRAME + 4));
        assert!(of(&out).oldest >= Some(STEP));
        written(&out);
        assert!(of(&out).oldest < Some(STEP));
        written(&out);
        let end = of(&out);
        assert_eq!((end.channels, end.oldest), (0, None));
        assert_eq!(
            (end.bytes_in, end.bytes_out),
            (FRAME as u64 + 4, FRAME as u64 + 4)
        );
        // Many small pieces take no room of their own.
        out.push(1, b"x");
        let mut state = out.lock();
        let q = state.queues.get_mut(&1).unwrap();
        for n in 0..10_000 {
            q.came(1, Instant::now() + GRAIN * 2 * n);
        }
        assert_eq!(q.came.len(), GRAINS);
        q.went(10_001);
        assert!(q.came.is_empty());
    }
}
