//! What a server keeps of its hosts besides their chats and orders
//! (`courier`): when a host's record counts, and who started whom. And how a
//! line goes over a connection that may break.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};
use std::time::{Duration, Instant};

use crate::{Reply, Status, Tracker};

/// A line that did not go out.
#[derive(Debug)]
pub struct Unsent {
    pub err: io::Error,
    /// Bytes of the line and its break that went out.
    done: usize,
    len: usize,
}

impl Unsent {
    /// The peer cannot have taken it, so it can be sent again and is not done
    /// twice. A peer that takes `whole` lines only wants the line break too;
    /// one of an older build takes a last line without it.
    pub fn is_lost(&self, whole: bool) -> bool {
        self.done < self.len + usize::from(whole)
    }
}

/// So long a peer may take nothing of a line.
pub const STALLED: Duration = Duration::from_secs(5);

/// A line on its way, over a connection that takes what it can and does not
/// wait.
#[derive(Debug)]
pub struct Sending {
    bytes: Vec<u8>,
    done: usize,
    /// When the peer has to have taken more.
    until: Option<Instant>,
}

impl Sending {
    pub fn new(line: &str) -> Sending {
        Sending {
            bytes: [line.as_bytes(), b"\n"].concat(),
            done: 0,
            until: None,
        }
    }

    /// Writes on; `false`: the peer takes no more now, go on when it does or
    /// at [`Sending::until`].
    pub fn go(&mut self, out: &mut impl Write, now: Instant) -> Result<bool, Unsent> {
        use io::ErrorKind::{Interrupted, TimedOut, WouldBlock, WriteZero};
        let err = loop {
            if self.done == self.bytes.len() {
                match out.flush() {
                    Ok(()) => return Ok(true),
                    Err(err) => break err,
                }
            }
            match out.write(&self.bytes[self.done..]) {
                Ok(0) => break WriteZero.into(),
                Ok(n) => {
                    self.done += n;
                    self.until = None;
                }
                Err(err) if err.kind() == Interrupted => {}
                Err(err) if err.kind() == WouldBlock => {
                    if *self.until.get_or_insert(now + STALLED) > now {
                        return Ok(false);
                    }
                    break TimedOut.into();
                }
                Err(err) => break err,
            }
        };
        Err(self.unsent(err))
    }

    pub fn until(&self) -> Instant {
        self.until.unwrap_or_else(Instant::now)
    }

    /// It is not written to its end.
    pub fn unsent(&self, err: io::Error) -> Unsent {
        Unsent {
            err,
            done: self.done,
            len: self.bytes.len() - 1,
        }
    }
}

/// Writes one line in one piece, over a connection that waits for its peer.
pub fn write_line(out: &mut impl Write, line: &str) -> Result<(), Unsent> {
    let mut sending = Sending::new(line);
    match sending.go(out, Instant::now()) {
        Ok(true) => Ok(()),
        Ok(false) => Err(sending.unsent(io::ErrorKind::WouldBlock.into())),
        Err(unsent) => Err(unsent),
    }
}

/// The lines a host writes, put together from what is read of them.
#[derive(Debug, Default)]
pub struct Incoming {
    bytes: Vec<u8>,
    /// Up to here there is no line break.
    looked: usize,
}

impl Incoming {
    /// An error when there is no memory for it.
    pub fn add(&mut self, bytes: &[u8]) -> io::Result<()> {
        (self.bytes.try_reserve(bytes.len())).map_err(|_| io::ErrorKind::OutOfMemory)?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    /// Gives each whole line to `take`.
    pub fn lines(&mut self, mut take: impl FnMut(&str)) {
        let mut from = 0;
        while let Some(at) = self.bytes[self.looked..].iter().position(|b| *b == b'\n') {
            let end = self.looked + at;
            take(&String::from_utf8_lossy(&self.bytes[from..end]));
            from = end + 1;
            self.looked = from;
        }
        self.bytes.drain(..from);
        self.looked = self.bytes.len();
        if self.bytes.is_empty() {
            // (A quiet host keeps no buffer.)
            self.bytes = Vec::new();
        }
    }

    /// What there is of a line that has not ended.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// When a host has said again all it kept: after a look at its connection
/// that found nothing, [`Silence::PAUSE`] after one that found it empty. The
/// time alone says nothing: what came may still wait to be read.
#[derive(Debug, Default)]
pub struct Silence {
    since: Option<Instant>,
    over: bool,
}

impl Silence {
    pub const PAUSE: Duration = Duration::from_millis(200);

    /// All there was is read, and `came` says whether that was anything.
    /// `true` once: this was the pause.
    pub fn looked(&mut self, came: bool, now: Instant) -> bool {
        if self.over {
            return false;
        }
        if came {
            self.since = None;
        }
        let since = *self.since.get_or_insert(now);
        self.over = !came && now.saturating_duration_since(since) >= Self::PAUSE;
        self.over
    }

    /// When to look again, as long as it is waited for.
    pub fn until(&self) -> Option<Instant> {
        let since = self.since.filter(|_| !self.over)?;
        Some(since + Self::PAUSE)
    }
}

/// The lines of a connection. `whole`: the peer knows that a last one without
/// its line break is none here, and sends it again; one that does not know it
/// takes it for sent.
pub fn lines(mut from: impl BufRead, whole: bool) -> impl Iterator<Item = String> {
    std::iter::from_fn(move || {
        let mut line = Vec::new();
        from.read_until(b'\n', &mut line).ok()?;
        let ended = line.last() == Some(&b'\n');
        if ended {
            line.pop();
        } else if whole || line.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&line).into_owned())
    })
}

/// Writes all of `bytes` however slowly the peer reads, as long as `going`
/// (asked whenever a write timed out).
pub fn write_while(
    out: &mut impl Write,
    mut bytes: &[u8],
    going: impl Fn() -> bool,
) -> io::Result<()> {
    use io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    while !bytes.is_empty() {
        match out.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(err) if matches!(err.kind(), WouldBlock | TimedOut | Interrupted) => {
                if !going() {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
            }
            Err(err) => return Err(err),
        }
    }
    out.flush()
}

/// When the record of an agent is worth showing: not while its host says
/// again what it kept, nor, for the first one, before the newest reply was
/// looked up.
#[derive(Debug, Default)]
pub struct Gate {
    /// Its host is saying again what it kept, up to this event if it said
    /// which.
    replay: Option<u64>,
    /// Events up to here are from before this server knew the host.
    before: u64,
    /// The conversation whose transcript was read for its newest reply.
    read: Option<String>,
    reading: bool,
    /// It has said again also what no server had: only then is a request that
    /// is still open really open.
    all_said: bool,
}

impl Gate {
    /// `sent`: the last event the host sent any server; `last`: the last one
    /// this server has. Says whether there is nothing to wait for.
    pub fn linked(&mut self, sent: u64, last: Option<u64>) -> bool {
        let has_all = sent > 0 && last.is_some_and(|last| last >= sent);
        self.replay = Some(if has_all { 0 } else { sent });
        self.all_said = false;
        if last.is_none() {
            self.before = sent;
        }
        has_all
    }

    /// Whether an event can tell of what this server sent.
    pub fn is_ours(&self, seq: u64) -> bool {
        seq > self.before
    }

    /// Whether the host has said again all it kept.
    pub fn is_settled(&self) -> bool {
        self.replay.is_none()
    }

    /// Whether `seq` was the last event it said again.
    pub fn reached(&self, seq: u64) -> bool {
        self.replay.is_some_and(|upto| upto > 0 && seq >= upto)
    }

    /// It paused.
    pub fn paused(&mut self) {
        self.all_said = true;
    }

    pub fn is_all_said(&self) -> bool {
        self.all_said
    }

    /// It has said everything; `false` when that was known.
    pub fn replayed(&mut self) -> bool {
        self.replay.take().is_some()
    }

    /// The host is gone: what is known of it has to do.
    pub fn unlinked(&mut self) {
        self.replay = None;
        self.reading = false;
    }

    /// Whether the record can be shown. A request never waits for a look at
    /// a transcript.
    pub fn is_open(&self, tracker: &Tracker) -> bool {
        self.replay.is_none() && (!self.reading || !tracker.open_requests().is_empty())
    }

    /// The conversation whose newest reply has to be looked up: no event said
    /// it, and no turn runs (its words so far would be taken for a reply).
    /// Once per conversation. `first`: there is no record yet, it waits.
    pub fn to_read(&mut self, tracker: &Tracker, first: bool) -> Option<String> {
        if self.replay.is_some()
            || tracker.last_reply.is_some()
            || tracker.status() != Status::Idle
            || tracker.session_id == self.read
        {
            return None;
        }
        self.read = tracker.session_id.clone();
        self.reading = first && self.read.is_some();
        self.read.clone()
    }

    /// What was found in the transcript of `session`.
    pub fn was_read(&mut self, tracker: &mut Tracker, session: &str, found: Option<Reply>) {
        self.reading = false;
        if tracker.session_id.as_deref() != Some(session) || tracker.last_reply.is_some() {
            return;
        }
        if tracker.status() == Status::Idle {
            tracker.last_reply = found;
        } else {
            // A turn began meanwhile: it is looked up at its end.
            self.read = None;
        }
    }
}

/// Who started whom, from both sides.
#[derive(Debug, Default)]
pub struct Workers {
    owners: HashMap<String, String>,
    workers: HashMap<String, BTreeSet<String>>,
}

impl Workers {
    pub fn set(&mut self, worker: &str, owner: Option<&str>) {
        let before = match owner {
            Some(owner) => self.owners.insert(worker.into(), owner.into()),
            None => self.owners.remove(worker),
        };
        if let Some(before) = before {
            if let Some(workers) = self.workers.get_mut(&before) {
                workers.remove(worker);
                if workers.is_empty() {
                    self.workers.remove(&before);
                }
            }
        }
        if let Some(owner) = owner {
            let workers = self.workers.entry(owner.into()).or_default();
            workers.insert(worker.into());
        }
    }

    /// The workers of one owner.
    pub fn of(&self, owner: &str) -> impl Iterator<Item = &String> {
        self.workers.get(owner).into_iter().flatten()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::proto;

    /// Takes `room` bytes, a few at a time, and then fails.
    struct Pipe {
        got: Vec<u8>,
        room: usize,
        then: io::ErrorKind,
    }

    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let n = bytes.len().min(self.room).min(3);
            if n == 0 {
                return Err(self.then.into());
            }
            self.room -= n;
            self.got.extend(&bytes[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn pipe(room: usize, then: io::ErrorKind) -> Pipe {
        Pipe {
            got: Vec::new(),
            room,
            then,
        }
    }

    #[test]
    fn a_line_is_sent_again_only_when_the_peer_cannot_have_it() {
        let broken = io::ErrorKind::BrokenPipe;
        // (Bytes that went out, lost for an older host, for one of this build.)
        for (room, older, whole) in [(0, true, true), (4, true, true), (5, false, true)] {
            let mut out = pipe(room, broken);
            let unsent = write_line(&mut out, "hello").unwrap_err();
            assert_eq!(unsent.err.kind(), broken);
            assert_eq!(unsent.is_lost(false), older, "{room}");
            assert_eq!(unsent.is_lost(true), whole, "{room}");
            // Both sides agree: it is sent again or taken, never both or none.
            let taken = |whole| lines(out.got.as_slice(), whole).any(|l| l == "hello");
            assert_ne!(unsent.is_lost(false), taken(false), "{room}");
            assert_ne!(unsent.is_lost(true), taken(true), "{room}");
        }
        let mut out = pipe(6, broken);
        write_line(&mut out, "hello").unwrap();
        assert_eq!(out.got, b"hello\n");
    }

    #[test]
    fn a_line_goes_on_where_the_peer_stopped_and_not_for_ever() {
        let now = Instant::now();
        let full = io::ErrorKind::WouldBlock;
        let mut sending = Sending::new("hello");
        let mut out = pipe(4, full);
        assert!(!sending.go(&mut out, now).unwrap());
        assert_eq!(sending.until(), now + STALLED);
        assert!(!sending.go(&mut out, now + STALLED / 2).unwrap());
        // It takes some: its time begins again.
        out.room = 1;
        let later = now + STALLED * 2;
        assert!(!sending.go(&mut out, later).unwrap());
        assert_eq!(sending.until(), later + STALLED);
        let unsent = sending.go(&mut out, later + STALLED).unwrap_err();
        assert_eq!(unsent.err.kind(), io::ErrorKind::TimedOut);
        // The line without its break: only one of an older build took it.
        assert!(unsent.is_lost(true) && !unsent.is_lost(false));

        let mut out = pipe(2, full);
        let mut sending = Sending::new("hello");
        assert!(!sending.go(&mut out, now).unwrap());
        out.room = 100;
        assert!(sending.go(&mut out, now).unwrap());
        assert_eq!(out.got, b"hello\n");
    }

    #[test]
    fn lines_come_out_whole_however_they_were_read() {
        let mut incoming = Incoming::default();
        let mut got = Vec::new();
        for part in ["on", "e\n\ntw", "o", "\nth"] {
            incoming.add(part.as_bytes()).unwrap();
            incoming.lines(|l| got.push(l.to_string()));
        }
        assert_eq!(got, ["one", "", "two"]);
        assert_eq!((incoming.len(), incoming.looked), (2, 2));
        incoming.add(b"ree\n").unwrap();
        incoming.lines(|l| got.push(l.to_string()));
        assert_eq!(got.last().unwrap(), "three");
        assert_eq!(incoming.bytes.capacity(), 0);
    }

    #[test]
    fn a_late_look_does_not_take_waiting_events_for_a_pause() {
        let now = Instant::now();
        let ms = |n| now + Duration::from_millis(n);
        let mut silence = Silence::default();
        assert!(!silence.looked(true, now));
        assert_eq!(silence.until(), Some(ms(200)));
        // Its turn came long after its time, and there was something.
        assert!(!silence.looked(true, ms(900)));
        assert_eq!(silence.until(), Some(ms(1100)));
        // Woken for nothing, too early.
        assert!(!silence.looked(false, ms(1000)));
        assert!(silence.looked(false, ms(1100)));
        assert_eq!(silence.until(), None);
        assert!(!silence.looked(false, ms(5000)) && !silence.looked(true, ms(6000)));

        // One that says nothing at all.
        let mut silence = Silence::default();
        assert!(!silence.looked(false, now));
        assert!(silence.looked(false, ms(200)));
    }

    #[test]
    fn a_line_without_its_break_counts_only_for_an_older_peer() {
        let of = |whole| -> Vec<String> { lines(&b"one\n\nthree"[..], whole).collect() };
        assert_eq!(of(true), ["one", ""]);
        assert_eq!(of(false), ["one", "", "three"]);
    }

    #[test]
    fn a_slow_peer_is_waited_for_as_long_as_the_server_runs() {
        let mut out = pipe(4, io::ErrorKind::WouldBlock);
        let asked = std::cell::Cell::new(0);
        let going = || {
            asked.set(asked.get() + 1);
            asked.get() < 3
        };
        let err = write_while(&mut out, b"hello", going).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
        assert_eq!((asked.get(), out.got.as_slice()), (3, &b"hell"[..]));

        let mut out = pipe(5, io::ErrorKind::WouldBlock);
        write_while(&mut out, b"hello", || false).unwrap();
        assert_eq!(out.got, b"hello");

        let mut out = pipe(1, io::ErrorKind::BrokenPipe);
        let err = write_while(&mut out, b"hello", || true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn echoes_of_a_server_before_do_not_count() {
        let mut gate = Gate::default();
        gate.linked(7, None);
        assert!(!gate.is_ours(7) && gate.is_ours(8));
        assert!(!gate.is_settled() && gate.replayed() && gate.is_settled());
        // The same host again: all it says was said to this server.
        gate.linked(12, Some(9));
        assert!(gate.is_ours(10));
    }

    #[test]
    fn an_answered_request_is_open_again_only_after_the_whole_replay() {
        let mut gate = Gate::default();
        // The server has all that was sent: the record is shown at once. That
        // the request was closed was not sent, and comes in the replay.
        assert!(gate.linked(5, Some(5)));
        assert!(gate.replayed() && gate.is_settled() && !gate.is_all_said());
        gate.paused();
        assert!(gate.is_all_said());
        gate.linked(9, Some(5));
        assert!(!gate.is_all_said());
    }

    fn chat(events: &[serde_json::Value]) -> Tracker {
        let mut tracker = Tracker::default();
        tracker.observe(&proto::running("s", None));
        for event in events {
            tracker.observe(event);
        }
        tracker
    }

    #[test]
    fn a_record_waits_for_the_replay_and_the_first_one_for_its_reply() {
        let mut gate = Gate::default();
        let mut tracker = chat(&[]);
        assert!(!gate.linked(7, None));
        assert!(!gate.is_open(&tracker) && !gate.reached(6) && gate.reached(7));
        assert_eq!(gate.to_read(&tracker, true), None);
        assert!(gate.replayed() && !gate.replayed());
        assert_eq!(gate.to_read(&tracker, true).as_deref(), Some("s"));
        assert!(!gate.is_open(&tracker));
        // Once.
        assert_eq!(gate.to_read(&tracker, true), None);
        let found = Reply {
            id: "m".into(),
            at: 1,
        };
        gate.was_read(&mut tracker, "s", Some(found.clone()));
        assert!(gate.is_open(&tracker));
        assert_eq!(tracker.last_reply, Some(found));
        // The server has it all already, or the host says nothing more.
        assert!(gate.linked(7, Some(7)));
        gate.unlinked();
        assert!(gate.is_open(&tracker));
    }

    #[test]
    fn a_request_does_not_wait_and_a_turn_is_not_looked_up() {
        let turn = json!({ "type": "user", "message": { "content": "go" } });
        let ask = json!({ "type": "control_request", "request_id": "q",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } });
        let mut gate = Gate::default();
        // Not in the middle of a turn ...
        let mut tracker = chat(std::slice::from_ref(&turn));
        assert_eq!(gate.to_read(&tracker, true), None);
        assert!(gate.is_open(&tracker));
        // ... but at its end.
        tracker.observe(&json!({ "type": "result", "subtype": "success" }));
        assert_eq!(gate.to_read(&tracker, true).as_deref(), Some("s"));
        assert!(!gate.is_open(&tracker));
        tracker.observe(&turn);
        tracker.observe(&ask);
        assert!(gate.is_open(&tracker), "a request is shown at once");
        // What was found is from before this turn's end: looked up again.
        let found = Reply {
            id: "half".into(),
            at: 1,
        };
        gate.was_read(&mut tracker, "s", Some(found));
        assert_eq!(tracker.last_reply, None);
        tracker.observe(&proto::resolved("q"));
        tracker.observe(&json!({ "type": "result", "subtype": "success" }));
        assert_eq!(gate.to_read(&tracker, false).as_deref(), Some("s"));
        assert!(gate.is_open(&tracker));
    }

    #[test]
    fn workers_are_found_by_their_owner() {
        let of = |w: &Workers, o: &str| w.of(o).cloned().collect::<Vec<_>>();
        let mut w = Workers::default();
        w.set("w1", Some("a"));
        w.set("w2", Some("a"));
        w.set("w2", Some("a"));
        w.set("w3", Some("b"));
        assert_eq!(of(&w, "a"), ["w1", "w2"]);
        // Another chat takes one over; one closes.
        w.set("w1", Some("b"));
        w.set("w3", None);
        w.set("never", None);
        assert_eq!(
            (of(&w, "a"), of(&w, "b")),
            (vec!["w2".into()], vec!["w1".into()])
        );
        w.set("w2", None);
        assert!(!w.workers.contains_key("a"));
    }
}
