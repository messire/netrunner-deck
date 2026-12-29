//! Synthetic lines in the shape of ACP 1; no program is started.

use super::*;
use crate::provider::{OUTCOME, REFUSED_TOOLS as REFUSED};
use std::cell::RefCell;

const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"antigravity","version":"1.6.5"},"agentCapabilities":{"loadSession":true},"authMethods":[{"id":"oauth-personal","name":"Google"}]}}"#;
const TURN: &str = include_str!("../../fixtures/gemini/turn.jsonl");

fn session(mode: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "g-1", "configOptions": [
        { "id": "model", "name": "Model", "type": "select", "currentValue": "gemini-9-pro", "options": [
            { "value": "gemini-9-pro", "name": "Gemini 9 Pro" }, { "value": "gemini-9-flash", "name": "Gemini 9 Flash" }] },
        { "id": "mode", "name": "Mode", "type": "select", "currentValue": mode, "options": [] }] } })
    .to_string()
}

fn start(session: Session) -> Start {
    Start {
        session,
        cwd: "/work/sample".into(),
        model: None,
        mode: None,
        home: None,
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

fn say(id: &str) -> Op {
    let row = json!({ "type": "user", "uuid": id, "message": { "role": "user", "content": "Run the tests" } });
    Op::Say {
        id: id.into(),
        row: row.to_string(),
    }
}

fn values(lines: &[String]) -> Vec<Value> {
    let one = |l: &String| serde_json::from_str(l).unwrap();
    lines.iter().map(one).collect()
}

fn working() -> Gemini {
    let mut g = Gemini::default();
    g.launch(&start(new())).unwrap();
    g.line(HELLO);
    g.line(&session("default"));
    g.op(&say("m-1")).unwrap();
    g
}

fn update(g: &mut Gemini, update: Value) -> Step {
    let params = json!({ "sessionId": "g-1", "update": update });
    g.line(&json!({ "jsonrpc": "2.0", "method": "session/update", "params": params }).to_string())
}

fn asks(g: &mut Gemini, call: Value) -> Step {
    let params = json!({ "sessionId": "g-1", "toolCall": call, "options": [
        { "optionId": "always", "name": "Always", "kind": "allow_always" },
        { "optionId": "once", "name": "Once", "kind": "allow_once" },
        { "optionId": "no", "name": "No", "kind": "reject_once" }] });
    let line = json!({ "jsonrpc": "2.0", "id": 70, "method": "session/request_permission", "params": params });
    g.line(&line.to_string())
}

/// The answer to the prompt, and the one `result` it makes.
fn over(g: &mut Gemini, reply: Value) -> Value {
    let mut line = json!({ "jsonrpc": "2.0", "id": 3 });
    for (key, value) in reply.as_object().unwrap() {
        line[key] = value.clone();
    }
    result(&g.line(&line.to_string()))
}

fn result(step: &Step) -> Value {
    let rows = values(&step.rows);
    let mut ends = rows.into_iter().filter(|r| r["type"] == "result");
    let end = ends.next().expect("the turn ends");
    assert!(ends.next().is_none(), "once");
    end
}

fn ended() -> Value {
    json!({ "result": { "stopReason": "end_turn" } })
}

fn answer(g: &mut Gemini, call: &str, answer: Answer) -> Step {
    let call = call.to_string();
    g.op(&Op::Answer { call, answer }).unwrap()
}

#[test]
fn a_turn_with_a_tool_becomes_claudes_rows() {
    let mut g = Gemini::default();
    let launch = g.launch(&start(new())).unwrap();
    assert_eq!(launch.args, ["acp", "--process-per-session"]);
    assert!(KEYS
        .iter()
        .all(|k| launch.env.contains(&(k.to_string(), None))));
    assert_eq!(launch.lines.len(), 1);
    // A message before the session is there waits; no turn goes on yet.
    assert!(g.op(&say("m-1")).unwrap().write.is_empty());
    let (mut rows, mut wrote, mut calls) = (vec![], vec![], vec![]);
    for line in TURN.lines() {
        let mut step = g.line(line);
        if let Some(call) = step.calls.first() {
            let id = call.id.clone();
            step.write
                .extend(answer(&mut g, &id, Answer::Allow { input: None }).write);
        }
        rows.extend(values(&step.rows));
        wrote.extend(values(&step.write));
        calls.extend(step.calls);
    }
    let methods: Vec<&str> = wrote.iter().filter_map(|w| w["method"].as_str()).collect();
    assert_eq!(methods, ["session/new", "session/prompt"]);
    assert_eq!(wrote[1]["params"]["prompt"][0]["text"], "Be brief");
    assert_eq!(wrote[1]["params"]["prompt"][1]["text"], "Run the tests");
    // Allowed this once, though it offered more.
    assert_eq!(
        wrote[2]["result"]["outcome"],
        json!({ "outcome": "selected", "optionId": "once" })
    );
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].tool.as_str(), &calls[0].input),
        ("Bash", &json!({ "command": "cargo test" }))
    );

    let of = |kind: &str| {
        rows.iter()
            .filter(|r| r["type"] == kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(of("system").len(), 1);
    assert_eq!(rows[1]["subtype"], "init", "after the hello, with the echo");
    assert_eq!(rows[2]["isReplay"], true);
    assert_eq!(of("system")[0]["native"], "g-1");
    assert_eq!(of("system")[0]["model"], "gemini-9-pro");
    let said: Vec<&Value> = of("assistant")
        .iter()
        .map(|r| &r["message"]["content"][0])
        .collect();
    let kinds: Vec<&str> = said.iter().filter_map(|b| b["type"].as_str()).collect();
    assert_eq!(kinds, ["thinking", "text", "tool_use", "text"]);
    assert_eq!(said[1]["text"], "I run them.");
    let users = of("user");
    assert_eq!(
        (&users[0]["uuid"], &users[0]["isReplay"]),
        (&json!("m-1"), &json!(true))
    );
    let back = &users[1]["message"]["content"][0];
    assert_eq!(
        (&back["content"], &back["is_error"]),
        (&json!("3 passed"), &json!(false))
    );
    let end = of("result");
    assert_eq!(end.len(), 1);
    assert_eq!(
        (&end[0][OUTCOME], &end[0]["result"]),
        (&json!("completed"), &json!("All pass."))
    );
}

#[test]
fn a_refused_tool_stands_in_a_turn_that_ends_well() {
    let mut g = working();
    let call = json!({ "toolCallId": "c", "title": "x", "kind": "execute", "status": "pending", "rawInput": { "command": "git push" } });
    assert_eq!(asks(&mut g, call).calls[0].tool, "Bash");
    let step = answer(&mut g, "c", Answer::Deny { why: "no".into() });
    assert_eq!(
        values(&step.write)[0]["result"]["outcome"]["optionId"],
        "no"
    );
    // The program calls it done: it was not.
    let done =
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed" });
    let row = values(&update(&mut g, done).rows).remove(0);
    assert_eq!(row["message"]["content"][0]["is_error"], true);
    let end = over(&mut g, ended());
    assert_eq!(
        (&end[OUTCOME], &end[REFUSED]),
        (&json!("completed"), &json!(["Bash"]))
    );
}

#[test]
fn every_file_is_asked_about_and_what_is_not_known_is_a_question() {
    let mut g = working();
    let call = json!({ "toolCallId": "c", "title": "x", "kind": "edit",
        "content": [{ "type": "diff", "path": "a.rs", "oldText": "", "newText": "A" }],
        "locations": [{ "path": "a.rs" }, { "path": "/etc/b" }] });
    let calls = asks(&mut g, call).calls;
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|c| c.tool == "Write"));
    assert!(calls.iter().any(|c| c.input["content"] == "A"));
    assert!(answer(&mut g, &calls[0].id, Answer::Allow { input: None })
        .write
        .is_empty());
    // Changed by the user: it cannot be made to do that.
    let input = Some(json!({ "file_path": "other" }));
    let step = answer(&mut g, &calls[1].id, Answer::Allow { input });
    assert_eq!(
        values(&step.write)[0]["result"]["outcome"]["optionId"],
        "no"
    );

    for call in [
        json!({ "toolCallId": "d", "title": "x", "kind": "execute" }),
        json!({ "toolCallId": "e", "title": "x", "kind": "edit" }),
        json!({ "toolCallId": "f", "title": "x", "kind": "fetch", "rawInput": { "url": "https://example.com" } }),
    ] {
        assert!(asks(&mut g, call).calls[0].tool.starts_with("other__"));
    }
    let mcp = json!({ "toolCallId": "g", "title": "x", "name": "mcp__docs__find", "rawInput": {} });
    assert_eq!(asks(&mut g, mcp).calls[0].tool, "mcp__docs__find");
}

#[test]
fn a_login_that_is_over_and_a_quota_that_is_used_up() {
    let mut g = Gemini::default();
    g.launch(&start(new())).unwrap();
    g.op(&say("m-1")).unwrap();
    g.line(HELLO);
    let auth = json!({ "code": -32000, "message": "Authentication required" });
    let end = result(&g.line(&json!({ "jsonrpc": "2.0", "id": 2, "error": auth }).to_string()));
    assert_eq!(end[OUTCOME], "auth");
    assert_eq!(g.op(&say("m-2")).unwrap_err().code, RefusalCode::Login);

    // In the middle of the work.
    let end = over(&mut working(), json!({ "error": auth }));
    assert_eq!(end[OUTCOME], "auth");
    let quota =
        json!({ "code": -32603, "message": "x", "data": { "status": "RESOURCE_EXHAUSTED" } });
    let end = over(&mut working(), json!({ "error": quota }));
    assert_eq!(
        (&end[OUTCOME], &end["api_error_status"]),
        (&json!("limit"), &json!(429))
    );
}

#[test]
fn a_stream_that_breaks_is_lost_and_a_message_nobody_took_is_not_echoed() {
    let mut g = working();
    update(
        &mut g,
        json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "title": "x", "kind": "execute", "status": "in_progress", "rawInput": { "command": "ls" } }),
    );
    assert_eq!(
        g.line(r#"{"jsonrpc":"2.0","method":"session/upd"#),
        Step::default()
    );
    let step = g.ended(Some(1));
    assert_eq!(result(&step)[OUTCOME], "lost");
    // The call that was going on is shown as over.
    assert!(step.rows.iter().any(|r| r.contains("tool_result")));
    assert_eq!(g.ended(Some(1)), Step::default());

    let step = working().ended(None);
    assert_eq!(result(&step)[OUTCOME], "lost");
    assert!(!step.rows.iter().any(|r| r.contains("isReplay")));
}

#[test]
fn an_interrupt_answers_what_waits() {
    let mut g = working();
    asks(
        &mut g,
        json!({ "toolCallId": "c", "title": "x", "kind": "execute", "rawInput": { "command": "ls" } }),
    );
    let step = g.op(&Op::Interrupt { id: "i".into() }).unwrap();
    let wrote = values(&step.write);
    assert_eq!(wrote[0]["method"], "session/cancel");
    assert_eq!(wrote[1]["result"]["outcome"]["outcome"], "cancelled");
    assert!(step
        .rows
        .iter()
        .any(|r| r.contains("control_cancel_request")));
    // The next message waits for the end.
    assert!(g.op(&say("m-2")).unwrap().write.is_empty());
    let line = r#"{"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}"#;
    let step = g.line(line);
    assert_eq!(result(&step)[OUTCOME], "interrupted");
    assert_eq!(values(&step.write)[0]["method"], "session/prompt");
}

#[test]
fn no_work_under_a_class_and_no_mode_that_does_not_ask() {
    let bound = Start {
        bound: true,
        ..start(new())
    };
    let no = Gemini::default().launch(&bound).unwrap_err();
    assert_eq!(no.code, RefusalCode::Policy);

    // The user's settings begin in `auto`: put back before the first message.
    let mut g = Gemini::default();
    g.launch(&start(new())).unwrap();
    g.op(&say("m-1")).unwrap();
    g.line(HELLO);
    let step = g.line(&session("auto"));
    let wrote = values(&step.write);
    assert_eq!(wrote.len(), 1);
    assert_eq!(
        wrote[0]["params"],
        json!({ "sessionId": "g-1", "configId": "mode", "value": "default" })
    );
    let set = |mode: &str| session(mode).replace("\"id\":2", "\"id\":3");
    let stays = g.line(&set("auto"));
    assert!(stays.write.is_empty());
    assert_eq!(result(&stays)[OUTCOME], "failed");
    assert_eq!(g.op(&say("m-2")).unwrap_err().code, RefusalCode::Protocol);
}

#[test]
fn a_session_goes_on_with_a_model_no_build_knows() {
    let mut g = Gemini::default();
    let native = "g-1".to_string();
    let again = Start {
        model: Some("gemini-10-new".into()),
        ..start(Session::Resume {
            id: "s-1".into(),
            native,
        })
    };
    g.launch(&again).unwrap();
    let step = g.line(HELLO);
    let wrote = values(&step.write);
    assert_eq!(
        (&wrote[0]["method"], &wrote[0]["params"]["sessionId"]),
        (&json!("session/resume"), &json!("g-1"))
    );
    // (The reply to it names no session.)
    let step = g.line(r#"{"jsonrpc":"2.0","id":2,"result":{"configOptions":[{"id":"mode","currentValue":"default"}]}}"#);
    let set = values(&step.write);
    assert_eq!(set[0]["params"]["value"], "gemini-10-new");
    // What is told outside a turn is the history.
    assert_eq!(
        update(
            &mut g,
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "text": "old" } })
        ),
        Step::default()
    );
    assert!(g.op(&say("m-9")).unwrap().write.is_empty());
    let step = g.line(r#"{"jsonrpc":"2.0","id":3,"result":{"configOptions":[]}}"#);
    let prompt = &values(&step.write)[0]["params"]["prompt"];
    assert_eq!(
        prompt.as_array().unwrap().len(),
        1,
        "it has its instructions"
    );

    let step = g.op(&Op::Model("gemini-9-flash".into())).unwrap();
    assert_eq!(values(&step.write)[0]["params"]["value"], "gemini-9-flash");
}

#[test]
fn a_look_at_the_program() {
    let asked = RefCell::new(Vec::new());
    let looks = |version: &'static str, login: Option<i32>, text: Option<&str>| {
        let run = |ask: &Ask| {
            asked.borrow_mut().push(ask.args.join(" "));
            let ran = |code, out: &str| super::super::Ran {
                code,
                out: out.into(),
                err: String::new(),
            };
            match ask.args[0].as_str() {
                "--version" if version.is_empty() => Err("not found".to_string()),
                "--version" => Ok(ran(Some(0), version)),
                "login" => Ok(ran(login, "")),
                _ => Ok(ran(
                    Some(0),
                    "Available models:\ngemini-9-pro    Gemini 9 Pro\ngemini-10-new   Gemini 10\n",
                )),
            }
        };
        let env = ProbeEnv {
            program: "agy".into(),
            home: None,
            now_ms: 5,
            run: &run,
        };
        look(&env, text)
    };
    // No program.
    assert!(!looks("", None, None).installed);
    assert!(matches!(
        looks("agy 1.6.4", Some(0), None).support,
        Able::No { .. }
    ));
    // Not signed in, and not known.
    assert!(matches!(
        looks("agy 1.6.5", Some(1), None).signed_in,
        Able::No { .. }
    ));
    assert_eq!(looks("agy 1.6.5", None, None).signed_in, Able::Unknown);
    let plain = looks("agy 1.6.5", Some(0), Some("{}"));
    assert_eq!(
        (&plain.signed_in, plain.billing),
        (&Able::Yes, Billing::Unknown)
    );
    let ids: Vec<&str> = plain.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-9-pro", "gemini-10-new"]);
    let billing = |text| looks("agy 1.6.5", Some(0), Some(text)).billing;
    assert_eq!(billing(r#"{"useG1Credits":false}"#), Billing::Confirmed);
    assert_eq!(billing(r#"{"useG1Credits":true}"#), Billing::Refused);
    assert_eq!(
        billing(r#"{"modelProvider":"gemini","useG1Credits":false}"#),
        Billing::Refused
    );
    let key = looks("agy 1.6.5", Some(0), Some(r#"{"modelProvider":"gemini"}"#));
    assert!(matches!(key.signed_in, Able::No { .. }) && key.models.is_empty());
    // Nobody knows what the user's rules are.
    let broken = looks("agy 1.6.5", Some(0), Some("{ broken"));
    assert_eq!(broken.billing, Billing::Unknown);
    assert_eq!(broken.can.get(Ability::Approvals), Able::Unknown);
    assert_eq!(plain.can.get(Ability::Approvals), Able::Yes);
    // The user's own rule: calls run unasked, so nothing that needs asking goes there.
    let rule = looks(
        "agy 1.6.5",
        Some(0),
        Some(r#"{"permissions":{"allow":["command(git)"]}}"#),
    );
    assert!(rule.can.need(GEMINI, Ability::Approvals).is_err());
    assert!(rule.can.need(GEMINI, Ability::Bound).is_err());
    // Never a turn.
    let looked = |a: &String| ["--version", "login --status", "models"].contains(&a.as_str());
    assert!(asked.borrow().iter().all(looked));
}
