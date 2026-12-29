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

#[derive(Debug, Default)]
struct Kept {
    id: String,
    line: String,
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
    /// ... and this `claude` has been told since it began.
    cut: bool,
}

/// A host's messages that its `claude` has not taken, oldest first: the next
/// one gets them.
#[derive(Debug, Default)]
pub struct Sends {
    kept: Vec<Kept>,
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
    /// A message for `claude`; `false`: it was given before.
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

    /// Where the next `claude` opens the conversation, until it has taken the
    /// edited message.
    pub fn resume_at(&self) -> Option<String> {
        self.kept.iter().find_map(|k| k.at.clone())
    }

    /// The user interrupts, and no turn runs: that is for what `claude` has not
    /// begun with. It may read the interrupt too early, or not at all while it is
    /// started again; so it is told once it begins with one of these. Says whether
    /// there are any.
    pub fn stop(&mut self) -> bool {
        for k in &mut self.kept {
            // (An edit counts as begun before `claude` says so.)
            (k.stopped, k.cut) = (true, k.started && k.at.is_none());
        }
        !self.kept.is_empty()
    }

    /// The same for one that another host was given.
    pub fn stop_one(&mut self, id: &str) {
        self.kept
            .iter_mut()
            .filter(|k| k.id == id)
            .for_each(|k| k.stopped = true);
    }

    /// Whether what it says (before [`Self::heard`]) is of a message that the user
    /// had interrupted. `Some(true)`: `claude` is to be told, once.
    pub fn is_stopped(&mut self, msg: &Value) -> Option<bool> {
        let id = match msg_type(msg) {
            "command_lifecycle" if msg["state"] == "started" => &msg["command_uuid"],
            // (An older one says no more than this.)
            "user" if msg["isReplay"] == true => &msg["uuid"],
            _ => return None,
        };
        let stopped = |k: &&mut Kept| k.stopped && *id == k.id;
        let k = self.kept.iter_mut().find(stopped)?;
        Some(!std::mem::replace(&mut k.cut, true))
    }

    /// `claude` said something. (Told before anyone acts on what it said.)
    pub fn alive(&mut self, now_ms: u64) {
        self.last_ms = now_ms;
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
                        self.take(id);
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
                return self.forget();
            }
            _ => {}
        }
        Vec::new()
    }

    fn forget(&mut self) -> Vec<String> {
        if self.turned && !self.names {
            self.clear()
        } else {
            Vec::new()
        }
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
        let nothing = self.kept.is_empty() && (self.names || !self.turned);
        nothing || now_ms >= self.last_ms + wait
    }

    /// `claude` ended and said all it had to say.
    pub fn ended(&mut self) -> Left {
        let unsure = self.forget();
        // (The next one may be of another version.)
        (self.turned, self.names) = (false, false);
        for k in &mut self.kept {
            k.ended += u8::from(std::mem::take(&mut k.started));
            k.cut = false;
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

    /// What the next `claude`, opened at `at`, is given first. (An edit that
    /// came after it was started is not for it.)
    pub fn again(&mut self, at: Option<&str>, now_ms: u64) -> Vec<String> {
        self.last_ms = now_ms;
        let its = |k: &&mut Kept| k.at.is_none() || k.at.as_deref() == at;
        let lines = self.kept.iter_mut().filter(its).map(|k| {
            // It may end because it knows no such place.
            k.started = k.at.is_some();
            k.line.clone()
        });
        lines.collect()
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
        let more = again.len() < self.kept.len();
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
        };
        self.kept.iter().map(message).collect()
    }

    /// Another conversation: what was for the one before.
    pub fn clear(&mut self) -> Vec<String> {
        ids(std::mem::take(&mut self.kept))
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }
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
        assert!(s.stop());
        s.give("c", "line c", 0);
        // `claude` ends, or was not there: the next one is given it all the same,
        // as only `claude` can say what became of it.
        s.ended();
        assert_eq!(s.again(None, 0), ["line a", "line b", "line c"]);
        let stopped: Vec<bool> = s.waiting().iter().map(|m| m.stopped).collect();
        assert_eq!(stopped, [true, true, false], "the next host knows it too");
        let begins = |s: &mut Sends, msg: Value| {
            let stopped = s.is_stopped(&msg);
            s.heard(&msg);
            stopped
        };
        assert_eq!(begins(&mut s, state("a", "queued")), None);
        assert_eq!(begins(&mut s, state("a", "started")), Some(true));
        // Once: by its echo another one may be next.
        assert_eq!(begins(&mut s, echo("a", "x")), Some(false));
        assert_eq!(begins(&mut s, echo("b", "x")), Some(true));
        // Sent after the interrupt.
        assert_eq!(begins(&mut s, state("c", "started")), None);
        // It had begun: the interrupt itself reaches it, unless `claude` ends.
        s.stop();
        assert_eq!(s.is_stopped(&echo("c", "x")), Some(false));
        s.ended();
        assert_eq!(s.is_stopped(&state("c", "started")), Some(true));
        assert!(!Sends::default().stop());
        // An edit, which `claude` opens the conversation for.
        let mut s = Sends::default();
        s.edit("e", "line e", Some("at"));
        s.again(Some("at"), 0);
        s.stop();
        assert_eq!(s.is_stopped(&state("e", "started")), Some(true));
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
        // One that has begun no turn has taken none.
        s.heard(&json!({ "type": "control_response" }));
        assert_eq!(s.ended(), Left::default());
        s.heard(&init);
        s.heard(&echo("its own", "x"));
        assert_eq!(s.heard(&json!({ "type": "result" })), ["a", "b"]);
        assert!(s.is_empty() && !s.may_stop(TAKE_MS - 1) && s.may_stop(TAKE_MS));
        s.give("c", "line c", 0);
        s.heard(&init);
        assert_eq!(s.ended().unsure, ["c"]);
        // One that names them needs no such guess.
        s.give("d", "line d", 0);
        s.heard(&state("d", "queued"));
        s.heard(&init);
        assert!(s.heard(&json!({ "type": "result" })).is_empty());
        assert_eq!(s.ended(), Left::default());
        assert_eq!(kept(&s), ["d"]);
        // An older one after it does.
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
