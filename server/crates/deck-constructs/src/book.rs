//! Holds without the engine: what waits for the user, for bots and for tasks
//! (ADR 0018). This is the boundary; its life (find, spend, answer, how the
//! next session is told) comes out of `hold.rs` behind it.
//!
//! A grant fits one digest once: a changed command or script asks again.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Whose hold it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum Subject {
    Bot {
        bot: String,
        task: Option<String>,
        run: String,
    },
    Task {
        task: String,
        attempt: String,
    },
}

impl Subject {
    /// The same work in another run or attempt: its answers still hold.
    pub fn same_work(&self, other: &Subject) -> bool {
        match (self, other) {
            (
                Subject::Bot { bot, task, .. },
                Subject::Bot {
                    bot: b, task: t, ..
                },
            ) => (bot, task) == (b, t),
            (Subject::Task { task, .. }, Subject::Task { task: t, .. }) => task == t,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// ICE or the policy asks about a call.
    #[default]
    Call,
    /// The agent asks.
    Question,
    /// A limit of the task is reached.
    Limit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Open,
    Later,
    /// May run once, and has not yet.
    Allowed,
    Spent,
    /// Was let through, and the session was cut: nobody knows.
    MaybeRan,
    Declined,
    Replied,
    Withdrawn,
    /// What it stood on changed.
    Stale,
}

/// What is to be asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub subject: Subject,
    pub kind: Kind,
    pub tool: String,
    /// The call's input, or `{question}`.
    pub call: Value,
    pub cwd: Option<String>,
    /// Of tool, folder, input and the script it runs.
    pub digest: String,
    pub rule: String,
    pub risk: String,
}

/// A hold of a task, as `deck.task.holds` shows it. The fields are named as
/// those of a bot's hold (`deck.construct.hold.list`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// `H-<n>`
    pub id: String,
    pub subject: Subject,
    pub kind: Kind,
    pub tool: String,
    pub call: Value,
    pub cwd: Option<String>,
    pub digest: String,
    pub rule: String,
    pub risk: String,
    pub advice: Option<String>,
    pub consequence: Option<String>,
    pub at_ms: u64,
    pub state: State,
    /// An answer names it: one to an older state is refused.
    pub seq: u64,
    /// The user's words, and until when they put it off.
    pub text: Option<String>,
    pub until_ms: Option<u64>,
}

/// The reply of `deck.task.holds` and `.hold.answer`: the open ones.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub holds: Vec<Shown>,
}

/// The user's answer; the words are those of `deck.construct.hold.answer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    AllowOnce,
    Decline { text: Option<String> },
    Reply { text: String },
    Later { until_ms: Option<u64> },
}

/// What the book says of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// Allowed, and used up by this.
    Goes,
    /// Waits for the user under this id.
    Waits(String),
    /// The user said no, with these words.
    No(Option<String>),
}

/// The boundary to the book.
pub trait Book: Send + Sync {
    /// Finds the hold of the same work and digest and spends its grant, or
    /// asks. On disk when it returns.
    fn put(&self, ask: &Ask, now: u64) -> Result<Said, String>;
    fn answer(&self, id: &str, seq: u64, answer: &Answer, now: u64) -> Result<Shown, String>;
    /// The open ones; `task`: of that one alone.
    fn open(&self, task: Option<&str>) -> Vec<Shown>;
    /// What the next session of this work is told, once.
    fn tell(&self, subject: &Subject) -> Vec<Shown>;
    /// This attempt is over. `cut`: not in order, so a call it was let through
    /// may have run or not, and what it was told the next one hears again.
    fn over(&self, _subject: &Subject, _cut: bool) -> Result<(), String> {
        Ok(())
    }
}

/// A book in memory.
#[derive(Default)]
pub struct FakeBook(Mutex<Vec<(Shown, bool)>>);

impl Book for FakeBook {
    fn put(&self, ask: &Ask, now: u64) -> Result<Said, String> {
        let mut all = self.0.lock().map_err(|e| e.to_string())?;
        let same = |h: &Shown| h.subject.same_work(&ask.subject) && h.digest == ask.digest;
        let known = all.iter_mut().rev().map(|(h, _)| h).find(|h| same(h));
        if let Some(h) = known {
            match h.state {
                State::Open | State::Later => return Ok(Said::Waits(h.id.clone())),
                State::Declined => return Ok(Said::No(h.text.clone())),
                State::Allowed => {
                    (h.state, h.seq) = (State::Spent, h.seq + 1);
                    return Ok(Said::Goes);
                }
                _ => {}
            }
        }
        let id = format!("H-{}", all.len() + 1);
        let hold = Shown {
            id: id.clone(),
            subject: ask.subject.clone(),
            kind: ask.kind,
            tool: ask.tool.clone(),
            call: ask.call.clone(),
            cwd: ask.cwd.clone(),
            digest: ask.digest.clone(),
            rule: ask.rule.clone(),
            risk: ask.risk.clone(),
            advice: None,
            consequence: None,
            at_ms: now,
            state: State::Open,
            seq: 1,
            text: None,
            until_ms: None,
        };
        all.push((hold, false));
        Ok(Said::Waits(id))
    }
    fn answer(&self, id: &str, seq: u64, answer: &Answer, _now: u64) -> Result<Shown, String> {
        let mut all = self.0.lock().map_err(|e| e.to_string())?;
        let found = all.iter_mut().find(|(h, _)| h.id == id);
        let (h, tell) = found.ok_or(format!("no hold {id}"))?;
        if h.seq != seq || !matches!(h.state, State::Open | State::Later) {
            return Err(format!("{id} is answered already"));
        }
        h.seq += 1;
        (h.state, h.text, h.until_ms) = match answer.clone() {
            Answer::AllowOnce => (State::Allowed, None, None),
            Answer::Decline { text } => (State::Declined, text, None),
            Answer::Reply { text } => (State::Replied, Some(text), None),
            Answer::Later { until_ms } => (State::Later, None, until_ms),
        };
        *tell = h.state != State::Later;
        Ok(h.clone())
    }
    fn open(&self, task: Option<&str>) -> Vec<Shown> {
        let all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let of = |h: &Shown| match (&h.subject, task) {
            (_, None) => true,
            (Subject::Task { task: t, .. }, Some(task)) => t == task,
            _ => false,
        };
        let open = |h: &Shown| matches!(h.state, State::Open | State::Later);
        let all = all.iter().map(|(h, _)| h);
        all.filter(|h| open(h) && of(h)).cloned().collect()
    }
    fn tell(&self, subject: &Subject) -> Vec<Shown> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let all = all.iter_mut();
        all.filter(|(h, tell)| *tell && h.subject.same_work(subject))
            .map(|(h, tell)| {
                *tell = false;
                h.clone()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_samples_are_what_the_types_say() {
        for text in [
            include_str!("../../../fixtures/orch/deck.task.holds.json"),
            include_str!("../../../fixtures/orch/deck.task.hold.answer.json"),
        ] {
            let v: Value = serde_json::from_str(text).unwrap();
            let read: List = serde_json::from_value(v["result"].clone()).unwrap();
            assert_eq!(serde_json::to_value(&read).unwrap(), v["result"]);
        }
    }

    #[test]
    fn a_grant_is_used_once_and_by_the_next_attempt_too() {
        let book = FakeBook::default();
        let ask = |attempt: &str, digest: &str| Ask {
            subject: Subject::Task {
                task: "t".into(),
                attempt: attempt.into(),
            },
            kind: Kind::Call,
            tool: "Bash".into(),
            call: Value::Null,
            cwd: None,
            digest: digest.into(),
            rule: "push".into(),
            risk: String::new(),
        };
        let id = "H-1".to_string();
        assert_eq!(book.put(&ask("t/a1", "x"), 0), Ok(Said::Waits(id.clone())));
        book.answer(&id, 1, &Answer::AllowOnce, 0).unwrap();
        assert!(book.answer(&id, 1, &Answer::AllowOnce, 0).is_err());
        assert_eq!(book.tell(&ask("t/a2", "x").subject).len(), 1);
        assert_eq!(book.put(&ask("t/a2", "x"), 0), Ok(Said::Goes));
        assert_eq!(
            book.put(&ask("t/a2", "x"), 0),
            Ok(Said::Waits("H-2".into()))
        );
    }
}
