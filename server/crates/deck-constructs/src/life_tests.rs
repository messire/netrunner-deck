//! The end of a bot's life: with the clock and the programs of `engine_tests`.

use std::io::ErrorKind;

use super::*;
use crate::store::{OnWrite, WROTE};

const MIN: u64 = 60;

pub(super) struct Folder(pub(super) PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        WROTE.lock().unwrap().retain(|(p, _)| *p != self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A node with a folder of its own around all it keeps. The node goes first.
pub(super) struct Home {
    pub(super) n: Node,
    pub(super) at: Folder,
}
impl std::ops::Deref for Home {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.n
    }
}

pub(super) fn home() -> Home {
    let at = std::env::temp_dir().join(format!("deck-life-{}", runs::random()));
    std::fs::create_dir_all(&at).unwrap();
    // As the engine names it, or no write is seen: `TEMP` may be a short name
    // (`RUNNER~1`) on Windows and a link on macOS.
    let at = Folder(crate::run::canonical(&at).unwrap());
    let host = Arc::new(Fake::default());
    host.now.store(T0, Ordering::Relaxed);
    Home {
        n: node_at(&at.0, host),
        at,
    }
}

pub(super) fn node_at(at: &Path, host: Arc<Fake>) -> Node {
    let dir = at.join("constructs");
    let engine = Some(open(&dir, &host));
    Node { dir, host, engine }
}

fn evidence(change: impl FnOnce(&mut Value)) -> Value {
    let mut v = json!({ "id": "acme/app#12", "state": "done", "version": "a1", "proof": { "url": "https://example.invalid/12" },
        "children_open": 0, "undelivered": 0 });
    change(&mut v);
    v
}

/// Looks every minute; is over when acme/app#12 is.
fn until(end: &str) -> Value {
    let mut s = spec();
    s["contract"] = json!(2);
    s["name"] = json!("Release watch");
    s["work"]["done"] = json!(["sh", "d"]);
    s["life"] = json!({ "kind": "until", "source": "github", "id": "acme/app#12", "condition": "merged and deployed", "end": end });
    s
}

fn once() -> Value {
    let mut s = spec();
    s["contract"] = json!(2);
    s["backfill"] = json!(true);
    s["life"] = json!({ "kind": "once", "end": "dispose" });
    s
}

pub(super) fn iso(ms: u64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64)
        .unwrap()
        .to_string()
}

fn by_deadline(ms: u64) -> Value {
    let mut s = spec();
    s["contract"] = json!(2);
    s["backfill"] = json!(true);
    s["life"] = json!({ "kind": "deadline", "deadline": iso(ms), "end": "archive" });
    s
}

fn child(pane: &str, state: &str) -> Child {
    Child {
        pane: pane.into(),
        state: state.into(),
        ..Default::default()
    }
}

impl Node {
    fn says(&self, v: Value) {
        self.prints("done", vec![v], End::Exit(0));
    }
    fn ending(&self, id: &str) -> Value {
        self.get(id)["life"]["ending"].clone()
    }
    /// Lets `minutes` pass, a tick each.
    fn minutes(&self, minutes: u64, id: &str) {
        for _ in 0..minutes {
            self.after(MIN, id);
        }
    }
    /// Ticks of a second until it has ended; at most 20.
    pub(super) fn ends(&self, id: &str) -> Value {
        for _ in 0..20 {
            let v = self.get(id);
            if v["life"]["ending"] == "ended" {
                return v["life"]["ended"].clone();
            }
            self.after(1, id);
        }
        panic!("it does not end: {}", self.get(id));
    }
    pub(super) fn archive(&self) -> Vec<Value> {
        let v = self.call("archive.list", json!({}));
        v["bots"].as_array().unwrap().clone()
    }
    pub(super) fn listed(&self) -> usize {
        self.call("list", json!({}))["bots"]
            .as_array()
            .unwrap()
            .len()
    }
    /// The records of its ends that name `step`, the newest first.
    fn steps(&self, step: &str) -> Vec<Value> {
        let named = |r: &Value| {
            r["op"]
                .as_str()
                .is_some_and(|o| o.ends_with(&format!("/{step}")))
        };
        ledger_of(self, "end").into_iter().filter(named).collect()
    }
}

#[test]
fn the_source_has_to_say_it_twice_five_minutes_apart() {
    let n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("archive"));
    n.after(0, &id);
    n.after(1, &id);
    let v = n.get(&id);
    assert_eq!(v["life"]["last_look"]["evidence"]["state"], "done");
    assert_eq!(v["life"]["proof"], Value::Null, "one look proves nothing");
    n.minutes(4, &id);
    assert_eq!((n.ran("done"), &n.ending(&id)), (1, &Value::Null));
    n.minutes(1, &id);
    let ended = n.ends(&id);
    assert_eq!(n.ran("done"), 2);
    assert_eq!(ended["outcome"], "succeeded");
    assert_eq!(ended["proof"], evidence(|_| ())["proof"]);
    // In the archive and by its id, no more in the list; nothing about it runs.
    let v = n.get(&id);
    assert_eq!(
        (&v["desired"], &v["state"], &v["next_ms"]),
        (&json!("stopped"), &json!("stopped"), &Value::Null)
    );
    assert_eq!((n.listed(), n.archive().len()), (0, 1));
    assert_eq!(n.call("list", json!({}))["archived"], 1);
    assert!(n.dir.join(&id).is_dir());
    let r = n.steps("recorded");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["data"]["looks"].as_array().unwrap().len(), 2);
    assert_eq!(r[0]["op"], json!(format!("{id}/end/0/recorded")));
    let runs = n.host.ran.lock().unwrap().len();
    n.minutes(30, &id);
    assert_eq!(n.host.ran.lock().unwrap().len(), runs);
}

#[test]
fn what_is_no_proof_ends_nothing() {
    let n = home();
    n.says(json!({ "state": "open" }));
    let id = n.started(until("stop"));
    let says: Vec<(&str, Vec<Value>, End)> = vec![
        ("an error", vec![json!({ "error": "403" })], End::Exit(1)),
        ("silence", vec![], End::Exit(0)),
        ("a crash after it", vec![evidence(|_| ())], End::Exit(1)),
        (
            "unknown",
            vec![evidence(|v| v["state"] = json!("unknown"))],
            End::Exit(0),
        ),
        (
            "open",
            vec![evidence(|v| v["state"] = json!("open"))],
            End::Exit(0),
        ),
        (
            "another id",
            vec![evidence(|v| v["id"] = json!("acme/app#13"))],
            End::Exit(0),
        ),
        (
            "no proof",
            vec![evidence(|v| v["proof"] = json!({}))],
            End::Exit(0),
        ),
        (
            "work below it",
            vec![evidence(|v| v["children_open"] = json!(1))],
            End::Exit(0),
        ),
        (
            "a message not sent",
            vec![evidence(|v| v["undelivered"] = json!(1))],
            End::Exit(0),
        ),
        (
            "nothing said of that",
            vec![evidence(|v| {
                drop(v.as_object_mut().unwrap().remove("undelivered"))
            })],
            End::Exit(0),
        ),
        (
            "cancelled without proof",
            vec![evidence(|v| {
                (v["state"], v["proof"]) = (json!("cancelled"), Value::Null)
            })],
            End::Exit(0),
        ),
    ];
    for (what, lines, end) in says {
        n.prints("done", lines, end);
        let had = n.ran("done");
        n.minutes(25, &id);
        assert!(n.ran("done") >= had + 2, "{what}: it was asked");
        assert_eq!(n.ending(&id), Value::Null, "{what}");
        assert_eq!(n.get(&id)["state"], "active", "{what}");
    }
    // At most every ten minutes.
    let had = n.ran("done");
    n.minutes(30, &id);
    assert_eq!(n.ran("done"), had + 3);
}

#[test]
fn reopened_changed_or_with_news_the_first_look_is_void() {
    let n = home();
    n.says(json!({ "state": "open" }));
    let id = n.started(until("stop"));
    // Every other look says something else: never two in a row.
    let turn = Arc::new(AtomicU64::new(0));
    for change in [
        (|v| v["state"] = json!("open")) as fn(&mut Value),
        |v| v["version"] = json!(format!("b{}", v["version"])),
        |v| v["state"] = json!("cancelled"),
    ] {
        let turn = turn.clone();
        n.on("done", move |_, out, _| {
            let odd = turn.fetch_add(1, Ordering::Relaxed) % 2 == 1;
            out(&evidence(|v| {
                if odd {
                    change(v)
                }
            })
            .to_string());
            End::Exit(0)
        });
        n.minutes(40, &id);
        assert_eq!(n.ending(&id), Value::Null);
    }
    n.says(evidence(|v| v["state"] = json!("open")));
    n.minutes(11, &id);
    n.says(evidence(|_| ()));
    while n.get(&id)["life"]["last_look"]["evidence"]["state"] != "done" {
        n.minutes(1, &id);
    }
    // An event between the two, though it is through by the second.
    n.prints("check", vec![pr("new")], End::Exit(0));
    n.minutes(9, &id);
    assert_eq!(n.ran("act"), 1);
    assert_eq!(
        n.ending(&id),
        Value::Null,
        "the look before the event counts no more"
    );
    // The same key again is no news.
    n.minutes(16, &id);
    assert_eq!(n.ends(&id)["outcome"], "succeeded");
    assert_eq!(n.ran("act"), 1);
}

#[test]
fn a_cancelled_thing_ends_the_bot_as_cancelled() {
    let n = home();
    n.says(evidence(|v| {
        v["state"] = json!("cancelled");
        v.as_object_mut().unwrap().remove("children_open");
    }));
    let id = n.started(until("stop"));
    n.minutes(8, &id);
    assert_eq!(n.ends(&id)["outcome"], "cancelled");
    // `stop`: it stays in the list, and is in the archive all the same.
    assert_eq!((n.listed(), n.archive().len()), (1, 1));
    assert_eq!(n.refused("start", json!({ "id": id })), "ended");
    assert_eq!(
        n.refused("event", json!({ "id": id, "event": { "key": "x" } })),
        "ended"
    );
    assert_eq!(n.refused("trial", json!({ "id": id })), "ended");
}

#[test]
fn nothing_ends_while_something_is_open() {
    // Each of these alone holds the end off; without it, it comes.
    type Change = fn(&Node, &str);
    let all: [(&str, Change, Change); 4] = [
        (
            "an event nobody could work through",
            |n, id| {
                let mut e = event_of(&json!({ "key": "x" }), T0).unwrap();
                e.stage = Stage::Failed;
                n.e()
                    .with(id, |l| assert!(l.bot.take(e) == Taken::New))
                    .unwrap();
            },
            |n, id| drop(n.call("drop", json!({ "id": id, "key": "x" }))),
        ),
        (
            "a hold",
            |n, id| {
                let hold = hold::Hold {
                    id: "H-1".into(),
                    state: hold::Status::Open,
                    ..Default::default()
                };
                n.e().with(id, |l| l.holds.holds.push(hold)).unwrap();
            },
            |n, id| n.e().with(id, |l| l.holds.holds.clear()).unwrap(),
        ),
        (
            "a session at work",
            |n, _| {
                n.host
                    .children
                    .lock()
                    .unwrap()
                    .push(child("w1:p1", "working"))
            },
            |n, _| n.host.children.lock().unwrap().clear(),
        ),
        (
            "a version that waits for a yes",
            |n, id| {
                n.e()
                    .with(id, |l| {
                        drop(l.bot.state.asks.insert(2, vec!["network".into()]))
                    })
                    .unwrap()
            },
            |n, id| n.e().with(id, |l| l.bot.state.asks.clear()).unwrap(),
        ),
    ];
    for (what, open, close) in all {
        let n = home();
        n.says(evidence(|_| ()));
        let id = n.started(until("stop"));
        open(&n, &id);
        n.minutes(40, &id);
        assert_eq!(n.ending(&id), Value::Null, "{what}");
        close(&n, &id);
        n.minutes(18, &id);
        assert_eq!(n.ends(&id)["outcome"], "succeeded", "{what}");
    }
}

#[test]
fn a_standing_bot_and_one_of_contract_1_never_end() {
    let n = home();
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["life"] = json!({ "kind": "persistent" });
    for (name, contract) in [("Two", 2), ("One", 1)] {
        let mut s = s.clone();
        (s["name"], s["contract"]) = (json!(name), json!(contract));
        if contract == 1 {
            s.as_object_mut().unwrap().remove("life");
        }
        *n.host.session.lock().unwrap() =
            Some(Arc::new(|_, _| Ok(format!("[done] {}", evidence(|_| ())))));
        let id = n.made(s);
        n.call("approve", json!({ "id": id, "version": 1 }));
        n.settle(&id);
        n.call("start", json!({ "id": id }));
        n.minutes(20, &id);
        let v = n.get(&id);
        assert_eq!(
            (&v["state"], &v["life"]["last_look"]),
            (&json!("active"), &Value::Null)
        );
    }
}

#[test]
fn once_ends_after_a_round_that_did_something_and_only_then() {
    let n = home();
    let id = n.started(once());
    // Nothing there; nothing to do; the source away.
    n.minutes(3, &id);
    n.host.answers.lock().unwrap().push_back(Ok(SKIP.into()));
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.minutes(2, &id);
    n.prints("check", vec![], End::Exit(1));
    n.minutes(1, &id);
    assert_eq!((n.ran("act"), n.ending(&id)), (0, Value::Null));
    n.prints("check", vec![pr("b")], End::Exit(0));
    n.minutes(2, &id);
    assert_eq!(n.ran("act"), 1);
    let ended = n.ends(&id);
    assert_eq!(
        (&ended["outcome"], &ended["end"]),
        (&json!("succeeded"), &json!("dispose"))
    );
    assert!(n
        .at
        .0
        .join("constructs-archive")
        .join(&id)
        .join("bot.json")
        .is_file());
    assert!(!n.dir.join(&id).exists());
}

#[test]
fn once_waits_for_the_rest_of_its_round_and_takes_no_more() {
    let n = home();
    // The second of the two is refused for now.
    let acts = Arc::new(AtomicU64::new(0));
    let a = acts.clone();
    n.on("act", move |_, _, _| {
        match a.fetch_add(1, Ordering::Relaxed) {
            1 => End::Exit(75),
            _ => End::Exit(0),
        }
    });
    n.prints("check", vec![pr("a"), pr("b")], End::Exit(0));
    let mut s = once();
    s["retry"]["backoff_s"] = json!(300);
    let id = n.started(s);
    n.after(0, &id);
    n.prints("check", vec![pr("c")], End::Exit(0));
    n.minutes(3, &id);
    assert_eq!(n.ending(&id), Value::Null);
    assert_eq!(
        n.ran("check"),
        1,
        "its work is there: it looks for no other"
    );
    n.minutes(3, &id);
    assert_eq!(n.ends(&id)["outcome"], "succeeded");
    assert_eq!(acts.load(Ordering::Relaxed), 3);
}

#[test]
fn a_whole_claude_says_it_in_two_sessions() {
    let n = home();
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["trigger"] = json!({ "kind": "interval", "every_s": 86400 });
    s["life"] = until("archive")["life"].clone();
    let told = Arc::new(Mutex::new(Vec::new()));
    let t = told.clone();
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, _: &AtomicBool| {
        let mut told = t.lock().unwrap();
        told.push(w.told.clone().unwrap_or_default());
        // In other words every time, as Claude does.
        let seen = format!("merged, read in round {}", told.len());
        Ok(format!(
            "Merged.\n[done] {}",
            evidence(|v| v["version"] = json!(seen))
        ))
    }));
    let id = n.made(s);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    n.call("start", json!({ "id": id }));
    n.after(0, &id);
    n.after(1, &id);
    assert_eq!(n.ending(&id), Value::Null);
    // The second comes soon, not the next day.
    n.minutes(5, &id);
    assert_eq!(n.ends(&id)["outcome"], "succeeded");
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 2);
    assert!(told[0].contains("merged and deployed") && told[0].contains("\"acme/app#12\""));
}

#[test]
fn a_session_that_worked_between_two_looks_voids_the_first() {
    let n = home();
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["trigger"]["every_s"] = json!(180);
    s["life"] = until("stop")["life"].clone();
    let id = n.made(s);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    n.call("start", json!({ "id": id }));
    let done = || Ok(format!("[done] {}", evidence(|_| ())));
    let mut all = n.host.answers.lock().unwrap();
    all.extend([
        done(),
        Ok("answered dev".into()),
        done(),
        Ok("[skip]".into()),
        done(),
    ]);
    drop(all);
    n.after(0, &id);
    n.minutes(8, &id);
    assert_eq!(
        n.ending(&id),
        Value::Null,
        "0, 3 and 6 minutes: work in between"
    );
    n.minutes(5, &id);
    assert_eq!(n.ends(&id)["outcome"], "succeeded");
}

#[test]
fn a_deadline_lets_what_runs_finish_and_starts_nothing_more() {
    let n = home();
    let at = T0 + 90_000;
    let id = n.started(by_deadline(at));
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    n.on("act", move |_, _, _| {
        while !g.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        End::Exit(0)
    });
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.e().tick(T0);
    n.until(&id, |v| v["events"][0]["stage"] == "acting");
    // The timer and the write at the same moment.
    n.host.now.store(at, Ordering::Relaxed);
    for _ in 0..5 {
        n.e().tick(at);
    }
    assert_eq!(n.ending(&id), "draining");
    assert_eq!(
        n.refused("event", json!({ "id": id, "event": { "key": "x" } })),
        "ending"
    );
    assert!(n.steps("recorded").is_empty());
    go.store(true, Ordering::Relaxed);
    n.settle(&id);
    let ended = n.ends(&id);
    // All it had was through: the time was all it was made for.
    assert_eq!(ended["outcome"], "succeeded");
    assert_eq!((n.ran("act"), n.ran("check")), (1, 1));
    assert_eq!(ledger_of(&n, "result").len(), 1);
}

#[test]
fn time_ends_it_without_success_when_something_is_open() {
    let n = home();
    let id = n.started(by_deadline(T0 + 90_000));
    n.prints("act", vec![], End::Exit(75));
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.after(0, &id);
    n.minutes(2, &id);
    let ended = n.ends(&id);
    assert_eq!(ended["outcome"], "expired");
    let r = &n.steps("recorded")[0];
    assert_eq!(r["data"]["open"][0]["key"], "acme/app#1@a:review");
    assert!(r["text"].as_str().unwrap().contains("1 left open"));

    // `until` past its deadline was not reached, whatever is open. A pause stops no clock.
    n.says(json!({ "state": "open" }));
    let mut s = until("stop");
    s["life"]["deadline"] = json!(iso(n.host.now_ms() + 600_000));
    let id = n.started(s.clone());
    n.after(0, &id);
    n.call("pause", json!({ "id": id }));
    n.minutes(11, &id);
    assert_eq!(n.ends(&id)["outcome"], "expired");

    // One that is stopped runs into no time, and is not started past it.
    s["name"] = json!("Late");
    s["life"]["deadline"] = json!(iso(n.host.now_ms() + 600_000));
    let id = n.made(s);
    n.minutes(11, &id);
    assert_eq!(n.ending(&id), Value::Null);
    n.call("trial", json!({ "id": id }));
    n.settle(&id);
    assert_eq!(n.refused("start", json!({ "id": id })), "expired");
}

#[test]
fn a_session_that_hangs_gets_its_time_and_its_folder_is_kept_and_named() {
    let n = home();
    let id = n.started(by_deadline(T0 + 60_000));
    n.host
        .children
        .lock()
        .unwrap()
        .push(child("w1:p2", "working"));
    n.host.panes.lock().unwrap().push(life::Session {
        pane: "w1:p2".into(),
        session: Some("s-2".into()),
        cwd: Some("/srv/worktrees/app-2".into()),
        branch: Some("work/two".into()),
        uncommitted: Some(3),
        result: Some("half of it is there".into()),
        ..Default::default()
    });
    n.minutes(2, &id);
    n.minutes(60, &id);
    let v = n.get(&id);
    assert_eq!(v["life"]["ending"], "draining");
    assert!(v["waiting"].as_str().unwrap().contains("still at work"));
    assert!(n.host.closed.lock().unwrap().is_empty());
    n.host.now.fetch_add(86_400_000, Ordering::Relaxed);
    let ended = n.ends(&id);
    assert_eq!(ended["outcome"], "expired");
    let r = &n.steps("recorded")[0];
    assert_eq!(r["data"]["open"][0]["pane"], "w1:p2");
    assert_eq!(r["data"]["sessions"][0]["branch"], "work/two");
    let text = r["text"].as_str().unwrap();
    assert!(
        text.contains("3 changed files") && text.contains("/srv/worktrees/app-2"),
        "{text}"
    );
    let last = &ledger_of(&n, "result")[0];
    assert_eq!(
        (&last["worker"], &last["text"]),
        (&json!("w1:p2"), &json!("half of it is there"))
    );
    assert!(
        last["seq"].as_u64() < r["seq"].as_u64(),
        "its words come before its pane goes"
    );
    assert_eq!(*n.host.closed.lock().unwrap(), ["w1:p2"]);
}

#[cfg(target_os = "linux")]
#[test]
fn only_its_own_processes_go() {
    use std::os::unix::process::CommandExt;
    let n = home();
    let id = n.started(by_deadline(T0 + 60_000));
    let root = n.dir.canonicalize().unwrap();
    let sleeper = |mark: Option<String>| {
        let mut c = std::process::Command::new("sleep");
        c.arg("60").process_group(0);
        if let Some(m) = mark {
            c.env(crate::run::MARK_ENV, m);
        }
        c.spawn().unwrap()
    };
    let mut own = sleeper(Some(format!("{}:{id}:r:t;", root.display())));
    // Another bot's, one whose id only starts the same, and nobody's.
    let mut others = [
        sleeper(Some(format!("{}:bot-other:r:t;", root.display()))),
        sleeper(Some(format!("{}:{id}0:r:t;", root.display()))),
        sleeper(None),
    ];
    n.minutes(1, &id);
    n.ends(&id);
    let gone = own.wait().unwrap();
    let lives: Vec<bool> = others
        .iter_mut()
        .map(|c| c.try_wait().unwrap().is_none())
        .collect();
    for c in &mut others {
        c.kill().unwrap();
        c.wait().unwrap();
    }
    assert!(!gone.success());
    assert_eq!(lives, [true; 3]);
}

/// A trial puts its folder away while a snapshot is taken.
#[test]
fn a_folder_that_goes_while_it_is_copied_is_left_out() {
    let at = home().at;
    let (from, to) = (at.0.join("from"), at.0.join("to"));
    let trial = from.join("trial");
    std::fs::create_dir_all(&from).unwrap();
    let ends = Arc::new(AtomicBool::new(false));
    let stop = ends.clone();
    let blinks = std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let _ = std::fs::create_dir_all(&trial);
            let _ = std::fs::remove_dir_all(&trial);
        }
    });
    let all = std::panic::catch_unwind(|| (0..3000).for_each(|_| copy(&from, &to)));
    ends.store(true, Ordering::Relaxed);
    blinks.join().unwrap();
    assert!(all.is_ok());
}

/// Whether the last call of this thread was refused because what it names is removed already and only held open by someone.
#[cfg(windows)]
fn going() -> bool {
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetLastNtStatus() -> i32;
    }
    // SAFETY: it takes nothing and reads a value of this thread.
    unsafe { RtlGetLastNtStatus() == windows_sys::Win32::Foundation::STATUS_DELETE_PENDING }
}
#[cfg(not(windows))]
fn going() -> bool {
    false
}

fn copy(from: &Path, to: &Path) {
    let all = match std::fs::read_dir(from) {
        // Listed a moment ago and gone, as a trial's folder is after it. Windows refuses it while anyone still holds it, and
        // that may take long: it is as gone as one not found. Any other refusal is an error.
        Err(e) if going() || e.kind() == ErrorKind::NotFound || !from.is_dir() => return,
        all => all.unwrap(),
    };
    std::fs::create_dir_all(to).unwrap();
    for e in all.flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &to);
        } else if let Ok(bytes) = std::fs::read(e.path()) {
            // Not `fs::copy`: on Windows it may keep others from replacing the file.
            std::fs::write(to, bytes).unwrap();
        }
    }
}

/// Keeps what is on disk after every single write below `at`.
pub(super) fn snapshots(at: &Path) -> (Folder, Arc<AtomicU64>) {
    let to = Folder(std::env::temp_dir().join(format!("deck-life-snaps-{}", runs::random())));
    std::fs::create_dir_all(&to.0).unwrap();
    let count = Arc::new(AtomicU64::new(0));
    let (c, from, into) = (count.clone(), at.to_path_buf(), to.0.clone());
    let one = Mutex::new(());
    let f: OnWrite = Arc::new(move || {
        let _one = one.lock().unwrap();
        copy(
            &from,
            &into.join(c.fetch_add(1, Ordering::Relaxed).to_string()),
        );
    });
    WROTE.lock().unwrap().push((at.to_path_buf(), f));
    (to, count)
}

pub(super) fn stop_snapshots(at: &Path) {
    WROTE.lock().unwrap().retain(|(p, _)| p != at);
}

#[test]
fn a_crash_after_any_write_loses_nothing_and_does_nothing_twice() {
    let n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("dispose"));
    n.after(0, &id);
    n.after(1, &id);
    let (snaps, count) = snapshots(&n.at.0);
    n.minutes(5, &id);
    n.ends(&id);
    stop_snapshots(&n.at.0);
    let all = count.load(Ordering::Relaxed);
    assert!(all >= 12, "the end alone writes more often than {all}");
    let mut phases = std::collections::BTreeSet::new();
    for k in 0..all {
        let host = Arc::new(Fake::default());
        host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
        let m = node_at(&snaps.0.join(k.to_string()), host);
        m.says(evidence(|_| ()));
        phases.insert(m.ending(&id).to_string());
        m.minutes(8, &id);
        let ended = m.ends(&id);
        m.after(1, &id);
        assert_eq!(ended["outcome"], "succeeded", "after write {k}");
        assert_eq!((m.archive().len(), m.listed()), (1, 0), "after write {k}");
        for step in ["recorded", "released", "ended"] {
            assert_eq!(m.steps(step).len(), 1, "{step} after write {k}");
        }
        let dir = snaps.0.join(k.to_string());
        assert!(dir
            .join("constructs-archive")
            .join(&id)
            .join("bot.json")
            .is_file());
        assert!(!dir.join("constructs").join(&id).exists());
    }
    for p in [
        "null",
        "\"confirmed\"",
        "\"draining\"",
        "\"recorded\"",
        "\"released\"",
        "\"ended\"",
    ] {
        assert!(phases.contains(p), "no crash while {p}: {phases:?}");
    }
}

#[test]
fn a_once_bot_that_crashes_anywhere_writes_once_and_ends_once() {
    let n = home();
    let script = |n: &Node, there: Arc<AtomicU64>| {
        n.prints("check", vec![pr("a"), json!({ "cursor": 1 })], End::Exit(0));
        let t = there.clone();
        n.on("act", move |_, _, _| {
            t.fetch_add(1, Ordering::Relaxed);
            End::Exit(0)
        });
        n.on("verify", move |_, _, _| {
            End::Exit(i32::from(there.load(Ordering::Relaxed) == 0))
        });
    };
    script(&n, Arc::default());
    let id = n.started(once());
    let written = Arc::new(AtomicU64::new(0));
    script(&n, written.clone());
    let (snaps, count) = snapshots(&n.at.0);
    // What stood at the target at each of these moments.
    let at_target = Arc::new(Mutex::new(Vec::new()));
    let (w, a) = (written.clone(), at_target.clone());
    WROTE.lock().unwrap().push((
        n.at.0.clone(),
        Arc::new(move || a.lock().unwrap().push(w.load(Ordering::Relaxed))),
    ));
    n.after(0, &id);
    n.ends(&id);
    stop_snapshots(&n.at.0);
    let at_target = at_target.lock().unwrap().clone();
    assert_eq!(at_target.len() as u64, count.load(Ordering::Relaxed));
    assert!(!at_target.is_empty(), "no write was seen");
    for (k, had) in at_target.into_iter().enumerate() {
        let host = Arc::new(Fake::default());
        host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
        let m = node_at(&snaps.0.join(k.to_string()), host);
        let there = Arc::new(AtomicU64::new(had));
        script(&m, there.clone());
        m.minutes(3, &id);
        assert_eq!(m.ends(&id)["outcome"], "succeeded", "after write {k}");
        assert_eq!(
            there.load(Ordering::Relaxed),
            1,
            "written once, after write {k}"
        );
        assert_eq!(ledger_of(&m, "result").len(), 1, "after write {k}");
        assert_eq!(m.steps("recorded").len(), 1, "after write {k}");
    }
}

#[test]
fn nothing_is_released_before_the_ledger_has_it() {
    let mut n = home();
    let id = n.started(by_deadline(T0 + 60_000));
    n.host.panes.lock().unwrap().push(life::Session {
        pane: "w1:p2".into(),
        ..Default::default()
    });
    // The folder of the ledger is away and something is in its place.
    let (ledger, aside) = (n.at.0.join("constructs-ledger"), n.at.0.join("aside"));
    n.n.engine.take().unwrap().shutdown();
    std::fs::rename(&ledger, &aside).unwrap();
    std::fs::write(&ledger, "in the way").unwrap();
    n.n.engine = Some(open(&n.dir, &n.host));
    n.minutes(10, &id);
    let v = n.get(&id);
    assert_eq!(v["life"]["ending"], "draining");
    assert!(v["waiting"].as_str().unwrap().contains("ledger"), "{v}");
    assert!(n.host.closed.lock().unwrap().is_empty());
    std::fs::remove_file(&ledger).unwrap();
    std::fs::rename(&aside, &ledger).unwrap();
    assert_eq!(n.ends(&id)["outcome"], "succeeded");
    assert_eq!(*n.host.closed.lock().unwrap(), ["w1:p2"]);
    assert_eq!(n.steps("recorded").len(), 1);
}

#[test]
fn an_end_that_something_contradicts_is_given_up() {
    let n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("dispose"));
    n.after(0, &id);
    n.after(1, &id);
    n.minutes(5, &id);
    // Decided in the tick after the second look.
    while n.ending(&id) == Value::Null {
        n.after(1, &id);
    }
    // An event slips in while it is confirmed (a listener's last line).
    let e = event_of(&pr("late")["event"], T0).unwrap();
    n.e()
        .with(&id, |l| assert!(l.bot.take(e) == Taken::New))
        .unwrap();
    n.after(1, &id);
    assert_eq!(n.ending(&id), Value::Null);
    n.minutes(1, &id);
    assert_eq!(
        (n.ran("act"), n.get(&id)["state"].clone()),
        (1, json!("active"))
    );
    // Later it ends all the same, as another end.
    n.minutes(20, &id);
    n.ends(&id);
    assert_eq!(
        n.steps("recorded")[0]["op"],
        json!(format!("{id}/end/1/recorded"))
    );
}

#[test]
fn a_restored_bot_is_stopped_and_does_not_end_at_once() {
    let mut n = home();
    n.says(evidence(|_| ()));
    let mut s = until("dispose");
    s["backfill"] = json!(true);
    n.prints("check", vec![pr("a")], End::Exit(0));
    let id = n.started(s);
    n.minutes(18, &id);
    n.ends(&id);
    assert_eq!(n.ran("act"), 1);
    // By its id it answers from the archive, also after a restart.
    n.n.restart();
    let v = n.get(&id);
    assert_eq!(
        (&v["id"], &v["life"]["ending"]),
        (&json!(id), &json!("ended"))
    );
    assert!(!n.call("history", json!({ "id": id }))["runs"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        n.call("files", json!({ "id": id }))["files"]["check.py"],
        "pass"
    );
    assert_eq!(n.refused("start", json!({ "id": id })), "ended");
    assert_eq!(
        n.refused("delete", json!({ "id": id, "confirm": true })),
        "ended"
    );
    // The same wish finds it, and makes no second one.
    let again = n.call(
        "create",
        json!({ "request_id": "Release watch", "spec": v["spec"] }),
    );
    assert_eq!(again["id"], json!(id));

    assert_eq!(
        n.refused("archive.restore", json!({ "id": id, "revision": 0 })),
        "conflict"
    );
    let v = n.call(
        "archive.restore",
        json!({ "id": id, "revision": v["revision"] }),
    );
    assert_eq!(
        (&v["state"], &v["life"]["ending"]),
        (&json!("stopped"), &Value::Null)
    );
    assert_eq!((n.listed(), n.archive().len()), (1, 0));
    assert_eq!(
        n.refused("archive.restore", json!({ "id": id })),
        "not_ended"
    );
    n.settle(&id);
    assert_eq!(n.get(&id)["tested"], true, "it was tried again by itself");
    n.minutes(30, &id);
    assert_eq!(n.get(&id)["state"], "stopped");
    n.n.restart();
    n.call("start", json!({ "id": id }));
    n.minutes(4, &id);
    assert_eq!(
        n.ending(&id),
        Value::Null,
        "still done there: but looked at anew"
    );
    assert_eq!(n.ran("act"), 1, "what it did is not done again");
    // And it ends again, in records of its own.
    n.minutes(5, &id);
    n.ends(&id);
    let ops: Vec<Value> = n
        .steps("recorded")
        .iter()
        .map(|r| r["op"].clone())
        .collect();
    assert_eq!(ops, [1, 0].map(|k| json!(format!("{id}/end/{k}/recorded"))));
    assert_eq!(
        n.refused("archive.restore", json!({ "id": "bot-none" })),
        "not_found"
    );
}

#[test]
fn a_crash_while_it_is_restored_leaves_it_there_or_here() {
    let n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("dispose"));
    n.minutes(8, &id);
    n.ends(&id);
    n.after(1, &id);
    let (snaps, count) = snapshots(&n.at.0);
    n.call("archive.restore", json!({ "id": id }));
    n.settle(&id);
    stop_snapshots(&n.at.0);
    let mut seen = Vec::new();
    for k in 0..count.load(Ordering::Relaxed) {
        let host = Arc::new(Fake::default());
        host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
        let m = node_at(&snaps.0.join(k.to_string()), host);
        m.minutes(2, &id);
        let ended = m.ending(&id) == "ended";
        assert_eq!(
            (m.listed(), m.archive().len()),
            if ended { (0, 1) } else { (1, 0) }
        );
        assert_eq!(m.get(&id)["state"], "stopped");
        seen.push(ended);
    }
    assert!(seen.contains(&true) && seen.contains(&false), "{seen:?}");
}

#[test]
fn ended_bots_take_no_place_and_the_archive_is_searched_by_page() {
    let n = home();
    let id = n.started(by_deadline(T0 + 60_000));
    n.minutes(1, &id);
    n.ends(&id);
    let bare = |k: u32| {
        json!({ "request_id": k.to_string(), "spec": { "contract": 1, "name": format!("B{k}"),
        "trigger": { "kind": "event" }, "work": { "agent": { "prompt": "Sum it up." } } } })
    };
    for k in 0..200 {
        n.call("create", bare(k));
    }
    assert_eq!(n.refused("create", bare(200)), "too_many");
    assert_eq!(
        n.refused("archive.restore", json!({ "id": id })),
        "too_many"
    );
    // Sixty of them end, two at a time.
    let mut bots = n.e().lock();
    let some: Vec<String> = bots
        .keys()
        .filter(|k| **k != id)
        .take(60)
        .cloned()
        .collect();
    for (k, id) in some.iter().enumerate() {
        let l = bots.get_mut(id).unwrap();
        l.bot.state.desired = Desired::Active;
        life::confirm(
            l,
            life::Outcome::Replaced,
            format!("by number{k}."),
            Value::Null,
            true,
            T0,
        );
    }
    drop(bots);
    let list = |p: Value| n.call("archive.list", p);
    let mut now = n.host.now_ms();
    for _ in 0..6 {
        now += 1000;
        n.e().tick(now);
    }
    let first = list(json!({}));
    let count = first["bots"].as_array().unwrap().len();
    // All that ended in one moment stay on one page.
    assert_eq!((count, &first["more"]), (60, &json!(true)));
    let next = list(json!({ "before": first["bots"][count - 1]["at_ms"] }));
    assert_eq!(
        (next["bots"][0]["id"].as_str(), &next["more"]),
        (Some(id.as_str()), &json!(false))
    );
    let found = list(json!({ "query": "NUMBER7." }));
    assert_eq!(found["bots"].as_array().unwrap().len(), 1);
    assert_eq!(found["bots"][0]["outcome"], "replaced");
    n.call("create", bare(200));
    let said: Value =
        serde_json::from_str(include_str!("../../../../src/fixtures/constructs-rpc.json")).unwrap();
    same_shape(
        &next["bots"][0],
        &said["archive.list"]["bots"][0],
        "archive.list",
    );
}

#[test]
fn a_lost_ledger_gets_the_ends_again() {
    let mut n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("dispose"));
    n.minutes(8, &id);
    n.ends(&id);
    n.after(1, &id);
    n.n.engine.take().unwrap().shutdown();
    std::fs::remove_dir_all(n.at.0.join("constructs-ledger")).unwrap();
    n.n.engine = Some(open(&n.dir, &n.host));
    n.after(1, &id);
    n.after(1, &id);
    let r = n.steps("recorded");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["data"]["outcome"], "succeeded");
}

#[test]
fn before_an_update_nothing_starts_and_what_writes_may_finish() {
    let n = home();
    let mut s = spec();
    s["backfill"] = json!(true);
    let id = n.started(s);
    let free = Arc::new(AtomicBool::new(false));
    let f = free.clone();
    n.on("act", move |_, _, _| {
        while !f.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        End::Exit(0)
    });
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.e().tick(T0);
    n.until(&id, |v| v["events"][0]["stage"] == "acting");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        free.store(true, Ordering::Relaxed);
    });
    assert!(n.e().drain(Duration::from_secs(20)).is_empty());
    let v = n.get(&id);
    assert_eq!((&v["pending"], &v["running"]), (&json!(0), &Value::Null));
    n.after(60, &id);
    assert_eq!(n.ran("check"), 1);
    assert_eq!(n.refused("trial", json!({ "id": id })), "busy");
    // The update came to nothing.
    n.call("update.cancel", json!({}));
    n.after(60, &id);
    assert_eq!(n.ran("check"), 2);
    // Or nobody says so: a few minutes are the limit.
    n.call("update.drain", json!({ "wait_s": 0 }));
    n.after(60, &id);
    assert_eq!(n.ran("check"), 2);
    n.after(120, &id);
    assert_eq!(n.ran("check"), 3);

    // What takes longer is named, not waited for.
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    n.on("act", move |_, _, _| {
        while !g.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        End::Exit(0)
    });
    n.prints("check", vec![pr("b")], End::Exit(0));
    n.host.now.fetch_add(60_000, Ordering::Relaxed);
    n.e().tick(n.host.now_ms());
    n.until(&id, |v| v["events"][0]["stage"] == "acting");
    assert_eq!(n.e().drain(Duration::from_millis(50)), ["PR Reviewer"]);
    go.store(true, Ordering::Relaxed);
    n.settle(&id);
}

#[test]
fn a_move_takes_life_holds_tasks_and_what_it_knows_along() {
    use hold::{Kind, Status};
    let (a, b) = (home(), home());
    a.says(evidence(|_| ()));
    b.says(evidence(|_| ()));
    let mut s = until("archive");
    s["life"]["deadline"] = json!(iso(T0 + 365 * 86_400_000));
    let id = a.started(s);
    a.after(0, &id);
    a.after(1, &id);
    let hold = |k: u32, kind, state| hold::Hold {
        id: format!("H-{k}"),
        kind,
        state,
        digest: "9f2c".into(),
        seq: 3,
        ..Default::default()
    };
    a.e()
        .with(&id, |l| {
            l.holds.holds = vec![
                hold(1, Kind::Question, Status::Open),
                hold(2, Kind::Call, Status::Allowed),
                hold(3, Kind::Call, Status::Declined),
            ];
            l.tasks.tasks.insert("T-1".into(), Default::default());
            l.sessions
                .cut(&RunRef::default(), 1, 2, "the server went down".into());
        })
        .unwrap();
    a.e().note(Record {
        kind: "next".into(),
        bot: Some(id.clone()),
        text: "ask dev".into(),
        at_ms: 7,
        ..Default::default()
    });
    let pack = a.call("files", json!({ "id": id }));
    let there = json!({ "id": id, "spec": pack["spec"], "files": pack["files"], "created_ms": 5 });
    b.call("receive", there.clone());
    b.call("trial", json!({ "id": id }));
    b.settle(&id);
    // An old Deck, then a node that lacks a part.
    let leave = |f: Value| {
        a.e()
            .call("leave", &json!({ "id": id, "to": "B", "features": f }))
    };
    let (code, why) = leave(Value::Null).unwrap_err();
    assert!(
        code == "unsupported" && why.contains("update Deck"),
        "{why}"
    );
    let (code, why) = leave(json!(["life", "ledger", "holds"])).unwrap_err();
    assert!(
        code == "unsupported" && why.contains("`queue`") && why.contains("B "),
        "{why}"
    );
    assert_eq!(a.get(&id)["leaving"], Value::Null);
    let all = json!(["life", "ledger", "holds", "queue"]);
    // A session it opened cannot come along: the move waits for it.
    a.host
        .children
        .lock()
        .unwrap()
        .push(child("w1:p1", "working"));
    assert_eq!(leave(all.clone()).unwrap()["stopped"], false);
    assert_eq!(a.refused("handover", json!({ "id": id })), "busy");
    a.host.children.lock().unwrap().clear();
    assert_eq!(leave(all).unwrap()["stopped"], true);
    let mut state = a.call("handover", json!({ "id": id }));
    state["id"] = json!(id);
    // Asked twice: the answer got lost.
    b.call("accept", state.clone());
    b.call("accept", state);
    a.call("gone", json!({ "id": id }));
    b.call("settle", json!({ "id": id }));
    let v = b.get(&id);
    assert_eq!(v["life"]["last_look"]["evidence"]["version"], "a1");
    assert_eq!((&v["next"], &v["holds"]), (&json!("ask dev"), &json!(1)));
    assert_eq!(ledger_of(&b, "next").len(), 1);
    b.e()
        .with(&id, |l| {
            let holds: Vec<_> = l
                .holds
                .holds
                .iter()
                .map(|h| (h.state, h.digest != "9f2c"))
                .collect();
            assert_eq!(
                holds,
                [
                    (Status::Open, false),
                    (Status::Stale, true),
                    (Status::Declined, true)
                ],
                "no yes travels"
            );
            assert!(l.tasks.tasks.contains_key("T-1"));
            assert_eq!(l.sessions.cut.len(), 1);
            l.holds.holds.clear();
        })
        .unwrap();
    // The first look was made over there: the second here ends it.
    b.minutes(6, &id);
    assert_eq!(b.ends(&id)["outcome"], "succeeded");
    // It ended here: no copy of it is taken in, and it does not leave.
    assert_eq!(b.refused("receive", there), "exists");
    assert_eq!(
        b.refused(
            "leave",
            json!({ "id": id, "to": "A", "features": ["life"] })
        ),
        "ended"
    );
}

#[test]
fn stop_is_no_end() {
    let n = home();
    n.says(evidence(|_| ()));
    let id = n.started(until("dispose"));
    n.minutes(2, &id);
    n.call("stop", json!({ "id": id }));
    n.minutes(30, &id);
    assert_eq!((n.listed(), n.archive().len()), (1, 0));
    assert_eq!(ledger_of(&n, "decision")[0]["text"], "stopped by hand");
    n.call("start", json!({ "id": id }));
}

#[test]
fn while_it_drains_a_task_that_hangs_gets_its_time_and_is_recorded_as_open() {
    let n = home();
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["queue"] = json!({ "active": 1, "task_max_s": 600 });
    s["life"] = json!({ "kind": "deadline", "deadline": iso(T0 + 60_000) });
    let id = queue_started(&n, s);
    *n.host.session.lock().unwrap() = Some(Arc::new(|w: &Whole, stop: &AtomicBool| {
        (w.on)(Sign::Working);
        waits_for(stop)
    }));
    n.call("event", json!({ "id": id, "event": { "key": "T-1" } }));
    let tick = |s: u64| {
        n.host.now.fetch_add(s * 1000, Ordering::Relaxed);
        n.e().tick(n.host.now_ms());
    };
    tick(0);
    for _ in 0..10 {
        tick(60);
    }
    let v = n.get(&id);
    assert_eq!(
        (&v["life"]["ending"], &v["runs"][0]["task"]),
        (&json!("draining"), &json!("T-1"))
    );
    // Ten minutes from the start of draining, in the second minute.
    (0..3).for_each(|_| tick(60));
    n.settle(&id);
    assert_eq!(n.ends(&id)["outcome"], "expired");
    let open = n.steps("recorded")[0]["data"]["open"].clone();
    assert_eq!(
        (&open[0]["key"], &open[1]["what"]),
        (&json!("T-1"), &json!("run")),
        "{open}"
    );
}
