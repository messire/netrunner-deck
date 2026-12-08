//! `deck.orch.*`: Deck's orchestration of subscription agents
//! (`docs/plan/native-agent-runtime.md`, ADR 0007).
//!
//! Answered on the API thread before the typed request is parsed, like
//! `deck.agent.*`, so Herdr's method set and schema stay as they are.
//!
//! * `deck.orch.billing {pane_id}` → `{billing, capabilities}`: whether the
//!   pane's agent session runs only within the user's subscription (see
//!   `deck_runtime::agent::billing`), why not, and what the agent supports.
//!   It reads the session's stream, this server's environment (which every
//!   pane's agent inherits), the agent's settings files and `claude auth
//!   status`; it never sends anything to the agent.
//! * `deck.orch.turn {pane_id, text, turn?, identity?, timeout_s?}` →
//!   `{turn, billing}`: one orchestrated turn in the pane's session, through
//!   its existing host (the chat shows it like any other). Refused, with
//!   nothing sent, unless billing is `subscription` (and the account is
//!   `identity` when given), the session is idle and no other orchestrated
//!   turn runs in the pane. It is journaled (`deck_runtime::agent::runner`)
//!   and followed in the background; `timeout_s` (default 3600, at most
//!   21600) interrupts it.
//! * `deck.orch.cancel {pane_id}` → `{ok}`: interrupts the pane's
//!   orchestrated turn.
//! * `deck.orch.turns {limit?}` → `{turns: [{seq, at_ms, entry}]}`: the
//!   journal's latest entries (never the text sent).
//! * `deck.orch.clear_limit {identity}` → `{ok}`: the user says the
//!   account's reached limit is over (when no reset time was given and no
//!   session said so since).
//! * `deck.orch.task.*` (OR-02, ADR 0008): one managed task over the pane's
//!   session (`deck_runtime::task`). `create {pane_id, goal, workspace?,
//!   max_turns?, max_duration_s?, turn_timeout_s?}`, `start {task_id,
//!   version}`, `cancel {task_id, version}`, `recover {task_id, version,
//!   action: retry|abandon}`, `review {task_id, version, accepted}` →
//!   `{task}`; `get {task_id}` → `{task}`; `list {pane_id?}` → `{tasks,
//!   halted}`. Commands name the task version they act on; a stale one is
//!   refused (`conflict`). A task's turn and a `deck.orch.turn` never run in
//!   the same pane at once.
//! * `deck.orch.confirm_credits_off {identity, off}` → `{ok}`: the user
//!   confirms (or withdraws the confirmation) that usage credits are off for
//!   the account named by the hashed `identity`. The account's own usage
//!   settings are the only control over paid usage past the plan's limits;
//!   without this confirmation billing stays unknown and blocks automation.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::Op;
use deck_runtime::agent::billing::{self, BillingFacts, BillingState, SessionFacts};
use deck_runtime::agent::ledger::{Ledger, LedgerEntry, Standing};
use deck_runtime::agent::runner::{self, Command, StartError, TurnJournal};
use deck_runtime::agent::{
    probe, AdapterError, AgentSession, Capabilities, ClaudeSession, Recv, Transport,
};
use deck_runtime::task::{self, Engine, Limits, Recovery, TaskError};
use serde_json::{json, Value};

const PREFIX: &str = "deck.orch.";

pub(crate) fn orch_dir() -> PathBuf {
    crate::config::config_dir().join("orchestrator")
}

/// The accounts' ledger (`deck_runtime::agent::ledger`): reopened after a
/// failed open or an uncertain write.
fn with_ledger<T>(f: impl FnOnce(&mut Ledger) -> T) -> Result<T, String> {
    static LEDGER: OnceLock<Mutex<Option<Ledger>>> = OnceLock::new();
    let mut guard = LEDGER
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_none_or(Ledger::is_poisoned) {
        *guard = Some(Ledger::open(orch_dir().join("ledger")).map_err(|e| e.to_string())?);
    }
    Ok(f(guard.as_mut().expect("opened above")))
}

/// The account each pane's session reported, from its `initialize` answer.
fn pane_accounts() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    static ACCOUNTS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ACCOUNTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Every event of every headless session passes here (from the agent
/// registry, as it arrives): billing signals go to the account's ledger,
/// so they hold beyond the trimmed buffer, a restart, and the session.
pub(crate) fn observe(pane_id: &str, msg: &Value) {
    if let Some(identity) = billing::account_of(msg) {
        pane_accounts().insert(pane_id.to_string(), identity);
    }
    let signals = billing::signals_of(msg);
    if signals.is_empty() {
        return;
    }
    let Some(identity) = pane_accounts().get(pane_id).cloned() else {
        return;
    };
    let _ = with_ledger(|l| {
        for s in signals {
            if let Err(e) = l.signal(&identity, pane_id, s) {
                tracing::warn!(err = %e, "orchestrator ledger write failed");
            }
        }
    });
}

/// What a pane's buffered stream says: billing facts, capabilities, and
/// the folder the session runs in.
pub(crate) fn stream_facts(pane_id: &str) -> Option<(SessionFacts, Capabilities, Option<PathBuf>)> {
    let (_, events) = crate::api::agent::backlog_events(pane_id)?;
    let mut facts = SessionFacts::default();
    let mut caps = Capabilities::default();
    let mut cwd = None;
    for (_, msg) in &events {
        facts.observe(msg);
        caps.observe(msg);
        let kind = msg.get("type").and_then(Value::as_str);
        if matches!(kind, Some("system") | Some("deck_host")) {
            if let Some(dir) = msg.get("cwd").and_then(Value::as_str) {
                cwd = Some(PathBuf::from(dir));
            }
        }
    }
    Some((facts, caps, cwd))
}

/// Everything outside the stream: this server's environment (the agent's),
/// the settings files for `project`, `claude auth status`, and the
/// account's ledger.
pub(crate) fn gather(session: &SessionFacts, project: Option<PathBuf>) -> BillingFacts {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let home = deck_accounts::home_dir().unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let project_unknown = project.is_none().then(|| {
        "the session's folder is not known, so its project settings are not checked".to_string()
    });
    let input = probe::ProbeInput {
        program: probe::find_program(&path).unwrap_or_else(|| PathBuf::from("claude")),
        env,
        project: project.unwrap_or_else(|| home.clone()),
        home,
        // Under the client's 20 s read timeout for one call.
        timeout: Duration::from_secs(10),
    };
    let mut facts = probe::gather(&input, session);
    facts.project_unknown = project_unknown;
    let identity = facts
        .auth
        .as_ref()
        .and_then(|a| a.identity.clone())
        .or_else(|| session.account_identity.clone());
    facts.standing = Some(match identity {
        Some(id) => match with_ledger(|l| l.standing(&id, facts.now_ms)) {
            Ok(st) => st,
            Err(e) => Standing {
                refused: vec![format!("the account ledger cannot be read: {e}")],
                ..Standing::default()
            },
        },
        None => Standing::default(),
    });
    facts
}

/// The verdict for a pane's session (`expected`: the identity the work is
/// bound to).
pub(crate) fn billing_for(
    pane_id: &str,
    expected: Option<String>,
) -> Result<(BillingState, Capabilities), String> {
    let (session, caps, cwd) =
        stream_facts(pane_id).ok_or_else(|| format!("no headless agent in pane {pane_id}"))?;
    let mut facts = gather(&session, cwd);
    facts.expected_identity = expected;
    Ok((billing::classify(&facts), caps))
}

fn set_credits_off(identity: &str, off: bool) -> Result<(), String> {
    with_ledger(|l| {
        l.append(LedgerEntry::Ack {
            identity: identity.to_string(),
            off,
        })
    })?
    .map_err(|e| e.to_string())
}

fn clear_limit(identity: &str) -> Result<(), String> {
    with_ledger(|l| {
        l.append(LedgerEntry::LimitCleared {
            identity: identity.to_string(),
        })
    })?
    .map_err(|e| e.to_string())
}

fn caps_json(caps: &Capabilities) -> Value {
    json!({
        "negotiated": caps.negotiated,
        "agent_version": caps.agent_version,
        "support": caps
            .table()
            .into_iter()
            .map(|(c, s)| json!({ "capability": c, "support": s }))
            .collect::<Vec<_>>(),
    })
}

/// A pane's session as the orchestrator drives it: the existing host,
/// through the server's registry (no second process or stream).
struct RegistryTransport {
    pane: String,
    rx: mpsc::Receiver<String>,
    pending: VecDeque<String>,
}

impl RegistryTransport {
    fn open(pane: &str) -> Option<Self> {
        let (rx, replay) = crate::api::agent::tap(pane)?;
        Some(RegistryTransport {
            pane: pane.to_string(),
            rx,
            pending: replay.into(),
        })
    }
}

impl Transport for RegistryTransport {
    fn send(&mut self, op: &Op) -> Result<(), String> {
        crate::api::agent::send_op(&self.pane, op.clone())
    }

    fn recv(&mut self, timeout: Duration) -> Recv {
        let deadline = Instant::now() + timeout;
        loop {
            let line = match self.pending.pop_front() {
                Some(line) => line,
                None => match self
                    .rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                {
                    Ok(line) => line,
                    Err(RecvTimeoutError::Timeout) => return Recv::Timeout,
                    Err(RecvTimeoutError::Disconnected) => return Recv::Closed,
                },
            };
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            // `deck.agent.reset`: the next event carries the new epoch.
            if v.get("event").and_then(Value::as_str) != Some("deck.agent.event") {
                continue;
            }
            let data = &v["data"];
            let (Some(epoch), Some(seq)) = (data["epoch"].as_str(), data["seq"].as_u64()) else {
                continue;
            };
            return Recv::Event {
                epoch: epoch.to_string(),
                seq,
                msg: data["msg"].clone(),
            };
        }
    }
}

fn turns() -> Result<&'static Mutex<TurnJournal>, String> {
    static TURNS: OnceLock<Mutex<TurnJournal>> = OnceLock::new();
    if let Some(j) = TURNS.get() {
        return Ok(j);
    }
    // Opened on first use; a failed open is tried again next time.
    match TurnJournal::open(orch_dir().join("turns")) {
        Ok(j) => Ok(TURNS.get_or_init(|| Mutex::new(j))),
        Err(e) => TURNS.get().ok_or_else(|| e.to_string()),
    }
}

/// Orchestrated turns running now, by pane: (turn, its command channel).
type Active = HashMap<String, (String, mpsc::Sender<Command>)>;

fn active() -> std::sync::MutexGuard<'static, Active> {
    static ACTIVE: OnceLock<Mutex<Active>> = OnceLock::new();
    ACTIVE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

const DEFAULT_TURN_TIMEOUT: u64 = 3600;
const MAX_TURN_TIMEOUT: u64 = 6 * 3600;
const INTERRUPT_GRACE: Duration = Duration::from_secs(60);

fn new_turn_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    format!("turn-{ms}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn turn(params: &Value) -> Reply {
    let text_of = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let pane = text_of("pane_id").ok_or(("invalid_params", "pane_id is required".to_string()))?;
    let text = text_of("text")
        .filter(|t| !t.trim().is_empty())
        .ok_or(("invalid_params", "text is required".to_string()))?;
    let turn_id = text_of("turn").unwrap_or_else(new_turn_id);
    let expected = text_of("identity");
    let timeout = params
        .get("timeout_s")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TURN_TIMEOUT)
        .clamp(1, MAX_TURN_TIMEOUT);
    let journal = turns().map_err(|e| ("store_failed", e))?;
    // Bound to the account of the pane's last orchestrated turn unless the
    // caller names one: an account change between turns is refused.
    let expected = expected.or_else(|| {
        journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_identity(&pane)
    });
    // Reserve the pane first: the checks below take seconds, and two
    // callers must never both send.
    let (tx, rx) = mpsc::channel();
    {
        let mut running = active();
        if let Some((t, _)) = running.get(&pane) {
            return Err((
                "busy",
                format!("orchestrated turn {t} is running in pane {pane}"),
            ));
        }
        running.insert(pane.clone(), (turn_id.clone(), tx));
    }
    let release = |pane: &str, turn: &str| {
        let mut running = active();
        if running.get(pane).is_some_and(|(t, _)| t == turn) {
            running.remove(pane);
        }
    };
    let started = (|| {
        let transport = RegistryTransport::open(&pane).ok_or_else(|| {
            (
                "agent_not_found",
                format!("no headless agent in pane {pane}"),
            )
        })?;
        let mut session = ClaudeSession::new(transport);
        // Catch up with the buffered stream: status, capabilities, open
        // turns (bounded: a busy session is refused below anyway).
        let catch_up = Instant::now() + Duration::from_secs(2);
        while Instant::now() < catch_up && session.next_event(Duration::from_millis(50)).is_some() {
        }
        let (billing, _) = billing_for(&pane, expected).map_err(|e| ("agent_not_found", e))?;
        match runner::start(&mut session, journal, &pane, &turn_id, &text, &billing) {
            Ok(()) => Ok((session, billing)),
            Err(StartError::Journal(e)) => Err(("store_failed", e.to_string())),
            Err(StartError::Duplicate) => {
                Err(("invalid_params", format!("turn {turn_id} was already used")))
            }
            Err(StartError::Refused(AdapterError::BillingBlocked(reasons))) => {
                Err(("billing_blocked", reasons.join("; ")))
            }
            Err(StartError::Refused(AdapterError::Busy(e))) => Err(("busy", e)),
            Err(StartError::Refused(e)) => Err(("refused", e.to_string())),
        }
    })();
    let (mut session, billing) = match started {
        Ok(v) => v,
        Err(e) => {
            release(&pane, &turn_id);
            return Err(e);
        }
    };
    let (p, t) = (pane.clone(), turn_id.clone());
    let deadline = Instant::now() + Duration::from_secs(timeout);
    std::thread::spawn(move || {
        runner::follow(&mut session, journal, &t, deadline, INTERRUPT_GRACE, &rx);
        release(&p, &t);
    });
    Ok(json!({ "turn": turn_id, "billing": billing }))
}

fn cancel(pane: &str) -> Reply {
    let running = active();
    let (turn, tx) = running.get(pane).ok_or((
        "not_found",
        format!("no orchestrated turn runs in pane {pane}"),
    ))?;
    if let Some(task) = turn.strip_prefix(TASK_OWNER) {
        return Err((
            "busy",
            format!("task {task} runs in pane {pane}: cancel the task"),
        ));
    }
    tx.send(Command::Cancel)
        .map_err(|_| ("not_found", format!("turn {turn} has ended")))?;
    Ok(json!({ "ok": true, "turn": turn }))
}

fn journal_tail(limit: usize) -> Reply {
    let journal = turns().map_err(|e| ("store_failed", e))?;
    let j = journal.lock().unwrap_or_else(PoisonError::into_inner);
    let records = j.records();
    let from = records.len().saturating_sub(limit);
    Ok(json!({ "turns": records[from..] }))
}

type Reply = Result<Value, (&'static str, String)>;

/// How a task's reservation of a pane shows in [`active`].
const TASK_OWNER: &str = "task:";

/// The task engine's view of this server: the pane's existing host through
/// the registry, and the OR-01 billing verdict bound to the task's account.
struct ServerHost;

impl task::Host for ServerHost {
    type Session = ClaudeSession<RegistryTransport>;

    fn open(&self, pane: &str) -> Result<Self::Session, String> {
        RegistryTransport::open(pane)
            .map(ClaudeSession::new)
            .ok_or_else(|| format!("no connected headless agent in pane {pane}"))
    }

    fn billing(&self, pane: &str, identity: Option<&str>) -> Result<BillingState, String> {
        billing_for(pane, identity.map(str::to_string)).map(|(b, _)| b)
    }

    fn begin(&self, pane: &str, task: &str) -> Result<(), String> {
        let owner = format!("{TASK_OWNER}{task}");
        let mut running = active();
        match running.get(pane) {
            Some((t, _)) if *t != owner => {
                Err(format!("orchestrated turn {t} is running in pane {pane}"))
            }
            _ => {
                // Nothing listens: a task is cancelled through the engine.
                let (tx, _) = mpsc::channel();
                running.insert(pane.to_string(), (owner, tx));
                Ok(())
            }
        }
    }

    fn end(&self, pane: &str, task: &str) {
        let owner = format!("{TASK_OWNER}{task}");
        let mut running = active();
        if running.get(pane).is_some_and(|(t, _)| *t == owner) {
            running.remove(pane);
        }
    }
}

/// The task engine, opened on first use (by then the panes' hosts are
/// connected, so tasks a restart left mid-turn are checked against their
/// sessions) and reopened after a failed write halted it.
fn with_engine<T>(f: impl FnOnce(&Engine<ServerHost>) -> T) -> Result<T, (&'static str, String)> {
    static ENGINE: OnceLock<Mutex<Option<Engine<ServerHost>>>> = OnceLock::new();
    let mut guard = ENGINE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_some_and(|e| e.halted().is_some()) {
        if let Some(old) = guard.take() {
            old.shutdown();
        }
    }
    if guard.is_none() {
        let engine = Engine::open(orch_dir().join("tasks"), ServerHost)
            .map_err(|e| ("store_failed", e.to_string()))?;
        *guard = Some(engine);
    }
    // Not under the lock: a start checks billing and the session for
    // seconds, while a list must answer.
    let engine = guard.clone().expect("opened above");
    drop(guard);
    // Tasks whose session was not reachable yet are checked again.
    engine.reconcile_pending();
    Ok(f(&engine))
}

fn task_error(e: TaskError) -> (&'static str, String) {
    let code = match &e {
        TaskError::NotFound(_) => "not_found",
        TaskError::Conflict { .. } => "conflict",
        TaskError::InvalidState(_) => "invalid_state",
        TaskError::Busy(_) => "busy",
        TaskError::Invalid(_) => "invalid_params",
        TaskError::Halted(_) => "store_failed",
        TaskError::Session(_) => "agent_not_found",
    };
    (code, e.to_string())
}

fn task_call(method: &str, params: &Value) -> Reply {
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let need = |k: &'static str| text(k).ok_or(("invalid_params", format!("{k} is required")));
    let version = || {
        params
            .get("version")
            .and_then(Value::as_u64)
            .ok_or(("invalid_params", "version is required".to_string()))
    };
    let one = |r: Result<task::Task, TaskError>| -> Reply {
        r.map(|t| json!({ "task": t })).map_err(task_error)
    };
    match method {
        "create" => {
            let pane = need("pane_id")?;
            let goal = need("goal")?;
            let d = Limits::default();
            let secs = |k: &str, default_ms: u64| {
                params
                    .get(k)
                    .and_then(Value::as_u64)
                    .map(|s| s.saturating_mul(1000))
                    .unwrap_or(default_ms)
            };
            let limits = Limits {
                max_turns: params
                    .get("max_turns")
                    .and_then(Value::as_u64)
                    .map(|n| n.min(100) as u32)
                    .unwrap_or(d.max_turns),
                max_duration_ms: secs("max_duration_s", d.max_duration_ms).min(24 * 3600 * 1000),
                turn_timeout_ms: secs("turn_timeout_s", d.turn_timeout_ms)
                    .min(MAX_TURN_TIMEOUT * 1000),
            };
            with_engine(|e| one(e.create(&pane, text("workspace"), &goal, limits)))?
        }
        "start" => {
            let (id, v) = (need("task_id")?, version()?);
            with_engine(|e| one(e.start(&id, v)))?
        }
        "cancel" => {
            let (id, v) = (need("task_id")?, version()?);
            with_engine(|e| one(e.cancel(&id, v)))?
        }
        "recover" => {
            let (id, v) = (need("task_id")?, version()?);
            let action = match text("action").as_deref() {
                Some("retry") => Recovery::Retry,
                Some("abandon") => Recovery::Abandon,
                _ => return Err(("invalid_params", "action is retry or abandon".into())),
            };
            with_engine(|e| one(e.recover(&id, v, action)))?
        }
        "review" => {
            let (id, v) = (need("task_id")?, version()?);
            let accepted = params
                .get("accepted")
                .and_then(Value::as_bool)
                .ok_or(("invalid_params", "accepted is required".to_string()))?;
            with_engine(|e| one(e.review(&id, v, accepted)))?
        }
        "get" => {
            let id = need("task_id")?;
            with_engine(|e| one(e.get(&id)))?
        }
        "list" => {
            let pane = text("pane_id");
            with_engine(|e| {
                let tasks: Vec<_> = e
                    .list()
                    .into_iter()
                    .filter(|t| pane.as_ref().is_none_or(|p| *p == t.spec.pane))
                    .collect();
                json!({ "tasks": tasks, "halted": e.halted() })
            })
        }
        other => Err((
            "unknown_method",
            format!("unknown method {PREFIX}task.{other}"),
        )),
    }
}

/// The reply line for a `deck.orch.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let result: Reply = match method {
        "billing" => match text("pane_id") {
            None => Err(("invalid_params", "pane_id is required".into())),
            Some(pane) => billing_for(&pane, None)
                .map(|(b, caps)| json!({ "billing": b, "capabilities": caps_json(&caps) }))
                .map_err(|e| ("agent_not_found", e)),
        },
        m if m.starts_with("task.") => task_call(&m["task.".len()..], &params),
        "turn" => turn(&params),
        "cancel" => match text("pane_id") {
            None => Err(("invalid_params", "pane_id is required".into())),
            Some(pane) => cancel(&pane),
        },
        "turns" => journal_tail(
            params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 1000) as usize,
        ),
        "clear_limit" => match text("identity") {
            Some(identity) if identity.starts_with("acct-") => clear_limit(&identity)
                .map(|_| json!({ "ok": true }))
                .map_err(|e| ("store_failed", e)),
            _ => Err(("invalid_params", "identity (acct-…) is required".into())),
        },
        "confirm_credits_off" => match text("identity") {
            Some(identity) if identity.starts_with("acct-") => {
                let off = params.get("off").and_then(Value::as_bool).unwrap_or(true);
                set_credits_off(&identity, off)
                    .map(|_| json!({ "ok": true }))
                    .map_err(|e| ("store_failed", e))
            }
            _ => Err(("invalid_params", "identity (acct-…) is required".into())),
        },
        other => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    };
    Some(
        match result {
            Ok(r) => json!({ "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}
