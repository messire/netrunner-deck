//! From the advice to the comparison, to the user's yes and back (#229).

use super::*;
use crate::compare::{Did, Side};
use crate::migrate::Called;

const DAY: u64 = 86_400;

/// A bot with a queue whose sessions only read and ask `docs`; 20 of them over 8 days.
fn seen(n: &Node, more: &'static [&'static str]) -> String {
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["queue"] = json!({ "active": 1 });
    s["work"]["agent"]["connectors"] = json!(["docs"]);
    let id = queue_started(n, s);
    let turn = AtomicU64::new(0);
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        (w.on)(Sign::Init(
            &json!({ "tools": ["Read", "Write"], "skills": ["review"] }),
        ));
        (w.on)(Sign::Working);
        for name in ["Read", "skill/review", "mcp/docs"] {
            (w.on)(Sign::Used(name));
        }
        // A rare one, once.
        if turn.fetch_add(1, Ordering::Relaxed) == 7 {
            more.iter().for_each(|name| (w.on)(Sign::Used(name)));
        }
        Ok("a private word: done".into())
    }));
    for i in 0..20 {
        let event = json!({ "key": format!("k{i}"), "data": { "text": "a private word" } });
        n.call("event", json!({ "id": id, "event": event }));
        n.after(DAY * 2 / 5, &id);
    }
    id
}

fn over(n: &Node, id: &str) -> Value {
    for _ in 0..4000 {
        let last = n.e().read_live(id, |l| l.compare.last.clone()).unwrap();
        if last.as_ref().is_some_and(|r| r.state != "running") {
            // Asked after the end was seen: asked before it, it could still say "running".
            let v = n.call("advise", json!({ "id": id }));
            return if v["comparison"].is_null() {
                json!(last)
            } else {
                v["comparison"].clone()
            };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the comparison never ended");
}

/// All of the bot that a comparison has no business with.
fn untouched(n: &Node, id: &str) -> Value {
    let kept = |f: &str| std::fs::read_to_string(n.dir.join(id).join(f)).unwrap_or_default();
    let mut state: Value = serde_json::from_str(&kept("state.json")).unwrap();
    for count in ["ai_used", "ai_total", "ai_day"] {
        state[count] = Value::Null;
    }
    let files = [
        "used.json",
        "told.json",
        "tasks.json",
        "history.jsonl",
        "bot.json",
        "runs.json",
    ];
    json!([
        state,
        files.map(kept),
        n.call("diff", json!({ "id": id, "from": 1, "version": 1 }))
    ])
}

fn answers() -> Value {
    json!([{ "event": { "key": "e1", "data": "x" }, "expect": ["looks fine"], "answers": { "docs": { "search": "page" } } }])
}

#[test]
fn what_its_sessions_used_is_noted_by_name_and_becomes_a_draft_that_nobody_applies() {
    let n = node();
    let id = seen(&n, &["Bash"]);
    let file = std::fs::read_to_string(n.dir.join(&id).join("used.json")).unwrap();
    assert!(
        file.contains(r#""skill/review""#) && !file.contains("private"),
        "{file}"
    );
    let asked = n.asked();
    let v = n.call("advise", json!({ "id": id }));
    assert_eq!(
        (v["is"].as_str(), v["from"]["version"].as_u64()),
        (Some("draft"), Some(1)),
        "{v}"
    );
    let agent = &v["draft"]["work"]["agent"];
    assert_eq!(agent["harness"]["tools"], json!(["Bash", "Read", "Skill"]));
    assert_eq!(agent["harness"]["needs"], json!(["skill/review"]));
    assert_eq!(agent["connectors"], json!(["docs"]));
    assert!(
        v["risks"][0].as_str().unwrap().contains("Bash (1 of 20)"),
        "{v}"
    );
    let now = n.get(&id);
    assert_eq!(
        (now["version"].as_u64(), now["last_version"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(n.asked(), asked, "no model is asked for advice");
    // It needs a shell: that cannot be tried without its hands, and is said before anybody is asked.
    let p = n.call("compare", json!({ "id": id, "examples": answers() }));
    assert_eq!(p["plan"]["can"], false);
    assert!(
        p["plan"]["why"][0]
            .as_str()
            .unwrap()
            .contains("it works with Bash"),
        "{p}"
    );
    let go = json!({ "id": id, "examples": answers(), "confirm": true });
    assert_eq!(n.refused("compare", go), "cannot_compare");
}

#[test]
fn a_whole_claude_is_compared_with_stand_ins_and_nothing_of_the_bot_moves() {
    let n = node();
    let id = seen(&n, &[]);
    let sides = Arc::new(Mutex::new(Vec::new()));
    let (seen_by, looks) = (sides.clone(), Arc::new(AtomicU64::new(0)));
    let looked = looks.clone();
    *n.host.side.lock().unwrap() = Some(Arc::new(move |s: &Side| {
        if s.look {
            looked.fetch_add(1, Ordering::Relaxed);
            return Ok(Did::default());
        }
        let own = s.whole.harness.is_some();
        assert_eq!(s.answers["docs"]["search"], "page");
        assert_eq!(s.names, ["skill/review"]);
        assert!(s.whole.prompt.contains("BEGIN EVENT") && s.whole.prompt.contains("e1"));
        seen_by.lock().unwrap().push(own);
        let call = Called {
            tool: "mcp__docs__search".into(),
            ..Default::default()
        };
        let cost = json!({ "ai": 1, "turns": 3, "in": if own { 100 } else { 900 }, "usd": 0.5 });
        Ok(Did {
            text: "It looks fine.".into(),
            cost,
            calls: vec![call],
        })
    }));
    // Without answers for its server the real one would be needed.
    let bare = json!([{ "event": { "key": "e1" } }]);
    let p = n.call("compare", json!({ "id": id, "examples": bare }));
    assert!(
        p["plan"]["why"][0]
            .as_str()
            .unwrap()
            .contains("no answers of docs"),
        "{p}"
    );

    let before = untouched(&n, &id);
    let told = n.host.over.lock().unwrap().len();
    let v = n.call("advise", json!({ "id": id }));
    let p = n.call(
        "compare",
        json!({ "id": id, "draft": v["id"], "examples": answers() }),
    );
    assert_eq!(p["plan"]["can"], true, "{p}");
    assert_eq!(
        (p["plan"]["calls"].as_u64(), p["plan"]["per_day"].as_u64()),
        (Some(2), Some(1440))
    );
    assert!(sides.lock().unwrap().is_empty(), "a plan asks nobody");
    n.call(
        "compare",
        json!({ "id": id, "draft": v["id"], "examples": answers(), "confirm": true }),
    );
    let r = over(&n, &id);
    assert_eq!(*sides.lock().unwrap(), [false, true]);
    assert!(looks.load(Ordering::Relaxed) >= 2);
    assert_eq!(
        (r["same"].as_u64(), r["may_apply"].as_bool()),
        (Some(1), Some(true)),
        "{r}"
    );
    assert_eq!(
        (r["from"]["tokens"].as_u64(), r["to"]["tokens"].as_u64()),
        (Some(900), Some(100))
    );
    assert_eq!(untouched(&n, &id), before);
    let runs = n.host.over.lock().unwrap()[told..].to_vec();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|r| r.why == Some(Why::Service)));
    assert_eq!(
        n.get(&id)["version"],
        1,
        "a good comparison applies nothing"
    );
}

#[test]
fn a_draft_that_lost_what_it_needs_is_worse_and_a_limit_breaks_off() {
    let n = node();
    let id = seen(&n, &[]);
    let limit = Arc::new(AtomicBool::new(false));
    let limited = limit.clone();
    *n.host.side.lock().unwrap() = Some(Arc::new(move |s: &Side| match s.whole.harness {
        _ if s.look => Ok(Did::default()),
        Some(_) if limited.load(Ordering::Relaxed) => Err(AskError::Later {
            reason: "the account's usage limit is reached".into(),
            until_ms: None,
        }),
        Some(_) => Err(AskError::Failed("skill/review is not on this node".into())),
        None => Ok(Did {
            text: "looks fine".into(),
            ..Default::default()
        }),
    }));
    let go = json!({ "id": id, "examples": answers(), "confirm": true });
    n.call("compare", go.clone());
    let r = over(&n, &id);
    assert_eq!(
        (r["worse"].as_u64(), r["may_apply"].as_bool()),
        (Some(1), Some(false)),
        "{r}"
    );
    assert!(r["lines"][0]["to"]["error"]
        .as_str()
        .unwrap()
        .contains("not on this node"));
    limit.store(true, Ordering::Relaxed);
    let used = n.get(&id)["ai_today"].as_u64().unwrap();
    n.call("compare", go);
    let r = over(&n, &id);
    assert_eq!(
        (r["state"].as_str(), r["may_apply"].as_bool()),
        (Some("failed"), Some(false))
    );
    assert!(r["reason"].as_str().unwrap().contains("usage limit"));
    assert_eq!(
        n.get(&id)["ai_today"],
        used + 1,
        "the refused one was no call"
    );
}

/// The bot of the other tests with an event through, and a draft with a smaller model.
fn asks(n: &Node, per_day: u32) -> (String, Value) {
    let mut s = spec();
    s["backfill"] = json!(true);
    s["limits"] = json!({ "ai_per_day": per_day });
    n.prints("check", vec![pr("a"), json!({ "cursor": 7 })], End::Exit(0));
    let id = n.started(s);
    n.after(0, &id);
    assert_eq!(n.ran("act"), 1);
    let mut draft = n.get(&id)["spec"].clone();
    draft["work"]["agent"]["model"] = json!("haiku");
    (id, draft)
}

#[test]
fn a_cheaper_draft_that_misses_what_is_expected_is_worse_and_no_act_runs() {
    let n = node();
    let (id, draft) = asks(&n, 50);
    let before = untouched(&n, &id);
    let ran = n.host.ran.lock().unwrap().len();
    let says = [
        "Line 3 loses the lock.",
        "[skip]",
        "Fine.",
        "fine.",
        "One way.",
        "Another.",
    ];
    let says = says.map(|t| Ok(t.to_string()));
    n.host.answers.lock().unwrap().extend(says);
    let example =
        |key: &str, expect: Value| json!({ "event": { "key": key, "data": 1 }, "expect": expect });
    let examples = [
        example("lost-lock", json!(["lock"])),
        example("b", json!([])),
        example("c", json!([])),
    ];
    let v = n.call(
        "compare",
        json!({ "id": id, "spec": draft, "examples": examples, "confirm": true }),
    );
    assert_eq!(
        (v["plan"]["calls"].as_u64(), v["plan"]["unjudged"].as_u64()),
        (Some(6), Some(2))
    );
    let r = over(&n, &id);
    let verdicts: Vec<_> = (0..3)
        .map(|i| r["lines"][i]["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["worse", "same", "other"]);
    assert_eq!(
        (r["missed"].as_u64(), r["unjudged"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(r["may_apply"], false, "a gain with a regression is no gain");
    assert_eq!(r["lines"][0]["from"]["target"], "acme/app");
    assert_eq!(
        n.host.ran.lock().unwrap().len(),
        ran,
        "no program ran: neither check nor act"
    );
    assert_eq!(untouched(&n, &id), before);
}

#[test]
fn a_plan_names_the_limits_and_leaves_the_bot_its_part_of_the_day() {
    let n = node();
    let (id, mut draft) = asks(&n, 10);
    let event = json!([{ "event": { "key": "a" } }, { "event": { "key": "b" } }, { "event": { "key": "c" } }]);
    let v = n.call(
        "compare",
        json!({ "id": id, "spec": draft, "examples": event }),
    );
    let p = &v["plan"];
    // Two are used (one by its trial), two stay the bot's, six are asked for.
    assert_eq!(
        (p["used"].as_u64(), p["keeps"].as_u64(), p["can"].as_bool()),
        (Some(2), Some(2), Some(true))
    );
    let mut more = event.as_array().unwrap().clone();
    more.push(json!({ "event": { "key": "d" } }));
    let v = n.call(
        "compare",
        json!({ "id": id, "spec": draft, "examples": more }),
    );
    assert!(
        v["plan"]["why"][0]
            .as_str()
            .unwrap()
            .contains("it takes 8 calls"),
        "{v}"
    );
    draft["permissions"]["actions"] = json!([{ "kind": "github.review", "target": "acme/other" }]);
    let v = n.call(
        "compare",
        json!({ "id": id, "spec": draft, "examples": event }),
    );
    assert!(
        v["plan"]["why"][0]
            .as_str()
            .unwrap()
            .contains("only that is compared"),
        "{v}"
    );
}

#[test]
fn an_agent_on_another_node_gets_the_plan_and_no_more() {
    let relay = crate::relay::Relay::default();
    for (method, word) in [("compare", "confirm"), ("advise", "declined")] {
        let ask = |params| {
            relay
                .ask("vps", method, params, Duration::ZERO)
                .unwrap_err()
                .0
        };
        assert_eq!(ask(json!({ "id": "a", word: true })), "users_own");
        assert_eq!(
            ask(json!({ "id": "a" })),
            "no_deck",
            "only a Deck is missing"
        );
    }
}

#[test]
fn a_no_is_kept_until_the_advice_is_another() {
    let mut n = node();
    let id = seen(&n, &[]);
    let v = n.call("advise", json!({ "id": id }));
    let no = json!({ "id": id, "draft": v["id"], "declined": true });
    assert_eq!(n.call("advise", no.clone())["declined"], true);
    n.restart();
    assert_eq!(n.call("advise", json!({ "id": id }))["declined"], true);
    n.e()
        .with(&id, |l| {
            l.used.names.insert("Grep".into(), Default::default());
        })
        .unwrap();
    assert_eq!(n.call("advise", json!({ "id": id }))["declined"], false);
    assert_eq!(n.refused("advise", no), "conflict");
}

#[test]
fn applied_it_is_a_version_of_its_own_and_the_way_back_delivers_nothing_twice() {
    let n = node();
    let (id, _) = asks(&n, 50);
    n.call(
        "event",
        json!({ "id": id, "event": { "key": "waits", "target": "acme/app" } }),
    );
    let read = n.call("advise", json!({ "id": id }));
    let mut draft = n.get(&id)["spec"].clone();
    draft["work"]["agent"]["model"] = json!("haiku");
    // Somebody else changed the bot since the advice was read.
    let now = n.get(&id)["revision"].clone();
    n.call(
        "update",
        json!({ "id": id, "revision": now, "set": { "about": "of Atlas" } }),
    );
    let apply = |revision: &Value| json!({ "id": id, "revision": revision, "spec": draft });
    assert_eq!(
        n.refused("update", apply(&read["from"]["revision"])),
        "conflict"
    );
    let state = || {
        n.e()
            .read(&id, |b| {
                json!([b.state.cursor, b.state.done, b.state.events])
            })
            .unwrap()
    };
    let before = state();
    let v = n.call("update", apply(&n.get(&id)["revision"]));
    let new = v["last_version"].as_u64().unwrap();
    assert_ne!(v["version"], new, "not before its trial");
    n.call("trial", json!({ "id": id, "version": new, "apply": true }));
    n.settle(&id);
    assert_eq!(
        (n.get(&id)["version"].as_u64(), state()),
        (Some(new), before.clone())
    );
    let back = json!({ "id": id, "version": new - 1, "revision": n.get(&id)["revision"] });
    n.call("use", back);
    assert_eq!(
        (n.get(&id)["version"].as_u64(), state()),
        (Some(new - 1), before)
    );
    let writes = n.ran("act");
    n.after(60, &id);
    n.after(60, &id);
    assert_eq!(n.ran("act"), writes + 1, "only the event that waited");
}

#[test]
fn one_cut_by_the_node_is_failed_and_goes_into_no_copy() {
    let mut n = node();
    let id = seen(&n, &[]);
    n.e()
        .with(&id, |l| {
            l.compare.last = Some(crate::compare::Report {
                draft: "d".into(),
                state: "running".into(),
                ..Default::default()
            });
        })
        .unwrap();
    assert_eq!(n.get(&id)["comparing"], 0);
    n.restart();
    let last = n
        .e()
        .read_live(&id, |l| l.compare.last.clone())
        .unwrap()
        .unwrap();
    assert_eq!((last.state.as_str(), last.may_apply), ("failed", false));
    n.call("backup.now", json!({}));
    let mut names = Vec::new();
    let mut dirs = vec![ledger::beside(&n.dir, "backup")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            } else {
                names.push(e.file_name().into_string().unwrap());
            }
        }
    }
    assert!(names.contains(&"state.json".into()) && !names.contains(&"compare.json".into()));
}
