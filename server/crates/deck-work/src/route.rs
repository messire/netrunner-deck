//! Which provider, account and model take a task; or until when it waits, or
//! why never. No step looks at quality or cost: there is no data for one yet.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::policy::Decision;
use crate::task::Switch;

/// So many changes an hour and a task, counted in `Task::switches` on disk.
pub const SWITCHES_AN_HOUR: usize = 3;
pub const SWITCHES_A_TASK: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub provider: String,
    /// `None`: this machine's login.
    pub account: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Need {
    /// Abilities by their words (`deck_agent::provider::Ability`).
    pub abilities: Vec<String>,
    /// Tokens of context it needs at least.
    pub context: Option<u64>,
    pub images: bool,
    /// `--fixed`: taken or waited for, never replaced.
    pub fixed: Option<Choice>,
    /// The role's order, then the project's: `<provider>` or `<provider>/<model>`.
    pub prefer: Vec<String>,
}

/// One way there is. The words are those of `deck_agent::provider`, which
/// this crate does not know; the glue turns them.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub choice: Choice,
    pub signed_in: bool,
    pub billing: Billing,
    pub limit: Limit,
    /// What is missing here is not known, and that is no yes.
    pub can: BTreeMap<String, bool>,
    pub context: Option<u64>,
    pub images: bool,
    /// Of the policy, for this task on this account and model.
    pub policy: Decision,
    /// Sessions that work on it now.
    pub running: u32,
    /// After refusals without a known end it rests until then.
    pub rest_until_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    Confirmed,
    Local,
    #[default]
    Unknown,
    Refused,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Limit {
    HasRoom,
    UsedUp {
        until_ms: Option<u64>,
    },
    #[default]
    NotKnown,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The user's order of `<provider>` or accounts.
    pub order: Vec<String>,
    pub switches: Vec<Switch>,
}

/// The answer of `route(need, candidates, facts, now)`, and of `deck.task.route`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routed {
    #[serde(flatten)]
    pub way: Way,
    /// Always, also with a pick.
    pub rejected: Vec<Rejected>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum Way {
    Pick {
        choice: Choice,
        why: Vec<String>,
    },
    Wait {
        until_ms: Option<u64>,
        on: Vec<Choice>,
        why: Vec<String>,
    },
    /// Nothing that passes by itself would change it.
    Never {
        why: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rejected {
    pub choice: Choice,
    pub why: String,
}

/// The boundary to the router.
pub type Route = fn(&Need, &[Candidate], &Facts, u64) -> Routed;

/// Why it may not change hands once more; `None`: it may.
pub fn used_up(switches: &[Switch], now: u64) -> Option<String> {
    let hour = |s: &&Switch| now.saturating_sub(s.at_ms) < 3_600_000;
    if switches.len() >= SWITCHES_A_TASK {
        return Some(format!("it changed hands {} times", switches.len()));
    }
    let n = switches.iter().filter(hour).count();
    (n >= SWITCHES_AN_HOUR).then(|| format!("it changed hands {n} times within the hour"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_counted_by_hour_and_by_task() {
        let at = |at_ms| Switch {
            at_ms,
            from: Choice::default(),
            to: Choice::default(),
            why: "limit".into(),
        };
        let hour = 3_600_000;
        assert_eq!(used_up(&[at(0), at(1), at(2)], hour + 3), None);
        assert!(used_up(&[at(0), at(1), at(2)], 5).is_some());
        // A clock that was put back forgets nothing.
        assert!(used_up(&[at(hour), at(hour), at(hour)], 5).is_some());
        let many: Vec<_> = (0..8).map(|n| at(n * hour)).collect();
        assert!(used_up(&many, 100 * hour).is_some());
    }
}
