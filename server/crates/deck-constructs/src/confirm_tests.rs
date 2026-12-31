//! What a session says it did, looked for in a target of the test's own.

use super::*;
use crate::confirm::{judge, Word};

/// The records of the target: the text in each, by its id.
type Target = Arc<Mutex<Vec<(String, String)>>>;
/// Content of the event, words of the session and of the source, a secret.
const PRIVATE: [&str; 4] = [
    "a private wish",
    "I told them",
    "the raw answer",
    "s3cret-value",
];

fn spec_of(n: &Node) -> Value {
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["queue"] = json!({ "active": 1 });
    s["work"]["agent"]["prompt"] = json!("Do it.");
    s["work"]["verify"] = json!(["sh", "v"]);
    s["permissions"] = json!({ "network": true });
    s["secrets"] = json!([{ "env": "KEY", "from": "vault:DEMO", "for": ["verify"] }]);
    s["retry"] = json!({ "attempts": 3, "backoff_s": 10 });
    s
}

/// The text the session was given for its task.
fn proof_in(told: &str) -> String {
    let at = told.find("deck-proof:").expect("no proof was given");
    let text: String = told[at..].chars().take(11 + 16).collect();
    assert_eq!(told.matches("deck-proof:").count(), 1);
    text
}

/// Sessions that write a record each, unless its text is there already, when
/// `writes`; and say they did it in any case.
fn sessions(n: &Node, target: &Target, writes: bool) {
    let target = target.clone();
    let host = Arc::downgrade(&n.host);
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        (w.on)(Sign::Working);
        let host = host.upgrade().unwrap();
        host.prompts.lock().unwrap().push(w.prompt.into());
        let proof = proof_in(w.told.as_deref().unwrap());
        let mut all = target.lock().unwrap();
        if writes && !all.iter().any(|(p, _)| *p == proof) {
            let id = format!("rec-{}", all.len() + 1);
            all.push((proof, id));
        }
        Ok("I told them".into())
    }));
}

/// A `verify` that reads the target as the guide says.
fn verifies(n: &Node, target: &Target) {
    let target = target.clone();
    n.on("verify", move |given, out, _| {
        let proof = given["expect"]["proof"].as_str().unwrap();
        let all = target.lock().unwrap();
        let found = all.iter().find(|(p, _)| p == proof);
        let found = found.map(|(p, id)| json!({ "proof": p, "id": id }));
        out(&json!({ "evidence": found, "body": "the raw answer" }).to_string());
        End::Exit(i32::from(found.is_none()))
    });
}

fn event(key: &str) -> Value {
    json!({ "key": key, "target": "acme/room", "source_id": "m-1", "data": { "text": "a private wish" } })
}

/// Hands a task in, and waits for its session's end.
fn does(n: &Node, id: &str, key: &str) {
    n.call("event", json!({ "id": id, "event": event(key) }));
    n.settle(id);
}

/// Lets `s` seconds pass; then a look that is due comes to its end.
fn passes(n: &Node, id: &str, s: u64) {
    n.after(s, id);
    rests(n, id);
}

fn rests(n: &Node, id: &str) {
    for _ in 0..4000 {
        if n.e().lock().get(id).is_none_or(Live::idle) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the look never ends");
}

/// What was said for good since the last time.
fn proved(n: &Node) -> Vec<(String, Word)> {
    let all = std::mem::take(&mut *n.host.proved.lock().unwrap());
    all.into_iter().map(|p| (p.key, p.out)).collect()
}

/// How the runs ended, and what they want confirmed.
fn wants(n: &Node) -> Vec<(Out, Option<String>)> {
    let all = std::mem::take(&mut *n.host.over.lock().unwrap());
    all.into_iter()
        .filter(|r| !r.look)
        .map(|r| (r.out, r.want))
        .collect()
}

fn there(key: &str) -> Vec<(String, Word)> {
    vec![(key.into(), Word::There)]
}

/// A bot of it, its target, and sessions that do what they say.
fn ready(n: &Node, writes: bool) -> (String, Target) {
    let target = Target::default();
    sessions(n, &target, writes);
    verifies(n, &target);
    (queue_started(n, spec_of(n)), target)
}

fn file(n: &Node, id: &str) -> String {
    std::fs::read_to_string(n.dir.join(id).join("confirm.json")).unwrap_or_default()
}

#[test]
fn what_is_there_is_confirmed_once_and_its_look_is_told_enough() {
    let n = node();
    let (id, target) = ready(&n, true);
    does(&n, &id, "T-1");
    // The run is over at once; the look comes with the next tick.
    assert_eq!(wants(&n), [(Out::Said, Some("T-1".into()))]);
    assert_eq!((n.ran("verify"), proved(&n)), (0, vec![]));
    assert_eq!(n.get(&id)["confirm"]["waiting"], 1);
    passes(&n, &id, 1);
    let run = n.host.proved.lock().unwrap()[0].clone();
    assert_eq!((run.who.bot.as_str(), run.who.token.as_str()), (&*id, ""));
    assert_eq!(proved(&n), there("T-1"));
    let given = n.host.ran.lock().unwrap()[0].1.clone();
    assert_eq!(
        given,
        json!({
            "event": { "key": "T-1", "target": "acme/room", "source_id": "m-1" },
            "expect": { "bot": id, "key": "T-1", "proof": target.lock().unwrap()[0].0, "run": run.who.run, "since_ms": T0 },
            "config": null, "trial": false,
        })
    );
    let card = &n.get(&id)["confirm"];
    assert_eq!(
        (&card["waiting"], &card["last"]["out"]),
        (&json!(0), &json!("there"))
    );

    // The same key again is no work, and nothing more to look for.
    does(&n, &id, "T-1");
    passes(&n, &id, 600);
    assert_eq!((n.asked(), n.ran("verify")), (1, 1));
    assert_eq!((proved(&n), wants(&n)), (vec![], vec![]));
    let kept = file(&n, &id);
    for text in PRIVATE {
        assert!(!kept.contains(text), "{text} in {kept}");
    }
}

#[test]
fn a_false_word_of_the_session_is_missing_in_the_end_and_nobody_is_asked_again() {
    let n = node();
    let (id, _) = ready(&n, false);
    does(&n, &id, "T-1");
    assert_eq!(wants(&n), [(Out::Said, Some("T-1".into()))]);
    // At once, after 10 s and after 20 more.
    for (s, looks) in [(1, 1), (9, 1), (1, 2), (19, 2)] {
        passes(&n, &id, s);
        assert_eq!((n.ran("verify"), proved(&n)), (looks, vec![]), "after {s}");
    }
    passes(&n, &id, 1);
    assert_eq!(proved(&n), [("T-1".into(), Word::Missing)]);
    passes(&n, &id, 3600);
    assert_eq!((n.ran("verify"), n.asked()), (3, 1));
    let task = &n.call("task.list", json!({ "id": id }))["tasks"][0];
    assert_eq!(
        (&task["state"], &task["sessions"]),
        (&json!("done"), &json!(1))
    );
}

#[test]
fn it_may_appear_late_after_the_session_and_a_restart() {
    let mut n = node();
    let (id, target) = ready(&n, false);
    does(&n, &id, "T-1");
    passes(&n, &id, 1);
    n.restart();
    assert_eq!(proved(&n), []);
    let proof = {
        let given = n.host.ran.lock().unwrap();
        given[0].1["expect"]["proof"].as_str().unwrap().to_string()
    };
    target.lock().unwrap().push((proof, "rec-9".into()));
    passes(&n, &id, 10);
    assert_eq!(proved(&n), there("T-1"));
    assert_eq!(n.asked(), 1);
    // Told again at a start, for it may not have been written down; after two days no more.
    n.restart();
    assert_eq!(proved(&n), there("T-1"));
    n.host.now.fetch_add(2 * 86_400_000, Ordering::Relaxed);
    n.restart();
    assert_eq!(proved(&n), []);
}

#[test]
fn only_an_explicit_answer_counts_and_every_other_has_its_reason() {
    let ours = json!({ "proof": "deck-proof:aa", "id": "7" });
    let is =
        |end, error: Option<&str>, lines: &[Value]| judge(end, error, None, lines, "deck-proof:aa");
    for (end, error, lines, word) in [
        (End::Exit(0), None, vec![ours.clone()], Word::There),
        (End::Exit(0), None, vec![], Word::Unclear),
        (End::Exit(0), None, vec![json!(true)], Word::Unclear),
        (
            End::Exit(0),
            None,
            vec![json!({ "proof": "deck-proof:aa", "id": " " })],
            Word::Unclear,
        ),
        (
            End::Exit(0),
            None,
            vec![json!({ "proof": "deck-proof:bb", "id": "7" })],
            Word::Foreign,
        ),
        (
            End::Exit(0),
            None,
            vec![ours.clone(), json!(null)],
            Word::Unclear,
        ),
        (End::Exit(1), None, vec![json!(null)], Word::Missing),
        (End::Exit(0), None, vec![json!(null)], Word::Missing),
        // It broke: an exit code says nothing by itself.
        (End::Exit(1), None, vec![], Word::Source),
        (End::Exit(1), None, vec![ours.clone()], Word::Source),
        (End::Exit(0), Some(""), vec![ours.clone()], Word::Source),
        (End::Exit(1), Some("rate_limit"), vec![], Word::Source),
        (End::Exit(1), Some("auth"), vec![json!(null)], Word::Denied),
        (End::Timeout, None, vec![ours.clone()], Word::Timeout),
        (End::TooMuchOutput, None, vec![], Word::Unclear),
        (End::Killed, None, vec![], Word::Unclear),
    ] {
        assert_eq!(
            is(end, error, &lines),
            word.into(),
            "{end:?} {error:?} {lines:?}"
        );
    }
    assert_ne!(is(End::Stopped, None, &[]), Word::Unclear.into());
}

#[test]
fn another_one_s_record_a_timeout_and_no_access_confirm_nothing() {
    let auth = json!({ "error": "the raw answer", "kind": "auth" });
    let foreign = json!({ "evidence": { "proof": "deck-proof:0000", "id": "8" } });
    for (lines, end, word) in [
        (vec![foreign], End::Exit(0), Word::Foreign),
        (vec![], End::Timeout, Word::Timeout),
        (vec![auth], End::Exit(1), Word::Denied),
    ] {
        let n = node();
        let (id, _) = ready(&n, true);
        n.prints("verify", lines, end);
        does(&n, &id, "T-1");
        for _ in 0..4 {
            passes(&n, &id, 60);
        }
        assert_eq!(proved(&n), [("T-1".into(), word)]);
        assert_eq!((n.ran("verify"), n.asked()), (3, 1));
        assert!(!file(&n, &id).contains("raw answer"));
    }
}

#[test]
fn a_source_that_says_when_to_come_back_is_left_alone_until_then() {
    let n = node();
    let (id, _) = ready(&n, true);
    let slow = json!({ "error": "slow down", "kind": "rate_limit", "retry_after_s": 300 });
    n.prints("verify", vec![slow], End::Exit(1));
    does(&n, &id, "T-1");
    passes(&n, &id, 1);
    passes(&n, &id, 299);
    assert_eq!(n.ran("verify"), 1);
    passes(&n, &id, 1);
    assert_eq!(n.ran("verify"), 2);
}

#[test]
fn a_program_that_confirms_anything_or_has_no_access_fails_the_trial() {
    let n = node();
    let tries = |id: &str| {
        n.call("trial", json!({ "id": id }));
        n.settle(id);
        n.get(id)["trial"].clone()
    };
    let id = n.made(spec_of(&n));
    // (A yes of the user begins the first one by itself.)
    n.prints("verify", vec![json!({ "evidence": null })], End::Exit(1));
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    let good = tries(&id);
    assert_eq!(good["state"], "ok");
    assert!(good["result"].as_str().unwrap().contains("not there"));

    n.on("verify", |given, out, _| {
        let one = json!({ "proof": given["expect"]["proof"], "id": "1" });
        out(&json!({ "evidence": one }).to_string());
        End::Exit(0)
    });
    let bad = tries(&id);
    assert_eq!(bad["state"], "failed");
    assert!(bad["reason"]
        .as_str()
        .unwrap()
        .contains("whatever it is asked"));

    let auth = json!({ "error": "401", "kind": "auth" });
    n.prints("verify", vec![auth], End::Exit(1));
    assert_eq!(tries(&id)["state"], "failed");
    n.prints("verify", vec![], End::Exit(1));
    let odd = tries(&id);
    assert_eq!(odd["state"], "ok");
    assert!(odd["result"].as_str().unwrap().contains("`source`"));
    assert_eq!((n.asked(), proved(&n), wants(&n)), (0, vec![], vec![]));
}

#[test]
fn only_a_task_that_is_through_by_its_session_wants_a_proof() {
    let n = node();
    let (id, _) = ready(&n, true);
    let say = |text: &'static str| {
        let work = move |w: &Whole, _: &AtomicBool| {
            (w.on)(Sign::Working);
            Ok::<_, AskError>(text.to_string())
        };
        *n.host.session.lock().unwrap() = Some(Arc::new(work));
    };
    let ends = [
        ("a", "[skip]", Out::Nothing),
        (
            "b",
            "[wait] the build; until 2100-01-01T00:00:00Z",
            Out::Waits,
        ),
        ("c", "[hold] Which room?", Out::Waits),
        ("d", "[failed] no room", Out::Failed),
    ];
    for (key, text, out) in ends {
        say(text);
        does(&n, &id, key);
        assert_eq!(wants(&n), [(out, None)], "{text}");
        if key != "a" {
            n.call(
                "task.set",
                json!({ "id": id, "key": key, "action": "cancel" }),
            );
        }
    }
    // Cancelled while it ran.
    let works = Arc::new(AtomicBool::new(false));
    let begun = works.clone();
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, stop: &AtomicBool| {
        (w.on)(Sign::Working);
        begun.store(true, Ordering::Relaxed);
        let _ = waits_for(stop);
        Ok("did it all the same".into())
    }));
    n.call("event", json!({ "id": id, "event": event("e") }));
    n.until(&id, |_| works.load(Ordering::Relaxed));
    n.call(
        "task.set",
        json!({ "id": id, "key": "e", "action": "cancel" }),
    );
    n.settle(&id);
    assert_eq!(wants(&n), [(Out::Said, None)]);
    passes(&n, &id, 1);
    assert_eq!((n.ran("verify"), proved(&n)), (0, vec![]));
}

/// A look that goes on until it is stopped, or `free` lets it find all.
fn hangs(n: &Node) -> Arc<AtomicBool> {
    let free = Arc::new(AtomicBool::new(false));
    let go = free.clone();
    n.on("verify", move |given, out, stop| {
        while !go.load(Ordering::Relaxed) {
            if stop.load(Ordering::Relaxed) {
                return End::Stopped;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let one = json!({ "proof": given["expect"]["proof"], "id": "1" });
        out(&json!({ "evidence": one }).to_string());
        End::Exit(0)
    });
    free
}

fn looks(n: &Node, id: &str) {
    n.after(1, id);
    for _ in 0..4000 {
        if n.ran("verify") > 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no look");
}

#[test]
fn the_queue_goes_on_while_a_look_hangs_and_the_node_has_one_at_a_time() {
    let n = node();
    let (id, _) = ready(&n, true);
    let mut other = spec_of(&n);
    other["name"] = json!("Atlas");
    let other = queue_started(&n, other);
    let free = hangs(&n);
    does(&n, &id, "T-1");
    does(&n, &other, "T-1");
    looks(&n, &id);
    does(&n, &id, "T-2");
    n.after(60, &id);
    let tasks = n.call("task.list", json!({ "id": id }));
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 2);
    assert!((tasks["tasks"].as_array().unwrap().iter()).all(|t| t["state"] == "done"));
    assert_eq!((n.ran("verify"), n.asked()), (1, 3));
    free.store(true, Ordering::Relaxed);
    rests(&n, &id);
    for _ in 0..3 {
        passes(&n, &id, 1);
        rests(&n, &other);
    }
    assert_eq!(proved(&n).len(), 3);
}

#[test]
fn a_pause_a_stop_and_the_end_of_the_server_use_up_no_try() {
    let mut n = node();
    let (id, _) = ready(&n, true);
    let free = hangs(&n);
    does(&n, &id, "T-1");
    for how in ["pause", "stop"] {
        looks(&n, &id);
        n.call(how, json!({ "id": id }));
        rests(&n, &id);
        n.host.ran.lock().unwrap().clear();
        passes(&n, &id, 3600);
        assert_eq!((n.ran("verify"), proved(&n)), (0, vec![]), "it rests");
        let active = |l: &mut Live| l.bot.state.desired = Desired::Active;
        n.e().with(&id, active).unwrap();
    }
    looks(&n, &id);
    n.restart();
    assert!(file(&n, &id).contains("\"tries\":0"), "{}", file(&n, &id));
    free.store(true, Ordering::Relaxed);
    passes(&n, &id, 1);
    assert_eq!((proved(&n), n.asked()), (there("T-1"), 1));
}

#[test]
fn a_bot_that_is_deleted_or_moved_away_ends_what_was_looked_for() {
    for moved in [false, true] {
        let n = node();
        let (id, _) = ready(&n, true);
        hangs(&n);
        does(&n, &id, "T-1");
        looks(&n, &id);
        if moved {
            let to = |features: Value| json!({ "id": id, "to": "far", "features": features });
            let old = ["life", "holds", "queue"];
            assert_eq!(n.refused("leave", to(json!(old))), "unsupported");
            n.call("leave", to(json!(FEATURES)));
            rests(&n, &id);
            let pack = n.call("handover", json!({ "id": id }));
            assert!(pack.get("confirm").is_none());
            assert_eq!(proved(&n), []);
            n.call("gone", json!({ "id": id }));
        } else {
            n.call("delete", json!({ "id": id, "confirm": true }));
        }
        assert_eq!(proved(&n), [("T-1".into(), Word::Unclear)]);
        n.after(60, &id);
        assert_eq!(n.ran("verify"), 1);
    }
}

#[test]
fn after_an_update_the_old_version_looks_as_long_as_the_new_one_may_the_same() {
    for (change, word) in [
        (json!({ "about": "another word" }), Word::There),
        (json!({ "permissions": { "network": false } }), Word::Denied),
        (json!({ "secrets": [] }), Word::Denied),
    ] {
        let n = node();
        let (id, _) = ready(&n, true);
        does(&n, &id, "T-1");
        let mut next = spec_of(&n);
        for (k, v) in change.as_object().unwrap() {
            next[k] = v.clone();
        }
        next["life"] = json!({ "kind": "persistent" });
        n.e()
            .with(&id, |l| {
                let next = Spec::parse(next).unwrap();
                l.bot.write_version(2, &next, &Files::new()).unwrap();
                (l.bot.meta.version, l.bot.meta.last_version) = (2, 2);
                l.bot.spec = next;
            })
            .unwrap();
        for _ in 0..4 {
            passes(&n, &id, 60);
        }
        assert_eq!(proved(&n), [("T-1".into(), word)], "{change}");
        assert_eq!(n.ran("verify"), usize::from(word == Word::There));
    }
}

#[test]
fn the_end_of_a_life_waits_for_a_look_but_not_for_ever() {
    let ends = |n: &Node, id: &str| n.get(id)["life"]["ending"] == "ended";
    let mortal = |n: &Node| {
        let mut s = spec_of(n);
        s["life"] = json!({ "kind": "once" });
        s["retry"]["backoff_s"] = json!(3600);
        queue_started(n, s)
    };
    // Nobody finds it: after ten minutes it is over all the same.
    let n = node();
    let target = Target::default();
    sessions(&n, &target, false);
    verifies(&n, &target);
    let id = mortal(&n);
    does(&n, &id, "T-1");
    for _ in 0..9 {
        passes(&n, &id, 60);
    }
    assert!(!ends(&n, &id) && proved(&n).is_empty());
    assert!(n.get(&id)["waiting"]
        .as_str()
        .unwrap()
        .contains("looked for"));
    for _ in 0..8 {
        passes(&n, &id, 60);
    }
    assert!(ends(&n, &id), "{}", n.get(&id)["life"]);
    assert_eq!(n.get(&id)["life"]["ended"]["outcome"], "succeeded");
    assert_eq!(proved(&n), [("T-1".into(), Word::Unclear)]);

    // Found on the way out.
    let n = node();
    sessions(&n, &target, true);
    verifies(&n, &target);
    let id = mortal(&n);
    does(&n, &id, "T-1");
    for _ in 0..10 {
        passes(&n, &id, 1);
    }
    assert!(ends(&n, &id), "{}", n.get(&id)["life"]);
    assert_eq!(proved(&n), there("T-1"));
}

#[test]
fn what_the_last_session_did_long_after_the_end_began_is_looked_for_too() {
    let n = node();
    let target = Target::default();
    let free = Arc::new(AtomicBool::new(false));
    let (go, wrote) = (free.clone(), target.clone());
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        (w.on)(Sign::Working);
        while !go.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let proof = proof_in(w.told.as_deref().unwrap());
        wrote.lock().unwrap().push((proof, "rec-1".into()));
        Ok("I told them".into())
    }));
    verifies(&n, &target);
    let mut s = spec_of(&n);
    let until = life_tests::iso(n.host.now_ms() + 60_000);
    s["life"] = json!({ "kind": "deadline", "deadline": until });
    let id = queue_started(&n, s);
    n.call("event", json!({ "id": id, "event": event("T-1") }));
    let on = |s: u64| {
        n.host.now.fetch_add(s * 1000, Ordering::Relaxed);
        n.e().tick(n.host.now_ms());
    };
    for _ in 0..13 {
        on(60);
    }
    assert_eq!(n.get(&id)["life"]["ending"], "draining");
    free.store(true, Ordering::Relaxed);
    n.settle(&id);
    for _ in 0..10 {
        passes(&n, &id, 1);
    }
    assert_eq!(proved(&n), there("T-1"));
    assert_eq!(n.get(&id)["life"]["ending"], "ended");
}

#[test]
fn a_crash_at_any_write_loses_no_result_and_makes_no_second_one() {
    use life_tests::{home, node_at, snapshots, stop_snapshots};
    let n = home();
    let (id, target) = ready(&n, true);
    let (snaps, count) = snapshots(&n.at.0);
    does(&n, &id, "T-1");
    passes(&n, &id, 1);
    stop_snapshots(&n.at.0);
    let all = count.load(Ordering::Relaxed);
    let (mut early, mut late) = (0, 0);
    for k in 0..all {
        let host = Arc::new(Fake::default());
        host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
        // What it wrote stands in the target, whatever its bot knows of it.
        let m = node_at(&snaps.0.join(k.to_string()), host);
        let known = !file(&m, &id).is_empty();
        sessions(&m, &target, true);
        verifies(&m, &target);
        for _ in 0..3 {
            passes(&m, &id, 60);
        }
        if m.e().lock()[&id].bot.state.done.is_empty() {
            // Its event was not on the disk yet: whoever handed it in was not told so either.
            early += 1;
            assert_eq!(proved(&m), []);
            continue;
        }
        late += u32::from(known);
        assert_eq!(proved(&m), there("T-1"), "after write {k} of {all}");
        assert!(m.asked() <= 1 && (!known || m.asked() == 0), "write {k}");
    }
    assert!(early < all as u32 && late > 0, "{early} {late} of {all}");
    assert_eq!(target.lock().unwrap().len(), 1, "never written twice");
}

#[test]
fn the_model_is_asked_as_often_as_without_a_program_that_looks() {
    let calls = |verify: bool| {
        let n = node();
        let target = Target::default();
        let work = move |w: &Whole, _: &AtomicBool| {
            (w.on)(Sign::Working);
            Ok::<_, AskError>("did it".to_string())
        };
        *n.host.session.lock().unwrap() = Some(Arc::new(work));
        verifies(&n, &target);
        let mut s = spec_of(&n);
        if !verify {
            s["work"].as_object_mut().unwrap().remove("verify");
        }
        let id = queue_started(&n, s);
        for k in 0..5 {
            does(&n, &id, &format!("T-{k}"));
            passes(&n, &id, 600);
        }
        let told = wants(&n);
        assert!(told.iter().all(|(_, w)| w.is_some() == verify));
        assert_eq!(n.ran("verify") > 0, verify);
        assert_eq!(!file(&n, &id).is_empty(), verify);
        assert_eq!(n.get(&id).get("confirm").is_some(), verify);
        (told.len(), n.get(&id)["ai_total"].clone())
    };
    assert_eq!(calls(true), calls(false));
}

#[test]
fn verify_beside_a_workspace_needs_a_queue_and_a_node_that_does_it() {
    let n = node();
    let parse = |s: &Value| {
        Spec::parse(crate::place::tests::alive("create", json!({ "spec": s }))["spec"].clone())
    };
    let mut s = spec_of(&n);
    assert!(parse(&s).is_ok());
    let node = json!({ "id": "far", "name": "far", "online": true, "node": {
        "contracts": [1, 2], "features": ["life", "queue"], "programs_allowed": true, "programs": ["sh"], "agent": true, "load": {} } });
    let choice = place::choose(&json!([node]), &[], Some(&parse(&s).unwrap()));
    assert!(choice["nodes"][0]["why_not"]
        .to_string()
        .contains("`confirm`"));
    s.as_object_mut().unwrap().remove("queue");
    assert!(parse(&s).unwrap_err().contains("needs queue"));
    s["contract"] = json!(1);
    assert!(parse(&s).is_err());
    s["work"]["act"] = json!(["sh", "a"]);
    assert!(parse(&s).is_err());
}
