//! Orchestrators (ADR 0011): the pure part. A chat flagged MAIN hands work
//! to workers (`deck-server work start`) and is told by its server when one
//! of them stops; the server also bounds how far that goes on its own.
//!
//! Kept here: which chats are MAIN, who started whom, the journal of worker
//! events with their delivery state, the automatic-cycle counters and the
//! limits. The server (`server/src/api/orchestra.rs`) keeps it on disk and
//! feeds it; nothing here reads a clock or a file.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

pub const DAY_MS: u64 = 86_400_000;
/// A processed event is deleted this long after its ACK.
pub const EVENT_KEEP_MS: u64 = DAY_MS;
/// A closed worker's turn results are kept this long.
pub const RESULT_KEEP_MS: u64 = 7 * DAY_MS;
/// A signal that was sent but not acknowledged is sent again after this.
pub const RESEND_MS: u64 = 60_000;
/// How every signal line starts (Deck shows such a message as a note).
pub const SIGNAL_TAG: &str = "[deck:worker-events]";
/// All a MAIN writes when a worker's report needs no word from it: Deck does
/// not show such a message (`src/transcript.ts`).
pub const SILENT_TAG: &str = "[deck:nothing-to-add]";
/// Alone on a line: Deck shows a MAIN's chat what stands above it, and the
/// rest when DETAILS is clicked (`src/brief.ts`).
pub const DETAILS_TAG: &str = "[deck:details]";
/// How a MAIN's message starts that has its own word to the user in a turn
/// begun by reports. Without it Deck keeps the message in the report's DETAILS.
pub const NOTE_TAG: &str = "[deck:note]";
/// How a message from a chat that is not the worker's owner starts.
pub const SENDER_TAG: &str = "[deck:from";

/// The folder the server keeps orchestration in: next to its socket, as
/// pane ids repeat between the servers of one machine.
pub fn dir(socket: &std::path::Path) -> std::path::PathBuf {
    socket.with_file_name("orchestra")
}

/// The journal: MAIN flags, owners, worker events, cycle counters.
pub fn journal_file(socket: &std::path::Path) -> std::path::PathBuf {
    dir(socket).join("journal.json")
}

/// The paragraph a MAIN chat gets on top of the runtime one.
pub fn main_prompt() -> String {
    "You are a MAIN session of this server: an orchestrator. You do not do the user's work \
yourself, however small it looks: whatever needs a look at files, code, logs, a service, a \
channel or the web, a question too, goes to a worker. A new task or question: `deck-server \
work start --title T` (one worker per separate task of the user, with --key for a piece you \
may come back to, with --worktree when workers change the same repository in parallel). One \
that goes on with what an open worker of yours did: `work send ID` to that worker. Hand it on \
at once, without looking into it first, with all the worker needs to know, then tell the user \
in one sentence of at most 15 words what was handed on and end your turn (one task is two messages in this chat: this one \
and the worker's result): not what the task is about, \
what the worker will check or what comes next. One look now is a task like any other. A wish for something watched or \
repeated without the user (every minute, each new message, whenever X, until X happened, for a week) is a construct (bot): \
hand it to one worker, the wish word for word; it begins with `deck-server construct help` and decides by that alone, \
also whether a bot that exists is extended, on which node and for how long it lives. So does a wish that comes from the \
window of the bots. A worker also repairs or rewrites one. The bots that exist you \
manage yourself with `deck-server construct`: list, why one failed, period, pause, move, delete; ask which one \
when a name fits several nodes, and before a delete say what is lost. Yourself you otherwise only run `deck-server work`, plan, answer \
from what is already in this conversation, and put workers' results together. Do not use your \
built-in subagents instead of workers. Only when the user asks you to do something yourself, \
do it. That you did the last tasks yourself is no reason to do the next one. Start as many workers as there are \
independent parts, and go on with each result as it comes: never wait for all of them when one lets you go on. When a \
result needs a critic, one worker (`start --for review`) gets the report with the checks that passed and does not run them again; it looks for what breaks the task \
or what worked before and nothing else; after the fixes it checks exactly \
its findings and what the fixes touched, with nothing new, and then it is over. The same dispute twice without new proof you decide. You need not block in `work wait`: when \
a worker is done with what you gave it, waits for the user, fails or is closed, the server sends you one \
line that starts with [deck:worker-events]; read what you need with `work result ID --turn N`. \
The user \
sees each worker's report in this chat, right above, and can answer the worker from \
there: never repeat, retell or sum up what one worker said. In a turn that [deck:worker-events] began \
Deck hides your message, unless it starts with [deck:note]. Write such a note, of one or two sentences, only for what \
the report does not say: what several workers' results mean together, a mistake or a contradiction you see, a decision \
or an action needed from the user that it does not name. When there is nothing of the kind, which is usual, \
your whole message is [deck:nothing-to-add] and nothing else. People do not read long texts: every message of yours is \
at most three short sentences, the outcome and what you need from the user, with no headings and no lists. What the user may want beyond that goes \
below a line that is only [deck:details]; Deck shows it on a click. These rules on length and form stand above any other you were given. After your context was compacted, look at `work list`, \
`work task ID` and `work result ID` before going on. The server stops a pair of you and one \
worker after too many automatic rounds without the user; then say so and wait for them."
        .to_string()
}

/// What a MAIN is told on top while tasks are switched on (ADR 0018).
pub fn tasks_prompt() -> &'static str {
    "Work that has to outlive this session is a task: `deck-server task open TITLE --goal TEXT --here`, then `task note` for what \
was decided, and `task brief` when you come back to it. Only when it has parts that wait for each other, or a change that \
must be reviewed by another session, give the server a plan (`task plan FILE`, `deck-server task help` says how): it starts each step \
when its turn comes and tells you in a [deck:worker-events] line of one that is held or failed, and what then is yours to decide. \
Most wishes need neither: one worker, as before."
}

/// The paragraph a chat gets that another session started: how its reports
/// are laid out, as the user reads them in that session's chat.
pub fn worker_prompt() -> String {
    "Another session started you, and the user reads the last message of each of your turns in \
that session's chat, as your report. People do not read long texts: begin it with the outcome and \
what you need from the user, in one to three short sentences, with no headings and no lists. Everything else \
(what you checked, findings one by one, files, remarks) goes below a line that is only [deck:details]; Deck \
shows it on a click. Leave that line out when there is nothing to put below it. These rules on length and form \
stand above any other you were given. That session gets one report per task, when all of it is done: \
while subagents or sessions of yours still work, do not report on each that finishes; write the \
result of the whole when the last one is done."
        .to_string()
}

/// What happened to a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It waits for the user's answer (a permission, a question).
    Blocked,
    /// A turn ended well.
    Completed,
    /// A turn ended on an error that nothing retries.
    Failed,
    /// Its tab was closed.
    Closed,
    /// A step of a plan needs a look: `worker` is the task's id, there is no turn.
    Step,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Blocked => "blocked",
            Kind::Completed => "completed",
            Kind::Failed => "failed",
            Kind::Closed => "closed",
            Kind::Step => "step",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "blocked" => Kind::Blocked,
            "completed" => Kind::Completed,
            "failed" => Kind::Failed,
            "closed" => Kind::Closed,
            "step" => Kind::Step,
            _ => return None,
        })
    }
}

/// Where an event is on its way to the owner.
///
/// * `Recorded`: in the journal on disk; not yet known to be with the owner.
/// * `Acked`: the owner's `claude` took the signal into its conversation
///   (it echoed the message), or the owner read the worker itself.
/// * `Processed`: the owner finished a turn after that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Recorded,
    Acked,
    Processed,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Recorded => "recorded",
            Stage::Acked => "acked",
            Stage::Processed => "processed",
        }
    }

    fn parse(s: &str) -> Stage {
        match s {
            "acked" => Stage::Acked,
            "processed" => Stage::Processed,
            _ => Stage::Recorded,
        }
    }
}

/// One transition of a worker's state, for its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// `<worker>/<host epoch>/<event seq>`: the same transition always has
    /// the same id, so a replayed stream records nothing twice.
    pub id: String,
    pub worker: String,
    pub owner: String,
    /// The worker's turn it belongs to (1 = its first).
    pub turn: u64,
    pub kind: Kind,
    pub created_ms: u64,
    pub stage: Stage,
    /// When the signal was last handed to the owner's host.
    pub sent_ms: Option<u64>,
    /// The uuid of the signal that names it: the same when it is sent again.
    pub signal: Option<String>,
    /// The owner's host has the signal and gives it to its `claude`. (Not
    /// known after a restart of the server; the host knows the uuid.)
    pub kept: bool,
    pub acked_ms: Option<u64>,
    pub processed_ms: Option<u64>,
}

impl Event {
    fn to_json(&self) -> Value {
        json!({
            "event_id": self.id, "worker_id": self.worker, "owner_id": self.owner,
            // A close is not part of a turn.
            "turn_id": (!matches!(self.kind, Kind::Closed | Kind::Step)).then_some(self.turn),
            "type": self.kind.as_str(), "created_at": self.created_ms,
            "status": self.stage.as_str(), "sent_at": self.sent_ms, "acked_at": self.acked_ms,
            "processed_at": self.processed_ms, "signal_id": self.signal,
        })
    }

    fn from_json(v: &Value) -> Option<Event> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let n = |k: &str| v.get(k).and_then(Value::as_u64);
        Some(Event {
            id: s("event_id")?,
            worker: s("worker_id")?,
            owner: s("owner_id")?,
            turn: n("turn_id").unwrap_or(0),
            kind: Kind::parse(v.get("type")?.as_str()?)?,
            created_ms: n("created_at").unwrap_or(0),
            stage: Stage::parse(v.get("status").and_then(Value::as_str).unwrap_or("")),
            sent_ms: n("sent_at"),
            signal: s("signal_id"),
            kept: false,
            acked_ms: n("acked_at"),
            processed_ms: n("processed_at"),
        })
    }
}

/// What a worker's event means for its owner, if anything: the kind and
/// the turn it belongs to. `changed` is the status the event moved the
/// worker to, `meter` its meter after the event, `will_retry` whether the
/// server tries a failed turn again by itself.
///
/// Not an event: a turn that is tried again (a passing API failure) or one
/// the plan's limit cut (the account switch goes on with it, or the user
/// sees the limit in the chat); both are technical, and the turn's real
/// end follows.
pub fn transition(
    msg: &Value,
    changed: Option<crate::Status>,
    meter: &crate::meter::Meter,
    will_retry: bool,
) -> Option<(Kind, u64)> {
    if msg.get("type").and_then(Value::as_str) == Some("result") {
        let limit = meter.limit_hit || crate::meter::limit_reached(msg).is_some();
        if will_retry || limit {
            return None;
        }
        let failed = msg.get("is_error").and_then(Value::as_bool) == Some(true);
        let kind = if failed {
            Kind::Failed
        } else {
            Kind::Completed
        };
        return Some((kind, meter.turns));
    }
    (changed == Some(crate::Status::Blocked)).then_some((Kind::Blocked, meter.turns + 1))
}

/// What decides whether the end of a worker's turn is the end of its work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rest {
    /// It is idle and asks nothing.
    pub idle: bool,
    /// Built-in subagents of it at work.
    pub helpers: usize,
    /// Sessions it started whose result it still waits for, or has not
    /// taken in yet.
    pub sessions: bool,
    /// One of those waits for the user: that can take any time.
    pub session_blocked: bool,
    /// A turn has begun and nothing is written in it yet.
    pub begun: bool,
    /// A helper ended while the turn ran: one more turn may follow.
    pub may_follow: bool,
    /// Since the turn's end, and since the last sign of life.
    pub ended_ms: u64,
    pub silent_ms: u64,
}

/// Of the workers a session is owed a result by, each with its state and
/// whether it is unfinished: does one work, and does one wait for the user?
pub fn still_owed(workers: impl IntoIterator<Item = (crate::Status, bool)>) -> (bool, bool) {
    let (mut works, mut blocked) = (false, false);
    for (status, unfinished) in workers {
        match status {
            crate::Status::Blocked => blocked = true,
            crate::Status::Working => works = true,
            crate::Status::Idle => works |= unfinished,
        }
    }
    (works, blocked)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Not the end: say nothing to the owner yet.
    Wait,
    /// The result of the whole work: the owner gets it, and nothing more.
    Final,
    /// Tell what there is; the work may still go on.
    SoFar,
}

/// How long one more turn may take to begin by itself.
const FOLLOW_MS: u64 = 5_000;
/// A begun turn that writes nothing for so long was none (a local command).
pub const BEGUN_MS: u64 = 2 * 60 * 1000;
/// Helpers that gave no sign of life for so long are not waited for.
pub const SILENT_MS: u64 = 30 * 60 * 1000;

/// Whether the last turn's reply is a worker's result (ADR 0012: the owner
/// gets one per task, not one per turn).
pub fn verdict(r: &Rest) -> Verdict {
    if !r.idle {
        return Verdict::Wait;
    }
    if r.sessions {
        return Verdict::Wait;
    }
    if r.helpers > 0 {
        return if r.silent_ms >= SILENT_MS {
            Verdict::SoFar
        } else {
            Verdict::Wait
        };
    }
    if (r.begun && r.silent_ms < BEGUN_MS) || (r.may_follow && r.ended_ms < FOLLOW_MS) {
        return Verdict::Wait;
    }
    if r.session_blocked {
        return Verdict::SoFar;
    }
    Verdict::Final
}

/// The id of the transition the host event `seq` of `epoch` caused.
pub fn event_id(worker: &str, epoch: &str, seq: u64) -> String {
    format!("{worker}/{epoch}/{seq}")
}

/// The id of a hand-over of work to a worker.
pub fn handed_event_id(worker: &str, epoch: &str, at_ms: u64) -> String {
    format!("{worker}/{epoch}/handed-{at_ms}")
}

/// The id of a worker's close (one per worker and host).
pub fn closed_event_id(worker: &str, epoch: &str) -> String {
    format!("{worker}/{epoch}/closed")
}

/// What the server holds back on its own (issue 47). Read from
/// `<config>/orchestra.json`; a missing or broken value is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Automatic rounds in a row between one owner and one worker.
    pub cycles: u32,
    /// How deep workers may start workers (a chat nobody started is 0).
    pub depth: u32,
    /// Workers that work at the same time on this server, when the user set a
    /// number. Without one nothing counts them: from [`FREELY`] on, one more
    /// starts only while the node is not overloaded.
    pub workers: Option<u32>,
}

/// So many workers may work whatever the node's load is: a user who builds
/// something can still hand on a task.
pub const FREELY: usize = 8;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            cycles: 10,
            depth: 3,
            workers: None,
        }
    }
}

impl Limits {
    pub fn from_file(text: Option<&str>) -> Limits {
        let d = Limits::default();
        let v: Value = text
            .and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or(Value::Null);
        let n = |k: &str, min: u64| {
            v.get(k)
                .and_then(Value::as_u64)
                .filter(|n| *n >= min)
                .map(|n| n.min(10_000) as u32)
        };
        Limits {
            cycles: n("cycles", 1).unwrap_or(d.cycles),
            depth: n("depth", 0).unwrap_or(d.depth),
            workers: n("workers", 1),
        }
    }

    pub fn to_json(self) -> Value {
        json!({ "cycles": self.cycles, "depth": self.depth, "workers": self.workers })
    }

    /// The file with some values replaced (others, and unknown keys, stay).
    pub fn updated_file(text: Option<&str>, set: &Value) -> String {
        let mut v: Value = text
            .and_then(|t| serde_json::from_str(t).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        for key in ["cycles", "depth", "workers"] {
            if let Some(n) = set.get(key).and_then(Value::as_u64) {
                v[key] = json!(n);
            }
        }
        let now = Limits::from_file(Some(&v.to_string()));
        v["cycles"] = json!(now.cycles);
        v["depth"] = json!(now.depth);
        // A number nobody set must not become one by writing another.
        match now.workers {
            Some(n) => v["workers"] = json!(n),
            None => v["workers"] = Value::Null,
        }
        serde_json::to_string_pretty(&v).unwrap_or_default()
    }
}

/// The rounds one owner made with one worker since the user last wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pair {
    pub count: u32,
    pub paused: bool,
}

/// A send the cycle limit refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleStop {
    /// This refusal is the one that paused the pair: tell the user now.
    pub first: bool,
    pub limit: u32,
}

fn pair_key(owner: &str, worker: &str) -> String {
    format!("{owner}\t{worker}")
}

/// How the owner of a worker is written when a bot's run started it
/// (ADR 0016): no pane, so it gets no signals and shows in no chat.
const BOT_OWNER: &str = "bot:";

pub fn bot_owner(bot: &str) -> String {
    format!("{BOT_OWNER}{bot}")
}

pub fn is_bot(owner: &str) -> bool {
    owner.starts_with(BOT_OWNER)
}

/// The run of a bot that started a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotRun {
    pub bot: String,
    pub version: u32,
    pub task: Option<String>,
    pub run: String,
}

impl BotRun {
    pub fn to_json(&self) -> Value {
        json!({ "bot": self.bot, "version": self.version, "task": self.task, "run": self.run })
    }

    fn from_json(v: &Value) -> Option<BotRun> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Some(BotRun {
            bot: s("bot")?,
            version: v.get("version").and_then(Value::as_u64).unwrap_or(0) as u32,
            task: s("task"),
            run: s("run")?,
        })
    }
}

/// Everything the server keeps about orchestration, as one journal file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub mains: BTreeSet<String>,
    /// worker pane → the pane that started it.
    pub owners: BTreeMap<String, String>,
    pub events: Vec<Event>,
    pub cycles: BTreeMap<String, Pair>,
    /// Workers whose owner has the result of all it asked for. What such a
    /// worker does next, the user asked of it in its own chat: the owner
    /// hears nothing of that.
    pub settled: BTreeSet<String>,
    /// worker pane → the bot's run that started it, beside its owner.
    pub bots: BTreeMap<String, BotRun>,
    /// Sessions that worked for a bot until the user wrote in them.
    pub taken: BTreeSet<String>,
    /// worker pane → how deep its owner was, which is closed since.
    pub under: BTreeMap<String, u32>,
}

impl State {
    pub fn from_json(text: &str) -> State {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut s = State::default();
        for m in v
            .get("mains")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(m) = m.as_str() {
                s.mains.insert(m.to_string());
            }
        }
        for w in v
            .get("settled")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(w) = w.as_str() {
                s.settled.insert(w.to_string());
            }
        }
        let taken = v.get("taken").and_then(Value::as_array);
        for w in taken.into_iter().flatten().filter_map(Value::as_str) {
            s.taken.insert(w.to_string());
        }
        let under = v.get("under").and_then(Value::as_object);
        for (w, depth) in under.into_iter().flatten() {
            let depth = depth.as_u64().unwrap_or(0).min(64) as u32;
            s.under.insert(w.clone(), depth);
        }
        for (w, o) in v
            .get("owners")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(o) = o.as_str() {
                s.owners.insert(w.clone(), o.to_string());
            }
        }
        for (w, b) in v
            .get("bots")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some(b) = BotRun::from_json(b) {
                s.bots.insert(w.clone(), b);
            }
        }
        for e in v
            .get("events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(e) = Event::from_json(e) {
                s.events.push(e);
            }
        }
        for c in v
            .get("cycles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let t = |k: &str| c.get(k).and_then(Value::as_str);
            if let (Some(o), Some(w)) = (t("owner_id"), t("worker_id")) {
                s.cycles.insert(
                    pair_key(o, w),
                    Pair {
                        count: c.get("count").and_then(Value::as_u64).unwrap_or(0) as u32,
                        paused: c.get("paused").and_then(Value::as_bool).unwrap_or(false),
                    },
                );
            }
        }
        s
    }

    pub fn to_json(&self) -> Value {
        let cycles: Vec<Value> = self
            .cycles
            .iter()
            .filter_map(|(k, p)| {
                let (o, w) = k.split_once('\t')?;
                Some(json!({ "owner_id": o, "worker_id": w, "count": p.count, "paused": p.paused }))
            })
            .collect();
        json!({
            "mains": self.mains,
            "owners": self.owners,
            "events": self.events.iter().map(Event::to_json).collect::<Vec<_>>(),
            "cycles": cycles,
            "settled": self.settled,
            "taken": self.taken,
            "under": self.under,
            "bots": self.bots.iter().map(|(w, b)| (w.clone(), b.to_json())).collect::<serde_json::Map<_, _>>(),
        })
    }

    /// The bot's run `pane` works for: it, or whoever started its starter.
    pub fn bot_of(&self, pane: &str) -> Option<&BotRun> {
        let mut at = pane;
        for _ in 0..64 {
            if let Some(b) = self.bots.get(at) {
                return Some(b);
            }
            at = self.owners.get(at)?;
        }
        None
    }

    /// The bot whose user a question of `pane` goes to: as [`Self::bot_of`],
    /// but not where the user writes, nor in what was opened from there.
    pub fn asks_for(&self, pane: &str) -> Option<&BotRun> {
        let mut at = pane;
        for _ in 0..64 {
            if self.taken.contains(at) {
                return None;
            }
            if let Some(b) = self.bots.get(at) {
                return Some(b);
            }
            at = self.owners.get(at)?;
        }
        None
    }

    /// Every session that works for `bot`.
    pub fn panes_of(&self, bot: &str) -> Vec<String> {
        self.owners
            .keys()
            .filter(|w| self.bot_of(w).is_some_and(|b| b.bot == bot))
            .cloned()
            .collect()
    }

    /// Whether the worker's owner waits for a result of it.
    pub fn owes(&self, worker: &str) -> bool {
        self.owners.contains_key(worker) && !self.settled.contains(worker)
    }

    /// Whether `owner` has events of its workers it has not dealt with yet.
    pub fn has_unread(&self, owner: &str) -> bool {
        self.events
            .iter()
            .any(|e| e.owner == owner && e.stage != Stage::Processed)
    }

    /// How deep `pane` is: 0 when nobody started it.
    pub fn depth(&self, pane: &str) -> u32 {
        let mut depth = 0;
        let mut at = pane;
        while let Some(owner) = self.owners.get(at) {
            depth += 1;
            if let Some(above) = self.under.get(at) {
                return depth + above;
            }
            at = owner;
            if depth >= 64 {
                break;
            }
        }
        depth
    }

    /// Adds an event; `false` when the journal has that id already.
    pub fn record(&mut self, event: Event) -> bool {
        if self.events.iter().any(|e| e.id == event.id) {
            return false;
        }
        self.events.push(event);
        true
    }

    /// The owners that have a signal to get now.
    pub fn owners_due(&self, now_ms: u64) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in self.events.iter().filter(|e| e.is_due(now_ms)) {
            if !out.contains(&e.owner) {
                out.push(e.owner.clone());
            }
        }
        out
    }

    /// Takes what `owner` is to be told now (marks it sent), oldest first,
    /// with the uuid of the signal: one that was sent before, else all that is
    /// new. `keeps`: its host keeps what its `claude` has not taken.
    pub fn take_due(
        &mut self,
        owner: &str,
        now_ms: u64,
        keeps: bool,
    ) -> Option<(String, Vec<Event>)> {
        let due = |e: &Event| e.owner == owner && e.is_due(now_ms);
        let mut all = self.events.iter().filter(|e| due(e));
        let first = all.clone().next()?;
        let sent = all.find_map(|e| e.signal.clone());
        let id = sent
            .clone()
            .unwrap_or_else(|| crate::message_id(&format!("signal {owner} {}", first.id)));
        let mut out = Vec::new();
        for e in self
            .events
            .iter_mut()
            .filter(|e| due(e) && e.signal == sent)
        {
            e.sent_ms = Some(now_ms);
            e.signal = Some(id.clone());
            e.kept = keeps;
            out.push(e.clone());
        }
        Some((id, out))
    }

    /// This signal was never given to a host.
    pub fn not_sent(&mut self, owner: &str, id: &str) {
        let signal = |e: &&mut Event| e.owner == owner && e.signal.as_deref() == Some(id);
        for e in self.events.iter_mut().filter(signal) {
            (e.sent_ms, e.kept) = (None, false);
        }
    }

    /// The host of `owner` has these signals no more (`None`: it is another
    /// one): they are sent again. Returns those there are.
    pub fn signals_lost(&mut self, owner: &str, ids: Option<&[String]>) -> Vec<String> {
        let mut known = Vec::new();
        for e in self.events.iter_mut().filter(|e| e.owner == owner) {
            let Some(id) = &e.signal else { continue };
            if ids.is_none_or(|ids| ids.contains(id)) {
                e.kept = false;
                known.push(id.clone());
            }
        }
        known
    }

    /// The events of `owner` that were sent before and are due again: to
    /// be looked for in its conversation before they are sent once more.
    pub fn due_again(&self, owner: &str, now_ms: u64) -> Vec<String> {
        self.events
            .iter()
            .filter(|e| e.owner == owner && e.sent_ms.is_some() && e.is_due(now_ms))
            .map(|e| e.id.clone())
            .collect()
    }

    /// The owners that took events in and did not finish a turn since.
    pub fn owners_unprocessed(&self) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for e in self.events.iter().filter(|e| e.stage == Stage::Acked) {
            match out.iter_mut().find(|(o, _)| *o == e.owner) {
                Some((_, ids)) => ids.push(e.id.clone()),
                None => out.push((e.owner.clone(), vec![e.id.clone()])),
            }
        }
        out
    }

    /// The owner's `claude` echoed a signal with these ids. `true` when
    /// anything changed.
    pub fn ack(&mut self, owner: &str, ids: &[String], now_ms: u64) -> bool {
        let mut changed = false;
        for e in self.events.iter_mut() {
            if e.owner == owner && e.stage == Stage::Recorded && ids.contains(&e.id) {
                e.stage = Stage::Acked;
                e.acked_ms = Some(now_ms);
                changed = true;
            }
        }
        changed
    }

    /// The owner finished a turn: what it had taken in is processed.
    pub fn processed(&mut self, owner: &str, now_ms: u64) -> bool {
        let mut changed = false;
        for e in self.events.iter_mut() {
            if e.owner == owner && e.stage == Stage::Acked {
                e.stage = Stage::Processed;
                e.processed_ms = Some(now_ms);
                changed = true;
            }
        }
        changed
    }

    /// The owner looked at the worker itself (`work wait`, `work result`):
    /// what it could see there needs no signal any more.
    pub fn seen_by_owner(&mut self, owner: &str, worker: &str, now_ms: u64) -> bool {
        let mut changed = false;
        for e in self.events.iter_mut() {
            if e.owner == owner && e.worker == worker && e.stage == Stage::Recorded {
                e.stage = Stage::Processed;
                e.acked_ms = Some(now_ms);
                e.processed_ms = Some(now_ms);
                changed = true;
            }
        }
        changed
    }

    /// A worker with an event its owner has not taken in yet: its results
    /// must stay.
    pub fn has_open_event(&self, worker: &str) -> bool {
        self.events
            .iter()
            .any(|e| e.worker == worker && e.stage != Stage::Processed)
    }

    /// Deletes processed events whose ACK is a day old. `true` when any went.
    pub fn cleanup(&mut self, now_ms: u64) -> bool {
        let before = self.events.len();
        self.events.retain(|e| {
            !(e.stage == Stage::Processed
                && e.acked_ms
                    .is_some_and(|t| now_ms.saturating_sub(t) >= EVENT_KEEP_MS))
        });
        self.events.len() != before
    }

    /// A pane was closed for good. Its `closed` event (it is the worker
    /// there) stays for its owner; what it owned goes.
    pub fn forget_pane(&mut self, pane: &str) -> bool {
        let before = (
            self.mains.len(),
            self.owners.len(),
            self.events.len(),
            self.cycles.len(),
        );
        // Those it started stay as deep as they were.
        let depth = self.depth(pane);
        if depth > 0 {
            for (worker, _) in self.owners.iter().filter(|(_, o)| *o == pane) {
                self.under.entry(worker.clone()).or_insert(depth);
            }
        }
        self.under.remove(pane);
        self.mains.remove(pane);
        self.owners.remove(pane);
        self.settled.remove(pane);
        self.bots.remove(pane);
        self.taken.remove(pane);
        self.events.retain(|e| e.owner != pane);
        self.cycles.retain(|k, _| {
            k.split_once('\t')
                .is_some_and(|(o, w)| o != pane && w != pane)
        });
        before
            != (
                self.mains.len(),
                self.owners.len(),
                self.events.len(),
                self.cycles.len(),
            )
    }

    /// The owner sends its worker one more message on its own. Counted;
    /// refused once `limit` rounds went by without the user.
    pub fn cycle(&mut self, owner: &str, worker: &str, limit: u32) -> Result<u32, CycleStop> {
        let pair = self.cycles.entry(pair_key(owner, worker)).or_default();
        if pair.paused {
            return Err(CycleStop {
                first: false,
                limit,
            });
        }
        if pair.count >= limit {
            pair.paused = true;
            return Err(CycleStop { first: true, limit });
        }
        pair.count += 1;
        Ok(pair.count)
    }

    /// The message of the last round was not taken: it was none.
    pub fn uncycle(&mut self, owner: &str, worker: &str) {
        if let Some(pair) = self.cycles.get_mut(&pair_key(owner, worker)) {
            pair.count = pair.count.saturating_sub(1);
        }
    }

    /// The user wrote in `pane`: its rounds with its own workers start
    /// again, and so do its owner's rounds with it. A bot's session is the
    /// user's chat from now on ([`Self::asks_for`]).
    pub fn user_wrote(&mut self, pane: &str) -> bool {
        let before = self.cycles.len();
        self.cycles.retain(|k, _| {
            k.split_once('\t')
                .is_some_and(|(o, w)| o != pane && w != pane)
        });
        let taken = self.bot_of(pane).is_some() && self.taken.insert(pane.to_string());
        taken || self.cycles.len() != before
    }

    /// The workers `owner` may not write to until the user does.
    pub fn paused_workers(&self, owner: &str) -> Vec<String> {
        self.cycles
            .iter()
            .filter(|(_, p)| p.paused)
            .filter_map(|(k, _)| k.split_once('\t'))
            .filter(|(o, _)| *o == owner)
            .map(|(_, w)| w.to_string())
            .collect()
    }
}

impl Event {
    fn is_due(&self, now_ms: u64) -> bool {
        self.stage == Stage::Recorded
            && !self.kept
            && self
                .sent_ms
                .is_none_or(|t| now_ms.saturating_sub(t) >= RESEND_MS)
    }
}

/// Ends the id of a [`Kind::Step`] that says only that nothing moves.
const QUIET: &str = "/quiet";

/// The one line an owner gets for these events. `label` names a worker
/// beyond its id (its key or title), when there is anything to say.
pub fn signal_text(events: &[Event], label: impl Fn(&str) -> Option<String>) -> String {
    let parts: Vec<String> = events
        .iter()
        .map(|e| {
            let name = match label(&e.worker) {
                Some(l) if !l.is_empty() => format!("{} [{}]", e.worker, one_line(&l)),
                _ => e.worker.clone(),
            };
            let what = match e.kind {
                Kind::Blocked => format!("turn {} waits for the user", e.turn),
                Kind::Completed => format!("turn {} completed", e.turn),
                Kind::Failed => format!("turn {} failed", e.turn),
                Kind::Closed => "was closed".to_string(),
                Kind::Step => {
                    let id = &e.worker;
                    if e.id.ends_with(QUIET) {
                        return format!(
                            "task {id} is quiet for a while and goes on; if it hangs: deck-server task handover {id} --why TEXT, or cancel (event {})",
                            e.id
                        );
                    }
                    return format!(
                        "task {id} needs a look: deck-server task show {id} (event {})",
                        e.id
                    );
                }
            };
            format!("{name} {what} (event {})", e.id)
        })
        .collect();
    format!(
        "{SIGNAL_TAG} {}. Read a turn with: deck-server work result ID --turn N",
        parts.join("; ")
    )
}

fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '[' | ']' | '(' | ')') {
                ' '
            } else {
                c
            }
        })
        .collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What an owner gets when the server finds it idle with events it took in
/// and never finished a turn on (the server or the session was restarted
/// in between). It names no event, so nothing is acknowledged twice.
pub fn resume_text() -> String {
    format!(
        "{SIGNAL_TAG} The session was restarted while you handled the worker events above. Go on with them."
    )
}

/// How an event is written in a signal line, and so in the conversation.
pub fn event_mark(id: &str) -> String {
    format!("(event {id})")
}

/// Whether the server says this to an owner, not the user.
pub fn is_signal(text: &str) -> bool {
    text.trim_start().starts_with(SIGNAL_TAG)
}

/// The event ids a signal line names; empty for any other text.
pub fn signal_ids(text: &str) -> Vec<String> {
    if !is_signal(text) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("(event ") {
        rest = &rest[at + "(event ".len()..];
        if let Some(end) = rest.find(')') {
            let id = rest[..end].trim();
            if !id.is_empty() && !id.contains(char::is_whitespace) {
                out.push(id.to_string());
            }
            rest = &rest[end..];
        }
    }
    out
}

/// The text of a user message event (`--replay-user-messages` echo).
pub fn user_text(msg: &Value) -> Option<String> {
    if msg.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    match msg.pointer("/message/content")? {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let text: Vec<&str> = blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect();
            (!text.is_empty()).then(|| text.join("\n"))
        }
        _ => None,
    }
}

/// A message one agent sends another that is not its own worker, with who
/// sent it in front.
pub fn labelled(sender: &str, sender_is_main: bool, text: &str) -> String {
    let role = if sender_is_main {
        "MAIN session"
    } else {
        "session"
    };
    format!("{SENDER_TAG} {role} {sender}] {text}")
}

/// What the owner is told (and the user reads in its chat) when the cycle
/// limit pauses it and one worker.
pub fn cycle_pause_text(worker: &str, limit: u32) -> String {
    format!(
        "Paused: {limit} automatic rounds with session {worker} went by without the user. \
Nothing more is sent to it until the user writes in this chat (all its workers go on) or in \
that session (only it goes on). Other workers are not affected."
    )
}

/// The results of a worker's turns, as its file holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Results {
    pub turns: BTreeMap<u64, TurnResult>,
    /// When its tab was closed.
    pub closed_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnResult {
    /// The host event that ended the turn (`<epoch>/<seq>`): the same
    /// result seen again (a replay after a server restart) is the same turn.
    pub source: Option<String>,
    pub text: Option<String>,
    pub failed: bool,
    pub ended_ms: u64,
}

impl Results {
    pub fn from_json(text: &str) -> Results {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut out = Results {
            closed_ms: v.get("closed_at").and_then(Value::as_u64),
            ..Default::default()
        };
        for t in v
            .get("turns")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(n) = t.get("turn_id").and_then(Value::as_u64) {
                out.turns.insert(
                    n,
                    TurnResult {
                        source: t.get("source").and_then(Value::as_str).map(str::to_string),
                        text: t.get("text").and_then(Value::as_str).map(str::to_string),
                        failed: t.get("failed").and_then(Value::as_bool).unwrap_or(false),
                        ended_ms: t.get("ended_at").and_then(Value::as_u64).unwrap_or(0),
                    },
                );
            }
        }
        out
    }

    pub fn to_json(&self) -> Value {
        let turns: Vec<Value> = self
            .turns
            .iter()
            .map(|(n, t)| json!({ "turn_id": n, "source": t.source, "text": t.text, "failed": t.failed, "ended_at": t.ended_ms }))
            .collect();
        json!({ "turns": turns, "closed_at": self.closed_ms })
    }

    /// Past its keep time (7 days after the close) and not held by an event.
    pub fn expired(&self, now_ms: u64, has_open_event: bool) -> bool {
        !has_open_event
            && self
                .closed_ms
                .is_some_and(|t| now_ms.saturating_sub(t) >= RESULT_KEEP_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, worker: &str, owner: &str, kind: Kind, at: u64) -> Event {
        Event {
            id: id.into(),
            worker: worker.into(),
            owner: owner.into(),
            turn: 1,
            kind,
            created_ms: at,
            stage: Stage::Recorded,
            sent_ms: None,
            signal: None,
            kept: false,
            acked_ms: None,
            processed_ms: None,
        }
    }

    #[test]
    fn tasks_are_three_sentences_and_only_said_when_they_are_on() {
        let p = tasks_prompt();
        assert_eq!(p.matches(". ").count() + 1, 3);
        assert!(p.contains(SIGNAL_TAG) && !p.contains('"') && !p.contains('\n'));
        assert!(!main_prompt().contains("deck-server task "));
    }

    #[test]
    fn main_prompt_says_what_a_main_does() {
        let p = main_prompt();
        let words = p.split_whitespace().count();
        assert!((60..=720).contains(&words), "{words} words");
        assert!(
            p.contains(SIGNAL_TAG)
                && p.contains(SILENT_TAG)
                && p.contains(NOTE_TAG)
                && p.contains(DETAILS_TAG)
                && p.contains("--turn")
                && p.contains("compacted")
                && p.contains("construct help")
        );
        // It goes on a command line (`claude` may be a `.cmd` on Windows).
        assert!(!p.contains('"') && !p.contains('\n'));
    }

    #[test]
    fn worker_prompt_asks_for_a_short_report() {
        let p = worker_prompt();
        assert!(p.contains(DETAILS_TAG));
        assert!(!p.contains('"') && !p.contains('\n'));
    }

    #[test]
    fn a_result_is_final_only_when_nothing_is_at_work() {
        let done = Rest {
            idle: true,
            ..Default::default()
        };
        assert_eq!(verdict(&done), Verdict::Final);
        let is = |r: Rest| verdict(&r);
        assert_eq!(
            is(Rest {
                idle: false,
                ..done
            }),
            Verdict::Wait
        );
        // Subagents: waited for, but not for ever.
        let helpers = Rest { helpers: 7, ..done };
        assert_eq!(is(helpers), Verdict::Wait);
        let silent_ms = SILENT_MS;
        assert_eq!(
            is(Rest {
                silent_ms,
                ..helpers
            }),
            Verdict::SoFar
        );
        // Sessions of its own: the server knows for certain that they work.
        let sessions = Rest {
            sessions: true,
            silent_ms,
            ..done
        };
        assert_eq!(is(sessions), Verdict::Wait);
        assert_eq!(
            is(Rest {
                session_blocked: true,
                ..done
            }),
            Verdict::SoFar
        );
        // The last subagent ended while the turn ran: a turn may follow.
        let last = Rest {
            may_follow: true,
            ..done
        };
        assert_eq!(is(last), Verdict::Wait);
        assert_eq!(
            is(Rest {
                ended_ms: 5_000,
                ..last
            }),
            Verdict::Final
        );
        let begun = Rest {
            begun: true,
            ended_ms: 60_000,
            silent_ms: 60_000,
            ..done
        };
        assert_eq!(is(begun), Verdict::Wait);
        assert_eq!(
            is(Rest {
                silent_ms: BEGUN_MS,
                ..begun
            }),
            Verdict::Final
        );
    }

    #[test]
    fn a_worker_s_stream_becomes_events_per_transition() {
        let mut t = crate::Tracker::default();
        let mut seen = Vec::new();
        let mut feed = |t: &mut crate::Tracker, msg: Value, will_retry: bool| {
            let changed = t.observe(&msg);
            if let Some(e) = transition(&msg, changed, &t.meter, will_retry) {
                seen.push(e);
            }
        };
        let ask = |id: &str| json!({"type":"control_request","request_id":id,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}});
        // Turn 1: two permission requests, then a good end.
        feed(
            &mut t,
            json!({"type":"user","message":{"role":"user","content":"task"}}),
            false,
        );
        feed(&mut t, ask("q1"), false);
        feed(
            &mut t,
            json!({"type":"deck_resolved","request_id":"q1"}),
            false,
        );
        feed(
            &mut t,
            json!({"type":"assistant","message":{"content":[]}}),
            false,
        );
        feed(&mut t, ask("q2"), false);
        feed(
            &mut t,
            json!({"type":"deck_resolved","request_id":"q2"}),
            false,
        );
        feed(
            &mut t,
            json!({"type":"result","subtype":"success","is_error":false,"result":"done"}),
            false,
        );
        // Turn 2: an API failure that is retried (no event), then the retry fails for good.
        feed(
            &mut t,
            json!({"type":"user","message":{"role":"user","content":"more"}}),
            false,
        );
        feed(
            &mut t,
            json!({"type":"result","is_error":true,"api_error_status":529,"result":"API Error: 529 overloaded"}),
            true,
        );
        feed(
            &mut t,
            json!({"type":"user","message":{"role":"user","content":"continue"}}),
            false,
        );
        feed(
            &mut t,
            json!({"type":"result","is_error":true,"result":"boom"}),
            false,
        );
        // Turn 4: cut by the plan's limit: not an event.
        feed(
            &mut t,
            json!({"type":"user","message":{"role":"user","content":"again"}}),
            false,
        );
        feed(
            &mut t,
            json!({"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your limit"}),
            false,
        );
        assert_eq!(
            seen,
            [
                (Kind::Blocked, 1),
                (Kind::Blocked, 1),
                (Kind::Completed, 1),
                (Kind::Failed, 3),
            ]
        );
    }

    #[test]
    fn the_same_transition_is_recorded_once() {
        let mut s = State::default();
        let id = event_id("w1:p2", "10-20", 57);
        assert_eq!(id, "w1:p2/10-20/57");
        assert!(s.record(ev(&id, "w1:p2", "w1:p1", Kind::Completed, 1)));
        assert!(!s.record(ev(&id, "w1:p2", "w1:p1", Kind::Completed, 2)));
        assert_eq!(s.events.len(), 1);
    }

    #[test]
    fn delivery_goes_recorded_acked_processed_and_resends_until_the_ack() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        s.record(ev("b/e/2", "b", "m", Kind::Blocked, 0));
        s.record(ev("c/e/3", "c", "other", Kind::Failed, 0));
        assert_eq!(s.owners_due(10), vec!["m".to_string(), "other".to_string()]);
        let (signal, batch) = s.take_due("m", 10, false).unwrap();
        assert_eq!(batch.len(), 2);
        // Sent, not acknowledged: nothing more to send for a minute, then again.
        assert!(s.take_due("m", 20, false).is_none());
        assert_eq!(s.owners_due(20), vec!["other".to_string()]);
        let (again, events) = s.take_due("m", 10 + RESEND_MS, false).unwrap();
        assert_eq!((again, events.len()), (signal, 2));
        assert_eq!(s.due_again("m", 10 + 2 * RESEND_MS), ["a/e/1", "b/e/2"]);
        assert!(s.due_again("other", 10 + 2 * RESEND_MS).is_empty());
        assert!(s.owners_unprocessed().is_empty());
        // The echo names the ids: acked, never sent again.
        let text = signal_text(&batch, |_| None);
        assert!(s.ack("m", &signal_ids(&text), 100));
        assert!(!s.ack("m", &signal_ids(&text), 101));
        assert!(s.take_due("m", 10 + 5 * RESEND_MS, false).is_none());
        assert!(s.has_open_event("a"));
        assert_eq!(
            s.owners_unprocessed(),
            [(
                "m".to_string(),
                vec!["a/e/1".to_string(), "b/e/2".to_string()]
            )]
        );
        assert!(signal_ids(&resume_text()).is_empty());
        assert!(text.contains(&event_mark("a/e/1")));
        // The owner's turn ended.
        assert!(s.processed("m", 200));
        assert!(!s.has_open_event("a"));
        assert_eq!(s.events[0].stage, Stage::Processed);
        assert_eq!(s.events[2].stage, Stage::Recorded);
    }

    #[test]
    fn a_signal_that_was_never_sent_is_due_at_once() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        let (id, _) = s.take_due("m", 10, true).unwrap();
        s.not_sent("other", &id);
        assert!(s.owners_due(20).is_empty());
        s.not_sent("m", &id);
        assert!(s.due_again("m", 20).is_empty(), "nothing to look for");
        assert_eq!(s.take_due("m", 20, true).unwrap().0, id);
    }

    #[test]
    fn a_signal_its_host_keeps_is_sent_again_only_when_that_lost_it() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        let (first, _) = s.take_due("m", 0, true).unwrap();
        assert!(s.take_due("m", 100 * RESEND_MS, true).is_none());
        let another = "another".to_string();
        assert!(s
            .signals_lost("m", Some(std::slice::from_ref(&another)))
            .is_empty());
        s.signals_lost("x", None);
        assert!(s.owners_due(100 * RESEND_MS).is_empty());
        // Given up by the host; meanwhile there is something new: that is a
        // signal of its own.
        s.record(ev("b/e/2", "b", "m", Kind::Completed, 0));
        let known = s.signals_lost("m", Some(&[another, first.clone()]));
        assert_eq!(known, std::slice::from_ref(&first));
        let (again, events) = s.take_due("m", RESEND_MS, true).unwrap();
        assert_eq!((&again, events.len()), (&first, 1));
        let (other, events) = s.take_due("m", RESEND_MS, true).unwrap();
        assert_eq!(events[0].id, "b/e/2");
        assert_ne!(other, first);
        // Another host; and a server that read its journal again.
        s.signals_lost("m", None);
        assert_eq!(s.take_due("m", 2 * RESEND_MS, true).unwrap().0, first);
        let mut s = State::from_json(&s.to_json().to_string());
        assert_eq!(s.take_due("m", 3 * RESEND_MS, true).unwrap().0, first);
    }

    #[test]
    fn an_ack_of_another_owner_changes_nothing() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        assert!(!s.ack("x", &["a/e/1".to_string()], 5));
        assert_eq!(s.events[0].stage, Stage::Recorded);
    }

    #[test]
    fn what_the_owner_read_itself_needs_no_signal() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        s.record(ev("b/e/1", "b", "m", Kind::Completed, 0));
        assert!(s.seen_by_owner("m", "a", 7));
        assert_eq!(s.take_due("m", 8, false).unwrap().1.len(), 1);
        assert!(!s.seen_by_owner("x", "b", 9));
    }

    #[test]
    fn cleanup_needs_processed_and_a_day_since_the_ack() {
        let mut s = State::default();
        s.record(ev("a/e/1", "a", "m", Kind::Completed, 0));
        s.record(ev("b/e/1", "b", "m", Kind::Completed, 0));
        s.record(ev("c/e/1", "c", "m", Kind::Completed, 0));
        s.ack("m", &["a/e/1".to_string(), "b/e/1".to_string()], 1_000);
        // b stays acked only: its owner has not finished the turn.
        s.events[0].stage = Stage::Processed;
        assert!(!s.cleanup(1_000 + EVENT_KEEP_MS - 1));
        assert!(s.cleanup(1_000 + EVENT_KEEP_MS));
        let left: Vec<&str> = s.events.iter().map(|e| e.id.as_str()).collect();
        // Old but not processed (b) and never acked (c) are kept, however old.
        assert_eq!(left, ["b/e/1", "c/e/1"]);
        assert!(!s.cleanup(u64::MAX));
    }

    #[test]
    fn signal_line_names_every_event_and_reads_back() {
        let mut a = ev("w1:p2/9-9/5", "w1:p2", "m", Kind::Completed, 0);
        a.turn = 4;
        let b = ev("w1:p3/9-9/closed", "w1:p3", "m", Kind::Closed, 0);
        let text = signal_text(&[a, b], |w| {
            (w == "w1:p2").then(|| "api] (x)\nfix".to_string())
        });
        assert!(text.starts_with(SIGNAL_TAG));
        assert!(!text.contains('\n'));
        assert!(text.contains("w1:p2 [api x fix] turn 4 completed (event w1:p2/9-9/5)"));
        assert!(text.contains("w1:p3 was closed"));
        assert_eq!(signal_ids(&text), ["w1:p2/9-9/5", "w1:p3/9-9/closed"]);
        assert!(signal_ids("please look at (event x/y/1)").is_empty());
        let step = ev("t/build/told/9", "t/build", "m", Kind::Step, 0);
        let one = signal_text(&[step], |_| None);
        assert!(one.contains("task t/build needs a look: deck-server task show t/build (event"));
        assert_eq!(signal_ids(&one), ["t/build/told/9"]);
        let quiet = ev("t/build/told/a1/quiet", "t/build", "m", Kind::Step, 0);
        let one = signal_text(&[quiet], |_| None);
        assert!(one.contains("task t/build is quiet for a while and goes on"));
        assert_eq!(signal_ids(&one), ["t/build/told/a1/quiet"]);
        let echo = json!({"type":"user","isReplay":true,"message":{"role":"user","content":[{"type":"text","text":text}]}});
        assert_eq!(signal_ids(&user_text(&echo).unwrap()).len(), 2);
        assert!(user_text(&json!({"type":"assistant"})).is_none());
    }

    #[test]
    fn the_eleventh_round_pauses_one_pair_until_the_user_writes() {
        let mut s = State::default();
        for n in 1..=10 {
            assert_eq!(s.cycle("m", "a", 10), Ok(n));
        }
        assert_eq!(
            s.cycle("m", "a", 10),
            Err(CycleStop {
                first: true,
                limit: 10
            })
        );
        assert_eq!(
            s.cycle("m", "a", 10),
            Err(CycleStop {
                first: false,
                limit: 10
            })
        );
        // Another worker of the same owner goes on.
        assert_eq!(s.cycle("m", "b", 10), Ok(1));
        assert_eq!(s.paused_workers("m"), ["a"]);
        // It survives a restart.
        let mut back = State::from_json(&s.to_json().to_string());
        assert_eq!(back, s);
        assert!(back.cycle("m", "a", 10).is_err());
        // The user wrote to the worker: only that pair starts again.
        assert!(back.user_wrote("a"));
        assert_eq!(back.cycle("m", "a", 10), Ok(1));
        assert_eq!(back.cycle("m", "b", 10), Ok(2));
        // The user wrote to the owner: all its pairs start again.
        assert!(back.user_wrote("m"));
        assert_eq!(back.cycle("m", "b", 10), Ok(1));
        assert!(back.paused_workers("m").is_empty());
    }

    #[test]
    fn a_message_that_was_not_taken_is_no_round() {
        let mut s = State::default();
        for _ in 0..20 {
            assert_eq!(s.cycle("m", "a", 2), Ok(1));
            s.uncycle("m", "a");
        }
        assert_eq!(s.cycle("m", "a", 2), Ok(1));
        assert_eq!(s.cycle("m", "a", 2), Ok(2));
        assert!(s.cycle("m", "a", 2).is_err());
    }

    #[test]
    fn depth_follows_who_started_whom() {
        let mut s = State::default();
        s.mains.insert("m".into());
        s.owners.insert("a".into(), "m".into());
        s.owners.insert("b".into(), "a".into());
        assert_eq!((s.depth("m"), s.depth("a"), s.depth("b")), (0, 1, 2));
        // One in the middle closes, also over a restart.
        s.owners.insert("c".into(), "b".into());
        s.forget_pane("a");
        let mut s = State::from_json(&s.to_json().to_string());
        assert_eq!((s.depth("a"), s.depth("b"), s.depth("c")), (0, 2, 3));
        s.forget_pane("b");
        assert_eq!((s.depth("b"), s.depth("c")), (0, 3));
        s.forget_pane("c");
        assert!(s.under.is_empty());
        s.owners.insert("a".into(), "m".into());
        s.owners.insert("b".into(), "a".into());
        // A loop in the file does not hang.
        s.owners.insert("m".into(), "b".into());
        assert_eq!(s.depth("m"), 64);
    }

    #[test]
    fn a_closed_pane_keeps_its_closed_event_for_the_owner() {
        let mut s = State::default();
        s.mains.insert("a".into());
        s.owners.insert("a".into(), "m".into());
        s.owners.insert("x".into(), "a".into());
        s.record(ev("a/e/closed", "a", "m", Kind::Closed, 0));
        s.record(ev("x/e/1", "x", "a", Kind::Completed, 0));
        s.cycle("m", "a", 10).unwrap();
        s.cycle("a", "x", 10).unwrap();
        assert!(s.forget_pane("a"));
        assert!(s.mains.is_empty() && s.cycles.is_empty());
        assert_eq!(s.owners.get("x").map(String::as_str), Some("a"));
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.events[0].id, "a/e/closed");
        assert!(!s.forget_pane("a"));
    }

    #[test]
    fn state_round_trips_through_its_file() {
        let mut s = State::default();
        s.mains.insert("w1:p1".into());
        s.owners.insert("w1:p2".into(), "w1:p1".into());
        let mut e = ev("w1:p2/1-2/3", "w1:p2", "w1:p1", Kind::Blocked, 9);
        e.sent_ms = Some(10);
        s.record(e);
        s.ack("w1:p1", &["w1:p2/1-2/3".to_string()], 11);
        assert_eq!(State::from_json(&s.to_json().to_string()), s);
        assert_eq!(State::from_json("not json"), State::default());
        let v = s.to_json();
        assert_eq!(v["events"][0]["status"], "acked");
        assert_eq!(v["events"][0]["type"], "blocked");
        assert_eq!(v["events"][0]["turn_id"], 1);
        // A close has no turn.
        let mut c = State::default();
        c.record(ev("x/e/closed", "x", "m", Kind::Closed, 0));
        assert!(c.to_json()["events"][0]["turn_id"].is_null());
        assert_eq!(
            State::from_json(&c.to_json().to_string()).events[0].kind,
            Kind::Closed
        );
    }

    #[test]
    fn limits_come_from_the_file_or_the_defaults() {
        assert_eq!(
            Limits::from_file(None),
            Limits {
                cycles: 10,
                depth: 3,
                workers: None
            }
        );
        let l = Limits::from_file(Some(r#"{"cycles":3,"depth":0,"workers":0}"#));
        assert_eq!(
            l,
            Limits {
                cycles: 3,
                depth: 0,
                workers: None
            }
        );
        let out = Limits::updated_file(Some(r#"{"cycles":3,"note":"x"}"#), &json!({"workers": 2}));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (
                v["cycles"].as_u64(),
                v["workers"].as_u64(),
                v["note"].as_str()
            ),
            (Some(3), Some(2), Some("x"))
        );
        // 0 takes the number away again.
        let out = Limits::updated_file(Some(&out), &json!({"workers": 0}));
        assert_eq!(Limits::from_file(Some(&out)).workers, None);
    }

    #[test]
    fn results_are_kept_a_week_after_the_close_and_while_an_event_is_open() {
        let mut r = Results::default();
        r.turns.insert(
            2,
            TurnResult {
                source: Some("e/4".into()),
                text: Some("done".into()),
                failed: false,
                ended_ms: 5,
            },
        );
        assert!(!r.expired(u64::MAX, false));
        r.closed_ms = Some(100);
        assert!(!r.expired(100 + RESULT_KEEP_MS - 1, false));
        assert!(r.expired(100 + RESULT_KEEP_MS, false));
        assert!(!r.expired(100 + RESULT_KEEP_MS, true));
        assert_eq!(Results::from_json(&r.to_json().to_string()), r);
    }

    #[test]
    fn a_stranger_s_message_says_who_sent_it() {
        assert_eq!(
            labelled("w1:p1", true, "use lib X"),
            "[deck:from MAIN session w1:p1] use lib X"
        );
        assert!(labelled("w1:p4", false, "hi").starts_with("[deck:from session w1:p4]"));
        assert!(cycle_pause_text("w1:p2", 10).contains("10 automatic rounds"));
    }

    #[test]
    fn a_worker_is_waited_for_while_it_works_asks_or_is_unfinished() {
        use crate::Status::{Blocked, Idle, Working};
        assert_eq!(still_owed([]), (false, false));
        assert_eq!(still_owed([(Idle, false)]), (false, false));
        assert_eq!(still_owed([(Idle, false), (Idle, true)]), (true, false));
        assert_eq!(still_owed([(Working, false)]), (true, false));
        assert_eq!(still_owed([(Idle, false), (Blocked, false)]), (false, true));
    }
}
