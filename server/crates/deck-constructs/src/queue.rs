//! The events of a bot as tasks, several at a time (ADR 0016, "The queue").
//! `tasks.json` keeps what a task has beyond its event.
//!
//! So far it hands every event that is due to a run of its own, oldest first,
//! up to `active`. Order, dependencies, claims, load and stalls are missing,
//! so a bot with a queue does not start yet (`Engine::problems`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{may_run, text, Answer, Does, Engine, Live, NEVER};
use crate::runs::RunRef;
use crate::said::End;
use crate::store::Stage;

pub(crate) const FILE: &str = "tasks.json";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    /// By the key of the event.
    pub tasks: BTreeMap<String, Task>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Task {
    /// Why it rests: `held`, `waiting`; empty: it does not.
    pub rests: String,
    pub what: Option<String>,
    pub until_ms: Option<u64>,
}

/// So long a task waits for something without a time of its own.
const LOOK_AGAIN_MS: u64 = 600_000;

/// The session of a task ended with a question or with something to wait
/// for: it goes on later and holds no slot meanwhile.
pub(crate) fn rests(live: &mut Live, key: &str, end: &End, now: u64) {
    let (rests, what, until_ms, due) = match end {
        End::Hold { question, .. } => ("held", question, None, NEVER),
        End::Wait { what, until_ms } => (
            "waiting",
            what,
            *until_ms,
            until_ms.unwrap_or(now + LOOK_AGAIN_MS),
        ),
        _ => return,
    };
    if let Some(e) = live.bot.event(key) {
        e.due_ms = due;
    }
    live.tasks.tasks.insert(
        key.into(),
        Task {
            rests: rests.into(),
            what: Some(what.clone()),
            until_ms,
        },
    );
}

/// What the task waited for is there (the user's answer): it goes back to the
/// others that are due. `false`: it does not rest, so nothing is to be done.
pub(crate) fn again(live: &mut Live, key: &str) -> bool {
    if live.tasks.tasks.remove(key).is_none() {
        return false;
    }
    if let Some(e) = live.bot.event(key) {
        e.due_ms = 0;
    }
    true
}

/// A bot without a queue ended a session with `[wait] what`.
pub(crate) fn wait(_live: &mut Live, _run: &RunRef, _what: &str, _until: Option<u64>, _now: u64) {}

pub(crate) fn summary(live: &Live) -> Value {
    let Some(q) = &live.bot.spec.queue else {
        return json!({});
    };
    let active = live.runs.values().filter(|r| r.who.task.is_some()).count();
    let resting = |what: &str| {
        live.tasks
            .tasks
            .values()
            .filter(|t| t.rests == what)
            .count()
    };
    let (held, waiting) = (resting("held"), resting("waiting"));
    let queued = live
        .bot
        .state
        .events
        .len()
        .saturating_sub(active + held + waiting);
    json!({ "queue": { "active": active, "max": q.active, "queued": queued, "held": held, "waiting": waiting } })
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(engine: &Arc<Engine>, now: u64) {
    let mut bots = engine.lock();
    let mut room = engine.room(&bots);
    for (id, live) in bots.iter_mut() {
        let Some(max) = live.bot.spec.queue.as_ref().map(|q| q.active as usize) else {
            continue;
        };
        if !may_run(live) {
            continue;
        }
        let keys: Vec<String> = live
            .bot
            .state
            .events
            .iter()
            .filter(|e| e.due_ms <= now && e.stage != Stage::Failed)
            .filter(|e| {
                !live
                    .runs
                    .values()
                    .any(|r| r.who.task.as_ref() == Some(&e.key))
            })
            .map(|e| e.key.clone())
            .collect();
        let active = live.runs.values().filter(|r| r.who.task.is_some()).count();
        for key in keys.into_iter().take(max.saturating_sub(active).min(room)) {
            room -= 1;
            live.tasks.tasks.remove(&key);
            engine.start(id, live, now, Does::Task(key));
        }
        let left: Vec<&str> = live
            .bot
            .state
            .events
            .iter()
            .map(|e| e.key.as_str())
            .collect();
        live.tasks.tasks.retain(|k, _| left.contains(&k.as_str()));
    }
}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "task.list" => Some(text(params, "id").and_then(|id| {
            engine.read_live(id, |l| {
                let tasks: Vec<Value> = l
                    .bot
                    .state
                    .events
                    .iter()
                    .filter(|_| l.bot.spec.queue.is_some())
                    .map(|e| {
                        let runs = l.runs.values().any(|r| r.who.task.as_ref() == Some(&e.key));
                        let t = l.tasks.tasks.get(&e.key).cloned().unwrap_or_default();
                        let state = match (runs, t.rests.as_str()) {
                            (true, _) => "running",
                            (_, "") => "queued",
                            (_, rests) => rests,
                        };
                        json!({ "key": e.key, "state": state, "at_ms": e.at_ms, "what": t.what, "until_ms": t.until_ms, "error": e.error })
                    })
                    .collect();
                json!({ "tasks": tasks })
            })
        })),
        "task.set" => Some(text(params, "id").and_then(|_| {
            Err(("unsupported", "this node cannot change a single task yet".into()))
        })),
        _ => None,
    }
}
