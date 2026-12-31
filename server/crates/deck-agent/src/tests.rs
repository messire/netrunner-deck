use super::*;
use serde_json::{json, Value};

/// A real `claude -p --output-format stream-json` run (Claude Code 2.1):
/// AskUserQuestion, then a Write that asked for permission, then the result.
const FIXTURE: &str = include_str!("../fixtures/ask-then-write.jsonl");

fn fixture() -> Vec<Value> {
    FIXTURE
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The fixture as the host relays it: after each permission request the
/// host's own `deck_resolved` (the client answered).
fn relayed() -> Vec<Value> {
    let mut out = Vec::new();
    for msg in fixture() {
        let id = permission_request_id(&msg).map(str::to_string);
        out.push(msg);
        if let Some(id) = id {
            out.push(proto::resolved(&id));
        }
    }
    out
}

#[test]
fn args_for_new_and_resumed_sessions() {
    let new = proto::claude_args(proto::Session::New("abc"), Some("opus"), None);
    assert!(new.windows(2).any(|w| w == ["--session-id", "abc"]));
    assert!(new.windows(2).any(|w| w == ["--model", "opus"]));
    assert!(new
        .windows(2)
        .any(|w| w == ["--permission-prompt-tool", "stdio"]));
    assert!(new.contains(&"--replay-user-messages".to_string()));
    assert!(new.contains(&"--allow-dangerously-skip-permissions".to_string()));
    assert!(!new.contains(&"--dangerously-skip-permissions".to_string()));
    let resumed = proto::claude_args(proto::Session::Resume("abc"), None, Some("plan"));
    assert!(resumed.windows(2).any(|w| w == ["--resume", "abc"]));
    assert!(resumed
        .windows(2)
        .any(|w| w == ["--permission-mode", "plan"]));
    assert!(!resumed.contains(&"--session-id".to_string()));
}

#[test]
fn user_message_text_and_images() {
    let v: Value = serde_json::from_str(&proto::user_message("hi", &[], None).unwrap()).unwrap();
    assert_eq!(v["type"], "user");
    assert_eq!(v["message"]["content"], "hi");
    let img = proto::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    let v: Value =
        serde_json::from_str(&proto::user_message("look", &[img], None).unwrap()).unwrap();
    assert_eq!(
        v["message"]["content"][0]["source"]["media_type"],
        "image/png"
    );
    assert_eq!(v["message"]["content"][1]["text"], "look");
    assert!(proto::user_message("  ", &[], None).is_err());
    let bad = proto::Image {
        media_type: "text/html".into(),
        data: "x".into(),
    };
    assert!(proto::user_message("x", &[bad], None).is_err());
}

#[test]
fn permission_response_shape() {
    let allow = json!({"behavior":"allow","updatedInput":{"file_path":"/a"}});
    let v: Value =
        serde_json::from_str(&proto::permission_response("r1", &allow).unwrap()).unwrap();
    assert_eq!(v["type"], "control_response");
    assert_eq!(v["response"]["request_id"], "r1");
    assert_eq!(v["response"]["response"]["behavior"], "allow");
    assert!(proto::permission_response("r1", &json!({"behavior":"allow"})).is_err());
    assert!(proto::permission_response("r1", &json!({"behavior":"maybe"})).is_err());
    assert!(proto::permission_response("r1", &json!({"behavior":"deny","message":"no"})).is_ok());
}

#[test]
fn ops_round_trip_through_the_inbox() {
    let ops = [
        Op::from_request("send", &json!({"text":"hello"})).unwrap(),
        Op::from_request(
            "respond",
            &json!({"request_id":"r","response":{"behavior":"deny","message":"no"}}),
        )
        .unwrap(),
        Op::from_request("interrupt", &json!({})).unwrap(),
        Op::from_request("set", &json!({"model":"sonnet","permission_mode":"plan"})).unwrap(),
        Op::from_request("set", &json!({"model":null})).unwrap(),
    ];
    for op in ops {
        assert_eq!(Op::from_line(&op.to_line()).unwrap(), op);
        assert!(!op.stdin_lines(1).unwrap().is_empty());
    }
    assert!(Op::from_request("set", &json!({})).is_err());
    assert!(Op::from_request("set", &json!({"permission_mode":"no such"})).is_err());
    // A mode this build does not know yet is still passed on: claude decides.
    assert!(Op::from_request("set", &json!({"permission_mode":"futureMode"})).is_ok());
    assert!(Op::from_request("respond", &json!({"request_id":"r"})).is_err());
    assert!(Op::from_request("send", &json!({"text":""})).is_err());
    assert!(Op::from_request("rm", &json!({})).is_err());
    let set = Op::from_request("set", &json!({"model":"sonnet","permission_mode":"plan"})).unwrap();
    let lines = set.stdin_lines(7).unwrap();
    assert!(lines[0].contains("set_model") && lines[0].contains("deck-model-7"));
    assert!(lines[1].contains("set_permission_mode"));
}

#[test]
fn resume_and_restart_are_host_operations() {
    let resume = Op::from_request("resume", &json!({"session_id":"5f0c-ab_9"})).unwrap();
    assert_eq!(
        resume,
        Op::Resume {
            session_id: "5f0c-ab_9".into()
        }
    );
    let restart = Op::from_request("restart", &json!({})).unwrap();
    let upgrade = Op::from_request("upgrade", &json!({})).unwrap();
    for op in [resume, restart, upgrade] {
        assert_eq!(Op::from_line(&op.to_line()).unwrap(), op);
        assert!(op.stdin_lines(1).unwrap().is_empty());
    }
    assert!(Op::from_request("resume", &json!({})).is_err());
    assert!(Op::from_request("resume", &json!({"session_id":"a b"})).is_err());
    assert!(Op::from_request("resume", &json!({"session_id":"--model"})).is_err());
    assert!(!valid_session_id(""));
    assert!(!valid_session_id("x;rm"));
}

#[test]
fn tracker_follows_a_real_session() {
    let mut t = Tracker::default();
    let mut seen = Vec::new();
    for msg in relayed() {
        if let Some(s) = t.observe(&msg) {
            seen.push(s);
        }
    }
    // Text streams (working), each permission request blocks and its answer
    // resumes work, and the result ends the turn.
    assert_eq!(
        seen,
        [
            Status::Working,
            Status::Blocked,
            Status::Working,
            Status::Blocked,
            Status::Working,
            Status::Idle
        ]
    );
    assert_eq!(
        t.session_id.as_deref(),
        Some("60eef6dd-b9b4-4735-8aa2-174874c082f1")
    );
    assert!(t.model.is_some());
    assert!(t.open_requests().is_empty());
}

#[test]
fn tracker_user_turn_and_cancel() {
    let mut t = Tracker::default();
    assert_eq!(
        t.observe(&json!({"type":"user","message":{"role":"user","content":"hi"}})),
        Some(Status::Working)
    );
    // A tool result is not a new turn.
    let mut idle = Tracker::default();
    assert_eq!(
        idle.observe(&json!({"type":"user","message":{"content":[{"type":"tool_result"}]}})),
        None
    );
    // Nor is what `/model` printed, replayed after a resume.
    assert_eq!(
        idle.observe(&json!({"type":"user","isReplay":true,"message":{"role":"user","content":"<local-command-stdout>Set model to `opus`</local-command-stdout>"}})),
        None
    );
    let req = json!({"type":"control_request","request_id":"q","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}});
    assert_eq!(t.observe(&req), Some(Status::Blocked));
    assert_eq!(
        t.observe(&json!({"type":"control_cancel_request","request_id":"q"})),
        Some(Status::Working)
    );
    assert_eq!(
        t.observe(&proto::host_state("exited", Some("code 1"))),
        Some(Status::Idle)
    );
}

#[test]
fn backlog_keeps_the_turn_meta_and_open_requests() {
    let mut b = Backlog::default();
    let msgs = fixture();
    let first_request = msgs
        .iter()
        .position(|m| permission_request_id(m).is_some())
        .unwrap();
    for (i, m) in msgs.iter().enumerate().take(first_request + 1) {
        b.push(i as u64, m);
    }
    let req_id = permission_request_id(&msgs[first_request])
        .unwrap()
        .to_string();
    assert!(b.is_open(&req_id));
    assert_eq!(b.since(None).len(), first_request + 1);
    assert_eq!(b.since(Some(first_request as u64 - 1)).len(), 1);

    // Answered: the request leaves, the rest of the turn stays.
    b.push(1000, &proto::resolved(&req_id));
    assert!(!b.is_open(&req_id));
    assert!(!b
        .since(None)
        .iter()
        .any(|e| e.msg.contains(&req_id) && e.msg.contains("can_use_tool")));

    // Turn end: only meta (init + initialize response) and the result remain.
    for (i, m) in msgs.iter().enumerate().skip(first_request + 1) {
        if permission_request_id(m).is_some() {
            continue;
        }
        b.push(2000 + i as u64, m);
    }
    let left: Vec<Value> = b
        .since(None)
        .iter()
        .map(|e| serde_json::from_str(&e.msg).unwrap())
        .collect();
    let kinds: Vec<(&str, &str)> = left
        .iter()
        .map(|m| {
            (
                m["type"].as_str().unwrap(),
                m.get("subtype").and_then(Value::as_str).unwrap_or(""),
            )
        })
        .collect();
    assert!(kinds.contains(&("system", "init")), "{kinds:?}");
    assert!(kinds.contains(&("control_response", "")), "{kinds:?}");
    assert!(kinds.iter().any(|k| k.0 == "result"), "{kinds:?}");
    assert!(
        !kinds
            .iter()
            .any(|k| k.0 == "stream_event" || k.0 == "assistant"),
        "{kinds:?}"
    );
    assert_eq!(b.last_seq(), Some(2000 + msgs.len() as u64 - 1));
}

#[test]
fn backlog_open_request_survives_turn_end_and_size_cap() {
    let mut b = Backlog::default();
    let req = json!({"type":"control_request","request_id":"q","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}});
    b.push(1, &req);
    let big = "x".repeat(1024 * 1024);
    for i in 0..12 {
        b.push(10 + i, &json!({"type":"assistant","text": big}));
    }
    assert!(b.is_open("q"));
    assert!(b.since(None)[0].msg.contains("can_use_tool"));
    assert!(b.len() < 12);
    b.push(100, &json!({"type":"result"}));
    assert_eq!(b.len(), 2);
}

#[test]
fn event_lines_and_uuid() {
    let line = event_line(5, &json!({"type":"x"}));
    assert_eq!(parse_event_line(&line), Some((5, json!({"type":"x"}))));
    assert_eq!(parse_event_line(r#"{"seq":1,"msg":3}"#), None);
    assert_eq!(parse_event_line("nope"), None);
    let u = uuid_from_seed([0xff; 16]);
    assert_eq!(u.len(), 36);
    assert_eq!(&u[14..15], "4");
}

#[test]
fn settings_are_confirmed_by_claude() {
    let set = Op::from_request("set", &json!({"model":"sonnet","permission_mode":"plan"})).unwrap();
    let reqs = set.settings_requests(3);
    assert_eq!(reqs.len(), 2);
    let lines = set.stdin_lines(3).unwrap();
    assert!(lines[0].contains(&reqs[0].0) && lines[1].contains(&reqs[1].0));
    let ok =
        json!({"type":"control_response","response":{"subtype":"success","request_id":reqs[1].0}});
    assert_eq!(control_success_id(&ok), Some(reqs[1].0.as_str()));
    let mut t = Tracker::default();
    t.observe(&reqs[1].1);
    t.observe(&reqs[0].1);
    assert_eq!(t.permission_mode.as_deref(), Some("plan"));
    assert_eq!(t.model.as_deref(), Some("sonnet"));
    assert!(Op::Interrupt.settings_requests(1).is_empty());
}

#[test]
fn the_running_note_names_the_session_and_stays_for_new_clients() {
    let mut tracker = Tracker::default();
    let mut backlog = Backlog::default();
    backlog.push(1, &proto::running("s-1", None));
    tracker.observe(&proto::running("s-1", None));
    assert_eq!(tracker.session_id.as_deref(), Some("s-1"));
    backlog.push(2, &json!({"type":"result","subtype":"success"}));
    backlog.push(3, &proto::running("s-2", None));
    let kept: Vec<u64> = backlog.since(None).iter().map(|e| e.seq).collect();
    assert_eq!(kept, vec![2, 3], "only the latest running note is pinned");
}

#[test]
fn refused_control_requests_are_recognised() {
    let refused = json!({"type":"control_response","response":{"subtype":"error","request_id":"deck-mode-3","error":"Cannot set permission mode to bypassPermissions"}});
    assert_eq!(
        control_error(&refused),
        Some((
            "deck-mode-3",
            "Cannot set permission mode to bypassPermissions"
        ))
    );
    let ok = json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-mode-3"}});
    assert_eq!(control_error(&ok), None);
}

#[test]
fn an_older_host_of_a_pane_is_superseded() {
    assert!(older_epoch("4100-1796839000000", "5200-1796839500000"));
    assert!(!older_epoch("5200-1796839500000", "4100-1796839000000"));
    assert!(!older_epoch("4100-1796839000000", "4100-1796839000000"));
    // An upgrade re-exec keeps the pid with a later start: the newer one.
    assert!(older_epoch("4100-1796839000000", "4100-1796839000900"));
    // Nothing known (no host yet, an odd epoch): never refused.
    assert!(!older_epoch("4100-1796839000000", ""));
    assert!(!older_epoch("odd", "4100-1796839000000"));
}

#[test]
fn rewind_parses_and_round_trips() {
    let op = Op::from_request("rewind", &json!({ "at": "u-1", "text": "again" })).unwrap();
    assert_eq!(
        op,
        Op::Rewind {
            at: Some("u-1".into()),
            text: "again".into(),
            images: vec![],
            id: None
        }
    );
    assert_eq!(Op::from_line(&op.to_line()).unwrap(), op);
    assert!(op.stdin_lines(1).unwrap().is_empty());
    let first = Op::from_request("rewind", &json!({ "text": "x" })).unwrap();
    assert!(matches!(first, Op::Rewind { at: None, .. }));
    assert!(Op::from_request("rewind", &json!({ "at": "bad id!", "text": "x" })).is_err());
    let args = proto::claude_args(proto::Session::ResumeAt("s1", "u-1"), None, None);
    let at = args
        .iter()
        .position(|a| a == "--resume-session-at")
        .unwrap();
    assert_eq!(args[at + 1], "u-1");
    assert_eq!(args[at - 1], "s1");
}

#[test]
fn subagents_are_followed_until_they_end() {
    let started = |id: &str, kind: &str| json!({"type":"system","subtype":"task_started","task_id":id,"task_type":kind});
    let ended = |id: &str| json!({"type":"system","subtype":"task_notification","task_id":id,"status":"completed"});
    let result = json!({"type":"result","subtype":"success","result":"waiting"});
    let mut t = Tracker::default();
    let mut b = Backlog::default();
    let mut seq = 0;
    let mut feed = |t: &mut Tracker, b: &mut Backlog, msg: &Value| {
        seq += 1;
        t.observe(msg);
        b.push(seq, msg);
    };
    feed(&mut t, &mut b, &json!({"type":"system","subtype":"init"}));
    assert!(t.turn_begun());
    feed(&mut t, &mut b, &started("a", "local_agent"));
    feed(&mut t, &mut b, &started("b", "local_agent"));
    // A dev server or a teammate may never end: not waited for.
    feed(&mut t, &mut b, &started("c", "local_bash"));
    feed(&mut t, &mut b, &started("d", "in_process_teammate"));
    feed(&mut t, &mut b, &result);
    assert_eq!((t.helpers(), t.turn_begun()), (2, false));
    // A restarted server is sent what the host kept: it knows them too.
    let replay = |b: &Backlog| {
        let mut t = Tracker::default();
        for e in b.since(None) {
            t.observe(&serde_json::from_str(&e.msg).unwrap());
        }
        t.helpers()
    };
    assert_eq!(replay(&b), 2);
    feed(&mut t, &mut b, &ended("a"));
    assert!(t.turn_may_follow());
    feed(&mut t, &mut b, &json!({"type":"system","subtype":"init"}));
    assert!(!t.turn_may_follow());
    feed(
        &mut t,
        &mut b,
        &json!({"type":"system","subtype":"task_updated","task_id":"b","patch":{"is_backgrounded":true}}),
    );
    feed(&mut t, &mut b, &result);
    assert_eq!((t.helpers(), replay(&b)), (1, 1));
    feed(
        &mut t,
        &mut b,
        &json!({"type":"system","subtype":"task_updated","task_id":"b","patch":{"status":"killed"}}),
    );
    assert_eq!((t.helpers(), replay(&b)), (0, 0));
    // `claude` went away: so did its subagents.
    feed(&mut t, &mut b, &started("e", "local_agent"));
    feed(
        &mut t,
        &mut b,
        &json!({"type":"deck_host","state":"exited"}),
    );
    assert_eq!((t.helpers(), replay(&b)), (0, 0));
}

#[test]
fn a_turn_that_waits_for_a_tool_is_known_to() {
    let calls = |id: &str, by: Option<&str>| {
        json!({ "type": "assistant", "parent_tool_use_id": by, "message": { "id": "m", "content": [
            { "type": "text", "text": "now" }, { "type": "tool_use", "id": id, "name": "Bash" } ] } })
    };
    let gives = |id: &str| {
        json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": id, "content": "done" } ] } })
    };
    let init = json!({ "type": "system", "subtype": "init", "session_id": "s" });
    let mut t = Tracker::default();
    assert!(!t.owes_a_word(), "no turn runs");
    t.observe(&json!({ "type": "user", "message": { "content": "do it" } }));
    t.observe(&init);
    assert!(t.owes_a_word());
    t.observe(&calls("a", None));
    // (One message comes in pieces, and again.)
    t.observe(&calls("a", None));
    t.observe(&calls("b", Some("a")));
    assert_eq!((t.tools(), t.owes_a_word()), (2, false));
    t.observe(&gives("b"));
    t.observe(&gives("a"));
    assert_eq!((t.tools(), t.owes_a_word()), (0, true));
    // A helper at work, and a request to the user, are reasons too.
    let helper = |kind: &str| json!({ "type": "system", "subtype": kind, "task_id": "h", "task_type": "local_agent" });
    t.observe(&helper("task_started"));
    assert!(!t.owes_a_word());
    t.observe(&helper("task_notification"));
    assert!(t.owes_a_word());
    t.observe(&json!({ "type": "control_request", "request_id": "r",
        "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } }));
    assert!(!t.owes_a_word());
    // A turn that was cut takes its tools with it, and so does its program.
    t.observe(&json!({ "type": "deck_resolved", "request_id": "r" }));
    t.observe(&calls("c", None));
    t.observe(&json!({ "type": "result", "subtype": "success" }));
    assert_eq!((t.tools(), t.owes_a_word()), (0, false));
    t.observe(&calls("d", None));
    t.observe(&json!({ "type": "deck_host", "state": "exited" }));
    assert_eq!((t.tools(), t.owes_a_word()), (0, false));
}

/// A resumed chat follows the rules of this server, not those its first
/// message was sent with.
#[test]
fn initialize_keeps_no_record_of_the_system_prompt() {
    let v: serde_json::Value = serde_json::from_str(&crate::proto::initialize()).unwrap();
    assert_eq!(v["request"]["subtype"], "initialize");
    assert_eq!(v["request"]["systemPromptSnapshot"], false);
}

#[test]
fn a_message_sent_again_keeps_its_uuid() {
    let id = message_id("signal 1");
    assert_ne!(id, message_id("signal 2"));
    let op = Op::from_request("send", &json!({ "text": "hi", "uuid": id })).unwrap();
    assert_eq!(Op::from_line(&op.to_line()).unwrap(), op);
    let line: Value = serde_json::from_str(&op.stdin_lines(1).unwrap()[0]).unwrap();
    assert_eq!(line["uuid"], json!(id));
    let odd = Op::from_request("send", &json!({ "text": "hi", "uuid": "no uuid" })).unwrap();
    assert!(matches!(odd, Op::Send { id: None, .. }));
}

#[test]
fn a_message_that_was_taken_before_starts_no_turn() {
    let echo =
        json!({ "type": "user", "isReplay": true, "uuid": "a", "message": { "content": "hi" } });
    let done = json!({ "type": "command_lifecycle", "command_uuid": "a", "state": "completed" });
    let mut t = Tracker::default();
    t.observe(&echo);
    assert_eq!(t.status(), Status::Working);
    assert_eq!(t.observe(&done), Some(Status::Idle));
    // One taken into the turn that runs is done before that is.
    t.observe(&json!({ "type": "system", "subtype": "init" }));
    t.observe(&echo);
    assert_eq!(t.observe(&done), None);
    assert_eq!(t.status(), Status::Working);
}

#[test]
fn the_end_of_one_message_says_nothing_of_the_next() {
    let echo = |id: &str| json!({ "type": "user", "isReplay": true, "uuid": id, "message": { "content": "hi" } });
    let done =
        |id: &str| json!({ "type": "command_lifecycle", "command_uuid": id, "state": "completed" });
    let mut t = Tracker::default();
    t.observe(&echo("a"));
    t.observe(&echo("b"));
    // The turn of `b` is about to begin.
    assert_eq!(t.observe(&done("a")), None);
    assert_eq!(t.status(), Status::Working);
    assert_eq!(t.observe(&done("b")), Some(Status::Idle));
}

#[test]
fn a_host_says_which_messages_it_dropped() {
    let msg = proto::dropped(&["a".into(), "b".into()], "why");
    assert_eq!(message_ids(&msg, "dropped"), ["a", "b"]);
    assert!(message_ids(&msg, "unsure").is_empty());
    assert_eq!(message_ids(&proto::unsure(&["c".into()]), "unsure"), ["c"]);
}
