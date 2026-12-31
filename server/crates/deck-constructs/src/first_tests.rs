//! Two stages within one bot (#228): what the first one settles, what goes
//! on, and that nobody is asked twice for one event.

use super::life_tests::{home, node_at, snapshots, stop_snapshots};
use super::*;
use crate::store::WROTE;

const FIRST: &str = "first of two stages";
/// Before every "next" and "unsure" the main stage is asked as well.
const BOTH: [&str; 2] = ["haiku", "opus"];

fn event(kind: &str) -> Value {
    json!({ "event": { "key": kind, "target": "acme/app", "data": { "text": kind } } })
}

/// Answers by the event: as a small model would that knows its limits.
fn thinks(system: &str, prompt: &str, model: Option<&str>) -> Result<String, AskError> {
    if model == Some("gone") {
        return Err(AskError::Failed("model gone is not allowed here".into()));
    }
    let has = |word: &str| prompt.contains(&format!("\"text\": \"{word}"));
    if !system.contains(FIRST) {
        return Ok("the whole answer".into());
    }
    let (route, result) = match () {
        () if has("simple") => ("done", "the whole answer"),
        () if has("quiet") => ("done", "[skip]"),
        () if has("odd") => ("unsure", "two topics in one"),
        () if has("wrong") => return Ok("Sure, that is a simple one!".into()),
        () if has("empty") => return Ok(" \n".into()),
        () if has("long") => return Ok("x".repeat(DATA_MAX + 1)),
        () => ("next", "it is about the build"),
    };
    Ok(json!({ "route": route, "result": result }).to_string())
}

fn first(unsure: &str) -> Value {
    json!({ "prompt": "A simple question? Answer it.", "model": "haiku", "unsure": unsure })
}

/// `check`, two stages, `act`.
fn programs(unsure: &str) -> Value {
    let mut s = spec();
    s["contract"] = json!(2);
    s["life"] = json!({ "kind": "persistent" });
    s["backfill"] = json!(true);
    s["work"]["agent"] = json!({ "prompt": "Answer it.", "model": "opus", "first": first(unsure) });
    s
}

/// The main stage is a whole Claude Code with a queue.
fn sessions(n: &Node, unsure: &str) -> Value {
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["life"] = json!({ "kind": "persistent" });
    s["queue"] = json!({ "active": 1 });
    s["work"]["agent"] =
        json!({ "prompt": "Do it.", "model": "opus", "workspace": n.dir, "first": first(unsure) });
    s
}

fn ready(n: &Node) {
    *n.host.thinks.lock().unwrap() = Some(Arc::new(thinks));
    *n.host.session.lock().unwrap() = Some(Arc::new(|w: &Whole, _: &AtomicBool| {
        (w.on)(Sign::Working);
        (w.on)(Sign::Cost(&of_model(w.model)));
        Ok("did it".into())
    }));
    n.host.costs.store(true, Ordering::Relaxed);
}

fn asks(n: &Node, unsure: &str) -> String {
    ready(n);
    let id = n.started(programs(unsure));
    fresh(n);
    id
}

fn queue_of(n: &Node, unsure: &str) -> String {
    ready(n);
    queue_started(n, sessions(n, unsure))
}

fn fresh(n: &Node) {
    n.host.models.lock().unwrap().clear();
    n.host.over.lock().unwrap().clear();
}

/// The models asked since the last time, in their order.
fn models(n: &Node) -> Vec<String> {
    let all = std::mem::take(&mut *n.host.models.lock().unwrap());
    all.into_iter().map(Option::unwrap_or_default).collect()
}

fn comes(n: &Node, id: &str, kind: &str) {
    n.prints("check", vec![event(kind)], End::Exit(0));
    n.after(60, id);
}

fn given(n: &Node, id: &str, kind: &str) {
    n.call("event", json!({ "id": id, "event": event(kind)["event"] }));
    n.after(1, id);
}

fn told(n: &Node) -> Vec<(Out, u32)> {
    let runs = std::mem::take(&mut *n.host.over.lock().unwrap());
    let runs = runs.into_iter().filter(|r| !r.look);
    runs.map(|r| (r.out, r.asked)).collect()
}

fn history(n: &Node, id: &str) -> Vec<RunRecord> {
    let all = n.e().read(id, |b| b.history.clone()).unwrap();
    all.into_iter().filter(|r| r.kind == "work").collect()
}

fn last_act(n: &Node) -> Value {
    let ran = n.host.ran.lock().unwrap();
    let act = ran.iter().rev().find(|(s, _)| s == "act");
    act.map_or(Value::Null, |(_, i)| i["result"].clone())
}

fn task(n: &Node, id: &str, key: &str) -> Value {
    let all = n.call("task.list", json!({ "id": id }))["tasks"].clone();
    let all = all.as_array().unwrap().iter();
    all.into_iter().find(|t| t["key"] == key).unwrap().clone()
}

fn prompts(n: &Node) -> Vec<String> {
    std::mem::take(&mut *n.host.prompts.lock().unwrap())
}

#[test]
fn a_simple_event_ends_in_the_first_stage_and_a_complex_one_goes_on() {
    let n = node();
    let id = asks(&n, "next");
    comes(&n, &id, "simple");
    assert_eq!(models(&n), ["haiku"]);
    assert_eq!((n.ran("act"), last_act(&n)), (1, json!("the whole answer")));
    prompts(&n);
    comes(&n, &id, "complex");
    assert_eq!(models(&n), BOTH);
    assert_eq!((n.ran("act"), last_act(&n)), (2, json!("the whole answer")));
    let given = prompts(&n);
    assert!(given[0].starts_with("A simple question?") && !given[0].contains("BEGIN NOTE"));
    assert!(given[1].starts_with("Answer it.") && given[1].contains("\"text\": \"complex\""));
    let note = given[1].split("BEGIN NOTE").nth(2).unwrap();
    assert!(note.contains("it is about the build"), "{note}");
    comes(&n, &id, "quiet");
    assert_eq!((models(&n).len(), n.ran("act")), (1, 2));
    // One result an event, and every call counted.
    let confirmed = Out::Confirmed;
    assert_eq!(
        told(&n),
        [(confirmed, 1), (confirmed, 2), (Out::Nothing, 1)]
    );
    let runs = history(&n, &id);
    let cost = |r: &RunRecord| (r.ai, r.cost.clone());
    assert_eq!(cost(&runs[0]), (1, json!({ "haiku": 1 })));
    assert_eq!(cost(&runs[1]), (2, json!({ "haiku": 1, "opus": 1 })));
    // (And the trial took one: there was no event to try.)
    assert_eq!(n.get(&id)["pending"], 0);
}

#[test]
fn a_task_is_settled_without_a_session_or_gets_one() {
    let n = node();
    let id = queue_of(&n, "next");
    given(&n, &id, "simple");
    assert_eq!(models(&n), ["haiku"]);
    let t = task(&n, &id, "simple");
    assert_eq!(
        (&t["state"], &t["result"]),
        (&json!("done"), &json!("the whole answer"))
    );
    prompts(&n);
    given(&n, &id, "complex");
    assert_eq!(models(&n), BOTH);
    assert_eq!(task(&n, &id, "complex")["result"], "did it");
    given(&n, &id, "quiet");
    assert_eq!(models(&n), ["haiku"]);
    // What the first stage settles is no work done.
    assert_eq!(
        told(&n),
        [(Out::Nothing, 1), (Out::Said, 2), (Out::Nothing, 1)]
    );
    let runs = history(&n, &id);
    let is: Vec<_> = runs.iter().map(|r| (r.ai, r.cost.clone())).collect();
    let (one, two) = (json!({ "haiku": 1 }), json!({ "haiku": 1, "opus": 1 }));
    assert_eq!(is, [(1, one.clone()), (2, two), (1, one)]);
    assert_eq!(n.get(&id)["ai_today"], 4);
}

#[test]
fn a_bot_for_one_job_does_not_end_with_what_the_first_stage_settles() {
    let n = node();
    ready(&n);
    let mut s = sessions(&n, "next");
    s["life"] = json!({ "kind": "once" });
    let id = queue_started(&n, s);
    given(&n, &id, "simple");
    (0..5).for_each(|_| n.after(60, &id));
    assert_eq!(models(&n), ["haiku"]);
    assert_eq!(n.get(&id)["life"]["ending"], Value::Null);
    given(&n, &id, "complex");
    assert_eq!(models(&n), BOTH);
    n.after(60, &id);
    n.until(&id, |v| v["life"]["ending"] == "confirmed");
}

#[test]
fn what_may_not_leave_the_workspace_is_not_shown_to_the_first_stage() {
    let n = node();
    let id = queue_of(&n, "next");
    n.host.kept.store(true, Ordering::Relaxed);
    given(&n, &id, "simple");
    n.after(60, &id);
    assert_eq!((models(&n), prompts(&n)), (Vec::new(), Vec::new()));
    assert_eq!(n.get(&id)["ai_today"], 0);
    assert_ne!(task(&n, &id, "simple")["state"], "done");
    // Once it may, nothing was lost.
    n.host.kept.store(false, Ordering::Relaxed);
    (0..20).for_each(|_| n.after(600, &id));
    assert_eq!(models(&n), ["haiku"]);
    assert_eq!(task(&n, &id, "simple")["state"], "done");
}

#[test]
fn what_it_cannot_tell_goes_by_the_rule() {
    for kind in ["odd", "wrong", "empty", "long"] {
        // On to the main stage.
        let n = node();
        let id = asks(&n, "next");
        comes(&n, &id, kind);
        assert_eq!((models(&n).len(), n.ran("act")), (2, 1), "{kind}");
        assert_eq!(n.get(&id)["attention"], 0);

        // Or to the user, and nothing by itself after that.
        let n = node();
        let id = asks(&n, "stop");
        comes(&n, &id, kind);
        for _ in 0..5 {
            n.after(600, &id);
        }
        assert_eq!((models(&n).len(), n.ran("act")), (1, 0), "{kind}");
        let v = n.get(&id);
        assert_eq!(
            (&v["attention"], &v["events"][0]["stage"]),
            (&json!(1), &json!("failed"))
        );
        let why = v["events"][0]["error"].as_str().unwrap();
        let of = match kind {
            "odd" => "two topics in one",
            "wrong" => "Sure, that is a simple one!",
            "long" => "too long",
            _ => "cannot be used",
        };
        assert!(why.contains("could not tell") && why.contains(of), "{why}");
        // Taken up again it goes to the main stage.
        n.call("retry", json!({ "id": id }));
        n.after(0, &id);
        assert_eq!((models(&n), n.ran("act")), (vec!["opus".into()], 1));
        let of = history(&n, &id).iter().map(|r| r.ai).sum::<u32>();
        assert_eq!(of, 2, "each call stands in the history once");

        // The same for a task.
        let mut n = node();
        let id = queue_of(&n, "stop");
        given(&n, &id, kind);
        n.restart();
        for _ in 0..3 {
            n.after(600, &id);
        }
        assert_eq!(models(&n), ["haiku"]);
        assert_eq!(task(&n, &id, kind)["state"], "failed");
        assert_eq!(n.get(&id)["attention"], 1);
        n.call("retry", json!({ "id": id }));
        n.after(0, &id);
        n.after(1, &id);
        assert_eq!(models(&n), ["opus"]);
        assert_eq!(task(&n, &id, kind)["state"], "done");
        let runs = history(&n, &id);
        assert_eq!(runs.iter().map(|r| r.ai).collect::<Vec<_>>(), [1, 1]);
    }
}

#[test]
fn a_quota_that_ends_between_the_stages_waits_there() {
    for queue in [false, true] {
        let n = node();
        let id = if queue {
            queue_of(&n, "next")
        } else {
            asks(&n, "next")
        };
        // One call is left.
        let max = if queue { 1440 } else { 50 };
        let left = |used| {
            let day = schedule::day_of(n.host.now_ms());
            n.e()
                .with(&id, |l| {
                    (l.bot.state.ai_day, l.bot.state.ai_used) = (day, used);
                })
                .unwrap();
        };
        left(max - 1);
        if queue {
            given(&n, &id, "complex");
        } else {
            comes(&n, &id, "complex");
        }
        for _ in 0..3 {
            n.after(700, &id);
        }
        assert_eq!(models(&n), ["haiku"], "queue: {queue}");
        let v = n.get(&id);
        assert_eq!((&v["pending"], &v["attention"]), (&json!(1), &json!(0)));
        assert!(v["waiting"].as_str().unwrap().contains("AI calls"), "{v}");
        left(0);
        n.after(700, &id);
        n.after(700, &id);
        assert_eq!(models(&n), ["opus"], "queue: {queue}");
        assert_eq!(n.get(&id)["pending"], 0);
        let runs = history(&n, &id);
        assert_eq!(runs.iter().map(|r| r.ai).sum::<u32>(), 2);
        assert_eq!(told(&n).iter().map(|r| r.1).sum::<u32>(), 2);

        // None left at all: it waits in the first.
        left(max);
        if queue {
            given(&n, &id, "simple");
        } else {
            comes(&n, &id, "simple");
        }
        assert_eq!(models(&n).len(), 0);
        left(0);
        n.after(700, &id);
        n.after(700, &id);
        assert_eq!(models(&n), ["haiku"]);
    }
}

#[test]
fn the_account_s_limit_in_the_main_stage_asks_the_first_no_second_time() {
    let n = node();
    let id = queue_of(&n, "next");
    let asked = Arc::new(AtomicU64::new(0));
    *n.host.session.lock().unwrap() = Some(Arc::new(move |_: &Whole, _: &AtomicBool| {
        if asked.fetch_add(1, Ordering::Relaxed) > 0 {
            return Ok("did it".into());
        }
        Err(AskError::Later {
            reason: "the plan's limit".into(),
            until_ms: None,
        })
    }));
    given(&n, &id, "complex");
    assert_eq!(n.get(&id)["ai_today"], 1, "the refused one was no call");
    n.after(700, &id);
    assert_eq!(models(&n), ["haiku", "opus", "opus"]);
    let runs = history(&n, &id);
    assert_eq!(runs.iter().map(|r| r.ai).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(told(&n), [(Out::Stopped, 1), (Out::Said, 1)]);
}

#[test]
fn a_model_that_is_refused_is_told_and_no_other_is_tried() {
    for queue in [false, true] {
        for stage in ["first", "main"] {
            let n = node();
            ready(&n);
            let mut s = if queue {
                sessions(&n, "next")
            } else {
                programs("next")
            };
            let agent = &mut s["work"]["agent"];
            let of = if stage == "first" {
                &mut agent["first"]
            } else {
                &mut *agent
            };
            of["model"] = json!("gone");
            *n.host.session.lock().unwrap() = Some(Arc::new(|w: &Whole, _: &AtomicBool| {
                thinks("", w.prompt, w.model)
            }));
            let id = queue_started(&n, s);
            if queue {
                given(&n, &id, "complex");
            } else {
                n.e()
                    .with(&id, |l| l.bot.state.next_ms = Some(n.host.now_ms()))
                    .unwrap();
                comes(&n, &id, "complex");
            }
            for _ in 0..6 {
                n.after(3600, &id);
            }
            let asked = models(&n);
            let other = if stage == "first" { "opus" } else { "haiku" };
            let others = asked.iter().filter(|m| *m == other).count();
            assert_eq!(others, usize::from(stage == "main"), "{asked:?}");
            assert!(asked.iter().filter(|m| *m == "gone").count() >= 2);
            assert!(asked.iter().all(|m| m == "gone" || m == other));
            let v = n.get(&id);
            assert_eq!(v["attention"], 1, "{v}");
            let runs = history(&n, &id);
            let why = runs.last().unwrap().reason.clone().unwrap();
            assert!(why.contains("model gone is not allowed here"), "{why}");
            assert_eq!(why.contains("the first stage (gone)"), stage == "first");
        }
    }
}

#[test]
fn the_same_event_again_asks_nobody() {
    let mut n = node();
    let id = asks(&n, "next");
    for kind in ["simple", "complex"] {
        for _ in 0..4 {
            comes(&n, &id, kind);
        }
        n.restart();
        comes(&n, &id, kind);
    }
    assert_eq!((models(&n).len(), n.ran("act")), (3, 2));
    let id = {
        let mut s = sessions(&n, "next");
        s["name"] = json!("Queue");
        queue_started(&n, s)
    };
    for kind in ["simple", "complex"] {
        given(&n, &id, kind);
        given(&n, &id, kind);
    }
    assert_eq!(models(&n).len(), 3);
}

/// After every single write of the work on one event: the first stage is
/// asked once more only when its answer was not on disk, the write outside
/// comes once, and what is on disk of the first call stands in the history once.
#[test]
fn a_crash_after_any_write_asks_the_first_stage_once() {
    for queue in [false, true] {
        for kind in ["complex", "simple"] {
            let n = home();
            let id = if queue {
                queue_of(&n, "next")
            } else {
                asks(&n, "next")
            };
            let (snaps, count) = snapshots(&n.at.0);
            // How often `act` ran at each of these moments.
            let acts = Arc::new(Mutex::new(Vec::new()));
            let (host, a) = (n.host.clone(), acts.clone());
            let seen: crate::store::OnWrite = Arc::new(move || {
                let ran = host.ran.lock().unwrap();
                let acted = ran.iter().filter(|(s, _)| s == "act").count();
                a.lock().unwrap().push(acted);
            });
            WROTE.lock().unwrap().push((n.at.0.clone(), seen));
            if queue {
                given(&n, &id, kind);
            } else {
                comes(&n, &id, kind);
            }
            stop_snapshots(&n.at.0);
            let acts = acts.lock().unwrap().clone();
            // (The last one may still be on its way.)
            let all = count.load(Ordering::Relaxed).min(acts.len() as u64);
            let (mut kept, mut before) = (0, 0);
            for k in 0..all {
                let at = snaps.0.join(k.to_string());
                let state = at.join("constructs").join(&id).join("state.json");
                let state: Value = serde_json::from_slice(&std::fs::read(state).unwrap()).unwrap();
                let route = &state["events"][0]["first"]["route"];
                let known = route.is_string() || state["done"] != json!([]);
                let host = Arc::new(Fake::default());
                host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
                let m = node_at(&at, host);
                ready(&m);
                let had = acts[k as usize] as i32;
                m.on("verify", move |_, _, _| End::Exit(i32::from(had == 0)));
                if queue {
                    m.n_after(&id);
                    if state["events"] == json!([]) && state["done"] == json!([]) {
                        // The event itself was not on disk: nobody was told it was taken.
                        continue;
                    }
                } else {
                    m.prints("check", vec![event(kind)], End::Exit(0));
                }
                for _ in 0..4 {
                    m.after(60, &id);
                }
                let asked = models(&m);
                let small = asked.iter().filter(|a| *a == "haiku").count();
                let of = format!("{kind}, queue {queue}, write {k} of {all}: {asked:?}");
                assert_eq!(small, usize::from(!known), "{of}");
                assert_eq!(m.get(&id)["pending"], 0, "{of}");
                if queue {
                    assert_eq!(task(&m, &id, kind)["state"], "done", "{of}");
                } else {
                    assert_eq!(had as usize + m.ran("act"), 1, "{of}");
                }
                if known && state["done"] == json!([]) {
                    kept += 1;
                    let runs = history(&m, &id);
                    let costs = runs.iter().filter_map(|r| r.cost["haiku"].as_u64());
                    assert_eq!(costs.sum::<u64>(), 1, "{of}: {runs:?}");
                } else if !known {
                    before += 1;
                }
            }
            assert!(kept > 1 && before > 1, "{kept} {before}");
        }
    }
}

impl Node {
    /// What a restart takes up by itself.
    fn n_after(&self, id: &str) {
        self.after(0, id);
    }
}

#[test]
fn a_route_is_asked_anew_only_for_another_event_or_version_that_nobody_began() {
    let n = node();
    let id = queue_of(&n, "next");
    let left = |used| {
        let day = schedule::day_of(n.host.now_ms());
        n.e()
            .with(&id, |l| {
                (l.bot.state.ai_day, l.bot.state.ai_used) = (day, used);
            })
            .unwrap();
    };
    let says = |text: &str, matters: &str| {
        let e = json!({ "key": "a", "data": { "text": text }, "matters": matters });
        n.call("event", json!({ "id": id, "event": e }));
        n.after(700, &id);
    };
    left(1439);
    says("complex", "one");
    // What does not matter changes nothing.
    left(1439);
    says("complex and more", "one");
    assert_eq!(models(&n), BOTH);

    // Its main stage waits for a call: now it is another question.
    let says = |key: &str, text: &str| {
        let e = json!({ "key": key, "data": { "text": text } });
        n.call("event", json!({ "id": id, "event": e }));
        n.after(700, &id);
    };
    left(1439);
    says("b", "complex");
    left(0);
    says("b", "simple");
    assert_eq!(models(&n), ["haiku", "haiku"]);
    assert_eq!(task(&n, &id, "b")["state"], "done");
    let last = history(&n, &id);
    assert_eq!(last.iter().map(|r| r.ai).sum::<u32>(), 4);

    // The same event, and another version of the bot.
    left(1439);
    says("d", "complex");
    let mut work = sessions(&n, "next")["work"].clone();
    work["agent"]["first"]["prompt"] = json!("Is it a simple question?");
    let revision = n.get(&id)["revision"].clone();
    let update = json!({ "id": id, "revision": revision, "set": { "work": work } });
    n.call("update", update);
    n.call("trial", json!({ "id": id, "version": 2, "apply": true }));
    n.settle(&id);
    assert_eq!(
        (models(&n), n.get(&id)["version"].as_u64()),
        (vec!["haiku".into()], Some(2))
    );
    left(0);
    n.after(700, &id);
    assert_eq!(models(&n), BOTH);

    // The main stage began: whatever comes now is its own.
    *n.host.session.lock().unwrap() = Some(Arc::new(|_: &Whole, _: &AtomicBool| {
        Ok("[wait] the review; until 2027-03-01T08:00:00Z".into())
    }));
    says("c", "complex");
    says("c", "simple");
    assert_eq!(models(&n), ["haiku", "opus", "opus"]);
}

#[test]
fn a_task_begun_in_one_stage_is_not_judged_anew_by_a_later_version() {
    let n = node();
    ready(&n);
    let mut s = sessions(&n, "next");
    let two = s["work"].clone();
    s["work"]["agent"].as_object_mut().unwrap().remove("first");
    *n.host.session.lock().unwrap() = Some(Arc::new(|_: &Whole, _: &AtomicBool| {
        Ok("[wait] the review; until 2027-03-01T08:00:00Z".into())
    }));
    let id = queue_started(&n, s);
    given(&n, &id, "simple");
    let revision = n.get(&id)["revision"].clone();
    n.call(
        "update",
        json!({ "id": id, "revision": revision, "set": { "work": two } }),
    );
    let trial = json!({ "id": id, "version": 2, "apply": true });
    n.call("trial", trial);
    n.settle(&id);
    assert_eq!(n.get(&id)["version"], 2);
    models(&n);
    let e = json!({ "key": "simple", "data": { "text": "simple, again" } });
    n.call("event", json!({ "id": id, "event": e }));
    n.after(1, &id);
    assert_eq!(models(&n), ["opus"]);
}

#[test]
fn a_trial_shows_the_route_and_what_comes_after_it() {
    let n = node();
    ready(&n);
    let id = n.made(programs("stop"));
    let tries = |id: &str, kind: &str| {
        let used = n.get(id)["ai_today"].as_u64().unwrap();
        n.host.models.lock().unwrap().clear();
        n.call("trial", json!({ "id": id, "event": event(kind)["event"] }));
        n.settle(id);
        let v = n.get(id);
        let calls = v["ai_today"].as_u64().unwrap() - used;
        assert_eq!(calls, models(&n).len() as u64);
        (v["trial"].clone(), calls)
    };
    for (kind, route, then, result, calls) in [
        ("simple", "done", "done", "the whole answer", 1),
        ("complex", "next", "main", "the whole answer", 2),
        ("odd", "unsure", "stop", "two topics in one", 1),
        ("wrong", "unsure", "stop", "cannot be used", 1),
    ] {
        let (t, asked) = tries(&id, kind);
        assert_eq!((&t["state"], asked), (&json!("ok"), calls), "{t}");
        assert_eq!(
            (&t["first"]["route"], &t["first"]["then"]),
            (&json!(route), &json!(then))
        );
        assert_eq!(t["first"]["model"], "haiku");
        assert!(t["result"].as_str().unwrap().contains(result), "{t}");
        assert_eq!(t["mode"]["stages"][1]["model"], "opus");
    }
    // A session is only looked at: its first stage is tried all the same.
    let mut s = sessions(&n, "next");
    s["name"] = json!("Queue");
    let id = n.made(s);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    assert_eq!(
        n.get(&id)["ai_today"],
        0,
        "without an example nobody is asked"
    );
    let (t, asked) = tries(&id, "complex");
    assert_eq!((&t["first"]["then"], asked), (&json!("main"), 1));
    assert!(t["result"].as_str().unwrap().starts_with("looked in"));
}

#[test]
fn only_a_bot_that_works_on_events_has_a_first_stage_and_it_is_no_right() {
    let n = node();
    let no = |s: Value| Spec::parse(s).unwrap_err();
    let mut old = programs("next");
    old["contract"] = json!(1);
    old.as_object_mut().unwrap().remove("life");
    assert!(no(old).contains("work.agent.first needs contract 2"));
    let mut timed = programs("next");
    let work = json!({ "agent": timed["work"]["agent"] });
    timed["work"] = work.clone();
    timed["permissions"] = json!({});
    timed["secrets"] = json!([]);
    assert!(no(timed.clone()).contains("by its time alone"));
    timed["trigger"] = json!({ "kind": "event" });
    Spec::parse(timed).unwrap();
    let mut s = sessions(&n, "next");
    s.as_object_mut().unwrap().remove("queue");
    assert!(no(s).contains("by its time alone"));
    for (field, bad) in [
        ("prompt", json!(" ")),
        ("unsure", json!("again")),
        ("tools", json!(["Read"])),
        ("first", json!({ "prompt": "x" })),
    ] {
        let mut s = programs("next");
        s["work"]["agent"]["first"][field] = bad;
        no(s);
    }
    let two = Spec::parse(sessions(&n, "next")).unwrap();
    let mut one = two.clone();
    one.work.agent.as_mut().unwrap().first = None;
    let files = Files::new();
    assert!(one.gains(&files, &two, &files).is_empty());
    assert_eq!(one.rights(&files), two.rights(&files));
}

// ---- one stage and two on the same day ----

/// What a day brings: most of it simple, as a support channel has it.
const DAY: [(&str, usize); 4] = [("simple", 14), ("complex", 5), ("odd", 1), ("quiet", 4)];

/// Calls and bytes given by model, and what was written for each event.
type Spent = (BTreeMap<String, (usize, usize)>, BTreeMap<String, String>);

fn day(two: bool) -> Spent {
    let n = node();
    ready(&n);
    let given: Arc<Mutex<BTreeMap<String, (usize, usize)>>> = Arc::default();
    let g = given.clone();
    let f: Thinks = Arc::new(move |system, prompt, model| {
        let mut all = g.lock().unwrap();
        let of = all.entry(model.unwrap_or("none").into()).or_default();
        (of.0, of.1) = (of.0 + 1, of.1 + system.len() + prompt.len());
        if !two {
            assert!(!prompt.contains("BEGIN NOTE") && !system.contains(FIRST));
        }
        if !system.contains(FIRST) && prompt.contains("\"text\": \"quiet") {
            return Ok("[skip]".into());
        }
        thinks(system, prompt, model)
    });
    *n.host.thinks.lock().unwrap() = Some(f);
    let mut s = programs("next");
    if !two {
        s["work"]["agent"].as_object_mut().unwrap().remove("first");
    }
    let id = n.started(s);
    given.lock().unwrap().clear();
    let mut count = 0;
    for (kind, times) in DAY {
        for i in 0..times {
            count += 1;
            let e = json!({ "event": { "key": format!("{kind}-{i}"), "target": "acme/app", "data": { "text": format!("{kind}: the build of today is red, and nobody knows since when") } } });
            n.prints("check", vec![e], End::Exit(0));
            n.after(1800, &id);
            n.after(60, &id);
        }
    }
    let v = n.get(&id);
    assert_eq!((&v["pending"], &v["attention"]), (&json!(0), &json!(0)));
    let given = given.lock().unwrap().clone();
    let calls: usize = given.values().map(|c| c.0).sum();
    assert_eq!(
        history(&n, &id)
            .iter()
            .map(|r| r.ai as usize)
            .sum::<usize>(),
        calls
    );
    let outs = told(&n);
    assert_eq!(outs.len(), count, "one outcome an event");
    assert_eq!(outs.iter().map(|o| o.1 as usize).sum::<usize>(), calls);
    let ran = n.host.ran.lock().unwrap();
    let acts = ran.iter().filter(|(s, _)| s == "act");
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let wrote: BTreeMap<_, _> = acts
        .map(|(_, i)| (text(&i["event"]["key"]), text(&i["result"])))
        .collect();
    assert_eq!(n_acts(&ran), wrote.len(), "nothing twice");
    (given, wrote)
}

fn n_acts(ran: &[(String, Value)]) -> usize {
    ran.iter().filter(|(s, _)| s == "act").count()
}

#[test]
fn one_stage_and_two_on_the_same_day() {
    let events: usize = DAY.iter().map(|d| d.1).sum();
    let ((one, a), (two, b)) = (day(false), day(true));
    println!("a day of {events} events: {DAY:?}");
    println!("| | calls haiku | calls opus | bytes to haiku | bytes to opus | written |");
    println!("|---|---|---|---|---|---|");
    for (name, given, wrote) in [("one stage", &one, &a), ("two stages", &two, &b)] {
        let of = |m: &str| given.get(m).copied().unwrap_or_default();
        let (small, large) = (of("haiku"), of("opus"));
        println!(
            "| {name} | {} | {} | {} | {} | {} |",
            small.0,
            large.0,
            small.1,
            large.1,
            wrote.len()
        );
    }
    println!("the same was written: {}", a == b);
    // The old bot asks what it always did: its one model, once an event.
    assert_eq!(one.keys().collect::<Vec<_>>(), ["opus"]);
    assert_eq!(one["opus"].0, events);
    // The complex and the unclear ones are asked twice: no saving by itself.
    assert_eq!((two["haiku"].0, two["opus"].0), (events, 6));
    assert_eq!((a.len(), &a), (20, &b));
}
