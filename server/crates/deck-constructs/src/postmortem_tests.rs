use super::*;
use crate::engine::Host;
use crate::ledger::tests::{whole, Node};

fn why(n: &Node) -> String {
    n.host
        .asked
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap_or_default()
}
fn asked(n: &Node) -> usize {
    n.host.asked.lock().unwrap().len()
}

/// A bot that fails until it is given up.
fn failed(n: &Node) -> String {
    let mut s = whole(&n.dir, false);
    s["retry"] = json!({ "attempts": 1 });
    let id = n.bot(s);
    n.session(|_, _| Ok("[failed] the room is gone".into()));
    n.after(0);
    assert_eq!(n.call("get", json!({ "id": id }))["state"], "failed");
    id
}

fn end(n: &Node, bot: &str, outcome: &str) {
    let r = Record {
        op: Some(format!("{bot}/end/1/recorded")),
        kind: "end".into(),
        bot: Some(bot.into()),
        bot_name: Some("Atlas".into()),
        text: "its time was over".into(),
        data: json!({ "outcome": outcome }),
        ..Default::default()
    };
    n.e().ledger.append(r, &[]).unwrap();
}

#[test]
fn a_failed_bot_gets_one_when_the_node_is_quiet_and_never_a_second_for_the_same() {
    let mut n = Node::new();
    let id = failed(&n);
    n.host
        .answers
        .lock()
        .unwrap()
        .push_back(Ok("The room was gone (#3).".into()));
    n.after(20);
    assert_eq!(asked(&n), 0, "not at once");
    n.host.over.lock().unwrap().clear();
    n.after(60);
    n.after(20);
    assert_eq!(asked(&n), 1);
    // A run of its own, so that its cost is not taken for the bot's work.
    let over = n.host.over.lock().unwrap().clone();
    assert_eq!(over.len(), 1);
    let service = (Some(Why::Service), Out::Said, 1, id.as_str());
    let r = &over[0];
    assert_eq!((r.why, r.out, r.asked, r.who.bot.as_str()), service);
    assert!(!r.who.run.is_empty());
    assert!(why(&n).contains("the room is gone") && why(&n).contains("BEGIN RECORDS"));
    let r = &n.records("postmortem")[0];
    assert_eq!(
        (&r["text"], &r["cost"]["usd"]),
        (&json!("The room was gone (#3)."), &json!(0.25))
    );
    let bot = n.call("get", json!({ "id": id }));
    assert!(
        bot["postmortem_ms"].is_u64() && bot["ai_today"] == 2,
        "it is one of the bot's calls: {bot}"
    );
    // The same failure again, also after a restart.
    n.start();
    n.call("retry", json!({ "id": id }));
    for _ in 0..10 {
        n.after(60);
    }
    assert_eq!((asked(&n), n.records("postmortem").len()), (1, 1));
    assert!(n.call("ledger.context", json!({ "id": id }))["text"]
        .as_str()
        .unwrap()
        .contains("Postmortem:"));
}

#[test]
fn while_it_is_written_it_goes_on_as_a_service() {
    let n = Node::new();
    let id = failed(&n);
    n.host.now.fetch_add(20_000, Ordering::Relaxed);
    n.e().tick(n.host.now_ms());
    // Claude answers when this is let go.
    let answers = n.host.answers.lock().unwrap();
    for _ in 0..2 {
        n.host.now.fetch_add(60_000, Ordering::Relaxed);
        n.e().tick(n.host.now_ms());
    }
    for _ in 0..4000 {
        if asked(&n) == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let goes = n.e().goes_on_now(&id);
    drop(answers);
    let is: Vec<_> = goes.iter().map(|g| (g.why, g.asked)).collect();
    assert_eq!(is, [(Some(Why::Service), true)]);
    n.e().analyst.rest(Duration::from_secs(20));
    assert_eq!(n.e().goes_on_now(&id), []);
    assert_eq!(
        n.host.over.lock().unwrap().last().unwrap().who.run,
        goes[0].run
    );
}

#[test]
fn an_end_without_success_gets_one_also_when_the_bot_is_gone() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    n.session(|_, _| Ok("half of it".into()));
    n.after(0);
    end(&n, &id, "expired");
    n.call("delete", json!({ "id": id, "confirm": true }));
    end(&n, "bot-2", "succeeded");
    n.start();
    for _ in 0..6 {
        n.after(30);
    }
    assert_eq!(asked(&n), 1);
    assert!(
        why(&n).contains("It ended without success: expired.") && why(&n).contains("half of it")
    );
    let r = &n.records("postmortem")[0];
    assert_eq!(
        (&r["bot"], &r["op"]),
        (&json!(id), &json!(format!("{id}/postmortem/end/1")))
    );
}

#[test]
fn by_command_it_comes_at_once_and_nothing_new_costs_nothing() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let ask = |n: &Node| n.call("postmortem", json!({ "id": id }));
    assert_eq!(ask(&n)["state"], "nothing_new");
    n.session(|_, _| Ok("all is well".into()));
    n.after(0);
    n.session(|_, _| Ok("[skip]".into()));
    assert_eq!(
        (&ask(&n)["state"], &ask(&n)["state"]),
        (&json!("queued"), &json!("queued"))
    );
    // Asked for is on disk.
    n.start();
    assert_eq!(
        n.call("postmortem", json!({ "id": id, "look": true }))["state"],
        "queued"
    );
    n.after(1);
    let v = n.call("postmortem", json!({ "id": id, "look": true }));
    assert_eq!(
        (&v["state"], &v["postmortem"]["text"]),
        (&json!("nothing_new"), &json!("fine")),
        "{v}"
    );
    assert_eq!(ask(&n)["state"], "nothing_new");
    n.after(100);
    assert_eq!(asked(&n), 1);
    assert_eq!(
        n.refused("postmortem", json!({ "id": "bot-0" })),
        "not_found"
    );
}

#[test]
fn limits_put_it_off_and_errors_give_it_up() {
    let n = Node::new();
    let id = failed(&n);
    let until = crate::ledger::tests::T0 + 3 * 3_600_000;
    n.host.answers.lock().unwrap().extend([
        Err(AskError::Later {
            reason: "the plan's limit".into(),
            until_ms: Some(until),
        }),
        Err(AskError::Failed("a".into())),
        Err(AskError::Failed("b".into())),
        Ok("  ".into()),
    ]);
    n.after(100);
    n.after(60);
    assert_eq!(asked(&n), 1);
    let v = n.call("postmortem", json!({ "id": id, "look": true }));
    assert_eq!(v["error"], "the plan's limit");
    n.after(3600);
    assert_eq!(asked(&n), 1, "not before the limit is over");
    n.after(2 * 3600);
    for _ in 0..12 {
        n.after(3600);
    }
    assert_eq!(
        (asked(&n), n.records("postmortem").len()),
        (4, 0),
        "three tries"
    );
}

#[test]
fn a_bot_without_a_call_left_and_one_of_contract_1_cost_nothing() {
    let n = Node::new();
    let id = failed(&n);
    n.e()
        .with(&id, |l| l.bot.spec.limits.ai_per_day = 1)
        .unwrap();
    n.after(100);
    n.after(100);
    assert_eq!(asked(&n), 0);
    let mut s = whole(&n.dir, false);
    s["contract"] = json!(1);
    s["name"] = json!("Vega");
    s["retry"] = json!({ "attempts": 1 });
    for f in ["goal", "accept"] {
        s.as_object_mut().unwrap().remove(f);
    }
    n.session(|_, _| Ok("[failed] no".into()));
    let old = n.bot(s);
    n.after(0);
    for _ in 0..5 {
        n.after(100);
    }
    assert_eq!((asked(&n), n.records("postmortem").len()), (0, 0));
    n.call("postmortem", json!({ "id": old }));
    n.after(16);
    assert_eq!(n.records("postmortem").len(), 1);
}

#[test]
fn the_regular_look_back_only_when_something_went_wrong() {
    let n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let settings = n.dir.join("constructs.json");
    std::fs::write(&settings, r#"{"postmortem_every_days": 2}"#).unwrap();
    *n.host.settings.lock().unwrap() = Some(settings);
    n.session(|_, _| Ok("all is well".into()));
    n.after(0);
    n.session(|_, _| Ok("[skip]".into()));
    n.after(3 * 86_400);
    n.after(100);
    assert_eq!(asked(&n), 0);
    // Nobody was asked in a quiet period, and the next one still looks.
    let who = crate::runs::RunRef {
        bot: id,
        version: 1,
        run: "a.1".into(),
        ..Default::default()
    };
    let trouble = |text: &str| {
        let r = n.e().record_of(&who, "hold", text);
        n.e().ledger.append(r, &[]).unwrap();
    };
    let days = |days: u32| {
        for _ in 0..days {
            n.after(86_400);
            n.after(100);
        }
    };
    trouble("which room?");
    days(4);
    assert_eq!(asked(&n), 1, "once, though more periods went by");
    assert!(why(&n).contains("The regular look back.") && why(&n).contains("which room?"));
    // One that was given up is not the last either.
    trouble("which door?");
    let errors = (0..TRIES).map(|_| Err(AskError::Failed("no connection".into())));
    n.host.answers.lock().unwrap().extend(errors);
    for _ in 0..48 {
        n.after(3600);
    }
    assert_eq!(n.records("postmortem").len(), 1);
    days(3);
    assert_eq!(n.records("postmortem").len(), 2);
    assert!(why(&n).contains("which door?"));
}

#[test]
fn a_crash_in_the_middle_does_not_make_it_free() {
    let mut n = Node::new();
    let id = failed(&n);
    let op = {
        let all = causes(n.e(), 0);
        all[0].op.clone()
    };
    // Counted before each call, as the last lives did that never came back.
    for _ in 0..TRIES {
        with_jobs(n.e(), |j| j.tried.entry(op.clone()).or_default().times += 1).unwrap();
        n.start();
    }
    for _ in 0..5 {
        n.after(100);
    }
    assert_eq!((asked(&n), id.is_empty()), (0, false));
}

#[test]
fn one_asked_for_that_fails_for_good_can_be_asked_for_again() {
    let n = Node::new();
    let id = failed(&n);
    let look = |n: &Node| n.call("postmortem", json!({ "id": id, "look": true }));
    let errors = (0..2 * TRIES).map(|_| Err(AskError::Failed("no connection".into())));
    n.host.answers.lock().unwrap().extend(errors);
    // The node's own tries come to nothing first.
    for _ in 0..12 {
        n.after(3600);
    }
    assert_eq!(
        (&look(&n)["state"], &look(&n)["error"]),
        (&json!("none"), &json!("no connection"))
    );
    let v = n.call("postmortem", json!({ "id": id }));
    assert_eq!(
        (&v["state"], &v["error"]),
        (&json!("queued"), &Value::Null),
        "{v}"
    );
    for _ in 0..12 {
        n.after(3600);
    }
    let v = look(&n);
    assert_eq!(
        (&v["state"], &v["error"]),
        (&json!("none"), &json!("no connection")),
        "{v}"
    );
    n.call("postmortem", json!({ "id": id }));
    n.after(16);
    assert_eq!(n.records("postmortem").len(), 1);
}
