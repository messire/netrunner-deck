//! What waits for the user's yes or no (ADR 0016, "Holds"), in `holds.json`.
//!
//! So far nothing is held: a call that ICE would ask about is refused as
//! before, and a bot's `[hold]` stays a note of its run.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{text, Answer, Engine, Live};
use crate::runs::RunRef;

pub(crate) const FILE: &str = "holds.json";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub holds: Vec<Hold>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Hold {
    pub id: String,
    pub bot: String,
    pub bot_version: u32,
    pub revision: u64,
    pub task: Option<String>,
    pub run: String,
    /// The pane of a worker, when it was not the run itself.
    pub who: Option<String>,
    pub tool: String,
    pub call: Value,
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
    /// `open`, `later`, `granted`, `declined`, `replied`, `used`, `stale`, `withdrawn`.
    pub state: String,
    pub seq: u64,
}

impl Hold {
    pub(crate) fn open(&self) -> bool {
        matches!(self.state.as_str(), "open" | "later")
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

/// Is this call allowed after all? Called without any lock of the engine.
pub fn ask(_engine: &Engine, _run: &RunRef, _call: &Call) -> Verdict {
    Verdict::Refuse(String::new())
}

/// A session of the bot ended with `[hold] question`, or `[hold H-7]` (`id`).
pub(crate) fn question(
    _live: &mut Live,
    _run: &RunRef,
    _id: Option<&str>,
    _question: &str,
    _now: u64,
) {
}

/// A task takes longer than its bot says (`task_max_s`): the user is asked, and
/// its session goes on meanwhile.
pub(crate) fn limit(_live: &mut Live, _run: &RunRef, _question: &str, _now: u64) {}

/// These need no answer any more: their task is through, cancelled or not running.
pub(crate) fn withdraw(_live: &mut Live, _ids: &[String], _now: u64) {}

/// How many wait for the user.
pub(crate) fn open(live: &Live) -> usize {
    live.holds.holds.iter().filter(|h| h.open()).count()
}

pub(crate) fn summary(live: &Live) -> Value {
    json!({ "holds": open(live) })
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(_engine: &Arc<Engine>, _now: u64) {}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "hold.list" => {
            let wanted = params.get("state").and_then(Value::as_str);
            let bots = engine.lock();
            let holds: Vec<&Hold> = bots
                .values()
                .flat_map(|l| &l.holds.holds)
                .filter(|h| wanted.map_or(h.open(), |s| s == "all" || s == h.state))
                .collect();
            Some(Ok(json!({ "holds": holds })))
        }
        "hold.answer" => Some(
            text(params, "id")
                .and_then(|id| Err(("not_found", format!("there is no hold {id} on this node")))),
        ),
        _ => None,
    }
}
