//! Whose a call is: where the link to its message, its task and its stage may
//! get lost (#163). The rows are as Claude Code 2.1 writes them.

use std::time::SystemTime;

use super::*;
use crate::wire::{Attribution, Share, Unknown};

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

/// `in, out, cr, cw` of a run's one call, and what its process says in all.
fn run_of(name: &str, who: Who, call: [u64; 4], all: [u64; 4]) -> Vec<Line> {
    let when = at("2026-12-29T09:20:00Z");
    let mut run = Recorder::new(name, who, when);
    let [input, out, cr, cw] = call;
    run.hear(
        &json!({ "type": "stream_event", "event": { "type": "message_start", "message": {
            "id": name, "model": HAIKU, "usage": { "input_tokens": input, "output_tokens": 1,
            "cache_read_input_tokens": cr, "cache_creation_input_tokens": cw } } } }),
        when + 1000,
    );
    run.hear(
        &json!({ "type": "stream_event", "event": { "type": "message_delta",
            "usage": { "output_tokens": out } } }),
        when + 2000,
    );
    let [input, out, cr, cw] = all;
    run.hear(
        &json!({ "type": "result", "duration_api_ms": 700, "modelUsage": { HAIKU: {
            "inputTokens": input, "outputTokens": out, "cacheReadInputTokens": cr,
            "cacheCreationInputTokens": cw } } }),
        when + 3000,
    );
    run.over()
}

#[test]
fn why_it_is_unknown_is_told_and_each_call_counts_once() {
    let mut n = Node::new();
    let old = "0000000d-0000-4000-8000-000000000000";
    n.history.known = HashSet::from([old.to_string()]);
    let begin = at("2026-12-29T08:59:00Z");
    n.note(&[
        chat(MAIN, "main", begin),
        proc(WORKER, 1, begin, Some(Usages::new()), true),
    ]);
    let by = || From::Person(Some("desktop".into()));
    pass_on(&n, "ask", MAIN, "main", by(), false);
    pass_on(&n, "do", WORKER, "session", by(), false);

    // A conversation of before, and the same one taken up outside Deck.
    let mut t = Talk::new("old", "2026-12-29T08:00:00Z");
    t.call("before");
    t.at = at("2026-12-29T09:30:00Z");
    t.call("unseen");
    n.session(old, &t.text);
    // A call before the first message, one after it, and a subagent whose
    // kind says nothing.
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.call("by-itself");
    t.said("ask");
    t.call("known-1");
    t.sub("agent", "something-of-the-user");
    n.session(MAIN, &t.text);
    // All known, but its process says 26 tokens more.
    let mut t = Talk::new("worker", "2026-12-29T09:10:00Z");
    t.said("do");
    t.call("known-2");
    n.session(WORKER, &t.text);
    n.note(&[total(WORKER, 1, 1, t.at + 1000, usage(5, 6, 7, 8))]);
    // The server asks for itself: that is nobody's task.
    let who = Who {
        cons: Some("component/learning".into()),
        stage: Some("service".into()),
        src: Some("internal".into()),
        ..Default::default()
    };
    let same = [1, 10, 100, 1000];
    n.note(&run_of("service", who, same, same));
    n.pass(true);

    let r = n.day();
    assert_eq!(f(&r.total, "calls"), Some(7));
    assert_eq!(tokens(&r.total).iter().sum::<u64>(), 7 * 1111 + 26);
    let share = |calls: u64, more: u64| Share {
        calls,
        tokens: calls * 1111 + more,
    };
    let is = Attribution {
        consumer: share(5, 26),
        task: share(3, 0),
        stage: share(4, 0),
        unknown: Unknown {
            before: share(1, 0),
            unseen: share(1, 0),
            message: share(1, 0),
            chain: Share::default(),
            agent: share(1, 0),
            service: share(1, 0),
            rest: share(0, 26),
        },
    };
    assert_eq!(r.coverage.attribution, Some(is));
}

/// A task out of Slack, no two calls alike: MAIN, a worker, its subagent, that
/// one's own reviewer, a review and its second round, the bot's answer.
pub(super) fn one_task() -> Node {
    let n = Node::new();
    let begin = at("2026-12-29T08:59:00Z");
    n.note(&[
        chat(MAIN, "main", begin),
        chat(WORKER, "worker", begin),
        chat(REVIEW, "worker", begin),
    ]);
    let slack = From::Person(Some("slack".into()));
    pass_on(&n, "ask", MAIN, "main", slack, false);
    let by = || From::Agent(Some(MAIN.into()));
    pass_on(&n, "do", WORKER, "worker", by(), false);
    pass_on(&n, "look", REVIEW, "worker", by(), true);
    pass_on(&n, "look-again", REVIEW, "worker", by(), false);
    let done = From::Signal(vec![WORKER.into(), REVIEW.into()]);
    pass_on(&n, "done", MAIN, "main", done, false);

    let call = |t: &mut Talk, id: &str, agent: Option<&str>, stop: bool, u: [u64; 4]| {
        t.request(id);
        t.row(
            json!({ "type": "assistant", "requestRef": format!("req-{id}"),
            "attributionAgent": agent, "isSidechain": agent.is_some(),
            "message": { "id": id, "model": "claude-opus-5-6",
                "stop_reason": stop.then_some("end_turn"),
                "usage": { "input_tokens": u[0], "output_tokens": u[1],
                    "cache_read_input_tokens": u[2], "cache_creation_input_tokens": u[3] } } }),
        );
    };
    let prompt = |t: &mut Talk, uuid: &str, id: &str| {
        t.row(
            json!({ "type": "user", "uuid": uuid, "promptId": id, "message": { "content": MARKER } }),
        );
    };
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    prompt(&mut t, "ask", "p-1");
    call(&mut t, "m1", None, true, [2, 20, 1000, 300]);
    prompt(&mut t, "done", "p-2");
    call(&mut t, "m2", None, true, [3, 30, 2000, 100]);
    n.session(MAIN, &t.text);

    let mut t = Talk::new("worker", "2026-12-29T09:01:00Z");
    prompt(&mut t, "do", "p-3");
    call(&mut t, "w1", None, true, [5, 50, 3000, 400]);
    // It was cut: how much it had said nobody knows.
    call(&mut t, "w2", None, false, [9, 1, 100, 0]);
    n.session(WORKER, &t.text);
    for (file, id, agent, u) in [
        ("a", "n1", "general-purpose", [7, 70, 500, 600]),
        ("b", "n2", "code-reviewer", [1, 10, 200, 100]),
    ] {
        let mut t = Talk::new(id, "2026-12-29T09:01:02Z");
        prompt(&mut t, id, "p-3");
        call(&mut t, id, Some(agent), true, u);
        n.write(&format!("{WORKER}/subagents/agent-{file}.jsonl"), &t.text);
    }

    let mut t = Talk::new("review", "2026-12-29T09:02:00Z");
    prompt(&mut t, "look", "p-4");
    call(&mut t, "r1", None, true, [4, 40, 4000, 500]);
    prompt(&mut t, "look-again", "p-5");
    call(&mut t, "r2", None, true, [6, 60, 6000, 50]);
    n.session(REVIEW, &t.text);

    let bot = Who {
        cons: Some("component/slack".into()),
        stage: Some("styling".into()),
        src: Some("slack".into()),
        task: Some("ask".into()),
        ..Default::default()
    };
    // Its process says 11 tokens more than its call.
    n.note(&run_of("b1", bot, [8, 80, 700, 900], [18, 81, 700, 900]));
    n
}

#[test]
fn one_task_comes_to_what_was_worked_out_by_hand_however_often_it_is_read() {
    let n = one_task();
    n.pass(true);
    let r = n.day();
    assert_eq!(f(&r.total, "calls"), Some(9));
    assert_eq!(tokens(&r.total), [55, 361, 17_500, 2_950]);
    let all = |c: &Cell| tokens(c).iter().sum::<u64>();
    assert_eq!(all(&r.total), 20_866);
    let of = |s: &Slice| -> Vec<(String, u64, u64)> {
        let mut all: Vec<_> = (s.rows.iter())
            .map(|g| (g.key.clone(), f(&g.cell, "calls").unwrap(), all(&g.cell)))
            .collect();
        all.sort();
        all
    };
    let is = |l: &[(&str, u64, u64)]| -> Vec<(String, u64, u64)> {
        l.iter().map(|(k, c, t)| (k.to_string(), *c, *t)).collect()
    };
    assert_eq!(
        of(&r.groups.stages),
        is(&[
            ("coordination", 1, 2_133),
            ("execution", 3, 4_741),
            ("messages", 1, 1_322),
            ("recheck", 1, 6_116),
            ("review", 2, 4_855),
            ("styling", 1, 1_699),
        ])
    );
    assert_eq!(
        of(&r.groups.consumers),
        is(&[
            ("component/slack", 1, 1_699),
            ("main", 2, 3_455),
            ("worker", 6, 15_712),
        ])
    );
    // All of it is the one task's, so nothing is unknown.
    assert_eq!(all(&r.overhead.known), 16_125);
    assert_eq!(all(&r.overhead.unknown), 0);
    let whole = Share {
        calls: 9,
        tokens: 20_866,
    };
    let known = r.coverage.attribution.clone().unwrap();
    assert_eq!([known.consumer, known.task, known.stage], [whole; 3]);
    assert_eq!(known.unknown, Unknown::default());

    // Partial: the call that was cut says so, and is no 0.
    assert_eq!(f(&r.total, "no_out"), Some(1));
    assert_eq!(f(&r.total, "rest"), Some(11));
    // A subscription: nothing was charged for any of them.
    assert_eq!(f(&r.total, "paid"), None);
    assert_eq!(f(&r.total, "no_paid"), Some(9));
    let ask = CallsAsk {
        from: at("2026-12-29T00:00:00Z"),
        to: at("2026-12-30T00:00:00Z"),
        only: Where::default(),
        cursor: None,
        limit: None,
    };
    let calls = Reports::default().calls(&n.store, &n.facts(), &ask, 0);
    let calls = calls.unwrap().rows;
    let cut = calls.iter().find(|c| c.id == "w2").unwrap();
    assert_eq!((cut.out, cut.est), (None, None));
    assert!((calls.iter()).all(|c| c.plan.as_deref() == Some("subscription")));

    // A second import, of the same files and of a copy in another folder.
    std::fs::remove_file(n.dir.join("usage/files.json")).unwrap();
    let copy = n.dir.join("projects/-copy");
    std::fs::create_dir_all(&copy).unwrap();
    for sess in [MAIN, WORKER, REVIEW] {
        let name = format!("{sess}.jsonl");
        let from = n.dir.join("projects/-work").join(&name);
        std::fs::copy(from, copy.join(name)).unwrap();
    }
    n.pass(true);
    assert!(n.records().len() > 9, "it was read again");
    assert_eq!(n.day(), r);
}

#[test]
fn a_task_that_nobody_can_tell_stays_unknown() {
    let n = Node::new();
    let begin = at("2026-12-29T08:59:00Z");
    // Both ran before their messages were noted.
    n.note(&[chat(MAIN, "main", begin), chat(WORKER, "worker", begin)]);
    let of = |msg, sess, from| {
        let who = pass_on(&n, msg, sess, "main", from, false).who;
        (who.task, who.src)
    };
    let signal = |of: &[&str]| From::Signal(of.iter().map(|s| s.to_string()).collect());
    assert_eq!(of("told", MAIN, signal(&[WORKER])), (None, None));
    assert_eq!(of("on", WORKER, From::GoOn), (None, None));
    assert_eq!(of("asked", REVIEW, From::Agent(None)), (None, None));
    // Who names nobody begins something; the brief of a task does.
    let brief = of("brief", REVIEW, From::Program);
    assert_eq!(brief, (Some("brief".into()), None));
    // One of two is known: the other may be the same task or not.
    let person = From::Person(Some("desktop".into()));
    pass_on(&n, "x", REVIEW, "worker", person, false);
    assert_eq!(of("both", MAIN, signal(&[WORKER, REVIEW])), (None, None));

    let mut t = Talk::new("main", "2026-12-29T09:00:01Z");
    t.said("told");
    t.call("m1");
    n.session(MAIN, &t.text);
    n.pass(true);
    let gap = crate::whose::gap(&n.records()[0], false).expect("its task is not known");
    let is = crate::whose::attribution(Share::default(), &[gap], Some(begin));
    assert_eq!((is.unknown.chain.calls, is.unknown.agent.calls), (1, 0));
}

#[test]
fn a_conversation_that_named_itself_late_goes_on_with_its_first_message() {
    let mut n = Node::new();
    let by = || From::Person(Some("slack".into()));
    pass_on(&n, "look", "", "worker", by(), true);
    let bound = n.facts().taken(REVIEW, "look").expect("it is new");
    n.note(&[Line::Origin(bound)]);
    assert_eq!(n.facts().taken(REVIEW, "look"), None, "written down once");
    // The server starts again.
    n.facts = Mutex::default();
    n.store = Store::open(&n.dir.join("usage"), "one").unwrap();
    n.note(&[]);
    let on = pass_on(&n, "on", REVIEW, "worker", From::GoOn, false).who;
    assert_eq!(on.task.as_deref(), Some("look"));
    assert_eq!(on.src.as_deref(), Some("slack"));
    let again = pass_on(&n, "look-again", REVIEW, "worker", by(), false);
    assert!(again.review);
}
