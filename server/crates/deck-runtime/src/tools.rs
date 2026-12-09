//! Deck's own tools for the agent (OR-04, ADR 0010): a short fixed catalog
//! the stock agent reaches through its documented extension mechanism (an
//! MCP server given with `--mcp-config`), and the checks around every call,
//! made here and not in the model: which tools and which checks the user
//! granted to the task, the input's shape, the check's definition as
//! granted, and the isolation it asks for.
//!
//! * [`catalog`]: the descriptors (name, version, purpose, input schema,
//!   rights). The agent lists them once; Claude Code loads a tool's schema
//!   when it needs it (tool search). Nothing of the catalog goes into a
//!   Deck task message or handoff.
//! * [`Policy`]: the user's checks (a program and its arguments, a folder
//!   inside the workspace, a timeout and an output limit) and the grants of
//!   each task. Only the user changes it; nothing a tool or the agent sends
//!   reaches it.
//! * [`decide`]: a call against the policy, or why it is refused (unknown
//!   tool, not granted, bad input, unknown or changed check, isolation that
//!   is not available). A refusal runs nothing.
//! * [`CallLog`]: the journal of calls (asked, refused, started, finished,
//!   lost) with times and output sizes, never inputs' free text or output.
//!   A call started and never seen finished (a restart) is recorded as lost
//!   and never run again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::artifact::{self, find_secret, ArtifactError};
use crate::store::{Entry, Mark, Store, StoreError};

pub const TOOL_ARTIFACTS: &str = "deck_artifacts";
pub const TOOL_ARTIFACT_READ: &str = "deck_artifact_read";
pub const TOOL_CHECK: &str = "deck_check";
pub const TOOL_MEMORY_SEARCH: &str = "deck_memory_search";
pub const TOOL_MEMORY_NOTE: &str = "deck_memory_note";

/// A check may run this long at most.
pub const MAX_CHECK_TIMEOUT_MS: u64 = 10 * 60 * 1000;
pub const DEFAULT_CHECK_TIMEOUT_MS: u64 = 2 * 60 * 1000;
/// Output kept per stream at most.
pub const MAX_CHECK_OUTPUT_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_CHECK_OUTPUT_BYTES: u64 = 64 * 1024;
pub const MAX_CHECKS: usize = 50;

/// One tool as the agent sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Descriptor {
    pub name: &'static str,
    pub version: u32,
    pub purpose: &'static str,
    pub input_schema: Value,
    /// What a call may touch.
    pub rights: &'static [&'static str],
}

/// The whole catalog: five tools, each short.
pub fn catalog() -> Vec<Descriptor> {
    vec![
        Descriptor {
            name: TOOL_ARTIFACTS,
            version: 1,
            purpose: "List the files the user linked to the current Deck task (path, size, id).",
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            rights: &["read the task's artifact index"],
        },
        Descriptor {
            name: TOOL_ARTIFACT_READ,
            version: 1,
            purpose: "Read part of a file linked to the current Deck task, if it is unchanged.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "artifact_id": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "len": { "type": "integer", "minimum": 1, "maximum": artifact::MAX_READ_BYTES },
                },
                "required": ["artifact_id"],
                "additionalProperties": false,
            }),
            rights: &["read a linked file of the task's workspace"],
        },
        Descriptor {
            name: TOOL_CHECK,
            version: 1,
            purpose: "Run a check the user defined and granted to the current Deck task (e.g. the tests); returns its exit status and capped output.",
            input_schema: json!({
                "type": "object",
                "properties": { "check_id": { "type": "string" } },
                "required": ["check_id"],
                "additionalProperties": false,
            }),
            rights: &["run one user-defined program in the task's workspace"],
        },
        Descriptor {
            name: TOOL_MEMORY_SEARCH,
            version: 1,
            purpose: "Find the user's rules, facts and notes for this account, project and task that match some words; returns a few, each marked verified or not.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "maxLength": crate::memory::MAX_QUERY_BYTES },
                    "limit": { "type": "integer", "minimum": 1, "maximum": crate::memory::MAX_RESULTS },
                },
                "required": ["query"],
                "additionalProperties": false,
            }),
            rights: &["read Deck's memory for the task's account, project and task"],
        },
        Descriptor {
            name: TOOL_MEMORY_NOTE,
            version: 1,
            purpose: "Keep a short note for this task (or its project) in Deck's memory; it stays unverified until the user confirms it.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "maxLength": crate::memory::MAX_TEXT_BYTES },
                    "for_project": { "type": "boolean" },
                    "tags": { "type": "array", "items": { "type": "string" }, "maxItems": crate::memory::MAX_TAGS },
                },
                "required": ["text"],
                "additionalProperties": false,
            }),
            rights: &["add an unverified note to Deck's memory for the task or its project"],
        },
    ]
}

/// What a check needs from the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    /// Runs as the user, in the workspace folder, with a minimal
    /// environment: for the user's own trusted commands. The folder is not
    /// a sandbox.
    #[default]
    None,
    /// Untrusted or sensitive work: needs OS isolation Deck has verified.
    /// None is verified on any platform yet, so such a check is refused.
    Required,
}

/// A program the user lets a task run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Relative to the task's workspace; empty is the workspace itself.
    #[serde(default)]
    pub cwd: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default = "default_output")]
    pub max_output_bytes: u64,
    #[serde(default)]
    pub isolation: Isolation,
}

fn default_timeout() -> u64 {
    DEFAULT_CHECK_TIMEOUT_MS
}

fn default_output() -> u64 {
    DEFAULT_CHECK_OUTPUT_BYTES
}

impl Check {
    /// What a grant pins: a check changed after it was granted is refused
    /// until granted again.
    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        Sha256::digest(&bytes)
            .iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    pub fn validate(&self) -> Result<(), String> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 40
            && self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !id_ok {
            return Err("a check id is 1-40 letters, digits, - or _".into());
        }
        if self.program.trim().is_empty() {
            return Err("the check has no program".into());
        }
        if self.timeout_ms == 0 || self.timeout_ms > MAX_CHECK_TIMEOUT_MS {
            return Err(format!(
                "the timeout is 1..={MAX_CHECK_TIMEOUT_MS} ms, not {}",
                self.timeout_ms
            ));
        }
        if self.max_output_bytes < 2 || self.max_output_bytes > MAX_CHECK_OUTPUT_BYTES {
            return Err(format!(
                "the output limit is 2..={MAX_CHECK_OUTPUT_BYTES} bytes, not {}",
                self.max_output_bytes
            ));
        }
        if crate::artifact::written_outside(&self.cwd)
            || Path::new(&self.cwd).is_absolute()
            || Path::new(&self.cwd)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("the check's folder is a relative path inside the workspace".into());
        }
        let all = std::iter::once(&self.program).chain(self.args.iter());
        for a in all {
            if let Some(what) = find_secret(a) {
                return Err(format!(
                    "the check's command looks like it holds a secret ({what})"
                ));
            }
        }
        Ok(())
    }
}

/// What the user granted one task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Grant {
    pub tools: BTreeSet<String>,
    /// Check id → its digest when granted.
    pub checks: BTreeMap<String, String>,
}

/// The user's checks and grants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Policy {
    pub revision: u64,
    pub checks: BTreeMap<String, Check>,
    pub grants: BTreeMap<String, Grant>,
}

/// A request from the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub task: String,
    pub tool: String,
    pub input: Value,
}

/// Why a call runs nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum Refusal {
    /// No Deck task runs in this session now.
    NoTask,
    UnknownTool(String),
    NotGranted(String),
    BadInput(String),
    UnknownCheck(String),
    /// The check changed after it was granted.
    StaleGrant(String),
    IsolationUnavailable(String),
    NoWorkspace,
    Artifact(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoTask => write!(f, "no Deck task runs in this session"),
            Refusal::UnknownTool(t) => write!(f, "unknown tool {t}"),
            Refusal::NotGranted(w) => write!(f, "not granted to this task: {w}"),
            Refusal::BadInput(e) => write!(f, "bad input: {e}"),
            Refusal::UnknownCheck(c) => write!(f, "no check {c}"),
            Refusal::StaleGrant(c) => write!(
                f,
                "check {c} changed after it was granted; the user must grant it again"
            ),
            Refusal::IsolationUnavailable(c) => write!(
                f,
                "check {c} needs OS isolation, and Deck has none verified on this platform: it is not run"
            ),
            Refusal::NoWorkspace => write!(f, "the task has no workspace folder"),
            Refusal::Artifact(e) => write!(f, "{e}"),
        }
    }
}

/// What an allowed call does.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    ListArtifacts,
    ReadArtifact {
        id: String,
        offset: u64,
        len: u64,
    },
    RunCheck(Check),
    /// Run by the server, which holds the memory.
    SearchMemory {
        query: String,
        limit: usize,
    },
    NoteMemory {
        text: String,
        for_project: bool,
        tags: Vec<String>,
    },
}

/// Text from the agent as the journal may keep it: a short plain name, or
/// only its length. Ids and names the agent sends are not trusted to be
/// free of secrets.
pub fn label(s: &str) -> String {
    let plain = s.len() <= 64
        && !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c))
        && crate::artifact::find_secret(s).is_none();
    if plain {
        s.to_string()
    } else {
        format!("({} characters, not shown)", s.chars().count())
    }
}

impl Plan {
    /// What the journal may keep about the call: ids, never free text.
    pub fn subject(&self) -> Option<String> {
        match self {
            Plan::ListArtifacts => None,
            Plan::ReadArtifact { id, .. } => Some(label(id)),
            Plan::RunCheck(c) => Some(c.id.clone()),
            // Free text: only its length.
            Plan::SearchMemory { query, .. } => {
                Some(format!("({} characters)", query.chars().count()))
            }
            Plan::NoteMemory { text, .. } => Some(format!("({} characters)", text.chars().count())),
        }
    }
}

fn object(input: &Value, allowed: &[&str]) -> Result<Map<String, Value>, Refusal> {
    let m = match input {
        Value::Object(m) => m.clone(),
        Value::Null => Map::new(),
        _ => return Err(Refusal::BadInput("the input is not an object".into())),
    };
    if let Some(k) = m.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(Refusal::BadInput(format!("unknown field {}", label(k))));
    }
    Ok(m)
}

fn string(m: &Map<String, Value>, key: &str) -> Result<String, Refusal> {
    match m.get(key) {
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 200 => Ok(s.clone()),
        Some(_) => Err(Refusal::BadInput(format!("{key} is not a short string"))),
        None => Err(Refusal::BadInput(format!("{key} is required"))),
    }
}

fn uint(
    m: &Map<String, Value>,
    key: &str,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, Refusal> {
    match m.get(key) {
        None => Ok(default),
        Some(v) => match v.as_u64() {
            Some(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(Refusal::BadInput(format!(
                "{key} is an integer in {min}..={max}"
            ))),
        },
    }
}

/// Checks `call` against `policy`; `Ok` says what to do.
pub fn decide(policy: &Policy, call: &Call) -> Result<Plan, Refusal> {
    if !catalog().iter().any(|d| d.name == call.tool) {
        return Err(Refusal::UnknownTool(label(&call.tool)));
    }
    let grant = policy.grants.get(&call.task);
    if !grant.is_some_and(|g| g.tools.contains(&call.tool)) {
        return Err(Refusal::NotGranted(format!("the tool {}", call.tool)));
    }
    let grant = grant.expect("checked above");
    match call.tool.as_str() {
        TOOL_ARTIFACTS => {
            object(&call.input, &[])?;
            Ok(Plan::ListArtifacts)
        }
        TOOL_ARTIFACT_READ => {
            let m = object(&call.input, &["artifact_id", "offset", "len"])?;
            Ok(Plan::ReadArtifact {
                id: string(&m, "artifact_id")?,
                offset: uint(&m, "offset", 0, 0, u64::MAX >> 1)?,
                len: uint(
                    &m,
                    "len",
                    artifact::MAX_READ_BYTES,
                    1,
                    artifact::MAX_READ_BYTES,
                )?,
            })
        }
        TOOL_MEMORY_SEARCH => {
            let m = object(&call.input, &["query", "limit"])?;
            let query = match m.get("query") {
                Some(Value::String(q))
                    if !q.trim().is_empty() && q.len() <= crate::memory::MAX_QUERY_BYTES =>
                {
                    q.clone()
                }
                _ => return Err(Refusal::BadInput("query is a short string".into())),
            };
            let limit = uint(
                &m,
                "limit",
                crate::memory::DEFAULT_RESULTS as u64,
                1,
                crate::memory::MAX_RESULTS as u64,
            )? as usize;
            Ok(Plan::SearchMemory { query, limit })
        }
        TOOL_MEMORY_NOTE => {
            let m = object(&call.input, &["text", "for_project", "tags"])?;
            let text = match m.get("text") {
                Some(Value::String(t)) if t.len() <= crate::memory::MAX_TEXT_BYTES => t.clone(),
                _ => {
                    return Err(Refusal::BadInput(
                        "text is a string of at most 2000 bytes".into(),
                    ))
                }
            };
            let for_project = match m.get("for_project") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(Refusal::BadInput("for_project is true or false".into())),
            };
            let tags = match m.get("tags") {
                None => Vec::new(),
                Some(Value::Array(a)) if a.len() <= crate::memory::MAX_TAGS => a
                    .iter()
                    .map(|v| v.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| Refusal::BadInput("tags are strings".into()))?,
                Some(_) => {
                    return Err(Refusal::BadInput("tags are a short list of strings".into()))
                }
            };
            Ok(Plan::NoteMemory {
                text,
                for_project,
                tags,
            })
        }
        TOOL_CHECK => {
            let m = object(&call.input, &["check_id"])?;
            let id = string(&m, "check_id")?;
            let granted = grant
                .checks
                .get(&id)
                .ok_or_else(|| Refusal::NotGranted(format!("the check {}", label(&id))))?;
            let check = policy
                .checks
                .get(&id)
                .ok_or_else(|| Refusal::UnknownCheck(label(&id)))?;
            if &check.digest() != granted {
                return Err(Refusal::StaleGrant(id));
            }
            if check.isolation == Isolation::Required {
                return Err(Refusal::IsolationUnavailable(id));
            }
            Ok(Plan::RunCheck(check.clone()))
        }
        other => Err(Refusal::UnknownTool(label(other))),
    }
}

/// The folder a check runs in: inside the workspace, links resolved.
pub fn check_dir(workspace: &Path, check: &Check) -> Result<std::path::PathBuf, Refusal> {
    let root = workspace
        .canonicalize()
        .map_err(|e| Refusal::Artifact(format!("the workspace is not reachable: {e}")))?;
    if check.cwd.is_empty() {
        return Ok(root);
    }
    let dir = artifact::resolve(&root, &check.cwd)
        .map_err(|e: ArtifactError| Refusal::Artifact(e.to_string()))?;
    if !dir.is_dir() {
        return Err(Refusal::Artifact(format!(
            "the check's folder {} is not a folder",
            check.cwd
        )));
    }
    Ok(dir)
}

pub fn timeout(check: &Check) -> Duration {
    Duration::from_millis(check.timeout_ms.min(MAX_CHECK_TIMEOUT_MS))
}

// ---------------------------------------------------------------- policy store

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PolicyEntry {
    SetCheck { check: Check },
    RemoveCheck { id: String },
    Grant { task: String, grant: Grant },
}

impl Entry for PolicyEntry {}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PolicySnapshot {
    last_seq: u64,
    policy: Policy,
}

const POLICY_SNAPSHOT: &str = "policy";

fn fold_policy(p: &mut Policy, e: &PolicyEntry) {
    p.revision += 1;
    match e {
        PolicyEntry::SetCheck { check } => {
            p.checks.insert(check.id.clone(), check.clone());
        }
        PolicyEntry::RemoveCheck { id } => {
            p.checks.remove(id);
        }
        PolicyEntry::Grant { task, grant } => {
            p.grants.insert(task.clone(), grant.clone());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    Invalid(String),
    Store(String),
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PolicyError::Invalid(e) => write!(f, "{e}"),
            PolicyError::Store(e) => write!(f, "tool policy store: {e}"),
        }
    }
}

impl std::error::Error for PolicyError {}

/// The user's policy, journaled.
pub struct PolicyStore {
    store: Store<PolicyEntry>,
    policy: Policy,
    halted: Option<String>,
}

impl PolicyStore {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, PolicyError> {
        let store: Store<PolicyEntry> = Store::open_or_create(dir, "tool-policy")
            .map_err(|e| PolicyError::Store(e.to_string()))?;
        let snap: Option<PolicySnapshot> = store.read_snapshot(POLICY_SNAPSHOT).unwrap_or(None);
        let (mut policy, from) = match snap {
            Some(s) if s.last_seq <= store.last_seq() => (s.policy, s.last_seq),
            _ => (Policy::default(), 0),
        };
        for r in store.records().iter().filter(|r| r.seq > from) {
            fold_policy(&mut policy, &r.entry);
        }
        Ok(PolicyStore {
            store,
            policy,
            halted: None,
        })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    pub fn set_check(&mut self, check: Check) -> Result<&Policy, PolicyError> {
        check.validate().map_err(PolicyError::Invalid)?;
        if !self.policy.checks.contains_key(&check.id) && self.policy.checks.len() >= MAX_CHECKS {
            return Err(PolicyError::Invalid("too many checks".into()));
        }
        self.write(PolicyEntry::SetCheck { check })
    }

    pub fn remove_check(&mut self, id: &str) -> Result<&Policy, PolicyError> {
        if !self.policy.checks.contains_key(id) {
            return Err(PolicyError::Invalid(format!("no check {id}")));
        }
        self.write(PolicyEntry::RemoveCheck { id: id.to_string() })
    }

    /// Grants exactly these tools and checks to `task` (replacing what it
    /// had); each check is pinned to its current definition.
    /// Sets `task`'s grant. A check it already had keeps the version it
    /// was granted at (changed since, it stays stale) unless named in
    /// `renew`: a check is approved as it is now only when the user says so.
    pub fn grant(
        &mut self,
        task: &str,
        tools: &[String],
        checks: &[String],
        renew: &[String],
    ) -> Result<&Policy, PolicyError> {
        let names: Vec<&str> = catalog().iter().map(|d| d.name).collect();
        if let Some(t) = tools.iter().find(|t| !names.contains(&t.as_str())) {
            return Err(PolicyError::Invalid(format!("unknown tool {t}")));
        }
        let mut grant = Grant {
            tools: tools.iter().cloned().collect(),
            checks: BTreeMap::new(),
        };
        for id in checks {
            let c = self
                .policy
                .checks
                .get(id)
                .ok_or_else(|| PolicyError::Invalid(format!("no check {id}")))?;
            let kept = self
                .policy
                .grants
                .get(task)
                .and_then(|g| g.checks.get(id))
                .filter(|_| !renew.contains(id))
                .cloned();
            grant
                .checks
                .insert(id.clone(), kept.unwrap_or_else(|| c.digest()));
        }
        if !grant.checks.is_empty() && !grant.tools.contains(TOOL_CHECK) {
            return Err(PolicyError::Invalid(format!(
                "checks are granted with the {TOOL_CHECK} tool"
            )));
        }
        self.write(PolicyEntry::Grant {
            task: task.to_string(),
            grant,
        })
    }

    fn write(&mut self, entry: PolicyEntry) -> Result<&Policy, PolicyError> {
        if let Some(h) = &self.halted {
            return Err(PolicyError::Store(format!("halted: {h}")));
        }
        if let Err(e) = self.store.append(entry.clone()) {
            self.halted = Some(e.to_string());
            return Err(PolicyError::Store(e.to_string()));
        }
        fold_policy(&mut self.policy, &entry);
        let snap = PolicySnapshot {
            last_seq: self.store.last_seq(),
            policy: self.policy.clone(),
        };
        if let Err(e) = self.store.write_snapshot(POLICY_SNAPSHOT, &snap) {
            self.halted = Some(e.to_string());
            return Err(PolicyError::Store(e.to_string()));
        }
        Ok(&self.policy)
    }
}

// -------------------------------------------------------------------- call log

/// How a started call ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Ended {
    /// The tool did its work; for a check, `code` is its exit code.
    Done {
        code: Option<i32>,
    },
    TimedOut,
    Cancelled,
    /// It failed before or while running (nothing or not all ran).
    Failed {
        detail: String,
    },
    /// Started and never seen finished (a restart): not run again.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CallEntry {
    /// The agent loaded the catalog (`tools/list`), with the pane's task.
    Listed { task: Option<String> },
    Refused {
        call: String,
        task: Option<String>,
        tool: String,
        refusal: Refusal,
    },
    Started {
        call: String,
        task: String,
        tool: String,
        /// A check or artifact id, never free text.
        subject: Option<String>,
    },
    Finished {
        call: String,
        ended: Ended,
        duration_ms: u64,
        output_bytes: u64,
        omitted_bytes: u64,
    },
}

impl Entry for CallEntry {
    fn mark(&self) -> Mark<'_> {
        match self {
            CallEntry::Started { call, .. } => Mark::Intent(call),
            CallEntry::Finished { call, .. } => Mark::Outcome(call),
            CallEntry::Refused { .. } | CallEntry::Listed { .. } => Mark::Other,
        }
    }
}

/// Per task: what was asked of the tools and how it went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Summary {
    /// Times the agent loaded the catalog during the task.
    pub listed: u64,
    pub refused: u64,
    pub started: u64,
    pub done: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub cancelled: u64,
    pub lost: u64,
    pub duration_ms: u64,
    pub output_bytes: u64,
    /// By tool name: calls started.
    pub by_tool: BTreeMap<String, u64>,
}

/// The journal of tool calls.
pub struct CallLog {
    store: Store<CallEntry>,
    next: u64,
    halted: Option<String>,
}

impl CallLog {
    /// Opens the log; a call left started is recorded as lost.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_except(dir, &std::collections::HashSet::new())
    }

    /// Like [`CallLog::open`], leaving out calls this process still runs
    /// (the log is reopened after a failed write).
    pub fn open_except(
        dir: impl AsRef<Path>,
        running: &std::collections::HashSet<String>,
    ) -> Result<Self, StoreError> {
        let mut store: Store<CallEntry> = Store::open_or_create(dir, "tool-calls")?;
        let open: Vec<String> = store
            .open_intents()
            .iter()
            .filter_map(|r| match &r.entry {
                CallEntry::Started { call, .. } if !running.contains(call) => Some(call.clone()),
                _ => None,
            })
            .collect();
        for call in open {
            store.append(CallEntry::Finished {
                call,
                ended: Ended::Lost,
                duration_ms: 0,
                output_bytes: 0,
                omitted_bytes: 0,
            })?;
        }
        let next = store.last_seq() + 1;
        Ok(CallLog {
            store,
            next,
            halted: None,
        })
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    pub fn new_id(&mut self) -> String {
        let id = format!(
            "call-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            self.next
        );
        self.next += 1;
        id
    }

    /// Writes `entry`; a failed write halts the log, and a call whose start
    /// could not be written is not run.
    pub fn write(&mut self, entry: CallEntry) -> Result<(), StoreError> {
        if let Some(h) = &self.halted {
            return Err(StoreError::Io(format!("tool call log halted: {h}")));
        }
        if let Err(e) = self.store.append(entry) {
            self.halted = Some(e.to_string());
            return Err(e);
        }
        Ok(())
    }

    pub fn entries(&self) -> Vec<CallEntry> {
        self.store
            .records()
            .iter()
            .map(|r| r.entry.clone())
            .collect()
    }

    pub fn summary(&self, task: &str) -> Summary {
        let mut s = Summary::default();
        let mut mine = BTreeSet::new();
        for r in self.store.records() {
            match &r.entry {
                CallEntry::Refused { task: Some(t), .. } if t == task => s.refused += 1,
                CallEntry::Listed { task: Some(t) } if t == task => s.listed += 1,
                CallEntry::Started {
                    call,
                    task: t,
                    tool,
                    ..
                } if t == task => {
                    s.started += 1;
                    *s.by_tool.entry(tool.clone()).or_default() += 1;
                    mine.insert(call.clone());
                }
                CallEntry::Finished {
                    call,
                    ended,
                    duration_ms,
                    output_bytes,
                    ..
                } if mine.contains(call) => {
                    s.duration_ms += duration_ms;
                    s.output_bytes += output_bytes;
                    match ended {
                        Ended::Done { .. } => s.done += 1,
                        Ended::Failed { .. } => s.failed += 1,
                        Ended::TimedOut => s.timed_out += 1,
                        Ended::Cancelled => s.cancelled += 1,
                        Ended::Lost => s.lost += 1,
                    }
                }
                _ => {}
            }
        }
        s
    }

    #[doc(hidden)]
    pub fn inject_fault(&mut self, fault: crate::store::Fault) {
        self.store.inject(fault);
    }
}

// ------------------------------------------------------------------ execution

/// What a call returned, and how it is journaled.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// The structured result the agent gets.
    pub result: Value,
    /// The agent gets it as an error (the tool ran and failed).
    pub is_error: bool,
    pub ended: Ended,
    pub duration_ms: u64,
    pub output_bytes: u64,
    pub omitted_bytes: u64,
}

/// Checks `call` and records its start: `Ok` is the call's id and what to
/// do. A refusal is recorded and runs nothing; a start that cannot be
/// written runs nothing either.
pub fn begin(policy: &Policy, log: &mut CallLog, call: &Call) -> Result<(String, Plan), Refusal> {
    let id = log.new_id();
    match decide(policy, call) {
        Err(refusal) => {
            let _ = log.write(CallEntry::Refused {
                call: id,
                task: Some(call.task.clone()),
                tool: label(&call.tool),
                refusal: refusal.clone(),
            });
            Err(refusal)
        }
        Ok(plan) => {
            log.write(CallEntry::Started {
                call: id.clone(),
                task: call.task.clone(),
                tool: call.tool.clone(),
                subject: plan.subject(),
            })
            .map_err(|e| {
                Refusal::Artifact(format!(
                    "the call could not be journaled, so it was not run: {e}"
                ))
            })?;
            Ok((id, plan))
        }
    }
}

/// Records a refusal made before a task was known (no task in the session).
pub fn refuse_without_task(log: &mut CallLog, tool: &str) {
    let id = log.new_id();
    let _ = log.write(CallEntry::Refused {
        call: id,
        task: None,
        tool: label(tool),
        refusal: Refusal::NoTask,
    });
}

/// Records that the agent loaded the catalog.
pub fn listed(log: &mut CallLog, task: Option<&str>) {
    let _ = log.write(CallEntry::Listed {
        task: task.map(str::to_string),
    });
}

pub fn finish(log: &mut CallLog, call: &str, outcome: &Outcome) -> Result<(), StoreError> {
    log.write(CallEntry::Finished {
        call: call.to_string(),
        ended: outcome.ended.clone(),
        duration_ms: outcome.duration_ms,
        output_bytes: outcome.output_bytes,
        omitted_bytes: outcome.omitted_bytes,
    })
}

/// Runs a memory plan against Deck's memory for the task `asker` names.
/// The answer marks each record verified or not; an agent's note is kept
/// as an unverified note of its task or project.
pub fn run_memory(
    plan: &Plan,
    memory: &mut crate::memory::Memory,
    asker: &crate::memory::Asker,
) -> Outcome {
    let started = std::time::Instant::now();
    let r = match plan {
        Plan::SearchMemory { query, limit } => memory
            .search(asker, query, *limit, crate::store::now_ms())
            .map(|f| {
                let hits: Vec<Value> = f
                    .hits
                    .iter()
                    .map(|h| {
                        json!({
                            "id": h.record.head.id,
                            "kind": h.record.head.kind,
                            "verified": h.record.verified,
                            "scope": h.record.head.scope,
                            "text": h.record.text,
                            "tags": h.record.head.tags,
                            "updated_ms": h.record.head.updated_ms,
                        })
                    })
                    .collect();
                json!({ "records": hits, "more": f.more,
                        "note": "only verified records are the user's rules and facts; unverified notes are hints" })
            }),
        Plan::NoteMemory { text, for_project, tags } => memory
            .add_note(asker, *for_project, text, tags)
            .map(|r| json!({ "id": r.head.id, "kind": "note", "verified": false })),
        _ => Err(crate::memory::MemoryError::Invalid("not a memory call".into())),
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    match r {
        Ok(result) => Outcome {
            output_bytes: result.to_string().len() as u64,
            result,
            is_error: false,
            ended: Ended::Done { code: None },
            duration_ms,
            omitted_bytes: 0,
        },
        Err(e) => {
            let detail = e.to_string();
            Outcome {
                result: json!({ "error": detail }),
                is_error: true,
                ended: Ended::Failed { detail },
                duration_ms,
                output_bytes: 0,
                omitted_bytes: 0,
            }
        }
    }
}

/// Does what `plan` says for the task whose context is `ctx`.
pub fn execute(
    plan: &Plan,
    ctx: &crate::context::TaskContext,
    cancel: &crate::CancelToken,
) -> Outcome {
    let started = std::time::Instant::now();
    let failed = |detail: String| Outcome {
        result: json!({ "error": detail }),
        is_error: true,
        ended: Ended::Failed { detail },
        duration_ms: started.elapsed().as_millis() as u64,
        output_bytes: 0,
        omitted_bytes: 0,
    };
    let Some(workspace) = ctx.workspace.as_deref().map(Path::new) else {
        return failed(Refusal::NoWorkspace.to_string());
    };
    match plan {
        Plan::SearchMemory { .. } | Plan::NoteMemory { .. } => {
            failed("memory calls are run by the server, not here".into())
        }
        Plan::ListArtifacts => {
            let files: Vec<Value> = ctx
                .artifacts
                .iter()
                .map(|a| json!({ "id": a.id, "path": a.path, "size": a.size, "sha256": &a.sha256[..12] }))
                .collect();
            let result = json!({ "files": files });
            let bytes = result.to_string().len() as u64;
            Outcome {
                result,
                is_error: false,
                ended: Ended::Done { code: None },
                duration_ms: started.elapsed().as_millis() as u64,
                output_bytes: bytes,
                omitted_bytes: 0,
            }
        }
        Plan::ReadArtifact { id, offset, len } => {
            let Some(a) = ctx.artifacts.iter().find(|a| &a.id == id) else {
                return failed(format!("no file {id} is linked to this task"));
            };
            let root = match workspace.canonicalize() {
                Ok(r) => r,
                Err(e) => return failed(format!("the workspace is not reachable: {e}")),
            };
            match artifact::read(&root, a, *offset, *len) {
                Ok(slice) => Outcome {
                    output_bytes: slice.text.len() as u64,
                    result: json!({ "path": a.path, "offset": slice.offset, "text": slice.text, "remaining": slice.remaining }),
                    is_error: false,
                    ended: Ended::Done { code: None },
                    duration_ms: started.elapsed().as_millis() as u64,
                    omitted_bytes: 0,
                },
                Err(e) => failed(e.to_string()),
            }
        }
        Plan::RunCheck(check) => {
            let dir = match check_dir(workspace, check) {
                Ok(d) => d,
                Err(e) => return failed(e.to_string()),
            };
            let exec = crate::exec::ProcessExecutor::new(dir)
                .with_max_output_bytes(check.max_output_bytes as usize);
            match exec.run_program(&check.program, &check.args, timeout(check), cancel) {
                Err(crate::exec::ExecError::Spawn(e)) => {
                    failed(format!("the check did not start: {e}"))
                }
                Err(e @ crate::exec::ExecError::Wait(_)) => {
                    // It ran; its end is unknown. Not run again.
                    let detail = e.to_string();
                    Outcome {
                        result: json!({ "error": detail }),
                        is_error: true,
                        ended: Ended::Failed { detail },
                        duration_ms: started.elapsed().as_millis() as u64,
                        output_bytes: 0,
                        omitted_bytes: 0,
                    }
                }
                Ok(out) => {
                    use crate::exec::ShellStatus;
                    let (ended, status) = match out.status {
                        ShellStatus::Exited { code } => {
                            (Ended::Done { code }, json!({ "exited": code }))
                        }
                        ShellStatus::TimedOut => (Ended::TimedOut, json!("timed_out")),
                        ShellStatus::Cancelled => (Ended::Cancelled, json!("cancelled")),
                    };
                    let passed = matches!(ended, Ended::Done { code: Some(0) });
                    Outcome {
                        output_bytes: (out.stdout.len() + out.stderr.len()) as u64,
                        omitted_bytes: out.stdout_omitted + out.stderr_omitted,
                        result: json!({
                            "check": check.id,
                            "status": status,
                            "passed": passed,
                            "duration_ms": out.duration.as_millis() as u64,
                            "stdout": out.stdout,
                            "stderr": out.stderr,
                            "omitted_bytes": out.stdout_omitted + out.stderr_omitted,
                        }),
                        is_error: !passed,
                        ended,
                        duration_ms: out.duration.as_millis() as u64,
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ MCP server

/// The MCP server the agent starts (stdio, newline-delimited JSON-RPC): it
/// lists [`catalog`] and hands each `tools/call` to `call` (deck-server:
/// one request to its API, where the checks are made). It holds no policy
/// and runs nothing itself.
pub mod mcp {
    use std::io::{BufRead, Write};

    use serde_json::{json, Value};

    /// What `call` answers: the tool's result and whether it is an error,
    /// or why the call was refused (shown to the agent as an error).
    pub type CallResult = Result<(Value, bool), String>;

    pub const PROTOCOL_VERSION: &str = "2025-06-18";
    /// Versions whose tools messages are the same as this server's.
    pub const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

    /// Serves until `input` ends.
    pub fn serve(
        input: impl BufRead,
        mut output: impl Write,
        mut call: impl FnMut(&str, &Value) -> CallResult,
        mut listed: impl FnMut(),
    ) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let Some(reply) = handle_with(&line, &mut call, &mut listed) else {
                continue;
            };
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
        Ok(())
    }

    /// The reply to one message, if it needs one.
    pub fn handle(line: &str, call: &mut impl FnMut(&str, &Value) -> CallResult) -> Option<Value> {
        handle_with(line, call, &mut || {})
    }

    /// Like [`handle`]; `listed` is told when the catalog is loaded.
    pub fn handle_with(
        line: &str,
        call: &mut impl FnMut(&str, &Value) -> CallResult,
        listed: &mut impl FnMut(),
    ) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(json!({ "jsonrpc": "2.0", "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") } }))
            }
        };
        let id = msg.get("id").cloned()?; // a notification
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let ok = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        let err = |code: i64, message: String| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } });
        Some(match method {
            "initialize" => ok(json!({
                // The client's version if this server speaks it, else ours.
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str)
                    .filter(|v| SUPPORTED_VERSIONS.contains(v)).unwrap_or(PROTOCOL_VERSION),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "deck", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Tools of the Deck task this session works on. They act only on what the user granted to the task."
            })),
            "ping" => ok(json!({})),
            "tools/list" => {
                listed();
                ok(json!({
                "tools": super::catalog().iter().map(|d| json!({
                    "name": d.name,
                    "description": d.purpose,
                    "inputSchema": d.input_schema,
                })).collect::<Vec<_>>()
                }))
            }
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(err(-32602, "name is required".into()));
                };
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match call(name, &args) {
                    Ok((result, is_error)) => ok(json!({
                        "content": [{ "type": "text", "text": result.to_string() }],
                        "structuredContent": result,
                        "isError": is_error,
                    })),
                    Err(refusal) => ok(json!({
                        "content": [{ "type": "text", "text": format!("refused: {refusal}") }],
                        "isError": true,
                    })),
                }
            }
            other => err(-32601, format!("method not found: {other}")),
        })
    }
}
