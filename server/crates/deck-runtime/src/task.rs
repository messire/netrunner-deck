//! One managed task over an agent session (OR-02, ADR 0008).
//!
//! A task is a user's goal run as orchestrated turns in one existing
//! session. The engine owns its ids, the bound subscription identity, its
//! local limits and an explicit state machine, keeps it in a durable store
//! (journal = truth, snapshot = checkpoint) and recovers it after a
//! restart without repeating anything whose outcome nobody saw.
//!
//! Separate things stay separate: the task's state ([`TaskState`]), its
//! turns' outcomes ([`TurnOutcome`]), the session's own status
//! ([`SessionStatus`]), and billing ([`BillingState`]). A finished answer
//! is not a met goal: a task that got its answer is `done` with review
//! `unreviewed` until the user accepts or rejects it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::agent::{
    AdapterError, AgentEvent, AgentSession, BillingState, SessionStatus, TurnOutcome, TurnUsage,
};
use crate::store::{now_ms, Entry, Mark, Store, StoreError};

/// The message that continues a task after an interruption or a limit.
pub const CONTINUE_TEXT: &str = "Continue the task from where you stopped.";

const SNAPSHOT: &str = "tasks";
/// Observed events kept per task for display (the agent's own history is
/// in its session; this is the orchestrator's partial view of it).
const EVENTS_KEPT: usize = 50;
/// How long an interrupted turn may take to end before it counts as lost.
pub const INTERRUPT_GRACE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Orchestrated turns the task may send, retries and continuations
    /// included.
    pub max_turns: u32,
    /// Wall time from the first start, across all turns.
    pub max_duration_ms: u64,
    /// One turn's longest run; it is interrupted after.
    pub turn_timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_turns: 3,
            max_duration_ms: 2 * 3600 * 1000,
            turn_timeout_ms: 3600 * 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSpec {
    pub id: String,
    /// The session (deck-server pane) the task runs in.
    pub pane: String,
    pub workspace: Option<String>,
    pub goal: String,
    /// The subscription account (hash) the task is bound to.
    pub identity: String,
    pub limits: Limits,
    pub created_ms: u64,
}

/// Billing configuration the task was checked against; a change is
/// journaled and checked again before the next turn.
pub fn config_version(b: &BillingState) -> String {
    let text = serde_json::to_string(&(
        &b.identity,
        &b.plan,
        &b.agent_version,
        b.extra_usage,
        b.mode,
    ))
    .unwrap_or_default();
    let digest = Sha256::digest(text.as_bytes());
    digest[..6].iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Unreviewed,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running {
        turn: String,
    },
    WaitingPermission {
        turn: String,
        request_ids: Vec<String>,
    },
    /// Billing does not allow a turn now (limit, unknown, refused).
    WaitingSubscription {
        reasons: Vec<String>,
        resets_at_ms: Option<u64>,
    },
    Cancelling {
        turn: String,
    },
    /// The agent answered; whether the goal is met is the user's review.
    Done {
        answer: String,
        review: Review,
    },
    Failed {
        reason: String,
    },
    /// `confirmed`: nothing ran on, or the agent confirmed the interrupt.
    Cancelled {
        confirmed: bool,
    },
    /// What happened is unknown; nothing is sent again by itself.
    Uncertain {
        detail: String,
    },
    /// Being reconciled with the session after a restart.
    Recovering {
        turn: String,
    },
}

impl TaskState {
    pub fn name(&self) -> &'static str {
        match self {
            TaskState::Queued => "queued",
            TaskState::Running { .. } => "running",
            TaskState::WaitingPermission { .. } => "waiting_permission",
            TaskState::WaitingSubscription { .. } => "waiting_subscription",
            TaskState::Cancelling { .. } => "cancelling",
            TaskState::Done { .. } => "done",
            TaskState::Failed { .. } => "failed",
            TaskState::Cancelled { .. } => "cancelled",
            TaskState::Uncertain { .. } => "uncertain",
            TaskState::Recovering { .. } => "recovering",
        }
    }

    /// A turn of the task may be running in the session.
    pub fn turn_in_flight(&self) -> Option<&str> {
        match self {
            TaskState::Running { turn }
            | TaskState::WaitingPermission { turn, .. }
            | TaskState::Cancelling { turn }
            | TaskState::Recovering { turn } => Some(turn),
            _ => None,
        }
    }

    pub fn is_final(&self) -> bool {
        matches!(
            self,
            TaskState::Done {
                review: Review::Accepted | Review::Rejected,
                ..
            } | TaskState::Failed { .. }
                | TaskState::Cancelled { .. }
        )
    }
}

/// The allowed transitions, by state name.
pub fn allowed(from: &TaskState, to: &TaskState) -> bool {
    use TaskState as S;
    matches!(
        (from, to),
        (S::Queued, S::Running { .. })
            | (S::Queued, S::WaitingSubscription { .. })
            | (S::Queued, S::Cancelled { confirmed: true })
            | (S::Queued, S::Failed { .. })
            | (S::Running { .. }, S::WaitingPermission { .. })
            | (S::Running { .. }, S::Cancelling { .. })
            | (S::Running { .. }, S::Done { .. })
            | (S::Running { .. }, S::Failed { .. })
            | (S::Running { .. }, S::Cancelled { confirmed: true })
            | (S::Running { .. }, S::WaitingSubscription { .. })
            | (S::Running { .. }, S::Uncertain { .. })
            | (S::WaitingPermission { .. }, S::Running { .. })
            | (S::WaitingPermission { .. }, S::WaitingPermission { .. })
            | (S::WaitingPermission { .. }, S::Cancelling { .. })
            | (S::WaitingPermission { .. }, S::Done { .. })
            | (S::WaitingPermission { .. }, S::Failed { .. })
            | (S::WaitingPermission { .. }, S::Cancelled { confirmed: true })
            | (S::WaitingPermission { .. }, S::WaitingSubscription { .. })
            | (S::WaitingPermission { .. }, S::Uncertain { .. })
            | (S::Cancelling { .. }, S::Cancelled { confirmed: true })
            | (S::Cancelling { .. }, S::Done { .. })
            | (S::Cancelling { .. }, S::Failed { .. })
            | (S::Cancelling { .. }, S::WaitingSubscription { .. })
            | (S::Cancelling { .. }, S::Uncertain { .. })
            | (S::WaitingSubscription { .. }, S::Running { .. })
            | (S::WaitingSubscription { .. }, S::WaitingSubscription { .. })
            | (S::WaitingSubscription { .. }, S::Cancelled { confirmed: true })
            | (S::WaitingSubscription { .. }, S::Failed { .. })
            | (S::Uncertain { .. }, S::Running { .. })
            | (S::Uncertain { .. }, S::WaitingSubscription { .. })
            | (S::Uncertain { .. }, S::Failed { .. })
            | (S::Uncertain { .. }, S::Cancelled { confirmed: false })
            // Refused before anything was sent (busy, link down).
            | (S::Running { .. }, S::Queued)
            | (S::Recovering { .. }, _)
            | (
                S::Done {
                    review: Review::Unreviewed,
                    ..
                },
                S::Done { .. }
            )
    ) && !matches!(to, S::Recovering { .. })
        // Reconciling after a restart starts from any unfinished state.
        || (matches!(to, S::Recovering { .. }) && !from.is_final())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    Goal,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTurn {
    pub id: String,
    pub kind: TurnKind,
    pub outcome: Option<TurnOutcome>,
    pub usage: Option<TurnUsage>,
    pub foreign_input: bool,
}

/// One thing the orchestrator observed, for display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    pub at_ms: u64,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub spec: TaskSpec,
    pub state: TaskState,
    /// Bumped by every change; commands name the version they act on.
    pub version: u64,
    pub turns: Vec<TaskTurn>,
    pub config_version: Option<String>,
    pub started_ms: Option<u64>,
    pub updated_ms: u64,
    pub events: VecDeque<Observed>,
}

fn not_sent(t: &TaskTurn) -> bool {
    matches!(&t.outcome, Some(TurnOutcome::Failed { subtype, .. }) if subtype == "not_sent")
}

impl Task {
    /// Turns that reached the agent (or may have).
    pub fn turns_used(&self) -> u32 {
        self.turns.iter().filter(|t| !not_sent(t)).count() as u32
    }
}

/// Journal entries; [`Mark`] makes a turn's send an intent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TaskEntry {
    Created {
        spec: TaskSpec,
    },
    State {
        task: String,
        state: TaskState,
        reason: String,
    },
    Config {
        task: String,
        version: String,
    },
    /// About to send turn `turn` (its text is the goal or
    /// [`CONTINUE_TEXT`]).
    TurnIntent {
        task: String,
        turn: String,
        kind: TurnKind,
    },
    TurnEnded {
        task: String,
        turn: String,
        outcome: TurnOutcome,
        usage: Option<TurnUsage>,
        foreign_input: bool,
    },
    Event {
        task: String,
        event: Observed,
    },
}

impl Entry for TaskEntry {
    fn mark(&self) -> Mark<'_> {
        match self {
            TaskEntry::TurnIntent { turn, .. } => Mark::Intent(turn),
            TaskEntry::TurnEnded { turn, .. } => Mark::Outcome(turn),
            _ => Mark::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    last_seq: u64,
    tasks: BTreeMap<String, Task>,
}

/// Folds one journal entry into the task map.
fn fold(tasks: &mut BTreeMap<String, Task>, at_ms: u64, entry: &TaskEntry) {
    match entry {
        TaskEntry::Created { spec } => {
            tasks.insert(
                spec.id.clone(),
                Task {
                    spec: spec.clone(),
                    state: TaskState::Queued,
                    version: 1,
                    turns: Vec::new(),
                    config_version: None,
                    started_ms: None,
                    updated_ms: at_ms,
                    events: VecDeque::new(),
                },
            );
        }
        TaskEntry::State { task, state, .. } => {
            if let Some(t) = tasks.get_mut(task) {
                if t.started_ms.is_none() && matches!(state, TaskState::Running { .. }) {
                    t.started_ms = Some(at_ms);
                }
                t.state = state.clone();
                t.version += 1;
                t.updated_ms = at_ms;
            }
        }
        TaskEntry::Config { task, version } => {
            if let Some(t) = tasks.get_mut(task) {
                t.config_version = Some(version.clone());
                t.version += 1;
                t.updated_ms = at_ms;
            }
        }
        TaskEntry::TurnIntent { task, turn, kind } => {
            if let Some(t) = tasks.get_mut(task) {
                t.turns.push(TaskTurn {
                    id: turn.clone(),
                    kind: *kind,
                    outcome: None,
                    usage: None,
                    foreign_input: false,
                });
                t.version += 1;
                t.updated_ms = at_ms;
            }
        }
        TaskEntry::TurnEnded {
            task,
            turn,
            outcome,
            usage,
            foreign_input,
        } => {
            if let Some(t) = tasks.get_mut(task) {
                if let Some(tt) = t.turns.iter_mut().find(|x| x.id == *turn) {
                    tt.outcome = Some(outcome.clone());
                    tt.usage = usage.clone();
                    tt.foreign_input = *foreign_input;
                }
                t.version += 1;
                t.updated_ms = at_ms;
            }
        }
        TaskEntry::Event { task, event } => {
            if let Some(t) = tasks.get_mut(task) {
                t.events.push_back(event.clone());
                while t.events.len() > EVENTS_KEPT {
                    t.events.pop_front();
                }
                t.version += 1;
                t.updated_ms = at_ms;
            }
        }
    }
}

/// Where the engine gets sessions and billing (deck-server: the pane's
/// host through the registry, and the OR-01 billing check).
pub trait Host: Send + Sync + 'static {
    type Session: AgentSession + 'static;
    /// The session in `pane`, its buffered stream not read yet.
    fn open(&self, pane: &str) -> Result<Self::Session, String>;
    /// Billing for `pane`'s session; bound to `identity` when given.
    fn billing(&self, pane: &str, identity: Option<&str>) -> Result<BillingState, String>;
    /// Reserves `pane` for `task`'s turn, against any other operation the
    /// host runs there (deck-server: an OR-01 turn). Called under the
    /// engine's lock right before the send; again for the same task is ok.
    fn begin(&self, _pane: &str, _task: &str) -> Result<(), String> {
        Ok(())
    }
    /// Releases what [`Host::begin`] reserved.
    fn end(&self, _pane: &str, _task: &str) {}
    /// A turn of `task` ended and its end is journaled (deck-server: the
    /// task's context takes the answer as its state). Called without the
    /// engine's lock.
    fn turn_ended(&self, _task: &Task, _turn: &str, _outcome: &TurnOutcome) {}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum TaskError {
    NotFound(String),
    /// The command named a version that is not the current one.
    Conflict {
        current: u64,
    },
    /// Not allowed in the task's state.
    InvalidState(String),
    /// Another task, or a manual turn, is running in the session.
    Busy(String),
    Invalid(String),
    /// A write failed: the engine accepts nothing until it is reopened.
    Halted(String),
    Session(String),
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TaskError::NotFound(id) => write!(f, "no task {id}"),
            TaskError::Conflict { current } => {
                write!(f, "the task changed (version {current}): reload it")
            }
            TaskError::InvalidState(e)
            | TaskError::Busy(e)
            | TaskError::Invalid(e)
            | TaskError::Session(e) => write!(f, "{e}"),
            TaskError::Halted(e) => write!(f, "task store halted: {e}"),
        }
    }
}

impl std::error::Error for TaskError {}

/// What the user decides for an uncertain task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    /// Send the goal again (the user accepts it may run twice).
    Retry,
    Abandon,
}

enum Command {
    Cancel,
    /// Stop following without recording anything (engine shutdown: the
    /// turn's outcome is left open, as after a crash).
    Detach,
}

struct Inner {
    store: Store<TaskEntry>,
    tasks: BTreeMap<String, Task>,
    halted: Option<String>,
    /// Followers of running turns, by task.
    followers: HashMap<String, (Sender<Command>, Option<JoinHandle<()>>)>,
    /// Tasks being reconciled now.
    reconciling: std::collections::HashSet<String>,
    /// Shut down: nothing new is followed or reconciled.
    closed: bool,
}

impl Inner {
    fn halt_on<T>(&mut self, r: Result<T, StoreError>) -> Result<T, TaskError> {
        r.map_err(|e| {
            let msg = e.to_string();
            self.halted = Some(msg.clone());
            TaskError::Halted(msg)
        })
    }

    fn write(&mut self, entry: TaskEntry) -> Result<(), TaskError> {
        if let Some(h) = &self.halted {
            return Err(TaskError::Halted(h.clone()));
        }
        let at = {
            let r = self.store.append(entry.clone()).map(|r| r.at_ms);
            self.halt_on(r)?
        };
        fold(&mut self.tasks, at, &entry);
        let snap = Snapshot {
            last_seq: self.store.last_seq(),
            tasks: self.tasks.clone(),
        };
        let r = self.store.write_snapshot(SNAPSHOT, &snap);
        self.halt_on(r)
    }

    fn get(&self, id: &str) -> Result<&Task, TaskError> {
        self.tasks
            .get(id)
            .ok_or_else(|| TaskError::NotFound(id.to_string()))
    }

    fn check_version(&self, id: &str, version: u64) -> Result<&Task, TaskError> {
        let t = self.get(id)?;
        if t.version != version {
            return Err(TaskError::Conflict { current: t.version });
        }
        Ok(t)
    }

    fn transition(&mut self, id: &str, to: TaskState, reason: &str) -> Result<(), TaskError> {
        let from = self.get(id)?.state.clone();
        if !allowed(&from, &to) {
            return Err(TaskError::InvalidState(format!(
                "a {} task cannot become {}",
                from.name(),
                to.name()
            )));
        }
        self.write(TaskEntry::State {
            task: id.to_string(),
            state: to,
            reason: reason.to_string(),
        })
    }

    /// Keeps an observed event for display. Not journaled and not a
    /// change of the task (no new version): it reaches the snapshot with
    /// the next write and may be lost in a crash.
    fn observe(&mut self, id: &str, kind: &str, detail: String) -> Result<(), TaskError> {
        let t = self
            .tasks
            .get_mut(id)
            .ok_or_else(|| TaskError::NotFound(id.to_string()))?;
        t.events.push_back(Observed {
            at_ms: now_ms(),
            kind: kind.to_string(),
            detail,
        });
        while t.events.len() > EVENTS_KEPT {
            t.events.pop_front();
        }
        Ok(())
    }

    /// A task (other than `except`) with a turn in flight in `pane`.
    fn active_in(&self, pane: &str, except: &str) -> Option<&str> {
        self.tasks
            .values()
            .find(|t| {
                t.spec.pane == pane && t.spec.id != except && t.state.turn_in_flight().is_some()
            })
            .map(|t| t.spec.id.as_str())
    }
}

/// The task engine: thread-safe, one per store directory.
pub struct Engine<H: Host> {
    inner: Arc<Mutex<Inner>>,
    host: Arc<H>,
}

impl<H: Host> Clone for Engine<H> {
    fn clone(&self) -> Self {
        Engine {
            inner: self.inner.clone(),
            host: self.host.clone(),
        }
    }
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}-{}-{}-{}",
        now_ms(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

impl<H: Host> Engine<H> {
    /// Opens the store (taking its ownership), rebuilds the tasks and
    /// reconciles every task a previous owner left with a turn in flight.
    pub fn open(dir: impl AsRef<Path>, host: H) -> Result<Self, TaskError> {
        let store: Store<TaskEntry> =
            Store::open_or_create(dir, "tasks").map_err(|e| TaskError::Halted(e.to_string()))?;
        let snap: Option<Snapshot> = store.read_snapshot(SNAPSHOT).unwrap_or(None);
        let (mut tasks, from) = match snap {
            Some(s) if s.last_seq <= store.last_seq() => (s.tasks, s.last_seq),
            _ => (BTreeMap::new(), 0),
        };
        for r in store.records().iter().filter(|r| r.seq > from) {
            fold(&mut tasks, r.at_ms, &r.entry);
        }
        let open_turns: Vec<(String, String)> = store
            .open_intents()
            .iter()
            .filter_map(|r| match &r.entry {
                TaskEntry::TurnIntent { task, turn, .. } => Some((task.clone(), turn.clone())),
                _ => None,
            })
            .collect();
        let engine = Engine {
            inner: Arc::new(Mutex::new(Inner {
                store,
                tasks,
                halted: None,
                followers: HashMap::new(),
                reconciling: Default::default(),
                closed: false,
            })),
            host: Arc::new(host),
        };
        // Tasks left mid-turn with no open intent (their end recorded but
        // not their state) and those with an open intent are reconciled.
        let stale: Vec<(String, String)> = {
            let g = lock(&engine.inner);
            g.tasks
                .values()
                .filter_map(|t| {
                    let turn = t.state.turn_in_flight()?.to_string();
                    Some((t.spec.id.clone(), turn))
                })
                .chain(open_turns)
                .collect()
        };
        let mut seen = Vec::new();
        for (task, turn) in stale {
            if seen.contains(&task) {
                continue;
            }
            seen.push(task.clone());
            engine.reconcile(&task, &turn)?;
        }
        Ok(engine)
    }

    /// Stops following running turns without recording their ends and
    /// releases the store, as a crash would (tests; server shutdown).
    pub fn shutdown(self) {
        let followers: Vec<_> = {
            let mut g = lock(&self.inner);
            g.closed = true;
            g.followers.drain().collect()
        };
        for (_, (tx, handle)) in followers {
            let _ = tx.send(Command::Detach);
            if let Some(h) = handle {
                let _ = h.join();
            }
        }
    }

    pub fn get(&self, id: &str) -> Result<Task, TaskError> {
        lock(&self.inner).get(id).cloned()
    }

    pub fn list(&self) -> Vec<Task> {
        lock(&self.inner).tasks.values().cloned().collect()
    }

    pub fn halted(&self) -> Option<String> {
        lock(&self.inner).halted.clone()
    }

    pub fn create(
        &self,
        pane: &str,
        workspace: Option<String>,
        goal: &str,
        limits: Limits,
    ) -> Result<Task, TaskError> {
        if goal.trim().is_empty() {
            return Err(TaskError::Invalid("the goal is empty".into()));
        }
        if limits.max_turns == 0 || limits.turn_timeout_ms == 0 || limits.max_duration_ms == 0 {
            return Err(TaskError::Invalid("limits must be above zero".into()));
        }
        let billing = self.host.billing(pane, None).map_err(TaskError::Session)?;
        let identity = billing.identity.clone().ok_or_else(|| {
            TaskError::Invalid("the session's account is not known yet: try again".into())
        })?;
        let spec = TaskSpec {
            id: new_id("task"),
            pane: pane.to_string(),
            workspace,
            goal: goal.to_string(),
            identity,
            limits,
            created_ms: now_ms(),
        };
        let mut g = lock(&self.inner);
        g.write(TaskEntry::Created { spec: spec.clone() })?;
        g.get(&spec.id).cloned()
    }

    /// Starts a queued task (or resumes one waiting for its subscription).
    pub fn start(&self, id: &str, version: u64) -> Result<Task, TaskError> {
        let kind = {
            let g = lock(&self.inner);
            let t = g.check_version(id, version)?;
            match &t.state {
                TaskState::Queued if t.turns_used() == 0 => TurnKind::Goal,
                // Back in the queue after a send that never left.
                TaskState::Queued => TurnKind::Continue,
                TaskState::WaitingSubscription { .. } if t.turns_used() == 0 => TurnKind::Goal,
                TaskState::WaitingSubscription { .. } => TurnKind::Continue,
                other => {
                    return Err(TaskError::InvalidState(format!(
                        "a {} task cannot be started",
                        other.name()
                    )))
                }
            }
        };
        self.send_turn(id, kind, version)
    }

    /// The user's decision for an uncertain task.
    pub fn recover(&self, id: &str, version: u64, action: Recovery) -> Result<Task, TaskError> {
        {
            let mut g = lock(&self.inner);
            let t = g.check_version(id, version)?;
            if let (TaskState::Recovering { turn }, Recovery::Abandon) = (&t.state, action) {
                // The session never became reachable: the turn's outcome
                // stays unknown.
                let turn = turn.clone();
                g.write(TaskEntry::TurnEnded {
                    task: id.to_string(),
                    turn,
                    outcome: TurnOutcome::Lost {
                        detail: "abandoned while its session was not reachable".into(),
                    },
                    usage: None,
                    foreign_input: false,
                })?;
                g.transition(
                    id,
                    TaskState::Failed {
                        reason: "abandoned; what its last turn did is unknown".into(),
                    },
                    "user: abandon",
                )?;
                return g.get(id).cloned();
            }
            if !matches!(t.state, TaskState::Uncertain { .. }) {
                return Err(TaskError::InvalidState(format!(
                    "only an uncertain task is recovered, this one is {}",
                    t.state.name()
                )));
            }
            if action == Recovery::Abandon {
                g.transition(
                    id,
                    TaskState::Failed {
                        reason: "abandoned after an uncertain outcome".into(),
                    },
                    "user: abandon",
                )?;
                return g.get(id).cloned();
            }
        }
        // The turn whose outcome is unknown is sent again as it was.
        let kind = self
            .get(id)?
            .turns
            .last()
            .map(|t| t.kind)
            .unwrap_or(TurnKind::Goal);
        self.send_turn(id, kind, version)
    }

    /// Test-only: makes the next matching store write fail.
    #[doc(hidden)]
    pub fn inject_fault(&self, fault: crate::store::Fault) {
        lock(&self.inner).store.inject(fault);
    }

    /// The user's review of a done task's answer.
    pub fn review(&self, id: &str, version: u64, accepted: bool) -> Result<Task, TaskError> {
        let mut g = lock(&self.inner);
        let t = g.check_version(id, version)?;
        let TaskState::Done { answer, .. } = &t.state else {
            return Err(TaskError::InvalidState(format!(
                "only a done task is reviewed, this one is {}",
                t.state.name()
            )));
        };
        let answer = answer.clone();
        g.transition(
            id,
            TaskState::Done {
                answer,
                review: if accepted {
                    Review::Accepted
                } else {
                    Review::Rejected
                },
            },
            "user review",
        )?;
        g.get(id).cloned()
    }

    pub fn cancel(&self, id: &str, version: u64) -> Result<Task, TaskError> {
        let mut g = lock(&self.inner);
        let t = g.check_version(id, version)?;
        match t.state.clone() {
            TaskState::Queued | TaskState::WaitingSubscription { .. } => {
                g.transition(id, TaskState::Cancelled { confirmed: true }, "user: cancel")?;
            }
            // Its last turn may still run: nobody confirmed it stopped.
            TaskState::Uncertain { .. } => {
                g.transition(
                    id,
                    TaskState::Cancelled { confirmed: false },
                    "user: cancel",
                )?;
            }
            TaskState::Running { turn } | TaskState::WaitingPermission { turn, .. } => {
                g.transition(id, TaskState::Cancelling { turn }, "user: cancel")?;
                if let Some((tx, _)) = g.followers.get(id) {
                    let _ = tx.send(Command::Cancel);
                }
            }
            other => {
                return Err(TaskError::InvalidState(format!(
                    "a {} task cannot be cancelled",
                    other.name()
                )))
            }
        }
        g.get(id).cloned()
    }

    /// Checks billing and the session, journals the intent, sends, and
    /// starts following the turn.
    fn send_turn(&self, id: &str, kind: TurnKind, version: u64) -> Result<Task, TaskError> {
        let (pane, identity, goal, limits, started_ms, used) = {
            let g = lock(&self.inner);
            if let Some(h) = &g.halted {
                return Err(TaskError::Halted(h.clone()));
            }
            let t = g.get(id)?;
            if let Some(other) = g.active_in(&t.spec.pane, id) {
                return Err(TaskError::Busy(format!(
                    "task {other} is running in this session"
                )));
            }
            (
                t.spec.pane.clone(),
                t.spec.identity.clone(),
                t.spec.goal.clone(),
                t.spec.limits,
                t.started_ms,
                t.turns_used(),
            )
        };
        if used >= limits.max_turns {
            let mut g = lock(&self.inner);
            g.transition(
                id,
                TaskState::Failed {
                    reason: format!("the task's limit of {} turns is reached", limits.max_turns),
                },
                "local limit",
            )?;
            return g.get(id).cloned();
        }
        if let Some(s) = started_ms {
            if now_ms().saturating_sub(s) >= limits.max_duration_ms {
                let mut g = lock(&self.inner);
                g.transition(
                    id,
                    TaskState::Failed {
                        reason: "the task's time limit is reached".into(),
                    },
                    "local limit",
                )?;
                return g.get(id).cloned();
            }
        }
        let billing = self
            .host
            .billing(&pane, Some(&identity))
            .map_err(TaskError::Session)?;
        if !billing.allows_automation() {
            let mut g = lock(&self.inner);
            g.transition(
                id,
                TaskState::WaitingSubscription {
                    reasons: billing.reasons.clone(),
                    resets_at_ms: billing.resets_at_ms,
                },
                "billing",
            )?;
            return g.get(id).cloned();
        }
        let mut session = self.host.open(&pane).map_err(TaskError::Session)?;
        // Catch up with the buffered stream (bounded: a busy session is
        // refused below anyway).
        let catch_up = Instant::now() + Duration::from_secs(2);
        while Instant::now() < catch_up && session.next_event(Duration::from_millis(50)).is_some() {
        }
        match session.status() {
            SessionStatus::Idle => {}
            other => {
                return Err(TaskError::Busy(format!(
                    "the session is not idle ({other:?})"
                )))
            }
        }
        let turn = new_id("turn");
        let text = match kind {
            TurnKind::Goal => goal,
            TurnKind::Continue => CONTINUE_TEXT.to_string(),
        };
        let deadline = {
            let mut g = lock(&self.inner);
            // Checked again under the lock: the task did not change since
            // the command was accepted (a second start of the same task
            // fails here), and one operation per session.
            let now = g.get(id)?.version;
            if now != version {
                return Err(TaskError::Conflict { current: now });
            }
            if let Some(other) = g.active_in(&pane, id) {
                return Err(TaskError::Busy(format!(
                    "task {other} is running in this session"
                )));
            }
            self.host.begin(&pane, id).map_err(TaskError::Busy)?;
            let sent = (|| -> Result<Option<Instant>, TaskError> {
                let version = config_version(&billing);
                if g.get(id)?.config_version.as_deref() != Some(version.as_str()) {
                    g.write(TaskEntry::Config {
                        task: id.to_string(),
                        version,
                    })?;
                }
                g.transition(id, TaskState::Running { turn: turn.clone() }, "turn sent")?;
                g.write(TaskEntry::TurnIntent {
                    task: id.to_string(),
                    turn: turn.clone(),
                    kind,
                })?;
                if let Err(e) = session.start_turn(&turn, &text, &billing) {
                    // Refused before anything left: a definite outcome.
                    g.write(TaskEntry::TurnEnded {
                        task: id.to_string(),
                        turn: turn.clone(),
                        outcome: TurnOutcome::Failed {
                            subtype: "not_sent".into(),
                            message: e.to_string(),
                        },
                        usage: None,
                        foreign_input: false,
                    })?;
                    let to = match e {
                        AdapterError::BillingBlocked(reasons) => TaskState::WaitingSubscription {
                            reasons,
                            resets_at_ms: billing.resets_at_ms,
                        },
                        AdapterError::Busy(_) | AdapterError::Transport(_) => TaskState::Queued,
                        other => TaskState::Failed {
                            reason: format!("not sent: {other}"),
                        },
                    };
                    g.transition(id, to, "send refused")?;
                    return Ok(None);
                }
                Ok(Some(turn_deadline(&limits, g.get(id)?.started_ms)))
            })();
            match sent {
                Ok(Some(deadline)) => deadline,
                Ok(None) => {
                    self.host.end(&pane, id);
                    return g.get(id).cloned();
                }
                Err(e) => {
                    self.host.end(&pane, id);
                    return Err(e);
                }
            }
        };
        self.follow(id, &turn, session, deadline);
        self.get(id)
    }

    /// Follows `turn` in a thread until it ends.
    fn follow(&self, id: &str, turn: &str, session: H::Session, deadline: Instant) {
        let (tx, rx) = mpsc::channel();
        let engine = self.clone();
        let (task, turn) = (id.to_string(), turn.to_string());
        let task2 = task.clone();
        let mut g = lock(&self.inner);
        if g.closed {
            // Shut down meanwhile: the turn's outcome stays open in the
            // journal, for the next owner to reconcile.
            if let Ok(pane) = g.get(&task).map(|t| t.spec.pane.clone()) {
                self.host.end(&pane, &task);
            }
            return;
        }
        g.followers.insert(task.clone(), (tx, None));
        // The follower takes the lock to finish: it cannot remove its entry
        // before the handle is stored.
        let handle = std::thread::spawn(move || {
            engine.run_follower(&task2, &turn, session, deadline, rx);
        });
        if let Some(f) = g.followers.get_mut(&task) {
            f.1 = Some(handle);
        }
    }

    fn run_follower(
        &self,
        id: &str,
        turn: &str,
        mut session: H::Session,
        deadline: Instant,
        rx: Receiver<Command>,
    ) {
        let mut cancelled_at: Option<Instant> = None;
        let mut timed_out = false;
        let mut paid = false;
        let interrupt = |s: &mut H::Session, at: &mut Option<Instant>| {
            if at.is_none() {
                *at = Some(Instant::now());
                let _ = s.cancel();
            }
        };
        // Billing facts the session had before this turn (replayed from
        // earlier turns): only a change during the turn counts.
        let paid_before = session.facts().paid_signal.clone();
        let overage_before = session.facts().overage_enabled;
        let paid_now = |f: &crate::agent::SessionFacts| {
            f.paid_signal != paid_before
                || (f.overage_enabled == Some(true) && overage_before != Some(true))
        };
        // A cancel accepted between the send and this thread's start.
        if matches!(
            lock(&self.inner).get(id).map(|t| &t.state),
            Ok(TaskState::Cancelling { .. })
        ) {
            interrupt(&mut session, &mut cancelled_at);
        }
        let ended = loop {
            match rx.try_recv() {
                Ok(Command::Cancel) => interrupt(&mut session, &mut cancelled_at),
                Ok(Command::Detach) => {
                    let pane = lock(&self.inner).get(id).map(|t| t.spec.pane.clone());
                    if let Ok(pane) = pane {
                        self.host.end(&pane, id);
                    }
                    return;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
            }
            if Instant::now() >= deadline && cancelled_at.is_none() {
                timed_out = true;
                interrupt(&mut session, &mut cancelled_at);
            }
            if cancelled_at.is_some_and(|at| at.elapsed() >= INTERRUPT_GRACE) {
                break None;
            }
            let Some(ev) = session.next_event(Duration::from_millis(200)) else {
                continue;
            };
            let mut g = lock(&self.inner);
            match ev {
                AgentEvent::TurnFinished {
                    turn: t,
                    outcome,
                    usage,
                    foreign_input,
                } if t == turn => break Some((outcome, Some(usage), foreign_input)),
                AgentEvent::PermissionRequested {
                    request_id, tool, ..
                } => {
                    let _ = g.observe(id, "permission", format!("{tool} ({request_id})"));
                    let open = match g.get(id).map(|t| t.state.clone()) {
                        Ok(TaskState::Running { .. }) => Some(vec![request_id]),
                        Ok(TaskState::WaitingPermission {
                            mut request_ids, ..
                        }) => {
                            if !request_ids.contains(&request_id) {
                                request_ids.push(request_id);
                            }
                            Some(request_ids)
                        }
                        _ => None,
                    };
                    if let Some(request_ids) = open {
                        let _ = g.transition(
                            id,
                            TaskState::WaitingPermission {
                                turn: turn.to_string(),
                                request_ids,
                            },
                            "permission requested",
                        );
                    }
                }
                AgentEvent::PermissionClosed { request_id } => {
                    let _ = g.observe(id, "permission_closed", request_id.clone());
                    if let Ok(TaskState::WaitingPermission {
                        mut request_ids, ..
                    }) = g.get(id).map(|t| t.state.clone())
                    {
                        request_ids.retain(|r| *r != request_id);
                        let to = if request_ids.is_empty() {
                            TaskState::Running {
                                turn: turn.to_string(),
                            }
                        } else {
                            TaskState::WaitingPermission {
                                turn: turn.to_string(),
                                request_ids,
                            }
                        };
                        let _ = g.transition(id, to, "permission answered");
                    }
                }
                AgentEvent::Progress { kind, detail, .. } => {
                    let _ = g.observe(id, &kind, detail);
                }
                AgentEvent::ForeignTurn { .. } => {
                    let _ = g.observe(id, "manual", "a message from the chat".into());
                }
                AgentEvent::BillingSignal { detail } => {
                    let _ = g.observe(id, "billing", detail);
                    if paid_now(session.facts()) {
                        paid = true;
                        drop(g);
                        interrupt(&mut session, &mut cancelled_at);
                    }
                }
                AgentEvent::ProcessExited { detail } => {
                    let _ = g.observe(id, "exited", detail.unwrap_or_default());
                }
                _ => {}
            }
        };
        let mut g = lock(&self.inner);
        g.followers.remove(id);
        if let Ok(pane) = g.get(id).map(|t| t.spec.pane.clone()) {
            self.host.end(&pane, id);
        }
        let (outcome, usage, foreign) = match ended {
            Some(e) => e,
            None => (
                TurnOutcome::Lost {
                    detail: "the agent did not end the turn after an interrupt".into(),
                },
                None,
                false,
            ),
        };
        // A failed write halts the engine; the end is then not reported on.
        let recorded = g
            .write(TaskEntry::TurnEnded {
                task: id.to_string(),
                turn: turn.to_string(),
                outcome: outcome.clone(),
                usage,
                foreign_input: foreign,
            })
            .is_ok();
        let cancelling = matches!(
            g.get(id).map(|t| &t.state),
            Ok(TaskState::Cancelling { .. })
        );
        // A paid source reported with the turn's own result (after the
        // loop saw the turn end) counts too.
        let paid = paid || paid_now(session.facts());
        let to = settle(
            &outcome,
            cancelling,
            timed_out,
            paid,
            session.facts().resets_at_ms,
        );
        let moved = g.transition(id, to, "turn ended").is_ok();
        let task = g.get(id).cloned();
        drop(g);
        if let (true, true, Ok(task)) = (recorded, moved, task) {
            self.host.turn_ended(&task, turn, &outcome);
        }
    }

    /// Tries again every task left recovering because its session was not
    /// reachable. Cheap when there is none.
    pub fn reconcile_pending(&self) {
        let pending: Vec<(String, String)> = {
            let g = lock(&self.inner);
            if g.halted.is_some() {
                return;
            }
            g.tasks
                .values()
                .filter_map(|t| match &t.state {
                    TaskState::Recovering { turn } => Some((t.spec.id.clone(), turn.clone())),
                    _ => None,
                })
                .collect()
        };
        for (id, turn) in pending {
            let _ = self.reconcile(&id, &turn);
        }
    }

    /// After a restart: what happened to `turn`, from the session itself.
    fn reconcile(&self, id: &str, turn: &str) -> Result<(), TaskError> {
        {
            let mut g = lock(&self.inner);
            if g.closed || g.followers.contains_key(id) || !g.reconciling.insert(id.to_string()) {
                return Ok(());
            }
        }
        let r = self.reconcile_once(id, turn);
        lock(&self.inner).reconciling.remove(id);
        r
    }

    fn reconcile_once(&self, id: &str, turn: &str) -> Result<(), TaskError> {
        let (pane, kind, goal, cancelling) = {
            let mut g = lock(&self.inner);
            let t = g.get(id)?.clone();
            if !t.turns.iter().any(|x| x.id == turn) {
                // Stopped after the state but before the intent: the
                // message was never sent (it is sent only after its
                // intent is durable).
                g.transition(
                    id,
                    TaskState::Recovering {
                        turn: turn.to_string(),
                    },
                    "restart",
                )?;
                return g.transition(id, TaskState::Queued, "restart: the turn was never sent");
            }
            let this_turn = t.turns.iter().find(|x| x.id == turn).cloned();
            let kind = this_turn.as_ref().map(|x| x.kind).unwrap_or(TurnKind::Goal);
            let cancelling = matches!(t.state, TaskState::Cancelling { .. });
            if let Some(outcome) = this_turn.and_then(|x| x.outcome) {
                // Stopped after the turn's end but before the task's state:
                // the end is known, only the state is settled again.
                if !matches!(t.state, TaskState::Recovering { .. }) {
                    g.transition(
                        id,
                        TaskState::Recovering {
                            turn: turn.to_string(),
                        },
                        "restart",
                    )?;
                }
                let r = g.transition(
                    id,
                    settle(&outcome, cancelling, false, false, None),
                    "restart: the turn had ended",
                );
                let task = g.get(id).cloned();
                drop(g);
                if let (Ok(()), Ok(task)) = (&r, task) {
                    self.host.turn_ended(&task, turn, &outcome);
                }
                return r;
            }
            if !matches!(t.state, TaskState::Recovering { .. }) {
                g.transition(
                    id,
                    TaskState::Recovering {
                        turn: turn.to_string(),
                    },
                    "restart",
                )?;
            }
            (t.spec.pane, kind, t.spec.goal, cancelling)
        };
        let text = match kind {
            TurnKind::Goal => goal,
            TurnKind::Continue => CONTINUE_TEXT.to_string(),
        };
        let uncertain = |this: &Self, detail: &str| -> Result<(), TaskError> {
            let mut g = lock(&this.inner);
            if !matches!(g.get(id).map(|t| &t.state), Ok(TaskState::Recovering { turn: t }) if t == turn)
            {
                return Ok(());
            }
            g.write(TaskEntry::TurnEnded {
                task: id.to_string(),
                turn: turn.to_string(),
                outcome: TurnOutcome::Lost {
                    detail: detail.to_string(),
                },
                usage: None,
                foreign_input: false,
            })?;
            g.transition(
                id,
                TaskState::Uncertain {
                    detail: detail.to_string(),
                },
                "restart",
            )
        };
        let mut session = match self.host.open(&pane) {
            Ok(s) => s,
            Err(e) => {
                // Not reachable now (its host may not have reconnected
                // yet): the task stays recovering and is tried again
                // ([`Engine::reconcile_pending`]); the user may abandon it.
                let mut g = lock(&self.inner);
                let note = format!("the session is not reachable: {e}");
                if g.get(id)?.events.back().map(|e| &e.detail) != Some(&note) {
                    g.observe(id, "recovery", note)?;
                }
                return Ok(());
            }
        };
        if session.adopt_turn(turn, &text).is_err() {
            return uncertain(self, "the orchestrator restarted mid-turn");
        }
        let mut finished = None;
        while let Some(ev) = session.next_event(Duration::from_millis(50)) {
            if let AgentEvent::TurnFinished {
                turn: t,
                outcome,
                usage,
                foreign_input,
            } = ev
            {
                if t == turn {
                    finished = Some((outcome, usage, foreign_input));
                }
            }
        }
        let still = |g: &Inner| matches!(g.get(id).map(|t| &t.state), Ok(TaskState::Recovering { turn: t }) if t == turn);
        if let Some((outcome, usage, foreign)) = finished {
            let mut g = lock(&self.inner);
            if !still(&g) {
                // The user decided meanwhile (abandon).
                return Ok(());
            }
            g.write(TaskEntry::TurnEnded {
                task: id.to_string(),
                turn: turn.to_string(),
                outcome: outcome.clone(),
                usage: Some(usage),
                foreign_input: foreign,
            })?;
            let to = settle(
                &outcome,
                cancelling,
                false,
                session.facts().paid_signal.is_some(),
                session.facts().resets_at_ms,
            );
            g.transition(id, to, "recovered from the session")?;
            let task = g.get(id)?.clone();
            drop(g);
            self.host.turn_ended(&task, turn, &outcome);
            return Ok(());
        }
        match session.our_turn() {
            Some((t, true)) if t == turn => {
                // The agent took it and still runs it: follow it again.
                let deadline = {
                    let mut g = lock(&self.inner);
                    if !still(&g) {
                        return Ok(());
                    }
                    if let Err(e) = self.host.begin(&pane, id) {
                        drop(g);
                        return uncertain(
                            self,
                            &format!("the session is taken by another operation ({e})"),
                        );
                    }
                    let to = match session.status() {
                        SessionStatus::AwaitingPermission { request_ids } => {
                            TaskState::WaitingPermission {
                                turn: turn.to_string(),
                                request_ids,
                            }
                        }
                        _ => TaskState::Running {
                            turn: turn.to_string(),
                        },
                    };
                    if let Err(e) = g.transition(id, to, "reattached after restart") {
                        self.host.end(&pane, id);
                        return Err(e);
                    }
                    let t = g.get(id)?;
                    turn_deadline(&t.spec.limits, t.started_ms)
                };
                self.follow(id, turn, session, deadline);
                if cancelling {
                    let g = lock(&self.inner);
                    if let Some((tx, _)) = g.followers.get(id) {
                        let _ = tx.send(Command::Cancel);
                    }
                }
                Ok(())
            }
            _ => uncertain(
                self,
                "the orchestrator restarted before the agent was seen taking the turn",
            ),
        }
    }
}

/// When a turn started now must end: its own timeout, within what is left
/// of the task's time.
fn turn_deadline(limits: &Limits, started_ms: Option<u64>) -> Instant {
    let started = started_ms.unwrap_or_else(now_ms);
    let left = limits
        .max_duration_ms
        .saturating_sub(now_ms().saturating_sub(started));
    Instant::now() + Duration::from_millis(left.min(limits.turn_timeout_ms))
}

/// The task's state after its turn ended.
fn settle(
    outcome: &TurnOutcome,
    cancelling: bool,
    timed_out: bool,
    paid: bool,
    resets_at_ms: Option<u64>,
) -> TaskState {
    match outcome {
        TurnOutcome::Completed { .. } if paid => TaskState::Failed {
            reason: "the agent reported paid usage for this turn (usage credits); its answer is in the session".into(),
        },
        TurnOutcome::Completed { text } => TaskState::Done {
            answer: text.clone(),
            review: Review::Unreviewed,
        },
        TurnOutcome::Interrupted if paid => TaskState::Failed {
            reason: "stopped: the agent reported paid usage (usage credits on)".into(),
        },
        TurnOutcome::Interrupted if cancelling => TaskState::Cancelled { confirmed: true },
        TurnOutcome::Interrupted if timed_out => TaskState::Failed {
            reason: "the turn's time limit is reached".into(),
        },
        // Stopped from the chat (Esc or STOP).
        TurnOutcome::Interrupted => TaskState::Cancelled { confirmed: true },
        TurnOutcome::Failed { subtype, message } => TaskState::Failed {
            reason: format!("the agent failed ({subtype}): {message}"),
        },
        TurnOutcome::LimitReached => TaskState::WaitingSubscription {
            reasons: vec!["the subscription's usage limit is reached".into()],
            resets_at_ms,
        },
        TurnOutcome::Lost { detail } => TaskState::Uncertain {
            detail: detail.clone(),
        },
    }
}
