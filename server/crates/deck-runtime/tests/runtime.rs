//! The agent loop, journal and working context, driven by the scripted
//! provider. No network, model or account.

mod common;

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

fn user(text: &str) -> Message {
    Message::User { text: text.into() }
}

fn assistant(text: &str, tool_calls: Vec<ToolCall>) -> Message {
    Message::Assistant {
        text: text.into(),
        tool_calls,
        provider_state: None,
    }
}

fn result(call_id: &str, content: &str) -> Message {
    Message::ToolResult {
        call_id: call_id.into(),
        content: content.into(),
        is_error: false,
    }
}

fn completed(report: &TurnReport) -> &str {
    match &report.outcome {
        TurnOutcome::Completed { text, .. } => text,
        other => panic!("turn did not complete: {other:?}"),
    }
}

#[test]
fn request_carries_the_tool_result_into_the_next_call() {
    let dir = temp_dir("e2e");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "echo hi")]),
        answer("it printed hi"),
    ]));
    let exec = FakeExecutor::new(|_| Ok(exited(0, "hi\n")));
    let s = session(&dir, &provider, exec.clone());

    let report = s
        .run_turn("what does echo print?", &CancelToken::new())
        .unwrap();
    assert_eq!(completed(&report), "it printed hi");
    assert_eq!(report.iterations.len(), 2);

    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].system, "test system layer");
    assert_eq!(requests[0].tools.len(), 1);
    assert_eq!(requests[0].tools[0].name, SHELL_TOOL);
    assert_eq!(requests[0].messages, vec![user("what does echo print?")]);
    assert_eq!(
        requests[1].messages,
        vec![
            user("what does echo print?"),
            assistant("", vec![shell("c1", "echo hi")]),
            result("c1", "exit code: 0\nstdout:\nhi\n"),
        ]
    );
    // The summary is replaced per call, not appended to the conversation.
    assert_eq!(requests[0].telemetry.model_calls, 0);
    assert_eq!(requests[1].telemetry.model_calls, 1);
    assert_eq!(requests[1].telemetry.tool_calls.run, 1);
    assert_eq!(requests[1].telemetry.turn_tokens.known, 15);
    assert!(requests[1].telemetry.turn_tokens.complete);
    assert_eq!(
        requests[1].telemetry.previous_input_tokens,
        Measure::Exact(10)
    );
    assert!(matches!(
        requests[1].telemetry.context_tokens,
        Measure::Estimate(_)
    ));
    assert_eq!(exec.commands(), vec!["echo hi"]);
    assert_eq!(
        exec.requests.lock().unwrap()[0].timeout,
        Duration::from_millis(Limits::default().default_timeout_ms)
    );

    let history = s.history();
    for (i, record) in history.iter().enumerate() {
        assert_eq!(record.seq, i as u64 + 1);
    }
    assert!(matches!(
        history.last().unwrap().event,
        Event::TurnFinished {
            turn: 1,
            outcome: TurnOutcome::Completed { .. }
        }
    ));
}

#[test]
fn real_process_end_to_end() {
    let dir = temp_dir("e2e-process");
    let work = temp_dir("e2e-process-work");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "echo hello from the shell")]),
        answer("done"),
    ]));
    let s = session(&dir, &provider, Arc::new(ProcessExecutor::new(&work)));
    let report = s.run_turn("run echo", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "done");
    let Message::ToolResult {
        content, is_error, ..
    } = &provider.requests()[1].messages[2]
    else {
        panic!("no tool result");
    };
    assert!(content.starts_with("exit code: 0\n"), "{content}");
    assert!(content.contains("hello from the shell"), "{content}");
    assert!(!is_error);
}

#[test]
fn second_turn_and_reopen_continue_the_conversation() {
    let dir = temp_dir("reopen");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "ls")]),
        answer("one"),
        answer("two"),
    ]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    s.run_turn("first", &CancelToken::new()).unwrap();
    let report = s.run_turn("second", &CancelToken::new()).unwrap();
    assert_eq!(report.turn, 2);
    assert_eq!(completed(&report), "two");
    let before = s.snapshot();
    let history = s.history();
    drop(s);

    let provider = Arc::new(ScriptedProvider::new([answer("three")]));
    let s = Session::open(&dir, provider.clone(), exec.clone()).unwrap();
    assert_eq!(s.snapshot(), before);
    assert_eq!(s.history(), history);
    let report = s.run_turn("third", &CancelToken::new()).unwrap();
    assert_eq!(report.turn, 3);
    let messages = &provider.requests()[0].messages;
    assert_eq!(messages.len(), 7);
    assert_eq!(messages[0], user("first"));
    assert_eq!(messages[4], user("second"));
    assert_eq!(messages[6], user("third"));
    assert_eq!(exec.commands(), vec!["ls"]);
}

#[test]
fn snapshot_is_rebuilt_from_the_journal_when_missing() {
    let dir = temp_dir("rebuild");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "ls")]),
        answer("one"),
    ]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.run_turn("first", &CancelToken::new()).unwrap();
    let before = s.snapshot();
    drop(s);
    std::fs::remove_file(dir.join("context.json")).unwrap();
    let s = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    assert_eq!(s.snapshot(), before);
}

#[test]
fn context_edit_keeps_the_journal_and_survives_restart() {
    let dir = temp_dir("edit");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "cat big.log")]),
        answer("the log is fine"),
        answer("ok"),
    ]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.run_turn("check the log", &CancelToken::new()).unwrap();
    s.run_turn("now the summary", &CancelToken::new()).unwrap();
    let snap = s.snapshot();
    let journal_before = s.history();

    let compressed = vec![
        user("earlier: the log was checked and is fine"),
        user("now the summary"),
        assistant("ok", vec![]),
    ];
    let revision = s
        .replace_history(snap.revision, compressed.clone())
        .unwrap();
    assert_eq!(revision, snap.revision + 1);
    assert_eq!(s.snapshot().messages, compressed);

    // The journal still holds every original message.
    let history = s.history();
    assert_eq!(&history[..journal_before.len()], &journal_before[..]);
    assert!(history.iter().any(|r| matches!(
        &r.event,
        Event::TurnStarted { input, .. } if input == "check the log"
    )));
    drop(s);

    let s = Session::open(&dir, provider, FakeExecutor::echo()).unwrap();
    assert_eq!(s.snapshot().messages, compressed);
    assert_eq!(s.snapshot().revision, revision);
    assert_eq!(s.history(), history);
}

#[test]
fn bad_context_edits_change_nothing() {
    let dir = temp_dir("bad-edit");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "ls")]),
        answer("one"),
        answer("two"),
    ]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.run_turn("first", &CancelToken::new()).unwrap();
    s.run_turn("second", &CancelToken::new()).unwrap();
    let snap = s.snapshot();
    let len = s.history().len();
    let keep_task = |mut head: Vec<Message>| {
        head.extend(snap.messages[4..].iter().cloned());
        head
    };

    // Stale revision.
    let err = s
        .replace_history(snap.revision - 1, snap.messages.clone())
        .unwrap_err();
    assert_eq!(
        err,
        RuntimeError::Context(ContextError::StaleRevision {
            expected: snap.revision - 1,
            actual: snap.revision
        })
    );
    // A call without its result.
    let orphan_call = keep_task(vec![user("first"), assistant("", vec![shell("c1", "ls")])]);
    assert!(matches!(
        s.replace_history(snap.revision, orphan_call),
        Err(RuntimeError::Context(ContextError::Invalid(_)))
    ));
    // A result without its call.
    let orphan_result = keep_task(vec![user("first"), result("c1", "x")]);
    assert!(matches!(
        s.replace_history(snap.revision, orphan_result),
        Err(RuntimeError::Context(ContextError::Invalid(_)))
    ));
    // The current task dropped.
    let no_task = vec![user("first"), assistant("one", vec![])];
    assert!(matches!(
        s.replace_history(snap.revision, no_task),
        Err(RuntimeError::Context(ContextError::Invalid(_)))
    ));
    // The current task changed.
    let changed = vec![user("second, but different"), assistant("two", vec![])];
    assert!(matches!(
        s.replace_history(snap.revision, changed),
        Err(RuntimeError::Context(ContextError::Invalid(_)))
    ));

    assert_eq!(s.snapshot(), snap);
    assert_eq!(s.history().len(), len);
}

#[test]
fn several_calls_run_in_order() {
    let dir = temp_dir("order");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![
            shell("a", "one"),
            shell("b", "two"),
            shell("c", "three"),
        ]),
        answer("done"),
    ]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(exec.commands(), vec!["one", "two", "three"]);
    let ids: Vec<_> = provider.requests()[1]
        .messages
        .iter()
        .filter_map(|m| match m {
            Message::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["a", "b", "c"]);
}

#[test]
fn nonzero_exit_is_reported_and_the_loop_goes_on() {
    let dir = temp_dir("exit");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("c1", "false")]),
        answer("it failed"),
    ]));
    let exec = FakeExecutor::new(|_| {
        let mut out = exited(2, "");
        out.stderr = "boom\n".into();
        Ok(out)
    });
    let s = session(&dir, &provider, exec);
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "it failed");
    assert_eq!(
        provider.requests()[1].messages[2],
        result("c1", "exit code: 2\nstderr:\nboom\n")
    );
}

#[test]
fn unknown_tools_and_bad_arguments_are_refused_without_running() {
    let dir = temp_dir("refused");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![
            ToolCall {
                id: "a".into(),
                name: "python".into(),
                arguments: json!({"code": "print(1)"}),
            },
            ToolCall {
                id: "b".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"cmd": "ls"}),
            },
            ToolCall {
                id: "c".into(),
                name: SHELL_TOOL.into(),
                arguments: json!({"command": "ls", "timeout_ms": -5}),
            },
            ToolCall {
                id: "d".into(),
                name: SHELL_TOOL.into(),
                arguments: json!("ls"),
            },
        ]),
        answer("ok"),
    ]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "ok");
    assert!(exec.commands().is_empty());
    let results: Vec<_> = provider.requests()[1].messages[2..].to_vec();
    assert_eq!(results.len(), 4);
    for message in &results {
        let Message::ToolResult { is_error, .. } = message else {
            panic!("expected a tool result")
        };
        assert!(is_error);
    }
    let Message::ToolResult { content, .. } = &results[0] else {
        unreachable!()
    };
    assert!(content.contains("unknown tool `python`"), "{content}");
    assert!(s
        .history()
        .iter()
        .all(|r| !matches!(r.event, Event::ToolStarted { .. })));
}

#[test]
fn timeout_is_capped_by_the_server() {
    let dir = temp_dir("cap");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![ToolCall {
            id: "c1".into(),
            name: SHELL_TOOL.into(),
            arguments: json!({"command": "ls", "timeout_ms": 999_999_999u64}),
        }]),
        answer("ok"),
    ]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.max_timeout_ms = 1_000;
    cfg.limits.default_timeout_ms = 500;
    let s = Session::create(&dir, cfg, provider, exec.clone()).unwrap();
    s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        exec.requests.lock().unwrap()[0].timeout,
        Duration::from_millis(1_000)
    );
}

#[test]
fn tool_call_limit_stops_before_the_next_call() {
    let dir = temp_dir("tool-limit");
    let provider = Arc::new(ScriptedProvider::new([calls(vec![
        shell("a", "one"),
        shell("b", "two"),
    ])]));
    let exec = FakeExecutor::echo();
    let mut cfg = config();
    cfg.limits.max_tool_calls = 1;
    let s = Session::create(&dir, cfg, provider.clone(), exec.clone()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::ToolCalls
        }
    );
    assert_eq!(exec.commands(), vec!["one"]);
    assert_eq!(provider.requests().len(), 1);
    // The skipped call is still answered, so the context stays valid.
    let snap = s.snapshot();
    validate_history(&snap.messages).unwrap();
    assert!(matches!(
        snap.messages.last().unwrap(),
        Message::ToolResult { call_id, content, is_error: true } if call_id == "b" && content.contains("limit")
    ));
}

#[test]
fn model_call_limit() {
    let dir = temp_dir("model-limit");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("a", "one")]),
        calls(vec![shell("b", "two")]),
        calls(vec![shell("c", "three")]),
    ]));
    let mut cfg = config();
    cfg.limits.max_model_calls = 2;
    let s = Session::create(&dir, cfg, provider.clone(), FakeExecutor::echo()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::ModelCalls
        }
    );
    assert_eq!(provider.requests().len(), 2);
    validate_history(&s.snapshot().messages).unwrap();
}

#[test]
fn token_budget() {
    let dir = temp_dir("tokens");
    let provider = Arc::new(ScriptedProvider::new([Step::Respond(ModelResponse {
        text: String::new(),
        tool_calls: vec![shell("a", "one")],
        usage: usage(80, 30),
        stop_reason: StopReason::ToolUse,
        provider_state: None,
    })]));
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
fn unknown_usage_stays_unknown() {
    let dir = temp_dir("usage");
    let unknown = ModelResponse {
        text: String::new(),
        tool_calls: vec![shell("a", "one")],
        usage: Usage::default(),
        stop_reason: StopReason::ToolUse,
        provider_state: None,
    };
    let provider = Arc::new(ScriptedProvider::new([
        Step::Respond(unknown),
        answer("done"),
    ]));
    let mut cfg = config();
    cfg.pricing = Some(Pricing {
        input_per_mtok: 3.0,
        output_per_mtok: 15.0,
        cache_read_per_mtok: 0.3,
        cache_write_per_mtok: 3.75,
    });
    let s = Session::create(&dir, cfg, provider.clone(), FakeExecutor::echo()).unwrap();
    let report = s.run_turn("go", &CancelToken::new()).unwrap();

    let first = &report.iterations[0];
    assert!(matches!(first.context_tokens, Measure::Estimate(n) if n > 0));
    assert_eq!(
        first.cost_usd,
        Some(Tally {
            known: 0.0,
            complete: false
        })
    );
    let second = &report.iterations[1];
    assert_eq!(second.context_tokens, Measure::Exact(10));
    let cost = second.cost_usd.unwrap();
    assert!(cost.complete);
    assert!((cost.known - (10.0 * 3.0 + 5.0 * 15.0) / 1e6).abs() < 1e-12);

    let telemetry = &provider.requests()[1].telemetry;
    assert_eq!(
        telemetry.turn_tokens,
        Tally {
            known: 0,
            complete: false
        }
    );
    assert!(!telemetry.turn_cost_usd.unwrap().complete);
    assert_eq!(telemetry.previous_input_tokens, Measure::Unknown);
    assert!(matches!(telemetry.context_tokens, Measure::Estimate(_)));
}

#[test]
fn provider_error_fails_the_turn_and_the_session_goes_on() {
    let dir = temp_dir("provider-error");
    let provider = Arc::new(ScriptedProvider::new([
        Step::Fail(ProviderError::new(
            ProviderErrorKind::Unavailable,
            "overloaded",
        )),
        answer("back"),
    ]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    let report = s.run_turn("first", &CancelToken::new()).unwrap();
    assert!(
        matches!(&report.outcome, TurnOutcome::Failed { error } if error.contains("overloaded"))
    );
    assert_eq!(s.snapshot().messages, vec![user("first")]);
    let report = s.run_turn("again", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "back");
}

#[test]
fn invalid_response_is_not_used() {
    let dir = temp_dir("invalid-response");
    let provider = Arc::new(ScriptedProvider::new([
        calls(vec![shell("a", "one")]),
        calls(vec![shell("a", "again")]),
    ]));
    let exec = FakeExecutor::echo();
    let s = session(&dir, &provider, exec.clone());
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert!(
        matches!(&report.outcome, TurnOutcome::Failed { error } if error.contains("not unique"))
    );
    assert_eq!(exec.commands(), vec!["one"]);
    assert_eq!(s.snapshot().messages.len(), 3);
    validate_history(&s.snapshot().messages).unwrap();
}

#[test]
fn cancel_during_the_model_call() {
    let dir = temp_dir("cancel-model");
    let provider = Arc::new(ScriptedProvider::new([Step::WaitForCancel]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        trigger.cancel();
    });
    let report = s.run_turn("go", &cancel).unwrap();
    assert_eq!(report.outcome, TurnOutcome::Cancelled);
    assert!(s.history().iter().any(|r| matches!(
        &r.event,
        Event::ProviderFailed { error, .. } if error.kind == ProviderErrorKind::Cancelled
    )));
}

#[test]
fn cancel_during_a_command_kills_it_and_skips_the_rest() {
    let dir = temp_dir("cancel-process");
    let work = temp_dir("cancel-process-work");
    let provider = Arc::new(ScriptedProvider::new([calls(vec![
        shell("a", &long_command(30)),
        shell("b", "echo second"),
    ])]));
    let s = session(&dir, &provider, Arc::new(ProcessExecutor::new(&work)));
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        trigger.cancel();
    });
    let started = std::time::Instant::now();
    let report = s.run_turn("go", &cancel).unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(report.outcome, TurnOutcome::Cancelled);
    assert_eq!(provider.requests().len(), 1);

    let snap = s.snapshot();
    validate_history(&snap.messages).unwrap();
    let results: Vec<_> = s
        .history()
        .into_iter()
        .filter_map(|r| match r.event {
            Event::ToolResult {
                call_id, outcome, ..
            } => Some((call_id, outcome)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 2);
    assert!(matches!(
        results[0],
        (ref id, ToolOutcome::Ran { status: ShellStatus::Cancelled, .. }) if id == "a"
    ));
    assert_eq!(results[1], ("b".to_string(), ToolOutcome::Skipped));
}

#[test]
fn competing_turn_is_refused() {
    let dir = temp_dir("competing");
    let (open_gate, gate) = mpsc::channel();
    let provider = Arc::new(ScriptedProvider::new([Step::WaitThenRespond(
        gate,
        final_response("first done"),
    )]));
    let s = Arc::new(session(&dir, &provider, FakeExecutor::echo()));
    let running = {
        let s = s.clone();
        std::thread::spawn(move || s.run_turn("first", &CancelToken::new()))
    };
    while provider.requests().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        s.run_turn("second", &CancelToken::new()).unwrap_err(),
        RuntimeError::TurnInProgress
    );
    let revision = s.snapshot().revision;
    assert_eq!(
        s.replace_history(revision, vec![user("first")])
            .unwrap_err(),
        RuntimeError::Context(ContextError::TurnInProgress)
    );
    open_gate.send(()).unwrap();
    let report = running.join().unwrap().unwrap();
    assert_eq!(completed(&report), "first done");
    // Free again once the turn is over.
    provider.push(answer("second done"));
    let report = s.run_turn("second", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "second done");
}

#[test]
fn sessions_are_independent() {
    let (dir_a, dir_b) = (temp_dir("indep-a"), temp_dir("indep-b"));
    let pa = Arc::new(ScriptedProvider::new([answer("a")]));
    let pb = Arc::new(ScriptedProvider::new([
        calls(vec![shell("x", "ls")]),
        answer("b"),
    ]));
    let a = session(&dir_a, &pa, FakeExecutor::echo());
    let b = session(&dir_b, &pb, FakeExecutor::echo());
    let (ra, rb) = std::thread::scope(|scope| {
        let ta = scope.spawn(|| a.run_turn("task a", &CancelToken::new()));
        let tb = scope.spawn(|| b.run_turn("task b", &CancelToken::new()));
        (ta.join().unwrap().unwrap(), tb.join().unwrap().unwrap())
    });
    assert_eq!(completed(&ra), "a");
    assert_eq!(completed(&rb), "b");
    assert_eq!(
        a.snapshot().messages,
        vec![user("task a"), assistant("a", vec![])]
    );
    assert_eq!(b.snapshot().messages.len(), 4);
    assert!(pb
        .requests()
        .iter()
        .all(|r| r.messages[0] == user("task b")));
    assert_eq!(a.history().len(), 4);
}

#[test]
fn storage_failure_is_an_error_not_a_silent_loss() {
    let dir = temp_dir("storage");
    let provider = Arc::new(ScriptedProvider::new([answer("never")]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    let before = s.snapshot();
    s.inject_fault(Fault::Append {
        event: "turn_started",
        mode: AppendFault::BeforeWrite,
    });

    assert!(matches!(
        s.run_turn("go", &CancelToken::new()),
        Err(RuntimeError::Storage(StoreError::NotWritten(_)))
    ));
    assert_eq!(s.snapshot(), before);
    assert!(s.history().is_empty());
    assert!(provider.requests().is_empty());
    // Nothing was written, so nothing needs recovery and the slot is free.
    assert_eq!(s.needs_recovery(), None);
    let report = s.run_turn("go", &CancelToken::new()).unwrap();
    assert_eq!(completed(&report), "never");
    assert_eq!(s.history()[0].seq, 1);
}

#[test]
fn interrupted_command_is_not_run_again_after_restart() {
    let dir = temp_dir("interrupted");
    let provider = Arc::new(ScriptedProvider::new([calls(vec![
        shell("a", "deploy"),
        shell("b", "notify"),
    ])]));
    // The process "dies" while the first command runs.
    let crashing = FakeExecutor::new(|_| panic!("process died"));
    let s = Arc::new(session(&dir, &provider, crashing));
    let s2 = s.clone();
    assert!(
        std::thread::spawn(move || s2.run_turn("ship it", &CancelToken::new()))
            .join()
            .is_err()
    );
    drop(s);

    // Half a line at the end, as a crash during a write leaves it.
    let journal = dir.join("journal.jsonl");
    let mut bytes = std::fs::read(&journal).unwrap();
    let whole = bytes.len();
    bytes.extend_from_slice(br#"{"seq":99,"at_ms":1,"ev"#);
    std::fs::write(&journal, &bytes).unwrap();

    let exec = FakeExecutor::echo();
    let provider = Arc::new(ScriptedProvider::new([answer("checked")]));
    let s = Session::open(&dir, provider.clone(), exec.clone()).unwrap();
    assert!(exec.commands().is_empty());

    let history = s.history();
    assert!(history.iter().any(|r| matches!(
        &r.event,
        Event::TurnFinished {
            turn: 1,
            outcome: TurnOutcome::Interrupted
        }
    )));
    let results: Vec<_> = history
        .iter()
        .filter_map(|r| match &r.event {
            Event::ToolResult {
                call_id, outcome, ..
            } => Some((call_id.as_str(), outcome.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        vec![("a", ToolOutcome::Unknown), ("b", ToolOutcome::Skipped)]
    );
    validate_history(&s.snapshot().messages).unwrap();
    assert!(std::fs::metadata(&journal).unwrap().len() as usize > whole);
    for (i, r) in history.iter().enumerate() {
        assert_eq!(r.seq, i as u64 + 1);
    }

    let report = s.run_turn("did it ship?", &CancelToken::new()).unwrap();
    assert_eq!(report.turn, 2);
    assert_eq!(completed(&report), "checked");
    let Message::ToolResult { content, .. } = &provider.requests()[0].messages[2] else {
        panic!("expected the interrupted result");
    };
    assert!(content.contains("effect is unknown"), "{content}");
    assert!(exec.commands().is_empty());
}

#[test]
fn corrupt_journal_is_refused() {
    let dir = temp_dir("corrupt");
    let provider = Arc::new(ScriptedProvider::new([answer("one")]));
    let s = session(&dir, &provider, FakeExecutor::echo());
    s.run_turn("go", &CancelToken::new()).unwrap();
    drop(s);
    let journal = dir.join("journal.jsonl");
    let text = std::fs::read_to_string(&journal).unwrap();
    std::fs::write(&journal, format!("garbage\n{text}")).unwrap();
    assert!(matches!(
        Session::open(&dir, provider, FakeExecutor::echo()),
        Err(RuntimeError::Storage(StoreError::Corrupt(_)))
    ));
}

#[test]
fn newer_schema_is_refused() {
    let dir = temp_dir("schema");
    let provider = Arc::new(ScriptedProvider::new([]));
    drop(session(&dir, &provider, FakeExecutor::echo()));
    let path = dir.join("session.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("\"schema\": 1", "\"schema\": 2")).unwrap();
    assert!(matches!(
        Session::open(&dir, provider, FakeExecutor::echo()),
        Err(RuntimeError::Storage(StoreError::UnsupportedSchema(2)))
    ));
}

#[test]
fn default_system_layer_names_the_tool_and_the_end() {
    let text = default_system_prompt(std::path::Path::new("/work"));
    assert!(text.contains("/work"));
    assert!(text.contains(SHELL_TOOL));
    assert!(text.contains("without calling a tool"));
}
