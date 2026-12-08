//! Durable state of one orchestrated unit (a task, a queue, a memory scope).
//!
//! A store directory holds:
//!
//! - `journal.jsonl`: one [`Record`] per line, appended and synced before
//!   the orchestrator acts on it. It is the source of truth and is never
//!   rewritten, only cut back to its last whole line after a crash left half
//!   a line;
//! - snapshots (`<name>.json`): derived state with a schema version,
//!   replaced atomically (written aside, synced, renamed). A missing
//!   snapshot is rebuilt from the journal by its owner;
//! - `lock`: empty; an open store holds an OS file lock on it, so one
//!   directory has one owner across threads, processes and path spellings.
//!   The OS drops the lock when the owner exits, also when it crashes, so a
//!   stale owner never needs manual cleanup.
//!
//! Actions with an effect outside the store follow *intent before action,
//! result after*: the entry announcing the action ([`Mark::Intent`]) is
//! durable before the action starts, and its result ([`Mark::Outcome`])
//! is appended after. An intent without an outcome when the store is
//! reopened is an action whose effect nobody knows ([`Store::open_intents`]);
//! the owner records it as uncertain and never repeats it by itself.
//!
//! A write whose outcome is unknown ([`StoreError::Uncertain`]) poisons the
//! store: every later append is refused until the store is reopened and the
//! journal read back, so nothing acts on a state that may differ from disk.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Version of the journal records and of every snapshot.
pub const SCHEMA: u32 = 1;

const JOURNAL_FILE: &str = "journal.jsonl";
const LOCK_FILE: &str = "lock";
const STORE_FILE: &str = "store.json";

/// How long a busy lock is retried before it counts as held. A lock just
/// released can look held for a moment on Unix: a process forked by this
/// one shares it until it execs.
pub const LOCK_WAIT: Duration = Duration::from_millis(500);

/// One journal line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record<E> {
    /// 1, 2, 3, … within the store, no gaps.
    pub seq: u64,
    pub at_ms: u64,
    pub entry: E,
}

/// What an entry means for recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark<'a> {
    /// An action with an outside effect is about to start.
    Intent(&'a str),
    /// The action with this id ended (in any way, uncertain included).
    Outcome(&'a str),
    Other,
}

/// An entry kept in a [`Store`]'s journal.
pub trait Entry: Serialize + DeserializeOwned + Clone {
    fn mark(&self) -> Mark<'_> {
        Mark::Other
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Io(String),
    Corrupt(String),
    UnsupportedSchema(u32),
    /// Another owner holds the directory.
    Locked(String),
    /// `create` on a directory that already holds a store.
    Exists(String),
    /// A write failed before anything reached the file: it did not happen.
    NotWritten(String),
    /// A write failed part way or could not be synced: it may or may not be
    /// in the file. The store is poisoned until reopened.
    Uncertain(String),
    /// An earlier write was uncertain; reopen the store to go on.
    Poisoned(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "storage: {e}"),
            StoreError::Corrupt(e) => write!(f, "corrupt store: {e}"),
            StoreError::UnsupportedSchema(v) => write!(f, "unsupported schema version {v}"),
            StoreError::Locked(e) => write!(f, "store is open elsewhere: {e}"),
            StoreError::Exists(e) => write!(f, "a store already exists at {e}"),
            StoreError::NotWritten(e) => write!(f, "write failed, nothing written: {e}"),
            StoreError::Uncertain(e) => write!(f, "write failed, outcome unknown: {e}"),
            StoreError::Poisoned(e) => {
                write!(
                    f,
                    "an earlier write had an unknown outcome ({e}); reopen the store"
                )
            }
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e.to_string())
    }
}

/// Test-only fault injection: makes the next matching write fail.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The next append of an entry whose serde tag `type` is this.
    Append { kind: String, mode: AppendFault },
    /// The next write of this snapshot.
    Snapshot(String),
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

/// The serde tag (`type`) an entry is stored under, if it has one.
pub fn entry_kind<E: Serialize>(entry: &E) -> String {
    serde_json::to_value(entry)
        .ok()
        .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

/// A journal line: the record's fields next to `schema`.
#[derive(Serialize, Deserialize)]
struct Versioned<T> {
    schema: u32,
    #[serde(flatten)]
    body: T,
}

/// A snapshot file: any serializable body, nested under `body`.
#[derive(Serialize, Deserialize)]
struct Nested<T> {
    schema: u32,
    body: T,
}

#[derive(Serialize, Deserialize)]
struct StoreInfo {
    kind: String,
}

/// A store directory, owned by this value while it lives.
pub struct Store<E> {
    dir: PathBuf,
    _lock: fs::File,
    records: Vec<Record<E>>,
    poisoned: Option<String>,
    faults: Vec<Fault>,
}

impl<E: Entry> Store<E> {
    /// Makes a new store of `kind` in `dir` (created if missing). Refuses a
    /// directory that already holds one.
    pub fn create(dir: impl AsRef<Path>, kind: &str) -> Result<Self, StoreError> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        let lock = lock_dir(&dir)?;
        if dir.join(JOURNAL_FILE).exists() {
            return Err(StoreError::Exists(dir.display().to_string()));
        }
        write_versioned(
            &dir,
            STORE_FILE,
            &StoreInfo {
                kind: kind.to_string(),
            },
        )?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(JOURNAL_FILE))?;
        sync_dir(&dir);
        Ok(Self {
            dir,
            _lock: lock,
            records: Vec::new(),
            poisoned: None,
            faults: Vec::new(),
        })
    }

    /// Opens an existing store of `kind`. Half a line at the end of the
    /// journal (a write cut short by a crash) is dropped from the file;
    /// anything else unreadable is an error.
    pub fn open(dir: impl AsRef<Path>, kind: &str) -> Result<Self, StoreError> {
        let dir = dir.as_ref().to_path_buf();
        if !dir.join(JOURNAL_FILE).exists() {
            return Err(StoreError::Io(format!("no store at {}", dir.display())));
        }
        let lock = lock_dir(&dir)?;
        let info: StoreInfo = read_versioned(&dir, STORE_FILE)?;
        if info.kind != kind {
            return Err(StoreError::Corrupt(format!(
                "{} holds a {} store, not {kind}",
                dir.display(),
                info.kind
            )));
        }
        let records = load_journal(&dir.join(JOURNAL_FILE))?;
        Ok(Self {
            dir,
            _lock: lock,
            records,
            poisoned: None,
            faults: Vec::new(),
        })
    }

    /// [`Store::open`] if `dir` holds a store, else [`Store::create`].
    pub fn open_or_create(dir: impl AsRef<Path>, kind: &str) -> Result<Self, StoreError> {
        if dir.as_ref().join(JOURNAL_FILE).exists() {
            Self::open(dir, kind)
        } else {
            Self::create(dir, kind)
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn records(&self) -> &[Record<E>] {
        &self.records
    }

    pub fn last_seq(&self) -> u64 {
        self.records.len() as u64
    }

    pub fn is_poisoned(&self) -> bool {
        self.poisoned.is_some()
    }

    /// Writes and syncs one entry; only then is it part of the journal.
    pub fn append(&mut self, entry: E) -> Result<&Record<E>, StoreError> {
        if let Some(why) = &self.poisoned {
            return Err(StoreError::Poisoned(why.clone()));
        }
        if let Mark::Intent(id) = entry.mark() {
            if self
                .open_intents()
                .iter()
                .any(|r| r.entry.mark() == Mark::Intent(id))
            {
                return Err(StoreError::NotWritten(format!(
                    "an action with id {id} is already open"
                )));
            }
        }
        let kind = entry_kind(&entry);
        let fault = self.take_fault(|f| match f {
            Fault::Append { kind: k, mode } if *k == kind => Some(*mode),
            _ => None,
        });
        let record = Record {
            seq: self.last_seq() + 1,
            at_ms: now_ms(),
            entry,
        };
        match write_record(&self.dir.join(JOURNAL_FILE), &record, fault) {
            Ok(()) => {
                self.records.push(record);
                Ok(self.records.last().expect("just pushed"))
            }
            Err(StoreError::Uncertain(why)) => {
                self.poisoned = Some(why.clone());
                Err(StoreError::Uncertain(why))
            }
            Err(other) => Err(other),
        }
    }

    /// Intents with no outcome, oldest first: actions that may have had an
    /// effect nobody saw end.
    pub fn open_intents(&self) -> Vec<&Record<E>> {
        let mut open: Vec<&Record<E>> = Vec::new();
        for record in &self.records {
            match record.entry.mark() {
                Mark::Intent(id) => {
                    if !open.iter().any(|r| r.entry.mark() == Mark::Intent(id)) {
                        open.push(record);
                    }
                }
                Mark::Outcome(id) => open.retain(|r| r.entry.mark() != Mark::Intent(id)),
                Mark::Other => {}
            }
        }
        open
    }

    /// Replaces snapshot `name` atomically.
    pub fn write_snapshot<T: Serialize>(&mut self, name: &str, body: &T) -> Result<(), StoreError> {
        check_name(name)?;
        let file = format!("{name}.json");
        if self
            .take_fault(|f| matches!(f, Fault::Snapshot(n) if n == name).then_some(()))
            .is_some()
        {
            return Err(StoreError::Io("injected fault".into()));
        }
        write_versioned(&self.dir, &file, body)
    }

    /// Snapshot `name`, or `None` when there is none.
    pub fn read_snapshot<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, StoreError> {
        check_name(name)?;
        let file = format!("{name}.json");
        if !self.dir.join(&file).exists() {
            return Ok(None);
        }
        read_versioned(&self.dir, &file).map(Some)
    }

    #[doc(hidden)]
    pub fn inject(&mut self, fault: Fault) {
        self.faults.push(fault);
    }

    fn take_fault<T>(&mut self, mut matches: impl FnMut(&Fault) -> Option<T>) -> Option<T> {
        let pos = self.faults.iter().position(|f| matches(f).is_some())?;
        let fault = self.faults.remove(pos);
        matches(&fault)
    }
}

fn check_name(name: &str) -> Result<(), StoreError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && name != "store"
        && name != "journal";
    if ok {
        Ok(())
    } else {
        Err(StoreError::Io(format!("not a snapshot name: {name:?}")))
    }
}

/// Takes the directory's lock, or fails with [`StoreError::Locked`]. The
/// lock lasts as long as the returned file is open.
fn lock_dir(dir: &Path) -> Result<fs::File, StoreError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(StoreError::Locked(dir.display().to_string()))
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

fn load_journal<E: DeserializeOwned>(path: &Path) -> Result<Vec<Record<E>>, StoreError> {
    let bytes = fs::read(path)?;
    let mut records: Vec<Record<E>> = Vec::new();
    let mut good = 0usize;
    let mut rest = &bytes[..];
    while let Some(end) = rest.iter().position(|&b| b == b'\n') {
        let line = &rest[..end];
        let value: Value = serde_json::from_slice(line)
            .map_err(|e| StoreError::Corrupt(format!("journal line {}: {e}", records.len() + 1)))?;
        let schema = value.get("schema").and_then(Value::as_u64).unwrap_or(0) as u32;
        if schema != SCHEMA {
            return Err(StoreError::UnsupportedSchema(schema));
        }
        let record: Versioned<Record<E>> = serde_json::from_value(value)
            .map_err(|e| StoreError::Corrupt(format!("journal line {}: {e}", records.len() + 1)))?;
        let record = record.body;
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
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(good as u64)?;
        file.sync_all()?;
    }
    Ok(records)
}

fn write_record<E: Serialize>(
    path: &Path,
    record: &Record<E>,
    fault: Option<AppendFault>,
) -> Result<(), StoreError> {
    let mut line = serde_json::to_vec(&Versioned {
        schema: SCHEMA,
        body: record,
    })
    .map_err(|e| StoreError::NotWritten(e.to_string()))?;
    line.push(b'\n');
    let injected = || "injected fault".to_string();
    if fault == Some(AppendFault::BeforeWrite) {
        return Err(StoreError::NotWritten(injected()));
    }
    let mut file = OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(|e| StoreError::NotWritten(e.to_string()))?;
    if fault == Some(AppendFault::PartialWrite) {
        let _ = file.write_all(&line[..line.len() / 2]);
        let _ = file.sync_data();
        return Err(StoreError::Uncertain(injected()));
    }
    file.write_all(&line)
        .map_err(|e| StoreError::Uncertain(e.to_string()))?;
    file.sync_data()
        .map_err(|e| StoreError::Uncertain(e.to_string()))?;
    if fault == Some(AppendFault::AfterWrite) {
        return Err(StoreError::Uncertain(injected()));
    }
    Ok(())
}

/// Writes `body` to `dir/name` atomically: aside first, synced, renamed.
fn write_versioned<T: Serialize>(dir: &Path, name: &str, body: &T) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec_pretty(&Nested {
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
    sync_dir(dir);
    Ok(())
}

fn read_versioned<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<T, StoreError> {
    let bytes = fs::read(dir.join(name))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| StoreError::Corrupt(format!("{name}: {e}")))?;
    let schema = value.get("schema").and_then(Value::as_u64).unwrap_or(0) as u32;
    if schema != SCHEMA {
        return Err(StoreError::UnsupportedSchema(schema));
    }
    let nested: Nested<T> =
        serde_json::from_value(value).map_err(|e| StoreError::Corrupt(format!("{name}: {e}")))?;
    Ok(nested.body)
}

/// Makes a rename or a new file in `dir` durable (Unix; Windows has no
/// directory handle to sync and commits the entry with the file).
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
