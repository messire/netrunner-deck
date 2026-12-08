//! Session events and their storage.
//!
//! A session directory holds three files and a lock:
//!
//! - `session.json`: schema version and the session's fixed configuration;
//! - `journal.jsonl`: one [`EventRecord`] per line, appended and synced
//!   before the runtime acts on it. It is the source of truth and is never
//!   rewritten by the runtime, only cut back to its last whole line after a
//!   crash left half a line;
//! - `context.json`: the working context snapshot with the journal `seq` it
//!   reflects, replaced atomically (written aside, then renamed). It is a
//!   cache: missing or unreadable, it is rebuilt from the journal;
//! - `lock`: empty; an open session holds an OS file lock on it, so one
//!   directory has one owner across threads, processes and path spellings.
//!   The OS drops the lock when the owner exits, also when it crashes.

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
pub(crate) const LOCK_FILE: &str = "lock";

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
    /// The process stopped mid-turn, or a journal write failed; found when
    /// the session was reopened.
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    ModelCalls,
    ToolCalls,
    /// The turn's token budget is spent.
    Tokens,
    /// A token budget is set but the provider left usage unknown, so it can
    /// no longer be enforced.
    TokenUsageUnknown,
    /// The model hit its output limit (`StopReason::MaxTokens`); its answer
    /// may be cut off and was not used.
    OutputTokens,
    /// The request or the answer did not fit the model's context window.
    ContextWindow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Io(String),
    Corrupt(String),
    UnsupportedSchema(u32),
    /// Another open session owns the directory.
    Locked(String),
    /// A journal write failed before anything reached the file: the event
    /// did not happen.
    NotWritten(String),
    /// A journal write failed part way or could not be synced: the event may
    /// or may not be in the file. Only reopening the session tells.
    Uncertain(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "storage: {e}"),
            StoreError::Corrupt(e) => write!(f, "corrupt session data: {e}"),
            StoreError::UnsupportedSchema(v) => write!(f, "unsupported schema version {v}"),
            StoreError::Locked(e) => write!(f, "session is open elsewhere: {e}"),
            StoreError::NotWritten(e) => write!(f, "journal write failed, nothing written: {e}"),
            StoreError::Uncertain(e) => write!(f, "journal write failed, outcome unknown: {e}"),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e.to_string())
    }
}

/// Takes the session directory's lock, or fails with [`StoreError::Locked`].
/// The lock lasts as long as the returned file is open.
///
/// A lock just released can look held for a moment on Unix: a process forked
/// by this one (for any command) shares the lock until it execs. So a busy
/// lock is retried for up to [`LOCK_WAIT`] before it counts as held.
pub(crate) fn lock_dir(dir: &Path) -> Result<fs::File, StoreError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(StoreError::Locked(dir.display().to_string()))
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// How long a busy lock is retried.
pub(crate) const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Test-only fault injection: makes the next matching write fail.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The next append of an event of this type (`"tool_started"`, ...).
    Append {
        event: &'static str,
        mode: AppendFault,
    },
    /// The next write of `context.json`.
    Snapshot,
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendFault {
    /// Nothing reaches the file.
    BeforeWrite,
    /// Half the line reaches the file.
    PartialWrite,
    /// The whole line reaches the file, then the sync "fails".
    AfterWrite,
}

/// The type tag an event is stored under.
pub(crate) fn event_type(event: &Event) -> String {
    serde_json::to_value(event)
        .ok()
        .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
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
    /// On [`StoreError::Uncertain`] the in-memory records no longer match
    /// the file, and the session must be reopened.
    pub(crate) fn append(
        &mut self,
        event: Event,
        fault: Option<AppendFault>,
    ) -> Result<&EventRecord, StoreError> {
        let record = EventRecord {
            seq: self.last_seq() + 1,
            at_ms: now_ms(),
            event,
        };
        let mut line =
            serde_json::to_vec(&record).map_err(|e| StoreError::NotWritten(e.to_string()))?;
        line.push(b'\n');
        let injected = || "injected fault".to_string();
        if fault == Some(AppendFault::BeforeWrite) {
            return Err(StoreError::NotWritten(injected()));
        }
        let mut file = OpenOptions::new()
            .append(true)
            .open(&self.path)
            .map_err(|e| StoreError::NotWritten(e.to_string()))?;
        if fault == Some(AppendFault::PartialWrite) {
            let _ = file.write_all(&line[..line.len() / 2]);
            return Err(StoreError::Uncertain(injected()));
        }
        file.write_all(&line)
            .map_err(|e| StoreError::Uncertain(e.to_string()))?;
        file.sync_data()
            .map_err(|e| StoreError::Uncertain(e.to_string()))?;
        if fault == Some(AppendFault::AfterWrite) {
            return Err(StoreError::Uncertain(injected()));
        }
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
