//! The queue of many tasks (OR-06): which queued task Deck starts next.
//!
//! A job wraps one Deck task (OR-02). The queue does not run anything: the
//! server's driver asks [`plan`] what to start, journals its intent, starts
//! the task through the task engine and journals the outcome. The task
//! engine stays the truth about sessions: the slots in use are counted from
//! the tasks that have a turn in flight, whoever started them, so a restart
//! cannot leave a slot counted twice or lost.
//!
//! * Order: priority, then age. A job's score grows with its wait
//!   (`aging_ms` per priority step), so a low priority job is not starved.
//! * Limits: one turn per session (the engine's own rule), and at most
//!   `per_workspace`, `per_identity` and `per_server` tasks at a time. Two
//!   tasks in one workspace do not run together by default: Deck has no
//!   proven isolation between them.
//! * Dependencies: a job waits for the jobs it names; one that did not end
//!   `done` skips it. Other jobs are not affected.
//! * The subscription: a job whose session's billing is not `subscription`
//!   (a limit reached, unknown, refused) is held, with every other job of
//!   the same account; it waits in the queue until billing allows it again.
//! * Back-pressure: at most `max_waiting` unfinished jobs.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::store::{Entry, Mark, Store, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueLimits {
    pub per_server: u32,
    pub per_workspace: u32,
    pub per_identity: u32,
    /// Unfinished jobs (waiting or started) the queue takes.
    pub max_waiting: u32,
    /// Wait that counts as one priority step.
    pub aging_ms: u64,
}

impl Default for QueueLimits {
    fn default() -> Self {
        QueueLimits {
            per_server: 3,
            per_workspace: 1,
            per_identity: 2,
            max_waiting: 100,
            aging_ms: 10 * 60 * 1000,
        }
    }
}

pub const MAX_PRIORITY: u8 = 9;
pub const MAX_AFTER: usize = 20;
const MAX_LIMIT: u32 = 64;

impl QueueLimits {
    pub fn validate(&self) -> Result<(), String> {
        let caps = [self.per_server, self.per_workspace, self.per_identity];
        if caps.iter().any(|&c| c == 0 || c > MAX_LIMIT) {
            return Err(format!("each limit is 1 to {MAX_LIMIT}"));
        }
        if self.max_waiting == 0 || self.max_waiting > 1000 {
            return Err("max_waiting is 1 to 1000".into());
        }
        if self.aging_ms < 1000 {
            return Err("aging_ms is at least 1000".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSpec {
    pub id: String,
    pub task: String,
    pub pane: String,
    pub workspace: Option<String>,
    /// The subscription account (hash) of the task.
    pub identity: String,
    /// 0 (lowest) to 9.
    pub priority: u8,
    /// Jobs that must end `done` first.
    pub after: Vec<String>,
    pub created_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobEnd {
    /// The task answered.
    Done,
    Failed,
    Cancelled,
    /// Not started: a job it waits for did not end `done`.
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobState {
    Waiting,
    /// Deck started the task; the job holds its place until the task ends
    /// or waits for the subscription.
    Started {
        at_ms: u64,
    },
    Ended {
        how: JobEnd,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub spec: JobSpec,
    pub state: JobState,
    pub version: u64,
    /// Times the task was started from the queue.
    pub starts: u32,
    /// Why it waits now (the planner's last word; not journaled).
    pub why: Option<String>,
    pub updated_ms: u64,
}

impl Job {
    pub fn is_ended(&self) -> bool {
        matches!(self.state, JobState::Ended { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QueueEntry {
    Enqueued {
        spec: JobSpec,
    },
    /// About to start the task (`key` names this attempt).
    StartIntent {
        job: String,
        key: String,
    },
    Started {
        job: String,
        key: String,
    },
    NotStarted {
        job: String,
        key: String,
        reason: String,
    },
    /// Back to waiting: the task waits for its subscription.
    Requeued {
        job: String,
        reason: String,
    },
    Ended {
        job: String,
        how: JobEnd,
        reason: String,
    },
    Prioritized {
        job: String,
        priority: u8,
    },
    LimitsSet {
        limits: QueueLimits,
    },
}

impl Entry for QueueEntry {
    fn mark(&self) -> Mark<'_> {
        match self {
            QueueEntry::StartIntent { key, .. } => Mark::Intent(key),
            QueueEntry::Started { key, .. } | QueueEntry::NotStarted { key, .. } => {
                Mark::Outcome(key)
            }
            _ => Mark::Other,
        }
    }
}

/// A task with a turn in flight: it holds its session, workspace and
/// account, whether the queue started it or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Busy {
    pub pane: String,
    pub workspace: Option<String>,
    pub identity: String,
}

/// What the driver should do now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Jobs to start, in order.
    pub start: Vec<String>,
    /// Jobs that will never start, and why.
    pub skip: Vec<(String, String)>,
    /// Why each other waiting job waits.
    pub why: BTreeMap<String, String>,
}

fn score(j: &Job, limits: &QueueLimits, now_ms: u64) -> u128 {
    let age = now_ms.saturating_sub(j.spec.created_ms) as u128;
    j.spec.priority as u128 * limits.aging_ms as u128 + age
}

/// Which waiting jobs to start now. `blocked` holds accounts (and sessions,
/// by pane id) whose billing does not allow a turn now, with the reason.
pub fn plan(
    jobs: &BTreeMap<String, Job>,
    busy: &[Busy],
    blocked: &HashMap<String, String>,
    limits: &QueueLimits,
    now_ms: u64,
) -> Plan {
    let mut out = Plan::default();
    let mut panes: HashMap<&str, u32> = HashMap::new();
    let mut spaces: HashMap<&str, u32> = HashMap::new();
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut server = 0u32;
    for b in busy {
        *panes.entry(&b.pane).or_default() += 1;
        if let Some(w) = &b.workspace {
            *spaces.entry(w).or_default() += 1;
        }
        *ids.entry(&b.identity).or_default() += 1;
        server += 1;
    }
    let mut waiting: Vec<&Job> = Vec::new();
    for j in jobs.values().filter(|j| j.state == JobState::Waiting) {
        let mut wait_for = Vec::new();
        let mut skip = None;
        for a in &j.spec.after {
            match jobs.get(a).map(|d| &d.state) {
                None => skip = Some(format!("job {a} is not known")),
                Some(JobState::Ended { how, .. }) if *how != JobEnd::Done => {
                    skip = Some(format!("job {a} ended {}", end_name(*how)))
                }
                Some(JobState::Ended { .. }) => {}
                Some(_) => wait_for.push(a.as_str()),
            }
            if skip.is_some() {
                break;
            }
        }
        if let Some(why) = skip {
            out.skip.push((j.spec.id.clone(), why));
        } else if !wait_for.is_empty() {
            out.why.insert(
                j.spec.id.clone(),
                format!("waits for {}", wait_for.join(", ")),
            );
        } else if let Some(why) = blocked
            .get(&j.spec.identity)
            .or_else(|| blocked.get(&j.spec.pane))
        {
            out.why.insert(j.spec.id.clone(), why.clone());
        } else {
            waiting.push(j);
        }
    }
    waiting.sort_by(|a, b| {
        score(b, limits, now_ms)
            .cmp(&score(a, limits, now_ms))
            .then(a.spec.created_ms.cmp(&b.spec.created_ms))
            .then(a.spec.id.cmp(&b.spec.id))
    });
    for j in waiting {
        let ws = j.spec.workspace.as_deref();
        let why = if panes.get(j.spec.pane.as_str()).copied().unwrap_or(0) > 0 {
            Some("its session is busy".to_string())
        } else if ws.is_some_and(|w| spaces.get(w).copied().unwrap_or(0) >= limits.per_workspace) {
            Some(format!(
                "the workspace runs {} task(s) already",
                limits.per_workspace
            ))
        } else if ids.get(j.spec.identity.as_str()).copied().unwrap_or(0) >= limits.per_identity {
            Some(format!(
                "the account runs {} task(s) already",
                limits.per_identity
            ))
        } else if server >= limits.per_server {
            Some(format!(
                "the server runs {} task(s) already",
                limits.per_server
            ))
        } else {
            None
        };
        match why {
            Some(w) => {
                out.why.insert(j.spec.id.clone(), w);
            }
            None => {
                *panes.entry(&j.spec.pane).or_default() += 1;
                if let Some(w) = ws {
                    *spaces.entry(w).or_default() += 1;
                }
                *ids.entry(&j.spec.identity).or_default() += 1;
                server += 1;
                out.start.push(j.spec.id.clone());
            }
        }
    }
    out
}

pub fn end_name(how: JobEnd) -> &'static str {
    match how {
        JobEnd::Done => "done",
        JobEnd::Failed => "failed",
        JobEnd::Cancelled => "cancelled",
        JobEnd::Skipped => "skipped",
    }
}

fn fold(
    jobs: &mut BTreeMap<String, Job>,
    limits: &mut QueueLimits,
    entry: &QueueEntry,
    at_ms: u64,
) {
    let job = match entry {
        QueueEntry::LimitsSet { limits: l } => {
            *limits = *l;
            return;
        }
        QueueEntry::Enqueued { spec } => {
            jobs.entry(spec.id.clone()).or_insert_with(|| Job {
                spec: spec.clone(),
                state: JobState::Waiting,
                version: 0,
                starts: 0,
                why: None,
                updated_ms: at_ms,
            });
            &spec.id
        }
        QueueEntry::StartIntent { job, .. }
        | QueueEntry::Started { job, .. }
        | QueueEntry::NotStarted { job, .. }
        | QueueEntry::Requeued { job, .. }
        | QueueEntry::Ended { job, .. }
        | QueueEntry::Prioritized { job, .. } => job,
    };
    let Some(j) = jobs.get_mut(job) else { return };
    // An ended job stays ended: a late entry changes nothing.
    if j.is_ended() && !matches!(entry, QueueEntry::Enqueued { .. }) {
        return;
    }
    match entry {
        QueueEntry::Started { .. } => {
            j.state = JobState::Started { at_ms };
            j.starts += 1;
            j.why = None;
        }
        QueueEntry::NotStarted { reason, .. } | QueueEntry::Requeued { reason, .. } => {
            j.state = JobState::Waiting;
            j.why = Some(reason.clone());
        }
        QueueEntry::Ended { how, reason, .. } => {
            j.state = JobState::Ended {
                how: *how,
                reason: reason.clone(),
            };
            j.why = None;
        }
        QueueEntry::Prioritized { priority, .. } => j.spec.priority = *priority,
        _ => {}
    }
    // A start that was only tried leaves the job as it was: the user's
    // version-checked cancel or reprioritize is not refused for it.
    if !matches!(
        entry,
        QueueEntry::StartIntent { .. } | QueueEntry::NotStarted { .. }
    ) {
        j.version += 1;
    }
    j.updated_ms = at_ms;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError {
    Invalid(String),
    Full(u32),
    NotFound(String),
    Conflict { version: u64 },
    Store(String),
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QueueError::Invalid(e) => write!(f, "{e}"),
            QueueError::Full(n) => write!(f, "the queue holds {n} unfinished jobs: try later"),
            QueueError::NotFound(id) => write!(f, "no job {id}"),
            QueueError::Conflict { version } => {
                write!(f, "the job changed (now version {version})")
            }
            QueueError::Store(e) => write!(f, "queue store: {e}"),
        }
    }
}

impl From<StoreError> for QueueError {
    fn from(e: StoreError) -> Self {
        QueueError::Store(e.to_string())
    }
}

/// The queue: a journal folded on open.
pub struct Queue {
    store: Store<QueueEntry>,
    jobs: BTreeMap<String, Job>,
    limits: QueueLimits,
    halted: Option<String>,
    next: u64,
}

impl Queue {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, QueueError> {
        let store: Store<QueueEntry> = Store::open_or_create(dir, "queue")?;
        let mut jobs = BTreeMap::new();
        let mut limits = QueueLimits::default();
        for r in store.records() {
            fold(&mut jobs, &mut limits, &r.entry, r.at_ms);
        }
        let next = store.last_seq() + 1;
        Ok(Queue {
            store,
            jobs,
            limits,
            halted: None,
            next,
        })
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    pub fn limits(&self) -> QueueLimits {
        self.limits
    }

    pub fn jobs(&self) -> &BTreeMap<String, Job> {
        &self.jobs
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.get(id)
    }

    /// The unfinished job of `task`, if the queue holds it.
    pub fn of_task(&self, task: &str) -> Option<&Job> {
        self.jobs
            .values()
            .find(|j| j.spec.task == task && !j.is_ended())
    }

    /// Start attempts a restart left open: the task may or may not have
    /// been started (the driver asks the task engine).
    pub fn open_intents(&self) -> Vec<(String, String)> {
        self.store
            .open_intents()
            .iter()
            .filter_map(|r| match &r.entry {
                QueueEntry::StartIntent { job, key } => Some((job.clone(), key.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn write(&mut self, entry: QueueEntry) -> Result<(), QueueError> {
        if let Some(h) = &self.halted {
            return Err(QueueError::Store(format!("halted: {h}")));
        }
        match self.store.append(entry) {
            Ok(r) => {
                let (entry, at) = (r.entry.clone(), r.at_ms);
                fold(&mut self.jobs, &mut self.limits, &entry, at);
                Ok(())
            }
            Err(e) => {
                self.halted = Some(e.to_string());
                Err(e.into())
            }
        }
    }

    pub fn new_id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!(
            "{prefix}-{}-{}-{}",
            crate::store::now_ms(),
            std::process::id(),
            self.next
        )
    }

    pub fn enqueue(&mut self, spec: JobSpec) -> Result<Job, QueueError> {
        if spec.priority > MAX_PRIORITY {
            return Err(QueueError::Invalid(format!(
                "priority is 0 to {MAX_PRIORITY}"
            )));
        }
        if spec.after.len() > MAX_AFTER {
            return Err(QueueError::Invalid(format!(
                "at most {MAX_AFTER} dependencies"
            )));
        }
        // Dependencies exist already: no cycle can form.
        if let Some(a) = spec.after.iter().find(|a| !self.jobs.contains_key(*a)) {
            return Err(QueueError::NotFound(a.clone()));
        }
        if self.jobs.contains_key(&spec.id) {
            return Err(QueueError::Invalid(format!("{} exists", spec.id)));
        }
        if self.of_task(&spec.task).is_some() {
            return Err(QueueError::Invalid(
                "the task is in the queue already".into(),
            ));
        }
        let open = self.jobs.values().filter(|j| !j.is_ended()).count() as u32;
        if open >= self.limits.max_waiting {
            return Err(QueueError::Full(open));
        }
        let id = spec.id.clone();
        self.write(QueueEntry::Enqueued { spec })?;
        Ok(self.jobs[&id].clone())
    }

    fn checked(&self, id: &str, version: u64) -> Result<&Job, QueueError> {
        let j = self
            .jobs
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.into()))?;
        if j.version != version {
            return Err(QueueError::Conflict { version: j.version });
        }
        Ok(j)
    }

    /// The user's cancel. A started task is cancelled by the driver.
    pub fn cancel(&mut self, id: &str, version: u64) -> Result<Job, QueueError> {
        let j = self.checked(id, version)?;
        if j.is_ended() {
            return Err(QueueError::Invalid("the job has ended".into()));
        }
        self.write(QueueEntry::Ended {
            job: id.into(),
            how: JobEnd::Cancelled,
            reason: "cancelled by the user".into(),
        })?;
        Ok(self.jobs[id].clone())
    }

    pub fn prioritize(&mut self, id: &str, version: u64, priority: u8) -> Result<Job, QueueError> {
        if priority > MAX_PRIORITY {
            return Err(QueueError::Invalid(format!(
                "priority is 0 to {MAX_PRIORITY}"
            )));
        }
        let j = self.checked(id, version)?;
        if j.is_ended() {
            return Err(QueueError::Invalid("the job has ended".into()));
        }
        self.write(QueueEntry::Prioritized {
            job: id.into(),
            priority,
        })?;
        Ok(self.jobs[id].clone())
    }

    pub fn set_limits(&mut self, limits: QueueLimits) -> Result<QueueLimits, QueueError> {
        limits.validate().map_err(QueueError::Invalid)?;
        self.write(QueueEntry::LimitsSet { limits })?;
        Ok(self.limits)
    }

    /// Notes the planner's reason a job waits (shown, not journaled).
    pub fn note_why(&mut self, why: &BTreeMap<String, String>) {
        for j in self.jobs.values_mut() {
            if j.state == JobState::Waiting {
                if let Some(w) = why.get(&j.spec.id) {
                    j.why = Some(w.clone());
                }
            }
        }
    }

    pub fn inject(&mut self, fault: crate::store::Fault) {
        self.store.inject(fault);
    }
}
