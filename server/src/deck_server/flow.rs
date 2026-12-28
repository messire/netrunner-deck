//! What one side of a bridge still has to say (ADR 0017, "Two lanes"): the
//! frames of every channel in the order the other side needs them, and no
//! more of them on their way than the link can take back.
//!
//! Both ends use it, `deck-server bridge` for the replies and Deck for the
//! requests (`src-tauri/src/bridge.rs` includes this file). What a writer has
//! given to `ssh` cannot be overtaken any more, so an [`Outbox`] gives it at
//! most [`LANE`] bytes the other side has not confirmed (`credit`), the lowest
//! `prio` first. Bytes are those of the text in `d`, on both sides.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};

/// The longest text of one frame.
pub const FRAME: usize = 8 * 1024;
/// Bytes without credit, for a lane and a direction.
pub const LANE: usize = 64 * 1024;
/// The part of [`LANE`] only channels opened as `stream` may use.
pub const KEPT: usize = 16 * 1024;
/// Every so many frames the one that waited longest goes, whatever its `prio`.
const FAIR: u64 = 8;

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

struct Queue {
    terms: Terms,
    bytes: Bytes,
    /// Sent and not confirmed yet.
    flying: usize,
    /// Its place among those that wait: the smaller the longer.
    since: u64,
    /// The frame after the last byte, once there will be no more bytes.
    last: Option<String>,
    ended: bool,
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
}

impl State {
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
        let text = q.bytes.cut(room, q.ended)?;
        q.since = self.turn;
        if q.bytes.len() == 0 {
            self.control.extend(q.last.take());
        }
        let terms = q.terms;
        if terms.limited() {
            q.flying += text.len();
            self.flew(terms, text.len());
        }
        self.sweep(c);
        Some(Frame::Data(c, text))
    }

    /// Forget a channel that has said everything and got all its credit.
    fn sweep(&mut self, c: u64) {
        let over = |q: &Queue| q.ended && q.bytes.len() == 0 && q.flying == 0;
        if self.queues.get(&c).is_some_and(over) {
            self.queues.remove(&c);
        }
    }
}

/// One frame, turned into its line outside every lock.
pub enum Frame {
    Control(String),
    Data(u64, String),
}

impl Frame {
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
        let mut state = self.lock();
        loop {
            if state.closed {
                return None;
            }
            let frame = state.control.pop_front().map(Frame::Control);
            if let Some(frame) = frame.or_else(|| state.pick()) {
                return Some(frame);
            }
            state = self
                .work
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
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
        let q = state.queues.get_mut(&c).filter(|q| !q.ended)?;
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
        let mut state = self.lock();
        let Some(q) = state.queues.get_mut(&c) else {
            return;
        };
        q.ended = true;
        if q.bytes.len() == 0 {
            state.control.push_back(last.to_string());
            state.sweep(c);
        } else {
            q.last = Some(last.to_string());
        }
        self.work.notify_one();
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
}
