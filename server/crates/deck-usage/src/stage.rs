//! Which stage a call belongs to, and whose message begins what.

use crate::facts::{Facts, Origin};
use crate::record::Who;

pub const EXECUTION: &str = "execution";
pub const COORDINATION: &str = "coordination";
pub const REVIEW: &str = "review";
pub const RECHECK: &str = "recheck";
pub const MONITORING: &str = "monitoring";
pub const MESSAGES: &str = "messages";
pub const STYLING: &str = "styling";
pub const SERVICE: &str = "service";

pub const MAIN: &str = "main";
/// A message that is about several tasks.
pub const SHARED: &str = "shared";

/// Subagents whose name says that they review, a plugin's (`kit:name`) too.
const REVIEWERS: &[&str] = &[
    "code-reviewer",
    "code-quality-reviewer",
    "code-review",
    "security-review",
    "ux-parity-reviewer",
    "critic",
    "reviewer",
];
/// Subagents that do a part of the work.
const WORKERS: &[&str] = &[
    "general-purpose",
    "claude",
    "Explore",
    "Plan",
    "web-fetch",
    "claude-code-guide",
    "statusline-setup",
];

/// What a session of this kind does when nothing else is known of the turn.
pub fn usual(cons: &str) -> &'static str {
    if cons == MAIN {
        COORDINATION
    } else {
        EXECUTION
    }
}

/// The stage of a call in a turn of `turn`'s, made by the subagent `agent`.
/// `None`: nobody can tell.
pub fn of_call(turn: Option<&str>, cons: Option<&str>, agent: Option<&str>) -> Option<String> {
    let turn = turn.or_else(|| cons.map(usual))?;
    let stage = match agent {
        // The words of a MAIN are coordination; what it hands to its own
        // subagents is not.
        Some(a) if turn == COORDINATION || turn == EXECUTION => {
            let name = a.rsplit(':').next().unwrap_or(a);
            if REVIEWERS.contains(&name) {
                REVIEW
            } else if WORKERS.contains(&a) {
                EXECUTION
            } else {
                return None;
            }
        }
        _ => turn,
    };
    Some(stage.to_string())
}

/// Who a message to a conversation came from.
#[derive(Debug, Clone, PartialEq)]
pub enum From {
    /// A person, through `desktop`, `slack` or a client that did not say (`None`).
    Person(Option<String>),
    /// A program that names no agent: a brief, a shell. It begins a chain.
    Program,
    /// The agent of that conversation; it was named, but `None`: which one that
    /// is cannot be told.
    Agent(Option<String>),
    /// The server tells of what these conversations did.
    Signal(Vec<String>),
    /// The server makes it go on.
    GoOn,
    /// The run `by` of a bot: `bot/<id>/<gig>`.
    Bot { task: String, by: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Passed {
    pub msg: String,
    /// Empty: its host has yet to say which.
    pub sess: String,
    pub at: u64,
    pub cons: String,
    pub from: From,
    /// `work start --for review`.
    pub review: bool,
}

/// One for all, or `several` when two of them are known to differ; not known when
/// one that is missing could be another.
fn together(all: Vec<Option<String>>, several: &str) -> Option<String> {
    let mut known: Vec<&String> = all.iter().flatten().collect();
    known.sort_unstable();
    known.dedup();
    match known[..] {
        [one] if all.iter().all(Option::is_some) => Some(one.clone()),
        [_, _, ..] => Some(several.into()),
        _ => None,
    }
}

/// What is noted of a message that is passed on. The message that began the
/// chain names the task; everything after it inherits that.
pub fn origin(facts: &Facts, p: Passed) -> Origin {
    let here = facts.sent_before(&p.sess, u64::MAX);
    let review = p.review || here.is_some_and(|o| o.review);
    let again = here.is_some_and(|o| o.review);
    let mut stage = if again {
        RECHECK
    } else if review {
        REVIEW
    } else {
        usual(&p.cons)
    }
    .to_string();
    let inherited = |o: Option<&Origin>| match o {
        Some(o) => (o.who.task.clone(), o.who.src.clone(), o.who.by.clone()),
        None => (None, None, None),
    };
    // (A message that nobody's chain is known of has no task: naming it by its
    // own id would make a chain up.)
    let (task, src, by) = match &p.from {
        From::Person(src) => {
            if src.as_deref() == Some("slack") {
                stage = MESSAGES.into();
            }
            (Some(p.msg.clone()), src.clone(), None)
        }
        From::Program => (Some(p.msg.clone()), None, None),
        From::Agent(by) => inherited(by.as_deref().and_then(|s| facts.works_on(s))),
        From::Signal(of) => {
            let all: Vec<_> = of.iter().map(|s| inherited(facts.works_on(s))).collect();
            // (Of several runs it is nobody's.)
            let one = all.first().filter(|a| all.iter().all(|b| a.2 == b.2));
            let by = one.and_then(|(.., by)| by.clone());
            let (tasks, srcs) = all.into_iter().map(|(t, s, _)| (t, s)).unzip();
            (together(tasks, SHARED), together(srcs, "internal"), by)
        }
        From::GoOn => {
            if let Some(o) = here {
                stage = o.who.stage.clone().unwrap_or(stage);
            }
            inherited(here)
        }
        From::Bot { task, by } => (Some(task.clone()), Some("schedule".into()), by.clone()),
    };
    Origin {
        who: Who {
            acct: None,
            task,
            stage: Some(stage),
            cons: Some(p.cons),
            src,
            by,
        },
        msg: p.msg,
        sess: p.sess,
        at: p.at,
        review,
    }
}
