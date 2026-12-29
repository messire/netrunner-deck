//! What became of the messages an agent was given, by their uuid, as far as
//! its host's events say it: a client that hears nothing of one asks.
//!
//! `claude` says a message again when it takes it (`echoes`), and tells with
//! `command_lifecycle` that it has read one, began with it, and is done with
//! it. Done without having said it again means that a hook blocked it, or that
//! it went into the conversation together with another one.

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
    /// `claude` is done with it and never said it again.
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
            ("command_lifecycle", "completed") => {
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
