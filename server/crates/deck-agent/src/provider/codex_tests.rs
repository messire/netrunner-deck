//! Synthetic lines in the shape of the schema of `rust-v0.180.0`; no program is started.

use super::*;
use crate::guard;
use std::cell::RefCell;

const HELLO: &str = r#"{"id":1,"result":{"userAgent":"deck_server/0.180.0 (Linux) test","codexHome":"/slot","platformFamily":"unix","platformOs":"linux"}}"#;
const ACCOUNT: &str = r#"{"id":2,"result":{"account":{"type":"chatgpt","email":"two@example.com","planType":"plus","workspaceName":null},"userId":null,"requiresOpenaiAuth":true}}"#;
const MODELS: &str = r#"{"id":3,"result":{"data":[{"id":"gpt-x","model":"gpt-x","displayName":"GPT X","hidden":false,"inputModalities":["text","image"],"isDefault":true},{"id":"old","model":"old","displayName":"Old","hidden":true,"inputModalities":["text"],"isDefault":false}],"nextCursor":null}}"#;

fn thread(reviewer: &str, turns: Value) -> String {
    json!({ "id": 4, "result": { "thread": { "id": "th-1", "turns": turns }, "model": "gpt-x", "modelProvider": "openai",
        "cwd": "/work/sample", "approvalPolicy": "untrusted", "approvalsReviewer": reviewer,
        "sandbox": { "type": "workspaceWrite", "writableRoots": [], "networkAccess": false } } })
    .to_string()
}

fn start(session: Session) -> Start {
    Start {
        session,
        cwd: "/work/sample".into(),
        model: None,
        mode: None,
        home: Some("/slot".into()),
        program: None,
        prompt: Some("Be brief".into()),
        settings: None,
        bound: false,
        kit: None,
        args: vec![],
    }
}

fn new() -> Session {
    Session::New { id: "s-1".into() }
}

/// A session up to its open thread.
fn begun() -> Codex {
    let mut codex = Codex::default();
    codex.launch(&start(new())).unwrap();
    for line in [HELLO, ACCOUNT, MODELS, &thread("user", json!([]))] {
        codex.line(line);
    }
    codex
}

fn say(id: &str) -> Op {
    let row = json!({ "type": "user", "uuid": id, "message": { "role": "user", "content": "Run the tests" } });
    Op::Say {
        id: id.into(),
        row: row.to_string(),
    }
}

fn values(lines: &[String]) -> Vec<Value> {
    lines
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// A session in the turn `tu-1`, after the message `m-1`.
fn working() -> Codex {
    let mut codex = begun();
    codex.op(&say("m-1")).unwrap();
    codex.line(r#"{"id":5,"result":{"turn":{"id":"tu-1","status":"inProgress"}}}"#);
    codex
}

fn told(codex: &mut Codex, method: &str, mut params: Value) -> Step {
    params["threadId"] = json!("th-1");
    codex.line(&json!({ "method": method, "params": params }).to_string())
}

fn asks(codex: &mut Codex, method: &str, params: Value) -> Step {
    codex.line(&json!({ "id": 7, "method": method, "params": params }).to_string())
}

fn over(codex: &mut Codex, status: &str, error: Value) -> Value {
    let turn = json!({ "turn": { "id": "tu-1", "status": status, "error": error, "items": [] } });
    let rows = values(&told(codex, "turn/completed", turn).rows);
    let ends: Vec<&Value> = rows.iter().filter(|r| r["type"] == "result").collect();
    assert_eq!(ends.len(), 1);
    ends[0].clone()
}

fn deny() -> Answer {
    Answer::Deny { why: "no".into() }
}

fn answer(codex: &mut Codex, call: &str, answer: Answer) -> Step {
    let call = call.to_string();
    codex.op(&Op::Answer { call, answer }).unwrap()
}

#[test]
fn nothing_of_the_project_is_written_before_the_account_is_named() {
    let mut codex = Codex::default();
    let launch = codex.launch(&start(new())).unwrap();
    assert_eq!(launch.args, ["app-server"]);
    assert!(launch
        .env
        .contains(&("CODEX_HOME".into(), Some("/slot".into()))));
    assert!(launch.env.contains(&("OPENAI_API_KEY".into(), None)));
    assert_eq!(values(&launch.lines)[0]["method"], "initialize");
    let mut written = codex.op(&say("m-1")).unwrap().write;
    written.extend(codex.line(HELLO).write);
    written.extend(codex.line(ACCOUNT).write);
    let all = written.join("\n");
    assert!(
        !all.contains("Run the tests") && !all.contains("Be brief"),
        "{all}"
    );

    let named = codex.line(MODELS);
    let hello = &values(&named.rows)[0]["response"];
    assert_eq!(hello["request_id"], crate::INIT_REQUEST_ID);
    assert_eq!(hello["response"]["account"]["email"], "two@example.com");
    assert_eq!(hello["response"]["models"][0]["value"], "gpt-x");
    assert_eq!(hello["response"]["models"].as_array().unwrap().len(), 1);
    let open = &values(&named.write)[0];
    assert_eq!(open["method"], "thread/start");
    assert_eq!(open["params"]["approvalsReviewer"], "user");
    assert_eq!(open["params"]["approvalPolicy"], "untrusted");
    assert_eq!(open["params"]["developerInstructions"], "Be brief");

    let step = codex.line(&thread("user", json!([])));
    assert!(step.rows.is_empty(), "no turn goes on yet");
    let turn = &values(&step.write)[0];
    assert_eq!(turn["method"], "turn/start");
    assert_eq!(turn["params"]["clientUserMessageId"], "m-1");
    assert_eq!(turn["params"]["approvalsReviewer"], "user");
}

#[test]
fn a_turn_with_a_tool_gives_claudes_rows_and_one_result() {
    let mut codex = begun();
    codex.op(&say("m-1")).unwrap();
    codex.line(r#"{"id":5,"result":{"turn":{"id":"tu-1","status":"inProgress"}}}"#);
    let mut all = Step::default();
    for line in include_str!("../../fixtures/codex/turn.jsonl").lines() {
        let step = codex.line(line);
        for call in &step.calls {
            let done = answer(&mut codex, &call.id, Answer::Allow { input: None });
            assert_eq!(
                values(&done.write)[0],
                json!({ "id": 0, "result": { "decision": "accept" } })
            );
        }
        all.rows.extend(step.rows);
        all.calls.extend(step.calls);
    }
    assert_eq!(all.calls.len(), 1);
    assert_eq!(
        (all.calls[0].id.as_str(), all.calls[0].tool.as_str()),
        ("it-3", "Bash")
    );
    let rows = values(&all.rows);
    let has = |f: &dyn Fn(&Value) -> bool| rows.iter().filter(|r| f(r)).count();
    assert_eq!(
        has(&|r| r["message"]["content"][0]["type"] == "tool_use"),
        1
    );
    assert_eq!(has(&|r| r["message"]["content"][0]["is_error"] == false), 1);
    assert_eq!(has(&|r| r["event"]["delta"]["type"] == "text_delta"), 2);
    assert_eq!(
        has(&|r| r["message"]["content"][0]["text"] == "All green."),
        1
    );
    assert_eq!(
        has(&|r| r["isReplay"] == true),
        0,
        "echoed by the reply already"
    );
    let ends: Vec<&Value> = rows.iter().filter(|r| r["type"] == "result").collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(Outcome::of(ends[0]), Some(Outcome::Completed));
    assert_eq!(
        (&ends[0]["result"], &ends[0]["duration_ms"]),
        (&json!("All green."), &json!(4000))
    );
    // The meter of the host reads the same rows.
    let mut meter = crate::meter::Meter::default();
    rows.iter().for_each(|r| meter.observe(r));
    assert_eq!(
        (meter.context_used, meter.context_window),
        (Some(1000), Some(272_000))
    );
    assert_eq!(meter.five_hour_pct, Some(42.0));
    assert!(!meter.limit_hit);
}

#[test]
fn a_message_is_echoed_once_and_not_sent_twice_after_a_resume() {
    let mut codex = begun();
    codex.op(&say("m-1")).unwrap();
    let echo = codex.line(r#"{"id":5,"result":{"turn":{"id":"tu-1","status":"inProgress"}}}"#);
    let echo = values(&echo.rows);
    assert_eq!(echo.len(), 2);
    assert_eq!(
        (&echo[0]["subtype"], &echo[0][NATIVE]),
        (&json!("init"), &json!("th-1"))
    );
    assert_eq!(echo[1]["isReplay"], true);
    // Again with the next turn, not with a message in between.
    let inits = |step: &Step| step.rows.iter().filter(|r| r.contains("\"init\"")).count();
    codex.op(&say("m-2")).unwrap();
    let step = codex.line(r#"{"id":6,"result":{"turnId":"tu-1"}}"#);
    assert_eq!((step.rows.len(), inits(&step)), (1, 0));
    over(&mut codex, "completed", Value::Null);
    codex.op(&say("m-3")).unwrap();
    let step = codex.line(r#"{"id":7,"result":{"turn":{"id":"tu-2","status":"inProgress"}}}"#);
    assert_eq!(inits(&step), 1);
    let again =
        json!({ "item": { "type": "userMessage", "id": "i", "clientId": "m-1", "content": [] } });
    assert!(told(&mut codex, "item/started", again).rows.is_empty());

    let mut codex = Codex::default();
    let (id, native) = ("s-1".to_string(), "th-1".to_string());
    codex
        .launch(&start(Session::Resume { id, native }))
        .unwrap();
    codex.line(HELLO);
    codex.line(ACCOUNT);
    let open = &values(&codex.line(MODELS).write)[0];
    assert_eq!(
        (&open["method"], &open["params"]["threadId"]),
        (&json!("thread/resume"), &json!("th-1"))
    );
    codex.op(&say("m-1")).unwrap();
    let had = json!([{ "itemsView": "full", "items": [{ "type": "userMessage", "id": "i", "clientId": "m-1" }] }]);
    let step = codex.line(&thread("user", had));
    assert!(step.write.is_empty());
    let rows = values(&step.rows);
    assert_eq!(
        (&rows[0]["uuid"], &rows[1]["command_uuid"]),
        (&json!("m-1"), &json!("m-1"))
    );
    assert_eq!(
        values(&codex.op(&say("m-2")).unwrap().write)[0]["method"],
        "turn/start"
    );
}

#[test]
fn another_reviewer_or_policy_gets_no_message() {
    for (reviewer, policy) in [
        ("auto_review", "untrusted"),
        ("guardian_subagent", "untrusted"),
        ("user", "never"),
    ] {
        let mut codex = Codex::default();
        codex.launch(&start(new())).unwrap();
        codex.line(HELLO);
        codex.line(ACCOUNT);
        codex.line(MODELS);
        codex.op(&say("m-1")).unwrap();
        let reply = thread(reviewer, json!([])).replace("untrusted", policy);
        let step = codex.line(&reply);
        assert!(step.write.is_empty(), "{reviewer} {policy}");
        let end = values(&step.rows).pop().unwrap();
        assert_eq!(Outcome::of(&end), Some(Outcome::Failed));
        assert_eq!(
            codex.op(&say("m-2")).unwrap_err().code,
            RefusalCode::Protocol
        );
    }
    // Neither does one that changes its mind.
    let mut codex = working();
    let step = told(&mut codex, "item/autoApprovalReview/started", json!({}));
    assert_eq!(values(&step.write)[0]["method"], "turn/interrupt");
    assert!(codex.op(&say("m-2")).is_err());
    let turn = json!({ "turn": { "id": "tu-1", "status": "interrupted", "error": null } });
    assert!(
        told(&mut codex, "turn/completed", turn).rows.is_empty(),
        "one result a turn"
    );
}

#[test]
fn a_refused_call_is_declined_and_named_in_the_result() {
    let mut codex = working();
    let command = "/bin/bash -lc 'gh pr merge 12'";
    let step = asks(
        &mut codex,
        "item/commandExecution/requestApproval",
        json!({ "kind": "command", "itemId": "i-1", "command": command, "cwd": "/work/sample" }),
    );
    let call = &step.calls[0];
    let verdict = guard::check(&guard::Config::default(), &call.tool, &call.input, false);
    assert!(
        verdict.action.is_some(),
        "ICE sees through the shell around it"
    );
    let done = answer(&mut codex, "i-1", deny());
    assert_eq!(values(&done.write)[0]["result"]["decision"], "decline");
    let end = over(&mut codex, "completed", Value::Null);
    assert_eq!(Outcome::of(&end), Some(Outcome::Completed));
    assert_eq!(end[REFUSED_TOOLS], json!(["Bash"]));
}

#[test]
fn every_file_of_a_change_is_asked_about_and_one_refusal_refuses_all() {
    let item = json!({ "type": "fileChange", "id": "i-1", "status": "inProgress", "changes": [
        { "path": "a.rs", "kind": { "type": "update", "move_path": "/home/x/.ssh/id" }, "diff": "@@" },
        { "path": "/work/sample/b.rs", "kind": { "type": "add" }, "diff": "+" } ] });
    let mut codex = working();
    told(&mut codex, "item/started", json!({ "item": item }));
    let step = asks(
        &mut codex,
        "item/fileChange/requestApproval",
        json!({ "itemId": "i-1", "grantRoot": null }),
    );
    let paths: Vec<String> = step
        .calls
        .iter()
        .map(|c| c.input["file_path"].as_str().unwrap().replace('\\', "/"))
        .collect();
    assert_eq!(step.calls.len(), 3);
    assert!(
        paths[0].ends_with("/work/sample/a.rs") && paths[1].ends_with("/.ssh/id"),
        "{paths:?}"
    );
    assert!(answer(&mut codex, "i-1#0", Answer::Allow { input: None })
        .write
        .is_empty());
    let done = answer(&mut codex, "i-1#1", deny());
    assert_eq!(values(&done.write)[0]["result"]["decision"], "decline");
    assert_eq!(values(&done.rows)[0]["request_id"], "i-1#2");
    // A folder for the session is a question of its own.
    let root = json!({ "itemId": "i-9", "grantRoot": "/other" });
    assert_eq!(
        asks(&mut codex, "item/fileChange/requestApproval", root).calls[0].tool,
        "other__file_change"
    );
}

#[test]
fn what_is_no_plain_command_is_asked_by_a_name_ice_does_not_know() {
    let mut codex = working();
    let mut tool = |kind: Value, network: Value| {
        let params = json!({ "kind": kind, "itemId": "i", "command": "y", "networkApprovalContext": network });
        asks(&mut codex, "item/commandExecution/requestApproval", params).calls[0]
            .tool
            .clone()
    };
    assert_eq!(tool(Value::Null, Value::Null), "Bash");
    assert_eq!(tool(json!("stdin"), Value::Null), "other__stdin");
    assert_eq!(
        tool(json!("command"), json!({ "host": "example.com" })),
        "other__network"
    );
    assert_eq!(
        shell(r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command ls"#),
        "PowerShell"
    );
    let unknown = asks(&mut codex, "attestation/generate", json!({}));
    assert_eq!(values(&unknown.write)[0]["error"]["code"], -32601);
}

#[test]
fn a_changed_command_is_not_taken_for_the_one_that_was_asked() {
    let mut codex = working();
    let params = json!({ "itemId": "i-1", "command": "make" });
    asks(&mut codex, "item/commandExecution/requestApproval", params);
    let input = Some(json!({ "command": "make test" }));
    let done = answer(&mut codex, "i-1", Answer::Allow { input });
    assert_eq!(values(&done.write)[0]["result"]["decision"], "decline");
}

#[test]
fn an_mcp_tool_and_a_question_are_answered_in_their_own_form() {
    let mut codex = working();
    let item = json!({ "type": "mcpToolCall", "id": "i-1", "server": "notes", "tool": "write", "arguments": { "a": 1 }, "status": "inProgress" });
    told(&mut codex, "item/started", json!({ "item": item }));
    let ask = json!({ "serverName": "notes", "mode": "form", "message": "ok?", "_meta": { "codex_approval_kind": "mcp_tool_call" } });
    let step = asks(&mut codex, "mcpServer/elicitation/request", ask);
    assert_eq!(
        (step.calls[0].tool.as_str(), &step.calls[0].input),
        ("mcp__notes__write", &json!({ "a": 1 }))
    );
    let done = answer(&mut codex, "i-1", Answer::Allow { input: None });
    assert_eq!(values(&done.write)[0]["result"]["action"], "accept");
    let form = asks(
        &mut codex,
        "mcpServer/elicitation/request",
        json!({ "serverName": "notes", "_meta": null }),
    );
    assert_eq!(values(&form.write)[0]["result"]["action"], "decline");

    let question = |secret| {
        json!({ "itemId": "q", "questions": [
        { "id": "one", "header": "H", "question": "Which?", "isSecret": secret, "options": [{ "label": "A", "description": "" }] }] })
    };
    let step = asks(&mut codex, "item/tool/requestUserInput", question(false));
    assert_eq!(step.calls[0].tool, guard::QUESTION);
    let mut input = step.calls[0].input.clone();
    input["answers"] = json!({ "Which?": "A" });
    let done = answer(&mut codex, "q", Answer::Allow { input: Some(input) });
    assert_eq!(
        values(&done.write)[0]["result"],
        json!({ "answers": { "one": { "answers": ["A"] } } })
    );
    let secret = asks(&mut codex, "item/tool/requestUserInput", question(true));
    assert!(secret.calls.is_empty() && secret.write.len() == 1);
}

#[test]
fn an_interrupt_waits_for_the_turns_name_and_withdraws_what_was_asked() {
    let mut codex = begun();
    codex.op(&say("m-1")).unwrap();
    let stop = Op::Interrupt { id: "r-1".into() };
    assert!(codex.op(&stop).unwrap().write.is_empty());
    let step = codex.line(r#"{"id":5,"result":{"turn":{"id":"tu-1"}}}"#);
    let written = &values(&step.write)[0];
    assert_eq!(
        (&written["method"], &written["params"]["turnId"]),
        (&json!("turn/interrupt"), &json!("tu-1"))
    );
    asks(
        &mut codex,
        "item/commandExecution/requestApproval",
        json!({ "itemId": "i-1", "command": "make" }),
    );
    let turn = json!({ "turn": { "id": "tu-1", "status": "interrupted", "error": null } });
    let rows = values(&told(&mut codex, "turn/completed", turn).rows);
    assert_eq!(
        rows[0],
        json!({ "type": "control_cancel_request", "request_id": "i-1" })
    );
    assert_eq!(Outcome::of(&rows[1]), Some(Outcome::Interrupted));
}

#[test]
fn a_message_in_a_turn_is_steered_or_waits_for_the_next() {
    let mut codex = working();
    let steer = &values(&codex.op(&say("m-2")).unwrap().write)[0];
    assert_eq!(
        (&steer["method"], &steer["params"]["expectedTurnId"]),
        (&json!("turn/steer"), &json!("tu-1"))
    );
    let refused = codex.line(r#"{"id":6,"error":{"code":-32600,"message":"not steerable"}}"#);
    assert_eq!(refused, Step::default());
    let turn = json!({ "turn": { "id": "tu-1", "status": "completed", "error": null } });
    let next = &values(&told(&mut codex, "turn/completed", turn).write)[0];
    assert_eq!(
        (&next["method"], &next["params"]["clientUserMessageId"]),
        (&json!("turn/start"), &json!("m-2"))
    );
}

#[test]
fn faults_have_names_and_only_two_are_tried_again() {
    let http = |code: Value| json!({ "responseStreamDisconnected": { "httpStatusCode": code } });
    let cases = [
        (json!("usageLimitExceeded"), Outcome::Limit, false),
        (json!("unauthorized"), Outcome::Auth, false),
        (json!("modelNotFound"), Outcome::Failed, false),
        (json!("contextWindowExceeded"), Outcome::Failed, false),
        (json!("serverOverloaded"), Outcome::Failed, true),
        (http(Value::Null), Outcome::Failed, true),
        (http(json!(401)), Outcome::Auth, false),
        (http(json!(503)), Outcome::Failed, true),
    ];
    for (info, outcome, again) in cases {
        let mut codex = working();
        let error = json!({ "message": "it failed", "codexErrorInfo": info });
        let end = over(&mut codex, "failed", error);
        assert_eq!(Outcome::of(&end), Some(outcome), "{info}");
        let fault: Option<Fault> = serde_json::from_value(end[FAULT].clone()).ok();
        assert_eq!(fault.is_some_and(|f| f.retries()), again, "{info}");
        assert_eq!(
            crate::meter::api_failure(&end),
            again,
            "today's retry: {info}"
        );
    }
}

#[test]
fn a_limit_names_its_reset_and_a_broken_stream_leaves_the_turn_lost() {
    let mut codex = working();
    let full = json!({ "rateLimits": { "primary": { "usedPercent": 100, "windowDurationMins": 300, "resetsAt": 1798567200u64 },
        "secondary": { "usedPercent": 61, "windowDurationMins": 10080, "resetsAt": 1798819200u64 }, "rateLimitReachedType": "rate_limit_reached" } });
    let rows = values(&told(&mut codex, "account/rateLimits/updated", full).rows);
    assert_eq!(rows[0]["rate_limit_info"]["status"], "rejected");
    assert_eq!(rows[1]["rate_limit_info"]["status"], "allowed");
    let end = over(
        &mut codex,
        "failed",
        json!({ "message": "used up", "codexErrorInfo": "usageLimitExceeded" }),
    );
    assert_eq!(
        end[FAULT],
        json!({ "fault": "limit", "until_ms": 1798567200000u64 })
    );

    let mut codex = working();
    assert_eq!(codex.line(r#"{"method":"item/comp"#), Step::default());
    let end = values(&codex.ended(None).rows).pop().unwrap();
    assert_eq!(Outcome::of(&end), Some(Outcome::Lost));
    assert_eq!(codex.ended(None), Step::default());
}

#[test]
fn no_start_without_a_slot_under_a_class_with_a_key_or_an_untried_version() {
    let mut codex = Codex::default();
    let refused = |codex: &mut Codex, change: &dyn Fn(&mut Start)| {
        let mut s = start(new());
        change(&mut s);
        codex.launch(&s).unwrap_err().code
    };
    assert_eq!(refused(&mut codex, &|s| s.home = None), RefusalCode::Login);
    assert_eq!(
        refused(&mut codex, &|s| s.bound = true),
        RefusalCode::Policy
    );
    let key = r#"{"id":2,"result":{"account":{"type":"apiKey"},"requiresOpenaiAuth":true}}"#;
    let none = r#"{"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}"#;
    for (reply, code) in [(key, RefusalCode::Billing), (none, RefusalCode::Login)] {
        codex.launch(&start(new())).unwrap();
        codex.line(HELLO);
        codex.op(&say("m-1")).unwrap();
        let step = codex.line(reply);
        assert!(step.write.is_empty());
        let end = values(&step.rows).pop().unwrap();
        assert_eq!(Outcome::of(&end), Some(Outcome::Auth));
        assert_eq!(codex.op(&say("m-2")).unwrap_err().code, code);
    }
    for version in ["0.99.0", "1.0.0"] {
        codex.launch(&start(new())).unwrap();
        assert!(codex
            .line(&HELLO.replace("0.180.0", version))
            .write
            .is_empty());
        assert_eq!(
            codex.op(&say("m-1")).unwrap_err().code,
            RefusalCode::Version
        );
    }
}

#[test]
fn a_helpers_thread_does_not_end_the_turn_but_its_calls_are_asked() {
    let mut codex = working();
    let line = json!({ "method": "turn/completed", "params": { "threadId": "th-2", "turn": { "id": "x", "status": "completed" } } });
    assert_eq!(codex.line(&line.to_string()), Step::default());
    let params = json!({ "threadId": "th-2", "itemId": "i-1", "command": "make" });
    assert_eq!(
        asks(&mut codex, "item/commandExecution/requestApproval", params)
            .calls
            .len(),
        1
    );
}

fn probe(version: &str, replies: &[&str]) -> (Probe, usize) {
    let runs = RefCell::new(0);
    let run = |ask: &Ask| {
        *runs.borrow_mut() += 1;
        let out = if ask.args == ["--version"] {
            version.to_string()
        } else {
            replies.join("\n")
        };
        assert!(!ask
            .lines
            .iter()
            .any(|l| l.contains("turn/") || l.contains("thread/")));
        Ok(super::super::Ran {
            out,
            ..Default::default()
        })
    };
    let env = ProbeEnv {
        program: "codex".into(),
        home: Some("/slot".into()),
        now_ms: 5,
        run: &run,
    };
    let probe = Codex::default().probe(&env);
    let runs = *runs.borrow();
    (probe, runs)
}

#[test]
fn a_probe_tells_account_models_billing_and_limits() {
    let limits = |credits: Value| {
        json!({ "id": 4, "result": { "rateLimits": { "primary": { "usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1798567200u64 },
            "credits": credits, "planType": "plus" } } }).to_string()
    };
    let with = |credits| {
        probe(
            "codex-cli 0.180.0",
            &[HELLO, ACCOUNT, MODELS, &limits(credits)],
        )
        .0
    };
    let p = with(json!({ "hasCredits": false, "unlimited": false }));
    assert_eq!(
        (p.signed_in, p.billing, p.limit),
        (Able::Yes, Billing::Confirmed, Limit::HasRoom)
    );
    assert_eq!(
        (p.login.as_deref(), p.models.len()),
        (Some("two@example.com"), 1)
    );
    assert!(p.models[0].images && p.models[0].usual);
    assert_eq!(
        with(json!({ "hasCredits": true, "unlimited": false })).billing,
        Billing::Refused
    );
    let p = with(Value::Null);
    assert!(p.billing == Billing::Unknown && !p.billing.automation());

    // No answer about the limits: not known, which is not used up.
    let p = probe("codex-cli 0.180.0", &[HELLO, ACCOUNT, MODELS]).0;
    assert_eq!((p.limit, p.billing), (Limit::NotKnown, Billing::Unknown));
    let (p, runs) = probe("0.1.2505172129", &[]);
    assert!(matches!(p.support, Able::No { .. }) && p.installed && runs == 1);
}

#[test]
fn a_turn_that_is_over_before_the_answer_to_its_start() {
    let mut codex = begun();
    codex.op(&say("m-1")).unwrap();
    let done = |id: &str| json!({ "turn": { "id": id, "status": "completed", "error": null, "items": [] } });
    let step = told(&mut codex, "turn/completed", done("tu-1"));
    let rows = values(&step.rows);
    assert_eq!(rows.len(), 3);
    assert_eq!(
        (&rows[0]["subtype"], &rows[1]["uuid"], &rows[2]["type"]),
        (&json!("init"), &json!("m-1"), &json!("result"))
    );
    // The next one begins; what comes late is not taken for it.
    codex.op(&say("m-2")).unwrap();
    let late = codex.line(r#"{"id":5,"result":{"turn":{"id":"tu-1","status":"completed"}}}"#);
    assert_eq!(late, Step::default());
    assert_eq!(
        told(&mut codex, "turn/completed", done("tu-1")),
        Step::default()
    );
    let stop = Op::Interrupt { id: "i".into() };
    assert!(
        codex.op(&stop).unwrap().write.is_empty(),
        "it has no name yet"
    );
    let step = codex.line(r#"{"id":6,"result":{"turn":{"id":"tu-2","status":"inProgress"}}}"#);
    let wrote = &values(&step.write)[0];
    assert_eq!(
        (&wrote["method"], &wrote["params"]["turnId"]),
        (&json!("turn/interrupt"), &json!("tu-2"))
    );
    assert_eq!(values(&step.rows)[1]["uuid"], "m-2");
    // A message in between that the finished turn took: no turn follows for it.
    codex.op(&say("m-3")).unwrap();
    told(&mut codex, "turn/completed", done("tu-2"));
    let step = codex.line(r#"{"id":8,"result":{"turnId":"tu-2"}}"#);
    let rows = values(&step.rows);
    assert_eq!(
        (&rows[0]["uuid"], &rows[1]["state"]),
        (&json!("m-3"), &json!("completed"))
    );
}

#[test]
fn another_provider_behind_codex_gets_no_message() {
    let mut codex = Codex::default();
    codex.launch(&start(new())).unwrap();
    for line in [HELLO, ACCOUNT, MODELS] {
        codex.line(line);
    }
    codex.line(&thread("user", json!([])).replace("\"openai\"", "\"mine\""));
    assert_eq!(
        codex.op(&say("m-1")).unwrap_err().code,
        RefusalCode::Billing
    );
}

#[test]
fn a_message_is_looked_for_in_older_turns_and_not_sent_in_doubt() {
    let resumed = || {
        let mut codex = Codex::default();
        let (id, native) = ("s-1".to_string(), "th-1".to_string());
        codex
            .launch(&start(Session::Resume { id, native }))
            .unwrap();
        for line in [HELLO, ACCOUNT, MODELS] {
            codex.line(line);
        }
        codex.op(&say("m-1")).unwrap();
        let mut reply: Value = serde_json::from_str(&thread("user", json!([]))).unwrap();
        reply["result"]["turnsBackwardsCursor"] = json!("c-1");
        let step = codex.line(&reply.to_string());
        let wrote = values(&step.write);
        assert_eq!(wrote.len(), 1);
        assert_eq!(
            (&wrote[0]["method"], &wrote[0]["params"]["cursor"]),
            (&json!("thread/turns/list"), &json!("c-1"))
        );
        codex
    };
    let page = |id: u64, client: &str, next: Value| {
        let item = json!({ "type": "userMessage", "id": "i", "clientId": client });
        json!({ "id": id, "result": { "data": [{ "id": "t", "itemsView": "full", "items": [item] }], "nextCursor": next } }).to_string()
    };
    // On the second page.
    let mut codex = resumed();
    let step = codex.line(&page(5, "m-0", json!("c-2")));
    assert_eq!(values(&step.write)[0]["params"]["cursor"], "c-2");
    let step = codex.line(&page(6, "m-1", Value::Null));
    assert!(step.write.is_empty());
    assert_eq!(values(&step.rows)[1]["command_uuid"], "m-1");
    // On none: it is new.
    let step = resumed().line(&page(5, "m-0", Value::Null));
    assert_eq!(values(&step.write)[0]["method"], "turn/start");
    // Nobody can say.
    let mut codex = resumed();
    let step = codex.line(r#"{"id":5,"error":{"code":-32600,"message":"no"}}"#);
    assert!(step.write.is_empty());
    let rows = values(&step.rows);
    assert_eq!(rows.len(), 1, "no echo");
    assert_eq!(Outcome::of(&rows[0]), Some(Outcome::Lost));
    assert!(codex.op(&say("m-1")).is_err());
    assert_eq!(codex.op(&say("m-2")).unwrap().write.len(), 1);
}

#[test]
fn limits_that_were_not_told_are_no_news() {
    let run = |ask: &Ask| {
        let out = match ask.args[0].as_str() {
            "--version" => "codex-cli 0.180.0".to_string(),
            _ => [
                HELLO,
                ACCOUNT,
                MODELS,
                r#"{"id":4,"error":{"code":1,"message":"no"}}"#,
            ]
            .join("\n"),
        };
        Ok(crate::provider::Ran {
            code: Some(0),
            out,
            err: String::new(),
        })
    };
    let (probe, limits) = look(&ProbeEnv {
        program: "codex".into(),
        home: Some("/slot".into()),
        now_ms: 5,
        run: &run,
    });
    assert_eq!((probe.signed_in, limits), (Able::Yes, None));
}

/// As `claude` tells them: what the program spent since it started.
#[test]
fn the_totals_of_a_result_are_those_of_the_program() {
    let mut codex = begun();
    let mut turn = |id: &str| {
        let wrote = values(&codex.op(&say(id)).unwrap().write);
        let begins = json!({ "id": wrote[0]["id"], "result": { "turn": { "id": id, "status": "inProgress" } } });
        codex.line(&begins.to_string());
        let used = json!({ "last": { "inputTokens": 100, "cachedInputTokens": 60, "outputTokens": 7 },
            "modelContextWindow": 1000 });
        let used = json!({ "turnId": id, "tokenUsage": used });
        told(&mut codex, "thread/tokenUsage/updated", used);
        let end =
            json!({ "turn": { "id": id, "status": "completed", "error": null, "items": [] } });
        let end = values(&told(&mut codex, "turn/completed", end).rows).pop();
        let all = end.unwrap()["modelUsage"].clone();
        let one = all.as_object().unwrap().values().next().unwrap().clone();
        (one["inputTokens"].clone(), one["outputTokens"].clone())
    };
    assert_eq!(turn("tu-1"), (json!(40), json!(7)));
    assert_eq!(turn("tu-2"), (json!(80), json!(14)));
}

#[test]
fn turns_that_are_not_told_whole_are_read_from_the_newest() {
    let mut codex = Codex::default();
    let (id, native) = ("s-1".to_string(), "th-1".to_string());
    let again = start(Session::Resume { id, native });
    codex.launch(&again).unwrap();
    for line in [HELLO, ACCOUNT, MODELS] {
        codex.line(line);
    }
    codex.op(&say("m-1")).unwrap();
    let turns = json!([{ "id": "t", "itemsView": "full", "items": [] }, { "id": "u", "itemsView": "summary", "items": [] }]);
    let step = codex.line(&thread("user", turns));
    let wrote = values(&step.write);
    assert_eq!(wrote.len(), 1);
    assert_eq!(wrote[0]["method"], "thread/turns/list");
    assert!(wrote[0]["params"]["cursor"].is_null());
    // Asked for whole and not given so: nobody knows.
    let page = json!({ "id": 5, "result": { "data": [{ "id": "u", "itemsView": "summary", "items": [] }], "nextCursor": null } });
    let step = codex.line(&page.to_string());
    assert!(step.write.is_empty());
    let end = values(&step.rows).pop().unwrap();
    assert_eq!(Outcome::of(&end), Some(Outcome::Lost));
}

#[test]
fn a_result_ends_the_approvals_of_its_item() {
    let mut codex = working();
    let params = json!({ "itemId": "i-1", "approvalId": "a-1", "command": "git push" });
    let step = asks(&mut codex, "item/commandExecution/requestApproval", params);
    let call = &step.calls[0].id;
    assert_eq!(call, "i-1:a-1");
    assert!(ends("i-1", call) && ends("i-1", "i-1"));
    assert!(ends("i-2#0", "i-2#0") && ends("i-2#0", "i-2#root") && ends("i-2#0", "i-2:a#root"));
    assert!(!ends("i-2#0", "i-2#1") && !ends("i-1", "i-10") && !ends("i-1", "i-10:a-1"));
}
