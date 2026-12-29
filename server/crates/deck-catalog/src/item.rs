//! What the catalogue keeps: roles and learned items, their versions and
//! where these came from. On disk: `<config>/catalog/<kind>/<id>/item.json`
//! ([`Item`]) and `versions/<n>.json` ([`Version`]).

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Role,
    Learned,
}

impl Kind {
    /// Also the name of its folder.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Role => "role",
            Kind::Learned => "learned",
        }
    }
}

/// `item.json`: which version counts, and what the user decided about it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub v: u32,
    /// `a-z`, `0-9` and `-`, 1 to 64 of them ([`is_id`]).
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// The version that counts; 0: none does yet.
    pub active: u32,
    pub last: u32,
    /// Grows with every change; a change that names another is a conflict.
    pub revision: u64,
    pub state: State,
    /// Why it is in that state.
    pub why: Option<String>,
    /// The curator leaves it alone.
    pub pinned: bool,
    /// The user deleted it: it is not learned again.
    pub tombstone: bool,
    /// The last uses, the newest last ([`USES_KEPT`]).
    pub uses: Vec<Use>,
    /// Versions of others that the user or a trial has taken: from then on
    /// they are for every task.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<u32>,
    /// Of a learned item: versions the user wrote or said yes to. Beside one
    /// of these a learned version waits for the user.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<u32>,
    /// Of a learned item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tried: Option<crate::check::Tests>,
}

pub const USES_KEPT: usize = 5;

/// How one use of an item ended.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Use {
    pub task: String,
    pub version: u32,
    pub ok: bool,
    pub at_ms: u64,
}

/// A role is `active` or `archived`; the other states are of learned items.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Draft,
    Validated,
    Active,
    Deprecated,
    Archived,
}

/// `versions/<n>.json`: never rewritten.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub n: u32,
    pub at_ms: u64,
    pub origin: Origin,
    /// What was changed and why.
    pub note: String,
    /// The version it was made from.
    pub from: Option<u32>,
    /// Of the body ([`crate::hash`]).
    pub hash: String,
    /// Of a role: its parents when it was made, `<id>@<version>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    pub body: Body,
}

/// Where a version comes from; it stays with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Origin {
    User,
    Builtin,
    /// Usable at once only in the task that made it; anywhere else after a
    /// trial or the user's yes.
    Agent {
        task: String,
    },
    Import {
        task: Option<String>,
    },
    Curator,
}

impl Origin {
    /// May a role of this origin be *assigned* in `task` before it has become
    /// the active version by a trial or the user? Asked at the assignment.
    pub fn usable_in(&self, task: Option<&str>) -> bool {
        match self {
            Origin::User | Origin::Builtin => true,
            Origin::Agent { task: made } => task == Some(made),
            Origin::Import { task: made } => made.is_some() && task == made.as_deref(),
            Origin::Curator => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    Role(Role),
    Learned(Learned),
}

/// So many a role's chain has at most, itself not counted.
pub const PARENTS: usize = 2;

/// Lists add to those of the parent, limits narrow them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Role {
    pub purpose: String,
    pub instructions: String,
    /// What it hands over.
    pub result: String,
    pub accept: Vec<String>,
    /// Harness items it cannot do without, by the index's words.
    pub needs: Vec<String>,
    pub limits: Limits,
    pub may_delegate: bool,
    /// `<provider>` or `<provider>/<model>`, the first the best.
    pub prefer: Vec<String>,
    pub parent: Option<String>,
    /// A project's key, or `None`: everywhere.
    pub scope: Option<String>,
}

/// `None`: no limit of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub minutes: Option<u32>,
    pub attempts: Option<u32>,
    pub workers: Option<u32>,
    pub tokens: Option<u64>,
}

impl Limits {
    /// The narrower of both, each for itself: a level can only narrow.
    pub fn within(self, outer: Limits) -> Limits {
        fn least<T: Ord>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        }
        Limits {
            minutes: least(self.minutes, outer.minutes),
            attempts: least(self.attempts, outer.attempts),
            workers: least(self.workers, outer.workers),
            tokens: least(self.tokens, outer.tokens),
        }
    }
}

/// A role with its parents worked in: an assignment keeps this and its hash.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resolved {
    pub id: String,
    pub version: u32,
    /// `<id>@<version>`, the nearest first.
    pub parents: Vec<String>,
    pub hash: String,
    pub role: Role,
}

/// What a task taught. A worker gets it as material to read, never as
/// system text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learned {
    /// How one sees that it fits; matched by the server.
    pub signs: Vec<String>,
    /// `<name> <range>`: outside of these it does not fit.
    pub versions: Vec<String>,
    /// A project's key, or `None`: everywhere. The narrowest that is true.
    pub scope: Option<String>,
    pub facts: Vec<Fact>,
    /// Not proven, and so never steps.
    pub hypotheses: Vec<String>,
    pub steps: Vec<Step>,
    pub check: Option<Step>,
    /// Runs only in the sandbox until the user looked at it.
    pub script: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fact {
    pub text: String,
    pub source: String,
    /// It came from outside: shown as a quotation.
    pub quoted: bool,
}

/// Something that was done and worked; `call` proves it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub text: String,
    pub command: Option<String>,
    /// `None` only in a draft from material a person chose: it stays one until
    /// that person confirms it or a later task has carried it out.
    pub call: Option<CallRef>,
}

/// A tool call in a transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallRef {
    pub session: String,
    pub tool_use_id: String,
}

/// Is it an id, and so also the name of a folder?
pub fn is_id(id: &str) -> bool {
    let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=64).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_only_narrows() {
        let l = |minutes, tokens| Limits {
            minutes,
            tokens,
            ..Default::default()
        };
        assert_eq!(
            l(Some(5), None).within(l(Some(3), Some(9))),
            l(Some(3), Some(9))
        );
        assert_eq!(
            l(Some(1), Some(1)).within(l(None, None)),
            l(Some(1), Some(1))
        );
    }

    #[test]
    fn an_agents_role_is_for_its_own_task() {
        let made = Origin::Agent { task: "t".into() };
        assert!(made.usable_in(Some("t")) && !made.usable_in(Some("u")) && !made.usable_in(None));
        assert!(!Origin::Import { task: None }.usable_in(None));
        assert!(Origin::User.usable_in(None));
    }

    #[test]
    fn an_id_is_no_path() {
        assert!(is_id("code-review-2"));
        for bad in ["", "..", "a/b", "A", "-x", "a b", "c:"] {
            assert!(!is_id(bad), "{bad}");
        }
    }
}
