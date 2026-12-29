//! What a finished task teaches: once an event (`op = learn/<cause>`, kept by
//! the ledger's stub), read by a model without tools, checked without one.

use deck_catalog::item::{Item, Learned, Version};
use serde::{Deserialize, Serialize};

/// What is learned from. Routine makes no call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum Cause {
    /// A task's end.
    Task { task: String },
    /// The ledger's `seq` of it.
    Postmortem { seq: u64 },
    /// `harness learn --from PATH`; `hash`: of what was there.
    Material { path: String, hash: String },
}

impl Cause {
    /// The ledger's `op`: the same event is never read twice.
    pub fn op(&self) -> String {
        match self {
            Cause::Task { task } => format!("learn/task/{task}"),
            Cause::Postmortem { seq } => format!("learn/postmortem/{seq}"),
            Cause::Material { hash, .. } => format!("learn/material/{hash}"),
        }
    }
}

/// What the model answers. Nothing of it counts before the checks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extracted {
    pub title: String,
    pub item: Learned,
}

/// One item of `deck.learn.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Short {
    pub item: Item,
    pub signs: Vec<String>,
    pub scope: Option<String>,
    /// The task or material it came from.
    pub source: String,
    /// It has a script the user has not looked at.
    pub unseen_script: bool,
}

/// The reply of `deck.learn.list` and `.delete`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub items: Vec<Short>,
}

/// The reply of `deck.learn.show`, `.edit` and `.approve`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub item: Item,
    pub version: Version,
    pub tried: Vec<deck_catalog::check::Tried>,
}

/// The reply of `deck.learn.from`: `item` is `None` when there was nothing to
/// learn, or the event was read before; `why` says which.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Learnt {
    pub item: Option<String>,
    pub why: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_has_one_name() {
        let from = |path: &str| Cause::Material {
            path: path.into(),
            hash: "h".into(),
        };
        assert_eq!(from("a").op(), from("b").op());
        assert_eq!(Cause::Task { task: "t".into() }.op(), "learn/task/t");
    }
}
