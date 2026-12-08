//! Session events and their storage.
//!
//! A session directory holds three files:
//!
//! - `session.json`: schema version and the session's fixed configuration;
//! - `journal.jsonl`: one [`EventRecord`] per line, appended and synced
//!   before the runtime acts on it. It is the source of truth and is never
//!   rewritten by the runtime, only cut back to its last whole line after a
//!   crash left half a line;
//! - `context.json`: the working context snapshot with the journal `seq` it
//!   reflects, replaced atomically (written aside, then renamed). It is a
//!   cache: missing or unreadable, it is rebuilt from the journal.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::ContextSnapshot;
use crate::exec::ShellStatus;
use crate::provider::{Message, ModelResponse, ProviderError, StopReason};
use crate::telemetry::IterationMetrics;

/// Version of all three files.
pub const SCHEMA: u32 = 1;

pub(crate) const SESSION_FILE: &str = "session.json";
pub(crate) const JOURNAL_FILE: &str = "journal.jsonl";
pub(crate) const CONTEXT_FILE: &str = "context.json";

/// One journal line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    /// 1, 2, 3, … within the session, no gaps.
    pub seq: u64,
    pub at_ms: u64,
    pub event: Event,
}

/// Everything that happens in a session, independent of the provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    TurnStarted {
        turn: u64,
        input: String,
    },
    ModelResponded {
        turn: u64,
        iteration: u32,
        response: ModelResponse,
    },
    /// The provider failed; nothing was added to the context.
    ProviderFailed {
        turn: u64,
        iteration: u32,
        error: ProviderError,
    },
    /// The provider's answer broke the contract and was not used.
    ResponseRejected {
        turn: u64,
        iteration: u32,
        reason: String,
        response: ModelResponse,
    },
    /// Written right before a command runs: a call with this event and no
    /// result had an effect nobody knows.
    ToolStarted {
        turn: u64,
        call_id: String,
        name: String,
        arguments: Value,
    },
    ToolResult {
        turn: u64,
        call_id: String,
        outcome: ToolOutcome,
        /// What the model gets.
        content: String,
        is_error: bool,
    },
    Metrics {
        metrics: IterationMetrics,
    },
    ContextReplaced {
        from_revision: u64,
        messages: Vec<Message>,
    },
    TurnFinished {
        turn: u64,
        outcome: TurnOutcome,
    },
}

/// What became of one tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolOutcome {
    /// The command ran and its end was seen.
    Ran {
        status: ShellStatus,
        timeout_ms: u64,
        duration_ms: u64,
        stdout_omitted: u64,
        stderr_omitted: u64,
    },
    /// Unknown tool or invalid arguments; nothing ran.
    Rejected,
    /// Not run: cancel, a limit, or the session stopped before it.
    Skipped,
    /// The command could not be started.
    Failed,
    /// It may have run; its effect is unknown. Never run again by itself.
    Unknown,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed {
        text: String,
        stop_reason: StopReason,
    },
    Cancelled,
    BudgetExhausted {
        limit: Limit,
    },
    Failed {
        error: String,
    },
    /// The process stopped mid-turn; found when the session was reopened.
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    ModelCalls,
    ToolCalls,
    Tokens,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Io(String),
    Corrupt(String),
    UnsupportedSchema(u32),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "storage: {e}"),
            StoreError::Corrupt(e) => write!(f, "corrupt session data: {e}"),
            StoreError::UnsupportedSchema(v) => write!(f, "unsupported schema version {v}"),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e.to_string())
    }
}

/// The journal file and the records read from or written to it.
pub(crate) struct Journal {
    path: PathBuf,
    records: Vec<EventRecord>,
}

impl Journal {
    pub(crate) fn create(dir: &Path) -> Result<Self, StoreError> {
        let path = dir.join(JOURNAL_FILE);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            path,
            records: Vec::new(),
        })
    }

    /// Reads the journal; half a line at the end (a write cut short by a
    /// crash) is dropped from the file. Anything else unreadable is an error.
    pub(crate) fn load(dir: &Path) -> Result<Self, StoreError> {
        let path = dir.join(JOURNAL_FILE);
        let bytes = fs::read(&path)?;
        let mut records: Vec<EventRecord> = Vec::new();
        let mut good = 0usize;
        let mut rest = &bytes[..];
        while let Some(end) = rest.iter().position(|&b| b == b'\n') {
            let line = &rest[..end];
            let record: EventRecord = serde_json::from_slice(line).map_err(|e| {
                StoreError::Corrupt(format!("journal line {}: {e}", records.len() + 1))
            })?;
            let expected = records.len() as u64 + 1;
            if record.seq != expected {
                return Err(StoreError::Corrupt(format!(
                    "journal seq {} where {expected} was expected",
                    record.seq
                )));
            }
            records.push(record);
            good += end + 1;
            rest = &rest[end + 1..];
        }
        if good < bytes.len() {
            let file = OpenOptions::new().write(true).open(&path)?;
            file.set_len(good as u64)?;
            file.sync_all()?;
        }
        Ok(Self { path, records })
    }

    pub(crate) fn records(&self) -> &[EventRecord] {
        &self.records
    }

    pub(crate) fn last_seq(&self) -> u64 {
        self.records.len() as u64
    }

    /// Writes and syncs one event; only then is it part of the journal.
    pub(crate) fn append(&mut self, event: Event) -> Result<&EventRecord, StoreError> {
        let record = EventRecord {
            seq: self.last_seq() + 1,
            at_ms: now_ms(),
            event,
        };
        let mut line = serde_json::to_vec(&record).map_err(|e| StoreError::Io(e.to_string()))?;
        line.push(b'\n');
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(&line)?;
        file.sync_data()?;
        self.records.push(record);
        Ok(self.records.last().unwrap())
    }
}

#[derive(Serialize, Deserialize)]
struct Versioned<T> {
    schema: u32,
    #[serde(flatten)]
    body: T,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredContext {
    pub journal_seq: u64,
    pub snapshot: ContextSnapshot,
}

/// Writes `value` to `dir/name` atomically: aside first, synced, renamed.
pub(crate) fn write_versioned<T: Serialize>(
    dir: &Path,
    name: &str,
    body: &T,
) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec_pretty(&Versioned {
        schema: SCHEMA,
        body,
    })
    .map_err(|e| StoreError::Io(e.to_string()))?;
    let tmp = dir.join(format!("{name}.tmp"));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, dir.join(name))?;
    Ok(())
}

pub(crate) fn read_versioned<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<T, StoreError> {
    let bytes = fs::read(dir.join(name))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| StoreError::Corrupt(format!("{name}: {e}")))?;
    let schema = value.get("schema").and_then(Value::as_u64).unwrap_or(0) as u32;
    if schema != SCHEMA {
        return Err(StoreError::UnsupportedSchema(schema));
    }
    let versioned: Versioned<T> =
        serde_json::from_value(value).map_err(|e| StoreError::Corrupt(format!("{name}: {e}")))?;
    Ok(versioned.body)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
