//! Opt-in smoke run against the real Claude API. It spends money, so it is
//! ignored by default and never runs in CI. Run it only with the key
//! owner's permission:
//!
//! ```text
//! DECK_RUNTIME_LIVE=1 DECK_RUNTIME_LIVE_MODEL=claude-opus-5-5 ANTHROPIC_API_KEY=... \
//!   cargo test -p deck-runtime --test anthropic_live -- --ignored --nocapture
//! ```
//!
//! Optional: `DECK_RUNTIME_LIVE_CONTEXT` (context window, default 1000000),
//! `DECK_RUNTIME_LIVE_EFFORT` (default `low`). The turn is capped at 4 model
//! calls, 2 commands and 60 000 tokens; the task is harmless and runs in a
//! new temporary directory. It prints an anonymised summary: model, outcome,
//! per-call usage and the journal's event types; no key, no paths.

mod common;

use std::sync::Arc;

use common::temp_dir;
use deck_runtime::*;
use serde_json::json;

#[test]
#[ignore = "spends money on the real API; opt in with DECK_RUNTIME_LIVE=1"]
fn live_tool_call_turn() {
    if std::env::var("DECK_RUNTIME_LIVE").as_deref() != Ok("1") {
        eprintln!("DECK_RUNTIME_LIVE is not 1; skipped");
        return;
    }
    let model = std::env::var("DECK_RUNTIME_LIVE_MODEL").expect("DECK_RUNTIME_LIVE_MODEL");
    let context: u64 = std::env::var("DECK_RUNTIME_LIVE_CONTEXT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let key = ApiKey::from_env("ANTHROPIC_API_KEY").unwrap();
    let mut config = AnthropicConfig::new(model.clone(), 4_000, context);
    config.effort = Some(std::env::var("DECK_RUNTIME_LIVE_EFFORT").unwrap_or("low".into()));
    let provider = AnthropicProvider::new(config, key).unwrap();

    let dir = temp_dir("live-session");
    let work = temp_dir("live-work");
    let session_config = SessionConfig {
        system: default_system_prompt(&work),
        limits: Limits {
            max_model_calls: 4,
            max_tool_calls: 2,
            max_turn_tokens: Some(60_000),
            default_timeout_ms: 30_000,
            max_timeout_ms: 60_000,
        },
        pricing: None,
    };
    let session = Session::create(
        &dir,
        session_config,
        Arc::new(provider),
        Arc::new(ProcessExecutor::new(&work)),
    )
    .unwrap();
    let report = session
        .run_turn(
            "Use the shell tool once to create a file named result.txt in the current \
             directory containing exactly the text deck-runtime-ok (no newline needed). \
             Then answer with the single word DONE.",
            &CancelToken::new(),
        )
        .unwrap();

    let events: Vec<String> = session
        .history()
        .iter()
        .map(|r| {
            serde_json::to_value(&r.event).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    let summary = json!({
        "model": model,
        "outcome": report.outcome,
        "iterations": report.iterations.iter().map(|m| json!({
            "usage": m.usage, "model_ms": m.model_ms, "tool_calls": m.tool_calls,
        })).collect::<Vec<_>>(),
        "events": events,
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());

    assert!(
        matches!(report.outcome, TurnOutcome::Completed { .. }),
        "{:?}",
        report.outcome
    );
    assert!(report.iterations.len() >= 2, "a tool call, then the answer");
    let written = std::fs::read_to_string(work.join("result.txt")).unwrap();
    assert_eq!(written.trim(), "deck-runtime-ok");
    for m in &report.iterations {
        assert!(m.usage.input_tokens.is_some() && m.usage.output_tokens.is_some());
    }
}
