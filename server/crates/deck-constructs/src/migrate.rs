//! Bringing the bots of before to contract 2 (ADR 0016, "Migration"), once per
//! `MIGRATION`. `migration.json` stands beside the bots, not in one of them.
//!
//! The number stays 0 until the whole of it is accepted: nothing is migrated.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{internal, text, Answer, Engine};

pub(crate) const FILE: &str = "migration.json";
/// While this is above the `version` on disk there is something to do.
pub const MIGRATION: u32 = 0;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct State {
    pub version: u32,
    /// `backup`, `inventory`, `sort`, `prepare`, `try`, `switch`, `report`; empty: at rest.
    pub state: String,
    pub bots: BTreeMap<String, Value>,
}

/// For `list`: where it stands. `null`: this build has none and never had.
pub(crate) fn summary(engine: &Engine) -> Value {
    let m = engine.migration();
    if MIGRATION == 0 && m.version == 0 && m.bots.is_empty() {
        return Value::Null;
    }
    json!({ "version": m.version, "of": MIGRATION, "state": m.state, "bots": m.bots.len() })
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(_engine: &Arc<Engine>, _now: u64) {}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "migration.get" => Some(
            serde_json::to_value(&**engine.migration())
                .map(|mut v| {
                    v["of"] = MIGRATION.into();
                    v
                })
                .map_err(|e| internal(e.to_string())),
        ),
        "migration.undo" => Some(
            text(params, "id")
                .and_then(|id| Err(("not_found", format!("bot {id} was not migrated")))),
        ),
        _ => None,
    }
}
