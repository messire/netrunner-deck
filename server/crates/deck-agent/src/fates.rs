//! What became of the messages an agent was given, by their uuid, as far as
//! its host's events say it: a client that hears nothing of one asks.
//!
//! `claude` says a message again when it takes it (`echoes`), and tells with
//! `command_lifecycle` that it has read one, began with it, and is done with
//! it (`completed`, or `cancelled` when it was interrupted). Done without
//! having said it again, it is not in the conversation: a hook blocked it, or
//! was interrupted while it looked at it. Messages that waited together are
//! each said again, and go in as one that has the last one's uuid; if a hook
//! blocks one of them, none goes in and the last is not said again.
//! (Measured with 2.1.354.)

use std::collections::VecDeque;

use serde_json::Value;

use crate::{message_ids, msg_type};

/// How many messages of an agent are remembered.
const KEPT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// The host has it; its `claude` has said nothing of it.
    Given,
    /// `claude` has it and is not done with it.
    Begun,
    /// `claude` is done with it, and it is not in the conversation.
    Passed,
    /// The host said that no `claude` will get it.
    Dropped,
    Taken,
}

impl Fate {
    pub fn name(self) -> &'static str {
        match self {
            Fate::Given => "given",
            Fate::Begun => "begun",
            Fate::Passed => "passed",
            Fate::Dropped => "dropped",
            Fate::Taken => "taken",
        }
    }
}

/// The newest messages of one agent, oldest first.
#[derive(Debug, Default)]
pub struct Fates(VecDeque<(String, Fate)>);

impl Fates {
    pub fn of(&self, id: &str) -> Option<Fate> {
        self.0.iter().find(|(i, _)| i == id).map(|(_, fate)| *fate)
    }

    /// The host is given a message. (It drops one that `claude` has had.)
    pub fn given(&mut self, id: &str) {
        self.set(id, Fate::Given, |was| was == Fate::Dropped);
    }

    pub fn heard(&mut self, msg: &Value) {
        let text = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or_default();
        match (msg_type(msg), text("state")) {
            ("user", _) if msg.get("isReplay") == Some(&Value::Bool(true)) => {
                self.set(text("uuid"), Fate::Taken, |_| true);
            }
            ("result", _) => self.ended(msg),
            ("command_lifecycle", "completed" | "cancelled") => {
                self.set(text("command_uuid"), Fate::Passed, |was| was != Fate::Taken);
            }
            ("command_lifecycle", "queued" | "started") => {
                self.set(text("command_uuid"), Fate::Begun, |was| was != Fate::Taken);
            }
            // Its host keeps what this `claude` did not take, for the next one.
            ("deck_host", "running" | "exited") => {
                for (_, fate) in &mut self.0 {
                    if *fate == Fate::Begun {
                        *fate = Fate::Given;
                    }
                }
            }
            _ => {}
        }
        for id in message_ids(msg, "dropped") {
            self.set(&id, Fate::Dropped, |was| was != Fate::Taken);
        }
    }

    /// A turn ended. Its `result` names the message it began with (the last one
    /// of a merged batch): when that is known and was not said again, none of
    /// its messages went in.
    fn ended(&mut self, result: &Value) {
        let last = result.get("user_message_uuid").and_then(Value::as_str);
        if last
            .and_then(|id| self.of(id))
            .is_none_or(|fate| fate == Fate::Taken)
        {
            return;
        }
        let all = result.get("user_message_uuids").and_then(Value::as_array);
        for id in all.into_iter().flatten().filter_map(Value::as_str) {
            self.set(id, Fate::Passed, |_| true);
        }
    }

    /// Another host has the agent: what the one before kept may be gone.
    pub fn new_host(&mut self) {
        let open = |fate: Fate| matches!(fate, Fate::Given | Fate::Begun);
        self.0.retain(|(_, fate)| !open(*fate));
    }

    fn set(&mut self, id: &str, fate: Fate, over: impl Fn(Fate) -> bool) {
        if id.is_empty() {
            return;
        }
        if let Some((_, was)) = self.0.iter_mut().find(|(i, _)| i == id) {
            if over(*was) {
                *was = fate;
            }
            return;
        }
        self.0.push_back((id.to_string(), fate));
        if self.0.len() > KEPT {
            self.0.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn lifecycle(id: &str, state: &str) -> Value {
        json!({ "type": "command_lifecycle", "command_uuid": id, "state": state })
    }

    fn echo(id: &str) -> Value {
        json!({ "type": "user", "isReplay": true, "uuid": id })
    }

    #[test]
    fn a_message_goes_from_the_host_to_the_conversation() {
        let mut f = Fates::default();
        assert_eq!(f.of("a"), None);
        f.given("a");
        assert_eq!(f.of("a"), Some(Fate::Given));
        f.heard(&lifecycle("a", "queued"));
        f.heard(&lifecycle("a", "started"));
        assert_eq!(f.of("a"), Some(Fate::Begun));
        f.heard(&echo("a"));
        f.heard(&lifecycle("a", "completed"));
        f.given("a");
        assert_eq!(f.of("a"), Some(Fate::Taken));
        // Of one that the server before had passed on.
        f.heard(&echo("b"));
        assert_eq!(f.of("b"), Some(Fate::Taken));
    }

    #[test]
    fn one_that_claude_is_done_with_was_blocked_unless_it_says_it_later() {
        let mut f = Fates::default();
        f.given("a");
        f.heard(&lifecycle("a", "started"));
        f.heard(&lifecycle("a", "completed"));
        f.given("a");
        assert_eq!(f.of("a"), Some(Fate::Passed), "the host takes no id twice");
        f.heard(&echo("a"));
        assert_eq!(f.of("a"), Some(Fate::Taken));
    }

    #[test]
    fn one_that_was_interrupted_before_it_was_said_again_is_done_with() {
        let mut f = Fates::default();
        for id in ["a", "b"] {
            f.given(id);
            f.heard(&lifecycle(id, "started"));
        }
        f.heard(&echo("b"));
        for id in ["a", "b"] {
            f.heard(&lifecycle(id, "cancelled"));
        }
        assert_eq!(
            (f.of("a"), f.of("b")),
            (Some(Fate::Passed), Some(Fate::Taken))
        );
    }

    #[test]
    fn a_hook_that_blocks_one_of_a_batch_blocks_them_all() {
        let result = json!({ "type": "result", "user_message_uuid": "c",
            "user_message_uuids": ["a", "b", "c"] });
        let batch = |said: &[&str]| {
            let mut f = Fates::default();
            for id in ["a", "b", "c"] {
                f.given(id);
                f.heard(&lifecycle(id, "started"));
            }
            for id in said {
                f.heard(&echo(id));
            }
            f.heard(&result);
            ["a", "b", "c"].map(|id| f.of(id).unwrap())
        };
        assert_eq!(batch(&["a", "b"]), [Fate::Passed; 3]);
        assert_eq!(batch(&["a", "b", "c"]), [Fate::Taken; 3]);
        // A new server is told of the end alone: it knows nothing of them.
        let mut new = Fates::default();
        new.heard(&result);
        assert_eq!(new.of("a"), None);
    }

    #[test]
    fn a_claude_or_a_host_that_ended_has_nothing_of_it() {
        let mut f = Fates::default();
        for id in ["a", "b", "c"] {
            f.given(id);
        }
        f.heard(&lifecycle("a", "started"));
        f.heard(&json!({ "type": "deck_host", "state": "exited" }));
        assert_eq!(f.of("a"), Some(Fate::Given));
        f.heard(&crate::proto::dropped(&["b".to_string()], "why"));
        assert_eq!(f.of("b"), Some(Fate::Dropped));
        f.heard(&echo("c"));
        f.new_host();
        let now = ["a", "b", "c"].map(|id| f.of(id));
        assert_eq!(now, [None, Some(Fate::Dropped), Some(Fate::Taken)]);
        f.given("b");
        assert_eq!(f.of("b"), Some(Fate::Given));
    }

    #[test]
    fn the_oldest_are_forgotten() {
        let mut f = Fates::default();
        for i in 0..=KEPT {
            f.given(&i.to_string());
        }
        assert_eq!((f.of("0"), f.of("1")), (None, Some(Fate::Given)));
    }
}
