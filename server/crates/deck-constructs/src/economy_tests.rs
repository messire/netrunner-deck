//! How often the model is asked: nothing new costs nothing, and what is new,
//! due or was cut is worked on once (#222).

use super::*;

const MIN: u64 = 60_000;

/// A queue behind a check: a whole Claude Code that is asked only for a task.
fn checked(n: &Node) -> Value {
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["work"]["check"] = json!(["sh", "c"]);
    s["trigger"] = json!({ "kind": "interval", "every_s": 60 });
    s["queue"] = json!({ "active": 1 });
    s["backfill"] = json!(true);
    s["limits"] = json!({ "ai_per_day": 5000 });
    s["retry"] = json!({ "attempts": 20, "backoff_s": 10 });
    s
}

/// Started as `queue_started` does, and its first look is due.
fn on_duty(n: &Node, spec: Value) -> String {
    let id = queue_started(n, spec);
    let now = n.host.now_ms();
    n.e()
        .with(&id, |l| l.bot.state.next_ms = Some(now))
        .unwrap();
    id
}

fn answers(n: &Node, all: &[&str]) {
    let all = all.iter().map(|a| Ok(a.to_string()));
    n.host.answers.lock().unwrap().extend(all);
}

fn event(key: &str, data: Value) -> Value {
    json!({ "event": { "key": key, "data": data } })
}

/// The runs that asked the model since the last time, and the empty looks.
fn counted(n: &Node) -> (u32, usize) {
    let runs = std::mem::take(&mut *n.host.over.lock().unwrap());
    let looks = runs.iter().filter(|r| r.look).count();
    (runs.iter().map(|r| r.asked).sum(), looks)
}

#[test]
fn a_hundred_looks_with_another_time_of_the_snapshot_ask_the_model_nothing() {
    for named in [true, false] {
        let n = node();
        let id = on_duty(&n, checked(&n));
        n.on("check", move |given, out, _| {
            let mut e = event("acme/app#1", json!({ "state": "open" }));
            // Either the source names what matters, or it leaves its own time out.
            if named {
                e["event"]["data"]["polled"] = given["now_ms"].clone();
                e["event"]["matters"] = json!("open");
            }
            out(&e.to_string());
            out(&json!({ "cursor": given["now_ms"] }).to_string());
            End::Exit(0)
        });
        // Its task is at rest: whatever is news would wake it.
        answers(&n, &["[wait] the review; until 2027-03-01T08:00:00Z"]);
        n.after(0, &id);
        assert_eq!(counted(&n).0, 1);
        let ran = n.ran("check");
        for _ in 0..100 {
            n.after(60, &id);
        }
        assert_eq!((n.ran("check") - ran, counted(&n)), (100, (0, 100)));
        assert_eq!(n.asked(), 1);
        let task = n.call("task.list", json!({ "id": id }))["tasks"][0].clone();
        assert_eq!(task["state"], "waiting");
        // One more event, and one more call.
        n.prints("check", vec![event("acme/app#2", json!({}))], End::Exit(0));
        for _ in 0..5 {
            n.after(60, &id);
        }
        assert_eq!((n.asked(), counted(&n).0), (2, 1));
    }
}

#[test]
fn what_matters_wakes_a_task_and_the_rest_only_comes_along() {
    let n = node();
    let id = on_duty(&n, checked(&n));
    let says = |matters: Option<&str>, state: &str| {
        let mut e = event("a", json!({ "state": state }));
        if let Some(m) = matters {
            e["event"]["matters"] = json!(m);
        }
        n.prints("check", vec![e], End::Exit(0));
        answers(&n, &["[wait] the review; until 2027-03-01T08:00:00Z"]);
        n.after(60, &id);
        n.after(60, &id);
        n.host.answers.lock().unwrap().clear();
        n.asked()
    };
    assert_eq!(says(None, "one"), 1);
    // A new version of the program names it for the first time: the data decides.
    assert_eq!(says(Some("r1"), "one"), 1);
    assert_eq!(says(Some("r1"), "two"), 1);
    assert_eq!(says(Some("r2"), "three"), 2);
    // The session got the newest data.
    let last = n.host.prompts.lock().unwrap().last().unwrap().clone();
    assert!(
        last.contains("three") && !last.contains("matters"),
        "{last}"
    );
    // Without it, as ever.
    assert_eq!(says(None, "three"), 2);
    assert_eq!(says(None, "four"), 3);
}

#[test]
fn a_time_that_comes_is_one_event_though_the_data_stands_still() {
    let n = node();
    let id = on_duty(&n, checked(&n));
    let due = T0 + 30 * MIN;
    // What there is never changes; only the clock goes on.
    n.on("check", move |given, out, _| {
        if given["now_ms"].as_u64().unwrap() >= due {
            out(&event(&format!("invoice-7@{due}"), json!({ "due": due })).to_string());
        }
        out(&json!({ "cursor": "r1" }).to_string());
        End::Exit(0)
    });
    for _ in 0..29 {
        n.after(60, &id);
    }
    assert_eq!(n.asked(), 0);
    for _ in 0..30 {
        n.after(60, &id);
    }
    assert_eq!(n.asked(), 1);
}

#[test]
fn an_event_that_comes_by_the_look_and_by_hand_at_once_is_one_task() {
    let n = node();
    let id = on_duty(&n, checked(&n));
    let (engine, bot) = (Arc::downgrade(n.e()), id.clone());
    n.on("check", move |_, out, _| {
        let e = event("a", json!({ "state": "open" }));
        let hand = || {
            let engine = engine.upgrade().unwrap();
            let given = json!({ "id": bot, "event": e["event"] });
            engine.call("event", &given).unwrap();
        };
        // In the middle of the look, before and after its own line.
        hand();
        out(&e.to_string());
        hand();
        out(&json!({ "cursor": 1 }).to_string());
        End::Exit(0)
    });
    n.after(0, &id);
    n.after(60, &id);
    n.after(60, &id);
    assert_eq!((n.ran("check"), n.asked()), (3, 1));
    let done = n.call("task.list", json!({ "id": id }));
    assert_eq!(done["tasks"].as_array().unwrap().len(), 1);
}

#[test]
fn a_restart_between_the_event_and_its_work_loses_nothing_and_does_nothing_twice() {
    let mut n = node();
    let id = on_duty(&n, checked(&n));
    n.prints(
        "check",
        vec![event("a", json!({})), json!({ "cursor": 1 })],
        End::Exit(0),
    );
    // The look is through, and the task has no place yet.
    n.e().with(&id, |l| l.bot.state.ai_used = 5000).unwrap();
    n.e()
        .with(&id, |l| l.bot.state.ai_day = schedule::day_of(T0))
        .unwrap();
    n.after(0, &id);
    assert_eq!((n.asked(), n.get(&id)["pending"].as_u64()), (0, Some(1)));
    n.restart();
    n.e().with(&id, |l| l.bot.state.ai_used = 0).unwrap();
    for _ in 0..3 {
        n.after(60, &id);
    }
    assert_eq!(n.asked(), 1);
    n.restart();
    n.after(60, &id);
    assert_eq!((n.asked(), n.get(&id)["pending"].as_u64()), (1, Some(0)));
}

#[test]
fn a_source_that_fails_is_no_empty_look_and_moves_no_cursor() {
    let n = node();
    let id = on_duty(&n, checked(&n));
    let cursor = |n: &Node| n.e().read(&id, |b| b.state.cursor.clone()).unwrap();
    n.prints("check", vec![json!({ "cursor": "r1" })], End::Exit(0));
    n.after(0, &id);
    assert_eq!((cursor(&n), counted(&n)), (json!("r1"), (0, 1)));
    let error = |kind: &str| json!({ "error": "it did not answer", "kind": kind });
    for (lines, end) in [
        (vec![error("")], End::Exit(1)),
        (vec![error("")], End::Exit(0)),
        (vec![], End::Exit(1)),
        (vec![], End::Timeout),
        (
            vec![json!({ "error": "wait", "kind": "rate_limit", "retry_after_s": 60 })],
            End::Exit(1),
        ),
        // An event nobody can read: what comes after it does not count as read.
        (
            vec![json!({ "event": { "key": "" } }), json!({ "cursor": "r2" })],
            End::Exit(0),
        ),
    ] {
        n.prints("check", lines.clone(), end);
        n.after(600, &id);
        assert_eq!(
            (cursor(&n), counted(&n)),
            (json!("r1"), (0, 0)),
            "{lines:?} {end:?}"
        );
        assert!(n.get(&id)["last_run"]["ok"] == false);
    }
    // Half an answer: what came is worked on, the rest is not taken for read.
    n.prints(
        "check",
        vec![event("a", json!({})), error("")],
        End::Exit(1),
    );
    n.after(600, &id);
    n.after(0, &id);
    assert_eq!((n.asked(), cursor(&n)), (1, json!("r1")));
    // It is back and tells all since then: the first is known, the second new.
    n.prints(
        "check",
        vec![
            event("a", json!({})),
            event("b", json!({})),
            json!({ "cursor": "r3" }),
        ],
        End::Exit(0),
    );
    for _ in 0..3 {
        n.after(600, &id);
    }
    assert_eq!((n.asked(), cursor(&n)), (2, json!("r3")));
    // No access: it is told and not tried for ever.
    n.prints("check", vec![error("auth")], End::Exit(1));
    n.after(60, &id);
    let v = n.get(&id);
    assert_eq!((v["state"].as_str(), n.asked()), (Some("failed"), 2));
}

/// What the trial of a bot says, whose check does `script` at each look.
fn trial(
    n: &Node,
    spec: Value,
    event: Value,
    script: impl FnMut(&Value, &mut dyn FnMut(&str), &AtomicBool) -> End + Send + 'static,
) -> Value {
    n.on("check", script);
    let id = n.made(spec);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    n.host.ran.lock().unwrap().clear();
    n.host.prompts.lock().unwrap().clear();
    n.call("trial", json!({ "id": id, "event": event }));
    n.settle(&id);
    n.get(&id)["trial"].clone()
}

#[test]
fn a_trial_says_why_the_bot_would_run_and_what_nothing_new_would_cost() {
    let n = node();
    let quiet = |given: &Value, out: &mut dyn FnMut(&str), _: &AtomicBool| {
        if given["cursor"].is_null() {
            out(&event("a", json!({})).to_string());
        }
        out(&json!({ "cursor": 7 }).to_string());
        End::Exit(0)
    };
    let t = trial(&n, checked(&n), Value::Null, quiet);
    assert_eq!(
        (&t["state"], &t["wakes"]["by"]),
        (&json!("ok"), &json!("check"))
    );
    assert_eq!(t["wakes"]["idle_calls_per_day"], 0);
    assert_eq!(
        (&t["idle"]["compared"], &t["idle"]["n"]),
        (&json!(true), &json!(0))
    );
    assert_eq!(
        t["events"].as_array().unwrap().len(),
        1,
        "only the first look is shown"
    );
    let given: Vec<Value> = n
        .host
        .ran
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.1.clone())
        .collect();
    assert_eq!(given.len(), 2);
    for (g, first, cursor) in [(&given[0], true, Value::Null), (&given[1], false, json!(7))] {
        assert_eq!(
            (&g["first"], &g["cursor"], &g["trial"]),
            (&json!(first), &cursor, &json!(true))
        );
    }
    assert_eq!((n.asked(), n.ran("act")), (0, 0));

    // The time of the look in the key: work at every look.
    let mut s = checked(&n);
    s["name"] = json!("Restless");
    let mut turn = 0;
    let restless = move |_: &Value, out: &mut dyn FnMut(&str), _: &AtomicBool| {
        turn += 1;
        out(&event(&format!("a@{turn}"), json!({})).to_string());
        End::Exit(0)
    };
    let t = trial(&n, s, Value::Null, restless);
    assert_eq!((&t["state"], &t["idle"]["n"]), (&json!("ok"), &json!(1)));
    assert!(t["idle"]["why"]
        .as_str()
        .unwrap()
        .contains("time of the look"));

    // The second look fails: that is said, and the trial is good.
    let mut s = checked(&n);
    s["name"] = json!("Shy");
    let shy = |given: &Value, out: &mut dyn FnMut(&str), _: &AtomicBool| {
        if given["first"] == true {
            return End::Exit(0);
        }
        out(&json!({ "error": "not twice, s3cret-value" }).to_string());
        End::Exit(1)
    };
    let t = trial(&n, s, Value::Null, shy);
    assert_eq!(
        (&t["state"], &t["idle"]["compared"]),
        (&json!("ok"), &json!(false))
    );
    assert!(t["idle"]["why"].as_str().unwrap().starts_with("not twice"));

    // With an example nothing is compared.
    let mut s = checked(&n);
    s["name"] = json!("Sampled");
    let t = trial(&n, s, json!({ "key": "x" }), |_, _, _| End::Exit(0));
    assert_eq!((&t["state"], t.get("idle")), (&json!("ok"), None));
    assert_eq!(n.ran("check"), 1);

    // No check: a trial says what the time costs, and so do `check` and `get`.
    let mut s = whole(&n.dir);
    s["name"] = json!("By time");
    let said = n.call("check", json!({ "spec": s }))["wakes"].clone();
    let id = n.made(s);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    let v = n.get(&id);
    assert_eq!((&v["wakes"], &v["trial"]["wakes"]), (&said, &said));
    assert_eq!(
        (&said["by"], v["trial"].get("idle")),
        (&json!("time"), None)
    );
    assert!(said["idle_calls_per_day"].as_u64().unwrap() > 0);
}

#[test]
fn a_trial_and_an_event_of_before_are_read_as_they_were() {
    let old = json!({ "version": 1, "state": "ok", "events": [], "at_ms": 5 });
    let t: Trial = serde_json::from_value(old).unwrap();
    assert_eq!((t.wakes.clone(), t.idle.clone()), (None, None));
    let back = json!(t);
    assert!(back.get("wakes").is_none() && back.get("idle").is_none());
    let e = event_of(&json!({ "key": "a", "matters": 7 }), 0).unwrap();
    assert!(
        json!(e).get("wish").is_none(),
        "without a queue it is nothing"
    );
}

// ---- before and after ----

/// A look every half an hour for a day.
const EVERY_S: u64 = 1800;
const LOOKS: u64 = 48;
const NOON: u64 = T0 + LOOKS / 2 * EVERY_S * 1000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Day {
    Quiet,
    NewEvent,
    DueTime,
    AwayThenNew,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// A whole Claude Code by interval: it looks itself.
    Asks,
    /// A queue behind a check, whose data has the time of the look.
    Polled,
    /// The same with `matters`.
    Matters,
}

/// How often the model is asked on that day. The same source for each way: a
/// request that waits for its review all day, and what the day brings.
fn calls(day: Day, way: Way) -> usize {
    let n = node();
    let mut s = checked(&n);
    s["trigger"]["every_s"] = json!(EVERY_S);
    if way == Way::Asks {
        s["work"].as_object_mut().unwrap().remove("check");
        s.as_object_mut().unwrap().remove("queue");
    }
    n.on("check", move |given, out, _| {
        let now = given["now_ms"].as_u64().unwrap();
        if day == Day::AwayThenNew && (NOON - 3 * EVERY_S * 1000..NOON).contains(&now) {
            out(&json!({ "error": "it does not answer" }).to_string());
            return End::Exit(1);
        }
        let mut there = vec![("request-1".to_string(), "open")];
        match day {
            Day::Quiet => {}
            Day::NewEvent | Day::AwayThenNew if now >= NOON => {
                there.push(("request-2".into(), "open"));
            }
            Day::DueTime if now >= NOON => there.push((format!("invoice-7@{NOON}"), "due")),
            _ => {}
        }
        for (key, state) in there {
            let mut e = event(&key, json!({ "state": state, "polled": now }));
            if way == Way::Matters {
                e["event"]["matters"] = json!(state);
            }
            out(&e.to_string());
        }
        out(&json!({ "cursor": now }).to_string());
        End::Exit(0)
    });
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        Ok(match &w.run.task {
            Some(key) if key == "request-1" => "[wait] the review; until 2027-03-01T08:00:00Z",
            Some(_) => "did it",
            None => "[skip]",
        }
        .into())
    }));
    let id = on_duty(&n, s);
    // The request is known when the day begins.
    if way != Way::Asks {
        n.after(0, &id);
        assert_eq!(counted(&n).0, 1);
    } else {
        n.e()
            .with(&id, |l| l.bot.state.next_ms = Some(T0 + EVERY_S * 1000))
            .unwrap();
    }
    for _ in 0..LOOKS {
        n.after(EVERY_S, &id);
    }
    counted(&n).0 as usize
}

#[test]
fn before_and_after_on_the_same_days() {
    println!("model calls on a day with a look every half an hour ({LOOKS})");
    println!("| the day | whole Claude by interval | queue + check, poll time in data | queue + check, `matters` |");
    println!("|---|---|---|---|");
    let all = LOOKS as usize;
    for (day, name, polled, after) in [
        (Day::Quiet, "quiet", all, 0),
        (Day::NewEvent, "one new event", all + 1, 1),
        (Day::DueTime, "a due time", all + 1, 1),
        (
            Day::AwayThenNew,
            "source away for 3 looks, then a new event",
            all - 3 + 1,
            1,
        ),
    ] {
        // Each on a node of its own, beside each other.
        let ways = [Way::Asks, Way::Polled, Way::Matters];
        let got = std::thread::scope(|all| {
            let day = ways.map(|w| all.spawn(move || calls(day, w)));
            day.map(|d| d.join().unwrap())
        });
        println!("| {name} | {} | {} | {} |", got[0], got[1], got[2]);
        assert_eq!(got, [all, polled, after], "{name}");
    }
}

// ---- as much model as the work needs (#227) ----

/// Three requests as they come; nobody can tell the last one by a rule.
const REQUESTS: [(&str, &str); 3] = [
    ("r1", "invoice 7 is wrong"),
    ("r2", "the page is slow"),
    ("r3", "it is wrong again"),
];

/// What one way of working came to on the same requests.
#[derive(Default)]
struct Came {
    is: Value,
    /// The arguments of each start of a Claude Code with tools.
    starts: Vec<Vec<String>>,
    /// How often the model was asked, without tools and with them.
    asked: usize,
    results: Vec<(String, String)>,
}

fn kind(text: &str) -> &'static str {
    match () {
        () if text.contains("invoice") => "billing",
        () if text.contains("slow") => "speed",
        () => "unclear",
    }
}

fn works(agent: Option<Value>) -> Came {
    let n = node();
    let mut s = spec();
    s["contract"] = json!(2);
    s["life"] = json!({ "kind": "persistent" });
    s["backfill"] = json!(true);
    let tools = agent.as_ref().is_some_and(|a| a["harness"].is_object());
    match agent {
        Some(a) if tools => {
            s = with_harness(&n.dir, &[]);
            s["work"]["agent"]["harness"] = a["harness"].clone();
            s["queue"] = json!({ "active": 1 });
            s["work"]["check"] = json!(["sh", "c"]);
            s["backfill"] = json!(true);
        }
        Some(a) => s["work"]["agent"] = a,
        None => {
            s["work"].as_object_mut().unwrap().remove("agent");
        }
    }
    let all = REQUESTS.map(|(key, text)| {
        json!({ "event": { "key": key, "target": "acme/app", "data": { "text": text } } })
    });
    n.prints("check", all.to_vec(), End::Exit(0));

    let wrote = Arc::new(Mutex::new(Vec::new()));
    let to = wrote.clone();
    n.on("act", move |given, _, _| {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let result = match &given["result"] {
            Value::String(said) => said.clone(),
            _ => kind(&text(&given["event"]["data"]["text"])).into(),
        };
        let key = text(&given["event"]["key"]);
        to.lock().unwrap().push((key, result));
        End::Exit(0)
    });
    *n.host.thinks.lock().unwrap() = Some(Arc::new(|_: &str, prompt: &str, _: Option<&str>| {
        // By the sense of it, where the rule finds no word.
        let is = kind(prompt);
        Ok(if is == "unclear" { "billing" } else { is }.to_string())
    }));
    let starts = Arc::new(Mutex::new(Vec::new()));
    let (to, done) = (starts.clone(), wrote.clone());
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        let at = profile::Placed::default();
        to.lock().unwrap().push(profile::args(&profile::Start {
            mode: "bypassPermissions",
            model: w.model,
            connectors: w.connectors,
            own: w.harness.map(|h| (h, &at)),
            ..Default::default()
        }));
        let key = w.run.task.clone().unwrap();
        done.lock().unwrap().push((key, "fixed".into()));
        Ok("fixed".into())
    }));

    let id = if tools { on_duty(&n, s) } else { n.started(s) };
    n.host.models.lock().unwrap().clear();
    for _ in 0..8 {
        n.after(60, &id);
    }
    let mut results = wrote.lock().unwrap().clone();
    results.sort();
    let starts = starts.lock().unwrap().clone();
    let asked = n.host.models.lock().unwrap().len();
    Came {
        is: n.get(&id)["mode"]["is"].clone(),
        starts,
        asked,
        results,
    }
}

#[test]
fn a_rule_a_judgement_and_work_in_a_repository_take_what_each_needs() {
    let rule = works(None);
    let judged = works(Some(json!({ "prompt": "Which kind is it?" })));
    let hands = json!({ "harness": { "tools": ["Read", "Edit"] } });
    let repository = works(Some(hands));
    println!("| the work | mode | asked | of them with tools | results |");
    println!("|---|---|---|---|---|");
    for (name, c) in [
        ("a rule", &rule),
        ("a text to judge", &judged),
        ("a repository", &repository),
    ] {
        let (with, all) = (c.starts.len(), &c.results);
        println!("| {name} | {} | {} | {with} | {all:?} |", c.is, c.asked);
    }
    let said = |c: &Came| -> Vec<String> { c.results.iter().map(|r| r.1.clone()).collect() };
    let is = |c: &Came| (c.is.clone(), c.asked, c.starts.len());

    assert_eq!(is(&rule), (json!("program"), 0, 0));
    assert_eq!(said(&rule), ["billing", "speed", "unclear"]);
    // One question for each, without a Claude Code and its tools; the unclear one is judged.
    assert_eq!(is(&judged), (json!("ask"), 3, 0));
    assert_eq!(said(&judged), ["billing", "speed", "billing"]);
    // Each a session of its own, with the named tools and nothing of the user's.
    assert_eq!(is(&repository), (json!("limited"), 3, 3));
    assert_eq!(said(&repository), ["fixed"; 3]);
    for start in &repository.starts {
        let after = |flag: &str| {
            let at = start.iter().position(|a| a == flag);
            at.map(|i| start[i + 1].as_str())
        };
        assert_eq!(after("--tools"), Some("Read,Edit"));
        assert_eq!(after("--setting-sources"), Some(""));
        assert!(start.iter().any(|a| a == "--strict-mcp-config"));
    }
}
