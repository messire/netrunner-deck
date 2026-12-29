//! Who may see and do what: `decide` over `<config>/policy.json`.
//!
//! No file: no new question and no refusal. A file that cannot be read:
//! denied for everything it may limit, never "no file".

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::effects::{Kind, Target};

/// How far a project's data may go. The order is the strictness. No class at
/// all is another thing: nothing of this runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Public,
    Internal,
    Private,
}

/// The class goes to children and is never lowered but by a new session.
pub fn strictest(all: impl IntoIterator<Item = Option<Class>>) -> Option<Class> {
    all.into_iter().flatten().max()
}

/// `policy.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    pub v: u32,
    /// Grows with every write; one that names another is refused.
    pub rev: u64,
    /// For everything on this node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<Rules>,
    /// By the workspace's name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub workspaces: BTreeMap<String, Rules>,
    /// By the project's folder, its real path.
    pub projects: BTreeMap<String, Rules>,
}

/// What one level says. `None`: nothing about it. Every level can only narrow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Class>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<String>>,
    /// `<provider>:<uuid>`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// By ICE's names, `*` at the end for the rest of a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// An effect that is not named here is `ask`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub effects: BTreeMap<Kind, Word>,
    /// Branches a push needs no question for, `*` at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub questions: Option<Questions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Questions {
    #[default]
    Card,
    Hold,
}

/// The file as it was found.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// As without this module.
    None,
    Read(Box<File>),
    Broken(String),
}

impl Loaded {
    pub fn of(text: Result<Option<String>, String>) -> Loaded {
        match text {
            Ok(None) => Loaded::None,
            Err(why) => Loaded::Broken(why),
            Ok(Some(text)) => match serde_json::from_str(&text) {
                Ok(file) => Loaded::Read(Box::new(file)),
                Err(e) => Loaded::Broken(e.to_string()),
            },
        }
    }
}

/// Who asks. What is not known stays `None` and is no pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub task: Option<String>,
    pub session: Option<String>,
    /// Real path; decides the project.
    pub cwd: Option<String>,
    pub workspace: Option<String>,
    pub provider: Option<String>,
    /// The one the program itself uses, not the one on disk.
    pub account: Option<String>,
    pub model: Option<String>,
    /// What the session has already.
    pub class: Option<Class>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// A message to the provider's program, before the line is written.
    Send,
    /// A path a call reads: real, links resolved.
    Read {
        path: String,
    },
    /// Rows or texts of this project, for this caller: hidden ones are left
    /// out before they are counted or ranked.
    See {
        project: String,
    },
    Tool {
        name: String,
    },
    Effect {
        kind: Kind,
        target: Option<Target>,
    },
    Network {
        host: Option<String>,
    },
    /// Work or a session goes to that node.
    Place {
        node: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allowed {
        /// The class the session has from now on, when that is a stricter one:
        /// on disk and in the host before the call runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raise: Option<Class>,
    },
    /// ICE's `refused`, which sets no lock: another allowed way may be looked for.
    Denied {
        why: String,
        instead: Option<String>,
    },
    Ask {
        rule: String,
        risk: String,
    },
}

impl Decision {
    pub const ALLOWED: Decision = Decision::Allowed { raise: None };
    pub fn allowed(&self) -> bool {
        matches!(self, Decision::Allowed { .. })
    }
}

/// The boundary to the policy: `decide` over the rules as they are now.
pub trait Policy: Send + Sync {
    fn decide(&self, who: &Who, what: &What) -> Decision;
    /// The class a folder has by itself.
    fn class_of(&self, path: &str) -> Option<Class>;
    fn questions(&self, who: &Who) -> Questions;
}

/// The reply of `deck.policy.get` and `.set`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub state: ShownState,
    pub why: Option<String>,
    pub file: Option<File>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShownState {
    /// No file: "not limited".
    None,
    Read,
    Broken,
}

/// The parameters of `deck.policy.set`. `rules` `None`: nothing about it any more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
    pub rev: u64,
    /// The project's folder or the workspace's name; neither: the node.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    pub rules: Option<Rules>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_is_not_no_file() {
        assert_eq!(Loaded::of(Ok(None)), Loaded::None);
        assert!(matches!(
            Loaded::of(Ok(Some("{".into()))),
            Loaded::Broken(_)
        ));
        assert!(matches!(
            Loaded::of(Err("locked".into())),
            Loaded::Broken(_)
        ));
        assert!(matches!(Loaded::of(Ok(Some("{}".into()))), Loaded::Read(_)));
    }

    #[test]
    fn the_strictest_class_counts() {
        let all = [None, Some(Class::Private), Some(Class::Public)];
        assert_eq!(strictest(all), Some(Class::Private));
        assert_eq!(strictest([None, None]), None);
    }
}
