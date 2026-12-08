//! A task's own context (OR-03, ADR 0009): what Deck keeps about a task,
//! apart from the events it observed and from the agent's memory.
//!
//! The context holds the goal, the user's constraints and decisions, the
//! current state, open questions and artifact references. It changes only
//! by revisions: an edit names the revision it was made against and its
//! source; a stale or invalid edit is refused as a whole. The goal never
//! changes, and only the user changes constraints and decisions: an
//! agent's answer, a tool's output or a summary can update the state, the
//! questions and the artifacts, never what the user decided. Every
//! revision is kept in the journal, so replacing the state with a shorter
//! one loses nothing.
//!
//! A [`Handoff`] is the compact text Deck builds from a context to start
//! a new session on the task. It is what Deck sends, not the model's input
//! (the agent adds its own instructions and memory), and a new session
//! with a handoff is not a resumed one.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::artifact::{find_secret, ArtifactRef};
use crate::store::{Entry, Store, StoreError};
use crate::telemetry::Tally;

const SNAPSHOT: &str = "contexts";
pub const MAX_STATE_BYTES: usize = 8 * 1024;
pub const MAX_GOAL_BYTES: usize = 32 * 1024;
pub const MAX_NOTE_BYTES: usize = 2 * 1024;
pub const MAX_NOTES: usize = 50;
pub const MAX_ARTIFACTS: usize = 100;

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    User,
    /// The agent's answer to an orchestrated turn.
    Agent {
        turn: String,
    },
    /// A tool's output (a local check, a file read).
    Tool {
        name: String,
    },
    /// Deck itself (a summary it made).
    Orchestrator,
}

impl Source {
    pub fn label(&self) -> String {
        match self {
            Source::User => "user".into(),
            Source::Agent { turn } => format!("agent:{turn}"),
            Source::Tool { name } => format!("tool:{name}"),
            Source::Orchestrator => "orchestrator".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub source: Source,
    /// The revision that added it.
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskContext {
    pub task: String,
    pub revision: u64,
    pub goal: String,
    pub workspace: Option<String>,
    pub constraints: Vec<Note>,
    pub decisions: Vec<Note>,
    pub state: Option<Note>,
    pub questions: Vec<Note>,
    pub artifacts: Vec<ArtifactRef>,
    /// Next note number.
    next: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    /// Replaces the current state (any source).
    SetState {
        text: String,
    },
    AddQuestion {
        text: String,
    },
    CloseQuestion {
        id: String,
    },
    /// The user's only.
    AddConstraint {
        text: String,
    },
    RemoveConstraint {
        id: String,
    },
    AddDecision {
        text: String,
    },
    RemoveDecision {
        id: String,
    },
    LinkArtifact {
        artifact: ArtifactRef,
    },
    UnlinkArtifact {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    /// The revision the edit was made against.
    pub base: u64,
    pub source: Source,
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ContextError {
    NotFound(String),
    /// Made against an older revision: read the context again.
    Stale {
        current: u64,
    },
    /// The source may not make this change.
    Forbidden(String),
    Invalid(String),
    Store(String),
}

impl std::fmt::Display for ContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContextError::NotFound(t) => write!(f, "no context for task {t}"),
            ContextError::Stale { current } => {
                write!(f, "the context changed (revision {current}): read it again")
            }
            ContextError::Forbidden(e) | ContextError::Invalid(e) | ContextError::Store(e) => {
                write!(f, "{e}")
            }
        }
    }
}

impl std::error::Error for ContextError {}

/// A goal the context may keep: not empty, bounded, no secret.
pub fn check_goal(goal: &str) -> Result<(), ContextError> {
    if goal.trim().is_empty() {
        return Err(ContextError::Invalid("the goal is empty".into()));
    }
    if goal.len() > MAX_GOAL_BYTES {
        return Err(ContextError::Invalid(format!(
            "the goal has {} bytes, more than {MAX_GOAL_BYTES}",
            goal.len()
        )));
    }
    if let Some(what) = find_secret(goal) {
        return Err(ContextError::Invalid(format!(
            "the goal looks like it holds a secret ({what})"
        )));
    }
    Ok(())
}

impl TaskContext {
    pub fn new(task: &str, goal: &str, workspace: Option<String>) -> Self {
        TaskContext {
            task: task.to_string(),
            revision: 1,
            goal: goal.to_string(),
            workspace,
            constraints: Vec::new(),
            decisions: Vec::new(),
            state: None,
            questions: Vec::new(),
            artifacts: Vec::new(),
            next: 1,
        }
    }

    /// The context after `edit`, or why it is refused; `self` is unchanged
    /// either way.
    pub fn apply(&self, edit: &Edit) -> Result<TaskContext, ContextError> {
        self.apply_as(edit, true)
    }

    /// `strict`: a new edit, checked against the rules. Not strict: one
    /// from the journal, valid when it was written; it is applied as
    /// recorded, so a rule tightened later does not drop it (and every
    /// edit after it with it).
    fn apply_as(&self, edit: &Edit, strict: bool) -> Result<TaskContext, ContextError> {
        if strict && edit.base != self.revision {
            return Err(ContextError::Stale {
                current: self.revision,
            });
        }
        if strict && edit.changes.is_empty() {
            return Err(ContextError::Invalid("the edit changes nothing".into()));
        }
        let user = edit.source == Source::User;
        let mut c = self.clone();
        c.revision += 1;
        for change in &edit.changes {
            let text_ok = |text: &str, max: usize| -> Result<String, ContextError> {
                let t = text.trim();
                if !strict {
                    return Ok(t.to_string());
                }
                if t.is_empty() {
                    return Err(ContextError::Invalid("empty text".into()));
                }
                if t.len() > max {
                    return Err(ContextError::Invalid(format!(
                        "the text has {} bytes, more than {max}",
                        t.len()
                    )));
                }
                if let Some(what) = find_secret(t) {
                    return Err(ContextError::Invalid(format!(
                        "the text looks like it holds a secret ({what})"
                    )));
                }
                Ok(t.to_string())
            };
            let only_user = |what: &str| -> Result<(), ContextError> {
                if user || !strict {
                    Ok(())
                } else {
                    Err(ContextError::Forbidden(format!(
                        "only the user changes the task's {what} ({} may not)",
                        edit.source.label()
                    )))
                }
            };
            let r = (|| -> Result<(), ContextError> {
                match change {
                    Change::SetState { text } => {
                        let text = text_ok(text, MAX_STATE_BYTES)?;
                        c.state = Some(c.note(text, &edit.source));
                    }
                    Change::AddQuestion { text } => {
                        let note = c.note(text_ok(text, MAX_NOTE_BYTES)?, &edit.source);
                        push(&mut c.questions, note, "questions")?;
                    }
                    Change::CloseQuestion { id } => remove(&mut c.questions, id)?,
                    Change::AddConstraint { text } => {
                        only_user("constraints")?;
                        let note = c.note(text_ok(text, MAX_NOTE_BYTES)?, &edit.source);
                        push(&mut c.constraints, note, "constraints")?;
                    }
                    Change::RemoveConstraint { id } => {
                        only_user("constraints")?;
                        remove(&mut c.constraints, id)?;
                    }
                    Change::AddDecision { text } => {
                        only_user("decisions")?;
                        let note = c.note(text_ok(text, MAX_NOTE_BYTES)?, &edit.source);
                        push(&mut c.decisions, note, "decisions")?;
                    }
                    Change::RemoveDecision { id } => {
                        only_user("decisions")?;
                        remove(&mut c.decisions, id)?;
                    }
                    Change::LinkArtifact { artifact } => {
                        if artifact.task != c.task {
                            return Err(ContextError::Forbidden(format!(
                                "artifact {} belongs to task {}",
                                artifact.id, artifact.task
                            )));
                        }
                        if c.workspace.as_deref() != Some(artifact.workspace.as_str()) {
                            return Err(ContextError::Forbidden(format!(
                                "artifact {} is outside the task's workspace",
                                artifact.id
                            )));
                        }
                        c.artifacts.retain(|a| a.path != artifact.path);
                        if c.artifacts.len() >= MAX_ARTIFACTS {
                            return Err(ContextError::Invalid("too many artifacts".into()));
                        }
                        c.artifacts.push(artifact.clone());
                    }
                    Change::UnlinkArtifact { id } => {
                        let before = c.artifacts.len();
                        c.artifacts.retain(|a| a.id != *id);
                        if c.artifacts.len() == before {
                            return Err(ContextError::Invalid(format!("no artifact {id}")));
                        }
                    }
                }
                Ok(())
            })();
            if strict {
                r?;
            }
        }
        Ok(c)
    }

    fn note(&mut self, text: String, source: &Source) -> Note {
        let id = format!("n{}", self.next);
        self.next += 1;
        Note {
            id,
            text,
            source: source.clone(),
            revision: self.revision,
        }
    }

    /// The compact package for a new session on this task.
    pub fn handoff(&self) -> Handoff {
        let mut t = String::new();
        t.push_str(&format!(
            "Deck task handoff (revision {}). This continues a task started in another session; that session's history is not included.\n\n",
            self.revision
        ));
        t.push_str(&format!("Goal:\n{}\n", self.goal));
        let list = |t: &mut String, title: &str, notes: &[Note]| {
            if !notes.is_empty() {
                t.push_str(&format!("\n{title}:\n"));
                for n in notes {
                    t.push_str(&format!("- {}\n", n.text));
                }
            }
        };
        list(&mut t, "Constraints (from the user)", &self.constraints);
        list(&mut t, "Decisions (from the user)", &self.decisions);
        if let Some(s) = &self.state {
            t.push_str(&format!(
                "\nState so far ({}):\n{}\n",
                s.source.label(),
                s.text
            ));
        }
        list(&mut t, "Open questions", &self.questions);
        if !self.artifacts.is_empty() {
            t.push_str("\nFiles (read them as needed; path, bytes, sha256 prefix):\n");
            for a in &self.artifacts {
                t.push_str(&format!(
                    "- {} · {} · {}\n",
                    a.path,
                    a.size,
                    &a.sha256[..12]
                ));
            }
        }
        let mut artifact_bytes = Tally::default();
        for a in &self.artifacts {
            artifact_bytes.add(Some(a.size));
        }
        Handoff {
            bytes: t.len() as u64,
            text: t,
            artifact_bytes: artifact_bytes.known,
            artifacts: self.artifacts.len() as u64,
            revision: self.revision,
        }
    }
}

fn push(list: &mut Vec<Note>, note: Note, what: &str) -> Result<(), ContextError> {
    if list.len() >= MAX_NOTES {
        return Err(ContextError::Invalid(format!("too many {what}")));
    }
    list.push(note);
    Ok(())
}

fn remove(list: &mut Vec<Note>, id: &str) -> Result<(), ContextError> {
    let before = list.len();
    list.retain(|n| n.id != id);
    if list.len() == before {
        return Err(ContextError::Invalid(format!("no note {id}")));
    }
    Ok(())
}

/// What Deck would send to start a new session on the task, and its size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub text: String,
    /// Bytes of `text`: Deck's payload, not tokens and not the model's
    /// whole input.
    pub bytes: u64,
    /// Bytes of the referenced files (not sent).
    pub artifact_bytes: u64,
    pub artifacts: u64,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContextEntry {
    Created {
        task: String,
        goal: String,
        workspace: Option<String>,
    },
    Edited {
        task: String,
        edit: Edit,
        revision: u64,
    },
}

impl Entry for ContextEntry {}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    last_seq: u64,
    contexts: BTreeMap<String, TaskContext>,
}

/// The contexts of all tasks: a journal of every revision and a snapshot.
pub struct Contexts {
    store: Store<ContextEntry>,
    contexts: BTreeMap<String, TaskContext>,
    /// A write failed: nothing more is accepted until reopened.
    halted: Option<String>,
}

impl Contexts {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, ContextError> {
        let store: Store<ContextEntry> = Store::open_or_create(dir, "contexts")
            .map_err(|e| ContextError::Store(e.to_string()))?;
        let snap: Option<Snapshot> = store.read_snapshot(SNAPSHOT).unwrap_or(None);
        let (mut contexts, from) = match snap {
            Some(s) if s.last_seq <= store.last_seq() => (s.contexts, s.last_seq),
            _ => (BTreeMap::new(), 0),
        };
        for r in store.records().iter().filter(|r| r.seq > from) {
            fold(&mut contexts, &r.entry);
        }
        Ok(Contexts {
            store,
            contexts,
            halted: None,
        })
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    pub fn get(&self, task: &str) -> Option<&TaskContext> {
        self.contexts.get(task)
    }

    /// Every revision of `task`'s context, oldest first, rebuilt from the
    /// journal.
    pub fn history(&self, task: &str) -> Vec<TaskContext> {
        let mut one = BTreeMap::new();
        let mut out = Vec::new();
        for r in self.store.records() {
            let mine = match &r.entry {
                ContextEntry::Created { task: t, .. } | ContextEntry::Edited { task: t, .. } => {
                    t == task
                }
            };
            if mine {
                fold(&mut one, &r.entry);
                if let Some(c) = one.get(task) {
                    out.push(c.clone());
                }
            }
        }
        out
    }

    pub fn create(
        &mut self,
        task: &str,
        goal: &str,
        workspace: Option<String>,
    ) -> Result<&TaskContext, ContextError> {
        check_goal(goal)?;
        if self.contexts.contains_key(task) {
            return Err(ContextError::Invalid(format!(
                "task {task} already has a context"
            )));
        }
        self.write(ContextEntry::Created {
            task: task.to_string(),
            goal: goal.to_string(),
            workspace,
        })?;
        Ok(&self.contexts[task])
    }

    /// Applies `edit` atomically: journaled and kept only if every change
    /// is valid for its source against the current revision.
    pub fn edit(&mut self, task: &str, edit: Edit) -> Result<&TaskContext, ContextError> {
        let current = self
            .contexts
            .get(task)
            .ok_or_else(|| ContextError::NotFound(task.to_string()))?;
        let next = current.apply(&edit)?;
        self.write(ContextEntry::Edited {
            task: task.to_string(),
            edit,
            revision: next.revision,
        })?;
        Ok(&self.contexts[task])
    }

    fn write(&mut self, entry: ContextEntry) -> Result<(), ContextError> {
        if let Some(h) = &self.halted {
            return Err(ContextError::Store(format!("context store halted: {h}")));
        }
        let halt = |s: &mut Self, e: StoreError| {
            let msg = e.to_string();
            s.halted = Some(msg.clone());
            ContextError::Store(msg)
        };
        if let Err(e) = self.store.append(entry.clone()) {
            return Err(halt(self, e));
        }
        fold(&mut self.contexts, &entry);
        let snap = Snapshot {
            last_seq: self.store.last_seq(),
            contexts: self.contexts.clone(),
        };
        if let Err(e) = self.store.write_snapshot(SNAPSHOT, &snap) {
            return Err(halt(self, e));
        }
        Ok(())
    }

    #[doc(hidden)]
    pub fn inject_fault(&mut self, fault: crate::store::Fault) {
        self.store.inject(fault);
    }
}

fn fold(contexts: &mut BTreeMap<String, TaskContext>, entry: &ContextEntry) {
    match entry {
        ContextEntry::Created {
            task,
            goal,
            workspace,
        } => {
            contexts
                .entry(task.clone())
                .or_insert_with(|| TaskContext::new(task, goal, workspace.clone()));
        }
        ContextEntry::Edited { task, edit, .. } => {
            if let Some(c) = contexts.get(task) {
                // Journaled edits were valid when written: applied as
                // recorded, not checked again.
                if let Ok(next) = c.apply_as(edit, false) {
                    contexts.insert(task.clone(), next);
                }
            }
        }
    }
}
