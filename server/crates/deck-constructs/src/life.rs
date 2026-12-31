//! How a bot's life ends (ADR 0016, "The end"). `life.json` keeps the looks at
//! the source and how far the end got.
//!
//! The end is five steps, each on disk before the next one starts, one a tick
//! of the server; a client is not needed:
//!
//! 1. `confirmed`: it is over, and why;
//! 2. `draining`: nothing new starts, what runs comes to its end;
//! 3. `recorded`: result, proof and what stayed open are in the ledger;
//! 4. `released`: its processes, the panes of its sessions, its schedule;
//! 5. `ended`; with `dispose` its folder then goes to the archive.
//!
//! Up to `recorded` an end that something new contradicts is given up; from
//! there on it only goes forward. Each step can be done twice: the ledger
//! knows it by its `op`, and the rest finds nothing left to do. Nothing is
//! ever deleted.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{
    internal, invalid, may_run, missing, text, Answer, Does, Engine, Live, Refusal,
};
use crate::ledger::{Query, Record};
use crate::runs::RunRef;
use crate::said::End as Said;
use crate::spec::{Ending, LifeKind, Queue, Spec, Trigger};
use crate::store::{Bot, Desired};
use crate::{confirm, hold};

pub(crate) const FILE: &str = "life.json";

/// Between two looks at the source, and between a look that says it is over
/// and the one that has to say so again.
const LOOK_EVERY_MS: u64 = 600_000;
const SECOND_AFTER_MS: u64 = 300_000;
/// Both looks stand in one record of the ledger.
const EVIDENCE_MAX: usize = 16 * 1024;
/// So many open things are named in it.
const OPEN_NAMED: usize = 100;
/// Bots on one page of the archive.
const PAGE: usize = 50;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub last_look: Option<Look>,
    /// What the end stands on; it is shown once a look counts.
    pub proof: Value,
    pub ending: Option<Phase>,
    /// The first of the two looks that have to say the same.
    first: Option<Look>,
    /// The second one: it is over unless something is open here.
    agreed: Option<Look>,
    /// `once`: the run that did its work.
    worked: Option<Worked>,
    /// The version of the bot that looked first: another one looks anew.
    version: u32,
    /// A session was called before its time to look again.
    hurried: bool,
    /// Numbers its ends, also the one given up: a step's name in the ledger.
    n: u64,
    end: Option<End>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Confirmed,
    Draining,
    Recorded,
    Released,
    Ended,
}

/// What the source said about the end, by `work.done` or a session's `[done]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Look {
    pub at_ms: u64,
    pub run: String,
    pub evidence: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Worked {
    at_ms: u64,
    run: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Succeeded,
    Cancelled,
    /// Time ended it with something open, or `until` before it was reached.
    Expired,
    /// Another bot does its work (`migrate`).
    Replaced,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Outcome::Succeeded => "succeeded",
            Outcome::Cancelled => "cancelled",
            Outcome::Expired => "expired",
            Outcome::Replaced => "replaced",
        }
    }
}

/// An end that began.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct End {
    outcome: Outcome,
    reason: String,
    proof: Value,
    /// Where the bot goes: as its spec said when the end began.
    end: Ending,
    looks: Vec<Look>,
    /// It ends whatever is open here.
    forced: bool,
    /// When it was confirmed; since `ended`: when that was.
    at_ms: u64,
    #[serde(default)]
    draining_ms: u64,
    #[serde(default)]
    recorded_ms: u64,
    /// What was not done when it ended.
    #[serde(default)]
    open: Vec<Value>,
    /// The sessions it had opened.
    #[serde(default)]
    sessions: Vec<Session>,
}

/// A session a bot opened that still has its pane, whatever it does. The end
/// closes the pane; the conversation and its folder stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub pane: String,
    pub task: Option<String>,
    pub run: String,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// Files with changes nobody committed. `None`: not a git folder.
    pub uncommitted: Option<usize>,
    /// Its last words, for the ledger.
    #[serde(skip)]
    pub result: Option<String>,
}

impl State {
    fn ended(&self) -> bool {
        self.ending == Some(Phase::Ended)
    }
    fn op(&self, bot: &str, step: &str) -> String {
        format!("{bot}/end/{}/{step}", self.n)
    }
    /// What was said about the end holds no longer.
    fn void(&mut self) {
        (self.first, self.agreed, self.hurried) = (None, None, false);
    }
}

// ---- what the runs tell ----

/// Does the evidence count, and for what? An error, no access, silence or
/// another thing's id prove nothing.
fn verdict(live: &Live, evidence: &Value) -> Option<Outcome> {
    let word = |k: &str| evidence.get(k).and_then(Value::as_str);
    let proven = match &evidence["proof"] {
        Value::Null | Value::Bool(_) => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(_) => true,
    };
    let its_own = word("id").is_some() && word("id") == live.bot.spec.life().id.as_deref();
    if !proven || !its_own || evidence.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    let none = |k: &str| evidence.get(k).and_then(Value::as_u64) == Some(0);
    match word("state")? {
        "done" if none("children_open") && none("undelivered") => Some(Outcome::Succeeded),
        "cancelled" => Some(Outcome::Cancelled),
        _ => None,
    }
}

/// What the source said. Two looks have to say the same, at least five minutes
/// apart and in two sessions, with nothing in between. A program's `version`
/// counts too; Claude puts that in new words every time, so his does not.
pub(crate) fn hear(live: &mut Live, run: &RunRef, evidence: &Value, now: u64) {
    if live.bot.spec.life().kind != LifeKind::Until || live.life.ending.is_some() {
        return;
    }
    let evidence = if evidence.to_string().len() > EVIDENCE_MAX {
        json!({ "state": "unknown", "error": "the evidence is larger than 16 KB" })
    } else {
        evidence.clone()
    };
    let counts = verdict(live, &evidence);
    let busy = !open(live, run.task.as_deref()).is_empty();
    let look = Look {
        at_ms: now,
        run: run.run.clone(),
        evidence,
    };
    let fields: &[&str] = match live.bot.spec.work.done {
        Some(_) => &["id", "state", "version"],
        None => &["id", "state"],
    };
    let version = live.bot.meta.version;
    let l = &mut live.life;
    if l.version != version {
        l.void();
        l.version = version;
    }
    l.last_look = Some(look.clone());
    if counts.is_none() || busy {
        // Not known is no news. Anything else, and the source is not through.
        if busy || matches!(look.evidence["state"].as_str(), Some("open" | "done")) {
            l.void();
        }
        return;
    }
    let same = |f: &Look| fields.iter().all(|k| f.evidence[*k] == look.evidence[*k]);
    match &l.first {
        Some(f) if same(f) => {
            if f.run != look.run && now >= f.at_ms + SECOND_AFTER_MS {
                l.proof = look.evidence["proof"].clone();
                l.agreed = Some(look);
            }
        }
        _ => {
            l.void();
            l.first = Some(look);
        }
    }
}

/// A session of a whole Claude Code came to its end.
pub(crate) fn said(live: &mut Live, run: &RunRef, end: &Said, now: u64) {
    match end {
        Said::Done(evidence) => {
            // With a program for it, that one is asked.
            if live.bot.spec.work.done.is_none() {
                hear(live, run, evidence, now);
            }
            if live.bot.spec.life().kind == LifeKind::Once {
                worked(live, run, now);
            }
        }
        Said::Result => worked(live, run, now),
        Said::Hold { .. } | Said::Wait { .. } => live.life.void(),
        Said::Skip | Said::Failed(_) => {}
    }
}

/// A round did its work.
pub(crate) fn worked(live: &mut Live, run: &RunRef, now: u64) {
    live.life.void();
    if live.bot.spec.life().kind == LifeKind::Once && live.life.worked.is_none() {
        live.life.worked = Some(Worked {
            at_ms: now,
            run: run.run.clone(),
        });
    }
}

/// An event came: what the source said before it counts no more.
pub(crate) fn news(live: &mut Live) {
    live.life.void();
}

/// `work.done` was asked.
pub(crate) fn looked(engine: &Engine, run: &RunRef, said: Result<Value, String>) {
    let now = engine.host.now_ms();
    let evidence = said.unwrap_or_else(|e| json!({ "state": "unknown", "error": e }));
    let _ = engine.with(&run.bot, |l| hear(l, run, &evidence, now));
}

/// What a session of a whole Claude Code has to know of the bot's end.
pub(crate) fn tells(spec: &Spec) -> Option<String> {
    let life = spec.life();
    let word = |w: &Option<String>| w.clone().unwrap_or_default();
    match life.kind {
        LifeKind::Until if spec.work.done.is_none() => Some(format!(
            "This bot lives until this is true: {} (in {}, id {}). Look there in every round. In a round that had nothing else to \
do, end your last message with a line that starts with [done], followed by JSON: {{\"id\": {}, \"state\": \
\"done|open|cancelled|unknown\", \"version\": \"which state of it you saw: a revision, or when it was last changed (not when you looked)\", \"proof\": {{what you \
saw, with links}}, \"children_open\": n, \"undelivered\": n}}. `children_open`: work that belongs to it and is not through; \
`undelivered`: results and messages that were promised and not sent. Only what you read there in this round is proof: no access, \
an error, an empty list, silence or somebody else working on it now is \"unknown\". The bot ends when two sessions, five minutes \
apart, say the same.",
            word(&life.condition),
            word(&life.source),
            word(&life.id),
            json!(life.id),
        )),
        LifeKind::Once => Some(
            "This bot does its work once: it ends after the first round that did it. When there is nothing to do yet, answer exactly \
[skip]."
                .into(),
        ),
        _ => None,
    }
}

// ---- what is open ----

/// Everything of the bot's that is not through, but for the task `but`.
pub(crate) fn open(live: &Live, but: Option<&str>) -> Vec<Value> {
    let s = &live.bot.state;
    let events = s.events.iter().filter(|e| Some(e.key.as_str()) != but);
    let mut out: Vec<Value> = events
        .map(|e| json!({ "what": "event", "key": e.key, "stage": e.stage, "error": e.error }))
        .collect();
    out.extend(
        (live.holds.holds.iter())
            .filter(|h| h.open() || hold::unheard(live, h))
            .map(|h| json!({ "what": "hold", "id": h.id, "task": h.task, "tool": h.tool })),
    );
    out.extend(
        (s.asks.iter())
            .filter(|(v, _)| **v >= live.bot.meta.version)
            .map(|(v, wants)| json!({ "what": "version", "version": v, "wants": wants })),
    );
    out
}

/// May a new run of the bot start? Not once its end began, nor while two
/// looks say it is over and the next tick decides.
pub(crate) fn may_start(live: &Live) -> bool {
    live.life.ending.is_none() && live.life.agreed.is_none()
}

/// May it look for new work? `once` does not after its work is done.
pub(crate) fn may_look(live: &Live) -> bool {
    live.life.worked.is_none()
}

/// What the user or an agent may still do to a bot that ends or ended.
pub(crate) fn may_change(live: &Live, method: &str, now: u64) -> Result<(), Refusal> {
    let name = &live.bot.spec.name;
    match live.life.ending {
        Some(Phase::Ended) => Err(over(name, live.life.end.as_ref())),
        Some(_) if !matches!(method, "stop" | "resolve" | "drop") => Err((
            "ending",
            format!("the life of {name} is over: it is being ended"),
        )),
        None if method == "start" && passed(live, now).is_some() => Err((
            "expired",
            format!("the deadline of {name} is past: give it another one first (life.deadline)"),
        )),
        _ => Ok(()),
    }
}

fn over(name: &str, end: Option<&End>) -> Refusal {
    let outcome = end.map_or("", |e| e.outcome.word());
    (
        "ended",
        format!("{name} has ended ({outcome}) and is in the archive: archive.restore brings it back, stopped"),
    )
}

/// The deadline, once it is past.
fn passed(live: &Live, now: u64) -> Option<String> {
    let life = live.bot.spec.life();
    life.deadline_ms().filter(|t| *t <= now)?;
    life.deadline.clone()
}

// ---- the end ----

/// The bot's life is over: from here on nothing of it starts. `forced`: whatever is open.
pub(crate) fn confirm(
    live: &mut Live,
    outcome: Outcome,
    reason: String,
    proof: Value,
    forced: bool,
    now: u64,
) {
    let end = live.bot.spec.life().end;
    let l = &mut live.life;
    let looks = [l.first.take(), l.agreed.take()];
    l.proof = proof.clone();
    l.end = Some(End {
        outcome,
        reason,
        proof,
        end,
        looks: looks.into_iter().flatten().collect(),
        forced,
        at_ms: now,
        draining_ms: 0,
        recorded_ms: 0,
        open: Vec::new(),
        sessions: Vec::new(),
    });
    l.ending = Some(Phase::Confirmed);
}

/// The same for the migration: what it ends goes to the archive.
pub(crate) fn put_by(
    live: &mut Live,
    outcome: Outcome,
    reason: String,
    proof: Value,
    forced: bool,
    now: u64,
) {
    confirm(live, outcome, reason, proof, forced, now);
    if let Some(e) = &mut live.life.end {
        e.end = Ending::Archive;
    }
}

/// An ended bot is none any more; whether it runs is not said here.
pub(crate) fn reopen(live: &mut Live) {
    let n = live.life.n + 1;
    *live.life = State {
        n,
        ..State::default()
    };
}

/// Something came that contradicts it: the bot goes on.
fn give_up(live: &mut Live) {
    let l = &mut live.life;
    l.void();
    (l.ending, l.end, l.proof) = (None, None, Value::Null);
    l.n += 1;
}

/// Writes down how far the end got. What could not be written did not happen:
/// the next tick does the step again.
fn step(engine: &Engine, id: &str, from: Phase, f: impl FnOnce(&mut Live)) -> bool {
    let mut bots = engine.lock();
    let Some(live) = bots.get_mut(id).filter(|l| l.life.ending == Some(from)) else {
        return false;
    };
    let had = live.life.end.clone();
    f(live);
    let kept = live.save();
    if let Err(e) = &kept {
        eprintln!("{id}: {e}");
        (live.life.ending, live.life.end) = (Some(from), had);
    }
    drop(bots);
    engine.touched();
    kept.is_ok()
}

/// Why the end does not go on just now, for the bot's card.
fn waits(engine: &Engine, id: &str, why: Option<String>) {
    if let Some(l) = engine.lock().get_mut(id) {
        if l.bot.state.waiting != why {
            if let Some(why) = &why {
                eprintln!("{id}: {why}");
            }
            l.bot.state.waiting = why;
            engine.touched();
        }
    }
}

/// Nothing starts it any more, and nothing about it waits.
fn rest(live: &mut Live) {
    let s = &mut live.bot.state;
    s.desired = Desired::Stopped;
    (s.next_ms, s.waiting, s.failed, s.failures) = (None, None, None, 0);
}

fn rested(live: &Live) -> bool {
    let s = &live.bot.state;
    s.desired == Desired::Stopped && s.next_ms.is_none() && s.failed.is_none()
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(engine: &Arc<Engine>, now: u64) {
    mend(engine);
    let mut todo = Vec::new();
    {
        let mut bots = engine.lock();
        let mut room = engine.room(&bots);
        for (id, live) in bots.iter_mut() {
            let disposed = |e: &End| e.end == Ending::Dispose;
            match live.life.ending {
                Some(Phase::Ended) => {
                    if !rested(live) || live.life.end.as_ref().is_some_and(disposed) {
                        todo.push(id.clone());
                    }
                }
                Some(_) => todo.push(id.clone()),
                None if is_over(live, now) => todo.push(id.clone()),
                None => {
                    if room > 0 && look_due(live, now) {
                        room -= 1;
                        engine.start(id, live, now, Does::Done);
                    }
                    hurry(live);
                }
            }
        }
    }
    for id in todo {
        let phase = engine.lock().get(&id).map(|l| l.life.ending);
        match phase {
            Some(None) => decide(engine, &id, now),
            Some(Some(Phase::Confirmed)) => drain(engine, &id, now),
            Some(Some(Phase::Draining)) => record(engine, &id, now),
            Some(Some(Phase::Recorded)) => release(engine, &id),
            Some(Some(Phase::Released)) => finish(engine, &id, now),
            Some(Some(Phase::Ended)) => put_away(engine, &id),
            None => {}
        }
    }
}

/// Does something say that its life is over?
fn is_over(live: &Live, now: u64) -> bool {
    // One that is stopped is not running into any time.
    let meant = live.bot.state.desired != Desired::Stopped;
    let moves = live.bot.meta.arriving || live.bot.meta.leaving.is_some();
    let l = &live.life;
    meant && !moves && (l.worked.is_some() || l.agreed.is_some() || passed(live, now).is_some())
}

/// Is it time to ask `work.done`?
fn look_due(live: &Live, now: u64) -> bool {
    let (spec, s, l) = (&live.bot.spec, &live.bot.state, &live.life);
    if spec.life().kind != LifeKind::Until
        || spec.work.done.is_none()
        || !may_run(live)
        || !live.runs.is_empty()
        || s.failures > 0
    {
        return false;
    }
    let last = l.last_look.as_ref().map_or(0, |look| look.at_ms);
    // What there is to do is known before it is asked whether all is done.
    let polls = spec.work.check.is_some() && spec.trigger != Trigger::Live;
    let fresh = if spec.work.check.is_some() {
        s.begun && s.last_ok_ms.is_some_and(|t| !polls || t >= last)
    } else {
        s.last_run.as_ref().is_none_or(|r| r.ok)
    };
    let (fresh, every) = match l.first {
        Some(_) => (true, SECOND_AFTER_MS),
        None => (fresh, LOOK_EVERY_MS),
    };
    fresh && (last == 0 || now >= last + every)
}

/// A session that said it is over is followed by the second one soon, also
/// when the bot runs once a day. Once: what that one says is up to it.
fn hurry(live: &mut Live) {
    if live.bot.spec.work.done.is_some() || live.life.hurried {
        return;
    }
    let Some(at) = live.life.first.as_ref().map(|f| f.at_ms + SECOND_AFTER_MS) else {
        return;
    };
    live.life.hurried = true;
    if live.bot.state.next_ms.is_some_and(|t| t > at) {
        live.bot.state.next_ms = Some(at);
    }
    if let Err(e) = live.save() {
        eprintln!("{}: {e}", live.bot.meta.id);
    }
}

/// It may be over: is something open that says no?
fn decide(engine: &Engine, id: &str, now: u64) {
    let quiet = |l: &Live| l.runs.is_empty() && open(l, None).is_empty();
    let ask = {
        let bots = engine.lock();
        let Some(l) = bots.get(id) else { return };
        // `once` waits for its open work without asking for its sessions each second.
        passed(l, now).is_none() && (l.life.agreed.is_some() || quiet(l))
    };
    let children = ask && !engine.host.children(id).is_empty();
    let mut bots = engine.lock();
    let Some(live) = bots.get_mut(id).filter(|l| l.life.ending.is_none()) else {
        return;
    };
    if let Some(deadline) = passed(live, now) {
        let why = if live.bot.spec.life().kind == LifeKind::Until {
            format!("its deadline {deadline} passed before it was reached")
        } else {
            format!("its deadline {deadline} passed")
        };
        // `record` says whether that is a success: what runs may still finish.
        confirm(live, Outcome::Expired, why, Value::Null, true, now);
    } else if !live.runs.is_empty() {
        // A round that started just before may still find something.
        return;
    } else if let Some(look) = live.life.agreed.clone() {
        match verdict(live, &look.evidence).filter(|_| !children && quiet(live)) {
            None => live.life.void(),
            Some(outcome) => {
                let life = live.bot.spec.life();
                let what = life.condition.clone().unwrap_or_default();
                let why = match outcome {
                    Outcome::Cancelled => format!("the source says, twice: cancelled ({what})"),
                    _ => format!("the source says, twice: {what}"),
                };
                let proof = look.evidence["proof"].clone();
                confirm(live, outcome, why, proof, false, now);
            }
        }
    } else if let Some(w) = live
        .life
        .worked
        .clone()
        .filter(|_| !children && quiet(live))
    {
        let proof = json!({ "run": w.run, "at_ms": w.at_ms });
        let why = "it did its work once".into();
        confirm(live, Outcome::Succeeded, why, proof, false, now);
    } else {
        return;
    }
    if let Err(e) = live.save() {
        eprintln!("{id}: {e}");
    }
    drop(bots);
    engine.touched();
}

/// Is something open though its end says it is not?
fn contradicted(live: &Live) -> bool {
    live.life.end.as_ref().is_some_and(|e| !e.forced) && !open(live, None).is_empty()
}

fn drain(engine: &Engine, id: &str, now: u64) {
    step(engine, id, Phase::Confirmed, |live| {
        if contradicted(live) {
            return give_up(live);
        }
        if let Some(e) = &mut live.life.end {
            e.draining_ms = now;
        }
        live.life.ending = Some(Phase::Draining);
        // It only listens for new work. What works is not cut.
        live.restart_listener();
    });
}

/// Once all has come to rest: what was, and what stayed open, into the ledger.
fn record(engine: &Engine, id: &str, now: u64) {
    let (since, max_ms, op) = {
        let bots = engine.lock();
        let Some(live) = bots.get(id) else { return };
        let since = live.life.end.as_ref().map_or(now, |e| e.draining_ms);
        let queue = live.bot.spec.queue.as_ref();
        let max_ms = queue.map_or(Queue::default().task_max_s, |q| q.task_max_s) * 1000;
        for r in live.runs.values().filter(|r| r.who.task.is_some()) {
            // Without an end of its own a task gets this one.
            if now > r.since_ms.max(since) + max_ms {
                r.halt();
            }
        }
        if !live.idle() || live.bot.state.trial.state == "running" {
            return;
        }
        if confirm::delays(live, since, now) {
            drop(bots);
            let why = "it is still looked for whether what it did is there";
            return waits(engine, id, Some(why.into()));
        }
        (since, max_ms, live.life.op(id, "recorded"))
    };
    confirm::close(engine, id);
    let children = engine.host.children(id);
    // One that asks waits for an answer, not for its work. One that hangs has had its time.
    let works = children.iter().any(|c| c.state != "blocked");
    if works && now <= since + max_ms {
        return waits(engine, id, Some("its sessions are still at work".into()));
    }

    // What the runs brought about stands there before their end does.
    engine.write_notes();
    if engine.notes_left() {
        let why = "the ledger cannot be written, and nothing is released before it is";
        return waits(engine, id, Some(why.into()));
    }
    let sessions = engine.host.sessions(id);
    let had = recorded(engine, id, &op);
    let made = {
        let mut bots = engine.lock();
        let Some(live) = bots.get_mut(id) else { return };
        let Some(mut end) = live.life.end.clone() else {
            return;
        };
        let mut left = open(live, None);
        left.extend(children.iter().map(
            |c| json!({ "what": "session", "pane": c.pane, "task": c.task, "state": c.state }),
        ));
        if had.is_none() && !end.forced && !left.is_empty() {
            drop(bots);
            step(engine, id, Phase::Draining, |l| {
                give_up(l);
                l.bot.state.waiting = None;
            });
            return;
        }
        if end.forced {
            left.extend(
                live.sessions
                    .cut
                    .iter()
                    .map(|c| json!({ "what": "run", "run": c.run, "task": c.task, "cut": c.why })),
            );
        }
        if live.bot.spec.life().kind == LifeKind::Deadline
            && end.outcome == Outcome::Expired
            && left.is_empty()
        {
            end.outcome = Outcome::Succeeded;
        }
        let more = left.len().saturating_sub(OPEN_NAMED);
        if more > 0 {
            left.truncate(OPEN_NAMED);
            left.push(json!({ "what": "more", "count": more }));
        }
        (end.open, end.recorded_ms) = (left, now);
        end.sessions = sessions.clone();
        // The step was done and not written down here: as it stands there.
        had.map_or(end.clone(), |had| End {
            recorded_ms: had.recorded_ms,
            ..had
        })
    };
    let written = (sessions.iter())
        .try_for_each(|s| hand_over(engine, id, s))
        .and_then(|()| say(engine, id, "recorded", |l| record_of(l, &made, &op)));
    if let Err(e) = written {
        return waits(
            engine,
            id,
            Some(format!(
                "nothing is released before it is written down: {e}"
            )),
        );
    }
    step(engine, id, Phase::Draining, |live| {
        live.life.proof = made.proof.clone();
        live.life.end = Some(made);
        live.life.ending = Some(Phase::Recorded);
        live.bot.state.waiting = None;
    });
}

/// The end as the ledger has it, when it got that far before.
fn recorded(engine: &Engine, id: &str, op: &str) -> Option<End> {
    if !engine.ledger.has(op) {
        return None;
    }
    let q = Query {
        bot: Some(id.into()),
        kind: Some("end".into()),
        limit: usize::MAX,
        ..Default::default()
    };
    let (all, _) = engine.ledger.search(&q).ok()?;
    let r = all.into_iter().find(|r| r.op.as_deref() == Some(op))?;
    serde_json::from_value(r.data).ok()
}

/// The last words of a session the bot opened: read before its pane goes.
fn hand_over(engine: &Engine, id: &str, s: &Session) -> Result<(), String> {
    let Some(result) = &s.result else {
        return Ok(());
    };
    let who = RunRef {
        bot: id.into(),
        version: engine.read(id, |b| b.meta.version).unwrap_or_default(),
        task: s.task.clone(),
        run: s.run.clone(),
        token: String::new(),
    };
    let mut r = engine.record_of(&who, "result", result);
    r.op = Some(format!(
        "{id}/worker/{}",
        s.session.as_deref().unwrap_or(&s.pane)
    ));
    r.worker = Some(s.pane.clone());
    engine.ledger.append(r, &engine.known_secrets()).map(drop)
}

/// The record of a whole end.
fn record_of(live: &Live, end: &End, op: &str) -> Record {
    let mut text = format!("{}: {}", end.outcome.word(), end.reason);
    let more = |v: &Value| v["count"].as_u64().unwrap_or(1);
    let open: u64 = end.open.iter().map(more).sum();
    if open > 0 {
        text.push_str(&format!("; {open} left open"));
    }
    for s in &end.sessions {
        if let (Some(cwd), Some(n @ 1..)) = (&s.cwd, s.uncommitted) {
            text.push_str(&format!(
                "; {n} changed files without a commit are kept in {cwd}"
            ));
        }
    }
    Record {
        op: Some(op.into()),
        at_ms: end.recorded_ms,
        kind: "end".into(),
        bot: Some(live.bot.meta.id.clone()),
        bot_name: Some(live.bot.spec.name.clone()),
        bot_version: Some(live.bot.meta.version),
        parent: live.bot.meta.parent.as_ref().map(|p| p.bot.clone()),
        text,
        data: json!(end),
        ..Default::default()
    }
}

/// One step of the end into the ledger; there already: nothing.
fn say(
    engine: &Engine,
    id: &str,
    step: &str,
    f: impl FnOnce(&Live) -> Record,
) -> Result<(), String> {
    let Some(record) = engine.lock().get(id).map(|l| Record {
        op: Some(l.life.op(id, step)),
        ..f(l)
    }) else {
        return Err("the bot is gone".into());
    };
    engine
        .ledger
        .append(record, &engine.known_secrets())
        .map(drop)
}

fn plain(live: &Live, text: String, data: Value, now: u64) -> Record {
    Record {
        at_ms: now,
        kind: "end".into(),
        bot: Some(live.bot.meta.id.clone()),
        bot_name: Some(live.bot.spec.name.clone()),
        bot_version: Some(live.bot.meta.version),
        text,
        data,
        ..Default::default()
    }
}

/// All that is the bot's own and still there goes; nothing else is touched.
fn release(engine: &Engine, id: &str) {
    crate::sandbox::sweep(&format!("{}:{id}:", engine.root.display()));
    let sessions = engine.host.sessions(id);
    for s in &sessions {
        if let Err(e) = engine.host.close(id, &s.pane) {
            return waits(
                engine,
                id,
                Some(format!("{} cannot be closed: {e}", s.pane)),
            );
        }
    }
    let _ = std::fs::remove_dir_all(engine.root.join(id).join("trial"));
    let now = engine.host.now_ms();
    let written = say(engine, id, "released", |l| {
        let closed: Vec<&Session> = l.life.end.iter().flat_map(|e| &e.sessions).collect();
        let text = format!(
            "its processes and schedule are gone, {} sessions closed",
            closed.len()
        );
        plain(l, text, json!({ "closed": closed }), now)
    });
    if let Err(e) = written {
        return waits(engine, id, Some(e));
    }
    step(engine, id, Phase::Recorded, |live| {
        rest(live);
        live.life.ending = Some(Phase::Released);
    });
}

fn finish(engine: &Engine, id: &str, now: u64) {
    let written = say(engine, id, "ended", |l| {
        let (outcome, end) = l
            .life
            .end
            .as_ref()
            .map_or(("", Ending::Stop), |e| (e.outcome.word(), e.end));
        plain(
            l,
            format!("it has ended: {outcome}"),
            json!({ "outcome": outcome, "end": end }),
            now,
        )
    });
    if let Err(e) = written {
        return waits(engine, id, Some(e));
    }
    let kept = step(engine, id, Phase::Released, |live| {
        rest(live);
        if let Some(e) = &mut live.life.end {
            e.at_ms = now;
        }
        live.life.ending = Some(Phase::Ended);
    });
    if kept {
        // Last: who it is, for whoever changes it by what he read before.
        if let Some(l) = engine.lock().get_mut(id) {
            l.bot.meta.revision += 1;
            if let Err(e) = l.bot.save_meta() {
                eprintln!("{id}: {e}");
            }
        }
        put_away(engine, id);
    }
}

/// Ended: at rest, whatever a crash left, and with `dispose` out of the folder of the bots.
fn put_away(engine: &Engine, id: &str) {
    let mut bots = engine.lock();
    let Some(live) = bots.get_mut(id) else { return };
    if !rested(live) {
        rest(live);
        if let Err(e) = live.save() {
            eprintln!("{id}: {e}");
        }
        engine.touched();
    }
    if live
        .life
        .end
        .as_ref()
        .is_none_or(|e| e.end != Ending::Dispose)
    {
        return;
    }
    let mut archive = engine.archive();
    let (from, to) = (live.bot.dir.clone(), archive.dir.join(id));
    // One rename: the folder is here or there, whole.
    let moved = make_dir(&archive.dir).and_then(|()| {
        crate::sandbox::forget(&from);
        std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", to.display()))
    });
    match moved {
        Ok(()) => {
            crate::store::wrote(&to);
            let kept = Entry::of(live);
            archive.bots.insert(id.into(), kept);
            bots.remove(id);
        }
        Err(e) if live.bot.state.waiting.as_ref() != Some(&e) => {
            eprintln!("{id}: {e}");
            live.bot.state.waiting = Some(e);
        }
        Err(_) => {}
    }
    engine.touched();
}

fn make_dir(dir: &std::path::Path) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(err)?;
    }
    Ok(())
}

// ---- the archive ----

/// The bots that left the folder of the bots (`dispose`). Only what a list
/// shows is in memory: there may be many after a year.
#[derive(Default)]
pub(crate) struct Archive {
    dir: PathBuf,
    bots: BTreeMap<String, Entry>,
    /// The ledger was compared with what the bots say about their ends.
    mended: bool,
}

struct Entry {
    name: String,
    request_id: String,
    /// What a search looks through.
    words: String,
    version: u32,
    n: u64,
    end: Option<End>,
    /// The work it did for the whole node: nobody does it again.
    claimed: Vec<crate::queue::Claimed>,
}

impl Entry {
    fn of(live: &Live) -> Entry {
        let (m, spec) = (&live.bot.meta, &live.bot.spec);
        let life = spec.life();
        let mut words = [&m.id, &spec.name, &spec.about]
            .map(|w| w.to_lowercase())
            .join("\n");
        let more = [&spec.goal, &life.source, &life.id, &life.condition];
        let end = live.life.end.clone();
        for w in more
            .into_iter()
            .flatten()
            .chain(end.as_ref().map(|e| &e.reason))
        {
            words.push('\n');
            words.push_str(&w.to_lowercase());
        }
        Entry {
            name: spec.name.clone(),
            request_id: m.request_id.clone(),
            words,
            version: m.version,
            n: live.life.n,
            end,
            claimed: live.tasks.claimed.clone(),
        }
    }
    fn at(&self) -> u64 {
        self.end.as_ref().map_or(0, |e| e.at_ms)
    }
    fn shown(&self, id: &str) -> Value {
        let mut v = json!({ "id": id, "name": self.name });
        if let (Some(e), Value::Object(all)) = (ended(self.end.as_ref()), &mut v) {
            all.extend(e);
        }
        v
    }
}

/// How it ended, as `life.ended` and the archive give it.
fn ended(end: Option<&End>) -> Option<serde_json::Map<String, Value>> {
    let e = end?;
    let v = json!({ "outcome": e.outcome, "at_ms": e.at_ms, "reason": e.reason, "proof": e.proof, "end": e.end });
    match v {
        Value::Object(v) => Some(v),
        _ => None,
    }
}

impl Archive {
    /// What is there, and what cannot be read, with the reason.
    pub fn open(dir: PathBuf, owner: &str) -> (Archive, Vec<(String, String)>) {
        let (mut bots, mut broken) = (BTreeMap::new(), Vec::new());
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            match e
                .path()
                .is_dir()
                .then(|| Bot::load(&e.path()).and_then(Live::open))
            {
                Some(Ok(live)) if live.bot.meta.owner == owner => {
                    bots.insert(name, Entry::of(&live));
                }
                Some(Err(why)) => broken.push((name, format!("in the archive: {why}"))),
                _ => {}
            }
        }
        let archive = Archive {
            dir,
            bots,
            mended: false,
        };
        (archive, broken)
    }
}

impl Engine {
    pub(crate) fn archive(&self) -> MutexGuard<'_, Archive> {
        self.archive.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Archive {
    /// One that a copy brought back to where the others are.
    pub(crate) fn adopt(&mut self, live: &Live) {
        let id = live.bot.meta.id.clone();
        self.bots.insert(id, Entry::of(live));
    }
    /// Work done under a claim by bots that were put away: id, name, what.
    pub(crate) fn claimed(&self) -> impl Iterator<Item = (&str, &str, &crate::queue::Claimed)> {
        self.bots.iter().flat_map(|(id, k)| {
            k.claimed
                .iter()
                .map(move |c| (id.as_str(), k.name.as_str(), c))
        })
    }
}

/// The bot `id` as it was put away; `None`: it was not.
pub(crate) fn stored(engine: &Engine, id: &str) -> Option<Live> {
    let dir = {
        let archive = engine.archive();
        archive
            .bots
            .contains_key(id)
            .then(|| archive.dir.join(id))?
    };
    Bot::load(&dir).and_then(Live::open).ok()
}

/// Is that id taken by a bot that was put away?
pub(crate) fn holds(engine: &Engine, id: &str) -> bool {
    engine.archive().bots.contains_key(id)
}

/// The bot that was put away and that this request had made.
pub(crate) fn made_by(engine: &Engine, request: &str) -> Option<String> {
    let archive = engine.archive();
    let mut all = archive.bots.iter();
    all.find(|(_, k)| k.request_id == request)
        .map(|(id, _)| id.clone())
}

/// Why nothing can be done to the bot `id`: it was put away.
pub(crate) fn refusal(engine: &Engine, id: &str) -> Refusal {
    match engine.archive().bots.get(id) {
        Some(k) => over(&k.name, k.end.as_ref()),
        None => missing(id),
    }
}

/// Is it over and through? Then it takes no place among the bots of the node.
pub(crate) fn is_ended(live: &Live) -> bool {
    live.life.ended()
}

/// Does the list of the bots show it? What is only in the archive it does not.
pub(crate) fn listed(live: &Live) -> bool {
    let stays = |e: &End| e.end == Ending::Stop;
    !live.life.ended() || live.life.end.as_ref().is_none_or(stays)
}

/// What the ledger lacks of the ends that got past it (a lost or older
/// ledger): the bot's own file is the truth. Once after the start.
fn mend(engine: &Engine) {
    if engine.archive().mended {
        return;
    }
    let mut lacks = Vec::new();
    let mut look = |id: &str, k: &Entry| {
        let op = format!("{id}/end/{}/recorded", k.n);
        if let Some(end) = k
            .end
            .as_ref()
            .filter(|e| e.recorded_ms > 0 && !engine.ledger.has(&op))
        {
            lacks.push(Record {
                op: Some(op),
                at_ms: end.recorded_ms,
                kind: "end".into(),
                bot: Some(id.into()),
                bot_name: Some(k.name.clone()),
                bot_version: Some(k.version),
                text: format!("{}: {}", end.outcome.word(), end.reason),
                data: json!(end),
                ..Default::default()
            });
        }
    };
    let past = |l: &Live| l.life.ending >= Some(Phase::Recorded);
    let here: Vec<(String, Entry)> = (engine.lock().iter())
        .filter(|(_, l)| past(l))
        .map(|(id, l)| (id.clone(), Entry::of(l)))
        .collect();
    here.iter().for_each(|(id, k)| look(id, k));
    engine.archive().bots.iter().for_each(|(id, k)| look(id, k));
    let secrets = engine.known_secrets();
    let all = lacks
        .into_iter()
        .all(|r| engine.ledger.append(r, &secrets).is_ok());
    engine.archive().mended = all;
}

// ---- what a client asks ----

pub(crate) fn summary(live: &Live) -> Value {
    let (spec, life) = (&live.bot.spec, &live.life);
    let over = life.ended().then(|| ended(life.end.as_ref()));
    json!({ "life": {
        "spec": spec.life(), "last_look": life.last_look, "proof": life.proof, "ending": life.ending, "ended": over.flatten(),
    } })
}

/// How many `archive.list` has.
pub(crate) fn archived(engine: &Engine) -> usize {
    let here = engine.lock().values().filter(|l| l.life.ended()).count();
    here + engine.archive().bots.len()
}

/// Every bot that ended, the newest first, also one that stayed in the list.
fn list(engine: &Engine, params: &Value) -> Answer {
    let words: Vec<String> = (params.get("query").and_then(Value::as_str).unwrap_or(""))
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let before = params
        .get("before")
        .and_then(Value::as_u64)
        .unwrap_or(u64::MAX);
    let fits = |k: &Entry| k.at() < before && words.iter().all(|w| k.words.contains(w));
    let mut found: Vec<(u64, Value)> = Vec::new();
    for (id, l) in engine.lock().iter().filter(|(_, l)| l.life.ended()) {
        let k = Entry::of(l);
        if fits(&k) {
            found.push((k.at(), k.shown(id)));
        }
    }
    for (id, k) in engine.archive().bots.iter().filter(|(_, k)| fits(k)) {
        found.push((k.at(), k.shown(id)));
    }
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    // Several may have ended in the same moment: they stay on one page.
    let last = found.get(PAGE - 1).map(|(at, _)| *at);
    let end = last.map_or(found.len(), |at| found.partition_point(|(t, _)| *t >= at));
    let more = found.len() > end;
    found.truncate(end);
    let bots: Vec<Value> = found.into_iter().map(|(_, v)| v).collect();
    Ok(json!({ "bots": bots, "more": more }))
}

/// Brings an ended bot back: stopped, with everything it had, to be tried
/// again. What the source said before counts no more.
fn restore(engine: &Arc<Engine>, id: &str, params: &Value) -> Answer {
    let wanted = params.get("revision").and_then(Value::as_u64);
    let away = stored(engine, id);
    let (version, asks) = {
        let mut bots = engine.lock();
        let live = away.as_ref().or(bots.get(id)).ok_or_else(|| missing(id))?;
        if !live.life.ended() {
            return Err(("not_ended", "the bot has not ended".into()));
        }
        let had = live.bot.meta.revision;
        if let Some(r) = wanted.filter(|r| *r != had) {
            return Err((
                "conflict",
                format!("the bot changed meanwhile (revision {had}, not {r}): read it again"),
            ));
        }
        engine.has_place(&bots)?;
        if away.is_some() {
            let mut archive = engine.archive();
            let (from, to) = (archive.dir.join(id), engine.root.join(id));
            if to.exists() {
                return Err(internal(format!("{} is in the way", to.display())));
            }
            std::fs::rename(&from, &to).map_err(|e| internal(format!("{}: {e}", to.display())))?;
            archive.bots.remove(id);
            crate::store::wrote(&to);
            // Ended until the next lines are on disk: found so, it is put away again.
            let live = Bot::load(&to).and_then(Live::open).map_err(internal)?;
            bots.insert(id.into(), live);
        }
        let live = bots.get_mut(id).ok_or_else(|| missing(id))?;
        reopen(live);
        let n = live.life.n;
        rest(live);
        // This node may have changed since.
        live.bot.state.tested.clear();
        live.bot.meta.revision += 1;
        live.save().map_err(internal)?;
        live.bot.save_meta().map_err(internal)?;
        let mut r = plain(
            live,
            "brought back from the archive".into(),
            Value::Null,
            engine.host.now_ms(),
        );
        (r.kind, r.op) = ("decision".into(), Some(format!("{id}/end/{n}/restored")));
        engine.note(r);
        let v = live.bot.meta.version;
        (v, live.bot.state.asks.contains_key(&v))
    };
    engine.touched();
    if !asks {
        // Its trial tells what is missing by now; it can be asked for again.
        let _ = engine.trial(id, version, None, false);
    }
    engine.get(id)
}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "archive.list" => Some(list(engine, params)),
        "archive.restore" => Some(text(params, "id").and_then(|id| restore(engine, id, params))),
        _ => None,
    }
}

// ---- moving to another node ----

/// The life of a bot that leaves; it goes on there where it stood.
pub(crate) fn pack(live: &Live) -> Value {
    json!(*live.life)
}

pub(crate) fn unpack(live: &mut Live, v: &Value) -> Result<(), Refusal> {
    if !v.is_null() {
        *live.life =
            serde_json::from_value(v.clone()).map_err(|e| invalid(format!("life: {e}")))?;
    }
    Ok(())
}
