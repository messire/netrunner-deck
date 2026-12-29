//! Which messages `claude` has not taken yet: until then one is only in its
//! memory, and is lost if it is stopped.
//!
//! A host gives each message a uuid. `claude` says it again with that uuid
//! when it takes it into the conversation (`--replay-user-messages`), and says
//! `command_lifecycle` of it: `queued` when it has read it, `started`, and
//! `completed`, the only sign of one that a hook blocked, or `cancelled`, of
//! one that was interrupted before. It takes no uuid twice that it has seen or
//! finds in the conversation, also after `--resume`; so what was not echoed is
//! simply sent again. (After a compaction, or when it went in under the uuid
//! of another message, a new `claude` does not know it.)
//! (Measured with 2.1.354. `started` is no proof: stopped right after it,
//! `claude` has not written the message down.)
//!
//! Messages that wait together go into one turn, and an interrupt ends all of
//! it. So one that was interrupted before it began is with `claude` alone: what
//! was given after it is written only when its turn is over ([`Sends::next`]).

use std::collections::VecDeque;

use serde_json::Value;

use crate::handover::Message;
use crate::{is_user_turn, msg_type, orchestra, subtype};

/// After so long without a sign of life nothing more is waited for.
const SILENT_MS: u64 = 2 * 60 * 1000;
/// An idle `claude` starts on a message sooner than this.
const TAKE_MS: u64 = 3_000;
/// A message that so many `claude`s ended on is given to no other.
const TRIES: u8 = 3;
/// How many of the messages that were taken a host remembers.
const TAKEN: usize = 256;

#[derive(Debug, Default, Clone)]
struct Kept {
    id: String,
    line: String,
    /// This `claude` was given it.
    written: bool,
    /// An edited message: `claude` opens the conversation cut back to `at`
    /// for it (`None`: a new one).
    edit: bool,
    at: Option<String>,
    /// `claude` began with it, or was opened for it.
    started: bool,
    /// The `claude`s that ended on it.
    ended: u8,
    /// The user interrupted it before its turn had begun ...
    stopped: bool,
    /// ... and has begun since: this `claude` is told.
    cut: bool,
    /// Its turn is over, and it did not go into the conversation.
    passed: bool,
}

/// The turn of a message that the user had interrupted before.
#[derive(Debug, Clone)]
struct Cutting {
    id: String,
    /// `claude` has said that it is done with the message.
    done: bool,
}

/// Those of the messages that go to `claude` together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// An edited message, while some that the user interrupted wait.
    Edit,
    /// Those that the user interrupted: never beside others.
    Stopped,
    Others,
}

impl Group {
    fn has(self, k: &Kept) -> bool {
        match self {
            Group::Edit => k.edit,
            Group::Stopped => k.stopped,
            Group::Others => !k.stopped,
        }
    }
}

/// What is to be written to `claude`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Interrupt,
    Lines(Vec<String>),
}

/// A host's messages that its `claude` has not taken, oldest first: the next
/// one gets them.
#[derive(Debug, Default, Clone)]
pub struct Sends {
    kept: Vec<Kept>,
    /// A `claude` takes messages, in the conversation cut back to `at`.
    open: bool,
    at: Option<String>,
    /// These turns run, and nothing is written until they are over ...
    cutting: Vec<Cutting>,
    /// ... but this.
    interrupt: bool,
    /// Nobody has said yet that this `claude` may have them (`deck_work::gate`):
    /// they are held, not given.
    shut: bool,
    /// Since when nothing was heard of what the held ones wait for.
    quiet_ms: u64,
    taken: VecDeque<String>,
    /// When something was sent or heard last.
    last_ms: u64,
    /// This `claude` has begun a turn ...
    turned: bool,
    /// ... and says which message it means. (One of an older version does not.)
    names: bool,
}

/// What became of the messages a `claude` left when it ended.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// `claude`s ended on them again and again.
    pub given_up: Vec<String>,
    /// It never said which it took.
    pub unsure: Vec<String>,
}

impl Sends {
    /// A message for `claude`, for [`Self::next`]; `false`: it was given before.
    pub fn give(&mut self, id: &str, line: &str, now_ms: u64) -> bool {
        if self.kept.iter().any(|k| k.id == id) || self.taken.iter().any(|t| t == id) {
            return false;
        }
        self.last_ms = now_ms;
        self.kept.push(Kept {
            id: id.into(),
            line: line.into(),
            ..Kept::default()
        });
        true
    }

    /// An edited message for the next `claude`, before all others. Returns the
    /// edit it takes the place of.
    pub fn edit(&mut self, id: &str, line: &str, at: Option<&str>) -> Vec<String> {
        let (old, rest) = std::mem::take(&mut self.kept)
            .into_iter()
            .partition(|k| k.edit);
        self.kept = rest;
        // The `claude` that runs is stopped for it.
        self.open = false;
        let message = Kept {
            id: id.into(),
            line: line.into(),
            edit: true,
            at: at.map(str::to_string),
            ..Kept::default()
        };
        self.kept.insert(0, message);
        ids(old)
    }

    /// Nothing more goes to this `claude`, or everything again.
    pub fn shut(&mut self, shut: bool) {
        self.shut = shut;
    }

    /// The next program has another conversation, and gets what this one did
    /// not take. Returns the edits: their place was in the one before.
    pub fn moves_on(&mut self) -> Vec<String> {
        self.close();
        let (edits, rest) = std::mem::take(&mut self.kept)
            .into_iter()
            .partition(|k| k.edit);
        self.kept = rest;
        self.kept.iter_mut().for_each(|k| k.started = false);
        self.at = None;
        ids(edits)
    }

    /// Where the next `claude` opens the conversation, until it has taken the
    /// edited message.
    pub fn resume_at(&self) -> Option<String> {
        self.kept.iter().find_map(|k| k.at.clone())
    }

    /// The user interrupts, and no turn runs: that is for what `claude` has not
    /// begun with. It may read the interrupt too early, or not at all while it is
    /// started again; so it is told once it begins with one of these. Says whether
    /// there are any. Not for what the user did not send: worker signals, and
    /// `go_on`, the host's own message.
    pub fn stop(&mut self, go_on: &str, now_ms: u64) -> bool {
        self.quiet_ms = now_ms;
        let mut any = false;
        for k in &mut self.kept {
            if k.id == go_on || is_signal(&k.line) {
                continue;
            }
            (k.stopped, any) = (true, true);
            // It has begun: this interrupt reaches it. (An edit counts as begun
            // before `claude` says so.)
            if k.started && k.at.is_none() && !std::mem::replace(&mut k.cut, true) {
                let id = k.id.clone();
                self.cutting.push(Cutting { id, done: false });
            }
        }
        any
    }

    /// The same for one that another host was given.
    pub fn stop_one(&mut self, id: &str) {
        self.kept
            .iter_mut()
            .filter(|k| k.id == id)
            .for_each(|k| k.stopped = true);
    }

    /// What `claude` is to be given now, noted as given. `idle`: no turn runs. To
    /// be written before anything else is, so in this order.
    pub fn next(&mut self, idle: bool, now_ms: u64) -> Option<Next> {
        if !self.ready(idle, now_ms) {
            return None;
        }
        if std::mem::take(&mut self.interrupt) {
            return Some(Next::Interrupt);
        }
        let group = self.which(idle)?;
        self.quiet_ms = now_ms;
        let at = self.at.as_deref();
        let its = |k: &&mut Kept| !k.written && group.has(k) && fits(k, at);
        let lines = self.kept.iter_mut().filter(its).map(|k| {
            k.written = true;
            // Opened for it: it may end because it knows no such place.
            k.started |= k.at.is_some();
            k.line.clone()
        });
        Some(Next::Lines(lines.collect()))
    }

    /// Whether there is something for `claude` now ([`Self::next`]).
    pub fn ready(&mut self, idle: bool, now_ms: u64) -> bool {
        if !self.open || self.shut {
            return false;
        }
        // (One that is in the conversation has a turn, unless an earlier `claude`
        // had it there.)
        if idle && self.cutting.iter().all(|c| c.done) {
            self.cutting.clear();
        }
        // It says nothing of what the others wait for: better that one runs than
        // that the others are never given.
        let holds = self.kept.iter().any(|k| !k.written) && self.which(idle).is_none();
        if idle && holds && now_ms >= self.quiet_ms + SILENT_MS {
            self.cutting.clear();
            self.kept.iter_mut().for_each(|k| k.stopped = false);
        }
        // Its turn was over before it was told: the next one is not to be hit.
        self.interrupt &= !self.cutting.is_empty();
        self.interrupt || self.which(idle).is_some()
    }

    /// Whether what is ready is the interrupt, which goes in during a turn.
    pub fn interrupts(&self) -> bool {
        self.interrupt
    }

    /// Which are to be written: an edited one before all, then those that the
    /// user interrupted, then the others.
    fn which(&self, idle: bool) -> Option<Group> {
        if !self.cutting.is_empty() {
            return None;
        }
        let at = self.at.as_deref();
        let waits = |g: Group| {
            let mut all = self.kept.iter();
            all.any(|k| !k.written && g.has(k) && fits(k, at))
        };
        let given = |s: bool| {
            let mut all = self.kept.iter();
            all.any(|k| k.written && !k.passed && k.stopped == s)
        };
        if !waits(Group::Stopped) {
            (waits(Group::Others) && !given(true)).then_some(Group::Others)
        } else if waits(Group::Edit) {
            Some(Group::Edit)
        } else {
            (idle && !given(false)).then_some(Group::Stopped)
        }
    }

    /// Whether what it says (before [`Self::heard`]) is that it begins with a
    /// message the user had interrupted. The interrupt is [`Self::next`] then.
    pub fn is_stopped(&mut self, msg: &Value) -> bool {
        let id = match msg_type(msg) {
            "command_lifecycle" if msg["state"] == "started" => &msg["command_uuid"],
            // (An older one says no more than this.)
            "user" if msg["isReplay"] == true => &msg["uuid"],
            _ => return false,
        };
        let stopped = |k: &&mut Kept| k.stopped && *id == k.id;
        let Some(k) = self.kept.iter_mut().find(stopped) else {
            return false;
        };
        if !std::mem::replace(&mut k.cut, true) {
            let id = k.id.clone();
            self.cutting.push(Cutting { id, done: false });
            self.interrupt = true;
        }
        true
    }

    /// `claude` said something. (Told before anyone acts on what it said.)
    pub fn alive(&mut self, now_ms: u64) {
        self.last_ms = now_ms;
        self.quiet_ms = now_ms;
    }

    /// What it said. Returns the messages that are forgotten, as it does not
    /// say which it took.
    pub fn heard(&mut self, msg: &Value) -> Vec<String> {
        let text = |k: &str| msg.get(k).and_then(Value::as_str);
        match (msg_type(msg), subtype(msg)) {
            ("command_lifecycle", _) => {
                self.names = true;
                let id = text("command_uuid").unwrap_or_default();
                match text("state") {
                    Some("started") => {
                        if let Some(k) = self.kept.iter_mut().find(|k| k.id == id) {
                            k.started = true;
                        }
                    }
                    Some("completed" | "cancelled") => {
                        if self.take(id) {
                            // Not in the conversation: there is no turn.
                            self.cutting.retain(|c| c.id != id);
                        }
                        let its = self.cutting.iter_mut().filter(|c| c.id == id);
                        its.for_each(|c| c.done = true);
                    }
                    _ => {}
                }
            }
            ("user", _) if msg.get("isReplay") == Some(&Value::Bool(true)) => {
                self.names |= self.take(text("uuid").unwrap_or_default());
            }
            ("system", "init") => self.turned = true,
            ("result", _) => {
                self.turned = true;
                self.cutting.clear();
                let ids = msg["user_message_uuids"].as_array();
                let names = |k: &Kept| {
                    msg["user_message_uuid"] == k.id
                        || ids.is_some_and(|ids| ids.iter().any(|id| *id == k.id))
                };
                for k in &mut self.kept {
                    k.passed |= k.cut || (k.written && names(k));
                }
                return self.forget();
            }
            _ => {}
        }
        Vec::new()
    }

    fn forget(&mut self) -> Vec<String> {
        if !self.turned || self.names {
            return Vec::new();
        }
        let kept = std::mem::take(&mut self.kept).into_iter();
        let (given, held) = kept.partition(|k| k.written);
        self.kept = held;
        ids(given)
    }

    fn take(&mut self, id: &str) -> bool {
        let Some(at) = self.kept.iter().position(|k| k.id == id) else {
            return false;
        };
        self.taken.push_back(self.kept.remove(at).id);
        if self.taken.len() > TAKEN {
            self.taken.pop_front();
        }
        true
    }

    /// Whether an idle `claude` can be stopped: not while it may be taking a
    /// message, as its turn would be lost with it.
    pub fn may_stop(&self, now_ms: u64) -> bool {
        let began = self.kept.iter().any(|k| k.started);
        let wait = if began { SILENT_MS } else { TAKE_MS };
        // (What was forgotten may wait there all the same.)
        let nothing = self.kept.is_empty() && (self.names || !self.turned)
            || self.shut && self.kept.iter().all(|k| !k.written);
        nothing || now_ms >= self.last_ms + wait
    }

    /// `claude` ended and said all it had to say.
    pub fn ended(&mut self) -> Left {
        let unsure = self.forget();
        // (The next one may be of another version.)
        (self.turned, self.names) = (false, false);
        self.close();
        for k in &mut self.kept {
            k.ended += u8::from(std::mem::take(&mut k.started));
        }
        let (over, rest) = std::mem::take(&mut self.kept)
            .into_iter()
            .partition(|k| k.ended >= TRIES);
        self.kept = rest;
        Left {
            given_up: ids(over),
            unsure,
        }
    }

    /// Nothing is for this `claude` any more, nor was given to the next.
    fn close(&mut self) {
        (self.open, self.interrupt) = (false, false);
        self.cutting.clear();
        for k in &mut self.kept {
            (k.written, k.cut, k.passed) = (false, false, false);
        }
    }

    /// What the next `claude`, opened at `at`, is given first. (An edit that
    /// came after it was started is not for it.)
    pub fn again(&mut self, at: Option<&str>, now_ms: u64) -> Vec<String> {
        self.close();
        self.last_ms = now_ms;
        (self.open, self.at) = (true, at.map(str::to_string));
        match self.next(true, now_ms) {
            Some(Next::Lines(lines)) => lines,
            _ => Vec::new(),
        }
    }

    /// The first lines for a `claude` that was opened on `opened`, and whether
    /// another one is needed after it. `None`: the chat has the conversation
    /// `wanted` since, and nothing of it is for this one.
    pub fn begin(
        &mut self,
        (opened, at): (&str, Option<&str>),
        wanted: &str,
        now_ms: u64,
    ) -> Option<(Vec<String>, bool)> {
        if opened != wanted {
            return None;
        }
        let again = self.again(at, now_ms);
        // Edited while it was started.
        let more = self.kept.iter().any(|k| !fits(k, at));
        Some((again, more))
    }

    /// All of them, for the next host.
    pub fn waiting(&self) -> Vec<Message> {
        let message = |k: &Kept| Message {
            id: k.id.clone(),
            line: k.line.clone(),
            edit: k.edit,
            at: k.at.clone(),
            go_on: None,
            stopped: k.stopped,
            held: self.shut && !k.written,
        };
        self.kept.iter().map(message).collect()
    }

    /// Another conversation: what was for the one before.
    pub fn clear(&mut self) -> Vec<String> {
        self.close();
        ids(std::mem::take(&mut self.kept))
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }
}

/// Whether it is for a `claude` that was opened at `at`.
fn fits(k: &Kept, at: Option<&str>) -> bool {
    k.at.is_none() || k.at.as_deref() == at
}

/// Whether a line for `claude` is of the server, not of the user.
pub(crate) fn is_signal(line: &str) -> bool {
    let msg: Value = serde_json::from_str(line).unwrap_or_default();
    orchestra::user_text(&msg).is_some_and(|text| orchestra::is_signal(&text))
}

fn ids(kept: Vec<Kept>) -> Vec<String> {
    kept.into_iter().map(|k| k.id).collect()
}

/// What a message to a host of an older build is known by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// (The same signal may be sent again.)
    pub id: Option<String>,
    pub text: String,
}

#[derive(Debug)]
struct Missing {
    words: Words,
    sent_ms: u64,
}

/// The messages a server gave a host of an older build and that have no echo,
/// by their text: only to tell when nothing is lost if that host starts again.
/// (A command is echoed in other words; those that never come expire.)
#[derive(Debug, Default)]
pub struct Echoes {
    missing: Vec<Missing>,
}

impl Echoes {
    pub fn sent(&mut self, words: Words, now_ms: u64) {
        if words.id.is_some() && self.missing.iter().any(|m| m.words.id == words.id) {
            return;
        }
        self.missing.push(Missing {
            words,
            sent_ms: now_ms,
        });
    }

    /// It did not go out after all.
    pub fn not_sent(&mut self, words: &Words) {
        if let Some(at) = self.missing.iter().rposition(|m| m.words == *words) {
            self.missing.remove(at);
        }
    }

    pub fn heard(&mut self, msg: &Value) {
        if is_user_turn(msg) {
            let text = orchestra::user_text(msg).unwrap_or_default();
            let same = |m: &Missing| m.words.text.trim() == text.trim();
            if let Some(at) = self.missing.iter().position(same) {
                self.missing.remove(at);
            }
        }
    }

    /// `claude` is idle since `idle_since`: how many echoes are not waited for
    /// any more.
    pub fn expire(&mut self, idle_since: u64, now_ms: u64) -> usize {
        let before = self.missing.len();
        self.missing
            .retain(|m| now_ms < m.sent_ms.max(idle_since) + SILENT_MS);
        before - self.missing.len()
    }

    pub fn is_empty(&self) -> bool {
        self.missing.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn given(ids: &[&str]) -> Sends {
        let mut s = Sends::default();
        for id in ids {
            assert!(s.give(id, &format!("line {id}"), 0));
        }
        s
    }

    #[test]
    fn one_that_was_interrupted_is_not_given_to_the_next_claude() {
        let mut s = given(&["a", "b"]);
        for state in ["queued", "started", "cancelled"] {
            s.heard(&json!({ "type": "command_lifecycle", "command_uuid": "a", "state": state }));
        }
        assert_eq!(s.again(None, 0), ["line b"]);
        assert!(!s.give("a", "line a", 0), "a new one needs a new uuid");
    }

    #[test]
    fn one_that_was_interrupted_before_it_began_is_stopped_when_it_begins() {
        let mut s = given(&["a", "b"]);
        assert!(s.stop("", 0));
        s.give("c", "line c", 0);
        // `claude` ends, or was not there: the next one is given it all the same,
        // as only `claude` can say what became of it.
        s.ended();
        assert_eq!(s.again(None, 0), ["line a", "line b"]);
        let stopped: Vec<bool> = s.waiting().iter().map(|m| m.stopped).collect();
        assert_eq!(stopped, [true, true, false], "the next host knows it too");
        assert!(!hears(&mut s, state("a", "queued")));
        assert_eq!(s.next(true, 0), None);
        assert!(hears(&mut s, state("a", "started")));
        assert_eq!(s.next(true, 0), Some(Next::Interrupt));
        assert_eq!(s.next(true, 0), None, "once");
        // It had begun: the interrupt itself reaches it, unless `claude` ends.
        let mut s = given(&["a"]);
        s.again(None, 0);
        hears(&mut s, state("a", "started"));
        s.stop("", 0);
        hears(&mut s, echo("a", "x"));
        assert_eq!(s.next(false, 0), None);
        let mut s = given(&["a"]);
        s.again(None, 0);
        hears(&mut s, state("a", "started"));
        s.stop("", 0);
        s.ended();
        s.again(None, 0);
        hears(&mut s, state("a", "started"));
        assert_eq!(s.next(true, 0), Some(Next::Interrupt));
        assert!(!Sends::default().stop("", 0));
        // An edit, which `claude` opens the conversation for.
        let mut s = Sends::default();
        s.edit("e", "line e", Some("at"));
        s.again(Some("at"), 0);
        s.stop("", 0);
        hears(&mut s, state("e", "started"));
        assert_eq!(s.next(true, 0), Some(Next::Interrupt));
    }

    /// Before and after, as the host's reader does it.
    fn hears(s: &mut Sends, msg: Value) -> bool {
        let stopped = s.is_stopped(&msg);
        s.heard(&msg);
        stopped
    }

    fn lines(s: &mut Sends, idle: bool, now_ms: u64) -> Vec<String> {
        match s.next(idle, now_ms) {
            Some(Next::Lines(lines)) => lines,
            Some(Next::Interrupt) => panic!("an interrupt"),
            None => Vec::new(),
        }
    }

    fn result() -> Value {
        json!({ "type": "result", "subtype": "success" })
    }

    /// A `claude` as it is: all that waits goes into one turn, and an interrupt
    /// ends all of that. Returns the turns, and whether each was interrupted.
    fn runs(s: &mut Sends, mut waits: Vec<String>) -> Vec<(Vec<String>, bool)> {
        let mut turns = Vec::new();
        while !waits.is_empty() {
            let turn = std::mem::take(&mut waits);
            let mut cut = false;
            let mut given = |s: &mut Sends, idle: bool| {
                while let Some(next) = s.next(idle, 0) {
                    match next {
                        Next::Interrupt => cut = true,
                        Next::Lines(more) => waits.extend(more),
                    }
                }
            };
            for line in &turn {
                let id = line.trim_start_matches("line ");
                hears(s, state(id, "started"));
                given(s, true);
                hears(s, echo(id, "x"));
                given(s, false);
            }
            hears(s, result());
            given(s, true);
            for line in &turn {
                hears(s, state(line.trim_start_matches("line "), "completed"));
            }
            given(s, true);
            turns.push((turn, cut));
        }
        turns
    }

    #[test]
    fn what_is_sent_after_an_interrupt_is_not_stopped_by_it() {
        let turn = |ids: &[&str], cut: bool| {
            let lines: Vec<String> = ids.iter().map(|id| format!("line {id}")).collect();
            (lines, cut)
        };
        // `claude` is down or starting, or has them and has not begun.
        for down in [true, false] {
            let mut s = Sends::default();
            let mut waits = Vec::new();
            if !down {
                s.again(None, 0);
            }
            for id in ["a", "b"] {
                s.give(id, &format!("line {id}"), 0);
                waits.extend(lines(&mut s, true, 0));
            }
            assert!(s.stop("", 0));
            for id in ["c", "d"] {
                s.give(id, &format!("line {id}"), 0);
                waits.extend(lines(&mut s, true, 0));
            }
            if down {
                waits = s.again(None, 0);
            }
            assert_eq!(waits, ["line a", "line b"]);
            let turns = runs(&mut s, waits);
            assert_eq!(turns, [turn(&["a", "b"], true), turn(&["c", "d"], false)]);
            assert!(s.is_empty());
        }
    }

    /// `a` was interrupted before it began, `c` came after that.
    fn holding() -> Sends {
        let mut s = given(&["a"]);
        s.stop("", 0);
        s.give("c", "line c", 0);
        assert_eq!(s.again(None, 0), ["line a"]);
        assert!(lines(&mut s, true, 0).is_empty());
        s
    }

    #[test]
    fn what_is_held_back_is_given_in_the_end() {
        // The turn ended, and `claude` was not told yet: the interrupt would
        // hit the next one.
        let mut s = holding();
        hears(&mut s, state("a", "started"));
        hears(&mut s, echo("a", "x"));
        assert_eq!(s.clone().next(false, 0), Some(Next::Interrupt));
        hears(&mut s, result());
        assert_eq!(lines(&mut s, true, 0), ["line c"]);
        // No turn came of it.
        for end in ["completed", "cancelled"] {
            let mut s = holding();
            hears(&mut s, state("a", "started"));
            hears(&mut s, state("a", end));
            assert_eq!(lines(&mut s, true, 0), ["line c"], "{end}");
        }
        // `claude` ends in the turn, or before it.
        let mut s = holding();
        s.ended();
        assert_eq!(s.again(None, 0), ["line a"]);
        hears(&mut s, state("a", "started"));
        hears(&mut s, echo("a", "x"));
        s.ended();
        assert_eq!(s.again(None, 0), ["line c"]);
        // The next host gets both.
        let left = holding().waiting();
        let ids: Vec<&str> = left.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
        // One that names no message: only what it was given is forgotten.
        let mut s = holding();
        s.heard(&json!({ "type": "system", "subtype": "init" }));
        assert_eq!(s.heard(&result()), ["a"]);
        assert_eq!(lines(&mut s, true, 0), ["line c"]);
        // It says nothing more.
        let mut s = holding();
        assert!(lines(&mut s, true, SILENT_MS - 1).is_empty());
        assert_eq!(lines(&mut s, true, SILENT_MS), ["line c"]);
    }

    #[test]
    fn an_edit_goes_before_what_was_interrupted() {
        let mut s = given(&["a"]);
        s.stop("", 0);
        s.edit("e", "line e", Some("at"));
        s.give("c", "line c", 0);
        // Alone, and `claude`s that end on `a` say nothing against the edit.
        assert_eq!(s.again(Some("at"), 0), ["line e"]);
        assert!(lines(&mut s, true, 0).is_empty());
        hears(&mut s, state("e", "started"));
        hears(&mut s, echo("e", "x"));
        assert!(lines(&mut s, false, 0).is_empty(), "its turn runs");
        hears(&mut s, result());
        assert_eq!(lines(&mut s, true, 0), ["line a"]);
        for given_up in [&[][..], &[], &["a"]] {
            hears(&mut s, state("a", "started"));
            assert_eq!(s.ended().given_up, given_up);
            s.again(None, 0);
        }
        // Interrupted as well: first all the same.
        let mut s = given(&["a"]);
        s.edit("e", "line e", Some("at"));
        s.stop("", 0);
        assert_eq!(s.again(Some("at"), 0), ["line e"]);
        assert_eq!(lines(&mut s, true, 0), ["line a"]);
        // One whose line was not written is not begun.
        let mut s = given(&["a"]);
        s.edit("e", "line e", Some("at"));
        for _ in 0..TRIES {
            assert_eq!(s.again(None, 0), ["line a"]);
            assert!(s.ended().given_up.is_empty());
        }
    }

    #[test]
    fn an_interrupt_is_not_for_what_the_user_did_not_send() {
        let line =
            |text: &str| json!({ "type": "user", "message": { "content": text } }).to_string();
        let signal = line("[deck:worker-events] w1 done (event e1)");
        let mut s = Sends::default();
        s.give("signal", &signal, 0);
        s.give("go on", &line("go on"), 0);
        assert!(!s.stop("go on", 0));
        s.give("a", &line("a"), 0);
        assert!(s.stop("go on", 0));
        let stopped: Vec<bool> = s.waiting().iter().map(|m| m.stopped).collect();
        assert_eq!(stopped, [false, false, true]);
        // Nor are they in the turn that it ends.
        assert_eq!(s.again(None, 0), [line("a")]);
        hears(&mut s, state("a", "started"));
        hears(&mut s, state("a", "cancelled"));
        assert_eq!(lines(&mut s, true, 0), [signal, line("go on")]);
    }

    #[test]
    fn a_claude_on_the_conversation_of_before_is_given_nothing() {
        let mut s = given(&["a"]);
        // The first message was edited while `claude` was started.
        s.edit("b", "line b", None);
        assert_eq!(s.begin(("old", None), "new", 0), None);
        assert_eq!(kept(&s), ["b", "a"]);
        let (lines, more) = s.begin(("new", None), "new", 0).unwrap();
        assert!(lines == ["line b", "line a"] && !more);
        // A later one, in the same conversation.
        s.edit("c", "line c", Some("cut"));
        assert!(s.begin(("new", None), "new", 0).unwrap().1);
    }

    #[test]
    fn the_next_host_gets_what_is_kept() {
        let mut s = given(&["a", "b"]);
        s.edit("c", "line c", Some("cut"));
        s.heard(&json!({ "type": "command_lifecycle", "command_uuid": "a", "state": "completed" }));
        let left = s.waiting();
        let ids: Vec<&str> = left.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["c", "b"]);
        assert!(left[0].edit && left[0].at.as_deref() == Some("cut") && !left[1].edit);
        // It may have got one from the server as well.
        let mut next = given(&["b"]);
        assert!(!next.give("b", "line b", 0));
    }

    #[test]
    fn the_next_attempt_gets_what_was_not_taken_once() {
        let mut s = given(&["a", "b"]);
        s.heard(&json!({ "type": "user", "isReplay": true, "uuid": "a" }));
        s.give("c", "line c", 0);
        s.edit("e", "line e", Some("at"));
        assert_eq!(s.moves_on(), ["e"]);
        let (first, more) = s.begin(("new", None), "new", 0).unwrap();
        assert!(first == ["line b", "line c"] && !more);
        assert!(lines(&mut s, true, 0).is_empty());
        assert_eq!(s.resume_at(), None);
    }

    #[test]
    fn nothing_is_given_before_it_may_be() {
        let mut s = given(&["a"]);
        s.shut(true);
        assert!(s.begin(("x", None), "x", 0).unwrap().0.is_empty());
        s.give("b", "line b", 0);
        assert!(!s.ready(true, SILENT_MS) && lines(&mut s, true, SILENT_MS).is_empty());
        assert!(s.may_stop(0), "it takes nothing");
        assert!(s.waiting().iter().all(|m| m.held), "the next host is told");
        s.shut(false);
        assert_eq!(lines(&mut s, true, 0), ["line a", "line b"]);
        assert!(s.waiting().iter().all(|m| !m.held) && !s.may_stop(0));
        // Shut while one is being taken: that one is out.
        s.shut(true);
        s.give("c", "line c", 0);
        assert!(lines(&mut s, true, 0).is_empty());
        let held: Vec<bool> = s.waiting().iter().map(|m| m.held).collect();
        assert_eq!(held, [false, false, true]);
    }

    fn kept(s: &Sends) -> Vec<&str> {
        s.kept.iter().map(|k| k.id.as_str()).collect()
    }

    fn state(id: &str, state: &str) -> Value {
        json!({ "type": "command_lifecycle", "command_uuid": id, "state": state })
    }

    fn echo(id: &str, text: &str) -> Value {
        json!({ "type": "user", "uuid": id, "isReplay": true, "message": { "role": "user", "content": text } })
    }

    #[test]
    fn a_message_is_taken_by_its_uuid() {
        let mut s = given(&["a", "b", "c"]);
        s.alive(1);
        for id in ["a", "b", "c"] {
            s.heard(&state(id, "queued"));
        }
        // (A command waits for the turn's end, a later message does not.)
        s.heard(&echo("c", "yes"));
        assert_eq!(kept(&s), ["a", "b"]);
        s.heard(&echo("other", "yes"));
        s.heard(&json!({ "type": "result", "result": "yes" }));
        s.heard(&state("a", "started"));
        assert_eq!(kept(&s), ["a", "b"], "begun is not written down");
        // One that a hook blocked has no echo.
        s.heard(&state("a", "completed"));
        assert_eq!(kept(&s), ["b"]);
        // Kept once, and not given again when it was taken.
        assert!(!s.give("b", "line b", 2) && !s.give("c", "line c", 2));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn claude_is_not_stopped_while_it_may_take_a_message() {
        let mut s = given(&["a"]);
        s.alive(10);
        s.heard(&state("a", "queued"));
        // A turn ended after a long silence: now it takes the next message.
        assert!(s.may_stop(100_000));
        s.alive(100_000);
        assert!(!s.may_stop(100_000) && !s.may_stop(100_000 + TAKE_MS - 1));
        assert!(s.may_stop(100_000 + TAKE_MS));
        // It is at it (a slow hook, a summary), but not for ever.
        s.heard(&state("a", "started"));
        assert!(!s.may_stop(100_000 + TAKE_MS));
        assert!(s.may_stop(100_000 + SILENT_MS));
        s.heard(&echo("a", "x"));
        assert!(s.may_stop(100_000));
    }

    #[test]
    fn the_next_claude_gets_what_was_not_taken() {
        let mut s = given(&["a", "b"]);
        s.alive(1);
        s.heard(&state("a", "started"));
        assert!(s.edit("edited", "line edited", None).is_empty());
        assert_eq!(s.ended(), Left::default());
        assert_eq!(s.again(None, 50), ["line edited", "line a", "line b"]);
        assert!(!s.may_stop(51));
        // The last one had written it down: said again, and nothing runs.
        s.alive(52);
        s.heard(&echo("a", "x"));
        assert_eq!(kept(&s), ["edited", "b"]);
        assert_eq!(s.clear(), ["edited", "b"]);
        assert!(s.is_empty());
    }

    #[test]
    fn only_a_message_that_claudes_end_on_is_given_up() {
        let mut s = given(&["bad", "good"]);
        // It does not start, or ends on something else.
        for _ in 0..10 {
            assert_eq!(s.ended(), Left::default());
        }
        for given_up in [&[][..], &[], &["bad"]] {
            s.heard(&state("bad", "started"));
            assert_eq!(s.ended().given_up, given_up);
        }
        assert_eq!(kept(&s), ["good"]);
    }

    #[test]
    fn an_edit_keeps_its_place_until_it_is_taken() {
        let mut s = given(&["a"]);
        s.edit("e1", "line e1", Some("m1"));
        assert_eq!(s.edit("e2", "line e2", Some("m2")), ["e1"]);
        // The `claude` that was open is not to blame, and one that was already
        // starting elsewhere does not get it.
        s.ended();
        assert_eq!(s.again(None, 0), ["line a"]);
        s.ended();
        for given_up in [&[][..], &[], &["e2"]] {
            assert_eq!(s.resume_at().as_deref(), Some("m2"));
            assert_eq!(s.again(Some("m2"), 0), ["line e2", "line a"]);
            assert_eq!(s.ended().given_up, given_up);
        }
        // Given up, or taken: the conversation is opened as it is.
        assert_eq!(s.resume_at(), None);
        s.edit("e3", "line e3", Some("m3"));
        s.heard(&echo("e3", "x"));
        assert_eq!(s.resume_at(), None);
        assert_eq!(kept(&s), ["a"]);
    }

    #[test]
    fn a_claude_that_names_no_message_is_given_none_again() {
        let init = json!({ "type": "system", "subtype": "init" });
        let mut s = given(&["a", "b"]);
        s.again(None, 0);
        // One that has begun no turn has taken none.
        s.heard(&json!({ "type": "control_response" }));
        assert_eq!(s.ended(), Left::default());
        s.again(None, 0);
        s.heard(&init);
        s.heard(&echo("its own", "x"));
        assert_eq!(s.heard(&json!({ "type": "result" })), ["a", "b"]);
        assert!(s.is_empty() && !s.may_stop(TAKE_MS - 1) && s.may_stop(TAKE_MS));
        s.give("c", "line c", 0);
        assert_eq!(lines(&mut s, true, 0), ["line c"]);
        s.heard(&init);
        assert_eq!(s.ended().unsure, ["c"]);
        // One that names them needs no such guess.
        s.give("d", "line d", 0);
        s.again(None, 0);
        s.heard(&state("d", "queued"));
        s.heard(&init);
        assert!(s.heard(&json!({ "type": "result" })).is_empty());
        assert_eq!(s.ended(), Left::default());
        assert_eq!(kept(&s), ["d"]);
        // An older one after it does.
        s.again(None, 0);
        s.heard(&init);
        assert_eq!(s.heard(&json!({ "type": "result" })), ["d"]);
    }

    fn words(text: &str) -> Words {
        Words {
            id: None,
            text: text.into(),
        }
    }

    #[test]
    fn an_older_host_echoes_by_text() {
        let mut e = Echoes::default();
        for text in ["yes", "yes", "no"] {
            e.sent(words(text), 0);
        }
        e.heard(&echo("", "yes"));
        e.heard(&json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "content": "yes" }, { "type": "text", "text": "yes" } ] } }));
        assert_eq!(e.missing.len(), 2);
        e.not_sent(&words("no"));
        e.heard(&json!({ "type": "user", "message": { "content": [{ "type": "text", "text": "yes" }] } }));
        assert!(e.is_empty());
        // The same signal again is one message.
        let signal = Words {
            id: Some("s".into()),
            text: "signal".into(),
        };
        e.sent(signal.clone(), 0);
        e.sent(signal, 60_000);
        assert_eq!(e.missing.len(), 1);
    }

    #[test]
    fn an_echo_that_never_comes_expires() {
        let mut e = Echoes::default();
        e.sent(words("/model x"), 1_000);
        // Two minutes of rest, after the message and after the last turn.
        assert_eq!(e.expire(0, SILENT_MS), 0);
        assert_eq!(e.expire(5_000, 1_000 + SILENT_MS), 0);
        assert_eq!(e.expire(0, 1_000 + SILENT_MS), 1);
        assert_eq!(e.expire(0, 1_000 + SILENT_MS), 0);
        assert!(e.is_empty());
    }
}
