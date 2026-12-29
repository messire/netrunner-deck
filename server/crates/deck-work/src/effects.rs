//! What an attempt did outside its worktree. `begun` is on disk before the
//! call runs; no write, no call. An unclear end is `unknown`, never `done`.

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Push,
    Pr,
    Merge,
    Publish,
    Deploy,
    /// A tool of an MCP server that writes.
    Tool,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Push => "push",
            Kind::Pr => "pr",
            Kind::Merge => "merge",
            Kind::Publish => "publish",
            Kind::Deploy => "deploy",
            Kind::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Begun,
    /// It did not run.
    Refused,
    Done,
    Unknown,
    /// Somebody looked at the target: it was not done.
    NotDone,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effect {
    /// `E<n>` in its task; the ledger's `op` is `<task>/effect/E<n>/<state>`.
    pub id: String,
    pub kind: Kind,
    /// What it acts on, taken before the call; effects are compared by it and
    /// never by words or folder. `None`: it could not be read.
    pub target: Option<Target>,
    pub state: State,
    /// `<task>/a<n>`
    pub attempt: String,
    pub tool: String,
    /// Of tool, folder and input: finds the end of the call again.
    pub digest: String,
    pub at_ms: u64,
    pub ended_ms: Option<u64>,
    /// What the target answered, by whoever looked.
    pub proof: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Target {
    /// Of a push.
    Ref { remote: String, name: String },
    /// Of a pull request that is made.
    Head { repo: String, branch: String },
    /// Of a merge.
    Number { repo: String, number: u64 },
    /// Of a publish.
    Package { name: String, version: String },
    /// Of a deploy: the rule it came under; of a tool: its name and what it names.
    Named { name: String },
}

/// How a call ended, as the hook saw it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    pub refused: bool,
    /// `None`: no end was seen, or it said none.
    pub ok: Option<bool>,
    /// It went on in the background, or ran out of time.
    pub left: bool,
    /// The effect is the last part of the command, so that its end is the command's.
    pub last: bool,
}

pub fn settle(seen: Seen) -> State {
    match seen {
        Seen { refused: true, .. } => State::Refused,
        Seen {
            ok: Some(true),
            left: false,
            last: true,
            ..
        } => State::Done,
        _ => State::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    Yes,
    /// It is there already: the answer names the first one.
    Exists,
    /// Only after `task effect E<n> --done|--not-done --proof TEXT`.
    AfterProof,
}

/// May the same kind of effect on the same target run, with this one there?
pub fn again(first: &Effect) -> Again {
    match (first.state, first.kind) {
        (State::Refused | State::NotDone, _) | (State::Done, Kind::Push) => Again::Yes,
        (State::Done, _) => Again::Exists,
        (State::Begun | State::Unknown, _) => Again::AfterProof,
    }
}

/// The earlier effect a new one has to reckon with: that on its target, or,
/// if the target cannot be read, any open one of its kind.
pub fn before<'a>(all: &'a [Effect], kind: Kind, target: Option<&Target>) -> Option<&'a Effect> {
    let stands = |e: &&Effect| again(e) != Again::Yes;
    let open = |e: &Effect| again(e) == Again::AfterProof;
    all.iter().rev().filter(stands).find(|e| {
        e.kind == kind
            && match (&e.target, target) {
                (Some(a), Some(b)) => a == b,
                _ => open(e),
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(kind: Kind, state: State, branch: Option<&str>) -> Effect {
        let head = |b: &str| Target::Head {
            repo: "acme/app".into(),
            branch: b.into(),
        };
        Effect {
            kind,
            state,
            target: branch.map(head),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_clear_success_is_done() {
        let ok = Seen {
            ok: Some(true),
            last: true,
            ..Default::default()
        };
        assert_eq!(settle(ok), State::Done);
        assert_eq!(settle(Seen { last: false, ..ok }), State::Unknown);
        assert_eq!(settle(Seen { left: true, ..ok }), State::Unknown);
        let failed = Seen {
            ok: Some(false),
            ..ok
        };
        assert_eq!(settle(failed), State::Unknown);
        assert_eq!(settle(Seen::default()), State::Unknown);
    }

    #[test]
    fn a_second_pr_waits_for_the_fate_of_the_first() {
        let first = [effect(Kind::Pr, State::Unknown, Some("work/a"))];
        let same = first[0].target.clone();
        let other = effect(Kind::Pr, State::Begun, Some("work/b")).target;
        assert!(before(&first, Kind::Pr, same.as_ref()).is_some());
        assert!(before(&first, Kind::Pr, None).is_some());
        assert!(before(&first, Kind::Pr, other.as_ref()).is_none());
        assert!(before(&first, Kind::Merge, None).is_none());
        let done = [effect(Kind::Pr, State::Done, Some("work/a"))];
        assert_eq!(again(&done[0]), Again::Exists);
        assert!(before(&done, Kind::Pr, None).is_none());
        let pushed = [effect(Kind::Push, State::Done, Some("work/a"))];
        assert!(before(&pushed, Kind::Push, same.as_ref()).is_none());
    }
}
