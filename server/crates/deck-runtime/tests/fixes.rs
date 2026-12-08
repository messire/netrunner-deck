//! Regression tests for issue #5: directory ownership, storage failures and
//! recovery, stop reasons, token budget with unknown usage, timeout limits
//! and telemetry.

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use common::*;
use deck_runtime::*;
use serde_json::json;

fn session(
    dir: &std::path::Path,
    provider: &Arc<ScriptedProvider>,
    exec: Arc<dyn Executor>,
) -> Session {
    Session::create(dir, config(), provider.clone(), exec).unwrap()
}

fn respond(text: &str, tool_calls: Vec<ToolCall>, usage: Usage, stop: StopReason) -> Step {
    Step::Respond(ModelResponse {
        text: text.into(),
        tool_calls,
        usage,
        stop_reason: stop,
        provider_state: None,
    })
}

fn locked<T>(result: Result<T, RuntimeError>) -> bool {
    matches!(result, Err(RuntimeError::Storage(StoreError::Locked(_))))
}

fn assert_seq_continuous(history: &[EventRecord]) {
    for (i, record) in history.iter().enumerate() {
        assert_eq!(record.seq, i as u64 + 1, "seq gap or repeat at {i}");
    }
}

fn journal_seqs(dir: &std::path::Path) -> Vec<u64> {
    std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<EventRecord>(l).unwrap().seq)
        .collect()
}

fn outcomes(history: &[EventRecord]) -> Vec<TurnOutcome> {
    history
        .iter()
        .filter_map(|r| match &r.event {
            Event::TurnFinished { outcome, .. } => Some(outcome.clone()),
            _ => None,
        })
        .collect()
}

fn tool_results(history: &[EventRecord]) -> Vec<(String, ToolOutcome)> {
    history
        .iter()
        .filter_map(|r| match &r.event {
            Event::ToolResult {
                call_id, outcome, ..
            } => Some((call_id.clone(), outcome.clone())),
            _ => None,
        })
        .collect()
}

/// An executor that counts how often it ran.
fn counting() -> (Arc<FakeExecutor>, Arc<AtomicU32>) {
    let runs = Arc::new(AtomicU32::new(0));
    let counter = runs.clone();
    let exec = FakeExecutor::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(exited(0, "done\n"))
    });
    (exec, runs)
}

// ---- P1: exclusive ownership of the session directory ----

#[test]
fn second_open_of_the_same_directory_is_refused() {
    let dir = temp_dir("lock-twice");
    let provider = Arc::new(ScriptedProvider::new([answer("one"), answer("two")]));
    let a = session(&dir, &provider, FakeExecutor::echo());
    let files_before = std::fs::read_dir(&dir).unwrap().count();

    assert!(locked(Session::open(
        &dir,
        provider.clone(),
        FakeExecutor::echo()
    )));
    assert!(locked(Session::create(
        &dir,
        config(),
        provider.clone(),
        FakeExecutor::echo()
    )));
    // Another spelling of the same directory.
    let other = dir.join("..").join(dir.file_name().unwrap());
    assert!(locked(Session::open(
        &other,
        provider.clone(),
        FakeExecutor::echo()
    )));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), files_before);

    a.run_turn("first", &CancelToken::new()).unwrap();
    drop(a);
    // Released: reopen works and continues the numbering.
    let b = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    b.run_turn("second", &CancelToken::new()).unwrap();
    let history = b.history();
    assert_seq_continuous(&history);
    assert_eq!(
        journal_seqs(&dir),
        (1..=history.len() as u64).collect::<Vec<_>>()
    );
    assert!(!outcomes(&history).contains(&TurnOutcome::Interrupted));
}

#[test]
fn open_during_a_running_turn_does_not_interrupt_it() {
    let dir = temp_dir("lock-running");
    let (open_gate, gate) = mpsc::channel();
    let provider = Arc::new(ScriptedProvider::new([Step::WaitThenRespond(
        gate,
        final_response("done"),
    )]));
    let s = Arc::new(session(&dir, &provider, FakeExecutor::echo()));
    let running = {
        let s = s.clone();
        std::thread::spawn(move || s.run_turn("work", &CancelToken::new()))
    };
    while provider.requests().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(locked(Session::open(
        &dir,
        provider.clone(),
        FakeExecutor::echo()
    )));
    open_gate.send(()).unwrap();
    running.join().unwrap().unwrap();

    let history = s.history();
    assert_seq_continuous(&history);
    assert_eq!(outcomes(&history).len(), 1);
    assert!(matches!(
        outcomes(&history)[0],
        TurnOutcome::Completed { .. }
    ));
}

#[test]
fn two_directories_work_side_by_side() {
    let (da, db) = (temp_dir("lock-a"), temp_dir("lock-b"));
    let pa = Arc::new(ScriptedProvider::new([answer("a")]));
    let pb = Arc::new(ScriptedProvider::new([answer("b")]));
    let a = session(&da, &pa, FakeExecutor::echo());
    let b = session(&db, &pb, FakeExecutor::echo());
    a.run_turn("x", &CancelToken::new()).unwrap();
    b.run_turn("y", &CancelToken::new()).unwrap();
    assert_seq_continuous(&a.history());
    assert_seq_continuous(&b.history());
}

const HOLDER_ENV: &str = "DECK_RUNTIME_LOCK_HOLDER_DIR";

/// Runs only as the child of `lock_is_held_across_processes`: opens the
/// session, says so, and waits to be killed.
#[test]
#[ignore]
fn lock_holder_helper() {
    let Ok(dir) = std::env::var(HOLDER_ENV) else {
        return;
    };
    let provider = Arc::new(ScriptedProvider::new([]));
    let _session = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    println!("LOCK-HELD");
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn lock_is_held_across_processes_and_released_when_the_owner_dies() {
    let dir = temp_dir("lock-process");
    let provider = Arc::new(ScriptedProvider::new([answer("after")]));
    drop(session(&dir, &provider, FakeExecutor::echo()));

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lock_holder_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HOLDER_ENV, &dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("LOCK-HELD")));

    assert!(locked(Session::open(
        &dir,
        provider.clone(),
        FakeExecutor::echo()
    )));

    // A crash: the OS drops the lock.
    child.kill().unwrap();
    child.wait().unwrap();
    let s = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    s.run_turn("go", &CancelToken::new()).unwrap();
    assert_seq_continuous(&s.history());
}

// ---- P1: storage failures mid-turn and recovery ----

/// Runs a turn with a fault and checks the session refuses to go on.
fn broken_turn(
    dir: &std::path::Path,
    steps: Vec<Step>,
    exec: Arc<FakeExecutor>,
    fault: Fault,
) -> Session {
    let provider = Arc::new(ScriptedProvider::new(steps));
    let s = session(dir, &provider, exec);
    s.inject_fault(fault);
    assert!(matches!(
        s.run_turn("ship it", &CancelToken::new()),
        Err(RuntimeError::Storage(_))
    ));
    assert!(s.needs_recovery().is_some());
    assert!(matches!(
        s.run_turn("next", &CancelToken::new()),
        Err(RuntimeError::NeedsRecovery(_))
    ));
    let revision = s.snapshot().revision;
    assert!(matches!(
        s.replace_history(revision, vec![]),
        Err(RuntimeError::NeedsRecovery(_))
    ));
    s
}

fn reopen(dir: &std::path::Path, exec: Arc<FakeExecutor>) -> Session {
    let provider = Arc::new(ScriptedProvider::new([answer("recovered")]));
    let s = Session::open(dir, provider, exec).unwrap();
    validate_history(&s.snapshot().messages).unwrap();
    assert_seq_continuous(&s.history());
    assert_eq!(
        journal_seqs(dir),
        (1..=s.history().len() as u64).collect::<Vec<_>>()
    );
    assert_eq!(
        outcomes(&s.history()).last(),
        Some(&TurnOutcome::Interrupted)
    );
    let report = s.run_turn("go on", &CancelToken::new()).unwrap();
    assert!(matches!(report.outcome, TurnOutcome::Completed { .. }));
    s
}

#[test]
fn write_failure_at_tool_started_runs_nothing() {
    let dir = temp_dir("fault-started");
    let (exec, runs) = counting();
    let s = broken_turn(
        &dir,
        vec![calls(vec![shell("a", "deploy")])],
        exec.clone(),
        Fault::Append {
            event: "tool_started",
            mode: AppendFault::PartialWrite,
        },
    );
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    drop(s);
    let s = reopen(&dir, exec);
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    assert_eq!(
        tool_results(&s.history()),
        vec![("a".to_string(), ToolOutcome::Skipped)]
    );
}

#[test]
fn write_failure_after_running_a_command_never_reruns_it() {
    // The result line is half written: the call is known to have started.
    let dir = temp_dir("fault-result-partial");
    let (exec, runs) = counting();
    drop(broken_turn(
        &dir,
        vec![calls(vec![shell("a", "deploy"), shell("b", "notify")])],
        exec.clone(),
        Fault::Append {
            event: "tool_result",
            mode: AppendFault::PartialWrite,
        },
    ));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let s = reopen(&dir, exec);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(
        tool_results(&s.history()),
        vec![
            ("a".to_string(), ToolOutcome::Unknown),
            ("b".to_string(), ToolOutcome::Skipped)
        ]
    );
}

#[test]
fn write_that_actually_landed_is_not_duplicated() {
    // The result line reached the file, only the sync "failed".
    let dir = temp_dir("fault-result-landed");
    let (exec, runs) = counting();
    drop(broken_turn(
        &dir,
        vec![calls(vec![shell("a", "deploy")])],
        exec.clone(),
        Fault::Append {
            event: "tool_result",
            mode: AppendFault::AfterWrite,
        },
    ));
    let s = reopen(&dir, exec);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let results = tool_results(&s.history());
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], (ref id, ToolOutcome::Ran { .. }) if id == "a"));
}

#[test]
fn write_failure_at_turn_end() {
    let dir = temp_dir("fault-finished");
    let (exec, _) = counting();
    drop(broken_turn(
        &dir,
        vec![answer("done")],
        exec.clone(),
        Fault::Append {
            event: "turn_finished",
            mode: AppendFault::BeforeWrite,
        },
    ));
    let s = reopen(&dir, exec);
    // The answer itself is kept in the history.
    assert!(s.history().iter().any(|r| matches!(
        &r.event,
        Event::ModelResponded { response, .. } if response.text == "done"
    )));
}

#[test]
fn snapshot_failure_keeps_the_committed_turn() {
    let dir = temp_dir("fault-snapshot");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("a", "ls")]),
        answer("one"),
        answer("two"),
    ]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.inject_fault(Fault::Snapshot);
    let report = s.run_turn("first", &CancelToken::new()).unwrap();
    assert!(matches!(report.outcome, TurnOutcome::Completed { .. }));
    assert!(report.snapshot_error.is_some());
    assert_eq!(s.needs_recovery(), None);
    let committed = s.snapshot();
    drop(s);

    // context.json is stale; the journal is replayed onto it.
    let s = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    assert_eq!(s.snapshot(), committed);
    assert_eq!(s.snapshot_error(), None);
    let report = s.run_turn("second", &CancelToken::new()).unwrap();
    assert_eq!(report.snapshot_error, None);
    assert_seq_continuous(&s.history());
}

#[test]
fn uncertain_context_edit_needs_recovery_and_clean_failure_does_not() {
    let dir = temp_dir("fault-edit");
    let provider = Arc::new(ScriptedProvider::new([answer("one")]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.run_turn("first", &CancelToken::new()).unwrap();
    let snap = s.snapshot();

    s.inject_fault(Fault::Append {
        event: "context_replaced",
        mode: AppendFault::BeforeWrite,
    });
    assert!(matches!(
        s.replace_history(snap.revision, snap.messages.clone()),
        Err(RuntimeError::Storage(StoreError::NotWritten(_)))
    ));
    assert_eq!(s.needs_recovery(), None);
    assert_eq!(s.snapshot(), snap);

    s.inject_fault(Fault::Append {
        event: "context_replaced",
        mode: AppendFault::AfterWrite,
    });
    assert!(matches!(
        s.replace_history(snap.revision, snap.messages.clone()),
        Err(RuntimeError::Storage(StoreError::Uncertain(_)))
    ));
    assert!(s.needs_recovery().is_some());
    drop(s);
    // The edit did land; reopening finds it.
    let s = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    assert_eq!(s.snapshot().revision, snap.revision + 1);
    assert_seq_continuous(&s.history());
}

// ---- P1: stop reasons ----

fn turn_with(step: Step) -> (Session, Arc<FakeExecutor>, TurnReport) {
    let dir = temp_dir("stop");
    let provider = Arc::new(ScriptedProvider::new([step]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    (s, exec, report)
}

fn rejected(s: &Session) -> Option<ModelResponse> {
    s.history().into_iter().find_map(|r| match r.event {
        Event::ResponseRejected { response, .. } => Some(response),
        _ => None,
    })
}

#[test]
fn end_turn_with_a_final_answer_completes() {
    let (_, _, report) = turn_with(answer("all done"));
    assert_eq!(
        report.outcome,
        TurnOutcome::Completed {
            text: "all done".into(),
            stop_reason: StopReason::EndTurn
        }
    );
}

#[test]
fn max_tokens_without_calls_is_not_completed() {
    let (s, _, report) = turn_with(respond(
        "the answer is cut o",
        vec![],
        usage(10, 100),
        StopReason::MaxTokens,
    ));
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::OutputTokens
        }
    );
    let kept = rejected(&s).unwrap();
    assert_eq!(kept.text, "the answer is cut o");
    assert_eq!(kept.usage, usage(10, 100));
    assert_eq!(report.iterations[0].usage, usage(10, 100));
    validate_history(&s.snapshot().messages).unwrap();
}

#[test]
fn max_tokens_with_a_partial_call_runs_nothing() {
    let (s, exec, report) = turn_with(respond(
        "",
        vec![ToolCall {
            id: "a".into(),
            name: SHELL_TOOL.into(),
            arguments: json!({"command": "rm -rf bu"}),
        }],
        usage(10, 100),
        StopReason::MaxTokens,
    ));
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::OutputTokens
        }
    );
    assert!(exec.commands().is_empty());
    assert!(rejected(&s).is_some());
    assert_eq!(report.iterations[0].tool_calls.run, 0);
    assert_eq!(report.iterations[0].tool_calls.skipped, 1);
    validate_history(&s.snapshot().messages).unwrap();
}

#[test]
fn tool_use_without_calls_fails() {
    let (s, _, report) = turn_with(respond("", vec![], usage(10, 5), StopReason::ToolUse));
    assert!(matches!(report.outcome, TurnOutcome::Failed { .. }));
    assert!(rejected(&s).is_some());
}

#[test]
fn end_turn_with_calls_runs_nothing() {
    let (_, exec, report) = turn_with(respond(
        "",
        vec![shell("a", "ls")],
        usage(10, 5),
        StopReason::EndTurn,
    ));
    assert!(matches!(report.outcome, TurnOutcome::Failed { .. }));
    assert!(exec.commands().is_empty());
}

#[test]
fn tool_use_with_calls_runs_them() {
    let dir = temp_dir("stop-tool-use");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("a", "ls")]),
        answer("ok"),
    ]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert!(matches!(report.outcome, TurnOutcome::Completed { .. }));
    assert_eq!(exec.commands(), vec!["ls"]);
}

#[test]
fn unsupported_stop_reason_fails() {
    let (_, exec, report) = turn_with(respond(
        "x",
        vec![shell("a", "ls")],
        usage(10, 5),
        StopReason::Other("content_filter".into()),
    ));
    assert!(
        matches!(&report.outcome, TurnOutcome::Failed { error } if error.contains("content_filter"))
    );
    assert!(exec.commands().is_empty());
}

// ---- P2: token budget with unknown usage ----

fn partial(input: Option<u64>, output: Option<u64>) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: Some(0),
        cache_write_tokens: Some(0),
    }
}

#[test]
fn known_unknown_known_keeps_the_known_sum() {
    let dir = temp_dir("budget-mixed");
    let provider = Arc::new(ScriptedProvider::new([
        respond(
            "",
            vec![shell("a", "one")],
            usage(10, 5),
            StopReason::ToolUse,
        ),
        respond(
            "",
            vec![shell("b", "two")],
            partial(None, None),
            StopReason::ToolUse,
        ),
        respond(
            "",
            vec![shell("c", "three")],
            usage(20, 5),
            StopReason::ToolUse,
        ),
        answer("done"),
    ]));
    // No budget: unknown usage does not stop anything.
    let s = session(&dir, &provider, FakeExecutor::echo());
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert!(matches!(report.outcome, TurnOutcome::Completed { .. }));
    let sums: Vec<_> = provider
        .requests()
        .iter()
        .map(|r| r.telemetry.turn_tokens)
        .collect();
    let tally = |known, complete| Tally { known, complete };
    assert_eq!(
        sums,
        vec![
            tally(0, true),
            tally(15, true),
            tally(15, false),
            tally(40, false)
        ]
    );
    assert!(provider
        .requests()
        .iter()
        .all(|r| r.telemetry.tokens_left.is_none()));
}

#[test]
fn unknown_usage_with_a_budget_stops_before_the_next_action() {
    let dir = temp_dir("budget-unknown");
    let provider = Arc::new(ScriptedProvider::new([
        respond(
            "",
            vec![shell("a", "one")],
            usage(10, 5),
            StopReason::ToolUse,
        ),
        respond(
            "",
            vec![shell("b", "two")],
            partial(Some(10), None),
            StopReason::ToolUse,
        ),
        answer("never"),
    ]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.max_turn_tokens = Some(1_000);
    let s = Session::create(&dir, cfg, provider.clone(), exec.clone()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::TokenUsageUnknown
        }
    );
    assert_eq!(exec.commands(), vec!["one"]);
    assert_eq!(provider.requests().len(), 2);
    assert_eq!(
        provider.requests()[1].telemetry.tokens_left,
        Some(Measure::Exact(985))
    );
    // The spent tokens are not hidden.
    assert_eq!(report.iterations[1].usage.input_tokens, Some(10));
    validate_history(&s.snapshot().messages).unwrap();
}

#[test]
fn budget_reached_in_a_response_stops_its_tools() {
    let dir = temp_dir("budget-reached");
    let provider = Arc::new(ScriptedProvider::new([respond(
        "",
        vec![shell("a", "one")],
        usage(80, 20),
        StopReason::ToolUse,
    )]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.max_turn_tokens = Some(100);
    let s = Session::create(&dir, cfg, provider, exec.clone()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::Tokens
        }
    );
    assert!(exec.commands().is_empty());
}

#[test]
fn cached_input_counts_once() {
    let dir = temp_dir("budget-cache");
    let cached = Usage {
        input_tokens: Some(10),
        output_tokens: Some(5),
        cache_read_tokens: Some(1_000),
        cache_write_tokens: Some(200),
    };
    let provider = Arc::new(ScriptedProvider::new([
        respond("", vec![shell("a", "one")], cached, StopReason::ToolUse),
        answer("done"),
    ]));
    let mut cfg = config();
    cfg.limits.max_turn_tokens = Some(10_000);
    let s = Session::create(&dir, cfg, provider.clone(), FakeExecutor::echo()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(report.iterations[0].context_tokens, Measure::Exact(1_210));
    let telemetry = &provider.requests()[1].telemetry;
    assert_eq!(telemetry.previous_input_tokens, Measure::Exact(1_210));
    assert_eq!(
        telemetry.turn_tokens,
        Tally {
            known: 1_215,
            complete: true
        }
    );
    assert_eq!(telemetry.tokens_left, Some(Measure::Exact(10_000 - 1_215)));
}

// ---- P2: timeouts ----

#[test]
fn no_command_ever_gets_more_than_the_maximum() {
    let dir = temp_dir("timeout-max");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![
            ToolCall {
                id: "none".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"command": "a"}),
            },
            ToolCall {
                id: "null".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"command": "b", "timeout_ms": null}),
            },
            ToolCall {
                id: "above".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"command": "c", "timeout_ms": 10_000_000u64}),
            },
            ToolCall {
                id: "below".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"command": "d", "timeout_ms": 20}),
            },
        ]),
        answer("ok"),
    ]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.default_timeout_ms = 1_000;
    cfg.limits.max_timeout_ms = 1_000;
    let s = Session::create(&dir, cfg, provider.clone(), exec.clone()).unwrap();
    s.run_turn("go", &CancelToken::new()).unwrap();
    let timeouts: Vec<_> = exec
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.timeout.as_millis() as u64)
        .collect();
    assert_eq!(timeouts, vec![1_000, 1_000, 1_000, 20]);
    let description = &provider.requests()[0].tools[0].description;
    assert!(description.contains("defaults to 1000 and is capped at 1000"));
}

#[test]
fn invalid_limits_are_refused() {
    let bad = [
        Limits {
            default_timeout_ms: 120_000,
            max_timeout_ms: 1_000,
            ..Limits::default()
        },
        Limits {
            max_timeout_ms: 0,
            default_timeout_ms: 0,
            ..Limits::default()
        },
        Limits {
            max_model_calls: 0,
            ..Limits::default()
        },
        Limits {
            max_tool_calls: 0,
            ..Limits::default()
        },
        Limits {
            max_turn_tokens: Some(0),
            ..Limits::default()
        },
    ];
    for limits in bad {
        let dir = temp_dir("bad-limits");
        let mut cfg = config();
        cfg.limits = limits.clone();
        let provider = Arc::new(ScriptedProvider::new([]));
        assert!(
            matches!(
                Session::create(&dir, cfg, provider, FakeExecutor::echo()),
                Err(RuntimeError::InvalidConfig(_))
            ),
            "{limits:?}"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}

#[test]
fn restored_invalid_limits_are_refused() {
    let dir = temp_dir("bad-limits-restored");
    let provider = Arc::new(ScriptedProvider::new([]));
    drop(session(&dir, &provider, FakeExecutor::echo()));
    let path = dir.join("session.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("\"max_timeout_ms\": 600000", "\"max_timeout_ms\": 1000"),
    )
    .unwrap();
    assert!(matches!(
        Session::open(&dir, provider, FakeExecutor::echo()),
        Err(RuntimeError::InvalidConfig(_))
    ));
}

// ---- P2: telemetry ----

#[test]
fn tool_call_counts_tell_run_rejected_and_skipped_apart() {
    let dir = temp_dir("telemetry-counts");
    let provider = Arc::new(ScriptedProvider::new([calls(vec![
        shell("a", "one"),
        ToolCall {
            id: "b".into(),
            name: "python".into(),
            arguments: json!({}),
        },
        shell("c", "two"),
        shell("d", "three"),
    ])]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.max_tool_calls = 2;
    let s = Session::create(&dir, cfg, provider, exec.clone()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::ToolCalls
        }
    );
    assert_eq!(exec.commands(), vec!["one", "two"]);
    assert_eq!(
        report.iterations[0].tool_calls,
        ToolCallCounts {
            requested: 4,
            run: 2,
            rejected: 1,
            skipped: 1
        }
    );
}

#[test]
fn cancel_mid_iteration_counts_only_what_ran() {
    let dir = temp_dir("telemetry-cancel");
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    let exec = FakeExecutor::new(move |r| {
        if r.command == "one" {
            trigger.cancel();
        }
        Ok(exited(0, ""))
    });
    let provider = Arc::new(ScriptedProvider::new([calls(vec![
        shell("a", "one"),
        shell("b", "two"),
        shell("c", "three"),
    ])]));
    let s = session(&dir, &provider, exec.clone());
    let report = s.run_turn("go", &cancel).unwrap();
    assert_eq!(report.outcome, TurnOutcome::Cancelled);
    assert_eq!(exec.commands(), vec!["one"]);
    assert_eq!(
        report.iterations[0].tool_calls,
        ToolCallCounts {
            requested: 3,
            run: 1,
            rejected: 0,
            skipped: 2
        }
    );
}

fn estimate(request: &ModelRequest) -> u64 {
    match request.telemetry.context_tokens {
        Measure::Estimate(n) => n,
        other => panic!("expected an estimate, got {other:?}"),
    }
}

#[test]
fn context_size_follows_the_actual_request() {
    let dir = temp_dir("telemetry-context");
    let big = "x".repeat(40_000);
    let output = big.clone();
    let exec = FakeExecutor::new(move |_| Ok(exited(0, &output)));
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("a", "cat big")]),
        answer("read it"),
        answer("short"),
    ]));
    let s = session(&dir, &provider, exec);
    s.run_turn("read the big file", &CancelToken::new())
        .unwrap();
    let requests = provider.requests();
    let (first, second) = (estimate(&requests[0]), estimate(&requests[1]));
    assert!(first > 0);
    // The large result is in the second request.
    assert!(second >= first + 10_000, "{first} -> {second}");
    // The first request of a session has no previous usage.
    assert_eq!(
        requests[0].telemetry.previous_input_tokens,
        Measure::Unknown
    );
    assert_eq!(
        requests[1].telemetry.previous_input_tokens,
        Measure::Exact(10)
    );

    // A second turn, then an edit that replaces the first one (with the
    // large result) by a one-line summary; the current task stays.
    s.run_turn("next", &CancelToken::new()).unwrap();
    let snap = s.snapshot();
    let last = snap.messages.len();
    let mut kept = vec![Message::User {
        text: "earlier: the big file was read".into(),
    }];
    kept.extend(snap.messages[last - 2..].iter().cloned());
    s.replace_history(snap.revision, kept).unwrap();
    drop(s);

    // Reopened: no previous usage in this process, estimate of the edit.
    let provider = Arc::new(ScriptedProvider::new([answer("ok")]));
    let s = Session::open(&dir, provider.clone(), FakeExecutor::echo()).unwrap();
    s.run_turn("again", &CancelToken::new()).unwrap();
    let after = &provider.requests()[0];
    assert_eq!(after.telemetry.previous_input_tokens, Measure::Unknown);
    assert!(
        estimate(after) < second / 4,
        "{second} -> {}",
        estimate(after)
    );
    // The summary is never part of the conversation.
    assert!(s
        .snapshot()
        .messages
        .iter()
        .all(|m| !serde_json::to_string(m).unwrap().contains("turn_tokens")));
}
