//! `deck.agent.*`: headless Claude Code sessions for Netrunner Deck's chat.
//!
//! A pane that runs `deck-server agent` (the host, see
//! `src/deck_server/agent_host.rs`) has Claude Code running without a
//! terminal, on the stream-json control protocol. The host keeps two
//! connections to this server, one per direction, and every Deck that shows
//! the pane talks to it through the methods below. The registry here is a
//! relay with a replay buffer; the event stream itself is the host's.
//!
//! Like `deck.transcript.*` these are answered on the API thread before the
//! typed request is parsed, so Herdr's method set and schema stay as they
//! are.
//!
//! Host side (only `deck-server agent` uses these):
//!
//! * `deck.agent.host {pane_id, epoch, sent_seq}`: after the reply the host
//!   only writes, one `{"seq":N,"msg":{..}}` per event, first those it still
//!   has; `sent_seq` is the last one it had sent to any server before.
//! * `deck.agent.inbox {pane_id, epoch}`: after the reply the server only
//!   writes, one operation per line (see `deck_agent::Op`).
//!
//! Client side:
//!
//! * `deck.agent.subscribe {pane_id, epoch?, after_seq?}`: reply
//!   `{pane_id, epoch, connected, status, session_id}`, then the buffered
//!   events (only those after `after_seq` when `epoch` is the current one),
//!   then live ones, as `{"event":"deck.agent.event","data":{pane_id, epoch,
//!   seq, msg}}`. A new host in the pane is announced with
//!   `deck.agent.reset {pane_id, epoch}`. The client sends nothing more.
//!   A pane with no host yet can be subscribed to; its events come when
//!   the host connects.
//! * `deck.agent.send {pane_id, text, images?: [{media_type, data}]}`,
//!   `deck.agent.respond {pane_id, request_id, response}`,
//!   `deck.agent.interrupt {pane_id}`,
//!   `deck.agent.set {pane_id, model?, permission_mode?}`,
//!   `deck.agent.resume {pane_id, session_id}` (open that conversation in
//!   the pane instead: archive restore),
//!   `deck.agent.rewind {pane_id, at, text, images?}` (edit a sent message:
//!   `claude` starts again on the conversation cut back to message `at`,
//!   then gets `text`; idle only, interrupt first),
//!   `deck.agent.restart {pane_id}` (start `claude` again once idle) → `{queued}`
//!   (`queued: true` = the host is not connected yet; sent when it is).
//!   `respond` to a request that is no longer open is `already_answered`.
//! * `deck.agent.attach {upload, name, offset, data}` → `{path, size}`:
//!   one chunk (base64 `data`) of a file the user attached in the chat,
//!   written at `offset` under this machine's attachments folder
//!   (`deck_agent::attach`); Deck names the returned path in the message.
//! * `deck.agent.list` → `{agents: [{pane_id, epoch, connected, status,
//!   session_id, model, permission_mode, open_requests, started_by,
//!   last_activity_ms, meter}]}`; `started_by` is the pane whose agent
//!   opened this one (`deck-server work start`), `meter` its context, last
//!   turn and plan use (`deck_agent::Meter`).
//! * `deck.agent.result {pane_id, turn?, caller?}` → `{pane_id, session_id,
//!   status, text, turn}`: the last finished turn's reply, or turn `turn`'s
//!   (kept for workers; `deck-server work result ID --turn N`).
//!
//! Orchestrators (ADR 0011, `api/orchestra.rs`):
//!
//! * `deck.agent.main {pane_id, on}` → `{pane_id, main}`: flags the chat
//!   MAIN (or not); its `claude` starts again once idle, with or without
//!   the MAIN paragraph. `list` says `main`, `depth`, `paused_workers` and
//!   `failed` (the last finished turn ended on an error; cleared when a new
//!   turn starts), and `orchestra: true` at its top.
//! * `deck.agent.admit {parent?}` → `{depth, working, limits}` or an error
//!   (`depth_limit`, `worker_limit`): asked by `work start` before it opens
//!   anything; a yes holds a slot until the new session connects.
//! * `deck.agent.adopt {pane_id, owner}`: that session is `owner`'s worker
//!   (a worktree's pane, which `work start` did not open itself).
//! * `run` in both, instead of `parent` and `owner`: the token of a bot's run
//!   (`DECK_CONSTRUCT_RUN`, ADR 0016). The session is that bot's; `list` says
//!   so in `started_by_bot: {bot, version, task, run}`, and `started_by` stays
//!   empty, as no chat is told of it. A run that is over: `run_ended`.
//! * `deck.agent.seen {owner, workers, closing?}`: the owner read these
//!   workers itself (`work wait`, `work close`): no signal for that.
//! * `deck.agent.limits {cycles?, depth?, workers?}` → the limits (set
//!   when a value is given).
//! * `deck.agent.journal {owner?}` → `{events, file}`.
//!
//! Worker reports (ADR 0012, `api/agent/runs.rs`): an event an owner was
//! told of leads to the conversation it came from, whatever pane that has.
//!
//! * `deck.agent.reports {events, owner_session?}` → `{reports: {EVENT:
//!   {run, title, state, restorable, pane_id, status, turn, type, text, at,
//!   replies}}}`; an event whose conversation is not known is left out.
//!   With `owner_session` also what that conversation handed on (`work
//!   start`, `work send`): events of type `handed`, without turn or text.
//! * `deck.agent.reply {event, text, images?, quote?, reply_id?}`: the
//!   user's answer to that report, to that conversation only.
//! * `deck.agent.run_close {event, stop?}` → `{state}`: closes that one
//!   session; `state: "working"` = nothing done, ask for `stop: true`.
//! * `deck.agent.run_restore {event, owner?}` → `{pane_id, existing}`.
//! * `deck.agent.title {pane_id, title}`: the task's name, given once by
//!   `work start`.
//! * `deck.agent.titles {owner}`: names of its open runs.
//!
//! A worker (a session `work start` opened) is watched for its owner: each
//! time it stops (a turn ended, it waits for the user, it was closed) one
//! event goes into the journal, and the owner gets one line about it as a
//! message once it is idle. That line is the server's own: it does not
//! pass `deck.agent.send`, so it does not count as the user writing
//! (retries, ICE lock and cycle counters stay as they are).
//!
//! `deck.agent.send` with `from: "agent"` and `sender` (the calling pane):
//! a message to another chat's worker is labelled with its sender; an
//! owner's message to its own worker counts as an automatic round and is
//! refused (`cycle_limit`) after too many without the user.
//!
//! A turn the plan's limit cut is remembered; after an automatic account
//! switch (`api/accounts.rs`) it gets one "continue" once its `claude`
//! runs on the new login. A turn that ended on a passing API or network
//! failure gets "continue" after a pause (30 s, 60 s, 90 s; at most three
//! in a row) while the session stays idle and nobody writes to it.
//!
//! `deck.agent.send` from Deck lifts the session's ICE lock
//! (`api/guard.rs`); `work send` marks itself `from: "agent"` and does not.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_agent::orchestra::{Kind, Verdict};
use deck_agent::refusal::Login;
use deck_agent::{Backlog, Op, Tracker};
use serde_json::{json, Value};

use crate::ipc::{
    is_connection_closed_error, local_stream_peer_closed, poll_local_stream_read_count,
    set_local_stream_polling, LocalStream, LocalStreamReadCount,
};

mod runs;

pub(crate) use runs::renamed;

const PREFIX: &str = "deck.agent.";
const POLL: Duration = Duration::from_millis(100);
/// Operations held for a host that is not connected yet.
const MAX_QUEUED: usize = 32;
/// Longest event line a host may send.
const MAX_EVENT_LINE: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Agent {
    epoch: String,
    backlog: Backlog,
    tracker: Tracker,
    last_seq: Option<u64>,
    host_connected: bool,
    inbox: Option<(u64, mpsc::Sender<String>)>,
    queued: VecDeque<String>,
    subscribers: Vec<mpsc::Sender<String>>,
    /// Requests a client answered whose close has not come back from the
    /// host yet: a second answer is refused at once.
    answered: HashSet<String>,
    /// The pane whose agent started this one (`work start`).
    started_by: Option<String>,
    /// When the last event came (unix ms).
    last_activity_ms: u64,
    /// After an account switch: send "continue" when `claude` runs again.
    continue_pending: bool,
    /// The account its `claude` runs on, for the limits it reports.
    login: Login,
    /// "continue"s sent in a row after turns that ended on an API or
    /// network failure; a turn that ends well or a message from the user
    /// starts the count again.
    api_retries: u32,
    /// Which scheduled retry is still wanted (a newer one or a user's
    /// message makes the older one moot).
    retry_token: u64,
    /// A "continue" after an API failure is on its way.
    retry_scheduled: bool,
    /// The host runs this server's build (it knows every operation).
    host_current: bool,
    /// When the host's event connection last came up (unix ms): it replays
    /// its buffer first, so nothing is concluded from the state right then.
    linked_ms: u64,
    /// The reply of its last good turn, until it is clear whether that is
    /// the result of the whole work (`orchestra::verdict`).
    held: Option<Held>,
    /// What its owner sent while it worked on something of the user's own:
    /// until it takes that in, a turn's end is not the owner's.
    not_yet: Option<String>,
}

struct Held {
    id: String,
    turn: u64,
    text: Option<String>,
    ended_ms: u64,
}

impl Agent {
    /// A different host process took the pane: start its stream afresh.
    fn adopt(&mut self, pane_id: &str, epoch: &str) {
        if self.epoch == epoch {
            return;
        }
        self.epoch = epoch.to_string();
        self.backlog = Backlog::default();
        self.tracker = Tracker::default();
        self.last_seq = None;
        self.held = None;
        self.not_yet = None;
        self.login = Login::default();
        self.answered.clear();
        let reset =
            json!({ "event": "deck.agent.reset", "data": { "pane_id": pane_id, "epoch": epoch } })
                .to_string();
        self.broadcast(&reset);
    }

    fn broadcast(&mut self, line: &str) {
        self.subscribers
            .retain(|tx| tx.send(line.to_string()).is_ok());
    }

    /// A signal about its workers can go to it now: it is there, idle,
    /// asks nothing, and no automatic continue is under way.
    fn takes_signal(&self, now_ms: u64) -> bool {
        !self.epoch.is_empty()
            && self.host_connected
            && self.inbox.is_some()
            && now_ms.saturating_sub(self.linked_ms) >= SETTLE_MS
            && self.tracker.status() == deck_agent::Status::Idle
            && self.tracker.open_requests().is_empty()
            && !self.continue_pending
            && !self.retry_scheduled
            && !self.tracker.meter.limit_hit
    }

    /// Its built-in subagents at work; none once they were silent too long.
    fn helpers(&self, now_ms: u64) -> usize {
        let silent = now_ms.saturating_sub(self.last_activity_ms);
        if silent < deck_agent::orchestra::SILENT_MS {
            self.tracker.helpers()
        } else {
            0
        }
    }

    fn summary(&self, pane_id: &str) -> Value {
        let store = crate::api::orchestra::store();
        let (info, by_bot) = (store.info(pane_id), store.started_by_bot(pane_id));
        drop(store);
        let owner = self.started_by.as_deref();
        json!({
            "pane_id": pane_id,
            "epoch": self.epoch,
            "connected": self.host_connected,
            "status": self.tracker.status().as_str(),
            "session_id": self.tracker.session_id,
            "model": self.tracker.model,
            "permission_mode": self.tracker.permission_mode,
            "open_requests": self.tracker.open_requests(),
            // A pane, for whoever shows it beside the chat that started it.
            "started_by": owner.filter(|o| !deck_agent::orchestra::is_bot(o)),
            "started_by_bot": by_bot.map(|b| b.to_json()),
            "helpers": self.helpers(now_ms()),
            "main": info.main,
            "depth": info.depth,
            "paused_workers": info.paused_workers,
            "failed": self.tracker.meter.turn_failed,
            "last_activity_ms": self.last_activity_ms,
            "meter": self.tracker.meter.to_json(self.tracker.model.as_deref()),
        })
    }
}

fn registry() -> std::sync::MutexGuard<'static, HashMap<String, Agent>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Agent>>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The conversations open here.
pub(crate) fn sessions() -> HashSet<String> {
    registry()
        .values()
        .filter_map(|a| a.tracker.session_id.clone())
        .collect()
}

/// The open chats that no bot opened, by pane, with their conversation.
pub(crate) fn chats_of_people() -> Vec<(String, Option<String>)> {
    let all: Vec<_> = registry()
        .iter()
        .map(|(pane, a)| (pane.clone(), a.tracker.session_id.clone()))
        .collect();
    // The store is asked without the registry's lock.
    let store = crate::api::orchestra::store();
    let mut all: Vec<_> = (all.into_iter())
        .filter(|(pane, _)| store.bot_of(pane).is_none())
        .collect();
    all.sort();
    all
}

/// The chats whose conversation is in `loops` (`deck.construct.list`).
pub(crate) fn looping(loops: &std::collections::BTreeMap<String, Value>) -> Vec<Value> {
    registry()
        .iter()
        .filter_map(|(pane, a)| {
            let id = a.tracker.session_id.as_ref()?;
            let found = loops.get(id)?;
            Some(json!({
                "pane_id": pane,
                "session_id": id,
                "status": a.tracker.status().as_str(),
                "connected": a.host_connected,
                "failed": a.tracker.meter.turn_failed,
                "jobs": found["jobs"],
                "last_ms": found["last_ms"],
            }))
        })
        .collect()
}

fn event_line(pane_id: &str, epoch: &str, seq: u64, msg: &str) -> String {
    format!(
        r#"{{"event":"deck.agent.event","data":{{"pane_id":{},"epoch":{},"seq":{seq},"msg":{msg}}}}}"#,
        Value::from(pane_id),
        Value::from(epoch),
    )
}

type Reply = Result<Value, (&'static str, String)>;

fn reply_line(id: &str, result: Reply) -> String {
    match result {
        Ok(result) => json!({ "id": id, "result": result }),
        Err((code, message)) => json!({ "id": id, "error": { "code": code, "message": message } }),
    }
    .to_string()
}

fn write_line(stream: &mut LocalStream, line: &str) -> io::Result<()> {
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

/// Handles a `deck.agent.*` connection; `None` for any other request line.
pub(crate) fn handle(
    line: &str,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> Option<io::Result<()>> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request
        .get("method")?
        .as_str()?
        .strip_prefix(PREFIX)?
        .to_string();
    let id = request
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let pane_id = params
        .get("pane_id")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .map(str::to_string);
    let epoch = params
        .get("epoch")
        .and_then(Value::as_str)
        .map(str::to_string);
    let missing = |what: &str| Err(("invalid_params", format!("{what} is required")));

    let result = match (method.as_str(), pane_id) {
        ("list", _) => Ok(list()),
        ("result", Some(pane)) => last_result(&pane, &params),
        ("main", Some(pane)) => set_main(&pane, &params),
        ("admit", _) => admit(&params),
        ("adopt", Some(pane)) => adopt(&pane, &params),
        ("seen", _) => seen(&params),
        ("limits", _) => limits(&params),
        ("journal", _) => {
            Ok(crate::api::orchestra::store().journal(params.get("owner").and_then(Value::as_str)))
        }
        ("reports", _) => runs::reports(&params),
        ("reply", _) => runs::reply(&params),
        ("run_close", _) => runs::close(&params),
        ("run_restore", _) => runs::restore(&params),
        ("title", Some(pane)) => runs::title(&pane, &params),
        ("titles", _) => runs::titles(&params),
        ("attach", _) => attach(&params),
        ("host" | "inbox", Some(pane))
            if epoch.as_deref().is_some_and(|e| superseded(&pane, e)) =>
        {
            Err((SUPERSEDED, "a newer host runs this pane".into()))
        }
        ("host", Some(pane)) => match epoch {
            Some(epoch) => {
                let started_by = params
                    .get("started_by")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let sent = params.get("sent_seq").and_then(Value::as_u64);
                let link = (started_by, sent.unwrap_or(0));
                return Some(host(&id, &pane, &epoch, link, stream, running));
            }
            None => missing("epoch"),
        },
        ("inbox", Some(pane)) => match epoch {
            Some(epoch) => {
                // A host built before this server's last update (or one too
                // old to say) replaces itself with the current binary.
                let current =
                    params.get("build").and_then(Value::as_str) == Some(deck_agent::build_id());
                return Some(inbox(&id, &pane, &epoch, !current, stream, running));
            }
            None => missing("epoch"),
        },
        ("subscribe", Some(pane)) => {
            let after = params.get("after_seq").and_then(Value::as_u64);
            return Some(subscribe(
                &id,
                &pane,
                epoch.as_deref(),
                after,
                stream,
                running,
            ));
        }
        (
            "send" | "respond" | "interrupt" | "set" | "resume" | "rewind" | "restart",
            Some(pane),
        ) => operation(&method, &pane, &params),
        (
            "host" | "inbox" | "subscribe" | "send" | "respond" | "interrupt" | "set" | "resume"
            | "rewind" | "restart" | "result" | "main" | "adopt" | "title",
            None,
        ) => missing("pane_id"),
        (other, _) => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    };
    let line = reply_line(&id, result);
    Some(match write_line(stream, &line) {
        Err(err) if is_connection_closed_error(&err) => Ok(()),
        other => other,
    })
}

fn attach(params: &Value) -> Reply {
    use base64::Engine as _;
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    let upload = text("upload").ok_or(("invalid_params", "upload is required".to_string()))?;
    let name = text("name").ok_or(("invalid_params", "name is required".to_string()))?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text("data").unwrap_or_default())
        .map_err(|e| ("invalid_params", format!("data is not base64: {e}")))?;
    let root = deck_agent::attach::ensure_dir()
        .map_err(|e| ("attach_failed", format!("attachments folder: {e}")))?;
    let path = deck_agent::attach::write_chunk(&root, upload, name, offset, &bytes)
        .map_err(|e| ("attach_failed", e))?;
    Ok(json!({ "path": path.to_string_lossy(), "size": offset + bytes.len() as u64 }))
}

fn list() -> Value {
    let agents: Vec<Value> = registry()
        .iter()
        .filter(|(_, a)| !a.epoch.is_empty())
        .map(|(pane, a)| a.summary(pane))
        .collect();
    // `orchestra`: this server knows orchestrators (MAIN, `started_by`,
    // `failed`), even with no chat open yet.
    json!({ "agents": agents, "orchestra": true })
}

/// Panes were closed (their processes are ended by now): drops the agents
/// of those no longer open, with their ICE locks.
pub(crate) fn forget_closed(is_open: impl Fn(&str) -> bool) {
    let mut reg = registry();
    reg.retain(|pane, agent| {
        // No epoch: only subscribed to, its host has yet to connect.
        let keep = agent.epoch.is_empty() || is_open(pane);
        if !keep {
            crate::api::guard::unlock(pane);
            crate::api::orchestra::store().pane_closed(
                pane,
                &agent.epoch,
                agent.tracker.session_id.as_deref(),
            );
        }
        keep
    });
    pump_signals(&mut reg);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

fn last_result(pane_id: &str, params: &Value) -> Reply {
    let turn = params.get("turn").and_then(Value::as_u64);
    let caller = params.get("caller").and_then(Value::as_str);
    let reg = registry();
    let agent = reg.get(pane_id).filter(|a| !a.epoch.is_empty());
    // A kept turn can be read after the worker's tab was closed.
    if let Some(turn) = turn {
        let kept = crate::api::orchestra::store()
            .result_of(pane_id, turn)
            .ok_or((
                "turn_not_found",
                format!(
                    "no result kept for turn {turn} of {pane_id} (turns are kept for sessions \
`deck-server work start` opened, from their first)"
                ),
            ))?;
        return Ok(json!({
            "pane_id": pane_id,
            "session_id": agent.and_then(|a| a.tracker.session_id.clone()),
            "status": agent.map(|a| a.tracker.status().as_str()),
            "text": kept.text,
            "turn": turn,
            "failed": kept.failed,
        }));
    }
    let agent = agent.ok_or((
        "agent_not_found",
        format!("no headless agent in pane {pane_id}"),
    ))?;
    // The owner read it: no signal for what it has just seen.
    if let Some(owner) = caller.filter(|c| agent.started_by.as_deref() == Some(*c)) {
        if agent.tracker.status() == deck_agent::Status::Idle {
            crate::api::orchestra::store().seen(owner, &[pane_id.to_string()], false);
        }
    }
    let session = agent.tracker.session_id.clone();
    let mut text = agent.tracker.meter.last_result.clone();
    let (status, turn) = (agent.tracker.status().as_str(), agent.tracker.meter.turns);
    drop(reg);
    // A host that started again (a server update) has seen no turn end yet;
    // the conversation on disk has.
    if text.is_none() {
        text = session
            .as_deref()
            .and_then(crate::api::transcript::last_reply);
    }
    Ok(json!({
        "pane_id": pane_id,
        "session_id": session,
        "status": status,
        "text": text,
        "turn": turn,
    }))
}

/// `deck.agent.main`: flags the chat MAIN or not. Its `claude` reads the
/// flag when it starts, so it is started again (once idle).
fn set_main(pane_id: &str, params: &Value) -> Reply {
    let on = params.get("on").and_then(Value::as_bool).ok_or((
        "invalid_params",
        "on (true or false) is required".to_string(),
    ))?;
    let mut reg = registry();
    let agent = reg
        .get_mut(pane_id)
        .filter(|a| !a.epoch.is_empty())
        .ok_or((
            "agent_not_found",
            format!("no headless agent in pane {pane_id}"),
        ))?;
    if crate::api::orchestra::store().set_main(pane_id, on) {
        deliver(agent, Op::Restart.to_line());
    }
    Ok(json!({ "pane_id": pane_id, "main": on }))
}

/// Workers that work now: what the `workers` limit counts.
fn working_workers(reg: &HashMap<String, Agent>) -> usize {
    reg.values()
        .filter(|a| {
            !a.epoch.is_empty()
                && a.started_by.is_some()
                && a.tracker.status() != deck_agent::Status::Idle
        })
        .count()
        // A bot's call of Claude takes a worker's slot while it runs.
        + crate::api::construct::asking()
}

/// Can one more worker, or a bot's call of Claude, start working beside those
/// that work and the `starting` ones on their way?
pub(crate) fn worker_slot(starting: usize) -> Result<(), String> {
    let working = working_workers(&registry()) + starting;
    // The engine asks, under its lock, and looks at the node's load itself.
    crate::api::orchestra::store()
        .slot_free(working, || None)
        .map_err(|(_, why)| why)
}

/// The bot's run a request speaks for (`run`, its token). Asks the engine, so
/// never with the registry held: the engine asks the registry under its lock.
fn bot_run(
    params: &Value,
) -> Result<Option<deck_agent::orchestra::BotRun>, (&'static str, String)> {
    let Some(token) = params.get("run").and_then(Value::as_str) else {
        return Ok(None);
    };
    let run = crate::api::construct::run_of(token).ok_or((
        "run_ended",
        "the bot's run this session belongs to is over".to_string(),
    ))?;
    Ok(Some(deck_agent::orchestra::BotRun {
        bot: run.bot,
        version: run.version,
        task: run.task,
        run: run.run,
    }))
}

/// The sessions that work for a bot and are not over: not up yet, working,
/// waiting for the user, or idle with a result still to come.
pub(crate) fn children_of(bot: &str) -> Vec<deck_constructs::Child> {
    /// So long after its start a server still waits for the hosts of before.
    const RETURN_WITHIN: Duration = Duration::from_secs(300);
    static UP: OnceLock<std::time::Instant> = OnceLock::new();
    let returning = UP.get_or_init(std::time::Instant::now).elapsed() < RETURN_WITHIN;
    let reg = registry();
    let sessions = crate::api::orchestra::store().sessions_of(bot);
    sessions
        .into_iter()
        .filter_map(|(pane, by, owes)| {
            let state = match reg.get(&pane).filter(|a| !a.epoch.is_empty()) {
                // Its host comes back within moments, or its pane is gone.
                None if returning => "away",
                None => return None,
                Some(a) if !a.host_connected => "away",
                Some(a) => match a.tracker.status() {
                    deck_agent::Status::Blocked => "blocked",
                    deck_agent::Status::Working => "working",
                    deck_agent::Status::Idle => {
                        let more = a.held.is_some()
                            || a.retry_scheduled
                            || a.continue_pending
                            || a.helpers(now_ms()) > 0;
                        // `owes`: its result has not been seen to be the last
                        // word. A turn that failed for good is one, too.
                        if !more && (!owes || a.tracker.meter.turn_failed) {
                            return None;
                        }
                        "working"
                    }
                },
            };
            Some(deck_constructs::Child {
                pane,
                task: by.task,
                run: by.run,
                state: state.into(),
            })
        })
        .collect()
}

/// Every session a bot opened that still has its pane, with its last words.
/// Where it works and what is not committed there is not known here.
pub(crate) fn sessions_of_bot(bot: &str) -> Vec<deck_constructs::Session> {
    let reg = registry();
    let store = crate::api::orchestra::store();
    store
        .sessions_of(bot)
        .into_iter()
        .filter_map(|(pane, by, _)| {
            let agent = reg.get(&pane)?;
            Some(deck_constructs::Session {
                session: agent.tracker.session_id.clone(),
                result: agent.tracker.meter.last_result.clone(),
                task: by.task,
                run: by.run,
                pane,
                ..Default::default()
            })
        })
        .collect()
}

fn admit(params: &Value) -> Reply {
    let by = bot_run(params)?.map(|b| deck_agent::orchestra::bot_owner(&b.bot));
    let parent = params.get("parent").and_then(Value::as_str);
    let parent = by.as_deref().or(parent).filter(|p| !p.is_empty());
    let reg = registry();
    if params.get("release").and_then(Value::as_bool) == Some(true) {
        crate::api::orchestra::store().release(parent);
        return Ok(json!({}));
    }
    crate::api::orchestra::store().admit(
        parent,
        working_workers(&reg),
        crate::api::construct::overload,
    )
}

/// `deck.agent.adopt {pane_id, owner}`: that pane's session is `owner`'s
/// worker (said by `work start` for a pane it did not open itself with the
/// owner in its environment: a worktree's).
fn adopt(pane_id: &str, params: &Value) -> Reply {
    if let Some(by) = bot_run(params)? {
        let mut reg = registry();
        let owner = crate::api::orchestra::store().adopt_bot(pane_id, by.clone());
        if let Some(agent) = reg.get_mut(pane_id) {
            agent.started_by = Some(owner);
        }
        return Ok(json!({ "pane_id": pane_id, "started_by_bot": by.to_json() }));
    }
    let owner = params
        .get("owner")
        .and_then(Value::as_str)
        .filter(|o| !o.is_empty() && *o != pane_id)
        .ok_or(("invalid_params", "owner is required".to_string()))?;
    let mut reg = registry();
    let owner = crate::api::orchestra::store().adopt_owner(pane_id, Some(owner));
    if let Some(agent) = reg.get_mut(pane_id) {
        agent.started_by = owner.clone();
    }
    Ok(json!({ "pane_id": pane_id, "started_by": owner }))
}

fn seen(params: &Value) -> Reply {
    let owner = params
        .get("owner")
        .and_then(Value::as_str)
        .ok_or(("invalid_params", "owner is required".to_string()))?;
    let workers: Vec<String> = params
        .get("workers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let closing = params.get("closing").and_then(Value::as_bool) == Some(true);
    let _reg = registry();
    crate::api::orchestra::store().seen(owner, &workers, closing);
    Ok(json!({}))
}

fn limits(params: &Value) -> Reply {
    let sets = ["cycles", "depth", "workers"]
        .iter()
        .any(|k| params.get(k).is_some());
    if sets {
        crate::api::orchestra::store()
            .set_limits(params)
            .map_err(|e| ("limits_failed", e))?;
    }
    Ok(crate::api::orchestra::store().limits_json())
}

/// After a host's event connection comes up it replays what it had: wait
/// this long before a signal is (re)sent to it, so an ACK in the replay is
/// seen first.
const SETTLE_MS: u64 = 5_000;
/// How often waiting signals are looked at when nothing else happens
/// (resend after a lost one, an owner that became free without an event).
const SIGNAL_TICK: Duration = Duration::from_secs(10);

/// Hands every waiting signal to its owner, if that owner can take one now.
/// One line per owner, whatever number of events waits for it.
fn pump_signals(reg: &mut HashMap<String, Agent>) {
    let now = now_ms();
    // (Each call takes the store's lock for itself: never held over the loop.)
    let due = crate::api::orchestra::store().owners_due();
    for owner in due {
        let Some(agent) = reg.get_mut(&owner) else {
            continue;
        };
        if !agent.takes_signal(now) {
            continue;
        }
        // Sent before and never echoed: if its conversation has the line
        // all the same (the echo was lost with a restart), that is the ACK.
        let again = crate::api::orchestra::store().due_again(&owner);
        if let (false, Some(session)) = (again.is_empty(), agent.tracker.session_id.as_deref()) {
            let marks: Vec<String> = again.iter().map(|(mark, _)| mark.clone()).collect();
            let held = crate::api::transcript::holds(session, &marks);
            let ids: Vec<String> = again
                .into_iter()
                .filter(|(mark, _)| held.contains(mark))
                .map(|(_, id)| id)
                .collect();
            if !ids.is_empty() {
                crate::api::orchestra::store().owner_echo(&owner, &ids);
            }
        }
        let Some(text) = crate::api::orchestra::store().take_signal(&owner) else {
            continue;
        };
        if let Ok(op) = Op::from_request("send", &json!({ "text": text })) {
            deliver(agent, op.to_line());
        }
    }
    // An owner that took events in and is idle without having finished a
    // turn since (it or the server was restarted in between): one line
    // makes it go on with them.
    let unfinished = crate::api::orchestra::store().owners_to_resume();
    for owner in unfinished {
        let Some(agent) = reg.get_mut(&owner) else {
            continue;
        };
        if !agent.takes_signal(now) {
            continue;
        }
        crate::api::orchestra::store().resumed(&owner);
        let text = deck_agent::orchestra::resume_text();
        if let Ok(op) = Op::from_request("send", &json!({ "text": text })) {
            deliver(agent, op.to_line());
        }
    }
}

/// Starts the background look at waiting signals and the daily cleanup,
/// once per server.
fn start_signal_ticker() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            crate::api::orchestra::store().cleanup(true);
            loop {
                std::thread::sleep(SIGNAL_TICK);
                {
                    let mut reg = registry();
                    release_results(&mut reg);
                    pump_signals(&mut reg);
                }
                crate::api::orchestra::store().cleanup(false);
            }
        });
    });
}

/// What a worker's event means for its owner: recorded in the journal,
/// with the turn's reply kept for `work result --turn`. A turn that ended
/// well is held until [`release_results`] sees that the work is done.
fn note_worker(
    pane_id: &str,
    agent: &mut Agent,
    seq: u64,
    msg: &Value,
    changed: Option<deck_agent::Status>,
) {
    if agent.started_by.is_none() {
        return;
    }
    let meter = &agent.tracker.meter;
    // The turn's number comes from the results kept on disk, not from this
    // run's meter: that one starts again at every server restart.
    let ended = (msg.get("type").and_then(Value::as_str) == Some("result")).then(|| {
        crate::api::orchestra::store().keep_result(
            pane_id,
            &format!("{}/{seq}", agent.epoch),
            msg.get("result").and_then(Value::as_str),
            msg.get("is_error").and_then(Value::as_bool) == Some(true),
        )
    });
    let will_retry = meter.api_failed && agent.api_retries < MAX_API_RETRIES;
    if ended.is_some() {
        agent.held = None;
    }
    // Not asked for by its owner: the user reads it in the worker's chat.
    if !crate::api::orchestra::store().owes(pane_id) {
        return;
    }
    if agent.not_yet.is_some() {
        if ended.is_some() {
            agent.not_yet = None;
        }
        return;
    }
    if let Some((kind, _)) = deck_agent::orchestra::transition(msg, changed, meter, will_retry) {
        let turn = ended.unwrap_or_else(|| crate::api::orchestra::store().next_turn(pane_id));
        let id = deck_agent::orchestra::event_id(pane_id, &agent.epoch, seq);
        let text = msg.get("result").and_then(Value::as_str);
        if kind == Kind::Completed {
            // Replayed, and told before the server restarted: what is owed
            // now is the result of something newer.
            if crate::api::orchestra::store()
                .reports
                .session_of(&id)
                .is_some()
            {
                return;
            }
            agent.held = Some(Held {
                id,
                turn,
                text: text.map(str::to_string),
                ended_ms: now_ms(),
            });
        } else {
            tell_owner(pane_id, agent, id, turn, kind, text);
        }
    }
}

/// Records a worker's event for its owner.
fn tell_owner(pane_id: &str, agent: &Agent, id: String, turn: u64, kind: Kind, text: Option<&str>) {
    let Some(owner) = agent.started_by.as_deref() else {
        return;
    };
    // Whoever's worker it is, down from a bot's run: its end is a step there.
    if matches!(kind, Kind::Completed | Kind::Failed) {
        // Its own statement: in the `if let` the store would stay locked.
        let by = crate::api::orchestra::store().bot_of(pane_id);
        if let Some(by) = by {
            let session = agent.tracker.session_id.as_deref();
            let title = session
                .and_then(|s| Some(crate::api::orchestra::store().reports.run(s)?.title.clone()));
            crate::api::construct::worker_ended(deck_constructs::WorkerEnd {
                by: crate::api::construct::run_ref(by),
                event: id.clone(),
                pane: pane_id.to_string(),
                title: title.unwrap_or_default(),
                failed: kind == Kind::Failed,
                text: text.unwrap_or_default().to_string(),
            });
        }
    }
    // A bot reads no signals: it looks itself, or its end does (`children_of`).
    if deck_agent::orchestra::is_bot(owner) {
        return;
    }
    // First whose words they are, then the signal that names the event.
    if let Some(session) = agent.tracker.session_id.as_deref() {
        let seen = deck_agent::reports::Seen {
            session,
            pane: pane_id,
            owner: Some(owner),
        };
        crate::api::orchestra::store().note_report(&seen, &id, turn, kind, text);
    }
    crate::api::orchestra::store().worker_event(pane_id, owner, id, turn, kind);
}

/// Tells the owners the results that are final by now: one per task, not
/// one per turn. A worker whose subagents or own sessions still work goes
/// on by itself when they are done, and its next reply takes the place of
/// the held one.
fn release_results(reg: &mut HashMap<String, Agent>) {
    let now = now_ms();
    let held: Vec<String> = reg
        .iter()
        // A host that just connected replays what it had: a result in there
        // may be an old one, with the work that followed still to come.
        .filter(|(_, a)| a.held.is_some() && now.saturating_sub(a.linked_ms) >= SETTLE_MS)
        .map(|(pane, _)| pane.clone())
        .collect();
    for pane in held {
        let (mut sessions, mut session_blocked) = (false, false);
        for (child, a) in reg.iter() {
            if a.started_by.as_deref() != Some(pane.as_str())
                || a.epoch.is_empty()
                || !crate::api::orchestra::store().owes(child)
            {
                continue;
            }
            match a.tracker.status() {
                deck_agent::Status::Blocked => session_blocked = true,
                deck_agent::Status::Working => sessions = true,
                deck_agent::Status::Idle => {
                    sessions |= a.held.is_some() || a.retry_scheduled || a.continue_pending;
                }
            }
        }
        sessions |= crate::api::orchestra::store().has_unread(&pane);
        let Some(agent) = reg.get_mut(&pane) else {
            continue;
        };
        let Some(ended_ms) = agent.held.as_ref().map(|h| h.ended_ms) else {
            continue;
        };
        let verdict = deck_agent::orchestra::verdict(&deck_agent::orchestra::Rest {
            idle: agent.tracker.status() == deck_agent::Status::Idle,
            helpers: agent.tracker.helpers(),
            sessions,
            session_blocked,
            begun: agent.tracker.turn_begun(),
            may_follow: agent.tracker.turn_may_follow(),
            ended_ms: now.saturating_sub(ended_ms),
            silent_ms: now.saturating_sub(agent.last_activity_ms),
        });
        if verdict == Verdict::Wait {
            continue;
        }
        if let Some(h) = agent.held.take() {
            tell_owner(
                &pane,
                agent,
                h.id,
                h.turn,
                Kind::Completed,
                h.text.as_deref(),
            );
        }
        if verdict == Verdict::Final {
            crate::api::orchestra::store().settle(&pane);
        }
    }
}

/// At most this many "continue"s in a row after API or network failures.
const MAX_API_RETRIES: u32 = 3;
/// The wait before the n-th of them (n from 1): 30 s, 60 s, 90 s.
const API_RETRY_STEP: Duration = Duration::from_secs(30);

/// A turn ended on a passing API or network failure: after a pause, if the
/// session is still idle and nobody wrote meanwhile, it gets "continue".
fn schedule_api_retry(pane_id: &str, agent: &mut Agent) {
    if agent.api_retries >= MAX_API_RETRIES {
        return;
    }
    agent.api_retries += 1;
    agent.retry_token += 1;
    agent.retry_scheduled = true;
    let (n, token, pane) = (agent.api_retries, agent.retry_token, pane_id.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(API_RETRY_STEP * n);
        let mut reg = registry();
        let Some(agent) = reg.get_mut(&pane) else {
            return;
        };
        if agent.retry_token != token {
            return;
        }
        agent.retry_scheduled = false;
        let idle = agent.tracker.status() == deck_agent::Status::Idle;
        if idle && agent.tracker.meter.api_failed {
            if let Ok(op) = Op::from_request("send", &json!({ "text": "continue" })) {
                deliver(agent, op.to_line());
            }
        }
    });
}

/// Sends one operation line to an agent (its inbox, or queued).
fn deliver(agent: &mut Agent, line: String) {
    if let Some((_, tx)) = &agent.inbox {
        if tx.send(line.clone()).is_ok() {
            return;
        }
        agent.inbox = None;
    }
    if agent.queued.len() < MAX_QUEUED {
        agent.queued.push_back(line);
    }
}

/// Shows the user a line in that chat (a host note); the model does not
/// get it. A host of an older build would not know the operation.
fn tell_user(reg: &mut HashMap<String, Agent>, pane_id: &str, text: &str) {
    if let Some(agent) = reg.get_mut(pane_id).filter(|a| a.host_current) {
        let line = Op::Note {
            text: text.to_string(),
        }
        .to_line();
        deliver(agent, line);
    }
}

/// Asks every headless agent to start `claude` again once it is idle (the
/// machine's account changed; `claude` reads its login when it starts).
pub(crate) fn restart_all() {
    let line = Op::Restart.to_line();
    let mut reg = registry();
    for agent in reg.values_mut().filter(|a| !a.epoch.is_empty()) {
        deliver(agent, line.clone());
    }
}

/// The machine's login changed: every agent starts `claude` again on it once
/// it is idle; a turn under way ends on the login it started with. If
/// AUTO-SWITCH changed it, each agent whose last turn the limit cut gets one
/// "continue" then, whether the machine went down the order or back up.
/// Returns how many.
pub(crate) fn login_changed(by_auto_switch: bool) -> usize {
    let line = Op::Restart.to_line();
    let mut continued = 0;
    // One look at them all: a limit reported meanwhile comes before it (its
    // turn is among the cut ones) or after it (`Login::left_behind`).
    for agent in registry().values_mut().filter(|a| !a.epoch.is_empty()) {
        agent.login.changed(by_auto_switch);
        if by_auto_switch && agent.tracker.meter.limit_hit && !agent.continue_pending {
            agent.continue_pending = true;
            continued += 1;
        }
        deliver(agent, line.clone());
    }
    continued
}

fn operation(method: &str, pane_id: &str, params: &Value) -> Reply {
    operate(&mut registry(), method, pane_id, params)
}

/// The owner, or the user from the owner's chat, asks something of a worker:
/// its result goes to the owner again. What the worker does right now for
/// the user alone does not.
fn ask_for_owner(reg: &mut HashMap<String, Agent>, pane_id: &str, params: &Value) {
    let mut store = crate::api::orchestra::store();
    if let Some(agent) = reg.get_mut(pane_id) {
        if !store.owes(pane_id) && agent.tracker.status() != deck_agent::Status::Idle {
            agent.not_yet = params
                .get("text")
                .and_then(Value::as_str)
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
        }
    }
    store.asked(pane_id);
}

/// [`operation`] with the registry held by the caller. Work an owner gave
/// its worker is noted, so the owner's chat leads to that run at once.
fn operate(reg: &mut HashMap<String, Agent>, method: &str, pane_id: &str, params: &Value) -> Reply {
    let done = hand_over_op(reg, method, pane_id, params)?;
    let from_agent = params.get("from").and_then(Value::as_str) == Some("agent");
    if method == "send" && from_agent {
        note_hand_over(reg, pane_id, params.get("sender").and_then(Value::as_str));
    }
    Ok(done)
}

fn note_hand_over(reg: &HashMap<String, Agent>, pane_id: &str, sender: Option<&str>) {
    let session = |pane: &str| reg.get(pane).and_then(|a| a.tracker.session_id.as_deref());
    let Some(worker) = reg.get(pane_id) else {
        return;
    };
    let Some(owner) = sender.filter(|s| worker.started_by.as_deref() == Some(*s)) else {
        return;
    };
    if let (Some(session), Some(by)) = (session(pane_id), session(owner)) {
        let seen = deck_agent::reports::Seen {
            session,
            pane: pane_id,
            owner: Some(owner),
        };
        crate::api::orchestra::store().note_handed(&seen, &worker.epoch, by);
    }
}

fn hand_over_op(
    reg: &mut HashMap<String, Agent>,
    method: &str,
    pane_id: &str,
    params: &Value,
) -> Reply {
    let op = Op::from_request(method, params).map_err(|e| ("invalid_params", e))?;
    let agent = reg
        .get_mut(pane_id)
        .filter(|a| !a.epoch.is_empty())
        .ok_or((
            "agent_not_found",
            format!("no headless agent in pane {pane_id}"),
        ))?;
    // A message from the user (Deck; `work send` says `from: agent`) lifts
    // the ICE lock of that session and replaces any automatic retry.
    let mut op = op;
    if method == "send" || method == "rewind" {
        let from_agent = params.get("from").and_then(Value::as_str) == Some("agent");
        let sender = params
            .get("sender")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && *s != pane_id);
        if from_agent {
            let owner = agent.started_by.clone();
            let first = params.get("initial").and_then(Value::as_bool) == Some(true);
            // One more worker would start working: is there a slot?
            if owner.is_some() && !first && agent.tracker.status() == deck_agent::Status::Idle {
                let working = working_workers(reg);
                crate::api::orchestra::store()
                    .slot_free(working, crate::api::construct::overload)?;
            }
            match (sender, owner.as_deref()) {
                // The owner writes to its own worker: an automatic round,
                // unless this is the task the worker was opened with.
                (Some(sender), Some(owner)) if sender == owner => {
                    if !first {
                        let round = crate::api::orchestra::store().cycle(owner, pane_id);
                        if let Err(stop) = round {
                            let text = deck_agent::orchestra::cycle_pause_text(pane_id, stop.limit);
                            if stop.first {
                                tell_user(reg, owner, &text);
                            }
                            return Err(("cycle_limit", format!("not sent. {text} Tell the user and stop writing to that session.")));
                        }
                    }
                    ask_for_owner(reg, pane_id, params);
                }
                // Another chat writes to it: say who.
                (Some(sender), _) => {
                    if let Op::Send { text, .. } = &mut op {
                        *text = deck_agent::orchestra::labelled(
                            sender,
                            crate::api::orchestra::store().is_main(sender),
                            text,
                        );
                    }
                }
                (None, _) => {}
            }
        } else {
            // The user wrote: the lock lifts and automatic rounds start again.
            crate::api::guard::unlock(pane_id);
            crate::api::orchestra::store().user_wrote(pane_id);
            if params.get("for_owner").and_then(Value::as_bool) == Some(true) {
                ask_for_owner(reg, pane_id, params);
            } else if let Some(agent) = reg.get(pane_id) {
                // A worker at rest that did its work: this is the user's own
                // matter with it. (One from before results were settled.)
                let mut store = crate::api::orchestra::store();
                if agent.tracker.status() == deck_agent::Status::Idle
                    && agent.held.is_none()
                    && agent.helpers(now_ms()) == 0
                    && !agent.retry_scheduled
                    && !agent.continue_pending
                    && agent.queued.is_empty()
                    && store.ended_well(pane_id)
                {
                    store.settle(pane_id);
                }
            }
        }
        let agent = reg.get_mut(pane_id).expect("looked up above");
        agent.api_retries = 0;
        agent.retry_token += 1;
        agent.retry_scheduled = false;
    }
    let agent = reg.get_mut(pane_id).expect("looked up above");
    if let Op::Respond { request_id, .. } = &op {
        if !agent.backlog.is_open(request_id) || !agent.answered.insert(request_id.clone()) {
            return Err((
                "already_answered",
                format!("request {request_id} is not open"),
            ));
        }
    }
    let line = op.to_line();
    if let Some((_, tx)) = &agent.inbox {
        if tx.send(line.clone()).is_ok() {
            return Ok(json!({ "queued": false }));
        }
        agent.inbox = None;
    }
    if agent.queued.len() >= MAX_QUEUED {
        return Err((
            "agent_unavailable",
            "the agent host is not connected".into(),
        ));
    }
    agent.queued.push_back(line);
    Ok(json!({ "queued": true }))
}

use deck_agent::SUPERSEDED;

fn superseded(pane_id: &str, epoch: &str) -> bool {
    registry()
        .get(pane_id)
        .is_some_and(|a| deck_agent::older_epoch(epoch, &a.epoch))
}

/// The host's event connection: read `{"seq","msg"}` lines until it closes.
/// `link`: the pane that started it, and the last event it had sent before.
fn host(
    id: &str,
    pane_id: &str,
    epoch: &str,
    (started_by, sent_seq): (Option<String>, u64),
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        agent.adopt(pane_id, epoch);
        agent.host_connected = true;
        agent.linked_ms = now_ms();
        agent.login.linked(sent_seq);
        // Who started it: said by a new worker's host, else known from the
        // journal (a restarted server, a host that came back).
        let owner = crate::api::orchestra::store().adopt_owner(pane_id, started_by.as_deref());
        if owner.is_some() {
            agent.started_by = owner;
        }
    }
    start_signal_ticker();
    let result = (|| {
        set_local_stream_polling(stream, false)?;
        write_line(stream, &reply_line(id, Ok(json!({}))))?;
        set_local_stream_polling(stream, true)?;
        let mut pending: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        while running.load(Ordering::Relaxed) {
            match poll_local_stream_read_count(stream, &mut buf)? {
                LocalStreamReadCount::Closed => break,
                LocalStreamReadCount::Pending => {
                    // A newer host took the pane: let this one go (it is
                    // refused when it reconnects, and ends).
                    if superseded(pane_id, epoch) {
                        break;
                    }
                    std::thread::sleep(POLL);
                }
                LocalStreamReadCount::Data(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=end).collect();
                        ingest(pane_id, epoch, &String::from_utf8_lossy(&line));
                    }
                    if pending.len() > MAX_EVENT_LINE {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "agent event line is too large",
                        ));
                    }
                }
            }
        }
        Ok(())
    })();
    if let Some(agent) = registry().get_mut(pane_id) {
        if agent.epoch == epoch {
            agent.host_connected = false;
        }
    }
    match result {
        Err(err) if is_connection_closed_error(&err) => Ok(()),
        other => other,
    }
}

fn ingest(pane_id: &str, epoch: &str, line: &str) {
    let Some((seq, msg)) = deck_agent::parse_event_line(line.trim()) else {
        return;
    };
    let mut reg = registry();
    let Some(agent) = reg.get_mut(pane_id) else {
        return;
    };
    // A reconnecting host replays its buffer: skip what is already here.
    if agent.epoch != epoch || agent.last_seq.is_some_and(|last| seq <= last) {
        return;
    }
    agent.last_seq = Some(seq);
    if let Some(id) = deck_agent::closed_request_id(&msg) {
        agent.answered.remove(id);
    }
    agent.backlog.push(seq, &msg);
    let changed = agent.tracker.observe(&msg);
    agent.last_activity_ms = now_ms();
    let is_result = msg.get("type").and_then(Value::as_str) == Some("result");
    // As an owner: its `claude` took a signal in (the echo names the
    // events), or finished the turn that had them.
    if let Some(text) = deck_agent::orchestra::user_text(&msg) {
        let ids = deck_agent::orchestra::signal_ids(&text);
        if !ids.is_empty() {
            crate::api::orchestra::store().owner_echo(pane_id, &ids);
        }
        if agent.not_yet.as_ref().is_some_and(|t| text.contains(t)) {
            agent.not_yet = None;
        }
    }
    if is_result {
        crate::api::orchestra::store().owner_turn_ended(pane_id);
    }
    // As a worker: what its owner is to hear of.
    note_worker(pane_id, agent, seq, &msg, changed);
    let line = event_line(pane_id, epoch, seq, &msg.to_string());
    agent.broadcast(&line);
    // A `claude` started on the new login after a switch: go on with the
    // turn the limit cut, once.
    let running = msg.get("type").and_then(Value::as_str) == Some("deck_host")
        && msg.get("state").and_then(Value::as_str) == Some("running");
    if running {
        runs::came_up(pane_id, agent.tracker.session_id.as_deref());
    }
    if running && agent.continue_pending {
        agent.continue_pending = false;
        if let Ok(op) = Op::from_request("send", &json!({ "text": "continue" })) {
            deliver(agent, op.to_line());
        }
    }
    let refusal = agent.login.observe(seq, &msg, &agent.tracker.meter);
    // AUTO-SWITCH has already moved the machine: this turn goes on there.
    if deck_agent::meter::limit_reached(&msg).is_some() && agent.login.left_behind() {
        agent.continue_pending = true;
    }
    if msg.get("type").and_then(Value::as_str) == Some("result") {
        if agent.tracker.meter.api_failed {
            schedule_api_retry(pane_id, agent);
        } else {
            agent.api_retries = 0;
        }
    }
    if is_result || changed.is_some() {
        release_results(&mut reg);
        pump_signals(&mut reg);
    }
    drop(reg);
    if let Some(refusal) = refusal {
        crate::api::accounts::limit_reached(&refusal.account, refusal.until_ms);
    }
}

static INBOX_TOKENS: AtomicU64 = AtomicU64::new(1);

/// The host's command connection: write operations to it as they come.
fn inbox(
    id: &str,
    pane_id: &str,
    epoch: &str,
    outdated: bool,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    let token = INBOX_TOKENS.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    if outdated {
        let _ = tx.send(Op::Upgrade.to_line());
    }
    {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        agent.adopt(pane_id, epoch);
        agent.host_current = !outdated;
        for line in agent.queued.drain(..) {
            let _ = tx.send(line);
        }
        agent.inbox = Some((token, tx));
    }
    let result = (|| {
        set_local_stream_polling(stream, false)?;
        write_line(stream, &reply_line(id, Ok(json!({}))))?;
        pump(rx, stream, running)
    })();
    if let Some(agent) = registry().get_mut(pane_id) {
        if agent.inbox.as_ref().is_some_and(|(t, _)| *t == token) {
            agent.inbox = None;
        }
    }
    match result {
        Err(err) if is_connection_closed_error(&err) => Ok(()),
        other => other,
    }
}

/// Writes lines from `rx` until the peer goes, the sender is dropped or the
/// server stops.
fn pump(
    rx: mpsc::Receiver<String>,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(line) => write_line(stream, &line)?,
            Err(RecvTimeoutError::Timeout) => {
                if !running.load(Ordering::Relaxed) || local_stream_peer_closed(stream)? {
                    return Ok(());
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn subscribe(
    id: &str,
    pane_id: &str,
    epoch: Option<&str>,
    after_seq: Option<u64>,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let (head, replay) = {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        let after = if epoch == Some(agent.epoch.as_str()) {
            after_seq
        } else {
            None
        };
        let replay: Vec<String> = agent
            .backlog
            .since(after)
            .into_iter()
            .map(|e| event_line(pane_id, &agent.epoch, e.seq, &e.msg))
            .collect();
        agent.subscribers.push(tx);
        (agent.summary(pane_id), replay)
    };
    let result = (|| {
        set_local_stream_polling(stream, false)?;
        write_line(stream, &reply_line(id, Ok(head)))?;
        for line in &replay {
            write_line(stream, line)?;
        }
        pump(rx, stream, running)
    })();
    match result {
        Err(err) if is_connection_closed_error(&err) => Ok(()),
        other => other,
    }
}
