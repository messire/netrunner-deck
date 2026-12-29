//! Bots of before and the number 1, with the clock and the programs of `engine_tests`.

use super::life_tests::{home, node_at, snapshots, stop_snapshots, Home};
use super::*;
use crate::migrate::{Called, Found, Other, Others, Unread};

const TASK: &str = "mcp__claude_ai_ClickUp__clickup_get_task";

/// What Claude says, after a look at `id` in ClickUp.
fn found(id: &str, says: Value) -> Result<Found, AskError> {
    Ok(Found {
        text: format!("I looked.\n{says}"),
        calls: vec![Called {
            tool: TASK.into(),
            input: json!({ "task_id": id }).to_string(),
            result: "{}".into(),
            ok: true,
        }],
    })
}

fn standing() -> Result<Found, AskError> {
    found(
        "",
        json!({ "class": "permanent", "purpose": "reviews", "why": "there is always a next one", "evidence": ["its prompt"] }),
    )
}

fn over(change: impl FnOnce(&mut Value)) -> Value {
    let mut v = json!({ "class": "finished", "why": "the task is closed", "evidence": ["the task itself"], "source": "clickup", "id": "ACME-40",
        "condition": "done", "state": "done", "version": "r7", "proof": { "task": "https://example.invalid/40" }, "children_open": 0, "undelivered": 0 });
    change(&mut v);
    v
}

/// By words of the bot's own text; everything else is a standing duty.
fn sorts(n: &Node) {
    *n.host.sorter.lock().unwrap() = Some(Arc::new(|look| {
        assert!(look
            .tools
            .iter()
            .all(|t| !t.contains("create") && !t.contains("update") && !t.contains("send")));
        let of = |w: &str| look.prompt.contains(w);
        if of("ACME-40") {
            found("ACME-40", over(|_| ()))
        } else if of("ACME-12") {
            found(
                "ACME-12",
                over(|v| {
                    (v["class"], v["id"], v["state"]) =
                        (json!("waiting"), json!("ACME-12"), json!("open"))
                }),
            )
        } else if of("riddle") {
            Ok(Found {
                text: "Hm.".into(),
                ..Default::default()
            })
        } else {
            standing()
        }
    }));
}

impl Node {
    /// `s` seconds later: the bots and the migration come to rest.
    fn pass(&self, s: u64) {
        self.host.now.fetch_add(s * 1000, Ordering::Relaxed);
        self.e().tick(self.host.now_ms());
        let ids: Vec<String> = self.e().lock().keys().cloned().collect();
        ids.iter().for_each(|id| self.settle(id));
        self.e().migrator.rest(Duration::from_secs(20));
        ids.iter().for_each(|id| self.settle(id));
    }
    fn migrates(&self) {
        self.host.of.store(1, Ordering::Relaxed);
    }
    /// Until the number is through, at most so many seconds.
    fn through(&self, at_most: u64) {
        for _ in 0..at_most {
            if self.call("migration.get", json!({}))["version"] == 1 {
                return;
            }
            self.pass(1);
        }
        panic!("never through: {:#}", self.call("migration.get", json!({})));
    }
    fn moved(&self, id: &str) -> Value {
        let all = self.call("migration.get", json!({}));
        let all = all["bots"].as_array().unwrap();
        all.iter()
            .find(|b| b["id"] == id)
            .cloned()
            .unwrap_or_default()
    }
    /// A bot of before that is a whole Claude Code, approved and at work.
    fn claude(&self, name: &str, prompt: &str) -> String {
        self.claude_in(name, name, prompt)
    }
    fn claude_in(&self, folder: &str, name: &str, prompt: &str) -> String {
        let folder = self.dir.parent().unwrap().join(format!("w-{folder}"));
        std::fs::create_dir_all(&folder).unwrap();
        let mut s = whole(&folder);
        (s["name"], s["work"]["agent"]["prompt"]) = (json!(name), json!(prompt));
        let id = self.made(s);
        self.call("approve", json!({ "id": id, "version": 1 }));
        self.settle(&id);
        self.call("start", json!({ "id": id }));
        id
    }
    fn program(&self, name: &str, change: impl FnOnce(&mut Value)) -> String {
        let mut s = spec();
        s["name"] = json!(name);
        change(&mut s);
        let id = self.started(s);
        self.host.now.fetch_add(1000, Ordering::Relaxed);
        id
    }
    /// Does ICE take this version for one of before?
    fn old(&self, id: &str, version: u32) -> bool {
        self.e().read(id, |b| b.as_before(version)).unwrap()
    }
    fn told(&self) -> Vec<Value> {
        ledger_of(self, "migration")
    }
    fn copies(&self) -> usize {
        let v = self.call("backup.list", json!({}));
        let all = v["copies"].as_array().or(v["backups"].as_array());
        all.unwrap()
            .iter()
            .filter(|c| c["why"] == "migration")
            .count()
    }
}

fn runs_of(n: &Node, id: &str) -> u64 {
    let v = n.call("history", json!({ "id": id }));
    let runs = v["runs"].as_array().unwrap();
    runs.iter().map(|r| r["times"].as_u64().unwrap()).sum()
}

struct Fleet {
    n: Home,
    reviews: String,
    waits: String,
    boss: String,
    paused: String,
    asks: String,
    riddle: String,
    one: String,
    same: String,
    partial: String,
    broken: String,
}

/// Ten bots, as one node has them, before anything of it moves.
fn fleet() -> Fleet {
    let mut n = home();
    sorts(&n);
    *n.host.others.lock().unwrap() = Others {
        seen: vec![Other {
            kind: "loop".into(),
            name: "standup".into(),
            advice: "make a bot of it".into(),
        }],
        unreadable: vec![Unread {
            what: "crontab".into(),
            why: "not here".into(),
        }],
    };
    let reviews = n.claude("Reviews", "/review");
    let waits = n.claude("Rollout", "Look whether ACME-12 is done and answer there.");
    let boss = n.program("Boss", |s| {
        s["about"] = json!("Leads the work on ACME-40.");
        s["permissions"]["actions"][0]["target"] = json!("acme/boss");
    });
    let paused = n.claude("Resting", "Sweep.");
    n.call("pause", json!({ "id": paused }));
    let asks = n.made(whole(&n.dir));
    let riddle = n.claude("Riddle", "A riddle.");
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |s| s["about"] = json!("the same once more"));
    let partial = n.program("Watch and tell", |s| {
        s["work"]["agent"]["prompt"] = json!("Review it, and tell the others.");
    });
    let broken = n.program("Broken", |s| {
        s["permissions"]["actions"][0]["target"] = json!("acme/broken");
    });
    n.pass(60);
    std::fs::write(n.dir.join(&broken).join("bot.json"), "{").unwrap();
    n.n.restart();
    Fleet {
        n,
        reviews,
        waits,
        boss,
        paused,
        asks,
        riddle,
        one,
        same,
        partial,
        broken,
    }
}

#[test]
fn a_node_of_ten_goes_on_with_nobody_doing_anything() {
    let f = fleet();
    let n = &f.n;
    assert_eq!(
        n.call("list", json!({}))["migration"],
        Value::Null,
        "0: nothing is migrated"
    );
    n.pass(1);
    assert!(n.told().is_empty() && n.copies() == 0);
    n.e().with(&f.same, |l| {
        for (key, stage) in [("new", Stage::New), ("cut", Stage::Acting)] {
            let e = json!({ "key": key, "target": "acme/app", "author": null, "at_ms": T0, "stage": stage, "due_ms": n.host.now_ms() + 60_000 });
            l.bot.state.events.push(serde_json::from_value(e).unwrap());
        }
        l.bot.note_done("old");
        l.bot.state.next_ms = Some(u64::MAX);
    }).unwrap();
    // Where each has read to: the migration moves none of it.
    let going = [
        &f.reviews, &f.waits, &f.paused, &f.riddle, &f.one, &f.partial,
    ];
    for (i, id) in going.iter().enumerate() {
        n.e()
            .with(id, |l| l.bot.state.cursor = json!({ "at": i }))
            .unwrap();
    }
    let before = n.get(&f.reviews);
    let prompts = n.asked();
    let acts = n.ran("act");
    n.migrates();
    n.pass(1);
    // Two clients look while it goes on; the one server does it once.
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| (0..50).for_each(|_| drop(n.call("migration.get", json!({})))));
        }
    });
    // The riddle gets three tries.
    n.through(1000);
    n.pass(400);
    let all = n.call("migration.get", json!({}));
    assert_eq!((&all["state"], &all["of"]), (&json!(""), &json!(1)));
    assert_eq!(all["bots"].as_array().unwrap().len(), 9);
    let is = |id: &str, class: &str, step: &str| {
        let b = n.moved(id);
        assert_eq!(
            (&b["class"], &b["step"]),
            (&json!(class), &json!(step)),
            "{b:#}"
        );
        assert!(!b["reason"].as_str().unwrap().is_empty());
        b
    };
    for (i, id) in going.iter().enumerate() {
        let cursor = n.e().read(id, |b| b.state.cursor.clone()).unwrap();
        assert_eq!(cursor, json!({ "at": i }), "{id}");
    }
    // Whole Claude Codes: the same rights, no new question, they run on.
    let b = is(&f.reviews, "permanent", "done");
    assert_eq!(
        (&b["before"]["version"], &b["after"]["version"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(
        b["after"]["life"],
        json!({ "kind": "persistent", "end": "stop" })
    );
    let now = n.get(&f.reviews);
    for same in ["state", "desired", "attention", "asks"] {
        assert_eq!(before[same], now[same], "{same}");
    }
    for same in ["permissions", "secrets", "work", "limits", "trigger"] {
        assert!(!before["spec"][same].is_null());
        assert_eq!(before["spec"][same], now["spec"][same], "{same}");
    }
    let runs = runs_of(n, &f.reviews);
    n.pass(60);
    assert!(runs_of(n, &f.reviews) > runs && n.asked() > prompts);
    let b = is(&f.waits, "waiting", "done");
    assert_eq!(
        b["after"]["life"],
        json!({ "kind": "until", "source": "clickup", "id": "ACME-12", "condition": "ACME-12 is done", "end": "archive" })
    );
    // The one the user paused is up to date, and paused.
    is(&f.paused, "permanent", "done");
    assert_eq!(n.get(&f.paused)["desired"], "paused");
    is(&f.asks, "waiting", "kept");
    is(&f.riddle, "unclear", "kept");
    assert_eq!(
        (&n.get(&f.riddle)["version"], &n.get(&f.riddle)["desired"]),
        (&json!(1), &json!("active"))
    );
    // The temporary one: its source said so twice.
    is(&f.boss, "finished", "done");
    assert_eq!(n.get(&f.boss)["life"]["ended"]["outcome"], "succeeded");
    // The same twice: the elder one has the events, each once.
    let b = is(&f.same, "duplicate", "done");
    assert!(b["open"].to_string().contains("event cut"), "{b:#}");
    assert_eq!(n.get(&f.same)["life"]["ended"]["outcome"], "replaced");
    let s = n.e().read(&f.one, |b| b.state.clone()).unwrap();
    assert!(
        s.done.contains(&"old".to_string()) && s.done.contains(&"new".to_string()),
        "{s:?}"
    );
    // `cut` may be there already: it was looked up, not sent again.
    assert!(s.done.contains(&"cut".to_string()), "{s:?}");
    assert_eq!((n.ran("act") - acts, n.ran("verify")), (1, 1));
    // Partly the same: both stay.
    for id in [&f.one, &f.partial] {
        assert_eq!(n.moved(id)["class"], "overlap");
        assert_eq!(
            (&n.get(id)["desired"], &n.get(id)["version"]),
            (&json!("active"), &json!(2))
        );
    }
    // What could not be read is named, and lies where it was.
    let unread = all["unreadable"].to_string();
    assert!(
        unread.contains(&f.broken) && unread.contains("crontab"),
        "{unread}"
    );
    assert!(n.dir.join(&f.broken).join("bot.json").is_file());
    assert_eq!(all["others"][0]["name"], "standup");
    assert_eq!(n.copies(), 1);
    // The second time does nothing.
    let (told, v) = (n.told().len(), n.call("migration.get", json!({})));
    n.pass(1);
    n.pass(700);
    assert_eq!((n.told().len(), n.copies()), (told, 1));
    assert_eq!(n.call("migration.get", json!({})), v);
}

#[test]
fn a_crash_after_any_write_loses_no_bot_and_moves_none_twice() {
    let n = home();
    sorts(&n);
    let whole = n.claude("Reviews", "/review");
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |_| ());
    n.pass(60);
    n.e()
        .with(&same, |l| {
            let e = json!({ "key": "k", "target": "acme/app", "author": null, "at_ms": T0, "stage": "new" });
            l.bot.state.events.push(serde_json::from_value(e).unwrap());
            l.bot.state.next_ms = Some(u64::MAX);
        })
        .unwrap();
    n.migrates();
    let (snaps, count) = snapshots(&n.at.0);
    n.through(20);
    n.pass(1);
    stop_snapshots(&n.at.0);
    let all = count.load(Ordering::Relaxed);
    assert!(all >= 20, "{all}");
    let mut steps = std::collections::BTreeSet::new();
    for k in 0..all {
        let host = Arc::new(Fake::default());
        host.now.store(n.host.now_ms() + 1000, Ordering::Relaxed);
        let m = node_at(&snaps.0.join(k.to_string()), host);
        sorts(&m);
        m.migrates();
        steps.insert(m.call("migration.get", json!({}))["state"].to_string());
        let acts = m.ran("act");
        m.pass(0);
        m.through(200);
        m.pass(60);
        m.pass(60);
        for id in [&whole, &one] {
            let v = m.get(id);
            assert_eq!(
                (&v["version"], &v["state"]),
                (&json!(2), &json!("active")),
                "write {k}: {v}"
            );
            assert_eq!(v["versions"].as_array().unwrap().len(), 2, "write {k}");
            assert!(m.old(id, 2), "write {k}");
        }
        assert_eq!(m.ends(&same)["outcome"], "replaced", "write {k}");
        let s = m.e().read(&one, |b| b.state.clone()).unwrap();
        assert!(
            s.done.contains(&"k".to_string()) && s.events.is_empty(),
            "write {k}: {s:?}"
        );
        assert!(m.ran("act") - acts <= 1, "write {k}");
        let mut ops: Vec<String> = m.told().iter().map(|r| r["op"].to_string()).collect();
        let len = ops.len();
        ops.sort();
        ops.dedup();
        assert_eq!((ops.len(), len), (4, 4), "write {k}: {ops:?}");
        assert_eq!(m.copies(), 1, "write {k}");
    }
    assert!(steps.len() >= 4, "{steps:?}");
}

#[test]
fn undo_gives_each_one_back() {
    let n = home();
    sorts(&n);
    let whole = n.claude("Reviews", "/review");
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |_| ());
    n.pass(60);
    assert_eq!(
        n.refused("migration.undo", json!({ "id": whole })),
        "not_found"
    );
    n.migrates();
    n.through(20);
    n.pass(5);
    n.ends(&same);
    // Paused since, by the user: that is not taken back.
    n.call("pause", json!({ "id": whole }));
    let v = n.call("migration.undo", json!({ "id": whole }));
    assert_eq!(
        (&v["version"], &v["desired"]),
        (&json!(1), &json!("paused"))
    );
    assert_eq!(
        n.refused("migration.undo", json!({ "id": whole })),
        "already_undone"
    );
    n.e().with(&one, |l| l.bot.note_done("since")).unwrap();
    let v = n.call("migration.undo", json!({ "id": same }));
    assert_eq!((&v["version"], &v["state"]), (&json!(1), &json!("active")));
    assert!(n
        .e()
        .read(&same, |b| b.state.done.contains(&"since".to_string()))
        .unwrap());
    let runs = runs_of(&n, &same);
    n.pass(1);
    n.pass(700);
    assert!(runs_of(&n, &same) > runs);
    for id in [&whole, &same] {
        assert_eq!(
            (&n.moved(id)["step"], &n.get(id)["version"]),
            (&json!("undone"), &json!(1))
        );
    }
    assert_eq!(n.get(&one)["version"], 2);
}

#[test]
fn an_older_server_gets_what_it_can_read_and_the_next_one_has_it_back() {
    let mut n = home();
    sorts(&n);
    let whole = n.claude("Reviews", "/review");
    n.migrates();
    n.through(20);
    let mut s = spec();
    (s["contract"], s["life"]) = (json!(2), json!({ "kind": "persistent", "end": "stop" }));
    s["name"] = json!("Born new");
    let born = n.started(s);
    let v = n.call("update.back", json!({}));
    assert_eq!(
        (&v["went_back"], &v["stopped"]),
        (&json!(["Reviews"]), &json!(["Born new"]))
    );
    assert_eq!(
        (&n.get(&whole)["version"], &n.get(&whole)["desired"]),
        (&json!(1), &json!("active"))
    );
    assert_eq!(n.get(&born)["desired"], "stopped");
    n.pass(1);
    assert_eq!(n.get(&whole)["version"], 1, "it rests until it is replaced");
    n.n.restart();
    n.pass(1);
    n.pass(1);
    assert_eq!(
        (&n.get(&whole)["version"], &n.get(&whole)["desired"]),
        (&json!(2), &json!("active"))
    );
    assert_eq!(n.get(&born)["desired"], "active");
    assert_eq!(n.moved(&whole)["step"], "done");
    assert_eq!(n.moved(&born), Value::Null);
}

/// v0.25.0 has bots, but knows no whole Claude Code: such a bot is broken there, though it is of contract 1.
#[test]
fn who_stands_still_on_an_older_server_is_named_before_and_after() {
    let mut n = home();
    sorts(&n);
    n.claude("Reviews", "/review");
    n.program("Watch", |_| ());
    let late = n.claude("Late", "/late");
    n.migrates();
    n.through(20);
    // Taken back by the user, it stays in contract 1.
    n.call("migration.undo", json!({ "id": late }));
    assert_eq!(n.get(&late)["spec"]["contract"], 1);
    let none = json!([]);
    for (to, stopped) in [
        (json!({ "version": "0.25.0" }), json!(["Late", "Reviews"])),
        (json!({ "version": "0.26.0-preview.9" }), none.clone()),
        (json!({}), none.clone()),
        (json!({ "version": "0.25.0", "bot_contract": 2 }), none),
    ] {
        let build = serde_json::from_value(to.clone()).unwrap();
        let mut v = n.e().stand_still(&build);
        v.sort();
        assert_eq!(json!(v), stopped, "{to}");
    }
    let v = n.call("update.back", json!({ "version": "0.25.0" }));
    let mut stopped: Vec<_> = v["stopped"].as_array().unwrap().iter().collect();
    stopped.sort_by_key(|v| v.as_str());
    assert_eq!(
        (stopped, &v["went_back"]),
        (vec![&json!("Late"), &json!("Reviews")], &json!(["Watch"]))
    );
    n.n.restart();
    n.pass(1);
    n.pass(1);
    assert_eq!(n.get(&late)["desired"], "active");
    assert_eq!(n.get(&late)["spec"]["contract"], 1);
}

#[test]
fn the_same_bot_on_another_node_ends_here_only_when_that_one_answers() {
    let (far, n) = (home(), home());
    sorts(&far);
    sorts(&n);
    let elder = far.program("Watch", |_| ());
    n.host.now.fetch_add(10_000, Ordering::Relaxed);
    let id = n.program("Watch", |_| ());
    let mine = n.claude("Reviews", "/review");
    far.pass(60);
    n.pass(60);
    let owes = |f: &Home, id: &str| {
        let (b, s) = (
            f.get(id),
            f.e().read(id, |b| b.state.cursor.clone()).unwrap(),
        );
        let same = ["permissions", "secrets", "work", "limits", "trigger"];
        json!([s, b["desired"], same.map(|k| b["spec"][k].clone())])
    };
    for (f, id) in [(&far, &elder), (&n, &mine)] {
        f.e()
            .with(id, |l| l.bot.state.cursor = json!({ "of": id }))
            .unwrap();
    }
    let had = (owes(&far, &elder), owes(&n, &mine));
    let wrote = (far.ran("act"), n.ran("act"));
    *n.host.peer.lock().unwrap() = Some(far.e().clone());
    n.migrates();
    n.through(20);
    n.pass(700);
    assert_eq!(
        n.get(&id)["state"],
        "active",
        "it does not answer: both go on"
    );
    n.host.peer_answers.store(true, Ordering::Relaxed);
    far.call("pause", json!({ "id": elder }));
    n.pass(700);
    assert_eq!(n.get(&id)["state"], "active", "the other one stands still");
    far.call("start", json!({ "id": elder }));
    far.pass(60);
    n.pass(700);
    n.ends(&id);
    let b = n.moved(&id);
    assert_eq!(
        (&b["class"], &b["undo"]),
        (&json!("duplicate"), &json!(true)),
        "{b:#}"
    );
    assert_eq!(n.get(&id)["life"]["ended"]["outcome"], "replaced");
    assert_eq!(n.get(&mine)["state"], "active");
    // What goes on owes what it owed, and nothing was written on the way.
    assert_eq!((owes(&far, &elder), owes(&n, &mine)), had);
    assert_eq!((far.ran("act"), n.ran("act")), wrote);
    n.call("migration.undo", json!({ "id": id }));
    n.pass(700);
    assert_eq!(n.get(&id)["state"], "active");
    n.host.peer.lock().unwrap().take();
}

#[test]
fn what_claude_says_is_applied_only_where_it_is_proven() {
    let says = |v: Value, called: Called, spec: Value| {
        let spec = Spec::parse(spec).unwrap();
        let found = Found {
            text: v.to_string(),
            calls: vec![called],
        };
        migrate::judged(&spec, &found)
    };
    let call = || Called {
        tool: TASK.into(),
        input: r#"{"task_id":"ACME-40"}"#.into(),
        result: String::new(),
        ok: true,
    };
    let mut bot = spec();
    bot["about"] = json!("Leads ACME-40.");
    assert_eq!(
        says(over(|_| ()), call(), bot.clone()),
        ("finished".into(), true, true)
    );
    let unclear = ("unclear".to_string(), false, false);
    let mut failed = call();
    failed.ok = false;
    assert_eq!(
        says(over(|_| ()), failed, bot.clone()),
        unclear,
        "no access"
    );
    let mut other = call();
    other.input = r#"{"task_id":"ACME-41"}"#.into();
    assert_eq!(
        says(over(|_| ()), other, bot.clone()),
        unclear,
        "another thing"
    );
    let mut writes = call();
    writes.tool = "Bash".into();
    assert_eq!(
        says(over(|_| ()), writes, bot.clone()),
        unclear,
        "no such tool"
    );
    assert_eq!(
        says(over(|_| ()), call(), spec()),
        unclear,
        "the bot never named it"
    );
    for (what, change) in [
        ("work below it", ("children_open", json!(1))),
        ("nothing said of that", ("undelivered", Value::Null)),
        ("no proof", ("proof", json!({}))),
        ("open", ("state", json!("open"))),
        ("no evidence", ("evidence", json!([]))),
        ("a class of its own", ("class", json!("duplicate"))),
    ] {
        let v = over(|v| v[change.0] = change.1);
        assert_eq!(says(v, call(), bot.clone()), unclear, "{what}");
    }
}

#[test]
fn claude_away_or_no_copy_changes_nothing_and_is_tried_again() {
    let n = home();
    let id = n.claude("Reviews", "/review");
    *n.host.sorter.lock().unwrap() = Some(Arc::new(|_| {
        Err(AskError::Later {
            reason: "the limit".into(),
            until_ms: None,
        })
    }));
    let copies = ledger::beside(&n.dir, "backup");
    let _ = std::fs::remove_dir_all(&copies);
    std::fs::write(&copies, "in the way").unwrap();
    n.migrates();
    n.pass(1);
    n.pass(1);
    let v = n.call("migration.get", json!({}));
    assert_eq!((&v["state"], &v["bots"]), (&json!("backup"), &json!([])));
    assert!(v["unreadable"].to_string().contains("copy"));
    std::fs::remove_file(&copies).unwrap();
    n.pass(601);
    for _ in 0..5 {
        n.pass(61);
    }
    let b = n.moved(&id);
    assert_eq!(b["step"], "sort");
    assert!(b["reason"].as_str().unwrap().contains("the limit"));
    assert_eq!(
        (&n.get(&id)["version"], &n.get(&id)["state"]),
        (&json!(1), &json!("active"))
    );
    sorts(&n);
    n.pass(61);
    n.through(5);
    assert_eq!(n.get(&id)["version"], 2);
}

#[test]
fn a_duplicate_stays_while_the_elder_does_not_work_and_a_paused_one_ends_nothing() {
    let n = home();
    sorts(&n);
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |_| ());
    n.prints("check", vec![], End::Exit(1));
    n.pass(60);
    n.migrates();
    for _ in 0..70 {
        n.pass(60);
        assert_eq!(n.get(&same)["life"]["ending"], Value::Null);
    }
    // An hour without a good round: both stay, each up to date.
    for id in [&one, &same] {
        assert_eq!(n.get(id)["spec"]["contract"], 2, "{:#}", n.moved(id));
    }
    assert_eq!(n.moved(&same)["class"], "overlap");

    let n = home();
    sorts(&n);
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |_| ());
    n.pass(60);
    n.call("pause", json!({ "id": one }));
    n.migrates();
    n.through(20);
    n.pass(60);
    assert_eq!(
        (&n.get(&one)["desired"], &n.get(&same)["state"]),
        (&json!("paused"), &json!("active"))
    );
    assert_eq!(n.moved(&same)["class"], "overlap");
}

#[test]
fn a_bot_that_waits_for_the_users_yes_is_taken_after_it_and_a_late_one_too() {
    let n = home();
    sorts(&n);
    let asks = n.made(whole(&n.dir));
    n.migrates();
    n.through(5);
    assert_eq!(n.moved(&asks)["step"], "kept");
    n.call("approve", json!({ "id": asks, "version": 1 }));
    n.settle(&asks);
    let late = n.claude("Late", "/review");
    n.pass(1);
    n.pass(700);
    for id in [&asks, &late] {
        assert_eq!(
            (&n.moved(id)["step"], &n.get(id)["version"]),
            (&json!("done"), &json!(2))
        );
    }
    assert_eq!(n.get(&asks)["desired"], "stopped", "nobody started it");
    assert_eq!(n.copies(), 2, "one before each time something was taken in");
}

/// The user has just allowed a change: its trial is still to come. The
/// migration must not put the old words over it.
#[test]
fn a_change_that_waits_for_its_trial_is_not_written_over() {
    let n = home();
    sorts(&n);
    let id = n.claude("Reviews", "/review");
    let mut work = n.get(&id)["spec"]["work"].clone();
    work["agent"]["prompt"] = json!("/review --all");
    let revision = n.get(&id)["revision"].clone();
    n.call(
        "update",
        json!({ "id": id, "revision": revision, "set": { "work": work } }),
    );
    n.e().lock().get_mut(&id).unwrap().bot.state.asks.clear();
    n.migrates();
    n.through(5);
    assert_eq!(n.moved(&id)["step"], "kept");
    assert_eq!(
        (&n.get(&id)["version"], &n.get(&id)["last_version"]),
        (&json!(1), &json!(2))
    );
    n.call("trial", json!({ "id": id, "version": 2 }));
    n.settle(&id);
    if n.get(&id)["version"] == 1 {
        let revision = n.get(&id)["revision"].clone();
        n.call(
            "use",
            json!({ "id": id, "version": 2, "revision": revision }),
        );
    }
    n.pass(1);
    n.pass(700);
    assert_eq!(n.moved(&id)["step"], "done");
    let is = n.get(&id);
    assert_eq!(
        (&is["version"], &is["desired"]),
        (&json!(3), &json!("active"))
    );
    assert_eq!(is["spec"]["work"]["agent"]["prompt"], "/review --all");
}

#[test]
fn a_node_without_bots_is_through_at_once_and_tells_nothing() {
    let n = home();
    n.host.others.lock().unwrap().unreadable.push(Unread {
        what: "timers".into(),
        why: "not looked at".into(),
    });
    n.migrates();
    n.through(3);
    assert_eq!(n.call("list", json!({}))["migration"], Value::Null);
    assert_eq!((n.told().len(), n.copies()), (0, 0));
}

fn soon(what: &str, mut is: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if is() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never: {what}");
}

/// A round of `slow` runs as the migration comes to it, and Claude takes long
/// over the bot after it (`Other`): meanwhile `slow` goes on. Then its rounds
/// nearly touch, and it still gets its turn.
fn goes_on_while_another_is_sorted(n: &Node, slow: &str) {
    n.claude("Other", "something else");
    let (runs, long) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(true)));
    let (sorting, sorted) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (r, l) = (runs.clone(), long.clone());
    *n.host.session.lock().unwrap() = Some(Arc::new(move |whole, stop| {
        if whole.prompt.contains("something else") {
            return Ok("fine".into());
        }
        r.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
        while l.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok("fine".into())
    }));
    let (at, go) = (sorting.clone(), sorted.clone());
    *n.host.sorter.lock().unwrap() = Some(Arc::new(move |look| {
        if look.prompt.contains("something else") {
            at.store(true, Ordering::Relaxed);
            soon("the end of the test", || go.load(Ordering::Relaxed));
        }
        standing()
    }));
    let due = |id: &str| {
        let now = n.host.now_ms();
        n.e().with(id, |l| l.bot.state.next_ms = Some(now)).unwrap();
        n.e().tick(now);
    };
    // Not at a time it has had a round for.
    n.host.now.fetch_add(60_000, Ordering::Relaxed);
    n.migrates();
    due(slow);
    soon("a round", || runs.load(Ordering::Relaxed) == 1);
    soon("the look at the other one", || {
        n.host.now.fetch_add(1000, Ordering::Relaxed);
        n.e().tick(n.host.now_ms());
        sorting.load(Ordering::Relaxed)
    });
    assert_eq!(n.get(slow)["version"], 1);
    long.store(false, Ordering::Relaxed);
    n.settle(slow);
    due(slow);
    soon("its next round, while the other one is sorted", || {
        runs.load(Ordering::Relaxed) == 2
    });
    sorted.store(true, Ordering::Relaxed);
    soon("its turn", || {
        let over = !n.get(slow)["life"]["ended"].is_null() || n.get(slow)["version"] == 2;
        if !over {
            due(slow);
        }
        over
    });
    soon("nobody is held", || {
        n.e().lock().values().all(|l| !l.held_back)
    });
}

#[test]
fn no_bot_stands_still_while_another_one_is_sorted() {
    let n = home();
    let slow = n.claude("Slow", "/review");
    goes_on_while_another_is_sorted(&n, &slow);
}

#[test]
fn a_duplicate_does_not_stand_still_while_another_one_is_sorted() {
    let n = home();
    let one = n.claude_in("both", "Slow", "/review");
    n.pass(1);
    let same = n.claude_in("both", "Slow again", "/review");
    n.pass(60);
    // Only the younger one is at work as the migration comes.
    n.e()
        .with(&one, |l| l.bot.state.next_ms = Some(u64::MAX))
        .unwrap();
    goes_on_while_another_is_sorted(&n, &same);
    assert_eq!(n.moved(&same)["class"], "duplicate");
}

#[test]
fn one_back_from_an_older_server_does_not_stand_still_either() {
    let mut n = home();
    sorts(&n);
    let slow = n.claude("Slow", "/review");
    n.migrates();
    n.through(20);
    n.call("update.back", json!({}));
    n.n.restart();
    goes_on_while_another_is_sorted(&n, &slow);
    assert_eq!(n.moved(&slow)["step"], "done");
}

#[test]
fn two_that_wait_for_the_same_thing_become_one() {
    let n = home();
    sorts(&n);
    let prompt = "Look whether ACME-12 is done and answer there.";
    let one = n.claude_in("both", "Rollout", prompt);
    n.pass(1);
    let same = n.claude_in("both", "Rollout again", prompt);
    n.pass(60);
    n.migrates();
    n.through(20);
    n.pass(1);
    assert_eq!(n.get(&one)["spec"]["life"]["kind"], "until");
    assert_eq!(n.moved(&same)["class"], "duplicate", "{:#}", n.moved(&same));
    n.ends(&same);
    assert_eq!(n.get(&one)["state"], "active");

    // A life the user gave is a difference.
    let n = home();
    sorts(&n);
    let one = n.claude_in("both", "Rollout", prompt);
    let mut s = n.get(&one)["spec"].clone();
    (s["contract"], s["life"]) = (
        json!(2),
        json!({ "kind": "deadline", "deadline": "2030-01-01T00:00:00Z", "end": "stop" }),
    );
    n.e()
        .with(&one, |l| {
            l.bot.spec = Spec::parse(s).unwrap();
        })
        .unwrap();
    let same = n.claude_in("both", "Rollout again", prompt);
    n.pass(60);
    n.migrates();
    n.through(20);
    n.pass(1);
    assert_ne!(n.moved(&same)["class"], "duplicate");
    assert_eq!(n.get(&same)["state"], "active");
}

#[test]
fn a_long_outage_of_claude_does_not_make_duplicates_two() {
    let n = home();
    let one = n.program("Watch", |_| ());
    let same = n.program("Watch again", |_| ());
    n.pass(60);
    *n.host.sorter.lock().unwrap() = Some(Arc::new(|_| {
        Err(AskError::Later {
            reason: "the limit".into(),
            until_ms: None,
        })
    }));
    n.migrates();
    for _ in 0..120 {
        n.pass(60);
    }
    assert_eq!(n.moved(&same)["step"], "switch", "{:#}", n.moved(&same));
    // It is there again, but the elder one does not work just then.
    n.prints("check", vec![], End::Exit(1));
    n.pass(60);
    sorts(&n);
    n.pass(60);
    // A round of its ran beside that, and the migration waits for the end of one
    // for a while only: now none is due, and it has its turn.
    n.pass(1);
    assert_eq!(n.moved(&one)["step"], "done");
    assert_eq!(n.moved(&same)["step"], "switch", "its hour begins only now");
    n.prints("check", vec![], End::Exit(0));
    for _ in 0..15 {
        n.pass(60);
    }
    assert_eq!(n.moved(&same)["class"], "duplicate", "{:#}", n.moved(&same));
    n.ends(&same);
}

/// What ICE asks at every call of a round: is this a bot of before?
#[test]
fn what_the_migration_made_stays_one_of_before_and_what_is_written_later_does_not() {
    let mut n = home();
    sorts(&n);
    let id = n.claude("Reviews", "/review");
    let mut s = spec();
    (s["contract"], s["life"]) = (json!(2), json!({ "kind": "persistent", "end": "stop" }));
    s["name"] = json!("Born new");
    let born = n.started(s);
    assert!(n.old(&id, 1) && !n.old(&born, 1));
    // One that was cut before it had its number is no such version later.
    let two = n.e().read(&id, |b| (b.mark_as_before(2), b.dir.clone()));
    let (marked, dir) = two.unwrap();
    marked.unwrap();
    n.migrates();
    n.through(20);
    n.n.restart();
    let running = |n: &Node| crate::store::as_before(&n.dir.join(&id), None);
    assert_eq!(n.get(&id)["version"], 2);
    assert!(n.old(&id, 2) && running(&n));

    // To another node, in the words Deck carries.
    let far = home();
    let pack = n.call("files", json!({ "id": id }));
    let receive = json!({ "id": id, "spec": pack["spec"], "files": pack["files"] });
    far.call("receive", receive);
    let features = json!({ "id": id, "to": "far", "features": FEATURES });
    n.call("leave", features);
    let mut state = n.call("handover", json!({ "id": id }));
    state["id"] = json!(id);
    far.call("accept", state);
    assert_eq!(far.get(&id)["spec"]["contract"], 2);
    assert!(far.old(&id, 1) && running(&far));
    n.call("stay", json!({ "id": id }));

    n.call("migration.undo", json!({ "id": id }));
    assert!(running(&n));

    // The user's or an agent's next version is a new bot.
    std::fs::create_dir_all(dir.join("versions/3")).unwrap();
    n.e().read(&id, |b| b.mark_as_before(3)).unwrap().unwrap();
    let revision = n.get(&id)["revision"].clone();
    let set =
        json!({ "contract": 2, "life": { "kind": "persistent", "end": "stop" }, "about": "x" });
    n.call(
        "update",
        json!({ "id": id, "revision": revision, "set": set }),
    );
    assert_eq!(n.get(&id)["last_version"], 3);
    assert!(!n.old(&id, 3) && n.old(&id, 2));
}
