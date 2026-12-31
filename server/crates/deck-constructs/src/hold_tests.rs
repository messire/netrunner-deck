//! What is held, without any client but the RPC: a whole Claude Code that asks
//! ICE for its calls as the hook does, and a clock of the test's own.

use std::sync::mpsc::Sender;

use super::*;
use crate::hold::{ask, spool, wonders, Call, Ice, Spooled, Verdict};

const RISK: &str = "merges a pull request";
const MERGE: &str = "gh pr merge 12";

fn asks(rule: &str) -> Ice {
    Ice::Asks {
        rule: rule.into(),
        reason: RISK.into(),
    }
}

/// What a session does: each run takes the next script; `calls` counts what ran.
type Does1 = Box<dyn FnOnce(&Sees) -> Result<String, AskError> + Send>;

struct Sees<'a> {
    engine: Arc<Engine>,
    whole: &'a Whole<'a>,
    stop: &'a AtomicBool,
    ran: Arc<Mutex<Vec<String>>>,
}

impl Sees<'_> {
    fn call_in(&self, cwd: &str, command: &str) -> Verdict {
        (self.whole.on)(Sign::Working);
        let input = json!({ "command": command, "description": "x" });
        let v = ask(
            &self.engine,
            &self.whole.run,
            &Call {
                tool: "Bash",
                input: &input,
                cwd: Some(cwd),
                session: None,
                rule: "merge",
                reason: RISK,
                pane: None,
            },
        );
        if v == Verdict::Allow {
            self.ran.lock().unwrap().push(command.into());
        }
        v
    }
    fn call(&self, command: &str) -> Verdict {
        self.call_in(self.whole.folder, command)
    }
    fn refused(&self, command: &str) -> String {
        match self.call(command) {
            Verdict::Refuse(why) => why,
            Verdict::Allow => panic!("{command} was let through"),
        }
    }
    fn until_stopped(&self) -> Result<String, AskError> {
        while !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(AskError::Failed("stopped".into()))
    }
}

struct Bot1 {
    n: Node,
    id: String,
    scripts: Arc<Mutex<VecDeque<Does1>>>,
    /// Folder and what was told, a line a session.
    seen: Arc<Mutex<Vec<(String, String)>>>,
    ran: Arc<Mutex<Vec<String>>>,
    current: Arc<Mutex<std::sync::Weak<Engine>>>,
}

impl Bot1 {
    fn new(spec: impl FnOnce(&mut Value)) -> Bot1 {
        let n = node();
        *n.host.ice.lock().unwrap() = asks("merge");
        let mut s = whole(&n.dir);
        s["contract"] = json!(2);
        // Rounds of its own only when a test wants them.
        s["trigger"] = json!({ "kind": "interval", "every_s": 86400 });
        spec(&mut s);
        let id = queue_started(&n, s);
        let b = Bot1 {
            current: Arc::new(Mutex::new(Arc::downgrade(n.e()))),
            n,
            id,
            scripts: Arc::default(),
            seen: Arc::default(),
            ran: Arc::default(),
        };
        let (scripts, seen, ran, current) = (
            b.scripts.clone(),
            b.seen.clone(),
            b.ran.clone(),
            b.current.clone(),
        );
        *b.n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, stop: &AtomicBool| {
            seen.lock()
                .unwrap()
                .push((w.folder.into(), w.told.clone().unwrap_or_default()));
            let script = scripts.lock().unwrap().pop_front();
            let engine = current.lock().unwrap().upgrade().unwrap();
            let sees = Sees {
                engine,
                whole: w,
                stop,
                ran: ran.clone(),
            };
            script.map_or(Ok("[skip]".into()), |f| f(&sees))
        }));
        b
    }
    fn round() -> Bot1 {
        let b = Bot1::new(|_| {});
        b.due();
        b
    }
    fn queue() -> Bot1 {
        Bot1::new(|s| s["queue"] = json!({ "active": 2 }))
    }
    /// The first round comes now.
    fn due(&self) {
        let now = self.n.host.now_ms();
        self.n
            .e()
            .with(&self.id, |l| l.bot.state.next_ms = Some(now))
            .unwrap();
    }
    fn event(&self, key: &str) {
        self.n
            .call("event", json!({ "id": self.id, "event": { "key": key } }));
    }
    fn then(&self, f: impl FnOnce(&Sees) -> Result<String, AskError> + Send + 'static) {
        self.scripts.lock().unwrap().push_back(Box::new(f));
    }
    fn after(&self, s: u64) {
        self.n.after(s, &self.id);
    }
    fn sessions(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
    fn told(&self, i: usize) -> String {
        self.seen.lock().unwrap()[i].1.clone()
    }
    fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }
    fn hold(&self, i: usize) -> Value {
        self.n.call("hold.list", json!({ "state": "all" }))["holds"][i].clone()
    }
    fn state(&self, i: usize) -> String {
        self.hold(i)["state"].as_str().unwrap_or("none").into()
    }
    fn count(&self) -> usize {
        self.n.call("hold.list", json!({ "state": "all" }))["holds"]
            .as_array()
            .unwrap()
            .len()
    }
    fn request(&self, i: usize, answer: &str) -> Value {
        let h = self.hold(i);
        json!({
            "id": self.id, "hold": h["id"], "seq": h["seq"], "answer": answer,
            "version": self.n.get(&self.id)["version"],
        })
    }
    fn answer(&self, i: usize, answer: &str) -> Value {
        self.n.call("hold.answer", self.request(i, answer))
    }
    /// kill -9 and a new server: nobody gets to tidy up. The copy is what lay
    /// on disk at that moment.
    fn killed(&mut self) {
        let copy = self.n.dir.with_extension("copy");
        let _ = std::fs::remove_dir_all(&copy);
        copy_all(&self.n.dir, &copy);
        self.n.e().shutdown();
        self.n.settle(&self.id);
        self.n.engine = None;
        std::fs::remove_dir_all(&self.n.dir).unwrap();
        std::fs::rename(&copy, &self.n.dir).unwrap();
        self.n.engine = Some(open(&self.n.dir, &self.n.host));
        *self.current.lock().unwrap() = Arc::downgrade(self.n.e());
    }
}

/// A check that failed inside a session must not pass for a bot's error.
impl Drop for Bot1 {
    fn drop(&mut self) {
        let failed = self
            .n
            .engine
            .as_ref()
            .map(|e| e.read(&self.id, |b| b.state.failed.clone()).ok().flatten());
        let left = self.scripts.lock().unwrap().len();
        if !std::thread::panicking() {
            assert_eq!(failed.flatten(), None);
            assert_eq!(left, 0, "sessions that never came");
        }
    }
}

fn copy_all(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let there = to.join(e.file_name());
        if e.path().is_dir() {
            copy_all(&e.path(), &there);
        } else {
            std::fs::copy(e.path(), there).unwrap();
        }
    }
}

/// One held call of a round that ended.
fn one_held(b: &Bot1) {
    b.then(|s| {
        let why = s.refused(MERGE);
        assert!(
            why.contains("held as H-1") && why.contains("[hold H-1]"),
            "{why}"
        );
        Ok("Did the rest.\n[hold H-1]".into())
    });
    b.after(0);
    assert_eq!((b.sessions(), b.count(), b.ran().len()), (1, 1, 0));
}

#[test]
fn held_allowed_and_run_exactly_once() {
    let b = Bot1::round();
    one_held(&b);
    let h = b.hold(0);
    assert_eq!(
        (&h["kind"], &h["state"], &h["rule"], &h["risk"], &h["call"]),
        (
            &json!("call"),
            &json!("open"),
            &json!("merge"),
            &json!(RISK),
            &json!({ "command": MERGE })
        )
    );
    assert!(h.get("goes").is_none());
    // No answer: nothing happens, for ever.
    b.after(3600);
    b.after(3600);
    assert_eq!((b.sessions(), b.state(0)), (1, "open".into()));
    let list = b.n.call("list", json!({}));
    assert_eq!(
        (&list["holds"][0]["id"], &list["ice"]),
        (&json!("H-1"), &json!(true))
    );
    assert_eq!(
        (&list["bots"][0]["attention"], &list["bots"][0]["waiting"]),
        (&json!(1), &json!("held: needs a newer Deck"))
    );
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        // The grant is used up: the same once more is another question.
        assert!(s.refused(MERGE).contains("H-2"));
        Ok("merged".into())
    });
    b.answer(0, "allow_once");
    b.after(1);
    assert!(b.told(1).contains("exactly this call") && b.told(1).contains(MERGE));
    let over: Vec<_> = {
        let all = b.n.host.over.lock().unwrap();
        all.iter().map(|r| (r.why, r.again, r.out)).collect()
    };
    // (It tried the call once more, and that is held again.)
    let (time, answer) = (Some(Why::Time), Some(Why::Answer));
    assert_eq!(
        over,
        [(time, false, Out::Waits), (answer, false, Out::Waits)]
    );
    for _ in 0..5 {
        b.after(600);
    }
    // Exactly one extra round.
    assert_eq!((b.sessions(), b.ran()), (2, vec![MERGE.to_string()]));
    assert_eq!(
        (b.state(0), &b.hold(1)["before"]),
        ("spent".into(), &json!("H-1"))
    );
    let ops: Vec<Value> = ledger_of(&b.n, "hold")
        .iter()
        .map(|r| r["op"].clone())
        .collect();
    for seq in 1..=3 {
        let op = json!(format!("{}/hold/H-1/{seq}", b.id));
        assert_eq!(ops.iter().filter(|o| **o == op).count(), 1, "{ops:?}");
    }
}

#[test]
fn two_clients_answer_at_once_and_one_of_them_counts() {
    let b = Bot1::round();
    one_held(&b);
    let requests = [b.request(0, "allow_once"), b.request(0, "decline")];
    let start = Arc::new(std::sync::Barrier::new(2));
    let all: Vec<_> = requests
        .into_iter()
        .map(|r| {
            let (e, start) = (b.n.e().clone(), start.clone());
            std::thread::spawn(move || {
                start.wait();
                e.call("hold.answer", &r)
            })
        })
        .collect();
    let all: Vec<_> = all.into_iter().map(|t| t.join().unwrap()).collect();
    let codes: Vec<_> = all
        .iter()
        .filter_map(|a| a.as_ref().err().map(|e| e.0))
        .collect();
    assert_eq!(codes, ["already_answered"], "{all:?}");
}

#[test]
fn an_answer_is_for_what_its_client_saw() {
    let b = Bot1::round();
    one_held(&b);
    let old = b.request(0, "allow_once");
    let mut other = old.clone();
    other["version"] = json!(7);
    assert_eq!(b.n.refused("hold.answer", other), "stale");
    // Put off by another client: the first one's picture is old.
    let mut later = b.request(0, "later");
    later["until_ms"] = json!(T0 + 100_000);
    b.n.call("hold.answer", later);
    assert_eq!(b.n.refused("hold.answer", old), "stale");
    assert_eq!((b.state(0), b.sessions()), ("later".into(), 1));
    b.after(101);
    assert_eq!((b.state(0), b.sessions()), ("open".into(), 1));
    b.answer(0, "allow_once");
    assert_eq!(
        b.n.refused("hold.answer", b.request(0, "allow_once")),
        "already_answered"
    );
    let mut none = b.request(0, "decline");
    none["hold"] = json!("H-9");
    assert_eq!(b.n.refused("hold.answer", none), "not_found");
    assert_eq!(
        b.n.refused("hold.answer", b.request(0, "yes")),
        "invalid_params"
    );
}

#[test]
fn a_grant_is_for_exactly_that_call() {
    let b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    let other = b.n.dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let there = other.display().to_string();
    b.then(move |s| {
        assert!(s
            .refused("gh pr merge 13")
            .contains("allowed H-1 only exactly"));
        assert!(matches!(s.call_in(&there, MERGE), Verdict::Refuse(_)));
        assert!(matches!(
            s.call("gh pr merge 12 --admin"),
            Verdict::Refuse(_)
        ));
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.after(1);
    assert_eq!((b.ran(), b.count()), (vec![MERGE.to_string()], 4));
}

#[test]
fn what_the_user_declined_stays_declined_in_every_form_ice_sees() {
    let b = Bot1::round();
    one_held(&b);
    let mut no = b.request(0, "decline");
    no["text"] = json!("Wait for the review of dev.");
    b.n.call("hold.answer", no);
    b.then(|s| {
        assert!(s.whole.told.as_ref().unwrap().contains("review of dev"));
        for again in [
            MERGE,
            "gh pr merge 12 --admin",
            "gh api -X PUT repos/acme/app/pulls/12/merge",
        ] {
            let why = s.refused(again);
            assert!(
                why.contains("declined it as H-1") && why.contains("review of dev"),
                "{why}"
            );
        }
        // By another tool.
        let input = json!({ "owner": "acme", "repo": "app", "pull_number": 12 });
        let by_tool = ask(
            &s.engine,
            &s.whole.run,
            &Call {
                tool: "mcp__github__merge_pull_request",
                input: &input,
                cwd: Some(s.whole.folder),
                session: None,
                rule: "merge-mcp",
                reason: RISK,
                pane: None,
            },
        );
        assert!(matches!(by_tool, Verdict::Refuse(w) if w.contains("H-1")));
        // Another thing is another question.
        assert!(s.refused("gh pr merge 14").contains("held as H-2"));
        Ok("left it".into())
    });
    b.after(1);
    assert_eq!((b.sessions(), b.count(), b.ran().len()), (2, 2, 0));
}

fn child<'a>(input: &'a Value, cwd: &'a str) -> Call<'a> {
    Call {
        tool: "Bash",
        input,
        cwd: Some(cwd),
        session: None,
        rule: "merge",
        reason: RISK,
        pane: Some("w1:p2"),
    }
}

#[test]
fn a_child_has_no_more_rights_than_its_bot() {
    let b = Bot1::round();
    one_held(&b);
    let owner = b.n.e().read(&b.id, |_| ()).map(|()| RunRef {
        bot: b.id.clone(),
        version: 1,
        run: b.hold(0)["run"].as_str().unwrap().into(),
        ..Default::default()
    });
    let owner = owner.unwrap();
    let cwd = b.n.dir.display().to_string();
    let input = json!({ "command": MERGE });
    let as_child = |v: &Value| ask(b.n.e(), &owner, &child(v, &cwd));
    // The same call by way of a child is the same hold, not a second try.
    let Verdict::Refuse(why) = as_child(&input) else {
        panic!()
    };
    assert!(
        why.contains("H-1") && why.contains("end your turn"),
        "{why}"
    );
    assert_eq!((b.count(), &b.hold(0)["who"]), (1, &json!("w1:p2")));
    b.answer(0, "decline");
    let wrapped = json!({ "command": "cd /x && gh pr merge 12" });
    for v in [&input, &wrapped] {
        assert!(matches!(as_child(v), Verdict::Refuse(w) if w.contains("declined")));
    }
    // What the child asks its user is the bot's question.
    let q = json!({ "questions": [{ "question": "Which room?", "options": [{ "label": "A", "description": "the big one" }] }] });
    assert!(wonders(b.n.e(), &owner, "w1:p2", &q).contains("H-2"));
    let h = b.hold(1);
    assert_eq!(
        (&h["kind"], &h["who"]),
        (&json!("question"), &json!("w1:p2"))
    );
    assert!(h["call"]["question"]
        .as_str()
        .unwrap()
        .contains("the big one"));
}

#[test]
fn a_childs_hold_goes_on_in_the_bots_next_session_and_in_its_folder() {
    let b = Bot1::round();
    b.after(0);
    let tree = b.n.dir.join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    let there = crate::run::canonical(&tree).unwrap().display().to_string();
    let owner = RunRef {
        bot: b.id.clone(),
        run: "r1".into(),
        ..Default::default()
    };
    let input = json!({ "command": MERGE });
    assert_ne!(ask(b.n.e(), &owner, &child(&input, &there)), Verdict::Allow);
    b.answer(0, "allow_once");
    b.then(|s| {
        assert!(s.whole.also.is_some() && s.whole.prompt.starts_with("Do this;"));
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.after(1);
    assert_eq!(
        (b.seen.lock().unwrap()[1].0.clone(), b.ran().len()),
        (there, 1)
    );
}

#[test]
fn rights_rule_folder_or_ice_changed_in_between_and_the_answer_is_stale() {
    type Change = fn(&Bot1);
    let changes: [(&str, Change); 6] = [
        ("version", |b| {
            let v = b.n.get(&b.id);
            b.n.call(
                "update",
                json!({ "id": b.id, "revision": v["revision"], "set": { "about": "x" } }),
            );
            b.n.e()
                .with(&b.id, |l| {
                    l.bot.state.asks.clear();
                    l.bot.meta.version = 2;
                })
                .unwrap();
        }),
        ("consent", |b| {
            b.n.e()
                .with(&b.id, |l| l.bot.state.asks.insert(1, vec!["all".into()]))
                .unwrap();
        }),
        ("rule", |b| *b.n.host.ice.lock().unwrap() = asks("other")),
        ("forbidden", |b| {
            *b.n.host.ice.lock().unwrap() = Ice::Forbids
        }),
        ("off", |b| *b.n.host.ice.lock().unwrap() = Ice::Off),
        ("folder", |b| {
            b.n.e()
                .with(&b.id, |l| l.holds.holds[0].cwd = Some("/gone/away".into()))
                .unwrap();
        }),
    ];
    for (what, change) in changes {
        let b = Bot1::round();
        one_held(&b);
        change(&b);
        assert_eq!(
            b.n.refused("hold.answer", b.request(0, "allow_once")),
            "stale",
            "{what}"
        );
        assert_eq!(b.state(0), "stale", "{what}");
        // It is asked anew, and never runs on the old answer.
        *b.n.host.ice.lock().unwrap() = asks("merge");
        b.then(|s| {
            assert!(s.whole.told.as_ref().unwrap().contains("asked anew"));
            assert!(s.refused(MERGE).contains("H-2"));
            Ok("[hold H-2]".into())
        });
        b.after(1);
        assert_eq!((b.sessions(), b.ran().len()), (2, 0), "{what}");
        assert_eq!(
            b.n.refused("hold.answer", b.request(0, "allow_once")),
            "stale"
        );
    }
}

/// Else a call that only a new bot is refused could never be allowed.
#[test]
fn the_answer_goes_by_the_rules_the_bot_has() {
    for old in [false, true] {
        let b = Bot1::round();
        one_held(&b);
        if old {
            let marked = b.n.e().read(&b.id, |b| b.mark_as_before(1));
            marked.unwrap().unwrap();
        }
        b.answer(0, "allow_once");
        assert_eq!(b.n.host.old.lock().unwrap().last(), Some(&old));
    }
}

#[test]
fn a_grant_does_not_outlive_a_change_either() {
    let b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.n.e().with(&b.id, |l| l.bot.meta.version = 2).unwrap();
    b.then(|s| {
        assert!(s.refused(MERGE).contains("H-2"));
        Ok("[hold H-2]".into())
    });
    b.after(1);
    assert_eq!((b.state(0), b.ran().len()), ("stale".into(), 0));
}

#[test]
fn a_grant_that_was_not_used_goes_with_its_round() {
    let b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.then(|_| Ok("somebody else merged it".into()));
    b.after(1);
    assert_eq!((b.state(0), b.sessions()), ("withdrawn".into(), 2));
}

#[test]
fn a_cancelled_task_takes_its_holds_along() {
    let b = Bot1::queue();
    for _ in 0..2 {
        b.then(|s| {
            s.refused(MERGE);
            Ok("done what I could".into())
        });
    }
    b.event("a");
    b.event("b");
    b.after(0);
    // Whatever it said, its task is held; each task has a hold of its own.
    assert_eq!(b.n.get(&b.id)["queue"]["held"], 2);
    assert_eq!(b.count(), 2);
    let dropped = b.hold(0)["task"].clone();
    let late = b.request(0, "allow_once");
    b.n.call("drop", json!({ "id": b.id, "key": dropped }));
    // Faster than the next tick.
    assert_eq!(b.n.refused("hold.answer", late), "stale");
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.answer(1, "allow_once");
    b.after(1);
    b.after(1);
    b.after(600);
    assert_eq!(
        (b.state(0), b.state(1)),
        ("withdrawn".into(), "spent".into())
    );
    assert_eq!(
        (
            b.sessions(),
            b.ran().len(),
            b.n.get(&b.id)["pending"].as_u64()
        ),
        (3, 1, Some(0))
    );
    // A child of a task that is over has nobody who would go on with it.
    let owner = RunRef {
        bot: b.id.clone(),
        task: Some("a".into()),
        run: "r".into(),
        ..Default::default()
    };
    let input = json!({ "command": MERGE });
    let v = ask(b.n.e(), &owner, &child(&input, "/"));
    assert!(matches!(v, Verdict::Refuse(w) if w.contains("is over")));
    assert_eq!(b.count(), 2);
}

#[test]
fn only_the_branch_that_asks_stands_still() {
    let b = Bot1::queue();
    b.then(|s| {
        s.refused(MERGE);
        Ok("[hold H-1]".into())
    });
    b.event("a");
    b.event("b");
    b.after(0);
    b.after(600);
    let q = b.n.get(&b.id)["queue"].clone();
    // One held and without a slot, the other through.
    assert_eq!(
        (&q["held"], &q["active"], &q["queued"]),
        (&json!(1), &json!(0), &json!(0))
    );
    // Its own events of the source go on; the held one waits for ever.
    b.event("c");
    b.after(1);
    assert_eq!(
        (b.sessions(), b.n.get(&b.id)["pending"].as_u64()),
        (3, Some(1))
    );
}

#[test]
fn a_question_is_answered_in_words_and_the_task_goes_on_once() {
    let mut b = Bot1::queue();
    b.then(|_| Ok("So far so good.\n[hold] Which room?\nadvice: the big one\nConsequence: the meeting waits".into()));
    b.event("a");
    b.after(0);
    let h = b.hold(0);
    assert_eq!(
        (
            &h["kind"],
            &h["call"]["question"],
            &h["advice"],
            &h["consequence"]
        ),
        (
            &json!("question"),
            &json!("Which room?"),
            &json!("the big one"),
            &json!("the meeting waits")
        )
    );
    assert_eq!(
        b.n.refused("hold.answer", b.request(0, "allow_once")),
        "invalid_params"
    );
    assert_eq!(
        b.n.refused("hold.answer", b.request(0, "reply")),
        "invalid_params"
    );
    let mut r = b.request(0, "reply");
    r["text"] = json!("The small one, use ghp_0123456789abcdefghij");
    b.n.call("hold.answer", r);
    assert!(!b.hold(0)["text"].as_str().unwrap().contains("ghp_"));
    b.killed();
    b.after(1);
    b.after(1);
    assert!(b.told(1).contains("The small one"), "{}", b.told(1));
    b.killed();
    b.after(600);
    assert_eq!(
        (b.sessions(), b.n.get(&b.id)["pending"].as_u64()),
        (2, Some(0))
    );
}

#[test]
fn waiting_for_something_outside_is_no_decision() {
    let b = Bot1::queue();
    b.then(|_| Ok("[wait] the deploy; until 2027-01-15T08:01:00Z".into()));
    b.event("a");
    b.after(0);
    assert_eq!(
        (b.count(), &b.n.get(&b.id)["queue"]["waiting"]),
        (0, &json!(1))
    );
}

#[test]
fn kill_9_between_the_grant_and_the_call_and_it_is_asked_again() {
    let mut b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        s.until_stopped()
    });
    b.n.host.now.fetch_add(1000, Ordering::Relaxed);
    b.n.e().tick(b.n.host.now_ms());
    b.n.until(&b.id, |_| b.ran().len() == 1);
    // Spent on disk before the call was let through.
    let file = std::fs::read_to_string(b.n.dir.join(&b.id).join("holds.json")).unwrap();
    assert!(file.contains(r#""state":"spent""#), "{file}");
    b.killed();
    assert_eq!(b.state(0), "maybe_ran");
    b.then(|s| {
        let told = s.whole.told.clone().unwrap();
        assert!(
            told.contains("may have run or not") && told.contains("was cut off"),
            "{told}"
        );
        assert!(s.refused(MERGE).contains("H-2"));
        Ok("[hold H-2]".into())
    });
    b.after(1);
    b.after(600);
    assert_eq!((b.sessions(), b.ran().len()), (3, 1));
    assert_eq!(b.hold(1)["before"], "H-1");
}

#[test]
fn kill_9_between_the_answer_and_what_goes_on_and_it_goes_on_once() {
    let mut b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.killed();
    assert_eq!((b.state(0), b.sessions()), ("allowed".into(), 1));
    // And once more when the session was there, but had done nothing yet.
    b.then(|s| s.until_stopped());
    b.n.host.now.fetch_add(1000, Ordering::Relaxed);
    b.n.e().tick(b.n.host.now_ms());
    b.n.until(&b.id, |_| b.sessions() == 2);
    b.killed();
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.after(1);
    b.after(600);
    b.killed();
    b.after(600);
    assert_eq!(
        (b.sessions(), b.ran().len(), b.state(0)),
        (3, 1, "spent".into())
    );
}

#[test]
fn a_running_session_uses_the_answer_itself_and_no_other_is_started() {
    let b = Bot1::round();
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    b.then(move |s| {
        s.refused(MERGE);
        while !g.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.n.e().tick(T0);
    b.n.until(&b.id, |v| v["holds"] == 1);
    b.answer(0, "allow_once");
    go.store(true, Ordering::Relaxed);
    b.n.settle(&b.id);
    b.after(600);
    assert_eq!((b.sessions(), b.state(0)), (1, "spent".into()));
}

#[test]
fn a_limit_of_the_plan_does_not_eat_the_answer() {
    let b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.then(|s| {
        Err(AskError::Later {
            reason: "the plan's limit".into(),
            until_ms: Some(s.engine.host.now_ms() + 3_600_000),
        })
    });
    b.after(1);
    for _ in 0..5 {
        b.after(60);
    }
    assert_eq!(b.sessions(), 2);
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.after(3600);
    assert_eq!((b.sessions(), b.ran().len()), (3, 1));
}

#[test]
fn a_call_with_a_secret_is_not_held_and_says_what_to_do() {
    let b = Bot1::round();
    b.then(|s| {
        let why = s.refused("GH_TOKEN=ghp_0123456789abcdefghij gh pr merge 12");
        assert!(why.contains("variable or a file"), "{why}");
        Ok("[failed] it wants a token".into())
    });
    b.after(0);
    assert_eq!(b.count(), 0);
    let r = &ledger_of(&b.n, "hold")[0];
    assert_eq!(r["action"], "refused");
    assert!(!r.to_string().contains("ghp_"));
}

#[test]
fn a_call_made_without_an_engine_is_held_once_it_is_there() {
    let b = Bot1::round();
    one_held(&b);
    let call = |command: &str| Spooled {
        run: RunRef {
            bot: b.id.clone(),
            run: "r9".into(),
            token: "secret-of-the-run".into(),
            ..Default::default()
        },
        tool: "Bash".into(),
        input: json!({ "command": command }),
        cwd: Some(b.n.dir.display().to_string()),
        rule: "merge".into(),
        reason: RISK.into(),
        ..Default::default()
    };
    for c in [
        MERGE,
        "gh pr merge 15",
        "GH_TOKEN=ghp_0123456789abcdefghij gh pr merge 16",
    ] {
        spool(&b.n.dir, &call(c)).unwrap();
    }
    let dir = ledger::beside(&b.n.dir, "spool");
    let files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(files.len(), 2);
    #[cfg(unix)]
    for f in &files {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!std::fs::read_to_string(f).unwrap().contains("secret-of"));
    }
    // An allowed call is not used up by an old attempt.
    b.answer(0, "allow_once");
    b.n.call("pause", json!({ "id": b.id }));
    b.after(1);
    assert_eq!(
        (b.count(), b.state(0), b.state(1)),
        (2, "allowed".into(), "open".into())
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_agents_advice_stands_beside_the_rules_words() {
    let b = Bot1::round();
    b.then(|s| {
        s.refused(MERGE);
        let note = |v: Value| s.engine.call("hold.note", &v);
        let run = &s.whole.run.token;
        note(json!({ "run": run, "hold": "H-1", "advice": "merge: it is reviewed", "consequence": "the change waits" })).unwrap();
        assert_eq!(note(json!({ "run": run, "hold": "H-2", "advice": "x" })).unwrap_err().0, "not_found");
        assert_eq!(note(json!({ "hold": "H-1", "advice": "x" })).unwrap_err().0, "not_a_run");
        Ok("[hold H-1]".into())
    });
    b.after(0);
    let h = b.hold(0);
    assert_eq!(
        (&h["risk"], &h["advice"], &h["consequence"]),
        (
            &json!(RISK),
            &json!("merge: it is reviewed"),
            &json!("the change waits")
        )
    );
}

#[test]
fn a_round_is_told_what_is_still_held() {
    let b = Bot1::round();
    one_held(&b);
    b.then(|s| {
        let told = s.whole.told.clone().unwrap();
        assert!(
            told.contains("Still held") && told.contains(MERGE),
            "{told}"
        );
        // Tried all the same: the same hold.
        assert!(s.refused(MERGE).contains("H-1"));
        Ok("[hold H-77] and more".into())
    });
    b.after(86400);
    assert_eq!(
        (b.sessions(), b.count()),
        (2, 1),
        "a name that is none falls back to its own hold"
    );
}

#[test]
fn a_bot_in_contract_1_knows_only_what_ice_held() {
    let b = Bot1::new(|s| s["contract"] = json!(1));
    b.due();
    b.then(|s| {
        assert!(s.whole.told.is_none());
        Ok("[hold] Which room?".into())
    });
    b.after(0);
    assert_eq!(b.count(), 0);
    b.then(|s| {
        s.refused(MERGE);
        Ok("[hold H-1]".into())
    });
    b.after(86400);
    assert_eq!(b.state(0), "open");
}

#[test]
fn the_queue_asks_whether_a_task_may_go_on() {
    let b = Bot1::queue();
    b.then(|s| {
        let now = s.engine.host.now_ms();
        for _ in 0..2 {
            let id = s
                .engine
                .with(&s.whole.run.bot, |l| {
                    hold::limit(&s.engine, l, &s.whole.run, "It runs for a day.", now)
                })
                .unwrap();
            assert_eq!(id, "H-1");
        }
        Ok("through at last".into())
    });
    b.event("a");
    b.after(0);
    // It came to its end by itself: nobody has to decide any more.
    assert_eq!(
        (&b.hold(0)["kind"], b.state(0)),
        (&json!("limit"), "withdrawn".into())
    );
    assert_eq!(b.n.get(&b.id)["pending"], 0);
}

#[test]
fn a_deleted_bot_leaves_its_holds_in_the_ledger_as_withdrawn() {
    let b = Bot1::round();
    one_held(&b);
    b.n.call("delete", json!({ "id": b.id, "confirm": true }));
    assert_eq!(ledger_of(&b.n, "hold")[0]["action"], "withdrawn");
}

#[test]
fn what_the_ledger_lost_is_written_again_and_the_key_stays() {
    let mut b = Bot1::round();
    one_held(&b);
    let digest = b.hold(0)["digest"].clone();
    std::fs::remove_dir_all(ledger::beside(&b.n.dir, "ledger")).unwrap();
    b.killed();
    assert_eq!(
        ledger_of(&b.n, "hold")[0]["op"],
        json!(format!("{}/hold/H-1/1", b.id))
    );
    let key = b.n.dir.join("hold.key");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(key.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(key.is_file());
    let cwd = crate::run::canonical(&b.n.dir)
        .unwrap()
        .display()
        .to_string();
    let now =
        b.n.e()
            .hold_key
            .digest("Bash", &cwd, &json!({ "command": MERGE }));
    assert_eq!(digest, json!(now));
}

#[test]
fn a_grant_does_not_travel_to_another_node() {
    let (a, there) = (Bot1::round(), node());
    one_held(&a);
    a.answer(0, "allow_once");
    let id = json!(a.id);
    assert_eq!(
        a.n.refused("leave", json!({ "id": id, "to": "b" })),
        "unsupported"
    );
    a.n.call(
        "leave",
        json!({ "id": id, "to": "b", "features": ["holds"] }),
    );
    let pack = a.n.call("files", json!({ "id": id }));
    let mut hand = a.n.call("handover", json!({ "id": id }));
    hand["id"] = id.clone();
    there.call(
        "receive",
        json!({ "id": id, "spec": pack["spec"], "files": pack["files"] }),
    );
    there.call("accept", hand);
    let h = there.call("hold.list", json!({ "state": "all" }))["holds"][0].clone();
    assert_eq!((&h["state"], &h["id"]), (&json!("stale"), &json!("H-1")));
    assert_ne!(h["digest"], a.hold(0)["digest"]);
}

#[test]
fn one_answer_wakes_the_task_though_another_question_is_open() {
    let b = Bot1::queue();
    b.then(|s| {
        s.refused(MERGE);
        s.refused("gh pr merge 13");
        Ok("[hold H-1]".into())
    });
    b.event("a");
    b.after(0);
    assert_eq!(b.n.get(&b.id)["queue"]["held"], 1);
    b.then(|s| {
        let told = s.whole.told.clone().unwrap();
        assert!(told.contains("exactly this call") && told.contains("H-2: gh pr merge 13"));
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("one of two\n[hold H-2]".into())
    });
    b.answer(0, "allow_once");
    b.after(1);
    b.after(1);
    b.after(600);
    assert_eq!((b.sessions(), b.ran().len()), (2, 1));
    assert_eq!((b.state(0), b.state(1)), ("spent".into(), "open".into()));
    // The last answer: it goes on once more and is through.
    b.then(|s| {
        assert!(s.whole.told.as_ref().unwrap().contains("declined"));
        Ok("done without it".into())
    });
    b.answer(1, "decline");
    b.after(1);
    b.after(600);
    let v = b.n.get(&b.id);
    assert_eq!((b.sessions(), &v["pending"]), (3, &json!(0)));
}

#[test]
fn what_a_task_asks_is_due_when_the_task_is() {
    let b = Bot1::queue();
    b.then(|s| {
        s.refused(MERGE);
        Ok("[hold H-1]".into())
    });
    let event = json!({ "key": "a", "due": "2027-01-31T18:00:00Z" });
    b.n.call("event", json!({ "id": b.id, "event": event }));
    b.after(0);
    assert_eq!(b.hold(0)["due"], 1_801_418_400_000_u64);
}

#[test]
fn a_question_from_before_the_migration_is_answered_after_it_and_done_once() {
    let b = Bot1::new(|s| s["contract"] = json!(1));
    b.due();
    one_held(&b);
    b.n.e()
        .with(&b.id, |l| l.bot.state.tested = vec![1])
        .unwrap();
    *b.n.host.sorter.lock().unwrap() = Some(Arc::new(|_| {
        Ok(migrate::Found {
            text: r#"{"class":"permanent","why":"a duty","evidence":["its prompt"]}"#.into(),
            ..Default::default()
        })
    }));
    b.n.host.of.store(1, Ordering::Relaxed);
    let old = b.request(0, "allow_once");
    for _ in 0..3 {
        b.after(1);
        b.n.e().migrator.rest(Duration::from_secs(10));
    }
    let v = b.n.get(&b.id);
    assert_eq!(
        (&v["version"], v["spec"]["contract"].as_u64()),
        (&json!(2), Some(2))
    );
    let m = b.n.call("migration.get", json!({}));
    assert!(
        m["bots"][0]["open"].to_string().contains("H-1 waits"),
        "{m:#}"
    );
    assert_eq!(
        (b.state(0), b.sessions(), b.ran().len()),
        ("open".into(), 1, 0)
    );
    // A card that still shows the version of before says so.
    assert!(b.n.e().call("hold.answer", &old).is_err());
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.answer(0, "allow_once");
    b.after(1);
    for _ in 0..3 {
        b.after(600);
    }
    assert_eq!(
        (b.ran(), b.state(0)),
        (vec![MERGE.to_string()], "spent".into())
    );
}

/// Did its work once, while an earlier round's call still waits for the user.
fn once_with_a_hold() -> Bot1 {
    let b = Bot1::new(|s| s["life"] = json!({ "kind": "once" }));
    b.due();
    one_held(&b);
    b.then(|_| Ok("did the rest".into()));
    b.due();
    b.after(1);
    b.after(1);
    assert_eq!((b.sessions(), b.state(0)), (2, "open".into()));
    b
}

#[test]
fn a_bot_does_not_end_before_the_answer_was_heard() {
    let b = once_with_a_hold();
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.answer(0, "allow_once");
    for _ in 0..10 {
        b.after(1);
    }
    assert_eq!((b.ran(), b.state(0)), (vec![MERGE.into()], "spent".into()));
    assert_eq!(b.n.get(&b.id)["life"]["ending"], "ended");
}

#[test]
fn retry_gives_an_answer_nobody_heard_another_chance() {
    let b = once_with_a_hold();
    let fails = b.n.get(&b.id)["spec"]["retry"]["attempts"]
        .as_u64()
        .unwrap();
    for _ in 0..fails {
        b.then(|_| Err(AskError::Failed("no network".into())));
    }
    b.answer(0, "allow_once");
    for _ in 0..fails + 3 {
        b.after(3600);
    }
    assert_eq!(b.sessions() as u64, 2 + fails);
    assert_eq!(b.n.get(&b.id)["life"]["ending"], Value::Null);
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.n.call("retry", json!({ "id": b.id }));
    b.after(1);
    assert_eq!(b.ran().len(), 1);
}

#[test]
fn a_session_that_waits_leaves_its_grant_to_the_next_one() {
    let b = Bot1::round();
    one_held(&b);
    b.answer(0, "allow_once");
    b.then(|_| Ok("[wait] the build".into()));
    b.after(1);
    // No round of its own for that: the next one there is.
    b.after(3600);
    assert_eq!((b.sessions(), b.state(0)), (2, "allowed".into()));
    b.then(|_| Ok("somebody else merged it".into()));
    b.due();
    b.after(1);
    assert!(b.told(2).contains(MERGE), "{}", b.told(2));
    assert_eq!(b.state(0), "withdrawn");
}

/// Two things of one task are held, and the first is allowed. Its session does
/// that, and is still at it when this returns; the sender lets it end.
fn at_the_first_of_two(second: impl FnOnce(&Sees) + Send + 'static) -> (Bot1, Sender<()>) {
    let b = Bot1::queue();
    b.then(move |s| {
        s.refused(MERGE);
        second(s);
        Ok("[hold H-1]".into())
    });
    b.event("a");
    b.after(0);
    assert_eq!((b.sessions(), b.count()), (1, 2));
    let (go, may_go) = std::sync::mpsc::channel();
    b.then(move |s| {
        assert!(s.whole.told.as_ref().unwrap().contains("* H-2: "));
        assert_eq!(s.call(MERGE), Verdict::Allow);
        may_go.recv().unwrap();
        Ok("merged 12; the other one still waits for you".into())
    });
    b.answer(0, "allow_once");
    let now = b.n.host.now_ms();
    b.n.e().tick(now);
    b.n.e().tick(now);
    b.n.until(&b.id, |_| b.ran().len() == 1);
    (b, go)
}

/// It is through after `sessions`, and no other one comes.
fn is_done_after(b: &Bot1, sessions: usize) {
    for _ in 0..5 {
        b.after(600);
    }
    let v = b.n.get(&b.id);
    assert_eq!((b.sessions(), &v["pending"]), (sessions, &json!(0)));
}

#[test]
fn a_call_allowed_while_the_session_runs_is_made_by_the_next_one() {
    const OTHER: &str = "gh pr merge 13";
    let (b, go) = at_the_first_of_two(|s| drop(s.refused(OTHER)));
    b.answer(1, "allow_once");
    b.then(|s| {
        assert_eq!(s.call(OTHER), Verdict::Allow);
        Ok("both are merged".into())
    });
    go.send(()).unwrap();
    b.n.settle(&b.id);
    is_done_after(&b, 3);
    assert_eq!(b.ran(), [MERGE, OTHER]);
    assert_eq!(b.state(1), "spent");
}

#[test]
fn a_reply_given_while_the_session_runs_is_told_to_the_next_one() {
    let (b, go) = at_the_first_of_two(|s| {
        let ask = json!({ "questions": [{ "question": "Which room?" }] });
        wonders(&s.engine, &s.whole.run, "w1:p1", &ask);
    });
    let mut r = b.request(1, "reply");
    r["text"] = json!("room 7");
    b.n.call("hold.answer", r);
    b.then(|_| Ok("booked".into()));
    go.send(()).unwrap();
    b.n.settle(&b.id);
    is_done_after(&b, 3);
    assert!(b.told(2).contains("room 7"), "{}", b.told(2));
}

#[test]
fn whether_a_task_may_take_longer_is_no_question_once_it_is_through() {
    let (b, go) = at_the_first_of_two(|s| drop(s.refused("gh pr merge 13")));
    // Its open call is answered and heard; what is left is the queue's question.
    b.n.host.now.fetch_add(90_000_000, Ordering::Relaxed);
    b.n.e().tick(b.n.host.now_ms());
    b.n.until(&b.id, |_| b.count() == 3);
    assert_eq!(b.hold(2)["kind"], "limit");
    let mut r = b.request(2, "reply");
    r["text"] = json!("take your time");
    b.n.call("hold.answer", r);
    b.answer(1, "decline");
    b.n.e()
        .with(&b.id, |l| l.holds.holds[1].goes = Default::default())
        .unwrap();
    go.send(()).unwrap();
    b.n.settle(&b.id);
    is_done_after(&b, 2);
}

/// Its session gets the grant and waits for something first.
fn once_that_waits(end: &'static str) -> Bot1 {
    let b = once_with_a_hold();
    b.answer(0, "allow_once");
    b.then(move |_| Ok(end.into()));
    b.after(1);
    assert_eq!((b.sessions(), b.state(0)), (3, "allowed".into()));
    b
}

fn merges_and_ends(b: &Bot1) {
    b.then(|s| {
        assert_eq!(s.call(MERGE), Verdict::Allow);
        Ok("merged".into())
    });
    b.after(600);
    for _ in 0..5 {
        b.after(1);
    }
    assert_eq!((b.sessions(), b.ran().len()), (4, 1));
    assert_eq!(b.n.get(&b.id)["life"]["ending"], "ended");
}

#[test]
fn a_bot_without_another_round_goes_on_after_a_wait_by_itself() {
    // A time that is past is none.
    let b = once_that_waits("[wait] the build; until 2020-01-01T00:00:00Z");
    b.after(590);
    assert_eq!(b.sessions(), 3);
    merges_and_ends(&b);
}

#[test]
fn a_bot_without_another_round_waits_until_the_time_it_named() {
    // Two hours and a bit after the clock's start.
    let b = once_that_waits("[wait] the build; until 2027-01-15T10:00:00Z");
    b.after(7000);
    assert_eq!(b.sessions(), 3);
    merges_and_ends(&b);
}

#[test]
fn a_bot_that_waits_so_goes_on_after_a_pause_and_a_restart() {
    let mut b = once_that_waits("[wait] the build");
    b.n.e()
        .with(&b.id, |l| l.bot.state.tested.push(l.bot.meta.version))
        .unwrap();
    b.n.call("pause", json!({ "id": b.id }));
    b.after(3600);
    assert_eq!(b.sessions(), 3);
    b.n.call("start", json!({ "id": b.id }));
    b.killed();
    merges_and_ends(&b);
}
