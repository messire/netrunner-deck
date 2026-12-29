//! Learning on roles: trials, limits a day. It cannot touch the policy, pins
//! or its own limits, and does not read its own runs or errors of network and
//! limit.

use serde::{Deserialize, Serialize};

/// Comparable tasks on each side; fewer: "too few observations".
pub const TRIALS: u32 = 5;

/// `<config>/curator.json`. The limits are per user, across the servers of
/// one machine; each machine counts for itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    pub questions_a_day: u32,
    pub tokens_a_day: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: false,
            questions_a_day: 5,
            tokens_a_day: 200_000,
        }
    }
}

/// A new version of a role beside the one that counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trial {
    pub role: String,
    pub old: u32,
    pub new: u32,
    pub since_ms: u64,
    pub seen_old: Seen,
    pub seen_new: Seen,
    pub outcome: Outcome,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub tasks: u32,
    pub done: u32,
    pub rounds: u32,
    /// `None`: not known.
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    #[default]
    Running,
    /// The new version counts from now on.
    Taken,
    Rejected,
    TooFew,
}

/// The reply of `deck.learn.curator.get` and `.set`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub settings: Settings,
    /// Today, learning and validation counted in.
    pub questions: u32,
    pub tokens: Option<u64>,
    pub trials: Vec<Trial>,
}
