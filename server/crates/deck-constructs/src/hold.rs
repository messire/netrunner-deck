//! What waits for the user's yes or no (ADR 0016, "Holds"), in `holds.json`:
//! a call that ICE asks about, a bot's own question, a limit of the queue.
//!
//! A call: `ask` keeps it and refuses → the user answers (`hold.answer`) →
//! the next session of the same work is told once and makes exactly that
//! call → `ask` finds the grant, marks it spent on disk, and only then lets
//! it through. A session cut after that leaves `maybe_ran`: asked again, and
//! never repeated blindly. No answer: nothing happens, for ever.
//!
//! For the other parts of the engine:
//! * `limit`: the queue asks whether a task may go on for so long;
//! * `withdraw`: a task was cancelled, a bot ended (`tick` also does it by
//!   itself once the task's event is gone or `life` says `ended`);
//! * `queue::heard` is how a task goes back to the queue once it was answered.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{
    internal, invalid, may_run, missing, text, Answer, AskError, Does, Engine, Live,
};
use crate::ledger::{self, Record};
use crate::life;
use crate::queue;
use crate::runs::RunRef;
use crate::said::{End, Said};
use crate::store::Bot;

mod call;
mod tasks;
pub(crate) use call::Key;
use call::{effective, has_secret, line, same_deed, write_private};

pub use tasks::{TaskBook, Untold, FOLDER as TASK_HOLDS};

pub(crate) const FILE: &str = "holds.json";
/// Closed ones that are kept; the ledger has them all.
const CLOSED_KEPT: usize = 200;
/// More at once is a bot that does not listen, not a user with much to decide.
const OPEN_MAX: usize = 100;
/// Of the agent's words and the user's.
const WORDS_MAX: usize = 4000;
const CALL_MAX: usize = 200 * 1024;
/// So long after a session of its own was let through, its call has begun.
const BEGUN_MS: u64 = 10_000;
/// A session that could not start is tried again after this.
const AGAIN_MS: u64 = 60_000;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    /// The number of the last one: none is given twice.
    pub last: u64,
    pub holds: Vec<Hold>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// ICE asks about it.
    #[default]
    Call,
    /// The bot asks: `[hold] QUESTION`, or a session it opened.
    Question,
    /// The queue asks: a task goes on for too long, or has no way left.
    Limit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    #[default]
    Open,
    /// The user put it off; it still waits.
    Later,
    /// May run once, and has not yet.
    Allowed,
    /// Was let through.
    Spent,
    /// Was let through, and the session was cut: nobody knows.
    MaybeRan,
    Declined,
    Replied,
    Withdrawn,
    /// What it stood on changed: it has to be asked anew.
    Stale,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Later => "later",
            Status::Allowed => "allowed",
            Status::Spent => "spent",
            Status::MaybeRan => "maybe_ran",
            Status::Declined => "declined",
            Status::Replied => "replied",
            Status::Withdrawn => "withdrawn",
            Status::Stale => "stale",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Hold {
    pub id: String,
    pub bot: String,
    pub bot_version: u32,
    pub revision: u64,
    pub task: Option<String>,
    /// The last run that asked for it.
    pub run: String,
    /// The pane of a worker, when it was not the run itself.
    pub who: Option<String>,
    pub kind: Kind,
    pub tool: String,
    /// The fields of the call that have an effect; else `{question}`.
    pub call: Value,
    /// The real path.
    pub cwd: Option<String>,
    pub digest: String,
    pub rule: String,
    /// The rule's words; the next two are the agent's own.
    pub risk: String,
    pub advice: Option<String>,
    pub consequence: Option<String>,
    pub thread: Option<String>,
    pub due: Option<u64>,
    pub at_ms: u64,
    pub state: Status,
    /// Rises with every change; an answer names the one it is for.
    pub seq: u64,
    /// The same call was held before: that one, and what became of it.
    pub before: Option<String>,
    /// The user's words, and until when they put it off.
    pub text: Option<String>,
    pub until_ms: Option<u64>,
    #[serde(skip_serializing_if = "Goes::none")]
    pub goes: Goes,
}

/// How the answer gets to the work; no client's business.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Goes {
    /// The next session of the same work has to hear of it.
    pub tell: bool,
    /// The run that is being told: on disk before it starts.
    pub told_in: Option<String>,
    /// Sessions that were told and came to nothing, and not before when.
    pub tries: u32,
    pub not_before: u64,
    /// Sessions in a row that were told and ended with `[wait]`: the next
    /// round there is tells it again, and `not_before` counts without one.
    pub waits: u32,
    /// The run or pane that used the grant, when, and whether the call began.
    pub spent_by: Option<String>,
    pub by_pane: bool,
    pub spent_ms: u64,
    pub ran: bool,
}

impl Goes {
    fn none(&self) -> bool {
        *self == Goes::default()
    }
}

impl Hold {
    pub fn open(&self) -> bool {
        matches!(self.state, Status::Open | Status::Later)
    }
    /// Not over yet: something of it is still to come.
    pub fn matters(&self) -> bool {
        self.open() || self.goes.tell || matches!(self.state, Status::Allowed | Status::MaybeRan)
    }
    fn is(&self, kind: Kind) -> bool {
        self.kind == kind
    }
    /// What it is about, in one line.
    fn line(&self) -> String {
        let l = match self.kind {
            Kind::Call => line(&self.tool, &self.call),
            _ => self.call["question"].as_str().unwrap_or("").to_string(),
        };
        l.chars().take(1000).collect()
    }
    /// As clients get it.
    fn shown(&self) -> Value {
        let mut v = json!(self);
        if let Some(all) = v.as_object_mut() {
            all.remove("goes");
        }
        v
    }
    fn record(&self, bot: &Bot, now: u64, peer: Option<&str>) -> Record {
        let line = self.line();
        let mut said = match self.state {
            Status::Open => format!("{} waits for the user: {line}", self.id),
            state => format!("{} {}: {line}", self.id, state.word()),
        };
        if let Some(t) = &self.text {
            said = format!("{said}\nThe user: {t}");
        }
        Record {
            op: Some(self.op()),
            at_ms: now,
            kind: "hold".into(),
            bot: Some(self.bot.clone()),
            bot_name: Some(bot.spec.name.clone()),
            bot_version: Some(self.bot_version),
            task: self.task.clone(),
            run: Some(self.run.clone()),
            worker: self.who.clone(),
            parent: bot.meta.parent.as_ref().map(|p| p.bot.clone()),
            thread: self.thread.clone(),
            action: Some(self.state.word().into()),
            text: said,
            data: json!({ "hold": self.shown(), "peer": peer }),
            ..Default::default()
        }
    }
    fn op(&self) -> String {
        format!("{}/hold/{}/{}", self.bot, self.id, self.seq)
    }
    /// The next step of its life.
    fn turn(&mut self, state: Status) {
        self.state = state;
        self.seq += 1;
    }
    /// The grant is used by this run or pane.
    fn spend(&mut self, by: String, by_pane: bool, now: u64) {
        self.turn(Status::Spent);
        self.goes = Goes {
            spent_by: Some(by),
            by_pane,
            spent_ms: now,
            ..Default::default()
        };
    }
    /// The session that used the grant is over. Cut: nobody knows whether the
    /// call ran.
    fn ended(&mut self, cut: bool) {
        if cut {
            self.turn(Status::MaybeRan);
            self.tell();
        } else {
            self.goes.ran = true;
        }
    }
    /// The next session hears of it, and starts for that alone.
    fn tell(&mut self) {
        self.goes = Goes {
            tell: true,
            ..Default::default()
        };
    }
}

/// A call of a bot that ICE would ask about.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    pub cwd: Option<&'a str>,
    pub session: Option<&'a str>,
    /// Of ICE's rule: its id, and why it asks.
    pub rule: &'a str,
    pub reason: &'a str,
    /// The pane of the bot's worker; `None`: the run itself.
    pub pane: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// With what the session is told; empty: ICE's own words, as without holds.
    Refuse(String),
}

/// What ICE says of a call now (`Host::ice`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ice {
    /// Switched off: nothing is held.
    #[default]
    Off,
    Passes,
    Asks {
        rule: String,
        reason: String,
    },
    Forbids,
}

/// What a session is told while the engine is away (an update).
pub const AWAY: &str = "this machine's deck-server is being started, and this call needs the user's yes. \
It did not run; it is written down. Do not try another way to the same end: make the same call again in a minute.";

const SECRET: &str = "It did not run and it is not held either: it carries a secret (a token or a \
password in plain text), so the user could not be shown exactly what they allow. Pass the secret by a variable or a \
file, and make the call again: then it can be held.";

// ---- what every change goes through ----

fn real(cwd: Option<&str>) -> String {
    let cwd = cwd.unwrap_or_default();
    crate::run::canonical(Path::new(cwd)).map_or_else(|_| cwd.into(), |p| p.display().to_string())
}

fn cut(text: &str, secrets: &[(String, String)]) -> String {
    ledger::clean(text.trim(), secrets)
        .chars()
        .take(WORDS_MAX)
        .collect()
}

/// Adds a hold; its place in the list.
fn add(live: &mut Live, h: Hold) -> usize {
    let of_task = h.task.as_ref().and_then(|t| live.tasks.tasks.get(t));
    let due = h.due.or(of_task.and_then(|t| t.wish.deadline_ms));
    let s = &mut *live.holds;
    s.last += 1;
    s.holds.push(Hold {
        id: format!("H-{}", s.last),
        bot: live.bot.meta.id.clone(),
        bot_version: live.bot.meta.version,
        revision: live.bot.meta.revision,
        seq: 1,
        due,
        ..h
    });
    // The oldest that nothing depends on any more. What was declined holds
    // as long as its task: a later task never needs it.
    let events = &live.bot.state.events;
    let mut over = s.holds.iter().filter(|h| !h.open()).count();
    s.holds.retain(|h| {
        let needed = h.open()
            || h.goes.tell
            || h.state == Status::Allowed
            || (h.state == Status::Declined
                && h.task
                    .as_ref()
                    .is_none_or(|t| events.iter().any(|e| e.key == *t)));
        let goes = !needed && over > CLOSED_KEPT;
        over -= usize::from(goes);
        !goes
    });
    s.holds.len() - 1
}

/// Was it answered, and a session that hears it is still to come? A hold of a
/// round has none any more once the bot has a queue, and the other way round.
pub(crate) fn unheard(live: &Live, h: &Hold) -> bool {
    (h.goes.tell || h.state == Status::Allowed) && h.task.is_some() == live.bot.spec.queue.is_some()
}

/// The user lets the bot try again: so does what it did not hear yet.
pub(crate) fn retry(live: &mut Live) {
    for h in live.holds.holds.iter_mut().filter(|h| h.goes.tell) {
        (h.goes.tries, h.goes.not_before, h.goes.waits) = (0, 0, 0);
    }
}

/// Does a session start for this answer alone? Not where the last one waits
/// for something and another comes anyway: the task's, or the next round.
fn starts_alone(live: &Live, h: &Hold) -> bool {
    let round = life::may_look(live) && live.bot.state.next_ms.is_some();
    h.goes.waits == 0 || (h.task.is_none() && !round)
}

/// Does what a hold of this task depends on still exist?
fn has_task(live: &Live, task: Option<&str>) -> bool {
    task.is_none_or(|t| {
        live.bot.state.events.iter().any(|e| e.key == t)
            || live.runs.values().any(|r| r.who.task.as_deref() == Some(t))
    })
}

// ---- a call ----

/// Is this call allowed after all? Called without any lock of the engine.
pub fn ask(engine: &Engine, run: &RunRef, call: &Call) -> Verdict {
    let out = held(engine, run, call, false);
    engine.touched();
    engine.write_notes();
    out
}

/// `late`: from the spool. The call was refused long ago: no grant is spent
/// on it.
fn held(engine: &Engine, run: &RunRef, call: &Call, late: bool) -> Verdict {
    let input = effective(call.tool, call.input);
    let why = format!("ICE rule {} asks the user: {}.", call.rule, call.reason);
    let refuse = |text: &str| Verdict::Refuse(format!("{why} {text}"));
    if has_secret(&input, &engine.secrets_of(&run.bot)) {
        let mut r = engine.record_of(
            run,
            "hold",
            &format!("not held, it carries a secret: {why}"),
        );
        r.action = Some("refused".into());
        r.worker = call.pane.map(str::to_string);
        engine.note(r);
        return refuse(SECRET);
    }
    if input.to_string().len() > CALL_MAX {
        return refuse(
            "It did not run and is too large to be held: put what it carries into a file.",
        );
    }
    let cwd = real(call.cwd);
    let digest = engine.hold_key.digest(call.tool, &cwd, &input);
    let now = engine.host.now_ms();
    let mut bots = engine.lock();
    let Some(live) = bots.get_mut(&run.bot).filter(|l| !crate::life::is_ended(l)) else {
        return refuse("It did not run: the bot this session works for is gone.");
    };
    if !has_task(live, run.task.as_deref()) {
        return refuse("It did not run: the task this session works for is over, so nobody would go on with it. End your turn and say so.");
    }
    let version = live.bot.meta.version;
    let by = call.pane.unwrap_or(&run.run).to_string();
    let same: Vec<usize> = (0..live.holds.holds.len())
        .filter(|i| {
            let h = &live.holds.holds[*i];
            h.is(Kind::Call) && h.task == run.task && h.digest == digest
        })
        .collect();
    let mut before = None;
    for i in same.into_iter().rev() {
        let h = &mut live.holds.holds[i];
        match h.state {
            Status::Allowed if late => return refuse(""),
            Status::Allowed => {
                if h.bot_version != version || h.rule != call.rule || h.risk != call.reason {
                    h.goes = Goes::default();
                    h.turn(Status::Stale);
                    engine.note(h.record(&live.bot, now, None));
                    before.get_or_insert(h.id.clone());
                    continue;
                }
                let was = h.clone();
                h.spend(by, call.pane.is_some(), now);
                let record = h.record(&live.bot, now, None);
                // First on disk, then through: whatever breaks, once at most.
                if let Err(e) = live.holds.save() {
                    eprintln!("{}: {e}", was.id);
                    live.holds.holds[i] = was;
                    return refuse("The user allowed it, but this could not be written down, so it did not run. Try the same call again in a minute.");
                }
                engine.note(record);
                return Verdict::Allow;
            }
            Status::Open | Status::Later => {
                (h.run, h.who) = (run.run.clone(), call.pane.map(str::to_string));
                if h.bot_version != version || h.rule != call.rule || h.risk != call.reason {
                    // Asked anew under what holds now: the same question.
                    h.bot_version = version;
                    (h.rule, h.risk) = (call.rule.into(), call.reason.into());
                    h.seq += 1;
                    engine.note(h.record(&live.bot, now, None));
                }
                let told = waits(h);
                if let Err(e) = live.holds.save() {
                    eprintln!("{e}");
                }
                return refuse(&told);
            }
            Status::Declined if run.task.is_some() || h.bot_version == version => {
                return refuse(&declined(h, "It"));
            }
            _ => {
                before.get_or_insert(h.id.clone());
            }
        }
    }
    // The same deed in other words, or by another tool.
    let other = live.holds.holds.iter().rev().find(|h| {
        h.is(Kind::Call)
            && h.state == Status::Declined
            && h.task == run.task
            && (run.task.is_some() || h.bot_version == version)
            && same_deed((&h.rule, &h.call), (call.rule, &input))
    });
    if let Some(h) = other {
        return refuse(&declined(h, "The same in another form"));
    }
    if live.holds.holds.iter().filter(|h| h.open()).count() >= OPEN_MAX {
        return refuse("It did not run, and it is not held: too much of this bot waits for the user already. End your work now and say so.");
    }
    let granted = live
        .holds
        .holds
        .iter()
        .find(|h| h.state == Status::Allowed && h.task == run.task && h.rule == call.rule)
        .map(|h| {
            format!(
                " The user allowed {} only exactly as it was asked, in {}: {}",
                h.id,
                h.cwd.as_deref().unwrap_or("?"),
                h.line()
            )
        });
    let i = add(
        live,
        Hold {
            task: run.task.clone(),
            run: run.run.clone(),
            who: call.pane.map(str::to_string),
            tool: call.tool.into(),
            call: input,
            cwd: Some(cwd),
            digest,
            rule: call.rule.into(),
            risk: call.reason.into(),
            at_ms: now,
            before,
            ..Default::default()
        },
    );
    if let Err(e) = live.holds.save() {
        eprintln!("{e}");
        live.holds.holds.pop();
        return refuse("It did not run, and it could not be written down. Try the same call again in a minute.");
    }
    let h = &live.holds.holds[i];
    engine.note(h.record(&live.bot, now, None));
    refuse(&format!("{}{}", waits(h), granted.unwrap_or_default()))
}

fn waits(h: &Hold) -> String {
    let id = &h.id;
    let then = if h.who.is_some() {
        format!("Then end your turn and say that {id} is held. After the answer the bot's next session goes on with it, not this one")
    } else {
        format!("Then end your answer with the line [hold {id}]. The next session gets the user's answer and goes on")
    };
    format!(
        "It is held as {id} and did not run. Do not try it again, and do not try another way to the same end. \
Go on with what does not depend on it. Tell the user what you advise and what waits meanwhile: \
`deck-server construct note hold {id} --advice \"...\" --consequence \"...\"`. {then}."
    )
}

fn declined(h: &Hold, what: &str) -> String {
    let said = h
        .text
        .as_ref()
        .map_or(String::new(), |t| format!(" The user said: {t}"));
    format!(
        "{what} did not run: the user declined it as {}. That holds for every form of it and every other way to the same end.{said}",
        h.id
    )
}

// ---- the bot's own questions ----

/// Lines `advice: ...` and `consequence: ...` of a question are no part of it.
fn parts(question: &str) -> (String, Option<String>, Option<String>) {
    let (mut advice, mut consequence, mut rest) = (None, None, Vec::new());
    for l in question.lines() {
        let word = |name: &str| {
            let head = l.trim_start().get(..name.len())?;
            let said = l.trim_start()[name.len()..].trim();
            (head.eq_ignore_ascii_case(name) && !said.is_empty()).then(|| said.to_string())
        };
        if let Some(a) = word("advice:") {
            advice = Some(a);
        } else if let Some(c) = word("consequence:") {
            consequence = Some(c);
        } else {
            rest.push(l);
        }
    }
    (rest.join("\n").trim().into(), advice, consequence)
}

/// Keeps a question of a run; the same one that still waits is no new one.
fn wonder(
    engine: &Engine,
    live: &mut Live,
    run: &RunRef,
    pane: Option<&str>,
    kind: Kind,
    said: &str,
    now: u64,
) -> usize {
    let secrets = engine.known_secrets();
    let (question, advice, consequence) = parts(said);
    let question = if question.is_empty() {
        "It asks for a decision, but did not say which.".into()
    } else {
        cut(&question, &secrets)
    };
    let same = live.holds.holds.iter().position(|h| {
        h.kind == kind && h.open() && h.task == run.task && h.call["question"] == *question
    });
    if let Some(i) = same {
        live.holds.holds[i].run = run.run.clone();
        return i;
    }
    let i = add(
        live,
        Hold {
            kind,
            task: run.task.clone(),
            run: run.run.clone(),
            who: pane.map(str::to_string),
            call: json!({ "question": question }),
            advice: advice.map(|a| cut(&a, &secrets)),
            consequence: consequence.map(|c| cut(&c, &secrets)),
            at_ms: now,
            ..Default::default()
        },
    );
    engine.note(live.holds.holds[i].record(&live.bot, now, None));
    i
}

/// The task of `run` stands still until the user says how it goes on: no way
/// is left. A question like any other: `limit` is for work that goes on.
pub(crate) fn stuck(engine: &Engine, live: &mut Live, run: &RunRef, what: &str, now: u64) {
    wonder(engine, live, run, None, Kind::Question, what, now);
}

/// The queue asks: may the task of `run` go on? The id of the hold; the same
/// words again are the same hold. The answer (`declined`, `replied`) is in
/// `live.holds`; its words go to the task's next session.
pub(crate) fn limit(
    engine: &Engine,
    live: &mut Live,
    run: &RunRef,
    what: &str,
    now: u64,
) -> String {
    let i = wonder(engine, live, run, None, Kind::Limit, what, now);
    live.holds.holds[i].id.clone()
}

/// A session that a bot opened asks the user (`AskUserQuestion`): nobody
/// looks into its chat, so the question is the bot's. What it is told.
pub fn wonders(engine: &Engine, run: &RunRef, pane: &str, input: &Value) -> String {
    let mut said = Vec::new();
    for q in input["questions"].as_array().into_iter().flatten() {
        said.push(q["question"].as_str().unwrap_or_default().to_string());
        for o in q["options"].as_array().into_iter().flatten() {
            let word = |k: &str| o[k].as_str().unwrap_or_default().to_string();
            said.push(format!("- {}: {}", word("label"), word("description")));
        }
    }
    let now = engine.host.now_ms();
    let id = engine.with(&run.bot, |l| {
        if crate::life::is_ended(l) || !has_task(l, run.task.as_deref()) {
            return None;
        }
        let i = wonder(
            engine,
            l,
            run,
            Some(pane),
            Kind::Question,
            &said.join("\n"),
            now,
        );
        Some(l.holds.holds[i].id.clone())
    });
    engine.write_notes();
    match id {
        Ok(Some(id)) => format!(
            "Nobody reads along here: you work for a bot. Your question is held as {id} for the user. Go on with what does \
not depend on it, then end your turn and say that {id} is held: the bot's next session gets the answer."
        ),
        _ => "Nobody reads along here, and the work this session belongs to is over: end your turn and say what is open.".into(),
    }
}

// ---- a session begins and ends ----

/// What a session that starts has to know of what is held.
#[derive(Default)]
pub(crate) struct Begins {
    pub told: Option<String>,
    /// Another folder than its workspace: a call it may make now belongs there.
    pub cwd: Option<String>,
    /// It goes on with something: an answer, or what is still held.
    pub goes_on: bool,
    /// It hears what the user said to a question of its work.
    pub answered: bool,
}

/// A whole Claude Code starts for `who`. The caller writes the bot down right
/// after, before the session is there: the answer is told in this one.
pub(crate) fn begins(engine: &Engine, live: &mut Live, who: &RunRef, now: u64) -> Begins {
    let workspace = live.bot.spec.whole().map(|(_, dir)| real(Some(dir)));
    let mut out = Begins::default();
    let mut cwd: Option<String> = None;
    let mut said = Vec::new();
    for h in &mut live.holds.holds {
        if h.task != who.task || !h.goes.tell {
            continue;
        }
        if h.state == Status::Allowed {
            let there = h.cwd.clone().unwrap_or_default();
            if !Path::new(&there).is_dir() || real(Some(&there)) != there {
                h.turn(Status::Stale);
                engine.note(h.record(&live.bot, now, None));
            } else if *cwd.get_or_insert_with(|| there.clone()) != there {
                // One session starts in one folder: that answer is the next one's.
                continue;
            }
        }
        h.goes.told_in = Some(who.run.clone());
        out.answered |= matches!(
            h.state,
            Status::Allowed | Status::Declined | Status::Replied
        );
        said.push(answered(h));
    }
    let open: Vec<String> = live
        .holds
        .holds
        .iter()
        .filter(|h| h.task == who.task && h.open() && !h.is(Kind::Limit))
        .map(|h| format!("* {}: {}", h.id, h.line()))
        .collect();
    if let (Some(there), Some(home)) = (&cwd, &workspace) {
        if there != home {
            said.push(format!("You start in {there}, because the allowed call belongs there. The bot's own folder is {home}; you may work there too."));
        }
    }
    if !open.is_empty() {
        said.push(format!(
            "Still held, the user has not answered yet:\n{}\nDo not try any of it again and in no other way either. Do \
what does not depend on it. If nothing else is left, end with [hold ID] for the one your work waits for.",
            open.join("\n")
        ));
    }
    out.goes_on = !said.is_empty();
    if live.bot.spec.contract >= 2 {
        said.push(
            "When you cannot go on without a decision that is the user's, end your last message with a line \
[hold] QUESTION, and below it the lines `advice: ...` and `consequence: ...` (what waits meanwhile). Never ask that way \
for something ICE has not held, and never for what the user has answered."
                .into(),
        );
    }
    out.cwd = cwd.filter(|c| workspace.as_ref() != Some(c));
    out.told = (!said.is_empty()).then(|| said.join("\n\n"));
    out
}

/// One answer for the session that goes on.
fn answered(h: &Hold) -> String {
    let (id, line) = (&h.id, h.line());
    let said = h.text.as_deref().unwrap_or("");
    let user = if said.is_empty() {
        String::new()
    } else {
        format!(" The user said: {said}")
    };
    match (h.kind, h.state) {
        (_, Status::Allowed) => format!(
            "{id}: the user allowed this call, once. Look whether it is still needed; then make exactly this call, with the \
tool {} in the folder {}, and nothing added or left out (another form is held anew):\n{}{user}",
            h.tool,
            h.cwd.as_deref().unwrap_or("?"),
            h.call
        ),
        (_, Status::MaybeRan) => format!(
            "{id}: the user had allowed this call, and the session was cut after it was let through, so it may have run or \
not. Look at the target itself. It ran: go on after it. It did not: make the same call again, and the user is asked again:\n{line}"
        ),
        (Kind::Call, Status::Declined) => format!(
            "{id}: the user declined this call:\n{line}\nDo not get it done in any other way or by another tool either.{user} \
Go on without it, or say why the work cannot be done."
        ),
        (_, Status::Declined) => {
            format!("{id}: the user said no to this:\n{line}{user}\nGo on without it, or say why the work cannot be done.")
        }
        (Kind::Call, Status::Replied) => format!(
            "{id}: the user did not allow this call, but answered:\n{line}\nThe answer: {said}\nIt allows no call by itself: \
what ICE asks about is held again."
        ),
        (_, Status::Replied) => format!("{id}: you had asked:\n{line}\nThe user answered: {said}"),
        _ => format!(
            "{id}: this call was held, but what it stood on changed before it could run (the bot's version or rights, ICE's \
rule, or its folder). If the work still needs it, make it again, and the user is asked anew:\n{line}"
        ),
    }
}

/// A session of `who` is over, in whatever way; its end becomes what it really is.
pub(crate) fn settle(
    engine: &Engine,
    live: &mut Live,
    who: &RunRef,
    said: &mut Result<Said, AskError>,
    stopped: bool,
    now: u64,
) {
    match said {
        Ok(s) if !matches!(s.end, End::Failed(_)) => {
            let end = std::mem::replace(&mut s.end, End::Result);
            s.end = ends(engine, live, who, end, now);
        }
        Ok(_) => fails(engine, live, who, true, None, now),
        Err(e) => {
            let until = match e {
                AskError::Later { until_ms, .. } => Some(until_ms.unwrap_or(0).max(now + 60_000)),
                // Paused in the middle: not its fault.
                _ => stopped.then_some(now),
            };
            fails(engine, live, who, false, until, now);
        }
    }
}

/// A session of `who` came to its end in order: what its end really is. One
/// that has something held of its own ends its task as held, whatever it says.
fn ends(engine: &Engine, live: &mut Live, who: &RunRef, end: End, now: u64) -> End {
    let contract = live.bot.spec.contract;
    // A time that is past is none: it would start again at once, for ever.
    let outside = match &end {
        End::Wait { until_ms, .. } => Some(until_ms.filter(|at| *at > now)),
        _ => None,
    };
    let whole = matches!(end, End::Hold { .. } | End::Wait { .. });
    let of = |h: &mut Hold, state: Status, live_bot: &Bot| {
        h.goes = Goes::default();
        h.turn(state);
        engine.note(h.record(live_bot, now, None));
    };
    for h in &mut live.holds.holds {
        if h.goes.told_in.as_ref() == Some(&who.run) {
            (h.goes.told_in, h.goes.tell) = (None, false);
            // It had its chance, and nobody else goes on with that round.
            if h.state == Status::Allowed && who.task.is_none() && outside.is_none() {
                of(h, Status::Withdrawn, &live.bot);
            } else if let (Status::Allowed, Some(until)) = (h.state, outside) {
                // The next one is told again; see `starts_alone`.
                h.goes.tell = true;
                h.goes.waits = if until.is_some() { 1 } else { h.goes.waits + 1 };
                h.goes.not_before = until.unwrap_or(queue::look_again(h.goes.waits, now));
            }
        }
        if h.goes.spent_by.as_ref() == Some(&who.run) {
            h.goes.ran = true;
        }
        // It went on longer than it should, and is through now.
        if h.is(Kind::Limit) && h.open() && h.run == who.run && !whole {
            of(h, Status::Withdrawn, &live.bot);
        }
    }
    // What a session is not to be left waiting for: nothing is there to wake it.
    let alive = |h: &Hold| h.task == who.task && (h.open() || h.goes.tell);
    let at = |live: &Live, i: usize| {
        let h = &live.holds.holds[i];
        End::Hold {
            id: Some(h.id.clone()),
            question: match h.kind {
                Kind::Call => format!("{}: {}", h.id, h.line()),
                _ => h.line(),
            },
        }
    };
    if let End::Hold { id, question } = &end {
        let named = id.as_ref().and_then(|id| {
            live.holds
                .holds
                .iter()
                .position(|h| h.id == *id && alive(h))
        });
        if let Some(i) = named {
            let (_, advice, consequence) = parts(question);
            let secrets = engine.known_secrets();
            let h = &mut live.holds.holds[i];
            for (had, said) in [(&mut h.advice, advice), (&mut h.consequence, consequence)] {
                if had.is_none() {
                    *had = said.map(|s| cut(&s, &secrets));
                }
            }
            return at(live, i);
        }
        let own = live
            .holds
            .holds
            .iter()
            .position(|h| alive(h) && !h.is(Kind::Limit) && h.run == who.run);
        if let (Some(_), Some(i)) = (id, own) {
            return at(live, i);
        }
        if contract < 2 {
            return End::Result;
        }
        let said = match id {
            None => question.clone(),
            Some(id) => format!("It ended with [hold {id}], which waits for nobody. {question}"),
        };
        let i = wonder(engine, live, who, None, Kind::Question, &said, now);
        return at(live, i);
    }
    let own = live
        .holds
        .holds
        .iter()
        .position(|h| alive(h) && !h.is(Kind::Limit) && h.run == who.run);
    match own {
        Some(i) => at(live, i),
        None => end,
    }
}

/// A session of `who` did not come to its end, or could not start. `over`:
/// it said itself that it failed, so what it called had its answer.
fn fails(
    engine: &Engine,
    live: &mut Live,
    who: &RunRef,
    over: bool,
    until_ms: Option<u64>,
    now: u64,
) {
    let pause = |tries: u32| live.bot.spec.retry.pause_ms(tries);
    for h in &mut live.holds.holds {
        if h.goes.spent_by.as_ref() == Some(&who.run) && !h.goes.ran {
            h.ended(!over);
            if !over {
                engine.note(h.record(&live.bot, now, None));
            }
        }
        if h.task == who.task && h.goes.tell {
            if h.goes.told_in.take().is_some() && until_ms.is_none() {
                h.goes.tries += 1;
            }
            // A limit of the plan is no failure; the same would hold for all.
            h.goes.not_before = until_ms.unwrap_or(now + pause(h.goes.tries).max(AGAIN_MS));
            h.goes.waits = 0;
        }
    }
}

// ---- without a session ----

/// A node starts: no session that was told or let through goes on, and what
/// the ledger lacks is written again.
pub(crate) fn opened(engine: &Engine) {
    let now = engine.host.now_ms();
    let mut records = Vec::new();
    for live in engine.lock().values_mut() {
        for h in &mut live.holds.holds {
            h.goes.told_in = None;
            if h.state == Status::Spent && !h.goes.ran {
                h.turn(Status::MaybeRan);
                h.tell();
            }
            records.push(h.record(&live.bot, now, None));
        }
        if let Err(e) = live.holds.save() {
            eprintln!("{e}");
        }
    }
    for r in records {
        if r.op.as_ref().is_some_and(|op| !engine.ledger.has(op)) {
            engine.note(r);
        }
    }
    engine.write_notes();
}

/// Nobody is to answer any more: `task` was cancelled, or, without one, the
/// bot ends. What was allowed and not used goes too.
pub(crate) fn withdraw(engine: &Engine, live: &mut Live, task: Option<&str>, why: &str, now: u64) {
    for h in &mut live.holds.holds {
        if (h.open() || h.goes.tell || h.state == Status::Allowed)
            && (task.is_none() || task == h.task.as_deref())
        {
            h.goes = Goes::default();
            // An answer that was given stays what it is.
            if h.open() || h.state == Status::Allowed {
                h.turn(Status::Withdrawn);
                let mut r = h.record(&live.bot, now, None);
                r.text = format!("{} ({why})", r.text);
                engine.note(r);
            }
        }
    }
}

/// These questions need no answer any more; the rest of the task goes on.
pub(crate) fn withdraw_these(engine: &Engine, live: &mut Live, ids: &[String], now: u64) {
    for h in &mut live.holds.holds {
        if h.open() && ids.contains(&h.id) {
            h.goes = Goes::default();
            h.turn(Status::Withdrawn);
            engine.note(h.record(&live.bot, now, None));
        }
    }
}

pub(crate) fn list(live: &Live) -> impl Iterator<Item = Value> + '_ {
    live.holds
        .holds
        .iter()
        .filter(|h| h.open())
        .map(Hold::shown)
}

pub(crate) fn summary(live: &Live) -> Value {
    json!({ "holds": live.holds.holds.iter().filter(|h| h.open()).count() })
}

/// Does one wait for the user now? For the words an older Deck shows.
pub(crate) fn asks(live: &Live) -> bool {
    live.holds.holds.iter().any(|h| h.state == Status::Open)
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(engine: &Arc<Engine>, now: u64) {
    take_spool(engine);
    let mut bots = engine.lock();
    let mut room = engine.room(&bots);
    for (id, live) in bots.iter_mut() {
        if live.holds.holds.is_empty() {
            continue;
        }
        let mut changed = false;
        if crate::life::is_ended(live) {
            withdraw(engine, live, None, "the bot ended", now);
        }
        let gone: Vec<String> = live
            .holds
            .holds
            .iter()
            .filter(|h| h.open() || h.goes.tell || h.state == Status::Allowed)
            .filter_map(|h| h.task.clone())
            .filter(|t| !has_task(live, Some(t)))
            .collect();
        for task in &gone {
            withdraw(engine, live, Some(task), "its task is over", now);
            changed = true;
        }
        for h in &mut live.holds.holds {
            if h.state == Status::Later && h.until_ms.is_some_and(|t| t <= now) {
                h.until_ms = None;
                h.turn(Status::Open);
                engine.note(h.record(&live.bot, now, None));
                changed = true;
            }
            // A session of its own outlives this server, and nobody tells how
            // it ended: that the call began is all there is to know.
            if h.goes.by_pane && !h.goes.ran && h.goes.spent_ms + BEGUN_MS <= now {
                h.goes.ran = true;
                changed = true;
            }
        }
        if may_run(live) && live.bot.spec.whole().is_some() {
            let waiting: Vec<(Option<String>, bool)> = live
                .holds
                .holds
                .iter()
                .filter(|h| h.goes.tell && h.goes.told_in.is_none())
                .map(|h| {
                    let due = h.goes.not_before <= now
                        && h.goes.tries < live.bot.spec.retry.attempts
                        && starts_alone(live, h);
                    (h.task.clone(), due)
                })
                .collect();
            for (task, due) in waiting {
                let at_work = live.runs.values().any(|r| r.who.task == task);
                match task {
                    _ if at_work || !due => {}
                    // The queue starts it, in its turn.
                    Some(key) => changed |= queue::heard(live, &key, now),
                    None if room > 0 && live.bot.spec.queue.is_none() => {
                        room -= 1;
                        engine.start(id, live, now, Does::Round { check: true });
                    }
                    None => {}
                }
            }
        }
        if changed {
            if let Err(e) = live.save() {
                eprintln!("{id}: {e}");
            }
            engine.touched();
        }
    }
}

// ---- the spool: calls that were made while no engine was there ----

/// A call as the hook writes it down.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Spooled {
    /// Without a task where only the environment told who it is.
    pub run: RunRef,
    pub pane: Option<String>,
    pub tool: String,
    pub input: Value,
    pub cwd: Option<String>,
    pub rule: String,
    pub reason: String,
}

fn spool_of(root: &Path) -> PathBuf {
    ledger::beside(root, "spool")
}

/// Writes a refused call down for the engine of the bots in `root`. One with
/// a token in it is not written: it could not be held either.
pub fn spool(root: &Path, call: &Spooled) -> Result<(), String> {
    let dir = spool_of(root);
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    if has_secret(&effective(&call.tool, &call.input), &[]) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(err)?;
    }
    let call = Spooled {
        run: call.run.owner(),
        ..call.clone()
    };
    let text = serde_json::to_vec(&call).map_err(|e| e.to_string())?;
    if text.len() > CALL_MAX * 2 {
        return Ok(());
    }
    write_private(&dir.join(format!("{}.json", crate::runs::random())), &text).map_err(err)
}

fn take_spool(engine: &Engine) {
    let files = std::fs::read_dir(spool_of(&engine.root));
    for path in files.into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let call = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Spooled>(&b).ok());
        if let Some(mut c) = call {
            if c.pane.is_none() {
                // Its task stands with what was cut when the server went.
                let task = engine.read_live(&c.run.bot, |l| {
                    let cut = l.sessions.cut.iter().rfind(|s| s.run == c.run.run);
                    let runs = l.runs.get(&c.run.run);
                    cut.map(|s| s.task.clone())
                        .or(runs.map(|r| r.who.task.clone()))
                });
                c.run.task = task.ok().flatten().flatten();
            }
            let call = Call {
                tool: &c.tool,
                input: &c.input,
                cwd: c.cwd.as_deref(),
                session: None,
                rule: &c.rule,
                reason: &c.reason,
                pane: c.pane.as_deref(),
            };
            held(engine, &c.run, &call, true);
            engine.touched();
        }
        // Held twice is the same hold: a crash before this does no harm.
        let _ = std::fs::remove_file(&path);
    }
}

// ---- what a client asks ----

fn answer(engine: &Engine, params: &Value) -> Answer {
    let (id, hold) = (text(params, "id")?, text(params, "hold")?);
    let number = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(format!("{name} is required: the one you read")))
    };
    let (seq, version) = (number("seq")?, number("version")?);
    let word = text(params, "answer")?;
    let said = params
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let state = match word {
        "allow_once" => Status::Allowed,
        "decline" => Status::Declined,
        "reply" if said.is_some() => Status::Replied,
        "reply" => return Err(invalid("a reply needs its text")),
        "later" => Status::Later,
        _ => {
            return Err(invalid(
                "answer must be allow_once, decline, reply or later",
            ))
        }
    };
    let no_hold = || ("not_found", format!("the bot has no hold {hold}"));
    let find = |l: &Live| l.holds.holds.iter().position(|h| h.id == hold);
    // ICE's rules and the folder are looked at without the lock.
    let (seen, old) = engine
        .read_live(id, |l| {
            let h = l.holds.holds[find(l)?].clone();
            let old = l.bot.as_before(h.bot_version);
            Some((h, old))
        })?
        .ok_or_else(no_hold)?;
    let as_asked = || {
        let asks = Ice::Asks {
            rule: seen.rule.clone(),
            reason: seen.risk.clone(),
        };
        let cwd = seen.cwd.clone().unwrap_or_default();
        // The policy is asked again when the call is made, with its words.
        let by_policy = seen.rule.starts_with("policy:");
        if !by_policy && engine.host.ice(old, &seen.tool, &seen.call) != asks {
            Some("ICE's rule for it is not the one it was held by")
        } else if !Path::new(&cwd).is_dir() || real(Some(&cwd)) != cwd {
            Some("its folder is not there any more")
        } else if engine.hold_key.digest(&seen.tool, &cwd, &seen.call) != seen.digest {
            Some("it is not the call that was held")
        } else {
            None
        }
    };
    let changed = (state == Status::Allowed && seen.is(Kind::Call))
        .then(as_asked)
        .flatten();
    let secrets = engine.known_secrets();
    let now = engine.host.now_ms();

    let mut bots = engine.lock();
    let live = bots.get_mut(id).ok_or_else(|| missing(id))?;
    let i = find(live).ok_or_else(no_hold)?;
    let alive = has_task(live, live.holds.holds[i].task.as_deref()) && !crate::life::is_ended(live);
    let (meta, asks) = (&live.bot.meta, &live.bot.state.asks);
    let h = &mut live.holds.holds[i];
    match h.state {
        Status::Open | Status::Later => {}
        Status::Withdrawn => {
            return Err((
                "stale",
                format!("{hold} was withdrawn: nothing waits for an answer any more"),
            ))
        }
        Status::Stale => {
            return Err((
                "stale",
                format!("what {hold} stood on changed; if it is still needed, it is asked anew"),
            ))
        }
        state => {
            return Err((
                "already_answered",
                format!("{hold} is answered already: {}", state.word()),
            ))
        }
    }
    if meta.leaving.is_some() || meta.arriving {
        return Err(("moving", "the bot is being moved to another node".into()));
    }
    if seq != h.seq {
        return Err(("stale", format!("{hold} changed meanwhile: read it again")));
    }
    if state == Status::Allowed && !h.is(Kind::Call) {
        return Err(invalid(format!(
            "{hold} is a question: reply to it, or decline"
        )));
    }
    // An answer of any kind needs no more than that somebody still waits for it.
    let changed = if !alive {
        Some("the work it was for is over")
    } else if version != u64::from(meta.version) {
        return Err((
            "stale",
            format!(
                "the bot runs version {} now, not {version}: read it again",
                meta.version
            ),
        ));
    } else if state != Status::Allowed {
        None
    } else if h.bot_version != meta.version || asks.contains_key(&meta.version) {
        Some("the bot's version or rights are not those it was asked with")
    } else {
        changed
    };
    let was = h.clone();
    let peer = params.get("peer").and_then(Value::as_str);
    let out = if let Some(why) = changed {
        h.turn(if alive {
            Status::Stale
        } else {
            Status::Withdrawn
        });
        if alive {
            h.tell();
        }
        Err(("stale", format!("{hold} cannot be answered so any more: {why}. If the work still needs it, it is asked anew")))
    } else {
        h.turn(state);
        h.text = said.map(|t| cut(t, &secrets));
        h.until_ms = params
            .get("until_ms")
            .and_then(Value::as_u64)
            .filter(|_| state == Status::Later);
        if state != Status::Later {
            h.tell();
        }
        Ok(json!({ "hold": h.shown() }))
    };
    let mut record = h.record(&live.bot, now, peer);
    record.data["answer"] = json!(word);
    if let Err(e) = live.save() {
        live.holds.holds[i] = was;
        return Err(internal(e));
    }
    engine.note(record);
    engine.touched();
    out
}

/// `hold.note`: the agent's advice on what it had held. `by`, `run`: whose.
fn advise(engine: &Engine, params: &Value) -> Answer {
    let hold = text(params, "hold")?;
    let word = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
    };
    let (advice, consequence, thread) = (word("advice"), word("consequence"), word("thread"));
    if advice.is_none() && consequence.is_none() && thread.is_none() {
        return Err(invalid(
            "say your advice, the consequence of waiting, or the thread",
        ));
    }
    let who = engine.author(params)?.ok_or((
        "not_a_run",
        "only the bot's own session may say what it advises".to_string(),
    ))?;
    let secrets = engine.known_secrets();
    let now = engine.host.now_ms();
    engine
        .with(&who.bot, |l| {
            let h = l
                .holds
                .holds
                .iter_mut()
                .find(|h| h.id == hold && h.task == who.task)
                .ok_or_else(|| ("not_found", format!("your work has no hold {hold}")))?;
            if !h.open() {
                return Err(("already_answered", format!("{hold} is {}", h.state.word())));
            }
            for (had, said) in [
                (&mut h.advice, advice),
                (&mut h.consequence, consequence),
                (&mut h.thread, thread),
            ] {
                if let Some(s) = said {
                    *had = Some(cut(s, &secrets));
                }
            }
            h.seq += 1;
            engine.note(h.record(&l.bot, now, None));
            Ok(json!({ "hold": h.shown() }))
        })
        .map_err(internal)?
}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "hold.list" => {
            let wanted = params.get("state").and_then(Value::as_str);
            let bot = params.get("id").and_then(Value::as_str);
            let bots = engine.lock();
            let holds: Vec<Value> = bots
                .iter()
                .filter(|(id, _)| bot.is_none_or(|b| b == *id))
                .flat_map(|(_, l)| &l.holds.holds)
                .filter(|h| wanted.map_or(h.open(), |s| s == "all" || s == h.state.word()))
                .map(Hold::shown)
                .collect();
            Some(Ok(json!({ "holds": holds })))
        }
        "hold.answer" => Some(answer(engine, params)),
        "hold.note" => Some(advise(engine, params)),
        _ => None,
    }
}

// ---- to another node ----

/// What goes along with a bot that moves.
pub(crate) fn leaving(live: &Live) -> Value {
    json!(*live.holds)
}

/// Grants never travel: a call that was held or allowed is asked anew here,
/// questions and what the user said about them stay.
pub(crate) fn arrives(engine: &Engine, live: &mut Live, held: &Value) -> Result<(), String> {
    let mut state: State = serde_json::from_value(held.clone()).map_err(|e| e.to_string())?;
    let now = engine.host.now_ms();
    for h in &mut state.holds {
        (h.goes.told_in, h.bot_version) = (None, live.bot.meta.version);
        if !h.is(Kind::Call) {
            continue;
        }
        h.digest = engine
            .hold_key
            .digest(&h.tool, h.cwd.as_deref().unwrap_or(""), &h.call);
        if h.open() || matches!(h.state, Status::Allowed | Status::MaybeRan) {
            h.turn(Status::Stale);
            h.tell();
            engine.note(h.record(&live.bot, now, None));
        }
    }
    *live.holds = state;
    Ok(())
}

/// A bot brought back from a copy: a yes that may have been used since is
/// none, and one made with `another` node's key is not known here.
pub(crate) fn of_a_copy(live: &mut Live, another: bool) {
    for h in &mut live.holds.holds {
        h.goes.told_in = None;
        if h.state == Status::Allowed || (another && h.is(Kind::Call) && h.open()) {
            h.turn(Status::Stale);
            h.tell();
        }
    }
}

/// The bot runs another version that does and may the same (`migrate`): what
/// waits for the user goes on waiting, and what he answered still counts.
pub(crate) fn of_version(live: &mut Live, from: u32, to: u32) {
    for h in &mut live.holds.holds {
        if h.bot_version == from && (h.matters() || h.state == Status::Declined) {
            h.bot_version = to;
        }
    }
}

/// What the user still has to say, or said, to a bot whose work another takes over.
pub(crate) fn to_hand_on(live: &Live) -> Vec<Hold> {
    let all = live.holds.holds.iter();
    all.filter(|h| h.matters() || h.state == Status::Declined)
        .cloned()
        .collect()
}

/// Those of another bot, under numbers of its own. A grant is not handed on:
/// that call is asked anew. Said twice, they are here once.
pub(crate) fn take_over(engine: &Engine, live: &mut Live, holds: Vec<Hold>, now: u64) {
    for mut h in holds {
        let same = |own: &Hold| {
            own.kind == h.kind
                && own.call == h.call
                && (own.run == h.run || own.open() && own.digest == h.digest)
        };
        if live.holds.holds.iter().any(same) {
            continue;
        }
        let tell = h.goes.tell;
        h.goes = Goes::default();
        if h.is(Kind::Call) && matches!(h.state, Status::Allowed | Status::MaybeRan) {
            h.state = Status::Stale;
            h.tell();
        } else if tell {
            h.tell();
        }
        let i = add(live, h);
        engine.note(live.holds.holds[i].record(&live.bot, now, None));
    }
}

/// Would a node that does not know holds lose something of it?
pub(crate) fn needs_holds(live: &Live) -> bool {
    live.holds.holds.iter().any(|h| h.open() || h.goes.tell)
}
