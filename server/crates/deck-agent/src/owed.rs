//! What the server still owes about an agent's last turn. It stays when another
//! host takes the pane (an upgrade, a crash, a start of the pane anew).

use serde_json::{json, Value};

use crate::{handover, is_user_turn, message_ids, msg_type, Meter, Tracker};

/// A worker's reply that is not known to be its last word yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub id: String,
    pub turn: u64,
    pub text: Option<String>,
    pub ended_ms: u64,
}

#[derive(Debug, Default)]
pub struct Owed {
    /// The reply of its last good turn, until it is clear whether that is
    /// the result of the whole work (`orchestra::verdict`).
    pub held: Option<Held>,
    /// A "continue" after an API failure is on its way.
    pub retry_scheduled: bool,
    /// After an account switch: send "continue" when `claude` runs again.
    pub continue_pending: bool,
    /// Its host has a message for `claude` that goes on with a turn a stop of
    /// the server had cut: that turn is not over.
    pub goes_on: bool,
    /// The last turn ended long before this server started: nothing goes on
    /// from it by itself.
    pub late: bool,
}

impl Owed {
    /// Whether a host with so many built-in subagents at work can be asked to
    /// replace itself. (`continue_pending` waits for just that, and the
    /// plan's limit may take days: neither holds it up, and both stay.)
    pub fn lets_go(&self, helpers: usize) -> bool {
        !self.is_working() && helpers == 0
    }

    /// Whether the idle agent is about to go on by itself, or its result is
    /// still to be told.
    fn is_working(&self) -> bool {
        self.held.is_some() || self.retry_scheduled || self.goes_on
    }

    /// The same with the "continue" after an account switch.
    pub fn is_unfinished(&self) -> bool {
        self.is_working() || self.continue_pending
    }

    /// The "continue" after a switch is for the turn that the limit cut: not
    /// for another conversation (`left`), nor when a turn has ended well since.
    pub fn observe(&mut self, left: bool, msg: &Value) {
        let ended = msg["type"] == "result";
        if left || (ended && msg["is_error"] != true) {
            self.continue_pending = false;
        }
        let begun = is_user_turn(msg);
        if left || ended || begun || !message_ids(msg, "dropped").is_empty() {
            self.goes_on = false;
        }
        if left || ended || begun {
            self.late = ended && handover::is_late(msg);
        }
        self.goes_on |= went_on(msg);
    }
}

/// A host's note that it goes on with a turn that a stop of the server cut.
pub fn went_on_note() -> Value {
    json!({ "type": "deck_host", "state": "log", "went_on": true,
        "detail": "the server was restarted and cut this turn off: Claude goes on with it. A question that waited for your answer is closed; Claude will ask it again" })
}

pub fn went_on(msg: &Value) -> bool {
    msg_type(msg) == "deck_host" && msg["went_on"] == true
}

impl Tracker {
    /// For the next host of the pane: how the last turn ended counts until a
    /// turn begins, or the host says that it has another conversation.
    pub fn next_host(&self) -> Tracker {
        let m = &self.meter;
        Tracker {
            session_id: self.session_id.clone(),
            meter: Meter {
                limit_hit: m.limit_hit,
                limit_resets_at: m.limit_resets_at,
                account_resets_at: m.account_resets_at,
                api_failed: m.api_failed,
                turn_failed: m.turn_failed,
                ..Meter::default()
            },
            failed_turn: self.failed_turn.clone(),
            error: self.error.clone(),
            ..Tracker::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::courier::{Courier, Kind, View};
    use crate::{proto, Status};

    /// What an older host is told long after it became quiet.
    fn asked(owed: &Owed, t: &Tracker) -> Option<Kind> {
        let view = View {
            idle_since: Some(0),
            quiet: true,
            owed: !owed.lets_go(t.helpers()),
        };
        Courier::new(true).next(100_000, view).map(|o| o.kind)
    }

    fn after(msgs: &[Value]) -> Tracker {
        let mut t = Tracker::default();
        t.observe(&proto::running("s", None));
        for msg in msgs {
            t.observe(msg);
        }
        assert_eq!(t.status(), Status::Idle);
        t
    }

    fn failed(status: u64) -> Value {
        json!({ "type": "result", "is_error": true, "api_error_status": status, "result": "no",
            "session_id": "s", "uuid": "u" })
    }

    fn held() -> Owed {
        Owed {
            held: Some(Held {
                id: "w/e/1".into(),
                turn: 1,
                text: Some("done".into()),
                ended_ms: 0,
            }),
            ..Owed::default()
        }
    }

    #[test]
    fn a_held_result_is_told_before_the_host_goes() {
        let t = after(&[json!({ "type": "result", "result": "done" })]);
        assert_eq!(asked(&held(), &t), None);
        assert_eq!(asked(&Owed::default(), &t), Some(Kind::Upgrade));
    }

    #[test]
    fn nor_does_it_go_when_a_turn_may_follow_a_helper() {
        let helper = json!({ "type": "system", "subtype": "task_started", "task_id": "h", "task_type": "local_agent" });
        let ended = json!({ "type": "system", "subtype": "task_notification", "task_id": "h" });
        let result = json!({ "type": "result", "result": "so far" });
        // At work: it would be stopped with `claude`.
        let t = after(&[helper.clone(), result.clone()]);
        assert_eq!(asked(&Owed::default(), &t), None);
        // Ended in the turn: the result is held for a moment.
        let t = after(&[helper, ended, result]);
        assert!(t.turn_may_follow());
        assert_eq!(asked(&held(), &t), None);
        assert_eq!(asked(&Owed::default(), &t), Some(Kind::Upgrade));
    }

    #[test]
    fn a_failed_turn_is_tried_again_by_the_next_host_too() {
        let t = after(&[failed(529)]);
        let owed = Owed {
            retry_scheduled: true,
            ..Owed::default()
        };
        assert_eq!(asked(&owed, &t), None);
        // The host crashed instead.
        let mut next = t.next_host();
        next.observe(&proto::running("s", None));
        assert!(next.meter.api_failed && next.meter.turn_failed);
        assert_eq!(next.failed_turn.as_deref(), Some("u"));
        assert_eq!(next.status(), Status::Idle);
    }

    #[test]
    fn a_turn_the_limit_cut_goes_on_after_an_upgrade() {
        let t = after(&[failed(429)]);
        assert_eq!(asked(&Owed::default(), &t), Some(Kind::Upgrade));
        let mut next = t.next_host();
        next.observe(&proto::running("s", None));
        assert!(next.meter.limit_hit);
        // The switch came first: the start of the next `claude` is waited for.
        let owed = Owed {
            continue_pending: true,
            ..Owed::default()
        };
        assert_eq!(asked(&owed, &t), Some(Kind::Upgrade));
        // Until a turn begins.
        next.observe(&json!({ "type": "user", "message": { "content": "go on" } }));
        assert!(!next.meter.limit_hit);
    }

    #[test]
    fn another_conversation_owes_nothing_for_the_last_one() {
        for status in [429, 529] {
            let mut next = after(&[failed(status)]).next_host();
            assert!(next.leaves(&proto::running("other", None)));
            next.observe(&proto::running("other", None));
            let m = &next.meter;
            assert!(!m.limit_hit && !m.api_failed && !m.turn_failed);
            assert_eq!(next.failed_turn, None);
        }
    }

    #[test]
    fn a_turn_that_goes_on_is_not_over() {
        let mut owed = Owed::default();
        owed.observe(false, &went_on_note());
        assert!(owed.goes_on && owed.is_unfinished() && !owed.lets_go(0));
        owed.observe(false, &proto::running("s", None));
        assert!(owed.goes_on);
        let taken = json!({ "type": "user", "message": { "content": "go on" }, "uuid": "g" });
        owed.observe(false, &taken);
        assert!(!owed.is_unfinished());
        // Or it is not to be after all.
        owed.observe(false, &went_on_note());
        owed.observe(false, &proto::dropped(&["g".into()], "why"));
        assert!(!owed.goes_on);
    }

    #[test]
    fn nothing_goes_on_from_a_turn_of_long_ago() {
        let mut owed = Owed::default();
        let last = |late| {
            let last = handover::Last {
                epoch: "1-1".into(),
                seq: 3,
                msg: failed(429),
            };
            last.event(late)
        };
        owed.observe(false, &last(false));
        assert!(!owed.late);
        owed.observe(false, &last(true));
        assert!(owed.late);
        owed.observe(false, &json!({ "type": "result", "result": "done" }));
        assert!(!owed.late);
    }

    #[test]
    fn a_continue_is_only_for_the_turn_that_was_cut() {
        let after = |left, msg: Value| {
            let mut owed = Owed {
                continue_pending: true,
                ..Owed::default()
            };
            owed.observe(left, &msg);
            owed.continue_pending
        };
        assert!(after(false, failed(429)));
        assert!(after(false, proto::running("s", None)));
        assert!(!after(true, proto::running("other", None)));
        assert!(!after(false, json!({ "type": "result", "result": "done" })));
    }

    #[test]
    fn a_restart_does_not_wait_for_what_stays() {
        let view = View {
            idle_since: Some(0),
            quiet: true,
            owed: true,
        };
        let mut c = Courier::new(true);
        c.take(crate::courier::Order::new(&crate::Op::Restart));
        assert_eq!(c.next(100_000, view).unwrap().kind, Kind::Restart);
        assert_eq!(c.next(200_000, view), None);
        assert!(c.wants_quiet());
    }
}
