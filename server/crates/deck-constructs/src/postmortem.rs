//! What went wrong and what to do otherwise, read out of the ledger
//! (ADR 0016). `postmortem.json` keeps when it was last asked.
//!
//! So far none is made.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{text, Answer, Engine, Live};

pub(crate) const FILE: &str = "postmortem.json";

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub last_ms: Option<u64>,
}

pub(crate) fn summary(live: &Live) -> Value {
    match live.postmortem.last_ms {
        Some(at) => json!({ "postmortem_ms": at }),
        None => json!({}),
    }
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(_engine: &Arc<Engine>, _now: u64) {}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    (method == "postmortem").then(|| {
        engine.read(text(params, "id")?, |_| ())?;
        Err(("unsupported", "this node makes no postmortems yet".into()))
    })
}
