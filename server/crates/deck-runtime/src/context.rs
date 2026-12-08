//! The working context: the versioned list of messages the next model call
//! is built from. Every change bumps its revision. The system layer is not
//! part of it and cannot be replaced through it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::provider::{Message, ToolCall};

/// A copy of the working context at one revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextSnapshot {
    pub revision: u64,
    pub system: String,
    pub messages: Vec<Message>,
}

/// Why a replacement was refused. The context is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextError {
    /// The context changed since the snapshot the edit was made from.
    StaleRevision { expected: u64, actual: u64 },
    /// The new history breaks a rule (pairing, protected task, ids).
    Invalid(String),
    /// A turn is running; the context is edited between turns only.
    TurnInProgress,
}

impl std::fmt::Display for ContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContextError::StaleRevision { expected, actual } => {
                write!(f, "stale revision {expected}, the context is at {actual}")
            }
            ContextError::Invalid(why) => write!(f, "invalid history: {why}"),
            ContextError::TurnInProgress => write!(f, "a turn is running"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkingContext {
    revision: u64,
    system: String,
    messages: Vec<Message>,
}

impl WorkingContext {
    pub fn new(system: String) -> Self {
        Self {
            revision: 0,
            system,
            messages: Vec::new(),
        }
    }

    pub(crate) fn from_snapshot(snapshot: ContextSnapshot) -> Self {
        Self {
            revision: snapshot.revision,
            system: snapshot.system,
            messages: snapshot.messages,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn system(&self) -> &str {
        &self.system
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn snapshot(&self) -> ContextSnapshot {
        ContextSnapshot {
            revision: self.revision,
            system: self.system.clone(),
            messages: self.messages.clone(),
        }
    }

    pub(crate) fn push(&mut self, message: Message) {
        self.messages.push(message);
        self.revision += 1;
    }

    pub(crate) fn replace(&mut self, messages: Vec<Message>) {
        self.messages = messages;
        self.revision += 1;
    }

    /// Whether a tool call id was used anywhere in the context.
    pub(crate) fn has_call_id(&self, id: &str) -> bool {
        self.messages.iter().any(|m| match m {
            Message::Assistant { tool_calls, .. } => tool_calls.iter().any(|c| c.id == id),
            Message::ToolResult { call_id, .. } => call_id == id,
            Message::User { .. } => false,
        })
    }

    /// Calls of the last assistant message that have no result yet.
    pub(crate) fn open_calls(&self) -> Vec<ToolCall> {
        let Some(at) = self
            .messages
            .iter()
            .rposition(|m| matches!(m, Message::Assistant { .. }))
        else {
            return Vec::new();
        };
        let Message::Assistant { tool_calls, .. } = &self.messages[at] else {
            unreachable!()
        };
        let answered: HashSet<&str> = self.messages[at + 1..]
            .iter()
            .filter_map(|m| match m {
                Message::ToolResult { call_id, .. } => Some(call_id.as_str()),
                _ => None,
            })
            .collect();
        tool_calls
            .iter()
            .filter(|c| !answered.contains(c.id.as_str()))
            .cloned()
            .collect()
    }

    /// Checks a replacement history against this context: the revision it
    /// was made from, the pairing of calls and results, and that the current
    /// task (the last user message and everything after it) is kept as is.
    pub fn check_replacement(
        &self,
        expected_revision: u64,
        messages: &[Message],
    ) -> Result<(), ContextError> {
        if expected_revision != self.revision {
            return Err(ContextError::StaleRevision {
                expected: expected_revision,
                actual: self.revision,
            });
        }
        validate_history(messages).map_err(ContextError::Invalid)?;
        if let Some(at) = self
            .messages
            .iter()
            .rposition(|m| matches!(m, Message::User { .. }))
        {
            let task = &self.messages[at..];
            if !messages.ends_with(task) {
                return Err(ContextError::Invalid(
                    "the current task and what follows it must be kept unchanged".into(),
                ));
            }
        }
        Ok(())
    }
}

/// A history is valid when it starts with a user message, every tool call
/// has a unique non-empty id and exactly one result before the next user or
/// assistant message, and no result answers an unknown call.
pub fn validate_history(messages: &[Message]) -> Result<(), String> {
    if let Some(first) = messages.first() {
        if !matches!(first, Message::User { .. }) {
            return Err("the history must start with a user message".into());
        }
    }
    let mut seen = HashSet::new();
    let mut open: Vec<&str> = Vec::new();
    for message in messages {
        match message {
            Message::User { .. } | Message::Assistant { .. } => {
                if let Some(id) = open.first() {
                    return Err(format!("tool call {id} has no result"));
                }
                if let Message::Assistant { tool_calls, .. } = message {
                    for call in tool_calls {
                        if call.id.is_empty() {
                            return Err("a tool call has an empty id".into());
                        }
                        if !seen.insert(call.id.as_str()) {
                            return Err(format!("tool call id {} is used twice", call.id));
                        }
                        open.push(&call.id);
                    }
                }
            }
            Message::ToolResult { call_id, .. } => {
                let Some(at) = open.iter().position(|id| id == call_id) else {
                    return Err(format!("result {call_id} answers no open tool call"));
                };
                open.remove(at);
            }
        }
    }
    match open.first() {
        Some(id) => Err(format!("tool call {id} has no result")),
        None => Ok(()),
    }
}
