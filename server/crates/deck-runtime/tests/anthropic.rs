//! The Claude API adapter against a local stand-in server: exact requests,
//! streaming, tool calls, usage, reopen, and every failure the loop must
//! survive without running anything it should not.

mod common;

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::stand_in::*;
use common::*;
use deck_runtime::*;
use serde_json::{json, Value};

/// Records what streamed in.
#[derive(Default)]
struct Recorder {
    text: Mutex<String>,
    calls: Mutex<Vec<String>>,
    /// Fires once when this text fragment streams in.
    gate: Mutex<Option<(String, mpsc::Sender<()>)>>,
}

impl StreamObserver for Recorder {
    fn on_stream(&self, event: StreamEvent<'_>) {
        match event {
            StreamEvent::Text(t) => {
                self.text.lock().unwrap().push_str(t);
                let mut gate = self.gate.lock().unwrap();
                if gate.as_ref().is_some_and(|(want, _)| want == t) {
                    let (_, tx) = gate.take().unwrap();
                    let _ = tx.send(());
                }
            }
            StreamEvent::ToolCall { id, name } => {
                self.calls.lock().unwrap().push(format!("{id}:{name}"))
            }
        }
    }
}

fn session_with(
    dir: &std::path::Path,
    provider: AnthropicProvider,
    executor: Arc<FakeExecutor>,
    limits: Limits,
) -> Session {
    let mut config = config();
    config.limits = limits;
    Session::create(dir, config, Arc::new(provider), executor).unwrap()
}

fn simple(server: &StandIn, name: &str) -> (Session, Arc<FakeExecutor>, std::path::PathBuf) {
    let dir = temp_dir(name);
    let executor = FakeExecutor::echo();
    let session = session_with(
        &dir,
        provider_for(&server.url()),
        executor.clone(),
        Limits::default(),
    );
    (session, executor, dir)
}

fn failed(report: &TurnReport) -> String {
    match &report.outcome {
        TurnOutcome::Failed { error } => error.clone(),
        other => panic!("expected a failed turn, got {other:?}"),
    }
}

/// The request body without its one telemetry block, which must be the
/// last block of the last message.
fn without_telemetry(body: &Value) -> Value {
    let mut body = body.clone();
    let mut found = 0;
    let messages = body["messages"].as_array_mut().unwrap();
    let last = messages.len() - 1;
    for (i, m) in messages.iter_mut().enumerate() {
        let blocks = m["content"].as_array_mut().unwrap();
        let before = blocks.len();
        blocks.retain(|b| {
            !b["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("<runtime_telemetry>"))
        });
        if blocks.len() != before {
            assert_eq!(i, last, "telemetry only in the last message");
            found += before - blocks.len();
        }
    }
    assert_eq!(found, 1, "exactly one telemetry block per request");
    body
}

fn telemetry_of(body: &Value) -> Value {
    let last = body["messages"].as_array().unwrap().last().unwrap();
    let text = last["content"].as_array().unwrap().last().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    let inner = text
        .strip_prefix("<runtime_telemetry>")
        .unwrap()
        .split("</runtime_telemetry>")
        .next()
        .unwrap();
    serde_json::from_str(inner).unwrap()
}

fn kinds(session: &Session) -> Vec<String> {
    session
        .history()
        .iter()
        .map(|r| {
            serde_json::to_value(&r.event).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn no_key_anywhere(dir: &std::path::Path, also: &str) {
    assert!(
        !dir_text(dir).contains(TEST_KEY),
        "the key reached the session files"
    );
    assert!(!also.contains(TEST_KEY), "the key reached an error: {also}");
}

#[test]
fn a_streamed_tool_call_runs_and_the_conversation_continues_after_reopen() {
    let first = message_start(start_usage(50))
        + &thinking_block(0, "sig-1")
        + &text_block(1, &["Проверю ", "файлы…"])
        + &tool_block(
            2,
            "toolu_1",
            "shell",
            &["{\"comm", "and\": \"echo", " привет\"}"],
        )
        + &message_end("tool_use", 40);
    let second = message_start(start_usage(80))
        + &text_block(0, &["Готово: ", "привет"])
        + &message_end("end_turn", 12);
    let third =
        message_start(start_usage(90)) + &text_block(0, &["second"]) + &message_end("end_turn", 3);
    let fourth =
        message_start(start_usage(95)) + &text_block(0, &["third"]) + &message_end("end_turn", 3);
    let server = StandIn::start(vec![
        sse_reply(&first, 5),
        sse_reply(&second, 3),
        sse_reply(&third, 0),
        sse_reply(&fourth, 0),
    ]);
    let dir = temp_dir("anthropic-full");
    let executor = FakeExecutor::echo();
    let session = session_with(
        &dir,
        provider_for(&server.url()),
        executor.clone(),
        Limits::default(),
    );
    let recorder = Recorder::default();
    let report = session
        .run_turn_observed("list files", &CancelToken::new(), &recorder)
        .unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::Completed {
            text: "Готово: привет".into(),
            stop_reason: StopReason::EndTurn
        }
    );
    assert_eq!(executor.commands(), vec!["echo привет".to_string()]);
    assert_eq!(
        *recorder.text.lock().unwrap(),
        "Проверю файлы…Готово: привет"
    );
    assert_eq!(
        *recorder.calls.lock().unwrap(),
        vec!["toolu_1:shell".to_string()]
    );
    assert_eq!(
        report.iterations[0].usage,
        Usage {
            input_tokens: Some(50),
            output_tokens: Some(40),
            cache_read_tokens: Some(100),
            cache_write_tokens: Some(7),
        }
    );

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let head = &requests[0];
    assert!(head.head.starts_with("POST /v1/messages "));
    assert_eq!(head.header("x-api-key").as_deref(), Some(TEST_KEY));
    assert_eq!(
        head.header("anthropic-version").as_deref(),
        Some("2026-10-21")
    );
    assert_eq!(head.header("accept").as_deref(), Some("text/event-stream"));

    let body = without_telemetry(&requests[0].body);
    let tools = body["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "shell");
    assert!(tools[0]["input_schema"]["properties"]["command"].is_object());
    assert_eq!(
        tools[0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>(),
        vec!["description", "input_schema", "name"]
    );
    let mut rest = body.clone();
    rest.as_object_mut().unwrap().remove("tools");
    assert_eq!(
        rest,
        json!({
            "model": "claude-test-model",
            "max_tokens": 1024,
            "stream": true,
            "system": "test system layer",
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": "list files", "cache_control": {"type": "ephemeral"}}
            ]}],
        })
    );
    assert_eq!(telemetry_of(&requests[0].body)["model_calls"], 0);

    let body = without_telemetry(&requests[1].body);
    let assistant = json!({"role": "assistant", "content": [
        {"type": "thinking", "thinking": "", "signature": "sig-1"},
        {"type": "text", "text": "Проверю файлы…"},
        {"type": "tool_use", "id": "toolu_1", "name": "shell", "input": {"command": "echo привет"}},
    ]});
    assert_eq!(
        body["messages"],
        json!([
            {"role": "user", "content": [{"type": "text", "text": "list files"}]},
            assistant,
            {"role": "user", "content": [{
                "type": "tool_result", "tool_use_id": "toolu_1",
                "content": "exit code: 0\nstdout:\nran echo привет\n", "is_error": false,
                "cache_control": {"type": "ephemeral"},
            }]},
        ])
    );
    assert_eq!(telemetry_of(&requests[1].body)["model_calls"], 1);

    // A second turn, then a reopen with a new provider: the signed blocks
    // of the first answer go back unchanged.
    session.run_turn("second q", &CancelToken::new()).unwrap();
    drop(session);
    let session = Session::open(
        &dir,
        Arc::new(provider_for(&server.url())),
        executor.clone(),
    )
    .unwrap();
    let report = session.run_turn("third q", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::Completed {
            text: "third".into(),
            stop_reason: StopReason::EndTurn
        }
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    let body = without_telemetry(&requests[3].body);
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 7);
    assert_eq!(messages[1], assistant);
    assert_eq!(
        messages[3],
        json!({"role": "assistant", "content": [{"type": "text", "text": "Готово: привет"}]})
    );
    assert_eq!(
        messages[6],
        json!({"role": "user", "content": [
            {"type": "text", "text": "third q", "cache_control": {"type": "ephemeral"}}
        ]})
    );
    assert_eq!(executor.commands().len(), 1, "nothing ran twice");
    no_key_anywhere(&dir, "");
}

#[test]
fn text_reaches_the_observer_before_the_response_ends() {
    let (tx, rx) = mpsc::channel();
    let head = message_start(start_usage(5))
        + &event(json!({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "text", "text": ""}}))
        + &event(json!({"type": "content_block_delta", "index": 0,
                        "delta": {"type": "text_delta", "text": "first"}}));
    let tail = event(json!({"type": "content_block_delta", "index": 0,
                            "delta": {"type": "text_delta", "text": " second"}}))
        + &event(json!({"type": "content_block_stop", "index": 0}))
        + &message_end("end_turn", 2);
    // The server holds the rest back until the observer saw "first".
    let server = StandIn::start(vec![vec![
        Part::Bytes(SSE_HEAD.as_bytes().to_vec()),
        Part::Bytes(head.into_bytes()),
        Part::Wait(rx),
        Part::Bytes(tail.into_bytes()),
    ]]);
    let (session, _, _) = simple(&server, "anthropic-early");
    let recorder = Recorder {
        gate: Mutex::new(Some(("first".into(), tx))),
        ..Default::default()
    };
    let report = session
        .run_turn_observed("hi", &CancelToken::new(), &recorder)
        .unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::Completed {
            text: "first second".into(),
            stop_reason: StopReason::EndTurn
        }
    );
}

#[test]
fn several_calls_keep_their_order_and_errors_reach_the_model() {
    let first = message_start(start_usage(10))
        + &tool_block(0, "toolu_a", "shell", &["{\"command\": \"one\"}"])
        + &tool_block(1, "toolu_b", "bogus", &["{}"])
        + &tool_block(2, "toolu_c", "shell", &["{\"command\":", " \"two\"}"])
        + &message_end("tool_use", 9);
    let second =
        message_start(start_usage(20)) + &text_block(0, &["done"]) + &message_end("end_turn", 1);
    let server = StandIn::start(vec![sse_reply(&first, 0), sse_reply(&second, 0)]);
    let (session, executor, _) = simple(&server, "anthropic-several");
    let report = session.run_turn("go", &CancelToken::new()).unwrap();
    assert!(matches!(report.outcome, TurnOutcome::Completed { .. }));
    assert_eq!(
        executor.commands(),
        vec!["one".to_string(), "two".to_string()]
    );
    let body = without_telemetry(&server.requests()[1].body);
    let results = body["messages"][2]["content"].as_array().unwrap();
    let ids: Vec<_> = results.iter().map(|b| b["tool_use_id"].clone()).collect();
    assert_eq!(
        ids,
        vec![json!("toolu_a"), json!("toolu_b"), json!("toolu_c")]
    );
    let errors: Vec<_> = results.iter().map(|b| b["is_error"].clone()).collect();
    assert_eq!(errors, vec![json!(false), json!(true), json!(false)]);
}

#[test]
fn cumulative_usage_is_not_counted_twice_and_missing_figures_stay_unknown() {
    let body = message_start(json!({"input_tokens": 30, "output_tokens": 1}))
        + &text_block(0, &["ok"])
        + &event(
            json!({"type": "message_delta", "delta": {"stop_reason": null},
                        "usage": {"output_tokens": 5}}),
        )
        + &message_end("end_turn", 15);
    let server = StandIn::start(vec![sse_reply(&body, 0)]);
    let (session, _, _) = simple(&server, "anthropic-usage");
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    assert_eq!(
        report.iterations[0].usage,
        Usage {
            input_tokens: Some(30),
            output_tokens: Some(15),
            cache_read_tokens: None,
            cache_write_tokens: None,
        }
    );
}

#[test]
fn an_error_after_usage_keeps_the_known_part_and_marks_the_rest_unknown() {
    let body = message_start(start_usage(50))
        + &text_block(0, &["partial"])
        + &event(
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
        );
    let server = StandIn::start(vec![sse_reply(&body, 0)]);
    let (session, executor, dir) = simple(&server, "anthropic-error-usage");
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    let error = failed(&report);
    assert!(
        error.contains("Server") && error.contains("overloaded_error"),
        "{error}"
    );
    assert!(error.contains("may have been processed"), "{error}");
    assert_eq!(
        report.iterations[0].usage,
        Usage {
            input_tokens: Some(50),
            output_tokens: None,
            cache_read_tokens: Some(100),
            cache_write_tokens: Some(7),
        }
    );
    assert!(executor.commands().is_empty());
    let kinds = kinds(&session);
    assert!(kinds.contains(&"provider_failed".to_string()), "{kinds:?}");
    assert!(!kinds.contains(&"model_responded".to_string()));
    drop(session);
    Session::open(&dir, Arc::new(provider_for(&server.url())), executor).unwrap();
}

#[test]
fn http_errors_map_to_their_kind_without_a_retry_or_a_leaked_key() {
    let echo_key = format!("invalid x-api-key: {TEST_KEY}");
    let cases: Vec<(Reply, &str, bool)> = vec![
        (
            status_reply(
                "401 Unauthorized",
                "",
                &api_error("authentication_error", &echo_key),
            ),
            "Auth",
            false,
        ),
        (
            status_reply("403 Forbidden", "", &api_error("permission_error", "no")),
            "Auth",
            false,
        ),
        (
            status_reply(
                "429 Too Many Requests",
                "retry-after: 7\r\n",
                &api_error("rate_limit_error", "slow down"),
            ),
            "RateLimited",
            false,
        ),
        (
            status_reply(
                "500 Internal Server Error",
                "",
                &api_error("api_error", "boom"),
            ),
            "Server",
            true,
        ),
        (
            status_reply(
                "529 Overloaded",
                "",
                &api_error("overloaded_error", "Overloaded"),
            ),
            "Server",
            true,
        ),
        (
            status_reply(
                "400 Bad Request",
                "",
                &api_error("invalid_request_error", "bad field"),
            ),
            "Invalid",
            false,
        ),
    ];
    for (reply, kind, uncertain) in cases {
        let server = StandIn::start(vec![reply]);
        let (session, executor, dir) = simple(&server, "anthropic-http");
        let report = session.run_turn("hi", &CancelToken::new()).unwrap();
        let error = failed(&report);
        assert!(error.contains(kind), "{kind}: {error}");
        assert_eq!(
            error.contains("may have been processed"),
            uncertain,
            "{error}"
        );
        assert!(error.contains("req_test"), "{error}");
        assert_eq!(server.requests().len(), 1, "{kind}: no hidden retry");
        assert!(executor.commands().is_empty());
        if kind == "RateLimited" {
            assert!(error.contains("retry after 7"), "{error}");
        }
        no_key_anywhere(&dir, &error);
    }
}

#[test]
fn an_unreachable_endpoint_fails_fast_and_is_known_unsent() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let server_url = format!("http://127.0.0.1:{port}/v1/messages");
    let dir = temp_dir("anthropic-unreachable");
    let session = session_with(
        &dir,
        provider_for(&server_url),
        FakeExecutor::echo(),
        Limits::default(),
    );
    let started = Instant::now();
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    let error = failed(&report);
    assert!(error.contains("Unavailable"), "{error}");
    assert!(!error.contains("may have been processed"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_cut_stream_runs_nothing() {
    let body = message_start(start_usage(10))
        + &tool_block(0, "toolu_1", "shell", &["{\"command\": \"rm -rf x\"}"]);
    // No message_delta, no message_stop: the connection just closes.
    let server = StandIn::start(vec![sse_reply(&body, 0)]);
    let (session, executor, _) = simple(&server, "anthropic-cut");
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    let error = failed(&report);
    assert!(
        error.contains("InvalidResponse") && error.contains("message_stop"),
        "{error}"
    );
    assert!(executor.commands().is_empty());
    assert_eq!(server.requests().len(), 1);
    assert!(!kinds(&session).contains(&"tool_started".to_string()));
}

#[test]
fn a_stalled_stream_times_out() {
    let body = message_start(start_usage(10));
    let server = StandIn::start(vec![vec![
        Part::Bytes(SSE_HEAD.as_bytes().to_vec()),
        Part::Bytes(body.into_bytes()),
        Part::Hang,
    ]]);
    let dir = temp_dir("anthropic-idle");
    let mut config = test_config(&server.url());
    config.idle_timeout_ms = 400;
    let provider = AnthropicProvider::new(config, ApiKey::new(TEST_KEY).unwrap()).unwrap();
    let session = session_with(&dir, provider, FakeExecutor::echo(), Limits::default());
    let started = Instant::now();
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    let error = failed(&report);
    assert!(
        error.contains("Timeout") && error.contains("400 ms"),
        "{error}"
    );
    assert!(started.elapsed() < Duration::from_secs(4));
    wait_for(|| server.client_closed.load(Ordering::SeqCst));
}

fn wait_for(cond: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < until, "condition not reached");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn cancel_after(cancel: &CancelToken, ms: u64) {
    let cancel = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        cancel.cancel();
    });
}

#[test]
fn cancel_while_waiting_for_the_response_closes_the_connection() {
    let server = StandIn::start(vec![vec![Part::Hang]]);
    let (session, executor, _) = simple(&server, "anthropic-cancel-head");
    let cancel = CancelToken::new();
    cancel_after(&cancel, 300);
    let started = Instant::now();
    let report = session.run_turn("hi", &cancel).unwrap();
    assert_eq!(report.outcome, TurnOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(3));
    wait_for(|| server.client_closed.load(Ordering::SeqCst));
    assert!(executor.commands().is_empty());
    assert_eq!(
        server.connections.load(Ordering::SeqCst),
        1,
        "no second request"
    );
}

#[test]
fn cancel_during_a_hanging_stream_keeps_the_known_usage() {
    let body = message_start(start_usage(60))
        + &event(json!({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "text", "text": ""}}))
        + &event(json!({"type": "content_block_delta", "index": 0,
                        "delta": {"type": "text_delta", "text": "partial"}}));
    let server = StandIn::start(vec![vec![
        Part::Bytes(SSE_HEAD.as_bytes().to_vec()),
        Part::Bytes(body.into_bytes()),
        Part::Hang,
    ]]);
    let (session, executor, _) = simple(&server, "anthropic-cancel-stream");
    let cancel = CancelToken::new();
    cancel_after(&cancel, 300);
    let report = session.run_turn("hi", &cancel).unwrap();
    assert_eq!(report.outcome, TurnOutcome::Cancelled);
    assert_eq!(report.iterations.len(), 1);
    assert_eq!(report.iterations[0].usage.input_tokens, Some(60));
    assert_eq!(report.iterations[0].usage.output_tokens, None);
    wait_for(|| server.client_closed.load(Ordering::SeqCst));
    assert!(executor.commands().is_empty());
}

#[test]
fn broken_tool_calls_are_refused_and_nothing_runs() {
    let bodies = [
        // Cut-off JSON.
        tool_block(0, "toolu_1", "shell", &["{\"command\": \"echo"]),
        // Not an object.
        tool_block(0, "toolu_1", "shell", &["[1]"]),
        // A repeated id.
        tool_block(0, "toolu_1", "shell", &["{\"command\": \"a\"}"])
            + &tool_block(1, "toolu_1", "shell", &["{\"command\": \"b\"}"]),
        // No id.
        tool_block(0, "", "shell", &["{\"command\": \"a\"}"]),
        // A block that never started.
        event(json!({"type": "content_block_delta", "index": 0,
                     "delta": {"type": "input_json_delta", "partial_json": "{}"}})),
        // An unknown block type.
        event(json!({"type": "content_block_start", "index": 0,
                     "content_block": {"type": "server_tool_use", "id": "x", "name": "y"}}))
            + &event(json!({"type": "content_block_stop", "index": 0})),
    ];
    for body in bodies {
        let body = message_start(start_usage(10)) + &body + &message_end("tool_use", 5);
        let server = StandIn::start(vec![sse_reply(&body, 0)]);
        let (session, executor, dir) = simple(&server, "anthropic-broken");
        let report = session.run_turn("hi", &CancelToken::new()).unwrap();
        let error = failed(&report);
        assert!(error.contains("InvalidResponse"), "{error}");
        assert!(executor.commands().is_empty());
        assert_eq!(server.requests().len(), 1);
        let kinds = kinds(&session);
        assert!(!kinds.contains(&"tool_started".to_string()));
        assert!(!kinds.contains(&"model_responded".to_string()));
        drop(session);
        Session::open(&dir, Arc::new(provider_for(&server.url())), executor).unwrap();
    }
}

#[test]
fn stop_reasons_map_to_the_runtime_outcomes() {
    let cases: Vec<(&str, TurnOutcome)> = vec![
        (
            "max_tokens",
            TurnOutcome::BudgetExhausted {
                limit: Limit::OutputTokens,
            },
        ),
        (
            "model_context_window_exceeded",
            TurnOutcome::BudgetExhausted {
                limit: Limit::ContextWindow,
            },
        ),
        (
            "refusal",
            TurnOutcome::Failed {
                error: "invalid model response: unsupported stop reason `refusal`".into(),
            },
        ),
    ];
    for (reason, outcome) in cases {
        let body = message_start(start_usage(10))
            + &tool_block(0, "toolu_1", "shell", &["{\"command\": \"x\"}"])
            + &message_end(reason, 5);
        let server = StandIn::start(vec![sse_reply(&body, 0)]);
        let (session, executor, _) = simple(&server, "anthropic-stop");
        let report = session.run_turn("hi", &CancelToken::new()).unwrap();
        assert_eq!(report.outcome, outcome, "{reason}");
        assert!(executor.commands().is_empty(), "{reason}");
        assert!(kinds(&session).contains(&"response_rejected".to_string()));
        assert_eq!(server.requests().len(), 1);
    }
}

#[test]
fn the_context_window_is_checked_before_and_after_sending() {
    // Too big to send: nothing goes out.
    let server = StandIn::start(vec![]);
    let dir = temp_dir("anthropic-window");
    let mut config = test_config(&server.url());
    config.context_window = 50;
    let provider = AnthropicProvider::new(config, ApiKey::new(TEST_KEY).unwrap()).unwrap();
    let session = session_with(&dir, provider, FakeExecutor::echo(), Limits::default());
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::ContextWindow
        }
    );
    assert_eq!(server.connections.load(Ordering::SeqCst), 0);

    // The API says the prompt is too long.
    let server = StandIn::start(vec![status_reply(
        "400 Bad Request",
        "",
        &api_error(
            "invalid_request_error",
            "prompt is too long: 300000 tokens > 200000 maximum",
        ),
    )]);
    let (session, _, _) = simple(&server, "anthropic-window-api");
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::ContextWindow
        }
    );
}

#[test]
fn the_token_budget_caps_the_output_and_stops_an_unaffordable_request() {
    let body =
        message_start(start_usage(10)) + &text_block(0, &["ok"]) + &message_end("end_turn", 2);
    let server = StandIn::start(vec![sse_reply(&body, 0)]);
    let dir = temp_dir("anthropic-budget");
    let limits = Limits {
        max_turn_tokens: Some(1200),
        ..Limits::default()
    };
    let session = session_with(
        &dir,
        provider_for(&server.url()),
        FakeExecutor::echo(),
        limits,
    );
    session.run_turn("hi", &CancelToken::new()).unwrap();
    let max_tokens = server.requests()[0].body["max_tokens"].as_u64().unwrap();
    assert!(max_tokens > 0 && max_tokens < 1024, "{max_tokens}");

    let server = StandIn::start(vec![]);
    let dir = temp_dir("anthropic-budget-small");
    let limits = Limits {
        max_turn_tokens: Some(20),
        ..Limits::default()
    };
    let session = session_with(
        &dir,
        provider_for(&server.url()),
        FakeExecutor::echo(),
        limits,
    );
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    assert_eq!(
        report.outcome,
        TurnOutcome::BudgetExhausted {
            limit: Limit::Tokens
        }
    );
    assert_eq!(server.connections.load(Ordering::SeqCst), 0);
}

#[test]
fn a_redirect_is_not_followed_and_the_key_stays_home() {
    let elsewhere = StandIn::start(vec![]);
    let server = StandIn::start(vec![status_reply(
        "307 Temporary Redirect",
        &format!("location: {}\r\n", elsewhere.url()),
        "",
    )]);
    let (session, executor, dir) = simple(&server, "anthropic-redirect");
    let report = session.run_turn("hi", &CancelToken::new()).unwrap();
    let error = failed(&report);
    assert!(error.contains("redirect"), "{error}");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(elsewhere.connections.load(Ordering::SeqCst), 0);
    assert!(executor.commands().is_empty());
    no_key_anywhere(&dir, &error);
}

#[test]
fn endpoints_and_keys_are_checked() {
    let key = || ApiKey::new(TEST_KEY).unwrap();
    let with = |url: &str, loopback: bool| {
        let mut c = AnthropicConfig::new("claude-test-model", 1024, 200_000);
        c.endpoint = url.into();
        c.allow_loopback_http = loopback;
        AnthropicProvider::new(c, key())
    };
    assert!(with("https://api.anthropic.com/v1/messages", false).is_ok());
    assert!(with("http://127.0.0.1:9/v1/messages", true).is_ok());
    assert!(with("http://[::1]:9/v1/messages", true).is_ok());
    assert!(with("http://127.0.0.1:9/v1/messages", false).is_err());
    assert!(with("http://example.com/v1/messages", true).is_err());
    assert!(with("https://user:pw@example.com/v1/messages", false).is_err());
    assert!(with("ftp://example.com", false).is_err());
    assert!(!format!("{:?}", key()).contains(TEST_KEY));
    assert!(ApiKey::new("bad\nkey").is_err());
    let mut c = AnthropicConfig::new("claude-test-model", 0, 200_000);
    assert!(c.validate().is_err());
    c.max_output_tokens = 10;
    c.effort = Some("extreme".into());
    assert!(c.validate().is_err());
}
