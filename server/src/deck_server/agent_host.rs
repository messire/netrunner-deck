//! `deck-server agent`: Claude Code without a terminal, in a deck-server pane.
//!
//! Every deck-server pane runs this program directly, with no shell (the
//! server spawns its own executable as `agent`, see `pane.rs`
//! `set_agent_pane_program`; restore after a restart passes `--resume <id>`).
//! The host starts `claude -p` on the stream-json control protocol with
//! pipes, not the pane's terminal, and relays it to the server
//! (`src/api/agent.rs`): every output line goes up as a numbered event, and
//! what Deck asks for (a message, a permission answer, interrupt, model or
//! mode) comes down and is written to `claude`'s stdin. Nothing of Claude
//! Code's console UI exists here; Deck shows the session as a chat.
//!
//! The host also tells the pane what runs in it: it reports itself as agent
//! `deck-claude` (state idle / working / blocked, read from the stream) with
//! the command that resumes the session, so the tree, the sidebar status
//! and restore after a restart work as for any agent.
//!
//! `claude` gets one descriptive paragraph about Netrunner Deck and
//! `deck-server work` (`deck_agent::meter::runtime_prompt`, ADR 0007) and
//! runs without API-key or provider variables, so it can only use the
//! machine's subscription login. A pane opened by `deck-server work start`
//! carries the starting pane in `DECK_WORK_STARTED_BY`; the host tells the
//! server, so `work list` and Deck can show who started it.
//!
//! If `claude` exits, it is started again on the same session (with a
//! growing pause when it keeps failing). If the server hands over to another
//! one (a self-update on Linux) the host reconnects and replays the events it
//! may have missed. If the server stops, it asks its hosts first to leave what
//! they have to the hosts of the next one (`Host::leave`, ADR 0017).

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deck_agent::echoes::{Next, Sends};
use deck_agent::guard;
use deck_agent::handover::{self, Cut, GoOn, Last, Left};
use deck_agent::owed::went_on_note;
use deck_agent::provider::{
    self, asks, catalog, claude, codex, session, Adapter, Call, KitFiles, Launch, Start, Step,
    CLAUDE, CODEX,
};
use deck_agent::{proto, Backlog, Op, Status, Tracker};
use deck_work::files::FileTasks;
use deck_work::gate::{Gate, Says};
use deck_work::policy::bound::{self, Bound};
use deck_work::policy::{strictest, Class, Policy, Who};
use deck_work::task::{Attempt, Fence, StoreError, Task, Tasks};
use deck_work::tree::Tree;
use serde_json::{json, Value};

use crate::ipc::{connect_local_stream, LocalStream};

/// Set in a pane `deck-server work start` opened: the pane that opened it.
pub(crate) const STARTED_BY_ENV: &str = "DECK_WORK_STARTED_BY";
/// Set in a pane that begins on another provider than Claude (ADR 0018). A
/// session that has begun knows its own ([`session::head`]).
pub(crate) const PROVIDER_ENV: &str = "DECK_PROVIDER";
/// Set for a pane that is opened for a task: nothing runs in it before the
/// server said what.
pub(crate) const TASK_ENV: &str = "DECK_TASK";
/// So long the server may take to say it.
const SAYS_WITHIN: Duration = Duration::from_secs(2);
/// So long a tool call waits for ICE and the policy; then it is refused.
const GUARD_WITHIN: Duration = Duration::from_secs(10);

/// The machine name the runtime paragraph gives.
fn server_name() -> String {
    crate::platform::hostname().unwrap_or_else(|| "this machine".into())
}

const USAGE: &str =
    "usage: deck-server agent [--resume SESSION_ID] [--provider NAME] [--model MODEL] [--permission-mode MODE]";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Options {
    resume: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--resume" => options.resume = Some(value()?),
            "--provider" => options.provider = Some(value()?),
            "--model" => options.model = Some(value()?),
            "--permission-mode" => options.permission_mode = Some(value()?),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if let Some(mode) = &options.permission_mode {
        proto::set_permission_mode("check", mode)?;
    }
    Ok(options)
}

fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    now_ns() / 1_000_000
}

pub(crate) fn new_session_id() -> String {
    use sha2::{Digest, Sha256};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = Sha256::new();
    hasher.update(now_ns().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hasher.update(format!("{:p}", &hasher).as_bytes());
    let digest = hasher.finalize();
    let mut seed = [0u8; 16];
    seed.copy_from_slice(&digest[..16]);
    deck_agent::uuid_from_seed(seed)
}

/// What the event stream and the pane report have to agree on.
struct Stream {
    seq: u64,
    /// The last event a server was sent, this one or one before.
    sent: u64,
    backlog: Backlog,
    tracker: Tracker,
    /// The server's event connection, when there is one.
    out: Option<LocalStream>,
}

struct Host {
    pane_id: String,
    socket: std::path::PathBuf,
    epoch: String,
    stream: Mutex<Stream>,
    stdin: Mutex<Option<ChildStdin>>,
    ops: AtomicU64,
    /// The session exists on disk: `claude` must `--resume` it, as it refuses
    /// to create it again. (See `exists`.)
    used: AtomicBool,
    /// A turn has begun under this host.
    turned: AtomicBool,
    session_id: Mutex<String>,
    reports: mpsc::Sender<Status>,
    /// Model / mode changes sent to `claude`, by control request id, with
    /// the note to emit when it confirms them.
    settings: Mutex<HashMap<String, Value>>,
    /// The running `claude`, so a resume or restart can stop it.
    child: Mutex<Option<Child>>,
    /// A restart was asked for: done once `claude` is free.
    restart_pending: AtomicBool,
    /// The current `claude` was stopped on purpose: start the next at once.
    restarting: AtomicBool,
    /// The server was updated while a turn ran: upgrade at the next idle.
    upgrade_pending: AtomicBool,
    /// What this host was started with (kept across an upgrade).
    options: Options,
    /// The chat was told why an upgrade waits.
    upgrade_noted: AtomicBool,
    /// The messages this `claude` has not taken yet: the next one gets them if
    /// this one is stopped or ends.
    sends: Mutex<Sends>,
    /// A thread is about to write what is due of them.
    feeding: AtomicBool,
    /// The user interrupted the turn that runs.
    interrupted: AtomicBool,
    /// The message that goes on with a turn a stop of the server had cut, and
    /// how often in a row that happened: 0 once a turn came to its end.
    going_on: Mutex<(String, u32)>,
    /// This host ends (the server stops, or a newer one runs this pane): no
    /// `claude` is started any more ...
    retired: AtomicBool,
    /// ... and the last one ended, with all it said read.
    over: AtomicBool,
    /// Speaks for the program (ADR 0018). Never held while anything is waited for.
    adapter: Mutex<Box<dyn Adapter>>,
    /// Whose program `adapter` speaks to ...
    speaks: Mutex<String>,
    /// ... and whose is started next: that of the conversation.
    provider: Mutex<String>,
    /// The rest is of other providers than Claude: the conversation as it is kept,
    log: Mutex<session::Log>,
    /// calls the user is asked about,
    cards: Mutex<HashMap<String, Call>>,
    /// and lines that wait for whoever writes.
    owed: Mutex<VecDeque<String>>,
    me: Weak<Host>,
    /// Whether the messages may go to the program, and what decides that (#133).
    gate: Mutex<Gate>,
    policy: Box<dyn Policy>,
    /// Where the policy keeps what a session is bound by.
    bounds: std::path::PathBuf,
    /// The conversation the program itself names, if that is another one: ICE
    /// is asked under it.
    names: Mutex<Option<String>>,
    /// Why no program is started now: none that may have the messages.
    withheld: Mutex<Option<String>>,
    /// The machine's login stays as it is until the program has named its own.
    login: Mutex<Option<std::fs::File>>,
    /// The attempt this chat is (#134), and all that its program started.
    work: Mutex<Option<Work>>,
    /// Its attempt is over: no program runs until somebody says something.
    halted: AtomicBool,
    /// The last attempt that was ended here: no message brings it back.
    ended: Mutex<Option<(String, u32)>>,
    waiting: Mutex<HashMap<String, Call>>,
    running: Mutex<HashMap<String, Call>>,
    /// The provider's account this chat works on, if it has several here.
    account: Mutex<Option<String>>,
    /// The model the pane was opened with is another provider's.
    moved: AtomicBool,
    /// What the server keeps of the tasks, and whether it has any.
    tasks: Written,
    /// The user took another conversation: the attempt here goes on with it.
    chosen: AtomicBool,
    /// The question to the server that has no answer yet.
    question: Mutex<Option<mpsc::Receiver<Replied>>>,
}

/// The connection and the first line of the reply.
type Replied = io::Result<(LocalStream, String)>;

struct Work {
    task: String,
    n: u32,
    token: Fence,
    /// What it gets of the harness; `None`: all, as ever.
    kit: Option<KitFiles>,
    /// On Windows its processes live no longer than this.
    tree: Arc<Tree>,
}

/// Whose turn it is in this pane.
enum Turn {
    /// The chat's own, or that of the attempt in [`Host::work`].
    Runs,
    /// The attempt here is over, and the next one has not begun.
    Rests,
    /// A task's, and the server does not say which attempt's.
    Unknown,
}

fn not_running() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "claude is not running")
}

impl Host {
    fn lock(&self) -> std::sync::MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sends(&self) -> std::sync::MutexGuard<'_, Sends> {
        self.sends.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn going_on(&self) -> std::sync::MutexGuard<'_, (String, u32)> {
        self.going_on.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn adapter(&self) -> std::sync::MutexGuard<'_, Box<dyn Adapter>> {
        self.adapter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lines for the program's input that do this.
    fn lines_for(&self, ops: Vec<provider::Op>) -> Result<Vec<String>, String> {
        let mut adapter = self.adapter();
        let (mut lines, mut more) = (Vec::new(), Step::default());
        for op in &ops {
            let step = adapter.op(op).map_err(|no| no.message)?;
            lines.extend(step.write);
            more.rows.extend(step.rows);
            more.calls.extend(step.calls);
        }
        drop(adapter);
        self.later(more);
        Ok(lines)
    }

    fn speaks(&self) -> String {
        let speaks = self.speaks.lock().unwrap_or_else(PoisonError::into_inner);
        speaks.clone()
    }

    fn provider(&self) -> String {
        let provider = self.provider.lock().unwrap_or_else(PoisonError::into_inner);
        provider.clone()
    }

    fn set_provider(&self, provider: &str) {
        *self.provider.lock().unwrap_or_else(PoisonError::into_inner) = provider.into();
    }

    fn cards(&self) -> std::sync::MutexGuard<'_, HashMap<String, Call>> {
        self.cards.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the conversations of other providers are kept.
    fn sessions(&self) -> std::path::PathBuf {
        self.socket.with_file_name("sessions")
    }

    /// Whose the conversation on disk is.
    fn provider_of(&self, session: &str) -> String {
        session::head(&self.sessions(), session).map_or(CLAUDE.into(), |h| h.provider)
    }

    /// The chat goes on with that conversation, on the account it was on.
    fn goes_on_with(&self, session: &str) {
        self.set_provider(&self.provider_of(session));
        let head = session::head(&self.sessions(), session);
        *self.account() = head.and_then(|h| h.account);
    }

    /// Does what an adapter wants beside lines that are written at once. On
    /// its own thread: whoever calls may hold what this waits for.
    fn later(&self, step: Step) {
        if step == Step::default() {
            return;
        }
        let Some(host) = self.me.upgrade() else {
            return;
        };
        let mut owed = self.owed.lock().unwrap_or_else(PoisonError::into_inner);
        owed.extend(step.write);
        drop(owed);
        std::thread::spawn(move || {
            {
                let mut stdin = host.stdin.lock().unwrap_or_else(PoisonError::into_inner);
                let mut owed = host.owed.lock().unwrap_or_else(PoisonError::into_inner);
                let lines: Vec<String> = owed.drain(..).collect();
                drop(owed);
                if let Some(pipe) = stdin.as_mut() {
                    let _ = write_all_lines(pipe, &lines);
                }
            }
            for row in &step.rows {
                if let Ok(msg) = serde_json::from_str(&host.kept(row)) {
                    host.hear(msg);
                }
            }
            for call in step.calls {
                host.decide(call);
            }
        });
    }

    /// The rows for a line of the program. Those of Claude are its own lines.
    fn rows(&self, step: Step) -> Vec<String> {
        let rows = step.rows;
        self.later(Step {
            rows: Vec::new(),
            ..step
        });
        rows.iter().map(|row| self.kept(row)).collect()
    }

    /// A row of another provider goes to disk; `claude` does that itself.
    fn kept(&self, row: &str) -> String {
        if self.speaks() == CLAUDE {
            return row.into();
        }
        let Ok(msg) = serde_json::from_str::<Value>(row) else {
            return row.into();
        };
        let began = msg["type"] == "system" && msg["subtype"] == "init";
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        // (Everybody else knows it by Deck's name, also when it is not kept.)
        let mut plain = msg.clone();
        if began {
            plain["session_id"] = json!(self.session());
        }
        let kept = log.row(msg, now_ms());
        drop(log);
        match kept {
            Ok(msg) => {
                if began {
                    self.used.store(true, Ordering::Relaxed);
                }
                msg.to_string()
            }
            Err(err) => {
                let text = format!("this conversation is not kept: {err}");
                self.emit(proto::host_state("log", Some(&text)));
                plain.to_string()
            }
        }
    }

    /// What the server says of a tool call; `None`: it is away.
    fn verdict(&self, call: &Call, within: Duration) -> Option<Value> {
        // A second for the answer to come back.
        let until = deck_accounts::now_ms() + within.as_millis() as u64 - 1000;
        let asked = json!({ "id": "deck-agent:guard", "method": "deck.guard.check", "params": {
            "pane_id": self.pane_id, "tool_name": call.tool, "tool_input": call.input,
            "cwd": call.cwd, "session_id": self.session(),
            "mark": self.mark(), "tool_use_id": call.id, "until_ms": until } });
        // (It may hang: beside this, which waits for so long.)
        let (tx, rx) = mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || tx.send(said_to(&socket, &asked)));
        rx.recv_timeout(within).unwrap_or_else(|_| {
            Some(match guard::unanswered(&call.tool) {
                Some(no) => json!({ "decision": "deny", "reason": no.reason, "silent": true }),
                None => json!({}),
            })
        })
    }

    /// The mark of the attempt that works here, as its processes have it.
    fn mark(&self) -> Option<String> {
        let work = self.work();
        let data = self.socket.with_file_name("");
        let of = |w: &Work| deck_work::task::mark(&data, &w.task, w.n, &w.token);
        work.as_ref().map(of)
    }

    /// The server hears of an attempt's call that it did not run after all.
    fn not_run(&self, call: Call) {
        self.ended_so(call, json!({ "refused": true }));
    }

    /// The server hears how a call of an attempt ended.
    fn ended_so(&self, call: Call, how: Value) {
        let Some(mark) = self.mark() else {
            return;
        };
        let mut told =
            json!({ "id": "deck-agent:guard", "method": "deck.guard.ended", "params": how });
        told["params"]["mark"] = json!(mark);
        told["params"]["tool_name"] = json!(call.tool);
        told["params"]["tool_input"] = call.input;
        told["params"]["tool_use_id"] = json!(call.id);
        let socket = self.socket.clone();
        std::thread::spawn(move || said_to(&socket, &told));
    }

    /// The calls of an attempt that wait for the user, by the request's id.
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, Call>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The calls of an attempt that were let go, by their id. Claude's own tell
    /// their end by the hook.
    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<String, Call>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn goes(&self, call: &Call) {
        if self.speaks() != CLAUDE && self.work().is_some() {
            self.running().insert(call.id.clone(), call.clone());
        }
    }

    /// `msg` was told: is it how a call ended, or the end of all?
    fn calls_ended(&self, msg: &Value) {
        let blocks = msg["message"]["content"].as_array().into_iter().flatten();
        for block in blocks.filter(|b| b["type"] == "tool_result") {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            let codex = self.speaks() == CODEX;
            let its = |call: &String| call == id || codex && codex::ends(id, call);
            let ended: Vec<Call> = {
                let mut running = self.running();
                let ids: Vec<String> = running.keys().filter(|c| its(c)).cloned().collect();
                ids.iter().filter_map(|id| running.remove(id)).collect()
            };
            let said = json!({ "is_error": block["is_error"], "stdout": block["content"] });
            for call in ended {
                if let Some(how) = guard::ended("PostToolUse", &call.input, &said) {
                    let how = json!({ "ok": how.ok, "left": how.left, "url": how.url });
                    self.ended_so(call, how);
                }
            }
        }
        if msg["type"] == "result" || deck_agent::host_exited(msg) {
            // What became of these nobody said.
            let open = std::mem::take(&mut *self.running());
            for call in open.into_values() {
                self.ended_so(call, json!({ "left": true }));
            }
        }
    }

    /// `msg` was told, and `open` are the cards since. One that went with an
    /// interrupt, a turn or the program had no answer: its call did not run.
    fn cards_left(&self, msg: &Value, open: &[String]) {
        let request = &msg["request"];
        if let Some(id) = open.iter().find(|id| msg["request_id"] == ***id) {
            if request["subtype"] == "can_use_tool" && self.work().is_some() {
                let call = Call {
                    id: request["tool_use_id"].as_str().unwrap_or(id).into(),
                    tool: request["tool_name"].as_str().unwrap_or_default().into(),
                    input: request["input"].clone(),
                    cwd: None,
                };
                self.waiting().insert(id.clone(), call);
            }
        }
        let mut waiting = self.waiting();
        let gone: Vec<String> = waiting
            .keys()
            .filter(|id| !open.contains(id))
            .cloned()
            .collect();
        let gone: Vec<Call> = gone.iter().filter_map(|id| waiting.remove(id)).collect();
        drop(waiting);
        // (Another hook may have answered one that `claude` takes back.)
        let over = msg["type"] == "result"
            || deck_agent::host_exited(msg)
            || self.interrupted.load(Ordering::Relaxed);
        if over && msg["type"] != "deck_resolved" {
            gone.into_iter().for_each(|call| self.not_run(call));
        }
    }

    /// A tool call that the program waits with: ICE first, then the user.
    fn decide(&self, call: Call) {
        let verdict = self.verdict(&call, GUARD_WITHIN);
        let mode = self.current_settings().1;
        let answer = match asks::goes(verdict.as_ref(), mode.as_deref(), &call.tool) {
            asks::Goes::Now => {
                self.goes(&call);
                provider::Answer::Allow { input: None }
            }
            asks::Goes::No(why) => {
                // (The server may have let it go: this mode does not, or its
                // answer came too late.)
                if verdict.is_none_or(|v| v["decision"] != "deny" || v["silent"] == true) {
                    self.not_run(call.clone());
                }
                provider::Answer::Deny { why }
            }
            asks::Goes::Card => {
                let card = asks::card(&call);
                self.cards().insert(call.id.clone(), call);
                self.emit(card);
                return;
            }
        };
        let call = call.id;
        let lines = self.lines_for(vec![provider::Op::Answer { call, answer }]);
        let told = lines.and_then(|l| self.write_stdin(&l).map_err(|e| e.to_string()));
        if let Err(err) = told {
            self.emit(proto::host_state(
                "log",
                Some(&format!("not answered: {err}")),
            ));
        }
    }

    /// Why the provider cannot do it.
    fn lacks(&self, op: &Op) -> Option<String> {
        let provider = self.provider();
        if provider == CLAUDE {
            return None;
        }
        let can = catalog::can(&provider);
        can.need(&provider, asks::needs(op)?)
            .err()
            .map(|no| no.message)
    }

    /// Whether it takes a message now.
    fn takes(&self, idle: bool) -> bool {
        use deck_agent::provider::{Ability, Able};
        let speaks = self.speaks();
        idle || speaks == CLAUDE || catalog::can(&speaks).get(Ability::Steer) == Able::Yes
    }

    /// Another provider than Claude: its program says nothing of a change that
    /// it took, so that is noted once it is written.
    fn apply_other(&self, op: &Op, n: u64) -> Result<(), String> {
        let ops = asks::ops(op, n, &self.cards())?;
        for one in ops {
            let note = match &one {
                provider::Op::Model(model) => {
                    let model = Some(model.as_str()).filter(|m| !m.is_empty());
                    Some(proto::settings(Some(model), None))
                }
                provider::Op::Mode(mode) => Some(proto::settings(None, Some(mode))),
                _ => None,
            };
            let interrupts = matches!(one, provider::Op::Interrupt { .. });
            let lines = self.lines_for(vec![one])?;
            let told = match interrupts {
                true => self.interrupt(&lines),
                false => self.write_stdin(&lines),
            };
            told.map_err(|e| e.to_string())?;
            if let Some(note) = note {
                self.emit(note);
            }
        }
        if let Op::Respond { request_id, .. } = op {
            self.cards().remove(request_id);
        }
        Ok(())
    }

    /// What the program said, for everybody.
    fn hear(&self, msg: Value) {
        // Before a turn's end is known: a message that waits is taken
        // now. And only when a turn is known to run is its message
        // taken. So nobody stops `claude` in between.
        self.sends().alive(now_ms());
        let said = msg.clone();
        self.emit(msg);
        let (stopped, unsure) = {
            let mut sends = self.sends();
            (sends.is_stopped(&said), sends.heard(&said))
        };
        if stopped {
            self.interrupted.store(true, Ordering::Relaxed);
        }
        self.feed_when_ready();
        self.note_unsure(&unsure);
    }

    /// Numbers one event, keeps it for replay and sends it to the server.
    fn emit(&self, mut msg: Value) {
        if msg["type"] == "result" && handover::origin(&msg).is_none() {
            msg["deck_at"] = now_ms().into();
        }
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        let changed = s.tracker.observe(&msg);
        deck_agent::stamp_reply(&mut msg, &s.tracker);
        s.backlog.push(seq, &msg);
        let open = s.tracker.open_requests();
        let open: Vec<String> = open.into_iter().map(str::to_string).collect();
        if changed == Some(Status::Working) {
            self.used.store(true, Ordering::Relaxed);
            self.turned.store(true, Ordering::Relaxed);
        }
        let ended = msg["type"] == "result";
        self.cards_left(&msg, &open);
        self.calls_ended(&msg);
        // (`claude` also writes a line of the user's that says it was interrupted.)
        let taken = deck_agent::is_user_turn(&msg) && msg["isReplay"] == true;
        if ended || taken {
            self.interrupted.store(false, Ordering::Relaxed);
        }
        if ended && handover::origin(&msg).is_none() {
            self.going_on().1 = 0;
        }
        let line = deck_agent::event_line(seq, &msg);
        // The pane's command to come back names them.
        let set = (msg["type"] == "deck_settings").then(|| s.tracker.status());
        if let Some(out) = s.out.as_mut() {
            if write_line(out, &line).is_ok() {
                s.sent = seq;
            } else {
                s.out = None;
            }
        }
        drop(s);
        if let Some(status) = changed.or(set) {
            let _ = self.reports.send(status);
        }
        if let Some(status) = changed {
            if self.retired.load(Ordering::Relaxed) {
                return;
            }
            if status == Status::Idle && self.upgrade_pending.swap(false, Ordering::Relaxed) {
                self.upgrade_unless_owed();
            }
            if status == Status::Idle {
                self.restart_when_free();
            }
        }
    }

    /// Stops the running `claude`; the main loop starts the next one at once.
    fn stop_claude(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(child) = child.as_mut() {
            self.restarting.store(true, Ordering::Relaxed);
            let _ = child.kill();
        }
    }

    /// Does the restart that was asked for, if `claude` is idle and takes no
    /// message now. Asked again at every idle and every second.
    fn restart_when_free(&self) {
        if !self.restart_pending.load(Ordering::Relaxed) {
            return;
        }
        // Held until it is stopped, so nothing is sent to it meanwhile. (Not
        // waited for: whoever writes may need its output read first.)
        let _stdin = match self.stdin.try_lock() {
            Ok(stdin) => stdin,
            Err(TryLockError::Poisoned(err)) => err.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        let runs = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if runs && self.idle() && self.sends().may_stop(now_ms()) {
            self.restart_pending.store(false, Ordering::Relaxed);
            self.stop_claude();
        }
    }

    fn idle(&self) -> bool {
        self.lock().tracker.status() == Status::Idle
    }

    /// The model and permission mode the conversation has now (changed in
    /// the chat, or as it started), so a new `claude` keeps them: after a
    /// restart (account switch, resume) or an upgrade.
    fn current_settings(&self) -> (Option<String>, Option<String>) {
        let s = self.lock();
        let model = s
            .tracker
            .model
            .clone()
            .or_else(|| self.options.model.clone())
            .filter(|m| !self.moved.load(Ordering::Relaxed) || s.tracker.model.as_ref() == Some(m));
        let mode = s
            .tracker
            .permission_mode
            .clone()
            .or_else(|| self.options.permission_mode.clone());
        (model, mode)
    }

    fn session(&self) -> String {
        self.session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether the session is on disk. `claude` makes its file when it reads
    /// the first message: it may have ended before the echo, or a hook may have
    /// blocked that message.
    fn exists(&self) -> bool {
        if self.provider() != CLAUDE {
            return session::head(&self.sessions(), &self.session()).is_some();
        }
        if !self.used.load(Ordering::Relaxed) {
            let session = self.session();
            let id = std::slice::from_ref(&session);
            if !crate::api::transcript::holds(&session, id).is_empty() {
                self.used.store(true, Ordering::Relaxed);
            }
        }
        self.used.load(Ordering::Relaxed)
    }

    /// A line of `claude` that is no event.
    fn note_line(&self, line: &str) {
        if line.starts_with("Error: Session ID") && line.contains("already in use") {
            self.used.store(true, Ordering::Relaxed);
        }
        self.emit(proto::host_state("log", Some(line)));
    }

    /// The arguments after `agent` that continue this host as it is now:
    /// the conversation (once it exists), model and permission mode.
    fn continue_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.exists() {
            args.extend(["--resume".to_string(), self.session()]);
        } else if self.provider() != CLAUDE {
            args.extend(["--provider".to_string(), self.provider()]);
        }
        let (model, mode) = self.current_settings();
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            args.extend(["--model".to_string(), model]);
        }
        if let Some(mode) = mode.filter(|m| proto::set_permission_mode("check", m).is_ok()) {
            args.extend(["--permission-mode".to_string(), mode]);
        }
        args
    }

    /// Not with a message that `claude` has not taken, as it would be lost. Nor
    /// later: the server soon goes on sending orders, and those would be. It is
    /// told, and asks again.
    fn upgrade_unless_owed(&self) {
        let owed = self.sends().len();
        if owed == 0 {
            self.upgrade();
        } else {
            eprintln!("deck-server agent: no upgrade now, {owed} message(s) wait for claude");
            self.emit(proto::host_state("upgrade_refused", None));
            let runs = self
                .child
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some();
            if !runs && !self.upgrade_noted.swap(true, Ordering::Relaxed) {
                let text = format!("the update of this chat waits: Claude does not start, and {owed} message(s) are kept for it. Reopen the tab to update without them");
                self.emit(proto::host_state("log", Some(&text)));
            }
        }
    }

    /// Says in the chat that messages are lost, and which to the server.
    fn note_dropped(&self, ids: &[String], why: &str) {
        if !ids.is_empty() {
            self.emit(proto::dropped(ids, why));
        }
    }

    /// Tells the server of messages that `claude` said nothing about.
    fn note_unsure(&self, ids: &[String]) {
        if !ids.is_empty() {
            self.emit(proto::unsure(ids));
        }
    }

    /// Replaces this host with the server's current binary, on the same
    /// conversation: `claude` is stopped, then the process execs the new
    /// `deck-server agent` (same pid, same pane terminal and environment).
    fn upgrade(&self) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // A replaced binary reads as "<path> (deleted)": the new one is at
            // <path>. If this host's binary is still the file on disk there is
            // nothing newer to move to (and no loop of upgrades).
            let exe = match std::env::current_exe() {
                Ok(p) => match p.to_string_lossy().strip_suffix(" (deleted)") {
                    Some(path) => std::path::PathBuf::from(path),
                    None => return,
                },
                Err(_) => return,
            };
            let args = self.continue_args();
            self.restarting.store(true, Ordering::Relaxed);
            if let Some(mut child) = self
                .child
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            let err = std::process::Command::new(&exe)
                .arg("agent")
                .args(&args)
                .exec();
            self.emit(proto::host_state(
                "log",
                Some(&format!("upgrade to {} failed: {err}", exe.display())),
            ));
        }
        #[cfg(not(unix))]
        self.emit(proto::host_state(
            "log",
            Some("this server was updated; reopen the tab to use the new version"),
        ));
    }

    fn write_stdin(&self, lines: &[String]) -> io::Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        let pipe = stdin.as_mut().ok_or_else(not_running)?;
        write_all_lines(pipe, lines)
    }

    /// Whether something is to be written now. A program that takes nothing in
    /// a turn still takes the interrupt.
    fn due(&self, idle: bool) -> bool {
        let takes = self.takes(idle);
        let mut sends = self.sends();
        sends.ready(idle, now_ms()) && (takes || sends.interrupts())
    }

    /// Gives `claude` a message, or keeps it for the next one.
    fn send(&self, id: &str, line: String) {
        // Under this lock no `claude` ends or starts, so exactly one is given
        // it. (Its reader takes the other lock only, and is never held up.)
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        if self.sends().give(id, &line, now_ms()) {
            self.feed(&mut stdin);
        }
    }

    /// Writes what `claude` is to be given now. Under the lock of `stdin`, so an
    /// interrupt never comes behind the message that waited for that turn's end.
    fn feed(&self, stdin: &mut Option<ChildStdin>) {
        let Some(pipe) = stdin.as_mut() else {
            return;
        };
        while !self.retired.load(Ordering::Relaxed) {
            let idle = self.idle();
            if !self.due(idle) {
                return;
            }
            let raised = self.raised();
            if !self.heed(|gate| gate.before(&*self.policy, &raised)) {
                return;
            }
            let next = self.sends().next(idle, now_ms());
            let ops = match next {
                None => return,
                Some(Next::Lines(lines)) => lines.into_iter().map(claude::say).collect(),
                Some(Next::Interrupt) => {
                    let n = self.ops.fetch_add(1, Ordering::Relaxed);
                    claude::ops(&Op::Interrupt, n).unwrap_or_default()
                }
            };
            let lines = self.lines_for(ops).unwrap_or_default();
            // Should it fail, this `claude` is gone, and the next one is given
            // what it had not taken.
            let _ = write_all_lines(pipe, &lines);
        }
    }

    /// The same when `claude` said something, or was silent for long. Beside the
    /// reading: it may have to be read before it takes more.
    fn feed_when_ready(&self) {
        if self.due(self.idle()) && !self.feeding.swap(true, Ordering::Relaxed) {
            let Some(host) = self.me.upgrade() else {
                return;
            };
            std::thread::spawn(move || {
                let mut stdin = host.stdin.lock().unwrap_or_else(PoisonError::into_inner);
                host.feeding.store(false, Ordering::Relaxed);
                host.feed(&mut stdin);
            });
        }
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) -> std::sync::MutexGuard<'_, Option<Work>> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks the server before each start of a program whether a task works
    /// here, and takes its attempt over.
    fn turn(&self) -> Turn {
        if !self.is_a_tasks() {
            return Turn::Runs;
        }
        // (It may hang: beside this, which waits for so long. One at a time: the
        // next is asked when the last has ended, whose answer may be old.)
        let mut question = self.question.lock().unwrap_or_else(PoisonError::into_inner);
        let hangs = |asked: &mpsc::Receiver<_>| {
            matches!(
                asked.recv_timeout(SAYS_WITHIN),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        };
        if question.as_ref().is_some_and(hangs) {
            return Turn::Unknown;
        }
        let (tx, rx) = mpsc::channel();
        if let Some(host) = self.me.upgrade() {
            std::thread::spawn(move || tx.send(host.ask("deck.agent.attempt")));
        }
        let said = rx.recv_timeout(SAYS_WITHIN);
        *question = matches!(said, Err(mpsc::RecvTimeoutError::Timeout)).then_some(rx);
        drop(question);
        let said = said.ok().and_then(Result::ok);
        let said = said.and_then(|(_, line)| serde_json::from_str::<Value>(&line).ok());
        match said {
            Some(said) if said.get("result").is_some() => {
                let said = &said["result"];
                if said.is_null() || said["session"] == self.session() {
                    self.chosen.store(false, Ordering::Relaxed);
                }
                self.take_turn(said)
            }
            _ => Turn::Unknown,
        }
    }

    /// Whether a task may work here, by what is on this disk: no other chat
    /// waits for the server.
    fn is_a_tasks(&self) -> bool {
        if self.work().is_some() || std::env::var_os(TASK_ENV).is_some() {
            return true;
        }
        let here = |t: &Task| {
            let pane = t.attempt.as_ref().map(|a| &a.pane);
            !t.at.over() && pane == Some(&self.pane_id)
        };
        // One that cannot be read may be this chat's.
        let any = |dir: &Written| dir.all().map_or(true, |all| all.iter().any(here));
        self.tasks.0.is_dir() && any(&self.tasks)
    }

    fn take_turn(&self, said: &Value) -> Turn {
        let word = |k: &str| said[k].as_str().filter(|w| !w.is_empty());
        let (Some(task), Some(n)) = (word("task"), said["n"].as_u64()) else {
            // Its task is over: a chat as any other.
            *self.work() = None;
            return Turn::Runs;
        };
        if said["rests"] == true {
            return Turn::Rests;
        }
        let n = n as u32;
        if self.is_ended(task, n) {
            return Turn::Rests;
        }
        let mut work = self.work();
        if work.as_ref().is_some_and(|w| w.task == task && w.n == n) {
            return Turn::Runs;
        }
        let attempt = Attempt {
            n,
            ..Attempt::default()
        };
        let data = self.socket.with_file_name("");
        // (The tree of the one before goes here: nothing of it runs any more.)
        *work = Some(Work {
            task: task.into(),
            n,
            token: Fence(word("token").unwrap_or_default().into()),
            kit: serde_json::from_value(said["kit"].clone()).unwrap_or_default(),
            tree: Arc::new(Tree::of(&data, task, &attempt)),
        });
        drop(work);
        // (Also if the conversation is known: this host may be a new one.)
        if let Some(account) = word("account") {
            *self.account() = Some(account.into());
        }
        let Some(session) = word("session").filter(|s| deck_agent::valid_session_id(s)) else {
            return Turn::Runs;
        };
        if session == self.session() {
            return Turn::Runs;
        }
        let edits = {
            let _stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
            let provider = word("provider").unwrap_or(CLAUDE);
            if provider != self.provider() {
                self.moved.store(true, Ordering::Relaxed);
            }
            self.set_provider(provider);
            *self.account() = word("account").map(Into::into);
            self.set_session(session.into());
            self.used.store(false, Ordering::Relaxed);
            self.turned.store(false, Ordering::Relaxed);
            // What nobody took, a worker's report too, is for the next one.
            self.sends().moves_on()
        };
        self.note_dropped(&edits, "they were for the session before");
        self.emit(proto::settings(Some(word("model")), None));
        Turn::Runs
    }

    /// The attempt is over: its program ends with all that it started.
    fn halt(&self, task: &str, n: u32) {
        let tree = {
            let work = self.work();
            match work.as_ref() {
                // Said of one that is long gone.
                Some(w) if w.task != task || w.n != n => return,
                Some(w) => Some(Arc::clone(&w.tree)),
                None => None,
            }
        };
        // Before its tree is looked at: a program started from now on sees it.
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) = Some((task.into(), n));
        self.halted.store(true, Ordering::Relaxed);
        self.restarting.store(true, Ordering::Relaxed);
        match tree {
            // With the shells in it that may hold the pipes that are read. (And
            // nothing else: the next attempt may begin as soon as it is gone.)
            Some(tree) => drop(tree.end(Duration::from_secs(3))),
            None => self.stop_tree(),
        }
    }

    /// Whether what is to be started, or was just now, may not run any more.
    fn over(&self, work: &Option<(Arc<Tree>, Fence, String, u32)>) -> bool {
        let ended = |(_, _, task, n): &(_, _, String, u32)| self.is_ended(task, *n);
        self.halted.load(Ordering::Relaxed) || work.as_ref().is_some_and(ended)
    }

    fn account(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.account.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The account the next program takes: one it has already, as long as it
    /// is there, or the provider's login of now.
    fn works_on(&self) -> Option<String> {
        let provider = self.provider();
        if provider != provider::CODEX {
            return login_id(&provider);
        }
        let slots = crate::api::accounts::codex_slots();
        let mut own = self.account();
        if own.as_ref().is_none_or(|a| slots.home(a).is_none()) {
            *own = slots.active();
        }
        own.clone()
    }

    fn is_ended(&self, task: &str, n: u32) -> bool {
        let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        ended
            .as_ref()
            .is_some_and(|(t, last)| t == task && n <= *last)
    }

    /// What the session is bound by, on disk. If that cannot be read: the strictest.
    fn raised(&self) -> Bound {
        let read = |session: &str| {
            bound::read(&self.bounds, session).unwrap_or(Bound {
                class: Some(Class::Private),
                seen: Vec::new(),
            })
        };
        let mut raised = read(&self.session());
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(other) = names.as_deref().map(read) {
            raised.class = strictest([raised.class, other.class]);
            raised.seen.extend(other.seen);
        }
        raised
    }

    /// The program goes on in a conversation of another name (a fork): what
    /// binds this one binds that one too, before it calls anything there.
    fn goes_on_as(&self, msg: &Value) {
        if msg["type"] != "system" || msg["subtype"] != "init" {
            return;
        }
        let ours = self.session();
        let other = msg["session_id"].as_str().filter(|s| *s != ours);
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        if names.as_deref() == other {
            return;
        }
        *names = other.map(Into::into);
        drop(names);
        let carried = other.map_or(Ok(()), |s| bound::carry(&self.bounds, &ours, s));
        if let Err(why) = carried {
            self.withhold(&format!("how closed this chat is cannot be kept: {why}"));
        }
    }

    /// What the session became by its folder or by what it was given stays with
    /// it, also where it is opened next.
    fn keep_class(&self, class: Option<Class>) -> Result<(), String> {
        if class <= self.raised().class {
            return Ok(());
        }
        bound::raise(&self.bounds, &self.session(), class, &[])
            .map(drop)
            .map_err(|err| format!("how closed this chat is cannot be kept: {err}"))
    }

    /// Who asks: `account` is the login on disk.
    fn who(&self) -> Who {
        let provider = self.provider();
        let cwd = std::env::current_dir().ok();
        let raised = self.raised();
        Who {
            session: Some(self.session()),
            // (The policy finds its real path.)
            cwd: cwd.map(|c| c.to_string_lossy().into_owned()),
            account: self.works_on(),
            provider: Some(provider),
            model: self.current_settings().0,
            class: raised.class,
            seen: raised.seen,
            task: self.work().as_ref().map(|w| w.task.clone()),
            ..Who::default()
        }
    }

    /// Asks the gate and does what it says. `true`: messages may be written.
    /// One step for whoever else asks: an answer about the program before does
    /// not open what was shut for the next one.
    fn heed(&self, asked: impl FnOnce(&mut Gate) -> Says) -> bool {
        let mut gate = self.gate();
        let mut says = asked(&mut gate);
        if says == Says::Go {
            says = self
                .keep_class(gate.class())
                .map_or_else(Says::No, |()| Says::Go);
        }
        self.sends().shut(says != Says::Go);
        drop(gate);
        if let Says::No(why) = &says {
            self.withhold(why);
        }
        says == Says::Go
    }

    /// The program is ended, and none is started until one may have the
    /// messages. They are kept.
    fn withhold(&self, why: &str) {
        let mut withheld = self.withheld.lock().unwrap_or_else(PoisonError::into_inner);
        let new = withheld.as_deref() != Some(why);
        *withheld = Some(why.into());
        drop(withheld);
        *self.login.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.stop_claude();
        if new {
            let text = format!("held: {why}. Messages are kept until this chat may go on");
            let mut note = proto::host_state("log", Some(&text));
            note["held"] = json!("account");
            self.emit(note);
        }
    }

    fn is_withheld(&self) -> bool {
        let withheld = self.withheld.lock().unwrap_or_else(PoisonError::into_inner);
        withheld.is_some()
    }

    /// The program said which account it uses. Its row gets the id, for the server.
    fn named(&self, msg: &mut Value) {
        if deck_agent::control_success_id(msg) != Some(deck_agent::INIT_REQUEST_ID) {
            return;
        }
        *self.login.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let login = msg.pointer("/response/response/account/email");
        let login = login.and_then(Value::as_str);
        let account = login.and_then(|l| account_id(&self.speaks(), l));
        msg["account_id"] = json!(account);
        if self.heed(|gate| gate.named(&*self.policy, account)) {
            self.feed_when_ready();
        }
    }

    /// Every second: whether the program may still have what is sent.
    fn look_again(&self) {
        let runs = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if !runs || self.retired.load(Ordering::Relaxed) {
            return;
        }
        let raised = self.raised();
        let login = || self.works_on();
        self.heed(|gate| gate.look(&*self.policy, &raised, login, now_ms()));
    }

    /// The login is about to become `account`: whoever may not work there ends first.
    fn login_changes(&self, account: &str) {
        if self.provider() == CLAUDE {
            let says = self.gate().may_go_to(&*self.policy, account);
            if let Says::No(why) = says {
                self.sends().shut(true);
                self.withhold(&why);
                let begun = Instant::now();
                while self.has_child() {
                    if begun.elapsed() > Duration::from_secs(4) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        let mut note = proto::host_state("log", None);
        note[deck_agent::ASKED] = json!(account);
        self.emit(note);
    }

    fn has_child(&self) -> bool {
        let child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        child.is_some()
    }

    /// Whether a program may be started: `Some(true)`: with its first question alone.
    fn may_start(&self) -> Option<bool> {
        let who = self.who();
        let mut gate = self.gate();
        let says = gate.begin(&*self.policy, who, now_ms());
        self.sends().shut(says != Says::Go);
        let bound = gate.is_bound();
        drop(gate);
        if let Says::No(why) = &says {
            self.withhold(why);
            // (Nothing was stopped.)
            self.restarting.store(false, Ordering::Relaxed);
            return None;
        }
        *self.withheld.lock().unwrap_or_else(PoisonError::into_inner) = None;
        Some(bound)
    }

    /// The user's interrupt. While no turn runs it is for the messages before it.
    fn interrupt(&self, lines: &[String]) -> io::Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        let mut kept = false;
        if self.idle() {
            let go_on = self.going_on().0.clone();
            kept = self.sends().stop(&go_on, now_ms());
        } else {
            self.interrupted.store(true, Ordering::Relaxed);
        }
        let told = match stdin.as_mut() {
            Some(pipe) => write_all_lines(pipe, lines),
            None => Err(not_running()),
        };
        self.feed(&mut stdin);
        // (Each of them is stopped when it begins.)
        told.or_else(|err| if kept { Ok(()) } else { Err(err) })
    }

    /// The first lines of a new `claude`: with what the last one did not take.
    /// `session`, `at`: where it opened the conversation.
    fn start_stdin(
        &self,
        mut pipe: ChildStdin,
        mut lines: Vec<String>,
        session: &str,
        at: Option<&str>,
    ) {
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        let wanted = self.session();
        let begin = self.sends().begin((session, at), &wanted, now_ms());
        let Some((again, more)) = begin.filter(|_| !self.retired.load(Ordering::Relaxed)) else {
            // The conversation was changed while it was started.
            self.stop_claude();
            return;
        };
        if more {
            self.restart_pending.store(true, Ordering::Relaxed);
        }
        let again = again.into_iter().map(claude::say).collect();
        lines.extend(self.lines_for(again).unwrap_or_default());
        let _ = write_all_lines(&mut pipe, &lines);
        *stdin = Some(pipe);
    }

    fn set_session(&self, id: String) {
        *self
            .session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = id;
    }

    /// Opens the conversation cut back to `at` (`None`: a new one) for an
    /// edited message, and returns the edit it takes the place of. The caller
    /// holds `stdin`: no `claude` is given it in the conversation of before.
    fn edit(&self, id: &str, line: &str, at: Option<&str>) -> Vec<String> {
        let replaced = self.sends().edit(id, line, at);
        if at.is_none() {
            // The first message was edited: nothing before it to keep.
            self.set_session(new_session_id());
            self.chosen.store(true, Ordering::Relaxed);
        }
        self.used.store(at.is_some(), Ordering::Relaxed);
        self.stop_claude();
        replaced
    }

    /// Takes over what the pane's last host had for `claude`, if it left
    /// something. `first`: before this one's first `claude`.
    fn take_left(&self, first: bool) {
        let file = handover::file(&self.socket, &self.pane_id);
        if first {
            handover::tidy(&file, Duration::from_secs(60));
        }
        if self.retired.load(Ordering::Relaxed) || !file.exists() {
            return;
        }
        let Some(mut left) = handover::take(&file) else {
            return;
        };
        let now = now_ms();
        if first {
            if let Some(session) = left.opens(self.options.resume.as_deref(), now) {
                self.goes_on_with(session);
                self.set_session(session.to_string());
                self.used.store(true, Ordering::Relaxed);
            }
        }
        let session = self.session();
        let (same, ours) = (left.session == session, left.is_for(&session, now));
        if first && ours {
            // (Not begun: nothing on disk says whose it is.)
            if let Some(provider) = left.provider.as_deref().filter(|_| !left.exists) {
                self.set_provider(provider);
            }
            let model = left.model.as_deref().filter(|m| !m.is_empty());
            let model = model.map(|m| proto::settings(Some(Some(m)), None));
            let mode = left.mode.as_deref();
            let mode = mode.map(|m| proto::settings(None, Some(m)));
            for setting in model.into_iter().chain(mode) {
                self.emit(setting);
            }
        }
        // How the last turn ended, if none began here since.
        let untouched = || !self.turned.load(Ordering::Relaxed) && self.idle();
        let late = left.is_late(now);
        if let Some(last) = left.last.take().filter(|_| same && untouched()) {
            self.emit(last.event(late));
        }
        let cut = left.messages.iter().position(|m| m.go_on.is_some());
        if let Some(at) = cut {
            let cuts = left.messages[at].go_on.unwrap_or_default();
            let why = match left.goes_on(cuts, now) {
                _ if !same || !untouched() => None,
                GoOn::Yes => {
                    *self.going_on() = (left.messages[at].id.clone(), cuts);
                    self.emit(went_on_note());
                    None
                }
                GoOn::TooLate => Some("that was too long ago"),
                GoOn::TooOften => Some("that happened several times in a row"),
            };
            if let Some(why) = why {
                let last = Last {
                    epoch: left.messages[at].id.clone(),
                    seq: 0,
                    msg: handover::cut_result(&session, why),
                };
                self.emit(last.event(true));
            }
            if self.going_on().0 != left.messages[at].id {
                left.messages.remove(at);
            }
        }
        let mut lost = Vec::new();
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        for m in left.messages {
            // An edit would end what this chat has begun since.
            let fits = !m.edit
                || ((same || m.at.is_none())
                    && !self.turned.load(Ordering::Relaxed)
                    && self.idle()
                    && self.sends().is_empty());
            if !ours || !fits {
                lost.push(m.id);
            } else if m.edit {
                self.edit(&m.id, &m.line, m.at.as_deref());
                if m.stopped {
                    self.sends().stop_one(&m.id);
                }
            } else {
                self.sends().give(&m.id, &m.line, now_ms());
                if m.stopped {
                    self.sends().stop_one(&m.id);
                }
            }
        }
        self.feed(&mut stdin);
        drop(stdin);
        self.note_dropped(&lost, "the chat was opened anew before Claude took them");
    }

    fn apply(&self, op: Op) {
        if let Some(why) = self.lacks(&op) {
            match &op {
                Op::Send { id: Some(id), .. } | Op::Rewind { id: Some(id), .. } => {
                    self.note_dropped(std::slice::from_ref(id), &why);
                }
                _ => {
                    let text = format!("not delivered: {why}");
                    self.emit(proto::host_state("log", Some(&text)));
                }
            }
            return;
        }
        match &op {
            Op::Resume { session_id } => {
                let left = {
                    let _stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
                    self.goes_on_with(session_id);
                    self.set_session(session_id.clone());
                    self.chosen.store(true, Ordering::Relaxed);
                    self.used.store(true, Ordering::Relaxed);
                    self.stop_claude();
                    // What was meant for the conversation of before.
                    self.sends().clear()
                };
                self.note_dropped(&left, "they were for the session before");
                let _ = self.reports.send(Status::Idle);
                self.emit(proto::host_state(
                    "log",
                    Some(&format!("resuming session {session_id}")),
                ));
                return;
            }
            Op::Rewind {
                at,
                text,
                images,
                id,
            } => {
                if !self.idle() || !self.sends().may_stop(now_ms()) {
                    self.emit(proto::host_state(
                        "log",
                        Some("a message can be edited only while the agent is idle"),
                    ));
                    return;
                }
                let id = id.clone().unwrap_or_else(new_session_id);
                let line = match proto::user_message(text, images, Some(&id)) {
                    Ok(line) => line,
                    Err(err) => {
                        self.emit(proto::host_state("log", Some(&err)));
                        return;
                    }
                };
                let replaced = {
                    let _stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
                    self.edit(&id, &line, at.as_deref())
                };
                self.note_dropped(&replaced, "edited again before Claude took it");
                return;
            }
            Op::Attempt { task, n, end: true } => {
                let (Some(host), task, n) = (self.me.upgrade(), task.clone(), *n) else {
                    return;
                };
                // (Beside the orders that come: it takes its time.)
                std::thread::spawn(move || host.halt(&task, n));
                return;
            }
            Op::LoginChanges { account } => {
                let (Some(host), account) = (self.me.upgrade(), account.clone()) else {
                    return;
                };
                std::thread::spawn(move || host.login_changes(&account));
                return;
            }
            Op::Attempt { .. } => {
                self.halted.store(false, Ordering::Relaxed);
                return;
            }
            Op::Restart => {
                self.restart_pending.store(true, Ordering::Relaxed);
                self.restart_when_free();
                return;
            }
            Op::Leave { go_on, claude_ms } => self.leave(*go_on, Duration::from_millis(*claude_ms)),
            Op::Note { text } => {
                self.emit(proto::host_state("log", Some(text)));
                return;
            }
            Op::Upgrade => {
                if self.idle() {
                    self.upgrade_unless_owed();
                } else {
                    self.upgrade_pending.store(true, Ordering::Relaxed);
                }
                return;
            }
            Op::Send { text, images, id } => {
                let id = id.clone().unwrap_or_else(new_session_id);
                match proto::user_message(text, images, Some(&id)) {
                    Ok(line) => {
                        self.send(&id, line);
                        // Whether something may run for it is asked anew.
                        self.halted.store(false, Ordering::Relaxed);
                    }
                    Err(err) => self.emit(proto::host_state(
                        "log",
                        Some(&format!("not delivered: {err}")),
                    )),
                }
                return;
            }
            _ => {}
        }
        if let Op::Respond { request_id, .. } = &op {
            // Another client answered first.
            if !self
                .lock()
                .tracker
                .open_requests()
                .contains(&request_id.as_str())
            {
                return;
            }
        }
        let n = self.ops.fetch_add(1, Ordering::Relaxed);
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(op.settings_requests(n));
        let write = |lines: Vec<String>| match op {
            Op::Interrupt => self.interrupt(&lines),
            _ => self.write_stdin(&lines),
        };
        // Before it is told: its end may be here at once.
        let answered = match &op {
            Op::Respond {
                request_id,
                response,
            } => {
                let call = self.waiting().get(request_id).cloned();
                if let Some(call) = call.as_ref().filter(|_| response["behavior"] != "deny") {
                    self.goes(call);
                }
                call
            }
            _ => None,
        };
        let result = if self.speaks() == CLAUDE {
            claude::ops(&op, n)
                .and_then(|ops| self.lines_for(ops))
                .and_then(|lines| write(lines).map_err(|e| e.to_string()))
        } else {
            self.apply_other(&op, n)
        };
        match (result, &op) {
            (
                Ok(()),
                Op::Respond {
                    request_id,
                    response,
                },
            ) => {
                let call = self.waiting().remove(request_id);
                if let Some(call) = call.filter(|_| response["behavior"] == "deny") {
                    self.not_run(call);
                }
                self.emit(proto::resolved(request_id));
            }
            (Ok(()), _) => {}
            (Err(err), _) => {
                // (Its card is open still.)
                if let Some(call) = answered {
                    self.running().remove(&call.id);
                }
                self.emit(proto::host_state(
                    "log",
                    Some(&format!("not delivered: {err}")),
                ))
            }
        }
    }

    /// A newer host runs this pane (the server restarted and started it
    /// again): stop `claude` and end, so one session never runs twice. What it
    /// has not taken is for the newer one.
    fn retire(&self) -> ! {
        self.end_once();
        self.end_claude(Duration::from_secs(5), false);
        let mut left = self.left(false);
        // (The newer one has its own.)
        (left.model, left.mode) = (None, None);
        if !left.is_empty() {
            let file = handover::file(&self.socket, &self.pane_id);
            self.write_left(&file, left.after(handover::look(&file)), true);
        }
        eprintln!("deck-server agent: a newer host runs this pane; ending");
        std::process::exit(0);
    }

    /// The server stops, and its panes with it: ends `claude` in good time and
    /// leaves what the pane's next host needs.
    fn leave(&self, go_on: bool, claude: Duration) -> ! {
        self.end_once();
        let file = handover::file(&self.socket, &self.pane_id);
        // What a host before left and this one has not taken stays in there.
        let before = handover::look(&file);
        // At once, in case the server does not wait. (Both times it is the same
        // message that goes on.)
        let id = new_session_id();
        let left = |before| self.left_as(go_on, &id).after(before);
        self.write_left(&file, left(before.clone()), false);
        self.end_claude(claude, true);
        self.write_left(&file, left(before), false);
        eprintln!("deck-server agent: the server stops; ending");
        self.await_end();
        std::process::exit(0);
    }

    /// From now on this host only ends; the first thread that says so does it.
    fn end_once(&self) {
        if self.retired.swap(true, Ordering::Relaxed) {
            loop {
                std::thread::park();
            }
        }
    }

    /// Stops `claude` (`tree`: and what it started) and reads what it still
    /// said: that may be that it took a message.
    fn end_claude(&self, within: Duration, tree: bool) {
        let begun = Instant::now();
        while !self.over.load(Ordering::Relaxed) && begun.elapsed() < within {
            if tree {
                self.stop_tree();
            } else {
                self.stop_claude();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// On Unix the server ends the rest of the pane's session; on Windows it
    /// finds those by their parent only, which is this host.
    fn stop_tree(&self) {
        #[cfg(windows)]
        {
            let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(child) = child.as_mut() {
                self.restarting.store(true, Ordering::Relaxed);
                // (Its handle is open: nobody else has its pid.)
                crate::platform::end_descendants(child.id(), || drop(child.kill()));
            }
        }
        #[cfg(not(windows))]
        self.stop_claude();
    }

    /// What the next host needs of this one. `go_on`: it is to go on with the
    /// last turn, although that ended.
    fn left(&self, go_on: bool) -> Left {
        self.left_as(go_on, &new_session_id())
    }

    /// `new`: the id of the message that goes on.
    fn left_as(&self, go_on: bool, new: &str) -> Left {
        let (model, mode) = self.current_settings();
        let session = self.session();
        let interrupted = self.interrupted.load(Ordering::Relaxed);
        let (cut, mut last, next) = {
            let s = self.lock();
            let last = Last::of(s.backlog.last_result(), &self.epoch, &s.tracker);
            (Cut::of(&s.tracker, interrupted), last, s.seq + 1)
        };
        let mut messages = self.sends().waiting();
        let (id, cuts) = self.going_on().clone();
        // Not taken yet: it is still the same cut.
        for m in messages.iter_mut().filter(|m| m.id == id) {
            m.go_on = Some(cuts);
        }
        let text = match cut {
            Cut::Interrupted => {
                last = Some(Last {
                    epoch: self.epoch.clone(),
                    seq: next,
                    msg: handover::cut_result(&session, "you had interrupted it"),
                });
                None
            }
            Cut::GoOn(text) => Some(text),
            Cut::No if go_on => Some("continue".to_string()),
            Cut::No => None,
        };
        // (An edit cuts the conversation back to before all that.)
        let edited = messages.iter().any(|m| m.edit);
        if let Some(text) = text.filter(|_| !edited) {
            messages.retain(|m| m.go_on.is_none());
            messages.insert(0, handover::go_on(new, &text, cuts + 1));
        }
        Left {
            exists: self.exists(),
            at_ms: now_ms(),
            session,
            messages,
            last,
            open: false,
            model,
            mode,
            provider: Some(self.provider()).filter(|p| p != CLAUDE),
        }
    }

    fn write_left(&self, file: &std::path::Path, left: Left, sync: bool) {
        if let Err(err) = handover::leave(file, &left, sync) {
            let count = left.messages.len();
            eprintln!("deck-server agent: {count} message(s) are lost: {err}");
        }
    }

    /// Until the server has saved its panes: one whose host is gone before
    /// would not come back. Nor does a host stay that no server has.
    fn await_end(&self) {
        const GONE: Duration = Duration::from_secs(3);
        let mut silent: Option<Instant> = None;
        loop {
            let reply = self.ask("deck.agent.left").ok();
            let reply = reply.and_then(|(_, r)| serde_json::from_str::<Value>(&r).ok());
            let pause = match reply {
                Some(r) if r["result"].is_object() => {
                    if r["result"]["saved"] == true {
                        return;
                    }
                    silent = None;
                    r["result"]["again_ms"].as_u64().unwrap_or(1_000)
                }
                // Another server is there by now.
                Some(r) if r["error"]["code"] != "server_busy" => return,
                _ if silent.get_or_insert_with(Instant::now).elapsed() >= GONE => return,
                _ => 500,
            };
            // Not all hosts of a server at once.
            let apart = u64::from(std::process::id() / 4 % 16) * pause / 32;
            std::thread::sleep(Duration::from_millis(pause + apart));
        }
    }

    fn request_line(&self, method: &str) -> String {
        let started_by = std::env::var(STARTED_BY_ENV).ok().filter(|s| !s.is_empty());
        json!({
            "id": format!("deck-agent:{method}"),
            "method": method,
            "params": { "pane_id": self.pane_id, "epoch": self.epoch, "build": deck_agent::build_id(),
                "started_by": started_by, "account": self.gate().account(), "sent_seq": self.lock().sent, "whole_lines": true,
                "leaves": true, "chosen": self.chosen() },
        })
        .to_string()
    }

    /// The conversation the user took in the chat of an attempt, for the server.
    fn chosen(&self) -> Option<Value> {
        if !self.chosen.load(Ordering::Relaxed) {
            return None;
        }
        let of = |w: &Work| json!({ "task": w.task, "n": w.n, "token": w.token.0 });
        let attempt = self.work().as_ref().map(of);
        let account = self.account().clone();
        Some(
            json!({ "session": self.session(), "provider": self.provider(),
            "account": account, "attempt": attempt }),
        )
    }

    /// Opens a connection, sends `method` and reads its one-line reply
    /// (byte by byte, so nothing after it is taken from the stream).
    fn ask(&self, method: &str) -> Replied {
        let mut stream = connect_local_stream(&self.socket)?;
        write_line(&mut stream, &self.request_line(method))?;
        let mut reply = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match stream.read(&mut byte)? {
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "server closed",
                    ))
                }
                _ if byte[0] == b'\n' => break,
                _ => reply.push(byte[0]),
            }
            if reply.len() > 64 * 1024 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "reply too long"));
            }
        }
        Ok((stream, String::from_utf8_lossy(&reply).into_owned()))
    }

    /// The same for a connection that stays. Says whether the server knows
    /// that this host takes whole lines only.
    fn open(&self, method: &str) -> io::Result<(LocalStream, bool)> {
        let (stream, reply) = self.ask(method)?;
        if reply.contains(deck_agent::SUPERSEDED) {
            self.retire();
        }
        if !reply.contains("\"result\"") {
            return Err(io::Error::other(format!(
                "{method} refused: {}",
                reply.trim()
            )));
        }
        let reply: Value = serde_json::from_str(&reply).unwrap_or(Value::Null);
        let whole = reply.pointer("/result/whole_lines") == Some(&Value::Bool(true));
        Ok((stream, whole))
    }
}

/// The tasks as the server wrote them: read each time.
#[derive(Clone)]
struct Written(std::path::PathBuf);

impl Written {
    fn now(&self) -> Result<FileTasks, StoreError> {
        FileTasks::open(self.0.clone()).map_err(StoreError::Disk)
    }
}

impl Tasks for Written {
    fn all(&self) -> Result<Vec<Task>, StoreError> {
        self.now()?.all()
    }
    fn get(&self, id: &str) -> Result<Task, StoreError> {
        self.now()?.get(id)
    }
    fn put(&self, _: &Task) -> Result<Task, StoreError> {
        Err(StoreError::Invalid("only the server writes tasks".into()))
    }
}

/// The id of the account a program names; `None`: it is none of this machine's.
fn account_id(provider: &str, login: &str) -> Option<String> {
    match provider {
        provider::DEMO => Some(format!("{provider}:{login}")),
        // One that is not kept here yet may still be the machine's.
        CLAUDE => crate::api::accounts::account_id(provider, login).or_else(|| {
            let on_disk = crate::api::accounts::login_email()? == login;
            deck_accounts::machine::login_account().filter(|_| on_disk)
        }),
        _ => crate::api::accounts::account_id(provider, login),
    }
}

/// One request to the server and the result of its reply.
fn said_to(socket: &std::path::Path, asked: &Value) -> Option<Value> {
    let mut stream = connect_local_stream(socket).ok()?;
    write_line(&mut stream, &asked.to_string()).ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    let mut reply: Value = serde_json::from_str(&reply).ok()?;
    reply.get_mut("result").map(Value::take)
}

/// No server of this user changes the login while this is held: the lock of
/// `deck_accounts::Accounts`.
fn hold_login() -> io::Result<std::fs::File> {
    let store = crate::config::config_dir().join("accounts");
    std::fs::create_dir_all(&store)?;
    let mut options = std::fs::OpenOptions::new();
    let options = options.create(true).truncate(false).write(true);
    let file = options.open(store.join("accounts.lock"))?;
    file.lock()?;
    Ok(file)
}

/// The login on disk, which a program started now would take.
fn login_id(provider: &str) -> Option<String> {
    match provider {
        CLAUDE => deck_accounts::machine::login_account(),
        provider::DEMO => account_id(provider, provider::demo::LOGIN),
        provider::CODEX => crate::api::accounts::codex_slots().active(),
        // (It has one for the user of the machine, and does not name it.)
        _ => account_id(provider, ""),
    }
}

fn write_all_lines(pipe: &mut ChildStdin, lines: &[String]) -> io::Result<()> {
    for line in lines {
        pipe.write_all(line.as_bytes())?;
        pipe.write_all(b"\n")?;
    }
    pipe.flush()
}

fn write_line(stream: &mut LocalStream, line: &str) -> io::Result<()> {
    deck_agent::hosts::write_line(stream, line).map_err(|unsent| unsent.err)
}

/// Keeps the event connection up: (re)connects and replays the buffer, so
/// a server that restarted gets the current turn again.
fn keep_events_linked(host: Arc<Host>) {
    loop {
        if host.lock().out.is_none() {
            match host.open("deck.agent.host") {
                Ok((mut stream, _)) => {
                    let mut s = host.lock();
                    let replay = s.backlog.since(None);
                    let ok = replay.iter().all(|e| {
                        let msg: Value = serde_json::from_str(&e.msg).unwrap_or(Value::Null);
                        write_line(&mut stream, &deck_agent::event_line(e.seq, &msg)).is_ok()
                    });
                    if ok {
                        s.out = Some(stream);
                        s.sent = s.seq;
                    }
                }
                Err(err) => note_link_error(&err),
            }
        }
        host.take_left(false);
        host.look_again();
        host.feed_when_ready();
        host.restart_when_free();
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Reads operations from the server and applies them, reconnecting when
/// the server goes away (which also drops the event connection, so both
/// come back together).
fn keep_inbox_linked(host: Arc<Host>) {
    loop {
        match host.open("deck.agent.inbox") {
            Ok((stream, whole)) => {
                for line in deck_agent::hosts::lines(BufReader::new(stream), whole) {
                    match Op::from_line(&line) {
                        Ok(op) => host.apply(op),
                        Err(err) => host.emit(proto::host_state(
                            "log",
                            Some(&format!("bad operation: {err}")),
                        )),
                    }
                }
                host.lock().out = None;
            }
            Err(err) => note_link_error(&err),
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn note_link_error(err: &io::Error) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let text = err.to_string();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if last.as_deref() != Some(text.as_str()) {
        eprintln!("deck-server agent: server link: {text} (retrying)");
        *last = Some(text);
    }
}

/// Reports the pane's agent state to the server, the latest one first.
fn report_states(host: Arc<Host>, states: mpsc::Receiver<Status>) {
    while let Ok(mut status) = states.recv() {
        while let Ok(newer) = states.try_recv() {
            status = newer;
        }
        let session = host
            .session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut params = json!({
            "pane_id": host.pane_id,
            "source": deck_agent::SOURCE,
            "agent": deck_agent::AGENT_LABEL,
            "state": status.as_str(),
            "seq": now_ns(),
        });
        // The session exists on disk only after its first turn: before
        // that there is nothing to archive or resume.
        if host.used.load(Ordering::Relaxed) {
            params["agent_session_id"] = json!(session);
            let argv = handover::resume_argv(&session, host.current_settings());
            params["resume_argv"] = json!(argv);
        }
        let request = json!({
            "id": format!("deck-agent:report:{}", now_ns()),
            "method": "pane.report_agent",
            "params": params,
        });
        if let Ok(mut stream) = connect_local_stream(&host.socket) {
            if write_line(&mut stream, &request.to_string()).is_ok() {
                let mut reply = String::new();
                let _ = BufReader::new(stream).read_line(&mut reply);
            }
        }
    }
}

/// The settings file that gives `claude` the guard hook (this binary,
/// `guard`), written next to this server's socket: each server names its own
/// program in it. A file, not inline JSON: on Windows `claude` may be a `.cmd`,
/// and quotes do not survive its command line. When it cannot be written,
/// `claude` is not started.
pub(crate) fn ice_settings_file() -> Result<String, String> {
    let body = deck_agent::guard::hook_settings;
    ice_settings(&crate::api::socket_path(), ".ice-hook.json", body)
}

fn ice_settings(
    socket: &std::path::Path,
    name: &str,
    body: fn(&str) -> String,
) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("the ICE hook has no program: {e}"))?;
    let exe = exe.to_string_lossy();
    // A binary replaced by an update reads "<path> (deleted)": the hook
    // runs the new one at <path>.
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
    let path = socket.with_file_name(name);
    deck_agent::guard::keep_settings(&path, &body(exe))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Whether this pane's chat is flagged MAIN: read from the server's
/// orchestration journal next to its socket (the server may be away while
/// `claude` is started again).
fn is_main(host: &Host) -> bool {
    std::fs::read_to_string(deck_agent::orchestra::journal_file(&host.socket))
        .map(|text| {
            deck_agent::orchestra::State::from_json(&text)
                .mains
                .contains(&host.pane_id)
        })
        .unwrap_or(false)
}

/// Whoever speaks to the conversation's provider, from now on.
fn adapt(host: &Host, session: &str) -> Result<Option<std::path::PathBuf>, String> {
    let provider = host.provider();
    if provider == CLAUDE && host.speaks() == CLAUDE {
        return Ok(None);
    }
    let file = catalog::File::load(&crate::config::config_dir());
    let title = catalog::title(&provider);
    if !file.enabled(&provider) {
        return Err(format!("{title} is switched off on this machine"));
    }
    let adapter = catalog::adapter(&provider)
        .ok_or_else(|| format!("this deck-server cannot speak to {title}"))?;
    *host.adapter() = adapter;
    *host.speaks.lock().unwrap_or_else(PoisonError::into_inner) = provider.clone();
    host.cards().clear();
    let mut owed = host.owed.lock().unwrap_or_else(PoisonError::into_inner);
    owed.clear();
    drop(owed);
    let cwd = std::env::current_dir().unwrap_or_default();
    let account = host.works_on();
    let mut log = host.log.lock().unwrap_or_else(PoisonError::into_inner);
    log.open(&provider, session, &cwd, account.as_deref());
    let own = file
        .providers
        .get(&provider)
        .and_then(|e| e.program.clone());
    Ok(own.or_else(|| {
        let name = match provider.as_str() {
            provider::CODEX => "codex",
            provider::GEMINI => "agy",
            _ => return None,
        };
        Some(crate::api::accounts::program(&provider, name))
    }))
}

/// What the program is to be started with.
fn start_of(host: &Host, session: proto::Session<'_>) -> Result<Start, String> {
    // The provider's own name of a conversation of Deck's.
    let native = |id: &str| {
        let head = (host.provider() != CLAUDE).then(|| session::head(&host.sessions(), id));
        head.flatten().map_or(id.to_string(), |h| h.native)
    };
    // Not the options it started with: a mode or model changed in the chat
    // stays after a restart (an account switch restarts every agent).
    let (model, mode) = host.current_settings();
    let mode = mode.filter(|m| proto::set_permission_mode("check", m).is_ok());
    let mut args = Vec::new();
    // Files attached in the chat are saved there; reading them needs no prompt.
    if let (Ok(dir), true) = (deck_agent::attach::ensure_dir(), host.speaks() == CLAUDE) {
        args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]);
    }
    let main = is_main(host);
    let mut prompt = deck_agent::meter::runtime_prompt(&server_name(), main);
    // A chat flagged MAIN (ADR 0011) is told so each time `claude` starts;
    // the server restarts it when the flag changes.
    if main {
        // One line: on Windows `claude` may be a `.cmd`, which cuts an
        // argument at a line break.
        prompt.push(' ');
        prompt.push_str(&deck_agent::orchestra::main_prompt());
        if crate::api::task::on() {
            prompt.push(' ');
            prompt.push_str(deck_agent::orchestra::tasks_prompt());
        }
    } else if std::env::var_os(STARTED_BY_ENV).is_some_and(|s| !s.is_empty()) {
        prompt.push(' ');
        prompt.push_str(&deck_agent::orchestra::worker_prompt());
    }
    // (Not in the literal: what it locks stays locked until its end.)
    let is_attempt = host.work().is_some();
    let kit = host.work().as_ref().and_then(|w| w.kit.clone());
    let bound = host.gate().is_bound();
    // ICE: every tool call this `claude` makes is checked by its server first
    // (`deck-server guard`, ADR 0009), in every permission mode. An attempt's
    // hook also hears how its calls ended. (The others have other means.)
    let ice = |name, body| ice_settings(&host.socket, name, body).map(|path| Some(path.into()));
    let settings = match (host.speaks() == CLAUDE, is_attempt) {
        (false, _) => None,
        (_, true) => ice(
            ".ice-hook-task.json",
            deck_agent::guard::hook_settings_of_a_task,
        )?,
        (_, false) => ice(".ice-hook.json", deck_agent::guard::hook_settings)?,
    };
    Ok(Start {
        session: match session {
            proto::Session::New(id) => provider::Session::New { id: id.into() },
            proto::Session::Resume(id) => provider::Session::Resume {
                id: id.into(),
                native: native(id),
            },
            proto::Session::ResumeAt(id, at) => provider::Session::ResumeAt {
                id: id.into(),
                native: native(id),
                at: at.into(),
            },
        },
        cwd: std::env::current_dir().unwrap_or_default(),
        model,
        mode,
        home: (host.provider() == provider::CODEX)
            .then(|| host.works_on())
            .flatten()
            .and_then(|a| crate::api::accounts::codex_slots().home(&a)),
        program: None,
        prompt: Some(prompt),
        settings,
        bound,
        kit,
        args,
    })
}

/// The program: on Windows an npm install is `claude.cmd`.
fn spawn(launch: &Launch, start: &dyn Fn(&mut Command) -> io::Result<Child>) -> io::Result<Child> {
    let mut candidates = vec![launch.program.clone()];
    if cfg!(windows) && launch.program.extension().is_none() {
        candidates.push(launch.program.with_extension("cmd"));
    }
    let mut last = None;
    for program in candidates {
        let mut command = crate::noninteractive_process::command(&program);
        command
            .args(&launch.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Herdr's own Claude hooks would claim the pane for `herdr:claude`;
            // this host reports the pane itself.
            .env_remove(crate::HERDR_ENV_VAR)
            .env_remove(PROVIDER_ENV)
            .env_remove(TASK_ENV)
            // No one can answer a git login prompt here: fail instead of waiting.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        for (var, value) in &launch.env {
            match value {
                Some(value) => command.env(var, value),
                None => command.env_remove(var),
            };
        }
        crate::api::ask::with_artifact_tools(&mut command);
        match start(&mut command) {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == io::ErrorKind::NotFound => last = Some(err),
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "program not found")))
}

/// Runs `claude` once, relaying its output until it exits.
fn run_claude(host: &Arc<Host>, session: proto::Session<'_>) -> io::Result<i32> {
    // This one is what a restart asked for until now wants.
    host.restart_pending.store(false, Ordering::Relaxed);
    let (proto::Session::New(opens)
    | proto::Session::Resume(opens)
    | proto::Session::ResumeAt(opens, _)) = session;
    let program = adapt(host, opens).map_err(io::Error::other)?;
    let ours = host.speaks() == CLAUDE;
    let Some(bound) = host.may_start() else {
        return Ok(-1);
    };
    if bound {
        let hold = hold_login()?;
        *host.login.lock().unwrap_or_else(PoisonError::into_inner) = Some(hold);
    }
    // Read before it starts: a login changed in between makes the server
    // start it again anyway.
    let account = match ours {
        true => crate::api::accounts::login_email(),
        false => host.works_on(),
    };
    let (id, at) = match session {
        proto::Session::New(id) | proto::Session::Resume(id) => (id, None),
        proto::Session::ResumeAt(id, at) => (id, Some(at.to_string())),
    };
    let base = match ours {
        true => crate::api::usage::base(id, at.is_some()),
        // The totals of the others begin with their program.
        false => json!({ "models": {}, "settled": true }),
    };
    let start = Start {
        program,
        ..start_of(host, session).map_err(io::Error::other)?
    };
    let launch = host.adapter().launch(&start);
    let launch = launch.map_err(|no| io::Error::other(no.message))?;
    // An attempt's program is known by its mark, and so is all it starts.
    let work = host
        .work()
        .as_ref()
        .map(|w| (Arc::clone(&w.tree), w.token.clone(), w.task.clone(), w.n));
    if host.over(&work) {
        return Ok(-1);
    }
    let started = now_ms();
    let mut child = match &work {
        Some((tree, token, ..)) => spawn(&launch, &|c| tree.spawn(c, token))?,
        None => spawn(&launch, &Command::spawn)?,
    };
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take().expect("piped stdin");
    *host.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    if host.over(&work) {
        // Said while it was started.
        if let Some((tree, ..)) = &work {
            tree.end(Duration::from_secs(3));
        }
        host.stop_tree();
    }
    let mut running = proto::running(id, account.as_deref());
    if !ours {
        running["provider"] = host.speaks().into();
    }
    // For `deck.usage`: what its totals begin with.
    running["usage_base"] = base;
    running["deck_at"] = started.into();
    host.emit(running);
    // Beside the reading: each of the two pipes may be full of a long line.
    let writer = {
        let (host, id) = (Arc::clone(host), id.to_string());
        std::thread::spawn(move || host.start_stdin(stdin, launch.lines, &id, at.as_deref()))
    };

    let errors = {
        let host = Arc::clone(host);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    host.note_line(&line);
                }
            }
        })
    };
    let said = BufReader::new(stdout).lines().map_while(Result::ok);
    let said = said.map(|line| host.adapter().line(&line));
    // (Not for a host that ends: how the turn stood is what counts then.)
    let last = std::iter::once_with(|| match host.retired.load(Ordering::Relaxed) {
        true => Step::default(),
        false => host.adapter().ended(None),
    });
    for line in said.chain(last).flat_map(|step| host.rows(step)) {
        match serde_json::from_str::<Value>(&line) {
            Ok(mut msg) if msg.is_object() => {
                host.named(&mut msg);
                host.goes_on_as(&msg);
                let confirmed = deck_agent::control_success_id(&msg).and_then(|id| {
                    host.settings
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(id)
                });
                let refused = deck_agent::control_error(&msg).and_then(|(id, why)| {
                    host.settings
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(id)
                        .map(|_| format!("Claude did not change it: {why}"))
                });
                host.hear(msg);
                if let Some(note) = confirmed {
                    host.emit(note);
                }
                if let Some(why) = refused {
                    host.emit(proto::host_state("log", Some(&why)));
                }
            }
            _ if line.trim().is_empty() => {}
            _ => host.note_line(&line),
        }
    }
    let _ = writer.join();
    {
        let mut stdin = host.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        *stdin = None;
        // (The next one is another host's, which counts for itself.)
        let left = if host.retired.load(Ordering::Relaxed) {
            Default::default()
        } else {
            host.sends().ended()
        };
        drop(stdin);
        host.note_unsure(&left.unsure);
        host.note_dropped(
            &left.given_up,
            "Claude ended on each of them again and again",
        );
    }
    let child = host
        .child
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(mut child) = child else {
        return Ok(-1);
    };
    let status = child.wait()?;
    let _ = errors.join();
    // Not its own end: how the turn stood is what counts now.
    if host.retired.load(Ordering::Relaxed) {
        return Ok(-1);
    }
    let code = status.code().unwrap_or(-1);
    host.emit(proto::host_state("exited", Some(&format!("code {code}"))));
    Ok(code)
}

/// `deck-server agent ...`; returns the process exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    let options = match parse_options(args) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    let (Ok(pane_id), Ok(socket)) = (
        std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR),
        std::env::var(crate::api::SOCKET_PATH_ENV_VAR),
    ) else {
        eprintln!("deck-server agent runs inside a deck-server pane (HERDR_PANE_ID and HERDR_SOCKET_PATH are not set)");
        return 2;
    };
    let resumed = options.resume.is_some();
    let session_id = options.resume.clone().unwrap_or_else(new_session_id);
    let (reports, states) = mpsc::channel();
    let epoch = format!("{}-{}", std::process::id(), now_ns() / 1_000_000);
    let socket = std::path::PathBuf::from(socket);
    let log = session::Log::new(&socket.with_file_name("sessions"), &epoch);
    let tasks = Written(socket.with_file_name("tasks"));
    crate::api::policy::tasks_are(Arc::new(tasks.clone()));
    let host = Arc::new_cyclic(|me| Host {
        pane_id,
        bounds: crate::config::config_dir(),
        names: Mutex::default(),
        socket,
        epoch,
        stream: Mutex::new(Stream {
            seq: 0,
            sent: 0,
            backlog: Backlog::default(),
            tracker: Tracker::default(),
            out: None,
        }),
        stdin: Mutex::new(None),
        ops: AtomicU64::new(1),
        used: AtomicBool::new(resumed),
        turned: AtomicBool::new(false),
        session_id: Mutex::new(session_id),
        reports,
        settings: Mutex::new(HashMap::new()),
        child: Mutex::new(None),
        restart_pending: AtomicBool::new(false),
        restarting: AtomicBool::new(false),
        upgrade_pending: AtomicBool::new(false),
        options: options.clone(),
        upgrade_noted: AtomicBool::new(false),
        sends: Mutex::default(),
        feeding: AtomicBool::new(false),
        interrupted: AtomicBool::new(false),
        going_on: Mutex::default(),
        retired: AtomicBool::new(false),
        over: AtomicBool::new(false),
        adapter: Mutex::new(Box::new(claude::Claude::default())),
        speaks: Mutex::new(CLAUDE.into()),
        provider: Mutex::new(CLAUDE.into()),
        log: Mutex::new(log),
        cards: Mutex::default(),
        owed: Mutex::default(),
        me: me.clone(),
        gate: Mutex::default(),
        policy: Box::new(crate::api::policy::Now),
        withheld: Mutex::default(),
        login: Mutex::default(),
        work: Mutex::default(),
        halted: AtomicBool::new(false),
        ended: Mutex::default(),
        account: Mutex::default(),
        waiting: Mutex::default(),
        running: Mutex::default(),
        moved: AtomicBool::new(false),
        tasks,
        chosen: AtomicBool::new(false),
        question: Mutex::default(),
    });
    let named = options.provider.clone();
    let named = named.or_else(|| std::env::var(PROVIDER_ENV).ok().filter(|p| !p.is_empty()));
    match (&options.resume, named) {
        (Some(session), _) => host.goes_on_with(session),
        (None, Some(provider)) => host.set_provider(&provider),
        (None, None) => {}
    }
    let title = host.provider();
    let title = catalog::title(&title);
    println!("{title} runs here without a terminal; Netrunner Deck shows this pane as a chat.");
    // Before anybody else speaks for this chat.
    host.take_left(true);
    println!("session {}", host.session());
    for task in [keep_events_linked, keep_inbox_linked] {
        let host = Arc::clone(&host);
        std::thread::spawn(move || task(host));
    }
    {
        let host = Arc::clone(&host);
        std::thread::spawn(move || report_states(host, states));
    }
    // The pane shows as a Claude chat from the start, before the first turn.
    let _ = host.reports.send(Status::Idle);

    let mut pause = Duration::from_secs(1);
    let mut away = false;
    loop {
        if host.retired.load(Ordering::Relaxed) {
            host.over.store(true, Ordering::Relaxed);
            std::thread::park();
            continue;
        }
        if host.halted.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        match host.turn() {
            Turn::Runs => away = false,
            Turn::Rests => {
                host.halted.store(true, Ordering::Relaxed);
                let text = "the task of this chat waits for its next attempt; messages are kept";
                host.emit(proto::host_state("log", Some(text)));
                continue;
            }
            Turn::Unknown => {
                if !std::mem::replace(&mut away, true) {
                    let text =
                        "deck-server does not say yet what this chat works on; messages are kept";
                    host.emit(proto::host_state("log", Some(text)));
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        }
        let started = Instant::now();
        let session_id = host.session();
        let resume_at = host.sends().resume_at();
        let session = match &resume_at {
            Some(at) => proto::Session::ResumeAt(&session_id, at),
            None if host.exists() => proto::Session::Resume(&session_id),
            None => proto::Session::New(&session_id),
        };
        let ran = run_claude(&host, session);
        // (It may have ended before it named its account, or not begun.)
        *host.login.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if host.retired.load(Ordering::Relaxed) {
            continue;
        }
        if let Err(err) = ran {
            let provider = host.provider();
            host.emit(proto::host_state(
                "exited",
                Some(&format!("could not run {provider}: {err}")),
            ));
        }
        if host.is_withheld() {
            // A change of login or policy asks for a restart, or is seen here.
            host.restarting.store(false, Ordering::Relaxed);
            let ended = Instant::now();
            while ended.elapsed() < Duration::from_secs(30)
                && !host.halted.load(Ordering::Relaxed)
                && !host.retired.load(Ordering::Relaxed)
                && !host.restart_pending.load(Ordering::Relaxed)
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            pause = Duration::from_secs(1);
            continue;
        }
        if host.restarting.swap(false, Ordering::Relaxed) {
            pause = Duration::from_secs(1);
            continue;
        }
        if started.elapsed() > Duration::from_secs(60) {
            pause = Duration::from_secs(1);
        }
        let ended = Instant::now();
        while ended.elapsed() < pause && !host.retired.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
        pause = (pause * 2).min(Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deck_work::policy::{Decision, Questions, What};

    /// A message's id is a uuid, or it gets another.
    const M1: &str = "00000000-0000-4000-8000-000000000001";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options() {
        assert_eq!(parse_options(&[]).unwrap(), Options::default());
        let o = parse_options(&args(&[
            "--resume",
            "abc",
            "--model",
            "opus",
            "--permission-mode",
            "plan",
            "--provider",
            "demo",
        ]))
        .unwrap();
        assert_eq!(o.provider.as_deref(), Some("demo"));
        assert_eq!(o.resume.as_deref(), Some("abc"));
        assert_eq!(o.model.as_deref(), Some("opus"));
        assert!(parse_options(&args(&["--resume"])).is_err());
        assert!(parse_options(&args(&["--permission-mode", "no such"])).is_err());
        assert!(parse_options(&args(&["--nope"])).is_err());
    }

    fn host(options: Options) -> Host {
        Host {
            pane_id: "p".into(),
            socket: "s".into(),
            epoch: "e".into(),
            stream: Mutex::new(Stream {
                seq: 0,
                sent: 0,
                backlog: Backlog::default(),
                tracker: Tracker::default(),
                out: None,
            }),
            stdin: Mutex::new(None),
            ops: AtomicU64::new(1),
            used: AtomicBool::new(false),
            turned: AtomicBool::new(false),
            session_id: Mutex::new("sid".into()),
            reports: mpsc::channel().0,
            settings: Mutex::new(HashMap::new()),
            child: Mutex::new(None),
            restart_pending: AtomicBool::new(false),
            restarting: AtomicBool::new(false),
            upgrade_pending: AtomicBool::new(false),
            options,
            upgrade_noted: AtomicBool::new(false),
            sends: Mutex::default(),
            feeding: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
            going_on: Mutex::default(),
            retired: AtomicBool::new(false),
            over: AtomicBool::new(false),
            adapter: Mutex::new(Box::new(claude::Claude::default())),
            speaks: Mutex::new(CLAUDE.into()),
            provider: Mutex::new(CLAUDE.into()),
            log: Mutex::default(),
            cards: Mutex::default(),
            owed: Mutex::default(),
            me: Weak::new(),
            gate: Mutex::default(),
            policy: Box::new(deck_work::fake::Allows),
            bounds: std::path::PathBuf::new(),
            names: Mutex::default(),
            withheld: Mutex::default(),
            login: Mutex::default(),
            work: Mutex::default(),
            halted: AtomicBool::new(false),
            ended: Mutex::default(),
            account: Mutex::default(),
            waiting: Mutex::default(),
            running: Mutex::default(),
            chosen: AtomicBool::new(false),
            question: Mutex::default(),
            moved: AtomicBool::new(false),
            tasks: Written("no such folder".into()),
        }
    }

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("deck-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn lines(left: &Left) -> Vec<(bool, String)> {
        let text = |l: &str| {
            let v: Value = serde_json::from_str(l).unwrap();
            deck_agent::orchestra::user_text(&v).unwrap()
        };
        let all = left.messages.iter();
        all.map(|m| (m.go_on.is_some(), text(&m.line))).collect()
    }

    #[test]
    fn the_next_host_goes_on_where_this_one_was_cut() {
        let dir = test_dir("leave");
        let new = |options| Host {
            socket: dir.join("s.sock"),
            ..host(options)
        };
        let send = |h: &Host, text: &str| {
            let op = Op::from_request("send", &json!({ "text": text })).unwrap();
            h.apply(op);
        };
        let h = new(Options {
            permission_mode: Some("plan".into()),
            ..Options::default()
        });
        h.emit(json!({ "type": "user", "message": { "content": "do" }, "uuid": "u" }));
        h.emit(json!({ "type": "control_request", "request_id": "r",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } }));
        send(&h, "later");
        let file = handover::file(&h.socket, &h.pane_id);
        h.write_left(&file, h.left(false), false);

        // It was not told which conversation: the file says.
        let next = new(Options::default());
        *next.session_id.lock().unwrap() = "another".into();
        next.take_left(true);
        assert_eq!(next.session(), "sid");
        assert_eq!(next.current_settings().1.as_deref(), Some("plan"));
        assert!(!file.exists());
        // Stopped again before `claude` took anything: the same, once.
        let left = next.left(false);
        let all = lines(&left);
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all[0].0 && all[0].1.contains("with Bash was not answered"));
        assert_eq!(all[1], (false, "later".to_string()));
        assert_eq!(left.messages[0].go_on, Some(1));
        // It began, and was cut once more.
        let id = left.messages[0].id.clone();
        let echo =
            json!({ "type": "user", "message": { "content": "go" }, "uuid": id, "isReplay": true });
        next.sends().heard(&echo);
        next.emit(echo);
        let left = next.left(false);
        assert_eq!(left.messages[0].go_on, Some(2));
        assert_eq!(lines(&left).len(), 2);
        // A turn that ends sets it back.
        next.emit(json!({ "type": "result", "result": "done" }));
        let left = next.left(false);
        assert_eq!(lines(&left), [(false, "later".to_string())]);
        assert_eq!(left.last.as_ref().unwrap().msg["result"], "done");
        assert_eq!(next.left(true).messages[0].go_on, Some(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_interrupted_turn_is_over() {
        let h = host(Options::default());
        h.emit(json!({ "type": "user", "message": { "content": "do" }, "uuid": "u" }));
        h.apply(Op::Interrupt);
        let left = h.left(false);
        assert!(left.messages.is_empty());
        assert_eq!(left.last.unwrap().msg["is_error"], true);
        // What `claude` writes about it is no new turn.
        h.emit(json!({ "type": "user",
            "message": { "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } }));
        assert!(h.left(false).messages.is_empty());
        // The next turn is another matter.
        h.emit(json!({ "type": "result", "result": "stopped" }));
        h.emit(json!({ "type": "user", "message": { "content": "more" }, "uuid": "v", "isReplay": true }));
        assert_eq!(h.left(false).messages.len(), 1);
        let ids = [1, 2].map(|_| h.left_as(false, "same").messages[0].id.clone());
        assert_eq!(ids, ["same", "same"]);
    }

    /// A chat on the demo provider, without its program.
    fn demo(dir: &std::path::Path) -> Arc<Host> {
        demo_under(dir, Box::new(deck_work::fake::Allows))
    }

    fn demo_under(dir: &std::path::Path, policy: Box<dyn Policy>) -> Arc<Host> {
        let h = Arc::new_cyclic(|me| Host {
            policy,
            bounds: dir.into(),
            socket: dir.join("s.sock"),
            log: Mutex::new(session::Log::new(&dir.join("sessions"), "e")),
            speaks: Mutex::new("demo".into()),
            provider: Mutex::new("demo".into()),
            adapter: Mutex::new(catalog::adapter("demo").unwrap()),
            me: me.clone(),
            ..host(Options::default())
        });
        h.log.lock().unwrap().open("demo", "sid", dir, None);
        let start = start_of(&h, proto::Session::New("sid")).unwrap();
        assert!(
            start.args.is_empty(),
            "Claude's arguments are not for others"
        );
        h.adapter().launch(&start).unwrap();
        h
    }

    fn hears(h: &Host, line: &str) {
        let step = h.adapter().line(line);
        for row in h.rows(step) {
            h.hear(serde_json::from_str(&row).unwrap());
        }
    }

    fn events(h: &Host) -> Vec<Value> {
        let all = h.lock().backlog.since(None);
        all.iter()
            .map(|e| serde_json::from_str(&e.msg).unwrap())
            .collect()
    }

    /// An attempt's calls: asked about under its mark, and told when they did
    /// not run after all.
    #[test]
    fn a_call_that_did_not_run_is_told() {
        use interprocess::local_socket::traits::Listener as _;
        let dir = test_dir("calls");
        let h = demo(&dir);
        let server = crate::ipc::bind_local_listener(&h.socket).unwrap();
        let (tx, told) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(stream) = server.accept() {
                let mut line = String::new();
                let mut stream = BufReader::new(stream);
                stream.read_line(&mut line).unwrap();
                let _ = write_line(
                    stream.get_mut(),
                    r#"{"id":"x","result":{"decision":"ask"}}"#,
                );
                if tx
                    .send(serde_json::from_str::<Value>(&line).unwrap())
                    .is_err()
                {
                    return;
                }
            }
        });
        let next = || told.recv_timeout(Duration::from_secs(5)).unwrap();
        let none = || told.recv_timeout(Duration::from_millis(200)).is_err();
        let call = |id: &str| Call {
            id: id.into(),
            tool: "Bash".into(),
            input: json!({ "command": "git push" }),
            cwd: None,
        };
        let cancel = |id: &str| json!({ "type": "control_cancel_request", "request_id": id });
        // Of no attempt: no mark, and nothing is told.
        h.decide(call("c-0"));
        assert!(next()["params"]["mark"].is_null());
        h.emit(json!({ "type": "result", "result": "" }));
        assert!(none());

        let token = "0123456789abcdef0123456789abcdef";
        h.take_turn(&json!({ "task": "t", "n": 1, "token": token, "session": "sid" }));
        let mark = h.mark().unwrap();
        assert!(deck_work::task::read_mark(&mark).is_some());
        for id in ["c-1", "c-2", "c-3", "c-4"] {
            h.decide(call(id));
            let asked = next();
            assert_eq!(asked["method"], "deck.guard.check");
            assert_eq!(asked["params"]["mark"], mark);
            assert_eq!(asked["params"]["tool_use_id"], id);
            let left = asked["params"]["until_ms"].as_u64().unwrap() - deck_accounts::now_ms();
            assert!(left <= 9000, "the server knows how long this waits");
        }
        let refused = |id: &str| {
            let said = next();
            assert_eq!(said["method"], "deck.guard.ended");
            let p = &said["params"];
            assert!(p["refused"] == true && p["mark"] == mark && p["tool_name"] == "Bash");
            assert_eq!(p["tool_use_id"], id);
            assert_eq!(p["tool_input"]["command"], "git push");
        };
        // The user says no, and yes.
        let mut child = Command::new("sort")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        *h.stdin.lock().unwrap() = child.stdin.take();
        let says = |id: &str, response: Value| {
            let request = json!({ "request_id": id, "response": response });
            h.apply(Op::from_request("respond", &request).unwrap());
        };
        says("c-1", json!({ "behavior": "deny", "message": "no" }));
        refused("c-1");
        says("c-2", json!({ "behavior": "allow", "updatedInput": {} }));
        // How it ended is told once; of one that ends with the turn nobody knows.
        h.goes(&call("c-6"));
        let row = json!({ "type": "user", "message": { "role": "user", "content": [{
            "type": "tool_result", "tool_use_id": "c-2", "is_error": false,
            "content": "made\nhttps://example.com/pull/1" }] } });
        h.emit(row.clone());
        h.emit(row);
        let end = next()["params"].take();
        assert!(end["tool_use_id"] == "c-2" && end["mark"] == mark && end["tool_name"] == "Bash");
        assert!(end["ok"] == true && end["left"] == false && end["refused"].is_null());
        assert_eq!(end["url"], "https://example.com/pull/1");
        assert!(none());
        h.calls_ended(&json!({ "type": "result", "result": "" }));
        let end = next()["params"].take();
        assert!(end["tool_use_id"] == "c-6" && end["left"] == true && end["ok"].is_null());
        // Codex: an approval with a name of its own ends with its item.
        *h.speaks.lock().unwrap() = CODEX.into();
        h.goes(&call("i-1:a-1"));
        h.goes(&call("i-10:a-1"));
        h.calls_ended(&json!({ "type": "user", "message": { "content": [{
            "type": "tool_result", "tool_use_id": "i-1", "is_error": false, "content": "" }] } }));
        let end = next()["params"].take();
        assert!(end["tool_use_id"] == "i-1:a-1" && end["ok"] == true);
        assert!(none(), "another item's goes on");
        h.running().clear();
        *h.speaks.lock().unwrap() = "demo".into();
        // Taken back by itself: another hook may have let it go.
        h.emit(cancel("c-3"));
        assert!(none());
        h.interrupted.store(true, Ordering::Relaxed);
        h.emit(cancel("c-4"));
        refused("c-4");
        h.stdin.lock().unwrap().take();
        child.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_server_that_is_silent_stops_all_but_reading() {
        let dir = test_dir("silent");
        let h = demo(&dir);
        let server = crate::ipc::bind_local_listener(&h.socket).unwrap();
        let of = |tool: &str| {
            let call = Call {
                id: "c".into(),
                tool: tool.into(),
                input: json!({}),
                cwd: None,
            };
            let said = h.verdict(&call, Duration::from_millis(1100));
            asks::goes(said.as_ref(), Some("bypassPermissions"), tool)
        };
        assert!(
            matches!(of("Bash"), asks::Goes::No(why) if why.contains("did not answer in time"))
        );
        assert_eq!(of("Read"), asks::Goes::Now);
        drop(server);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_chat_on_another_provider() {
        let dir = test_dir("demo");
        let h = demo(&dir);
        // Not begun: the next host is told whose it is.
        assert_eq!(h.continue_args(), ["--provider", "demo"]);
        assert_eq!(h.left(false).provider.as_deref(), Some("demo"));
        hears(&h, r#"{"hello":"sid"}"#);
        assert!(
            h.idle() && h.left(false).messages.is_empty(),
            "no turn is cut"
        );
        assert_eq!(h.continue_args(), ["--provider", "demo"]);
        let turn = |h: &Host, id: &str| {
            let row = json!({ "type": "user", "uuid": id, "message": { "content": "do" } });
            let (id, row) = (id.to_string(), row.to_string());
            h.lines_for(vec![provider::Op::Say { id, row }]).unwrap();
        };
        turn(&h, "m-a");
        hears(&h, r#"{"taken":"m-a"}"#);
        assert!(!h.idle());
        hears(&h, r#"{"end":"completed"}"#);
        assert_eq!(h.continue_args()[..2], ["--resume", "sid"]);
        assert_eq!(h.provider_of("sid"), "demo");
        assert_eq!(h.provider_of("another"), CLAUDE);

        // What it cannot do is said, and nothing is kept for it.
        let edit =
            json!({ "at": "u", "text": "x", "uuid": "00000000-0000-4000-8000-000000000000" });
        h.apply(Op::from_request("rewind", &edit).unwrap());
        let last = events(&h).pop().unwrap();
        assert_eq!(
            last["dropped"],
            json!(["00000000-0000-4000-8000-000000000000"])
        );
        let why = "the demo keeps no history";
        assert!(last["detail"].as_str().unwrap().contains(why));
        h.apply(Op::from_request("set", &json!({ "permission_mode": "plan" })).unwrap());
        let last = events(&h).pop().unwrap();
        assert!(last["detail"]
            .as_str()
            .unwrap()
            .contains("permission modes"));

        // A message is kept until it is taken, and a call is asked about.
        h.apply(Op::from_request("send", &json!({ "text": "do", "uuid": M1 })).unwrap());
        assert_eq!(h.sends().len(), 1);
        turn(&h, M1);
        hears(&h, &json!({ "taken": M1 }).to_string());
        assert!(h.sends().is_empty());
        assert!(!h.idle() && h.takes(false));
        let step = h
            .adapter()
            .line(r#"{"call":"c","tool":"Bash","input":{"command":"ls"}}"#);
        // (The server is away: nothing runs unseen.)
        h.decide(step.calls[0].clone());
        let last = events(&h).pop().unwrap();
        assert!(last["detail"].as_str().unwrap().contains("not answered"));
        assert!(h.cards().is_empty());
        let end = h.adapter().ended(None);
        h.rows(end)
            .iter()
            .for_each(|row| h.hear(serde_json::from_str(row).unwrap()));
        assert_eq!(events(&h).pop().unwrap()[provider::OUTCOME], "lost");
        assert!(h.idle());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_provider_calls_a_session_by_its_own_name() {
        let dir = test_dir("native");
        let h = demo(&dir);
        let init = r#"{"type":"system","subtype":"init","session_id":"n-1"}"#;
        assert!(h.kept(init).contains(r#""session_id":"sid""#));
        let start = start_of(&h, proto::Session::ResumeAt("sid", "u-1")).unwrap();
        let provider::Session::ResumeAt { id, native, .. } = start.session else {
            panic!("another session");
        };
        assert_eq!((id.as_str(), native.as_str()), ("sid", "n-1"));
        // Not kept: nobody hears the other name all the same.
        let nowhere = dir.join("file");
        std::fs::write(&nowhere, "").unwrap();
        *h.log.lock().unwrap() = session::Log::new(&nowhere, "e");
        h.log.lock().unwrap().open("demo", "sid", &dir, None);
        assert!(h.kept(init).contains(r#""session_id":"sid""#));
        let last = events(&h).pop().unwrap();
        assert!(last["detail"].as_str().unwrap().contains("not kept"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_interrupt_goes_to_a_program_that_takes_nothing_in_a_turn() {
        let h = host(Options::default());
        *h.speaks.lock().unwrap() = "none such".into();
        assert!(!h.takes(false) && h.takes(true));
        h.sends().again(None, now_ms());
        h.sends().give("m-1", "line", now_ms());
        assert!(!h.due(false) && h.due(true));
        assert!(h.sends().next(true, now_ms()).is_some());
        h.sends().stop_one("m-1");
        h.sends()
            .is_stopped(&json!({ "type": "user", "isReplay": true, "uuid": "m-1" }));
        assert!(h.due(false));
        h.sends().next(false, now_ms());
        assert!(!h.due(false));
    }

    /// A policy whose file is changed.
    #[derive(Clone, Default)]
    struct Closed(Arc<AtomicBool>);

    impl Closed {
        fn now(&self) -> Box<dyn Policy> {
            match self.0.load(Ordering::Relaxed) {
                true => Box::new(deck_work::fake::Denies("not this account".into())),
                false => Box::new(deck_work::fake::Allows),
            }
        }
    }

    impl Policy for Closed {
        fn decide(&self, who: &Who, what: &What) -> Decision {
            self.now().decide(who, what)
        }
        fn class_of(&self, path: &str) -> Option<Class> {
            self.now().class_of(path)
        }
        fn questions(&self, who: &Who) -> Questions {
            self.now().questions(who)
        }
    }

    #[test]
    fn what_may_not_go_out_is_kept_and_no_program_starts() {
        let dir = test_dir("closed");
        let send = |h: &Host| {
            h.apply(Op::from_request("send", &json!({ "text": "do", "uuid": M1 })).unwrap())
        };
        let closed = Closed::default();
        let h = demo_under(&dir, Box::new(closed.clone()));
        // Without a policy: started as ever, and nothing is held.
        assert_eq!(h.may_start(), Some(false));
        closed.0.store(true, Ordering::Relaxed);
        send(&h);
        assert_eq!(h.may_start(), None);
        assert!(h.is_withheld() && !h.restarting.load(Ordering::Relaxed));
        assert_eq!(h.may_start(), None);
        let held = events(&h);
        let held: Vec<_> = held.iter().filter(|e| e["held"] == "account").collect();
        assert_eq!(held.len(), 1, "said once");
        assert!(held[0]["detail"]
            .as_str()
            .unwrap()
            .contains("not this account"));
        // The next host is given it, and asks for itself.
        assert!(h.left(false).messages.iter().all(|m| m.held && m.id == M1));
        closed.0.store(false, Ordering::Relaxed);
        assert_eq!(h.may_start(), Some(false));
        assert!(!h.is_withheld() && h.left(false).messages.iter().all(|m| !m.held));
        // Closed by its folder, and so wherever it is opened next.
        let shut = Box::new(deck_work::fake::Denies(String::new()));
        let who = h.who();
        assert!(h.heed(|gate| {
            gate.begin(&*shut, who, 0);
            Says::Go
        }));
        assert_eq!(
            bound::read(&dir, "sid").unwrap().class,
            Some(Class::Private)
        );
        // Also if the program goes on under another name.
        let init = json!({ "type": "system", "subtype": "init", "session_id": "fork" });
        h.goes_on_as(&init);
        assert_eq!(bound::read(&dir, "fork"), bound::read(&dir, "sid"));
        // What ICE raised there counts here; one that cannot be read is the strictest.
        bound::raise(&dir, "fork", None, &["/w/acme".into()]).unwrap();
        assert_eq!(h.raised().seen, ["/w/acme"]);
        for file in std::fs::read_dir(dir.join(bound::FOLDER)).unwrap() {
            std::fs::write(file.unwrap().path(), "of a newer server").unwrap();
        }
        assert_eq!(h.raised().class, Some(Class::Private));
        assert_eq!(h.may_start(), Some(true));
        assert!(h.left(false).messages.iter().all(|m| m.held));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_task_changes_hands_in_its_chat() {
        let dir = test_dir("hands");
        let h = demo(&dir);
        let turn = |n: u32, session: &str, provider: &str, rests: bool| {
            json!({ "task": "t", "n": n, "token": "x", "session": session,
                "provider": provider, "model": "m-2", "rests": rests })
        };
        assert!(matches!(h.take_turn(&Value::Null), Turn::Runs) && h.work().is_none());
        // The chat becomes an attempt: its own session goes on.
        assert!(matches!(
            h.take_turn(&turn(1, "sid", "demo", false)),
            Turn::Runs
        ));
        assert_eq!((h.session(), h.provider()), ("sid".into(), "demo".into()));
        // Two workers' reports: the program took one, and was given the other.
        h.sends().again(None, now_ms());
        h.sends().give("r-1", "report 1", now_ms());
        h.sends().give("r-2", "report 2", now_ms());
        assert!(h.sends().next(true, now_ms()).is_some());
        h.sends()
            .heard(&json!({ "type": "user", "isReplay": true, "uuid": "r-1" }));
        assert!(matches!(
            h.take_turn(&turn(1, "sid", "demo", true)),
            Turn::Rests
        ));
        assert_eq!(h.session(), "sid", "until the next one begins");
        assert!(matches!(
            h.take_turn(&turn(2, "s-2", "claude", false)),
            Turn::Runs
        ));
        assert_eq!((h.session(), h.provider()), ("s-2".into(), CLAUDE.into()));
        assert_eq!(h.current_settings().0.as_deref(), Some("m-2"));
        assert!(!h.exists(), "it is not told what the one before said");
        let begun = h.sends().begin(("s-2", None), "s-2", now_ms()).unwrap();
        assert_eq!(begun.0, ["report 2"], "the other one once");
        assert!(h.sends().next(true, now_ms()).is_none());
        // What is still said to the one before does nothing.
        h.halt("t", 1);
        assert!(!h.halted.load(Ordering::Relaxed));
        // Without a model it takes its provider's, not the one of the pane.
        let mut bare = turn(3, "s-3", "claude", false);
        bare["model"] = Value::Null;
        assert!(matches!(h.take_turn(&bare), Turn::Runs));
        assert_eq!(h.current_settings().0, None);
        assert!(!h.continue_args().contains(&"--model".to_string()));
        // Over: a chat as any other.
        assert!(matches!(h.take_turn(&Value::Null), Turn::Runs) && h.work().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn whoever_may_not_work_under_the_next_login_ends_first() {
        let dir = test_dir("login");
        let closed = Closed::default();
        let h = Arc::new_cyclic(|me| Host {
            policy: Box::new(closed.clone()),
            bounds: dir.clone(),
            me: me.clone(),
            ..host(Options::default())
        });
        let asked = |h: &Host| {
            h.login_changes("claude:next");
            let all = events(h);
            let is = |e: &&Value| e[deck_agent::ASKED] == "claude:next";
            all.iter().filter(is).count()
        };
        // Nothing binds it: it goes on, and says so.
        h.may_start();
        assert!(asked(&h) == 1 && !h.is_withheld());
        // Bound, and the next account may not have it.
        bound::raise(&dir, "sid", Some(Class::Private), &[]).unwrap();
        h.may_start();
        closed.0.store(true, Ordering::Relaxed);
        assert!(asked(&h) == 2 && h.is_withheld());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_host_keeps_the_account_and_tells_what_the_user_took() {
        let dir = test_dir("chosen");
        let h = demo(&dir);
        hears(&h, r#"{"hello":"sid"}"#);
        // As its session's file has it, and as the attempt does.
        let mut log = session::Log::new(&h.sessions(), "e2");
        log.open("demo", "old", &dir, Some("demo:b"));
        let init = json!({ "type": "system", "subtype": "init", "session_id": "old" });
        log.row(init, 1).unwrap();
        h.goes_on_with("old");
        assert_eq!(h.account().as_deref(), Some("demo:b"));
        let said = json!({ "task": "t", "n": 1, "token": "x", "session": "sid",
            "provider": "demo", "account": "demo:a" });
        assert!(matches!(h.take_turn(&said), Turn::Runs));
        assert_eq!(h.account().as_deref(), Some("demo:a"), "a session it knows");
        // Another conversation is the attempt's from now on.
        assert!(h.chosen().is_none());
        h.apply(Op::Resume {
            session_id: "old".into(),
        });
        let line: Value = serde_json::from_str(&h.request_line("x")).unwrap();
        let chosen = &line["params"]["chosen"];
        assert!(chosen["session"] == "old" && chosen["account"] == "demo:b");
        assert_eq!(
            chosen["attempt"],
            json!({ "task": "t", "n": 1, "token": "x" })
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_server_that_hangs_is_asked_once() {
        use interprocess::local_socket::traits::Listener as _;
        let dir = test_dir("hangs");
        let h = demo(&dir);
        h.take_turn(&json!({ "task": "t", "n": 1, "token": "x", "session": "sid" }));
        let server = crate::ipc::bind_local_listener(&h.socket).unwrap();
        let (tx, asked) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(stream) = server.accept() {
                if tx.send(stream).is_err() {
                    return;
                }
            }
        });
        assert!(matches!(h.turn(), Turn::Unknown));
        assert!(matches!(h.turn(), Turn::Unknown));
        let first = asked.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(asked.try_recv().is_err(), "one question");
        // It ended: asked again.
        drop(first);
        assert!(matches!(h.turn(), Turn::Unknown));
        assert!(asked.recv_timeout(Duration::from_secs(5)).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_tasks_chat_waits_for_the_server() {
        let dir = test_dir("whose");
        let h = demo(&dir);
        assert!(!h.is_a_tasks() && matches!(h.turn(), Turn::Runs));
        // As a host that was replaced: it knows of the task from the disk alone.
        let dir = dir.join("tasks");
        let tasks = FileTasks::open(dir.clone()).unwrap();
        let attempt = |pane: &str| Attempt {
            n: 1,
            pane: pane.into(),
            ..Attempt::default()
        };
        let task = |id: &str, pane: &str| Task {
            id: id.into(),
            attempt: Some(attempt(pane)),
            ..Task::default()
        };
        let h = Arc::new_cyclic(|me| Host {
            pane_id: "p-1".into(),
            tasks: Written(dir.clone()),
            socket: dir.join("nobody.sock"),
            me: me.clone(),
            ..host(Options::default())
        });
        tasks.put(&task("other", "p-2")).unwrap();
        assert!(matches!(h.turn(), Turn::Runs));
        tasks.put(&task("own", "p-1")).unwrap();
        assert!(
            matches!(h.turn(), Turn::Unknown),
            "nothing starts without its mark"
        );
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_shell_an_attempt_left_goes_with_it() {
        use deck_work::tree::Left;
        let dir = test_dir("shell");
        let h = demo(&dir);
        let said = json!({ "task": "t", "n": 1, "token": "x", "session": "sid" });
        h.take_turn(&said);
        let tree = Arc::clone(&h.work().as_ref().unwrap().tree);
        let (program, args) = match cfg!(windows) {
            true => (
                "cmd",
                ["/C", "start /b ping -n 60 127.0.0.1 & ping -n 60 127.0.0.1"],
            ),
            false => ("sh", ["-c", "sleep 60 & sleep 60"]),
        };
        let launch = Launch {
            program: program.into(),
            args: args.map(String::from).to_vec(),
            ..Launch::default()
        };
        let child = spawn(&launch, &|c| tree.spawn(c, &Fence("x".into()))).unwrap();
        *h.child.lock().unwrap() = Some(child);
        let begun = Instant::now();
        while !matches!(tree.look(), Left::Runs(n) if n > 1) {
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "{:?}",
                tree.look()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        h.halt("t", 1);
        h.child.lock().unwrap().take().unwrap().wait().unwrap();
        assert_eq!(tree.look(), Left::Gone);
        assert!(h.halted.load(Ordering::Relaxed));
        // Also if it was between the server's word and its start.
        let kept = |h: &Host| {
            let work = h.work();
            let w = work.as_ref().unwrap();
            Some((Arc::clone(&w.tree), w.token.clone(), w.task.clone(), w.n))
        };
        // The user writes: it is asked again whether something may run.
        h.apply(Op::from_request("send", &json!({ "text": "do", "uuid": M1 })).unwrap());
        assert!(!h.halted.load(Ordering::Relaxed) && h.sends().len() == 1);
        assert!(
            h.over(&kept(&h)),
            "a message does not bring the attempt back"
        );
        assert!(matches!(h.take_turn(&said), Turn::Rests));
        assert!(matches!(
            h.take_turn(&json!({ "task": "t", "n": 2, "token": "y", "session": "s-2" })),
            Turn::Runs
        ));
        assert!(!h.over(&kept(&h)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_restart_keeps_the_mode_and_model_set_in_the_chat() {
        let h = host(Options {
            permission_mode: Some("default".into()),
            ..Options::default()
        });
        assert_eq!(h.current_settings(), (None, Some("default".into())));
        // Claude started, then the chat switched to BYPASS and another model.
        h.lock().tracker.observe(&serde_json::json!({
            "type": "system", "subtype": "init", "model": "opus", "permissionMode": "default"
        }));
        h.lock().tracker.observe(&serde_json::json!({
            "type": "deck_settings", "model": "sonnet", "permission_mode": "bypassPermissions"
        }));
        assert_eq!(
            h.current_settings(),
            (Some("sonnet".into()), Some("bypassPermissions".into()))
        );
        let args = h.continue_args();
        assert!(args
            .windows(2)
            .any(|w| w == ["--permission-mode", "bypassPermissions"]));
    }
}
