//! How a bot's life ends (ADR 0016, "The end"). `life.json` keeps the looks at
//! the source and how far the end got.
//!
//! So far it notes the last look only: no bot ends by itself yet, and one
//! whose spec asks for that does not start (`Engine::problems`).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{text, Answer, Engine, Live};
use crate::runs::RunRef;
use crate::spec::LifeKind;

pub(crate) const FILE: &str = "life.json";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub last_look: Option<Look>,
    /// What the end stands on; it is shown once a look counts.
    pub proof: Value,
    /// `confirmed`, `draining`, `recorded`, `released`, `ended`.
    pub ending: Option<String>,
}

/// What the source said about the end, by `work.done` or a session's `[done]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Look {
    pub at_ms: u64,
    pub run: String,
    pub evidence: Value,
}

/// A session of the bot ended with `[done] evidence`.
pub(crate) fn done(live: &mut Live, run: &RunRef, evidence: &Value, now: u64) {
    if live.bot.spec.life().kind == LifeKind::Until {
        live.life.last_look = Some(Look {
            at_ms: now,
            run: run.run.clone(),
            evidence: evidence.clone(),
        });
    }
}

/// May a new run of the bot start? Not once its end began.
pub(crate) fn may_start(live: &Live) -> bool {
    live.life.ending.is_none()
}

pub(crate) fn summary(live: &Live) -> Value {
    let (spec, life) = (&live.bot.spec, &live.life);
    json!({ "life": {
        "spec": spec.life(), "last_look": life.last_look, "proof": life.proof, "ending": life.ending,
    } })
}

/// How many ended bots left the list.
pub(crate) fn archived(_engine: &Engine) -> usize {
    0
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(_engine: &Arc<Engine>, _now: u64) {}

pub(crate) fn call(_engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "archive.list" => Some(Ok(json!({ "bots": [], "more": false }))),
        "archive.restore" => Some(text(params, "id").and_then(|id| {
            Err((
                "not_found",
                format!("there is no bot {id} in this node's archive"),
            ))
        })),
        _ => None,
    }
}
