//! Whose a call is: where the link to its message, its task and its stage may
//! get lost (#163). The rows are as Claude Code 2.1 writes them.

use std::time::SystemTime;

use super::*;

/// The newest file is read first.
fn read_after(n: &Node, first: &str, then: &str) {
    for (sess, ago) in [(first, 60), (then, 120)] {
        let path = n.dir.join(format!("projects/-work/{sess}.jsonl"));
        let file = std::fs::File::options().append(true).open(path).unwrap();
        let when = SystemTime::now() - Duration::from_secs(ago);
        file.set_modified(when).unwrap();
    }
}

#[test]
fn a_note_of_another_server_that_comes_during_the_round_is_found() {
    let n = Node::new();
    let begin = at("2026-12-29T08:59:00Z");
    n.note(&[chat(MAIN, "main", begin), chat(WORKER, "worker", begin)]);
    for (name, sess, msg) in [("main", MAIN, "x"), ("worker", WORKER, "do")] {
        let mut t = Talk::new(name, "2026-12-29T09:00:00Z");
        t.said(msg);
        t.call(name);
        n.session(sess, &t.text);
    }
    read_after(&n, MAIN, WORKER);
    let other = Store::open(&n.dir.join("usage"), "two").unwrap();
    let mut told = false;
    let limits = Limits {
        days: 100_000,
        ..Default::default()
    };
    let mut reader = Reader::open(&n.store, &n.dir.join("projects"), limits);
    let mut go = |_: Duration| {
        if !std::mem::replace(&mut told, true) {
            let p = Passed {
                msg: "do".into(),
                sess: WORKER.into(),
                at: begin + 1,
                cons: "worker".into(),
                from: From::Person(Some("desktop".into())),
                review: false,
            };
            let o = stage::origin(&Facts::default(), p);
            other.note(&[Line::Origin(o)], begin).unwrap();
        }
        true
    };
    reader
        .pass(&n.store, &n.facts, &n.history, None, n.now, &mut go)
        .unwrap();
    let worker = n.records().into_iter().find(|r| r.id == "worker").unwrap();
    assert_eq!(worker.who.task.as_deref(), Some("do"));
}

#[test]
fn a_reviewer_that_came_with_a_plugin_reviews() {
    let of = |agent| stage::of_call(Some("execution"), Some("worker"), Some(agent));
    assert_eq!(of("some-kit:code-reviewer").as_deref(), Some("review"));
    assert_eq!(of("some-kit:tester"), None, "its name does not say it");
}

#[test]
fn messages_from_before_their_session_was_known_have_nothing_of_each_other() {
    let n = Node::new();
    let by = || From::Person(Some("desktop".into()));
    pass_on(&n, "look", "", "session", by(), true);
    let other = pass_on(&n, "do", "", "session", by(), false);
    assert_eq!(other.who.stage.as_deref(), Some("execution"));
    assert_eq!(n.facts().since(""), None);
    // The calls of each are found by its id.
    n.note(&[chat(WORKER, "session", at("2026-12-29T09:00:00Z"))]);
    let mut t = Talk::new("worker", "2026-12-29T09:00:01Z");
    t.said("do");
    t.call("w1");
    n.session(WORKER, &t.text);
    n.pass(true);
    assert_eq!(n.records()[0].who.task.as_deref(), Some("do"));
}

#[test]
fn a_command_a_queue_a_clear_and_a_restart_keep_the_link() {
    let mut n = Node::new();
    let begin = at("2026-12-29T08:59:00Z");
    n.note(&[chat(MAIN, "main", begin)]);
    let by = || From::Person(Some("desktop".into()));
    for msg in ["cmd", "one", "two", "helper"] {
        pass_on(&n, msg, MAIN, "main", by(), false);
    }
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    // A command, and the text it stands for.
    t.said("cmd");
    t.row(json!({ "type": "user", "isMeta": true, "message": { "content": MARKER } }));
    t.call("m1");
    // Two messages while a tool runs: both go in with its result.
    for msg in ["one", "two"] {
        t.row(json!({ "type": "attachment", "attachment": {
            "type": "queued_command", "source_uuid": msg } }));
    }
    t.call("m2");
    // A subagent in the background wakes the conversation when it is done.
    t.row(json!({ "type": "user", "uuid": "helper", "promptId": "p-9",
        "message": { "content": MARKER } }));
    t.call("m3");
    t.row(
        json!({ "type": "user", "promptId": "p-10", "message": { "content": "<task-notification>" } }),
    );
    t.call("m4");
    n.session(MAIN, &t.text);
    let mut sub = Talk::new("sub", "2026-12-29T09:00:20Z");
    sub.row(
        json!({ "type": "user", "promptId": "p-9", "isSidechain": true,
        "message": { "content": MARKER } }),
    );
    sub.sub("s1", "general-purpose");
    n.subagent(MAIN, &sub.text);

    // The server starts again: it has what is written down, no more.
    n.facts = Mutex::default();
    n.store = Store::open(&n.dir.join("usage"), "one").unwrap();
    // `/clear`: another conversation, begun by a row without a prompt's id.
    n.note(&[chat(WORKER, "main", begin + 60_000)]);
    pass_on(&n, "clear", MAIN, "main", by(), false);
    pass_on(&n, "next", WORKER, "main", by(), false);
    let mut t = Talk::new("cleared", "2026-12-29T09:01:00Z");
    t.row(json!({ "type": "user", "isMeta": true, "message": { "content": MARKER } }));
    t.said("clear");
    t.said("next");
    t.call("m5");
    n.session(WORKER, &t.text);
    n.pass(true);
    let mut of: Vec<_> = n
        .records()
        .into_iter()
        .map(|r| (r.id, r.who.task.unwrap_or_default()))
        .collect();
    of.sort();
    let is = |id: &str, task: &str| (id.to_string(), task.to_string());
    assert_eq!(
        of,
        [
            is("m1", "cmd"),
            is("m2", "two"),
            is("m3", "helper"),
            is("m4", "helper"),
            is("m5", "next"),
            is("s1", "helper"),
        ]
    );
}
