//! `deck-server guard`: the `PreToolUse` hook every headless `claude` gets
//! (ADR 0009). Claude Code writes the call as JSON on stdin; this asks the
//! server of the pane (`deck.guard.check`, `HERDR_SOCKET_PATH`, the caller
//! in `HERDR_PANE_ID`, or the bot's run in `DECK_CONSTRUCT_RUN`) and prints its decision as hook output. No rule
//! matched: nothing is printed, so Claude Code decides as it would anyway.
//!
//! If the server cannot be reached the same rules are read from this
//! machine's `guards.json` and applied without the lock. A server that is there
//! and says nothing in time counts as away too, unless there is a policy or
//! this is a task's attempt or a bot's run: then only what reads goes on. The hook never
//! fails the call by itself: a broken input lets it pass. A bot's call that
//! needs the user is refused then, and written down for the engine of the
//! bots (`deck_constructs::hold::spool`). What `policy.json` limits, and what a
//! task's attempt does outside its worktree, is refused until the server is back.

use std::io::Read;

use deck_agent::guard;
use deck_constructs::hold::{self, Spooled};
use serde_json::{json, Value};

/// Half of what Claude gives a hook, after which it would let the call run:
/// so the hook itself still says what holds without a server.
const WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// The mark of the task's attempt this runs in.
fn attempt_mark() -> Option<String> {
    let mark = std::env::var(deck_constructs::run::MARK_ENV).ok()?;
    deck_work::task::read_mark(&mark).map(|_| mark)
}

/// Tells the server how a call of an attempt ended. Not heard: its effect
/// stays begun, and nobody repeats it blindly.
fn tell_end(how: guard::Ended, call: &Value) {
    let line = json!({
        "id": "deck-guard",
        "method": "deck.guard.ended",
        "params": {
            "mark": attempt_mark(), "tool_name": call["tool_name"], "tool_input": call["tool_input"],
            "tool_use_id": call["tool_use_id"], "ok": how.ok, "left": how.left, "url": how.url,
        },
    });
    let _ = crate::send_line_within(&line.to_string(), WITHIN);
}

/// `Ok(None)`: there is no server.
fn ask_server(
    pane: Option<&str>,
    run: Option<&(String, String)>,
    call: &Value,
) -> Result<Option<Value>, crate::Silent> {
    // A second for the answer to come back.
    let until = deck_accounts::now_ms() + WITHIN.as_millis() as u64 - 1000;
    let line = json!({
        "id": "deck-guard",
        "method": "deck.guard.check",
        "params": {
            "pane_id": pane, "bot": run.map(|r| &r.0), "run": run.map(|r| &r.1), "tool_name": call["tool_name"], "tool_input": call["tool_input"],
            "cwd": call["cwd"], "session_id": call["session_id"],
            "mark": attempt_mark(), "tool_use_id": call["tool_use_id"], "until_ms": until,
        },
    })
    .to_string();
    let reply = crate::send_line_within(&line, WITHIN)?;
    let reply = reply.and_then(|r| serde_json::from_str::<Value>(&r).ok());
    Ok(reply.and_then(|r| r.get("result").cloned()))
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

/// Writes a bot's call down for the engine that is not there. `false`: the
/// call is no bot's. The journal of ADR 0011 tells that of a pane.
fn spool(pane: Option<String>, call: &Value, input: &Value, asks: &guard::Verdict) -> bool {
    let own = deck_constructs::runs::whose();
    let pane = pane.filter(|_| own.is_none());
    let behind = || crate::api::construct::asks_for(pane.as_deref()?);
    let Some(run) = own.or_else(behind) else {
        return false;
    };
    let text = |name: &str| call[name].as_str().unwrap_or_default().to_string();
    let kept = hold::spool(
        &crate::api::construct::root(),
        &Spooled {
            run,
            pane,
            tool: text("tool_name"),
            input: input.clone(),
            cwd: call["cwd"].as_str().map(str::to_string),
            rule: asks.rule.clone().unwrap_or_default(),
            reason: asks.risk().into(),
        },
    );
    if let Err(e) = kept {
        // The same call in a minute is held all the same.
        eprintln!("{e}");
    }
    true
}

/// A server that is there and silent: the call does not run where only it knows
/// what limits it. Else it counts as one that is away.
fn stops(silent: bool, limited: impl Fn() -> bool, tool: &str) -> Option<guard::Verdict> {
    (silent && limited())
        .then(|| guard::unanswered(tool))
        .flatten()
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
    let event = call["hook_event_name"].as_str().unwrap_or_default();
    if let Some(how) = guard::ended(event, &input, &call["tool_response"]) {
        tell_end(how, &call);
        return 0;
    }
    let pane = std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR)
        .ok()
        .filter(|p| !p.is_empty());
    let run = deck_constructs::runs::here();
    let asked = ask_server(pane.as_deref(), run.as_ref(), &call);
    let limited = || {
        let policy = !crate::api::policy::book(None).off();
        policy || attempt_mark().is_some() || run.is_some()
    };
    if let Some(no) = stops(asked.is_err(), limited, tool) {
        println!("{}", guard::hook_output(&no).unwrap_or_default());
        return 0;
    }
    let verdict = match asked.ok().flatten() {
        Some(reply) => {
            let verdict = verdict_of(&reply);
            if reply["spool"] == json!(true) {
                spool(pane, &call, &input, &verdict);
            }
            verdict
        }
        None => {
            let who = match &run {
                Some((bot, _)) => {
                    crate::api::guard::of_run(crate::api::construct::as_before(bot, None))
                }
                None => guard::Who::Chat,
            };
            let config = crate::api::guard::config_in(call["cwd"].as_str());
            let verdict = guard::check_for(who, &config, tool, &input, false);
            // A policy, or a task's mark: what needs the server waits for it.
            let by = crate::api::policy::By {
                pane: pane.as_deref(),
                run: run.as_ref().map(|r| r.1.as_str()),
                cwd: call["cwd"].as_str(),
                session: call["session_id"].as_str(),
            };
            let attempt = attempt_mark().is_some();
            let no = (verdict.action != Some(guard::Action::Deny))
                .then(|| crate::api::policy::away(&by, tool, &input, attempt))
                .flatten();
            if let Some(reason) = no {
                let no = guard::Verdict {
                    action: Some(guard::Action::Deny),
                    rule: Some("policy".into()),
                    reason,
                };
                println!("{}", guard::hook_output(&no).unwrap_or_default());
                return 0;
            }
            let asks = verdict.action == Some(guard::Action::Ask);
            if asks && spool(pane, &call, &input, &verdict) {
                crate::api::guard::away(&verdict)
            } else {
                verdict
            }
        }
    };
    if let Some(out) = guard::hook_output(&verdict) {
        println!("{out}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_server_stops_only_what_is_limited() {
        assert_eq!(stops(true, || false, "Bash"), None, "as ever");
        assert_eq!(
            stops(false, || true, "Bash"),
            None,
            "it answered or is away"
        );
        assert!(stops(true, || true, "Bash").is_some());
        assert_eq!(stops(true, || true, "Read"), None);
    }
}
