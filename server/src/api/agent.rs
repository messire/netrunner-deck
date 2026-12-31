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
//!   the host connects. A client that falls too far behind gets what waits
//!   for it, then the stream ends (`deck_agent::listeners`).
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
//!   Those seven may carry `op: {id, epoch, ops}` (docs/adr/0017-node-sync.md,
//!   `deck_agent::ops`): the command runs at most once, and its reply, an
//!   error too, says `ops`. `respond` also says the `rev` of the node from
//!   which on the request is closed.
//! * `deck.agent.op {id, epoch, ops}` → `{state: "done" | "running" |
//!   "refused" | "unknown", result? | error?, ops}`.
//! * `deck.agent.node` (`api/node.rs`): everything Deck shows of all agents.
//! * `deck.agent.chat {pane_id, epoch?, after_seq?}` (`agent/watch.rs`): the
//!   chat on screen.
//! * `deck.agent.ask {pane_id, request_id}`: an open request, whole.
//! * `deck.agent.dir {hash}` → `{hash, kind: "commands" | "models", items}`.
//! * `deck.agent.replies` (`api/transcript/pages.rs`).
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
//!   anything; a yes holds a slot until the new session works.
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
//! `origin` (`desktop`, `slack`), of a message that is the user's own: what
//! it came through, for the usage; without it that stays unknown.
//!
//! A turn the plan's limit cut is remembered; after an automatic account
//! switch (`api/accounts.rs`) it gets one "continue" once its `claude`
//! runs on the new login. A turn that ended on a passing API or network
//! failure gets "continue" after a pause (30 s, 60 s, 90 s; at most three
//! in a row) while the session stays idle and nobody writes to it.
//!
//! `deck.agent.send` from Deck lifts the session's ICE lock
//! (`api/guard.rs`); `work send` marks itself `from: "agent"` and does not.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::courier::{
    Answers, Courier, Given, Inbox, Kind as OrderKind, Order, View, QUIET_MS,
};
use deck_agent::echoes::Echoes;
use deck_agent::fates::{Fate, Fates};
use deck_agent::hold::{Held as Locked, Timed};
use deck_agent::hosts::{self, Gate, Incoming, Sending, Silence, Unsent, Workers};
use deck_agent::links::{Next, Place};
use deck_agent::listeners::{self, Lines, Listener};
use deck_agent::ops::{Begin, Ops};
use deck_agent::orchestra::{Kind, Verdict};
use deck_agent::owed::{Held, Owed};
use deck_agent::refusal::Login;
use deck_agent::{Backlog, Facts, Op, Reply as LastReply, Tracker};
use deck_usage::stage::{From, Passed};
use serde_json::{json, Value};

use crate::api::health::Client;
use crate::api::health_calls::writing;
use crate::api::links::{self, is_running};
use crate::ipc::{
    is_connection_closed_error, local_stream_peer_closed, poll_local_stream_read_count,
    polled_stream_peer_closed, set_local_stream_polling, LocalStream, LocalStreamReadCount,
};
use crate::thread_spawn::{spawn_named, spawn_named_with};

mod hands;
pub(crate) mod health;
pub(crate) mod leave;
mod runs;
mod watch;

pub(crate) use runs::renamed;

const PREFIX: &str = "deck.agent.";
/// How long a connection of a client is waited on before the server looks
/// whether it is still there; on Windows also that for a host's orders.
const HOST_WAIT: Duration = Duration::from_secs(5);
/// Windows: how often a pipe is asked for a host's events.
const PIPE_LOOK: Duration = Duration::from_millis(100);
/// Read of one host before the others have their turn.
const READ_AT_ONCE: usize = 256 * 1024;
/// Longest event line a host may send.
const MAX_EVENT_LINE: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Agent {
    epoch: String,
    backlog: Backlog,
    tracker: Tracker,
    last_seq: Option<u64>,
    host_connected: bool,
    inbox: Inbox,
    /// By a number of their own.
    subscribers: Vec<(u64, Listener)>,
    /// Who has this chat on screen.
    watchers: Vec<Arc<watch::Watcher>>,
    /// Requests a client answered whose close has not come back from the
    /// host yet: a second answer is refused at once.
    answered: HashSet<String>,
    answers: Answers,
    /// What a host of an older build was sent and its `claude` has not taken.
    echoes: Echoes,
    /// What became of the messages it was given.
    fates: Fates,
    /// It was asked to replace itself, and did not: a message waits there.
    upgrade_refused: bool,
    /// The number of its event connection.
    events_link: u64,
    /// The pane whose agent started this one (`work start`).
    started_by: Option<String>,
    /// When the last event came (unix ms).
    last_activity_ms: u64,
    /// When that was, or its host came back, by the clock that is never set.
    heard: Option<Instant>,
    /// When its last turn ended (unix ms).
    idle_ms: u64,
    /// Stays when another host takes the pane.
    owed: Owed,
    /// Whose program it is, if not Claude's.
    provider: Option<String>,
    /// The account its `claude` runs on, for the limits it reports.
    login: Login,
    /// The id of the account its program itself named, for the policy.
    account: Option<String>,
    /// The next login its host was asked about last, and answered.
    asked: Option<String>,
    /// "continue"s sent in a row after turns that ended on an API or
    /// network failure; a turn that ends well or a message from the user
    /// starts the count again.
    api_retries: u32,
    /// When it gets its "continue" after such a turn (unix ms), unless the
    /// user writes before.
    retry_due_ms: Option<u64>,
    /// The host runs this server's build (it knows every operation).
    host_current: bool,
    /// There is a policy and the host, of an older build, does not ask it: when
    /// the user is told if it still runs (unix ms; `u64::MAX`: was told).
    unlimited_ms: Option<u64>,
    /// The host can be asked to leave what it has (`leave`).
    leaves: bool,
    /// When the host's event connection last came up (unix ms): it replays
    /// its buffer first, so nothing is concluded from the state right then.
    linked_ms: u64,
    /// What its owner sent while it worked on something of the user's own:
    /// until it takes that in, a turn's end is not the owner's.
    not_yet: Option<String>,
    /// Its conversation is being looked through for a signal it did not echo.
    looks: bool,
    /// Whether the node is given its record.
    gate: Gate,
}

impl Agent {
    /// It has a host, and that runs on the machine's Claude login.
    fn is_claudes(&self) -> bool {
        !self.epoch.is_empty() && self.provider.is_none()
    }

    /// A different host process took the pane: start its stream afresh.
    fn adopt(&mut self, pane_id: &str, epoch: &str) {
        if self.epoch == epoch {
            return;
        }
        self.epoch = epoch.to_string();
        // The events of the host before are not waited for any more.
        links::wake(self.events_link);
        self.backlog = Backlog::default();
        self.tracker = self.tracker.next_host();
        self.last_seq = None;
        self.not_yet = None;
        self.login = Login::default();
        self.account = None;
        self.provider = None;
        self.answered.clear();
        self.answers = Answers::default();
        self.echoes = Echoes::default();
        self.fates.new_host();
        self.upgrade_refused = false;
        self.unlimited_ms = None;
        // What the host before kept is gone with it.
        crate::api::orchestra::store().signals_lost(pane_id, None);
        self.inbox.new_host();
        self.idle_ms = 0;
        self.heard = None;
        self.gate = Gate::default();
        for watcher in &self.watchers {
            watcher.renew();
        }
        let reset =
            json!({ "event": "deck.agent.reset", "data": { "pane_id": pane_id, "epoch": epoch } })
                .to_string();
        self.broadcast(&reset.into());
    }

    fn broadcast(&mut self, line: &Arc<str>) {
        // (One that is too far behind comes again from where it was.)
        self.subscribers.retain(|(_, client)| client.tell(line));
    }

    /// A signal about its workers can go to it now: it is there, idle,
    /// asks nothing, and no automatic continue is under way.
    fn takes_signal(&self, now_ms: u64) -> bool {
        !self.epoch.is_empty()
            && self.host_connected
            && self.inbox.is_linked()
            && now_ms.saturating_sub(self.linked_ms) >= SETTLE_MS
            && self.tracker.status() == deck_agent::Status::Idle
            && self.tracker.open_requests().is_empty()
            && !self.owed.continue_pending
            && !self.owed.retry_scheduled
            && !self.owed.goes_on
            && !self.tracker.meter.limit_hit
    }

    /// What its orders have to know of it.
    fn view(&self, now_ms: u64) -> View {
        let idle = self.tracker.status() == deck_agent::Status::Idle;
        let silent = now_ms.saturating_sub(self.last_activity_ms);
        View {
            idle_since: idle.then_some(self.idle_ms),
            quiet: idle
                && self.host_connected
                && self.gate.is_settled()
                && silent >= QUIET_MS
                // (A turn that writes nothing for so long was none.)
                && (!self.tracker.turn_begun() || silent >= deck_agent::orchestra::BEGUN_MS)
                && self.echoes.is_empty(),
            owed: !self.owed.lets_go(self.helpers(now_ms)),
        }
    }

    /// Requests whose answer went to connections of before and which the host
    /// still has open, now that it has said everything again: they can be
    /// answered once more.
    fn reopen(&mut self) {
        let Some(inbox) = self.inbox.number().filter(|_| self.gate.is_all_said()) else {
            return;
        };
        for id in self.answers.of_before(self.events_link, inbox) {
            self.answers.forget(&id);
            self.answered.remove(&id);
        }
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
        let mut v = json!({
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
        });
        if let Some(provider) = &self.provider {
            v["provider"] = json!(provider);
        }
        v
    }
}

/// The agents by pane, with what would else be looked for among all of them.
#[derive(Default)]
struct Registry {
    agents: HashMap<String, Agent>,
    /// Agents whose result is held (and some that had one).
    holding: BTreeSet<String>,
    workers: Workers,
}

impl Deref for Registry {
    type Target = HashMap<String, Agent>;
    fn deref(&self) -> &Self::Target {
        &self.agents
    }
}

impl DerefMut for Registry {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.agents
    }
}

impl Registry {
    fn set_owner(&mut self, pane_id: &str, owner: Option<String>) {
        let Some(agent) = self.agents.get_mut(pane_id) else {
            return;
        };
        self.workers.set(pane_id, owner.as_deref());
        agent.started_by = owner;
    }
}

static REGISTRY: OnceLock<Timed<Registry>> = OnceLock::new();

fn registry() -> Locked<'static, Registry> {
    REGISTRY.get_or_init(Default::default).lock()
}

/// Changes something of the agents for a client; what that wrote is on disk when
/// this returns. Nothing is written with the registry held, and a change that
/// wrote nothing (an answer, a message to most chats) waits for no disk.
fn kept<T>(change: impl FnOnce(&mut Registry) -> T) -> T {
    let disk = crate::api::orchestra::disk();
    let mut reg = registry();
    let before = disk.noted();
    let done = change(&mut reg);
    let wrote = disk.noted() != before;
    drop(reg);
    if wrote {
        crate::api::orchestra::flush();
    }
    done
}

/// How long the registry was held (`DECK_SYNC_STATS`).
pub(crate) fn registry_stats() -> Value {
    REGISTRY.get_or_init(Default::default).stats()
}

/// Bytes that wait for clients of `deck.agent.chat`.
static QUEUED: AtomicUsize = AtomicUsize::new(0);
static QUEUED_LINES: AtomicUsize = AtomicUsize::new(0);
/// Clients of `deck.agent.subscribe`: with none an event needs no line.
static SUBSCRIBERS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn queued_bytes() -> usize {
    QUEUED.load(Ordering::Relaxed) + listeners::waiting()
}

/// The same in events.
pub(crate) fn queued_lines() -> usize {
    QUEUED_LINES.load(Ordering::Relaxed) + listeners::lines()
}

/// Gives the node the agent's record as it is now, and says the `rev` that
/// has it. Under the registry's lock, so that records follow each other as
/// the events did; their text is made by whoever sends them.
fn publish(pane_id: &str, agent: &Agent) -> Option<u64> {
    if agent.epoch.is_empty() || !agent.gate.is_open(&agent.tracker) {
        return None;
    }
    let (info, by_bot) = {
        let store = crate::api::orchestra::store();
        (store.info(pane_id), store.started_by_bot(pane_id))
    };
    let mut state = agent.tracker.state(&agent.answered);
    state.connected = agent.host_connected;
    state.auth = agent
        .tracker
        .login_refused
        .map(|seq| format!("{}/{seq}", agent.epoch));
    state.main = info.main;
    state.started_by = agent
        .started_by
        .clone()
        .filter(|o| !deck_agent::orchestra::is_bot(o));
    state.started_by_bot = by_bot.map(|b| b.to_json());
    Some(crate::api::node::hub().agent(pane_id, state))
}

/// Its host has said all it kept: the record counts from now on.
fn replayed(pane_id: &str, agent: &mut Agent) {
    if agent.gate.replayed() {
        read_last_reply(pane_id, agent);
        publish(pane_id, agent);
    }
}

/// It paused after that: nothing it kept is still to come.
fn all_said(pane_id: &str, agent: &mut Agent) {
    replayed(pane_id, agent);
    if !agent.gate.is_all_said() {
        agent.gate.paused();
        agent.reopen();
        publish(pane_id, agent);
    }
}

/// A conversation whose newest reply is looked up: pane, host and session.
type Lookup = (String, String, String);
static LOOKUPS: OnceLock<mpsc::Sender<Lookup>> = OnceLock::new();

/// Which reply is the newest when no event said it (a host of an older
/// build, a conversation resumed in a new one): read from the transcript,
/// while no turn runs, by a few threads and with nothing held.
fn read_last_reply(pane_id: &str, agent: &mut Agent) {
    // (The first record of an agent is a whole one: it waits for this.)
    let first = !crate::api::node::hub().has_agent(pane_id);
    let Some(session) = agent.gate.to_read(&agent.tracker, first) else {
        return;
    };
    let job = (pane_id.to_string(), agent.epoch.clone(), session);
    if let Some(lookups) = LOOKUPS.get() {
        // (Its threads never end.)
        let _ = lookups.send(job);
    }
}

fn look_up(jobs: &Mutex<mpsc::Receiver<Lookup>>) {
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((pane, epoch, session)) = job else {
            return;
        };
        let found = newest_reply(&session);
        let mut reg = registry();
        let Some(agent) = reg.get_mut(&pane).filter(|a| a.epoch == epoch) else {
            continue;
        };
        agent.gate.was_read(&mut agent.tracker, &session, found);
        publish(&pane, agent);
    }
}

/// The server starts: the threads all agents share are made now, not when
/// there may be no room for them.
pub(crate) fn start(running: &Arc<AtomicBool>) -> io::Result<()> {
    const READERS: usize = 3;
    links::start(running)?;
    crate::api::orchestra::start()?;
    let _ = crate::api::task::HANDS.set(&hands::Panes);
    crate::api::task::start();
    crate::api::accounts::before_login_changes(login_changes);
    crate::api::policy::host_is(crate::api::policy::Host {
        program: hands::program,
        raise: hands::raise,
        limits: hands::limits,
    });
    let (tx, rx) = mpsc::channel();
    if LOOKUPS.set(tx).is_err() {
        return Ok(());
    }
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..READERS {
        let rx = Arc::clone(&rx);
        spawn_named("deck-last-reply", move || look_up(&rx))?;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    spawn_named("deck-signals", move || {
        // (Only with the first host: at a live update the server before may
        // still have the journal.)
        if rx.recv().is_ok() {
            tick_signals();
        }
    })?;
    let _ = TICKER.set(tx);
    Ok(())
}

fn newest_reply(session: &str) -> Option<LastReply> {
    let asked = json!({ "sessions": [{ "session": session }] });
    let found = crate::api::transcript::replies(&asked).ok()?;
    LastReply::from_json(found["sessions"][session].as_array()?.last()?)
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
    hosts::write_line(stream, line).map_err(|unsent| unsent.err)
}

fn no_agent(pane_id: &str) -> (&'static str, String) {
    (
        "agent_not_found",
        format!("no headless agent in pane {pane_id}"),
    )
}

/// Whether the request is one of a host for a connection it keeps. (A look
/// at its beginning: a line may be megabytes.)
pub(crate) fn is_host(line: &str) -> bool {
    let head = &line.as_bytes()[..line.len().min(512)];
    let has = |name: &[u8]| head.windows(name.len()).any(|w| w == name);
    has(b"\"deck.agent.host\"") || has(b"\"deck.agent.inbox\"")
}

/// Handles a `deck.agent.*` connection; gives it back for any other request
/// line. `slot`: its place among the new connections, if it still has one.
pub(crate) fn handle(
    line: &str,
    stream: LocalStream,
    slot: Option<Place>,
    running: &AtomicBool,
) -> Result<io::Result<()>, LocalStream> {
    match request_of(line) {
        Some((method, request)) => Ok(answer(&method, &request, stream, slot, running)),
        None => Err(stream),
    }
}

fn request_of(line: &str) -> Option<(String, Value)> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    Some((method.to_string(), request))
}

fn answer(
    method: &str,
    request: &Value,
    mut stream: LocalStream,
    slot: Option<Place>,
    running: &AtomicBool,
) -> io::Result<()> {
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

    let result = match (method, pane_id) {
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
        ("replies", _) => crate::api::transcript::replies(&params),
        ("ask", Some(pane)) => ask(&pane, &params),
        ("dir", _) => directory(&params),
        ("op", Some(pane)) if params.get("uuid").is_some() => message_fate(&pane, &params),
        ("op", _) => became_of(&params),
        ("node", _) => {
            let count = ops().count();
            let result = crate::api::node::stream(&id, &params, count, &mut stream, running);
            return closed_is_fine(result);
        }
        ("chat", Some(pane)) => {
            let after = params.get("after_seq").and_then(Value::as_u64);
            let from = epoch.zip(after);
            return closed_is_fine(watch::chat(&id, &pane, from, &mut stream, running));
        }
        ("left", Some(pane)) => leave::left(&pane, epoch.as_deref()),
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
                let account = params.get("account").and_then(Value::as_str);
                let link = (started_by, sent.unwrap_or(0), account.map(str::to_string));
                return host(&id, &pane, &epoch, link, stream, slot);
            }
            None => missing("epoch"),
        },
        ("inbox", Some(pane)) => match epoch {
            Some(epoch) => {
                // A host built before this server's last update (or one too
                // old to say) replaces itself with the current binary.
                let current =
                    params.get("build").and_then(Value::as_str) == Some(deck_agent::build_id());
                let whole = params.get("whole_lines").and_then(Value::as_bool) == Some(true);
                let leaves = params.get("leaves").and_then(Value::as_bool) == Some(true);
                let build = (!current, whole, leaves);
                return inbox(&id, &pane, &epoch, build, stream, slot);
            }
            None => missing("epoch"),
        },
        ("subscribe", Some(pane)) => {
            let after = params.get("after_seq").and_then(Value::as_u64);
            return subscribe(&id, &pane, epoch.as_deref(), after, &mut stream, running);
        }
        ("attempt", Some(pane)) => hands::attempt(&pane, &params["chosen"]),
        (
            "send" | "respond" | "interrupt" | "set" | "resume" | "rewind" | "restart",
            Some(pane),
        ) => match params.get("op") {
            Some(op) => {
                let mut reply = command(op, method, &pane, &params);
                reply["id"] = json!(id);
                return closed_is_fine(writing(|| write_line(&mut stream, &reply.to_string())));
            }
            None => operation(method, &pane, &params),
        },
        (
            "host" | "inbox" | "subscribe" | "send" | "respond" | "interrupt" | "set" | "resume"
            | "rewind" | "restart" | "result" | "main" | "adopt" | "title" | "ask" | "chat",
            None,
        ) => missing("pane_id"),
        (other, _) => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    };
    let line = reply_line(&id, result);
    closed_is_fine(writing(|| write_line(&mut stream, &line)))
}

fn closed_is_fine(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(err) if is_connection_closed_error(&err) => Ok(()),
        other => other,
    }
}

fn ops() -> std::sync::MutexGuard<'static, Ops> {
    static OPS: OnceLock<Mutex<Ops>> = OnceLock::new();
    let ops = OPS.get_or_init(Default::default);
    ops.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The id of a command and how many its client had seen, if it is meant for
/// this server process.
fn op_of(op: &Value) -> Result<(&str, u64), (&'static str, String)> {
    let id = op
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or(("invalid_params", "op.id is required".to_string()))?;
    if op.get("epoch").and_then(Value::as_str) != Some(&crate::api::node::hub().epoch) {
        return Err((
            "other_epoch",
            "the server was started again since".to_string(),
        ));
    }
    Ok((id, op.get("ops").and_then(Value::as_u64).unwrap_or(0)))
}

/// An operation that runs once: noted before, its reply after.
fn command(op: &Value, method: &str, pane_id: &str, params: &Value) -> Value {
    let error =
        |code: &str, message: &str| json!({ "error": { "code": code, "message": message } });
    let mut reply = match op_of(op) {
        Err((code, message)) => error(code, &message),
        Ok((id, seen)) => {
            // Its own statement: the table is not held over the operation.
            let begin = ops().begin(id, seen);
            match begin {
                Begin::No(code, message) => error(code, message),
                Begin::Again(reply) => reply,
                Begin::Go => {
                    let reply = match operation(method, pane_id, params) {
                        Ok(result) => json!({ "result": result }),
                        Err((code, message)) => error(code, &message),
                    };
                    ops().finish(id, reply.clone());
                    reply
                }
            }
        }
    };
    let count = json!(ops().count());
    for part in ["result", "error"] {
        if let Some(part) = reply.get_mut(part) {
            part["ops"] = count.clone();
        }
    }
    reply
}

/// `deck.agent.op`: what became of a command whose reply did not arrive.
fn became_of(params: &Value) -> Reply {
    let (id, seen) = op_of(params)?;
    Ok(ops().look(id, seen))
}

/// `deck.agent.op` with a message's `uuid`: what became of it since the host
/// was given it, and whether the conversation has it `written` down.
fn message_fate(pane_id: &str, params: &Value) -> Reply {
    let id = params["uuid"].as_str().unwrap_or_default();
    let (fate, session, current) = {
        let reg = registry();
        let agent = reg.get(pane_id).ok_or_else(|| no_agent(pane_id))?;
        let session = agent.tracker.session_id.clone();
        (agent.fates.of(id), session, agent.host_current)
    };
    // (The line of a message has it as `uuid` or `source_uuid`.)
    let line = [format!("uuid\":\"{id}\"")];
    let written = session.is_some_and(|s| !crate::api::transcript::holds(&s, &line).is_empty());
    if fate != Some(Fate::Taken) && !written && !current {
        return Err(("host_older", "its host may not know messages by id".into()));
    }
    Ok(json!({ "state": fate.map_or("unknown", Fate::name), "written": written }))
}

/// `deck.agent.ask`: an open request with its whole input.
fn ask(pane_id: &str, params: &Value) -> Reply {
    let id = params
        .get("request_id")
        .and_then(Value::as_str)
        .ok_or(("invalid_params", "request_id is required".to_string()))?;
    let text = registry()
        .get(pane_id)
        .filter(|a| !a.answered.contains(id))
        .and_then(|a| a.backlog.request(id));
    text.and_then(|t| serde_json::from_str(&t).ok())
        .and_then(|msg: Value| deck_agent::Ask::whole(&msg))
        .ok_or(("already_answered", format!("request {id} is not open")))
}

/// `deck.agent.dir`: a list the agents' records name by its hash.
fn directory(params: &Value) -> Reply {
    let hash = params
        .get("hash")
        .and_then(Value::as_str)
        .ok_or(("invalid_params", "hash is required".to_string()))?;
    deck_agent::Directory::find(hash)
        .map(|d| d.to_json())
        .ok_or(("dir_not_found", "no agent has that list now".to_string()))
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
    let mut closed: Vec<String> = Vec::new();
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
            for watcher in &agent.watchers {
                watcher.close();
            }
            // What a host left there is for no other pane.
            let left = deck_agent::handover::file(&crate::api::socket_path(), pane);
            deck_agent::handover::remove(&left);
            closed.push(pane.clone());
        }
        keep
    });
    for pane in closed {
        reg.workers.set(&pane, None);
        reg.holding.remove(&pane);
        crate::api::node::hub().agent_gone(&pane);
    }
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
    // The owner read it: no signal for what it has just seen.
    if let Some(owner) = caller.filter(|_| turn.is_none()) {
        kept(|reg| {
            let its = |a: &&Agent| !a.epoch.is_empty() && a.started_by.as_deref() == Some(owner);
            let agent = reg.get(pane_id).filter(its);
            if agent.is_some_and(|a| a.tracker.status() == deck_agent::Status::Idle) {
                crate::api::orchestra::store().seen(owner, &[pane_id.to_string()], false);
            }
        });
    }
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
    let agent = agent.ok_or_else(|| no_agent(pane_id))?;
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
    let changed = kept(|reg| {
        let there = reg.get(pane_id).is_some_and(|a| !a.epoch.is_empty());
        there.then(|| crate::api::orchestra::store().set_main(pane_id, on))
    });
    // Its host reads the flag from the journal, which has it by now.
    if changed.ok_or_else(|| no_agent(pane_id))? {
        if let Some(agent) = registry().get_mut(pane_id) {
            deliver(agent, &Op::Restart);
            publish(pane_id, agent);
        }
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
                        let more = a.owed.is_unfinished() || a.helpers(now_ms()) > 0;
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
    if leave::is_on() {
        return Err(leave::refused());
    }
    crate::api::orchestra::store().admit(
        parent,
        working_workers(&reg),
        crate::api::construct::overload,
    )
}

/// Whether the pane is closed. (Not if nobody can say.)
pub(crate) fn pane_gone(pane: &str) -> bool {
    runs::pane_gone(pane)
}

/// `deck.agent.adopt {pane_id, owner}`: that pane's session is `owner`'s
/// worker (said by `work start` for a pane it did not open itself with the
/// owner in its environment: a worktree's).
fn adopt(pane_id: &str, params: &Value) -> Reply {
    if let Some(by) = bot_run(params)? {
        kept(|reg| {
            let owner = crate::api::orchestra::store().adopt_bot(pane_id, by.clone());
            reg.set_owner(pane_id, Some(owner));
            if let Some(agent) = reg.get(pane_id) {
                publish(pane_id, agent);
            }
        });
        return Ok(json!({ "pane_id": pane_id, "started_by_bot": by.to_json() }));
    }
    let owner = params
        .get("owner")
        .and_then(Value::as_str)
        .filter(|o| !o.is_empty() && *o != pane_id)
        .ok_or(("invalid_params", "owner is required".to_string()))?;
    let owner = kept(|reg| {
        let mut store = crate::api::orchestra::store();
        let owner = if params.get("restored").and_then(Value::as_bool) == Some(true) {
            store.own(pane_id, owner);
            Some(owner.to_string())
        } else {
            store.adopt_owner(pane_id, Some(owner))
        };
        drop(store);
        reg.set_owner(pane_id, owner.clone());
        if let Some(agent) = reg.get(pane_id) {
            publish(pane_id, agent);
        }
        owner
    });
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
    kept(|_| crate::api::orchestra::store().seen(owner, &workers, closing));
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
    // (They stay in the journal for the next server.)
    if leave::is_on() {
        return;
    }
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
        // Sent before and never echoed: if its conversation has the line all the
        // same (the echo was lost with a restart), that is the ACK.
        let again = crate::api::orchestra::store().due_again(&owner);
        match agent.tracker.session_id.clone() {
            Some(session) if !again.is_empty() => {
                if !std::mem::replace(&mut agent.looks, true) {
                    let epoch = agent.epoch.clone();
                    let look = move || look_for_echo(&owner, &epoch, &session, again);
                    crate::api::orchestra::disk().then(look);
                }
            }
            _ => signal(&owner, agent, false),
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
            deliver(agent, &op);
        }
    }
}

/// Looks for events that `owner` did not echo in its conversation, with nothing
/// held, then sends what is still due.
fn look_for_echo(owner: &str, epoch: &str, session: &str, again: Vec<(String, String)>) {
    let marks: Vec<String> = again.iter().map(|(mark, _)| mark.clone()).collect();
    let held = crate::api::transcript::holds(session, &marks);
    let there = again.into_iter().filter(|(mark, _)| held.contains(mark));
    let ids: Vec<String> = there.map(|(_, id)| id).collect();
    let mut reg = registry();
    let Some(agent) = reg.get_mut(owner) else {
        return;
    };
    agent.looks = false;
    if !ids.is_empty() {
        crate::api::orchestra::store().owner_echo(owner, &ids);
    }
    if agent.epoch == epoch && agent.takes_signal(now_ms()) && !leave::is_on() {
        signal(owner, agent, true);
    }
}

/// Tells an owner what waits for it, once the disk has that and that it was
/// told. `again`: it may have been told before.
fn signal(owner: &str, agent: &Agent, again: bool) {
    let taken = crate::api::orchestra::store().take_signal(owner, agent.host_current);
    let Some((id, text)) = taken else {
        return;
    };
    let (owner, epoch) = (owner.to_string(), agent.epoch.clone());
    let about: Vec<String> = {
        let store = crate::api::orchestra::store();
        let events = deck_agent::orchestra::signal_ids(&text);
        let of = events.iter().filter_map(|e| store.reports.session_of(e));
        of.map(str::to_string).collect()
    };
    crate::api::orchestra::disk().then(move || {
        let mut reg = registry();
        let agent = reg
            .get_mut(&owner)
            .filter(|a| a.epoch == epoch && a.takes_signal(now_ms()) && !leave::is_on());
        let op = Op::from_request("send", &json!({ "text": text, "uuid": id })).ok();
        let given = agent.zip(op).map(|(agent, mut op)| {
            let told = origin_of(&owner, agent, &mut op, From::Signal(about), false);
            deliver_from(agent, &op, told)
        });
        if given.is_none_or(|given| given == Given::Full) {
            let mut store = crate::api::orchestra::store();
            if again {
                store.signals_lost(&owner, Some(&[id]));
            } else {
                store.not_sent(&owner, &id);
            }
        }
    });
}

static TICKER: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();

/// Starts the background look at waiting signals and the daily cleanup,
/// once per server.
fn start_signal_ticker() {
    if let Some(ticker) = TICKER.get() {
        let _ = ticker.try_send(());
    }
}

fn tick_signals() {
    crate::api::orchestra::store().cleanup(true);
    loop {
        std::thread::sleep(SIGNAL_TICK);
        {
            let mut reg = registry();
            retry_after_failures(&mut reg);
            release_results(&mut reg);
            pump_signals(&mut reg);
        }
        crate::api::orchestra::store().cleanup(false);
    }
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
    // A turn that ended under the host before this one keeps its name.
    let from = deck_agent::handover::origin(msg);
    let (epoch, seq) = from.unwrap_or((&agent.epoch, seq));
    let meter = &agent.tracker.meter;
    // The turn's number comes from the results kept on disk, not from this
    // run's meter: that one starts again at every server restart.
    let ended = (msg.get("type").and_then(Value::as_str) == Some("result")).then(|| {
        crate::api::orchestra::store().keep_result(
            pane_id,
            &format!("{epoch}/{seq}"),
            msg.get("result").and_then(Value::as_str),
            msg.get("is_error").and_then(Value::as_bool) == Some(true),
        )
    });
    let will_retry = meter.api_failed && !agent.owed.late && agent.api_retries < MAX_API_RETRIES;
    if ended.is_some() {
        agent.owed.held = None;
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
        let id = deck_agent::orchestra::event_id(pane_id, epoch, seq);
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
            agent.owed.held = Some(Held {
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

/// A worker will not get a message: for its owner that is a failed turn, whose
/// text says so.
fn note_dropped(pane_id: &str, agent: &Agent, seq: u64, msg: &Value) {
    if agent.started_by.is_none() || !crate::api::orchestra::store().owes(pane_id) {
        return;
    }
    let text = msg.get("detail").and_then(Value::as_str);
    let source = format!("{}/{seq}", agent.epoch);
    let turn = crate::api::orchestra::store().keep_result(pane_id, &source, text, true);
    let id = deck_agent::orchestra::event_id(pane_id, &agent.epoch, seq);
    tell_owner(pane_id, agent, id, turn, Kind::Failed, text);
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
            let end = deck_constructs::WorkerEnd {
                by: crate::api::construct::run_ref(by),
                event: id.clone(),
                pane: pane_id.to_string(),
                title: title.unwrap_or_default(),
                failed: kind == Kind::Failed,
                text: text.unwrap_or_default().to_string(),
            };
            // (Its result is on disk by then.)
            crate::api::orchestra::disk().then(|| crate::api::construct::worker_ended(end));
        }
    }
    // A bot reads no signals: it looks itself, or its end does (`children_of`).
    if deck_agent::orchestra::is_bot(owner) {
        return;
    }
    let session = agent.tracker.session_id.as_deref();
    let seen = session.map(|session| deck_agent::reports::Seen {
        session,
        pane: pane_id,
        owner: Some(owner),
    });
    let who = (pane_id, owner);
    crate::api::orchestra::store().tell(seen.as_ref(), who, id, (turn, kind), text);
}

fn tell_held(pane_id: &str, agent: &mut Agent) {
    if let Some(h) = agent.owed.held.take() {
        let text = h.text.as_deref();
        tell_owner(pane_id, agent, h.id, h.turn, Kind::Completed, text);
    }
}

/// Does `pane` wait for a session it started, or for what one of them said;
/// and does one of those wait for the user?
fn still_owed(reg: &HashMap<String, Agent>, workers: &Workers, pane: &str) -> (bool, bool) {
    let store = crate::api::orchestra::store();
    let its = workers.of(pane).filter_map(|child| {
        let a = reg.get(child).filter(|a| !a.epoch.is_empty())?;
        let state = (a.tracker.status(), a.owed.is_unfinished());
        store.owes(child).then_some(state)
    });
    let (works, blocked) = deck_agent::orchestra::still_owed(its);
    (works || store.has_unread(pane), blocked)
}

/// Tells the owners the results that are final by now: one per task, not
/// one per turn. A worker whose subagents or own sessions still work goes
/// on by itself when they are done, and its next reply takes the place of
/// the held one.
fn release_results(reg: &mut Registry) {
    let now = now_ms();
    let Registry {
        agents: reg,
        holding,
        workers,
    } = reg;
    holding.retain(|pane| reg.get(pane).is_some_and(|a| a.owed.held.is_some()));
    let held: Vec<String> = holding
        .iter()
        // A host that just connected replays what it had: a result in there
        // may be an old one, with the work that followed still to come.
        .filter(|pane| now.saturating_sub(reg[*pane].linked_ms) >= SETTLE_MS)
        .cloned()
        .collect();
    for pane in held {
        let (sessions, session_blocked) = still_owed(reg, workers, &pane);
        let Some(agent) = reg.get_mut(&pane) else {
            continue;
        };
        let Some(ended_ms) = agent.owed.held.as_ref().map(|h| h.ended_ms) else {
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
        tell_held(&pane, agent);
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
fn schedule_api_retry(agent: &mut Agent) {
    if agent.api_retries >= MAX_API_RETRIES {
        return;
    }
    agent.api_retries += 1;
    let pause = API_RETRY_STEP * agent.api_retries;
    agent.retry_due_ms = Some(now_ms() + pause.as_millis() as u64);
    agent.owed.retry_scheduled = true;
}

/// Sends the "continue"s whose pause is over. (An outage of the API may leave
/// every agent with one: they cost no thread.)
fn retry_after_failures(reg: &mut HashMap<String, Agent>) {
    let now = now_ms();
    for (pane_id, agent) in reg.iter_mut() {
        if agent.retry_due_ms.is_none_or(|due| now < due) {
            continue;
        }
        agent.retry_due_ms = None;
        agent.owed.retry_scheduled = false;
        let idle = agent.tracker.status() == deck_agent::Status::Idle;
        if idle && agent.tracker.meter.api_failed && !leave::is_on() {
            go_on(pane_id, agent);
        }
    }
}

/// What the usage counts a session as.
fn cons_of(pane_id: &str, started_by: Option<&str>) -> String {
    let store = crate::api::orchestra::store();
    let bot = store.bot_of(pane_id).map(|b| b.bot);
    crate::api::usage::cons_of(store.is_main(pane_id), bot.as_deref(), started_by.is_some())
}

/// Whose message `op` is, for the usage. It gets a uuid if it has none: by
/// that the calls it leads to are found.
fn origin_of(
    pane_id: &str,
    agent: &Agent,
    op: &mut Op,
    from: From,
    review: bool,
) -> Option<Passed> {
    let (Op::Send { id, .. } | Op::Rewind { id, .. }) = op else {
        return None;
    };
    let id = id.get_or_insert_with(crate::agent_host::new_session_id);
    Some(Passed {
        msg: id.clone(),
        // (Not known before the host's first event: the message counts all the same.)
        sess: agent.tracker.session_id.clone().unwrap_or_default(),
        at: now_ms(),
        cons: cons_of(pane_id, agent.started_by.as_deref()),
        from,
        review,
    })
}

/// [`deliver`], and the usage is told of it.
fn deliver_from(agent: &mut Agent, op: &Op, told: Option<Passed>) -> Given {
    let given = deliver(agent, op);
    if let Some(told) = told.filter(|_| given != Given::Full) {
        crate::api::usage::passed(told);
    }
    given
}

/// The server itself makes a chat go on.
fn go_on(pane_id: &str, agent: &mut Agent) {
    if let Ok(mut op) = Op::from_request("send", &json!({ "text": "continue" })) {
        let told = origin_of(pane_id, agent, &mut op, From::GoOn, false);
        deliver_from(agent, &op, told);
    }
}

/// Who a message comes from, as far as its sender says.
fn sender_of(reg: &HashMap<String, Agent>, pane_id: &str, params: &Value) -> From {
    let word = |k: &str| params.get(k).and_then(Value::as_str);
    if word("from") != Some("agent") {
        return From::Person(crate::api::usage::word(params.get("origin")));
    }
    let named = word("sender");
    let sender = named.and_then(|s| reg.get(s));
    match (sender, crate::api::orchestra::store().bot_of(pane_id)) {
        (None, Some(run)) => From::Bot {
            task: crate::api::usage::bot_task(&run.bot, run.task.as_deref()),
            by: crate::api::usage::run_of(&run.bot, &run.run, params),
        },
        (None, None) if named.is_none() => From::Program,
        (sender, _) => From::Agent(sender.and_then(|a| a.tracker.session_id.clone())),
    }
}

/// Sends one operation to an agent (its inbox, or queued).
fn deliver(agent: &mut Agent, op: &Op) -> Given {
    agent.inbox.give(Order::new(op))
}

/// Shows the user a line in that chat (a host note); the model does not
/// get it. A host of an older build would not know the operation.
fn tell_user(reg: &mut HashMap<String, Agent>, pane_id: &str, text: &str) {
    if let Some(agent) = reg.get_mut(pane_id).filter(|a| a.host_current) {
        let text = text.to_string();
        deliver(agent, &Op::Note { text });
    }
}

/// Asks every headless agent to start `claude` again once it is idle (the
/// machine's account changed; `claude` reads its login when it starts).
pub(crate) fn restart_all() {
    let mut reg = registry();
    for agent in reg.values_mut().filter(|a| a.is_claudes()) {
        deliver(agent, &Op::Restart);
    }
}

/// Whether the chat in `pane` is asked before the login changes. `bound`: the
/// panes that a rule may bind; `None`: any. `Err`: it is, and cannot be.
fn is_asked(bound: Option<&[String]>, pane: &str, current: bool) -> Result<bool, String> {
    if bound.is_some_and(|b| b.iter().all(|p| p != pane)) {
        return Ok(false);
    }
    current.then_some(true).ok_or_else(|| "a chat is still on the version before, and cannot be asked whether it may go on under another account".into())
}

/// The machine's login is about to become `account`: every program that may not
/// go on there ends first. `Err`: one cannot be asked, and the login stays.
fn login_changes(account: &str) -> Result<(), String> {
    // (The accounts are locked: nothing here asks for them.)
    // Without a policy only a task may have rules.
    let bound = match crate::api::policy::book(None).off() {
        true => Some(crate::api::task::panes()?),
        false => None,
    };
    let mut panes = Vec::new();
    for (pane, agent) in registry().iter_mut() {
        if !agent.is_claudes() || !agent.host_connected {
            continue;
        }
        if !is_asked(bound.as_deref(), pane, agent.host_current)? {
            continue;
        }
        agent.asked = None;
        let account = account.to_string();
        deliver(agent, &Op::LoginChanges { account });
        panes.push(pane.clone());
    }
    let begun = Instant::now();
    loop {
        {
            let reg = registry();
            // (One whose host went has no program.)
            panes.retain(|p| {
                reg.get(p)
                    .is_some_and(|a| a.host_connected && a.asked.as_deref() != Some(account))
            });
        }
        if panes.is_empty() {
            return Ok(());
        }
        if begun.elapsed() > Duration::from_secs(5) {
            return Err("a chat did not say whether it may go on under another account".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The machine's login changed: every agent starts `claude` again on it once
/// it is idle; a turn under way ends on the login it started with. If
/// AUTO-SWITCH changed it, each agent whose last turn the limit cut gets one
/// "continue" then, whether the machine went down the order or back up.
/// Returns how many.
pub(crate) fn login_changed(by_auto_switch: bool) -> usize {
    let mut continued = 0;
    // One look at them all: a limit reported meanwhile comes before it (its
    // turn is among the cut ones) or after it (`Login::left_behind`).
    for agent in registry().values_mut().filter(|a| a.is_claudes()) {
        agent.login.changed(by_auto_switch);
        let cut = agent.tracker.meter.limit_hit && !agent.owed.late;
        if by_auto_switch && cut && !agent.owed.continue_pending {
            agent.owed.continue_pending = true;
            continued += 1;
        }
        deliver(agent, &Op::Restart);
    }
    continued
}

/// The limit cut Claude's turns, and there is no other account for them.
pub(crate) fn no_account(until_ms: Option<u64>) {
    hands::no_account(until_ms);
}

fn operation(method: &str, pane_id: &str, params: &Value) -> Reply {
    kept(|reg| operate(reg, method, pane_id, params))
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
    if leave::is_on() {
        return Err(leave::refused());
    }
    let _sending = crate::api::usage::Sending::new();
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
    // A slot was taken for the turn that is to begin.
    let mut held = false;
    // The owner whose automatic round this is.
    let mut round_of = None;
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
                held = crate::api::orchestra::store().slot_for(
                    pane_id,
                    working,
                    crate::api::construct::overload,
                )?;
            }
            match (sender, owner.as_deref()) {
                // The owner writes to its own worker: an automatic round,
                // unless this is the task the worker was opened with.
                (Some(sender), Some(owner)) if sender == owner => {
                    if !first {
                        let round = crate::api::orchestra::store().cycle(owner, pane_id);
                        if let Err(stop) = round {
                            if held {
                                crate::api::orchestra::store().slot_over(pane_id);
                            }
                            let text = deck_agent::orchestra::cycle_pause_text(pane_id, stop.limit);
                            if stop.first {
                                tell_user(reg, owner, &text);
                            }
                            return Err(("cycle_limit", format!("not sent. {text} Tell the user and stop writing to that session.")));
                        }
                        round_of = Some(owner.to_string());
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
                    && agent.helpers(now_ms()) == 0
                    && !agent.owed.is_unfinished()
                    && agent.inbox.nothing_waits()
                    && store.ended_well(pane_id)
                {
                    store.settle(pane_id);
                }
            }
        }
        let agent = reg.get_mut(pane_id).expect("looked up above");
        agent.api_retries = 0;
        agent.retry_due_ms = None;
        agent.owed.retry_scheduled = false;
    }
    let from =
        matches!(op, Op::Send { .. } | Op::Rewind { .. }).then(|| sender_of(reg, pane_id, params));
    let agent = reg.get_mut(pane_id).expect("looked up above");
    let mut done = json!({ "queued": false });
    if let Op::Respond { request_id, .. } = &op {
        if !agent.backlog.is_open(request_id) || !agent.answered.insert(request_id.clone()) {
            return Err((
                "already_answered",
                format!("request {request_id} is not open"),
            ));
        }
        agent.answers.forget(request_id);
        // Closed for every client, although the host has yet to say so.
        if let Some(rev) = publish(pane_id, agent) {
            done["rev"] = json!(rev);
        }
    }
    let review = params.get("for").and_then(Value::as_str) == Some("review");
    let told = from.and_then(|from| origin_of(pane_id, agent, &mut op, from, review));
    let given = deliver_from(agent, &op, told);
    if given == Given::Full {
        if held {
            crate::api::orchestra::store().slot_over(pane_id);
        }
        if let Some(owner) = &round_of {
            crate::api::orchestra::store().uncycle(owner, pane_id);
        }
        if let Op::Respond { request_id, .. } = &op {
            agent.answered.remove(request_id);
            publish(pane_id, agent);
        }
        return Err((
            "agent_unavailable",
            "the agent host is not connected".into(),
        ));
    }
    if let Op::Send { id: Some(id), .. } | Op::Rewind { id: Some(id), .. } = &op {
        agent.fates.given(id);
    }
    done["queued"] = json!(given == Given::Waits);
    Ok(done)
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
    (started_by, sent_seq, account): (Option<String>, u64, Option<String>),
    stream: LocalStream,
    slot: Option<Place>,
) -> io::Result<()> {
    let number = LINKS.fetch_add(1, Ordering::Relaxed);
    // (Before the registry has the number: from then on it may be woken.)
    let reserved = links::reserve(number);
    {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        agent.adopt(pane_id, epoch);
        agent.events_link = number;
        agent.host_connected = true;
        agent.linked_ms = now_ms();
        agent.heard = Some(Instant::now());
        agent.login.linked(sent_seq);
        // (Its program may have named it before this server was there.)
        agent.account = account.or(agent.account.take());
        // Nothing to wait for if this server has all it sent before.
        let has_all = agent.gate.linked(sent_seq, agent.last_seq);
        // Who started it: said by a new worker's host, else known from the
        // journal (a restarted server, a host that came back).
        let owner = crate::api::orchestra::store().adopt_owner(pane_id, started_by.as_deref());
        if owner.is_some() {
            reg.set_owner(pane_id, owner);
        }
        if let Some(agent) = reg.get_mut(pane_id).filter(|_| has_all) {
            replayed(pane_id, agent);
        }
    }
    start_signal_ticker();
    let mut events = Events {
        pane_id: pane_id.to_string(),
        epoch: epoch.to_string(),
        number,
        stream,
        incoming: Incoming::default(),
        silence: Silence::default(),
        came: false,
        failed: None,
    };
    if let Err(err) = first_line(&mut events.stream, &reply_line(id, Ok(json!({})))) {
        links::Host::end(&mut events, false);
        return closed_is_fine(Err(err));
    }
    drop(slot);
    reserved.run(events)
}

/// The reply to a host, written before its connection is one of `links`.
fn first_line(stream: &mut LocalStream, line: &str) -> io::Result<()> {
    set_local_stream_polling(stream, false)?;
    write_line(stream, line)?;
    set_local_stream_polling(stream, true)
}

/// The connection a host sends its events on.
struct Events {
    pane_id: String,
    epoch: String,
    number: u64,
    stream: LocalStream,
    incoming: Incoming,
    silence: Silence,
    /// Something was read since the connection was last found empty.
    came: bool,
    failed: Option<io::Error>,
}

impl Events {
    fn read(&mut self) -> io::Result<Next> {
        thread_local! {
            static BUF: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0; 64 * 1024]);
        }
        let mut read = 0;
        while is_running() {
            let got = BUF.with_borrow_mut(|buf| {
                let got = poll_local_stream_read_count(&mut self.stream, buf)?;
                if let LocalStreamReadCount::Data(n) = got {
                    self.incoming.add(&buf[..n])?;
                }
                io::Result::Ok(got)
            })?;
            match got {
                LocalStreamReadCount::Closed => return Ok(Next::End),
                LocalStreamReadCount::Data(n) => {
                    self.came = true;
                    read += n;
                    let (pane, epoch) = (&self.pane_id, &self.epoch);
                    self.incoming.lines(|line| ingest(pane, epoch, line));
                    if self.incoming.len() > MAX_EVENT_LINE {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "agent event line is too large",
                        ));
                    }
                    if read >= READ_AT_ONCE {
                        return Ok(Next::Again);
                    }
                }
                LocalStreamReadCount::Pending => {
                    // A newer host took the pane: let this one go (it is
                    // refused when it reconnects, and ends).
                    if superseded(&self.pane_id, &self.epoch) {
                        return Ok(Next::End);
                    }
                    let came = std::mem::take(&mut self.came);
                    if self.silence.looked(came, Instant::now()) {
                        if let Some(agent) = registry().get_mut(&self.pane_id) {
                            if agent.epoch == self.epoch && agent.events_link == self.number {
                                all_said(&self.pane_id, agent);
                            }
                        }
                    }
                    return Ok(Next::Park(self.silence.until()));
                }
            }
        }
        Ok(Next::End)
    }
}

impl links::Host for Events {
    const WRITES: bool = false;
    const EVERY: Duration = PIPE_LOOK;

    fn stream(&self) -> &LocalStream {
        &self.stream
    }

    fn turn(&mut self) -> Next {
        self.read().unwrap_or_else(|err| {
            self.failed = Some(err);
            Next::End
        })
    }

    fn end(&mut self, panicked: bool) {
        note_end(&self.pane_id, self.number, panicked, self.failed.take());
        if let Some(agent) = registry().get_mut(&self.pane_id) {
            // (It may have connected again before this one was seen to end.)
            if agent.epoch == self.epoch && agent.events_link == self.number {
                agent.host_connected = false;
                agent.gate.unlinked();
                publish(&self.pane_id, agent);
            }
        }
    }
}

/// Why a host's connection ended, if that is worth a line.
fn note_end(pane: &str, number: u64, panicked: bool, failed: Option<io::Error>) {
    if panicked {
        tracing::error!(pane, number, "a host's connection ended: its turn panicked");
    }
    if let Some(err) = failed.filter(|err| !is_connection_closed_error(err)) {
        tracing::warn!(pane, number, %err, "a host's connection failed");
    }
}

fn ingest(pane_id: &str, epoch: &str, line: &str) {
    let Some((seq, msg)) = deck_agent::parse_event_line(line.trim()) else {
        return;
    };
    // All that takes time is made before the lock: the event's texts, its
    // hashes, and the lines for whoever listens.
    let text: Arc<str> = msg.to_string().into();
    let facts = Facts::of(&msg);
    let line = (SUBSCRIBERS.load(Ordering::Relaxed) > 0)
        .then(|| Arc::from(event_line(pane_id, epoch, seq, &text)));
    let drawn = watch::any().then(|| deck_agent::chat::event_line(seq, &msg));
    let mut guard = registry();
    let reg: &mut Registry = &mut guard;
    let Some(agent) = reg.agents.get_mut(pane_id) else {
        return;
    };
    // A reconnecting host replays its buffer: skip what is already here.
    if agent.epoch != epoch || agent.last_seq.is_some_and(|last| seq <= last) {
        return;
    }
    agent.last_seq = Some(seq);
    agent.fates.heard(&msg);
    if let Some(id) = deck_agent::closed_request_id(&msg) {
        agent.answered.remove(id);
        agent.answers.forget(id);
    }
    if agent.gate.is_ours(seq) {
        agent.echoes.heard(&msg);
        if msg.get("state").and_then(Value::as_str) == Some("upgrade_refused") {
            tracing::info!(
                pane = pane_id,
                "a host waits with its upgrade: a message is not taken yet"
            );
            agent.upgrade_refused = true;
            // Its connection may have stopped waiting for the answer.
            if let Some(number) = agent.inbox.number() {
                links::wake(number);
            }
        }
    }
    agent.backlog.push_text(seq, &msg, text.clone());
    let session = agent.tracker.session_id.clone();
    // Nothing more follows in the conversation of before.
    let left = agent.tracker.leaves(&msg);
    agent.owed.observe(left, &msg);
    if agent.owed.held.is_some() && left {
        tell_held(pane_id, agent);
        crate::api::orchestra::store().settle(pane_id);
    }
    let changed = agent.tracker.observe_at(seq, &msg, facts);
    if changed.is_some_and(|status| status != deck_agent::Status::Idle) {
        // Counted from now on, so its slot is not.
        crate::api::orchestra::store().slot_over(pane_id);
    }
    agent.last_activity_ms = now_ms();
    agent.heard = Some(Instant::now());
    crate::api::usage::heard(
        crate::api::usage::Heard {
            sess: agent.tracker.session_id.as_deref(),
            before: session.as_deref(),
            prov: agent.provider.as_deref(),
            epoch,
            seq,
            cons: &|| cons_of(pane_id, agent.started_by.as_deref()),
        },
        &msg,
    );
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
    if deck_agent::owed::went_on(&msg) {
        // No second line that makes it go on.
        crate::api::orchestra::store().resumed(pane_id);
    }
    // As a worker: what its owner is to hear of.
    note_worker(pane_id, agent, seq, &msg, changed);
    let dropped = deck_agent::message_ids(&msg, "dropped");
    let unsure = deck_agent::message_ids(&msg, "unsure");
    if !dropped.is_empty() || !unsure.is_empty() {
        let mut lost = crate::api::orchestra::store();
        lost.signals_lost(pane_id, Some(&unsure));
        // (A signal is sent again: nothing of this worker's is missing.)
        let signals = lost.signals_lost(pane_id, Some(&dropped));
        drop(lost);
        if dropped.iter().any(|id| !signals.contains(id)) {
            note_dropped(pane_id, agent, seq, &msg);
        }
    }
    if agent.owed.held.is_some() {
        reg.holding.insert(pane_id.to_string());
    }
    if !agent.subscribers.is_empty() {
        // (The first one may have come after the look above.)
        let line = line.unwrap_or_else(|| event_line(pane_id, epoch, seq, &text).into());
        agent.broadcast(&line);
    }
    for watcher in &agent.watchers {
        match &drawn {
            Some(Some(line)) => watcher.push(line.clone()),
            Some(None) => {}
            None => watcher.renew(),
        }
    }
    // A `claude` started on the new login after a switch: go on with the
    // turn the limit cut, once.
    let running = msg.get("type").and_then(Value::as_str) == Some("deck_host")
        && msg.get("state").and_then(Value::as_str) == Some("running");
    if let Some(account) = msg.get(deck_agent::ASKED).and_then(Value::as_str) {
        agent.asked = Some(account.into());
    }
    if running || deck_agent::host_exited(&msg) {
        agent.account = None;
    } else if let Some(account) = msg.get("account_id") {
        agent.account = account.as_str().map(str::to_string);
    }
    if running {
        agent.provider = msg["provider"].as_str().map(str::to_string);
        runs::came_up(pane_id, agent.tracker.session_id.as_deref());
    }
    if running && agent.owed.continue_pending {
        agent.owed.continue_pending = false;
        go_on(pane_id, agent);
    }
    // (What a host took over says nothing about the login it runs on.)
    let ours = deck_agent::handover::origin(&msg).is_none();
    // (Nor does what an earlier server heard say that it works now.)
    hands::heard(pane_id, &msg, ours && agent.login.is_news(seq));
    let refusal = ours
        .then(|| agent.login.observe(seq, &msg, &agent.tracker.meter))
        .flatten();
    // (Those are of the machine's Claude login.)
    let refusal = refusal.filter(|_| agent.provider.is_none());
    let fault = hands::fault_of(&msg).filter(|_| ours);
    let until = agent.tracker.meter.account_resets_at;
    let until = until.map(|s| s.saturating_mul(1000));
    let runs_on = agent.account.clone().filter(|_| agent.provider.is_some());
    // AUTO-SWITCH has already moved the machine: this turn goes on there.
    if ours && deck_agent::meter::limit_reached(&msg).is_some() && agent.login.left_behind() {
        agent.owed.continue_pending = true;
    }
    if msg.get("type").and_then(Value::as_str) == Some("result") {
        if agent.tracker.meter.api_failed && !agent.owed.late {
            schedule_api_retry(agent);
        } else {
            agent.api_retries = 0;
        }
    }
    let same_session = agent.tracker.session_id == session;
    if changed == Some(deck_agent::Status::Idle) {
        agent.idle_ms = now_ms();
    }
    if !same_session || changed == Some(deck_agent::Status::Idle) {
        read_last_reply(pane_id, agent);
    }
    // A host that never pauses is not waited for longer than its signals are.
    if now_ms().saturating_sub(agent.linked_ms) >= SETTLE_MS {
        all_said(pane_id, agent);
    } else if agent.gate.reached(seq) {
        replayed(pane_id, agent);
    }
    // The words of a reply as they come change nothing in the record.
    let words = msg.get("type").and_then(Value::as_str) == Some("stream_event");
    if !words || changed.is_some() || !same_session {
        publish(pane_id, agent);
    }
    if is_result || changed.is_some() {
        release_results(reg);
        pump_signals(reg);
    }
    drop(guard);
    if let (Some(account), Some("limit")) = (&runs_on, fault) {
        crate::api::accounts::provider_limit(account, until);
    }
    if let Some(fault) = fault {
        hands::refused(pane_id, fault, until, msg["session_id"].as_str());
    }
    if let Some(refusal) = refusal {
        crate::api::accounts::note_limit(refusal.account, refusal.until_ms);
    }
}

/// Numbers for the connections of hosts and subscribers.
static LINKS: AtomicU64 = AtomicU64::new(1);

/// The host's command connection: write operations to it as they come.
/// `outdated`: it is of another build, and replaces itself when asked;
/// `whole`: it drops a last line without its line break; `leaves`: it can be
/// asked to leave what it has.
fn inbox(
    id: &str,
    pane_id: &str,
    epoch: &str,
    (outdated, whole, leaves): (bool, bool, bool),
    stream: LocalStream,
    slot: Option<Place>,
) -> io::Result<()> {
    let number = LINKS.fetch_add(1, Ordering::Relaxed);
    let reserved = links::reserve(number);
    let unlimited = outdated && !crate::api::policy::book(None).off();
    let rx = {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        agent.adopt(pane_id, epoch);
        agent.host_current = !outdated;
        if unlimited {
            agent.unlimited_ms.get_or_insert(now_ms() + REPLACED_MS);
        }
        agent.leaves = leaves;
        let rx = agent
            .inbox
            .link(number, Box::new(move || links::wake(number)));
        if leave::is_on() {
            leave::ask(pane_id, agent);
        }
        agent.reopen();
        publish(pane_id, agent);
        rx
    };
    let mut orders = Orders {
        pane_id: pane_id.to_string(),
        epoch: epoch.to_string(),
        number,
        whole,
        stream,
        rx,
        courier: Courier::new(outdated),
        out: None,
        unsent: None,
        failed: None,
    };
    let reply = reply_line(id, Ok(json!({ "whole_lines": true })));
    if let Err(err) = first_line(&mut orders.stream, &reply) {
        links::Host::end(&mut orders, false);
        return closed_is_fine(Err(err));
    }
    drop(slot);
    reserved.run(orders)
}

/// The connection a host gets its orders on.
struct Orders {
    pane_id: String,
    epoch: String,
    number: u64,
    whole: bool,
    stream: LocalStream,
    rx: mpsc::Receiver<Order>,
    courier: Courier,
    /// What is on its way: nothing goes before its end.
    out: Option<(Order, Sending)>,
    unsent: Option<Order>,
    failed: Option<io::Error>,
}

impl Orders {
    fn write(&mut self) -> io::Result<Next> {
        loop {
            if let Some((_, sending)) = &mut self.out {
                match sending.go(&mut self.stream, Instant::now()) {
                    Ok(true) => self.out = None,
                    Ok(false) => return Ok(Next::Park(Some(sending.until()))),
                    Err(unsent) => return Err(self.broke_off(unsent)),
                }
            }
            // First the channel, then the registry (`next_order`): whoever
            // takes this one's place is seen by one of them.
            let gone = loop {
                match self.rx.try_recv() {
                    Ok(order) => self.courier.take(order),
                    Err(mpsc::TryRecvError::Empty) => break false,
                    Err(mpsc::TryRecvError::Disconnected) => break true,
                }
            };
            let order = next_order(&mut self.courier, &self.pane_id, self.number)?;
            let Some(order) = order else {
                let end = gone || !is_running() || polled_stream_peer_closed(&mut self.stream)?;
                let pause = self.courier.pause().map(|p| Instant::now() + p);
                return Ok(if end { Next::End } else { Next::Park(pause) });
            };
            let sending = Sending::new(&order.line);
            self.out = Some((order, sending));
        }
    }

    /// The line on its way does not get to its end.
    fn broke_off(&mut self, unsent: Unsent) -> io::Error {
        if let Some((order, _)) = self.out.take().filter(|_| unsent.is_lost(self.whole)) {
            let mut reg = registry();
            if let Some(agent) = reg.get_mut(&self.pane_id).filter(|a| a.epoch == self.epoch) {
                not_written(agent, &order);
            }
            self.unsent = Some(order);
        }
        unsent.err
    }
}

impl links::Host for Orders {
    const WRITES: bool = true;
    const EVERY: Duration = HOST_WAIT;

    fn stream(&self) -> &LocalStream {
        &self.stream
    }

    fn turn(&mut self) -> Next {
        self.write().unwrap_or_else(|err| {
            self.failed = Some(err);
            Next::End
        })
    }

    fn end(&mut self, panicked: bool) {
        // The server stops in the middle of a line.
        if let Some((_, sending)) = &self.out {
            let unsent = sending.unsent(io::ErrorKind::ConnectionAborted.into());
            self.broke_off(unsent);
        }
        note_end(&self.pane_id, self.number, panicked, self.failed.take());
        if let Some(agent) = registry().get_mut(&self.pane_id) {
            // (Nobody sends here any more: that takes the registry.)
            let unsent = (self.unsent.take().into_iter())
                .chain(std::mem::take(&mut self.courier).rest())
                .chain(self.rx.try_iter());
            let same_host = agent.epoch == self.epoch;
            agent.inbox.unlink(self.number, unsent.collect(), same_host);
        }
    }
}

/// So long an old host has to be replaced (the courier asks it to, once it is
/// quiet) before the user hears that it works without the policy.
const REPLACED_MS: u64 = 15_000;

/// The next order for the host's connection `number`, noted as written: what
/// the host says of it may come before the write returns. An error when
/// another connection has its place.
fn next_order(courier: &mut Courier, pane_id: &str, number: u64) -> io::Result<Option<Order>> {
    let mut reg = registry();
    let agent = reg
        .get_mut(pane_id)
        .filter(|a| a.inbox.number() == Some(number))
        .ok_or(io::ErrorKind::ConnectionAborted)?;
    let now = now_ms();
    if std::mem::take(&mut agent.upgrade_refused) {
        courier.refused(now);
    }
    if agent.unlimited_ms.is_some_and(|at| now >= at) {
        agent.unlimited_ms = Some(u64::MAX);
        let text = "This chat is still on the version before and does not keep to your policy. It is replaced when it is idle; to have it now, reopen its tab.";
        courier.take(Order::new(&Op::Note { text: text.into() }));
    }
    if agent.tracker.status() == deck_agent::Status::Idle {
        let expired = agent.echoes.expire(agent.idle_ms, now);
        if expired > 0 {
            tracing::warn!(
                pane = pane_id,
                expired,
                "claude has not echoed every message of a host of an older build"
            );
        }
    }
    let order = courier.next(now, agent.view(now));
    if let Some(order) = &order {
        if let OrderKind::Answer(id) = &order.kind {
            agent.answers.sent(id, agent.events_link, number);
        }
        // (A host of this build keeps them itself.)
        if let Some(words) = order.words.clone().filter(|_| !agent.host_current) {
            agent.echoes.sent(words, now);
        }
    }
    Ok(order)
}

fn not_written(agent: &mut Agent, order: &Order) {
    if let OrderKind::Answer(id) = &order.kind {
        agent.answers.forget(id);
    }
    if let Some(words) = &order.words {
        agent.echoes.not_sent(words);
    }
}

/// Writes what comes until the peer goes, the other end is dropped or
/// the server stops; looks for the first and the last every `quiet`.
fn pump(
    lines: &Lines,
    client: &Client,
    quiet: Duration,
    stream: &mut LocalStream,
    running: &AtomicBool,
) -> io::Result<()> {
    loop {
        match lines.next(quiet) {
            Ok((since, line)) => {
                let _writes = client.writes(since, line.len(), None);
                write_line(stream, &line)?;
            }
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
    let (client, lines) = listeners::listener();
    let known = Client::new();
    let number = LINKS.fetch_add(1, Ordering::Relaxed);
    SUBSCRIBERS.fetch_add(1, Ordering::Relaxed);
    let (head, current, replay) = {
        let mut reg = registry();
        let agent = reg.entry(pane_id.to_string()).or_default();
        let after = if epoch == Some(agent.epoch.as_str()) {
            after_seq
        } else {
            None
        };
        agent.subscribers.push((number, client));
        (
            agent.summary(pane_id),
            agent.epoch.clone(),
            agent.backlog.since(after),
        )
    };
    let result = (|| {
        set_local_stream_polling(stream, false)?;
        write_line(stream, &reply_line(id, Ok(head)))?;
        let began = Instant::now();
        for e in &replay {
            let line = event_line(pane_id, &current, e.seq, &e.msg);
            let _writes = known.writes(began, line.len(), None);
            write_line(stream, &line)?;
        }
        drop(replay);
        pump(&lines, &known, Duration::from_secs(1), stream, running)
    })();
    SUBSCRIBERS.fetch_sub(1, Ordering::Relaxed);
    {
        let mut reg = registry();
        if let Some(agent) = reg.get_mut(pane_id) {
            agent.subscribers.retain(|(n, _)| *n != number);
            // It was here only for them: no host ever came.
            if agent.epoch.is_empty() && agent.subscribers.is_empty() {
                reg.remove(pane_id);
            }
        }
    }
    closed_is_fine(result)
}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn a_chat_that_works_without_the_policy_says_so_once() {
        let pane = "p-unlimited";
        let _rx = {
            let mut reg = registry();
            let agent = reg.entry(pane.to_string()).or_default();
            agent.adopt(pane, "1-1");
            agent.unlimited_ms = Some(now_ms() + 60_000);
            agent.inbox.link(7, Box::new(|| {}))
        };
        let mut courier = Courier::new(true);
        // Something runs in it: it cannot be replaced.
        let mut next = || {
            if let Some(agent) = registry().get_mut(pane) {
                let runs = json!({ "type": "system", "subtype": "init", "session_id": "s" });
                agent.tracker.observe(&runs);
            }
            next_order(&mut courier, pane, 7).unwrap()
        };
        assert_eq!(next(), None, "it has its time to be replaced");
        registry().get_mut(pane).unwrap().unlimited_ms = Some(1);
        let told = next().unwrap();
        assert!(told.line.contains("\"note\"") && told.line.contains("policy"));
        assert_eq!(next(), None);
        // The next host has nothing of it.
        let mut reg = registry();
        reg.get_mut(pane).unwrap().adopt(pane, "1-2");
        assert_eq!(reg.get(pane).unwrap().unlimited_ms, None);
        reg.remove(pane);
    }

    #[test]
    fn a_message_before_the_host_named_its_conversation_is_told_to_the_usage() {
        let agent = Agent::default();
        assert_eq!(agent.tracker.session_id, None);
        let id = "00000000-0000-4000-8000-000000000001";
        let mut op = Op::from_request("send", &json!({ "text": "do", "uuid": id })).unwrap();
        let from = From::Person(None);
        let told = origin_of("p-none", &agent, &mut op, from, true).unwrap();
        assert_eq!(
            (told.msg.as_str(), told.sess.as_str(), told.review),
            (id, "", true)
        );
    }

    #[test]
    fn an_old_chat_holds_the_login_only_where_a_rule_may_bind_it() {
        let works = ["p-1".to_string()];
        assert_eq!(is_asked(Some(&works), "p-2", false), Ok(false));
        assert_eq!(is_asked(Some(&works), "p-1", true), Ok(true));
        assert!(is_asked(Some(&works), "p-1", false).is_err());
        assert!(is_asked(None, "p-2", false).is_err(), "with a policy");
    }
}

/// The way of an order from a client to a host, over a real connection.
#[cfg(test)]
mod order_tests {
    use std::io::{BufRead as _, BufReader};

    use interprocess::local_socket::traits::{ListenerExt as _, Stream as _};

    use super::*;
    use crate::ipc::{bind_local_listener, connect_local_stream};

    /// The two ends of a host's order connection.
    struct Line {
        orders: Orders,
        host: BufReader<LocalStream>,
    }

    impl Line {
        fn open(pane: &str, epoch: &str) -> Line {
            let number = LINKS.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("deck-orders-{}-{number}.sock", std::process::id()));
            let listener = bind_local_listener(&path).unwrap();
            let host = connect_local_stream(&path).unwrap();
            // An order that does not come fails the test. (Not on Windows.)
            let _ = host.set_recv_timeout(Some(Duration::from_secs(10)));
            let mut stream = listener.incoming().next().unwrap().unwrap();
            let _ = std::fs::remove_file(&path);
            set_local_stream_polling(&mut stream, true).unwrap();
            let mut reg = registry();
            let agent = reg.entry(pane.to_string()).or_default();
            agent.adopt(pane, epoch);
            agent.host_current = true;
            let orders = Orders {
                pane_id: pane.into(),
                epoch: epoch.into(),
                number,
                whole: true,
                stream,
                rx: agent.inbox.link(number, Box::new(|| {})),
                courier: Courier::new(false),
                out: None,
                unsent: None,
                failed: None,
            };
            Line {
                orders,
                host: BufReader::new(host),
            }
        }

        /// The next line the host reads, once the server wrote what it has.
        fn next(&mut self) -> String {
            links::Host::turn(&mut self.orders);
            assert!(self.orders.failed.is_none(), "{:?}", self.orders.failed);
            let mut line = String::new();
            self.host.read_line(&mut line).unwrap();
            line
        }

        /// The connection breaks.
        fn cut(self) {
            let Line { mut orders, host } = self;
            drop(host);
            links::Host::end(&mut orders, false);
        }
    }

    fn say(pane: &str, text: &str) -> Reply {
        operation("send", pane, &json!({ "text": text }))
    }

    fn forget(pane: &str) {
        registry().remove(pane);
    }

    #[test]
    fn a_command_sent_twice_reaches_the_host_once() {
        let pane = "p-order-once";
        let mut line = Line::open(pane, "1-1");
        let epoch = crate::api::node::hub().epoch.clone();
        let op = json!({ "id": "order-once", "epoch": epoch, "ops": ops().count() });
        let text = json!({ "text": "first" });
        let reply = command(&op, "send", pane, &text);
        assert_eq!(reply["result"]["queued"], false, "{reply}");
        // Its reply was lost, and the client asks again.
        let again = command(&op, "send", pane, &text);
        assert_eq!(again["result"]["queued"], false, "{again}");
        // One for the server before this one is not done at all.
        let old = json!({ "id": "order-old", "epoch": "before", "ops": 0 });
        let refused = command(&old, "send", pane, &json!({ "text": "old" }));
        assert_eq!(refused["error"]["code"], "other_epoch");
        say(pane, "second").unwrap();
        assert!(line.next().contains("first"));
        assert!(line.next().contains("second"));
        forget(pane);
    }

    // (A pipe of Windows waits for its reader instead of taking a part.)
    #[cfg(unix)]
    #[test]
    fn what_a_cut_connection_did_not_deliver_comes_first_in_the_next() {
        let pane = "p-order-cut";
        let mut line = Line::open(pane, "1-1");
        say(pane, "delivered").unwrap();
        assert!(line.next().contains("delivered"));
        // More than a connection holds: it breaks in the middle of the line.
        let long = format!("cut {}", "x".repeat(4 << 20));
        say(pane, &long).unwrap();
        links::Host::turn(&mut line.orders);
        assert!(line.orders.out.is_some(), "it is on its way");
        say(pane, "behind it").unwrap();
        line.cut();
        assert_eq!(say(pane, "nobody there").unwrap()["queued"], true);

        // The pane has another host now, and the old one comes back too late.
        let mut line = Line::open(pane, "2-2");
        assert!(superseded(pane, "1-1") && !superseded(pane, "2-2"));
        let writes = std::thread::spawn({
            let mut host = line.host;
            move || {
                let mut read = || {
                    let mut l = String::new();
                    host.read_line(&mut l).unwrap();
                    l
                };
                [read(), read(), read()]
            }
        });
        while !writes.is_finished() {
            links::Host::turn(&mut line.orders);
            std::thread::sleep(Duration::from_millis(1));
        }
        let read = writes.join().unwrap();
        assert!(read[0].contains(&long), "whole, and before the others");
        assert!(read[1].contains("behind it"));
        assert!(read[2].contains("nobody there"));
        forget(pane);
    }

    /// An open question of the host (HOLD), and its close.
    fn asks(pane: &str, seq: u64) {
        let msg = json!({ "type": "control_request", "request_id": "r-1",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } });
        ingest(pane, "1-1", &json!({ "seq": seq, "msg": msg }).to_string());
    }

    fn answers(pane: &str) -> Reply {
        let response = json!({ "behavior": "allow", "updatedInput": {} });
        let params = json!({ "request_id": "r-1", "response": response });
        operation("respond", pane, &params)
    }

    #[test]
    fn an_answer_counts_once_and_is_not_lost_with_its_connection() {
        let pane = "p-order-answer";
        let line = Line::open(pane, "1-1");
        assert_eq!(answers(pane).unwrap_err().0, "already_answered");
        asks(pane, 1);
        answers(pane).unwrap();
        assert_eq!(answers(pane).unwrap_err().0, "already_answered");
        // It was not written yet.
        line.cut();
        let mut line = Line::open(pane, "1-1");
        assert!(line.next().contains("r-1"));
        // The host closes it, and says all again after a cut: it stays closed.
        let closed = json!({ "type": "deck_resolved", "request_id": "r-1" });
        ingest(pane, "1-1", &json!({ "seq": 2, "msg": closed }).to_string());
        asks(pane, 1);
        assert_eq!(answers(pane).unwrap_err().0, "already_answered");
        forget(pane);
    }

    #[test]
    fn an_answer_is_not_for_the_next_host() {
        let pane = "p-order-next-host";
        let line = Line::open(pane, "1-1");
        asks(pane, 1);
        answers(pane).unwrap();
        say(pane, "for whoever comes").unwrap();
        line.cut();
        let mut line = Line::open(pane, "2-2");
        assert!(line.next().contains("for whoever comes"));
        assert!(!registry()[pane].backlog.is_open("r-1"));
        forget(pane);
    }
}
