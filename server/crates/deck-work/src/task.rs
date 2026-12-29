//! A task and its attempts: the file `<data>/tasks/<id>.json`, written whole
//! (ADR 0018). The file is the truth; what the ledger lacks is appended when it
//! is read. Goal and decisions change only through the user or the owner of
//! the task, never from what a tool said.

use std::path::Path;

use deck_constructs::turn::At;
use serde::{Deserialize, Serialize};

use crate::effects::Effect;
use crate::plan::Plan;
use crate::policy::{Class, Rules};
use crate::review::Review;
use crate::route::Choice;
pub use deck_catalog::Limits;

/// The task's own file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub v: u32,
    /// The uuid of the message that began it; a step's is `<task>/<step>`.
    pub id: String,
    /// A write that names an older one is refused.
    pub rev: u64,
    pub title: String,
    pub goal: String,
    pub limits: Limits,
    pub accept: Vec<String>,
    /// The strictest of its parent, its folder and what was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<Class>,
    /// Its own rules, within those of its parent and folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<Rules>,
    /// Of the rules it was begun under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_digest: Option<String>,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub children: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    pub at: At,
    pub created_ms: u64,
    /// Since when it is in this state.
    pub moved_ms: u64,
    /// 0 to 9, 9 first; without one: 5.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// The role its attempts take, by its id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Asked for by name: taken or waited for, never replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Choice>,
    /// Why it does not go on: with `waiting`, `held` and `queued`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<Wait>,
    /// The last one, also when it is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Attempt>,
    /// Those that began and have no clear end (`E<n>`).
    pub effects_open: Vec<String>,
    /// All of them; the ledger has their history.
    pub effects: Vec<Effect>,
    pub reviews: Vec<Review>,
    pub switches: Vec<Switch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// The commit it began on: what a reviewer compares with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// So long its attempts worked, but for the one of now.
    #[serde(skip_serializing_if = "is_none")]
    pub worked_ms: u64,
    /// The sessions of its attempts that ended: whose tokens count as its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    /// How it ended, in the owner's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// One session, on one provider, that works on a task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attempt {
    pub n: u32,
    pub pane: String,
    /// Deck's own uuid of the session.
    pub session: String,
    pub provider: String,
    /// `<provider>:<uuid>`; `None`: the machine's login, not known by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `<id>@<version>` and the hash of the resolved role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<RoleRef>,
    /// The hash of its kit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    pub since_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    /// Its program ran before the task began, so it has no mark and no token
    /// until it is started again: who it is, its pane says.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unmarked: bool,
    /// Never shown and never in the ledger: replies go out through [`Task::shown`].
    #[serde(skip_serializing_if = "Fence::is_empty")]
    pub token: Fence,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleRef {
    pub id: String,
    pub version: u32,
    pub hash: String,
}

/// Which attempt speaks: in the mark, in the environment of its program, and
/// in every check. A restart, a change of login or an upgrade of the host
/// keeps it; the next attempt has another. It stops the late, not the malicious.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Fence(pub String);

impl Fence {
    pub fn new() -> Fence {
        Fence(deck_constructs::runs::random())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Fence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() {
            "Fence()"
        } else {
            "Fence(..)"
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub on: On,
    /// In words, for a person.
    pub what: String,
    #[serde(default)]
    pub until_ms: Option<u64>,
    /// So often in a row it waited without a time (`turn::look_again`).
    #[serde(default)]
    pub looks: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum On {
    /// No allowed account, or it is used up.
    Account,
    /// The user's answer: `holds` has what is asked.
    User,
    /// A place on the node, or the folder.
    Room,
    /// Steps it comes after.
    Steps,
    /// A review it needs.
    Review,
    /// The tree of the attempt before is not provably gone.
    Tree,
    /// An effect nobody knows the end of.
    Effect,
    /// A limit of its own: spend, attempts, switches, rounds.
    Limit,
    Outside,
}

/// A change of who works on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub at_ms: u64,
    pub from: Choice,
    pub to: Choice,
    pub why: String,
}

fn is_none(n: &u64) -> bool {
    *n == 0
}

impl Task {
    /// The sessions of all its attempts, each once.
    pub fn all_sessions(&self) -> std::collections::BTreeSet<&str> {
        let now = self.attempt.iter().map(|a| &a.session);
        let all = self.sessions.iter().chain(now).map(String::as_str);
        all.filter(|s| !s.is_empty()).collect()
    }

    /// The attempt leaves its session for another one: what was spent in it
    /// stays the task's.
    pub fn keep_session(&mut self, session: &str) {
        if !session.is_empty() && !self.sessions.iter().any(|s| s == session) {
            self.sessions.push(session.into());
        }
    }

    /// As it leaves the server: without the token.
    pub fn shown(&self) -> Task {
        let mut t = self.clone();
        if let Some(a) = &mut t.attempt {
            a.token = Fence::default();
        }
        t
    }
    pub fn short(&self) -> Short {
        Short {
            id: self.id.clone(),
            title: self.title.clone(),
            at: self.at,
            parent: self.parent.clone(),
            cwd: self.cwd.clone(),
            class: self.class,
            created_ms: self.created_ms,
            moved_ms: self.moved_ms,
            wait: self.wait.clone(),
            attempt: self.shown().attempt,
            children: self.children.len() as u32,
            effects_open: self.effects_open.len() as u32,
        }
    }
    /// Does a call with this token come from the attempt that works now?
    pub fn current(&self, token: &Fence) -> bool {
        let now = self.attempt.as_ref().filter(|a| a.ended_ms.is_none());
        !token.is_empty() && now.is_some_and(|a| a.token == *token)
    }
    /// `<task>/a<n>`, which is also the ledger's `run`.
    pub fn run(&self) -> Option<String> {
        self.attempt.as_ref().map(|a| attempt_id(&self.id, a.n))
    }
}

/// One task of `deck.task.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Short {
    pub id: String,
    pub title: String,
    pub at: At,
    pub parent: Option<String>,
    pub cwd: String,
    pub class: Option<Class>,
    pub created_ms: u64,
    pub moved_ms: u64,
    pub wait: Option<Wait>,
    pub attempt: Option<Attempt>,
    pub children: u32,
    pub effects_open: u32,
}

/// The reply of `deck.task.list`. With tasks switched off there is no such
/// method; what a policy hides from the caller is left out, uncounted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub tasks: Vec<Short>,
    pub now_ms: u64,
}

/// The reply of `deck.task.show` and of every method that changes one task:
/// `open`, `plan`, `note`, `effect`, `review`, `done`, `cancel`, `handover`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub task: Task,
    pub children: Vec<Short>,
}

/// The parameters of `deck.task.open`. The caller (its pane, or the parent
/// task its token belongs to) comes with every method, as with `deck.agent.*`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Open {
    /// The uuid of the message that began it; the same again is the same task.
    pub id: Option<String>,
    pub title: String,
    pub goal: String,
    pub accept: Vec<String>,
    pub limits: Limits,
    pub cwd: Option<String>,
    pub class: Option<Class>,
    pub rules: Option<Rules>,
    pub priority: Option<u8>,
    pub role: Option<String>,
    pub fixed: Option<Choice>,
    /// The caller's own session is its first attempt; else a worker is started.
    pub here: bool,
}

/// The parameters of `deck.task.note`: `kind` is one of the ledger's `NOTES`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: String,
    pub kind: String,
    pub text: String,
}

/// The parameters of `deck.task.effect`: somebody looked at the target.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectSaid {
    pub id: String,
    pub effect: String,
    pub done: bool,
    pub proof: String,
}

/// The parameters of `deck.task.handover`: the task changes hands, in its
/// pane. `to` `None`: the router says to whom.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handover {
    pub id: String,
    pub rev: u64,
    pub to: Option<Choice>,
    pub why: String,
}

pub fn attempt_id(task: &str, n: u32) -> String {
    format!("{task}/a{n}")
}

/// May a step be called so? No path, no `_` (the file names use it), and not
/// `a<digits>`: that is an attempt.
pub fn is_step(id: &str) -> bool {
    let attempt = id
        .strip_prefix('a')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    deck_catalog::item::is_id(id) && !attempt
}

/// The name of a task's file. The rule is `deck_agent::work::task_file_name`'s:
/// all but letters, digits, `-` and `_` becomes `_`.
pub fn file_name(id: &str) -> String {
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let safe: String = id.chars().map(|c| if fits(c) { c } else { '_' }).collect();
    format!("{safe}.json")
}

/// The folder that stands in the marks of attempts, under the data folder.
/// Not the bots': their engine ends every process with a mark of its own
/// folder when it opens, and an attempt outlives a restart of the server.
pub const MARKS: &str = "attempts";

/// The name of a task in its marks.
pub fn who(task: &str) -> String {
    format!("task-{}", &deck_constructs::digest(task.as_bytes())[..16])
}

/// The mark of an attempt's processes, in the variable `run::MARK_ENV`, in the
/// form of `runs::mark`. `runs::here` and `runs::whose` read bots' alone.
pub fn mark(data: &Path, task: &str, n: u32, token: &Fence) -> String {
    deck_constructs::runs::mark(&data.join(MARKS), &who(task), &format!("a{n}"), &token.0)
}

/// Of a mark: the task (`task-<hash>`), the attempt's number, the token.
pub fn read_mark(mark: &str) -> Option<(String, u32, Fence)> {
    let mut parts = mark.strip_suffix(';')?.rsplit(':');
    let (token, run, who) = (parts.next()?, parts.next()?, parts.next()?);
    let n = run.strip_prefix('a')?.parse().ok()?;
    (token.len() == 32 && who.starts_with("task-")).then(|| (who.into(), n, Fence(token.into())))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Missing,
    /// It was changed since it was read; it is at this `rev` now.
    Stale {
        rev: u64,
    },
    Invalid(String),
    /// Not on disk: whatever was to follow must not run.
    Disk(String),
}

/// The boundary to the tasks on disk.
pub trait Tasks: Send + Sync {
    fn all(&self) -> Result<Vec<Task>, StoreError>;
    fn get(&self, id: &str) -> Result<Task, StoreError>;
    /// Writes it whole if `task.rev` is the one on disk (0: a new task), and is
    /// on disk when it returns, with the next `rev`.
    fn put(&self, task: &Task) -> Result<Task, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_spent_in_a_session_that_was_left_stays_the_tasks() {
        let mut t = Task {
            attempt: Some(Attempt {
                session: "s-2".into(),
                ..Attempt::default()
            }),
            ..Task::default()
        };
        for left in ["s-1", "", "s-1"] {
            t.keep_session(left);
        }
        assert_eq!(t.sessions, ["s-1"]);
        assert_eq!(
            t.all_sessions().into_iter().collect::<Vec<_>>(),
            ["s-1", "s-2"]
        );
    }

    #[test]
    fn an_attempts_mark_is_no_bots() {
        let token = Fence::new();
        let m = mark(Path::new("/data"), "bot/x/../k", 3, &token);
        let (who, n, read) = read_mark(&m).unwrap();
        assert!(who.starts_with("task-") && n == 3 && read == token);
        assert!(!m.contains("constructs") && !m.contains(".."));
        assert_eq!(read_mark("/data/constructs:bot-1:r1:x;"), None);
        assert_eq!(format!("{token:?}"), "Fence(..)");
    }

    #[test]
    fn the_token_does_not_leave_and_only_the_last_one_counts() {
        let token = Fence::new();
        let attempt = Attempt {
            n: 1,
            token: token.clone(),
            ..Default::default()
        };
        let mut t = Task {
            id: "t".into(),
            attempt: Some(attempt),
            ..Default::default()
        };
        assert!(t.current(&token) && !t.current(&Fence::new()) && !t.current(&Fence::default()));
        let out = serde_json::to_string(&(t.shown(), t.short())).unwrap();
        assert!(!out.contains(&token.0) && !out.contains("\"token\""));
        assert_eq!(t.run().as_deref(), Some("t/a1"));
        t.attempt.as_mut().unwrap().ended_ms = Some(1);
        assert!(!t.current(&token));
    }

    #[test]
    fn names_are_no_paths() {
        assert_eq!(file_name("bot/b/../k"), "bot_b____k.json");
        assert!(is_step("api") && is_step("a") && is_step("a1b"));
        for bad in ["a1", "a22", "..", "x/y", "x_y", ""] {
            assert!(!is_step(bad), "{bad}");
        }
    }
}
