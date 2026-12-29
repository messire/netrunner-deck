//! Whose limit a chat's `claude` reports, and whether that is news: what the
//! server tells AUTO-SWITCH (ADR 0007).

use serde_json::Value;

use crate::meter::{limit_reached, Meter};
use crate::owed::Owed;
use crate::provider::Outcome;
use crate::{Status, Tracker};

/// A session was refused at the plan's limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The email of the account its `claude` started on.
    pub account: String,
    /// The reset (unix ms) of that account's 5-hour or weekly window, if said.
    pub until_ms: Option<u64>,
}

/// The login a chat's `claude` runs on.
#[derive(Debug, Default)]
pub struct Login {
    /// As its host read it when it started this `claude`.
    account: Option<String>,
    /// Events up to this one had reached a server before the host connected:
    /// what they say is known.
    old_seq: u64,
    /// The machine's login changed since, and this `claude` still runs on the
    /// one before (`Some(true)`: AUTO-SWITCH changed it).
    left: Option<bool>,
}

impl Login {
    /// The host connected; `sent_seq` is the last event it had ever sent.
    pub fn linked(&mut self, sent_seq: u64) {
        self.old_seq = sent_seq;
    }

    /// Not said to a server before the host connected.
    pub fn is_news(&self, seq: u64) -> bool {
        seq > self.old_seq
    }

    /// The machine's login changed.
    pub fn changed(&mut self, by_auto_switch: bool) {
        self.left = Some(by_auto_switch);
    }

    /// AUTO-SWITCH moved the machine off the login this `claude` runs on: a
    /// turn that login cuts now goes on after the restart.
    pub fn left_behind(&self) -> bool {
        self.left == Some(true)
    }

    /// Takes in one event, after `meter` did. A refusal is news if the host
    /// had not sent it to any server before; it counts against the account
    /// this `claude` started on, whatever the machine's login is now. Not
    /// known which: against none.
    pub fn observe(&mut self, seq: u64, msg: &Value, meter: &Meter) -> Option<Refusal> {
        let text = |key: &str| msg.get(key).and_then(Value::as_str);
        if text("type") == Some("deck_host") && text("state") == Some("running") {
            self.account = text("account").map(str::to_string);
            self.left = None;
        }
        limit_reached(msg)?;
        Some(Refusal {
            account: self.account.clone().filter(|_| self.is_news(seq))?,
            until_ms: meter.account_resets_at.map(|s| s.saturating_mul(1000)),
        })
    }
}

/// Why the program that says this cannot go on, as a word of
/// `provider::Fault`. The outcome is the word of the other providers. Of
/// Claude's own it is a lost login: with its limit AUTO-SWITCH goes on first
/// ([`was_cut`]).
pub fn fault_of(msg: &Value) -> Option<&'static str> {
    let kind = msg.get("type").and_then(Value::as_str);
    if kind == Some("assistant") && crate::state::login_refused(msg) == Some(true) {
        return Some("auth");
    }
    match Outcome::of(msg)? {
        Outcome::Limit => Some("limit"),
        Outcome::Auth => Some("auth"),
        _ => None,
    }
}

/// The turn that ends with this did what it was asked.
pub fn went_well(msg: &Value) -> bool {
    if msg.get("type").and_then(Value::as_str) != Some("result") {
        return false;
    }
    match Outcome::of(msg) {
        Some(outcome) => outcome == Outcome::Completed,
        // Claude's own.
        None => crate::state::turn_error(msg).is_none(),
    }
}

/// The limit ended the last turn, and nothing goes on with it by itself.
pub fn was_cut(chat: &Tracker, owed: &Owed) -> bool {
    chat.meter.limit_hit && !owed.continue_pending && chat.status() == Status::Idle
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto;
    use serde_json::json;

    /// A chat as the server sees it: its events are numbered from 1.
    #[derive(Default)]
    struct Chat(Login, Tracker, u64);

    impl Chat {
        fn says(&mut self, msg: Value) -> Option<Refusal> {
            self.2 += 1;
            self.1.observe(&msg);
            self.0.observe(self.2, &msg, &self.1.meter)
        }
        fn starts(&mut self, account: Option<&str>) {
            assert_eq!(self.says(proto::running("s", account)), None);
        }
    }

    #[test]
    fn a_turn_that_the_limit_cut_goes_elsewhere_unless_it_goes_on() {
        let (mut chat, mut owed) = (Tracker::default(), Owed::default());
        assert!(!was_cut(&chat, &owed));
        chat.observe(&json!({"type":"result","is_error":true,"api_error_status":429}));
        assert!(was_cut(&chat, &owed));
        owed.continue_pending = true;
        assert!(!was_cut(&chat, &owed));
        owed.continue_pending = false;
        chat.observe(&json!({"type":"user","message":{"role":"user","content":"go on"}}));
        assert!(!was_cut(&chat, &owed), "it works again");
    }

    #[test]
    fn a_lost_login_and_another_providers_refusal_are_faults() {
        let lost = json!({"type":"assistant","error":"authentication_failed"});
        assert_eq!(fault_of(&lost), Some("auth"));
        // AUTO-SWITCH may have another account.
        assert_eq!(
            fault_of(&json!({"type":"assistant","error":"rate_limit"})),
            None
        );
        assert_eq!(fault_of(&json!({"type":"result","is_error":true})), None);
        let end = |outcome: &str| json!({"type":"result","deck_outcome":outcome});
        assert_eq!(fault_of(&end("limit")), Some("limit"));
        assert_eq!(fault_of(&end("auth")), Some("auth"));
        for none in ["completed", "lost"] {
            assert_eq!(fault_of(&end(none)), None);
        }
    }

    #[test]
    fn only_a_completed_turn_went_well() {
        let end = |outcome: &str| json!({"type":"result","deck_outcome":outcome});
        assert!(went_well(&end("completed")));
        for no in ["limit", "auth", "failed", "interrupted", "lost"] {
            assert!(!went_well(&end(no)), "{no}");
        }
        let claude = |error: bool| json!({"type":"result","subtype":"success","is_error":error});
        assert!(went_well(&claude(false)) && !went_well(&claude(true)));
        assert!(!went_well(&json!({"type":"assistant"})));
    }

    fn rejected(kind: &str, at: u64) -> Value {
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":kind,"resetsAt":at}})
    }
    fn refused(account: &str, until_ms: Option<u64>) -> Option<Refusal> {
        let account = account.to_string();
        Some(Refusal { account, until_ms })
    }

    #[test]
    fn a_chat_refused_at_its_first_message_is_news() {
        let mut chat = Chat::default();
        chat.0.linked(0);
        chat.starts(Some("a@x"));
        assert_eq!(
            chat.says(rejected("five_hour", 7)),
            refused("a@x", Some(7000))
        );
        // What follows says no time: the same limit.
        let result = json!({"type":"result","is_error":true,"api_error_status":429});
        assert_eq!(chat.says(result), refused("a@x", Some(7000)));
    }

    #[test]
    fn what_a_host_repeats_when_it_connects_is_none() {
        let mut chat = Chat::default();
        // A server that restarted: three events were sent to the one before,
        // the fourth happened while there was none.
        chat.0.linked(3);
        assert!(!chat.0.is_news(3) && chat.0.is_news(4));
        chat.starts(Some("a@x"));
        assert_eq!(chat.says(rejected("five_hour", 7)), None);
        assert_eq!(
            chat.says(json!({"type":"result","api_error_status":429})),
            None
        );
        let again = json!({"type":"assistant","error":"rate_limit"});
        assert_eq!(chat.says(again), refused("a@x", Some(7000)));
    }

    #[test]
    fn a_refusal_counts_against_the_account_claude_started_on() {
        let mut chat = Chat::default();
        chat.starts(Some("a@x"));
        chat.0.changed(true);
        assert!(chat.0.left_behind());
        assert_eq!(
            chat.says(rejected("seven_day", 7)),
            refused("a@x", Some(7000))
        );
        chat.starts(Some("b@x"));
        assert!(!chat.0.left_behind());
        chat.says(json!({"type":"user","message":{"role":"user","content":"go on"}}));
        let limit = json!({"type":"assistant","error":"rate_limit"});
        assert_eq!(chat.says(limit.clone()), refused("b@x", None));
        chat.0.changed(false);
        assert!(!chat.0.left_behind(), "the user's choice");
        // A host that cannot say which: nobody is blamed.
        chat.starts(None);
        assert_eq!(chat.says(limit), None);
    }

    #[test]
    fn only_the_accounts_own_windows_name_its_reset() {
        for kind in ["seven_day_opus", "seven_day_sonnet", "overage"] {
            let mut chat = Chat::default();
            chat.starts(Some("a@x"));
            assert_eq!(chat.says(rejected(kind, 7)), refused("a@x", None), "{kind}");
            assert_eq!(chat.1.meter.limit_resets_at, Some(7));
        }
    }
}
