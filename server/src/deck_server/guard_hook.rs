//! `deck-server guard`: the `PreToolUse` hook every headless `claude` gets
//! (ADR 0009). Claude Code writes the call as JSON on stdin; this asks the
//! server of the pane (`deck.guard.check`, `HERDR_SOCKET_PATH`, the caller
//! in `HERDR_PANE_ID`, or the bot's run in `DECK_CONSTRUCT_RUN`) and prints its decision as hook output. No rule
//! matched: nothing is printed, so Claude Code decides as it would anyway.
//!
//! If the server cannot be reached the same rules are read from this
//! machine's `guards.json` and applied without the lock. The hook never
//! fails the call by itself: a broken input lets it pass.

use std::io::Read;

use deck_agent::guard;
use serde_json::{json, Value};

fn ask_server(pane: Option<&str>, run: Option<&str>, call: &Value) -> Option<Value> {
    let line = json!({
        "id": "deck-guard",
        "method": "deck.guard.check",
        "params": {
            "pane_id": pane, "run": run, "tool_name": call["tool_name"], "tool_input": call["tool_input"],
            "cwd": call["cwd"], "session_id": call["session_id"],
        },
    })
    .to_string();
    let reply: Value = serde_json::from_str(&crate::send_line(&line)?).ok()?;
    reply.get("result").cloned()
}

/// The verdict a server reply stands for.
fn verdict_of(v: &Value) -> guard::Verdict {
    let action = match v.get("decision").and_then(Value::as_str) {
        Some("deny") => Some(guard::Action::Deny),
        Some("ask") => Some(guard::Action::Ask),
        _ => None,
    };
    guard::Verdict {
        action,
        rule: v.get("rule").and_then(Value::as_str).map(str::to_string),
        reason: v
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    }
}

/// `deck-server guard`; returns the exit code (always 0).
pub(crate) fn run() -> i32 {
    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() {
        return 0;
    }
    let Ok(call) = serde_json::from_str::<Value>(&raw) else {
        return 0;
    };
    let Some(tool) = call.get("tool_name").and_then(Value::as_str) else {
        return 0;
    };
    let input = call.get("tool_input").cloned().unwrap_or(Value::Null);
    let pane = std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR)
        .ok()
        .filter(|p| !p.is_empty());
    let run = deck_constructs::runs::here().map(|(_, token)| token);
    let who = if run.is_some() {
        guard::Who::Run
    } else {
        guard::Who::Chat
    };
    let verdict = match ask_server(pane.as_deref(), run.as_deref(), &call) {
        Some(reply) => verdict_of(&reply),
        None => guard::check_for(who, &crate::api::guard::config(), tool, &input, false),
    };
    if let Some(out) = guard::hook_output(&verdict) {
        println!("{out}");
    }
    0
}
