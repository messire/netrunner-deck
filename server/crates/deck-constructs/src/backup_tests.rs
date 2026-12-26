use super::*;
use crate::ledger::tests::{whole, Node, T0};
use crate::run::End;

/// A program that reviews every change its check prints, and can look it up.
fn program(verify: bool) -> Value {
    let mut s = json!({
        "contract": 1, "name": "PR Reviewer", "backfill": true,
        "trigger": { "kind": "interval", "every_s": 60 },
        "work": { "check": ["sh", "c"], "agent": { "prompt": "Review it." }, "act": ["sh", "a"] },
        "permissions": { "network": true, "actions": [{ "kind": "github.review", "target": "acme/app" }] },
        "secrets": [{ "env": "GH_TOKEN", "from": "github", "for": ["act"] }],
    });
    if verify {
        s["work"]["verify"] = json!(["sh", "v"]);
    }
    s
}

/// The source holds these changes; `written`: what stands at the target.
fn source(n: &Node, keys: &[&str], written: &Arc<Mutex<Vec<String>>>) {
    let (keys, written) = (
        keys.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
        written.clone(),
    );
    *n.host.step.lock().unwrap() = Some(Arc::new(move |step, input, out| {
        let key = input["event"]["key"].as_str().unwrap_or("").to_string();
        match step {
            "check" => {
                for k in &keys {
                    out(&json!({ "event": { "key": k, "target": "acme/app" } }).to_string());
                }
                out(&json!({ "cursor": keys.len() }).to_string());
                End::Exit(0)
            }
            "act" => {
                written.lock().unwrap().push(key);
                End::Exit(0)
            }
            _ => End::Exit(i32::from(!written.lock().unwrap().contains(&key))),
        }
    }));
}

fn places(n: &Node) -> Places {
    here(n.e()).unwrap()
}

fn now(n: &Node) -> String {
    n.call("backup.now", json!({}))["name"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn every_day_a_copy_that_was_read_back_and_fourteen_of_them() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    n.session(|_, _| Ok("[skip]".into()));
    n.after(60);
    assert_eq!(
        n.call("backup.list", json!({}))["copies"],
        json!([]),
        "not in its first minutes"
    );
    for day in 0..20 {
        // Several looks a day make one copy; a restart makes no other.
        n.after(if day == 0 { 700 } else { 86_400 - 120 });
        n.after(120);
        if day == 10 {
            n.start();
            n.after(1);
            n.after(700);
        }
    }
    let v = n.call("backup.list", json!({}));
    let all = v["copies"].as_array().unwrap();
    assert_eq!(
        (all.len(), &v["error"], &v["verified"]["ok"]),
        (14, &Value::Null, &json!(true)),
        "{v}"
    );
    assert!(
        all[0]["bots"][0]["id"] == *id
            && all[0]["bots"][0]["name"] == "Atlas"
            && all[0]["why"] == "daily"
    );
    // What did not change is there once, however many copies there are.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let p = places(&n);
        let spec = p
            .copies
            .join(all[0]["name"].as_str().unwrap())
            .join(format!("constructs/{id}/versions/1/spec.json"));
        assert!(std::fs::metadata(spec).unwrap().nlink() >= 14);
        assert_eq!(
            std::fs::metadata(&p.copies).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    // One made by hand counts apart.
    now(&n);
    assert_eq!(
        n.call("backup.list", json!({}))["copies"]
            .as_array()
            .unwrap()
            .len(),
        15
    );
}

#[test]
fn a_damaged_copy_is_found_and_changes_nothing() {
    let n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let name = now(&n);
    let v = n.call("ledger.verify", json!({}));
    assert_eq!((&v["ok"], &v["name"]), (&json!(true), &json!(name)), "{v}");
    assert!(v["records"].as_u64().unwrap() > 0);
    let dir = places(&n).copies.join(&name);
    let state = dir.join(format!("constructs/{id}/state.json"));
    let was = std::fs::read(&state).unwrap();
    std::fs::write(&state, [&was[..], b" "].concat()).unwrap();
    let v = n.call("ledger.verify", json!({ "name": name }));
    assert_eq!(v["ok"], false);
    assert!(v["problems"][0].as_str().unwrap().contains("state.json"));
    n.call("delete", json!({ "id": id, "confirm": true }));
    let back = json!({ "name": name, "id": id, "confirm": true });
    assert_eq!(n.refused("backup.restore", back.clone()), "broken");
    assert_eq!(n.refused("get", json!({ "id": id })), "not_found");
    // The next copy does not take the bad file over; the manifest is held by its own digest.
    std::fs::write(&state, was).unwrap();
    assert_eq!(n.call("backup.restore", back)["restored"], true);
    let manifest = dir.join("manifest.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("Atlas", "Other")).unwrap();
    let v = n.call("backup.list", json!({}));
    assert_eq!(
        (
            v["copies"].as_array().unwrap().len(),
            v["unreadable"].as_array().unwrap().len()
        ),
        (0, 1)
    );
    // Nothing of a look is left behind.
    let left = std::fs::read_dir(places(&n).copies).unwrap().flatten();
    assert!(left
        .into_iter()
        .all(|e| !e.file_name().to_string_lossy().starts_with('.')));
}

#[test]
fn a_bot_whose_state_is_broken_comes_back_beside_the_ones_that_run() {
    let mut n = Node::new();
    n.session(|_, _| Ok("[skip]".into()));
    let broken = n.bot(whole(&n.dir, false));
    n.host.now.fetch_add(1000, Ordering::Relaxed);
    let written = Arc::default();
    source(&n, &["a"], &written);
    let runs = n.bot(program(true));
    n.after(0);
    let name = now(&n);
    n.stop();
    std::fs::write(n.root().join(&broken).join("state.json"), "{\"desired\": ").unwrap();
    n.start();
    assert_eq!(
        n.call("list", json!({}))["broken"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // First only what would be done.
    let plan = n.call("backup.restore", json!({ "name": name }));
    assert_eq!(
        (&plan["restored"], &plan["bots"][0]["id"]),
        (&json!(false), &json!(broken))
    );
    assert_eq!(plan["stay"][0]["id"], json!(runs));
    assert_eq!(n.refused("get", json!({ "id": broken })), "not_found");
    let before = n.call("get", json!({ "id": runs }));
    let v = n.call("backup.restore", json!({ "name": name, "confirm": true }));
    assert_eq!(
        (v["restored"].as_bool(), v["bots"].as_array().unwrap().len()),
        (Some(true), 1)
    );
    let list = n.call("list", json!({}));
    assert_eq!(
        (
            list["broken"].as_array().unwrap().len(),
            list["bots"].as_array().unwrap().len()
        ),
        (0, 2)
    );
    // It stands still, is allowed what it was, and its next session is told.
    let b = n.call("get", json!({ "id": broken }));
    assert_eq!(
        (&b["state"], &b["tested"], &b["asks"]),
        (&json!("stopped"), &json!(true), &json!([]))
    );
    assert!(b["waiting"].as_str().unwrap().contains("the copy of 2027-"));
    let told = Arc::new(Mutex::new(None));
    let t = told.clone();
    n.session(move |w, _| {
        *t.lock().unwrap() = w.told.clone();
        Ok("[skip]".into())
    });
    n.call("start", json!({ "id": broken }));
    n.after(0);
    assert!(told
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .contains("came back from the copy"));
    // The other one was not touched, and the broken state is kept.
    assert_eq!(
        n.call("get", json!({ "id": runs }))["revision"],
        before["revision"]
    );
    let aside = places(&n).local().join("replaced");
    assert_eq!(std::fs::read_dir(aside).unwrap().count(), 1);
    // Once more: nothing to do.
    let again = n.call("backup.restore", json!({ "name": name, "confirm": true }));
    assert_eq!(again["bots"], json!([]));
}

#[test]
fn what_was_written_after_the_copy_is_not_written_again() {
    for (verify, ledger_too) in [(true, true), (true, false), (false, false)] {
        let mut n = Node::new();
        let written = Arc::new(Mutex::new(Vec::new()));
        source(&n, &["a"], &written);
        let id = n.bot(program(verify));
        n.after(0);
        let name = now(&n);
        // Since the copy: b was written, and c came while the bot was away.
        source(&n, &["a", "b"], &written);
        n.after(60);
        assert_eq!(*written.lock().unwrap(), ["a", "b"]);
        n.stop();
        std::fs::remove_dir_all(n.root().join(&id)).unwrap();
        if !ledger_too {
            std::fs::remove_dir_all(ledger::beside(&n.root(), "ledger")).unwrap();
        }
        n.start();
        n.call("backup.restore", json!({ "name": name, "confirm": true }));
        source(&n, &["a", "b", "c"], &written);
        n.call("start", json!({ "id": id }));
        n.after(0);
        n.after(60);
        let v = n.call("get", json!({ "id": id }));
        if verify {
            assert_eq!(
                *written.lock().unwrap(),
                ["a", "b", "c"],
                "{ledger_too}: {v}"
            );
            assert_eq!(v["pending"], 0);
            // From here on it is a bot like any other.
            source(&n, &["d"], &written);
            n.host.ran.lock().unwrap().clear();
            n.after(60);
            assert_eq!(*n.host.ran.lock().unwrap(), ["check", "act"]);
        } else {
            // It cannot look: the user does.
            assert_eq!(*written.lock().unwrap(), ["a", "b"]);
            assert_eq!(
                (&v["attention"], &v["events"][0]["stage"]),
                (&json!(2), &json!("unknown"))
            );
        }
    }
}

#[test]
fn a_deleted_bot_comes_back_only_by_its_name_and_a_moved_one_is_said_to_be() {
    let n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let name = now(&n);
    n.call("delete", json!({ "id": id, "confirm": true }));
    let v = n.call("backup.restore", json!({ "name": name, "confirm": true }));
    assert!(
        v["bots"] == json!([])
            && v["stay"][0]["why"]
                .as_str()
                .unwrap()
                .contains("was deleted here")
    );
    let v = n.call(
        "backup.restore",
        json!({ "name": name, "id": id, "confirm": true }),
    );
    assert_eq!(v["bots"][0]["id"], json!(id));
    let here = n.call(
        "backup.restore",
        json!({ "name": name, "id": id, "confirm": true }),
    );
    assert!(here["stay"][0]["why"]
        .as_str()
        .unwrap()
        .contains("never written over"));
    n.call("leave", json!({ "id": id, "to": "Vega" }));
    n.call("gone", json!({ "id": id }));
    let v = n.call("backup.restore", json!({ "name": name }));
    assert!(
        v["stay"][0]["why"]
            .as_str()
            .unwrap()
            .contains("moved to Vega"),
        "{v}"
    );
    assert_eq!(
        n.refused("backup.restore", json!({ "name": name, "id": "bot-0" })),
        "not_found"
    );
    assert_eq!(
        n.refused("backup.restore", json!({ "name": "gone" })),
        "not_found"
    );
}

#[test]
fn all_who_ask_at_once_get_the_same_name_of_the_node() {
    let n = Node::new();
    for i in 0..20 {
        let dir = n.root().join(format!("names-{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        let all: Vec<_> = (0..8)
            .map(|_| {
                let dir = dir.clone();
                std::thread::spawn(move || node_id(&dir))
            })
            .collect();
        let names: Vec<_> = all.into_iter().map(|t| t.join().unwrap()).collect();
        assert!(names[0].is_ok(), "{names:?}");
        assert!(names.iter().all(|n| *n == names[0]), "{names:?}");
    }
}

#[test]
fn a_bot_of_the_archive_comes_back_into_it_without_a_restart() {
    let mut n = Node::new();
    let mut s = program(true);
    let until = jiff::Timestamp::from_millisecond((T0 + 30_000) as i64).unwrap();
    s["contract"] = json!(2);
    s["life"] = json!({ "kind": "deadline", "deadline": until.to_string(), "end": "dispose" });
    let id = n.bot(s);
    let away = |n: &Node| {
        n.call("archive.list", json!({}))["bots"]
            .as_array()
            .unwrap()
            .len()
    };
    for _ in 0..200 {
        n.after(60);
        if away(&n) == 1 {
            break;
        }
    }
    assert_eq!(away(&n), 1);
    let name = now(&n);
    n.stop();
    std::fs::remove_dir_all(ledger::beside(&n.root(), "archive")).unwrap();
    n.start();
    assert_eq!(away(&n), 0);
    let v = n.call(
        "backup.restore",
        json!({ "name": name, "bot": id, "confirm": true }),
    );
    assert_eq!(v["restored"], true, "{v}");
    assert_eq!(away(&n), 1);
    n.call("archive.restore", json!({ "id": id }));
    assert_eq!(
        (away(&n), n.call("get", json!({ "id": id }))["id"].clone()),
        (0, json!(id))
    );
}

fn texts(n: &Node) -> Vec<String> {
    let v = n.call("ledger.search", json!({ "kind": "fact", "limit": 500 }));
    let mut all: Vec<String> = v["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["text"].as_str().unwrap().into())
        .collect();
    all.reverse();
    all
}

fn fact(n: &Node, text: &str) {
    let r = Record {
        kind: "fact".into(),
        at_ms: n.host.now.fetch_add(1, Ordering::Relaxed),
        text: text.into(),
        bot: Some("bot-1".into()),
        ..Default::default()
    };
    n.e().ledger.append(r, &[]).unwrap();
}

#[test]
fn a_lost_ledger_comes_back_before_what_was_written_since() {
    let mut n = Node::new();
    fact(&n, "one");
    fact(&n, "two");
    let name = now(&n);
    fact(&n, "after the copy");
    let nothing = n.call("backup.restore", json!({ "name": name, "confirm": true }));
    assert_eq!(nothing["ledger"], "nothing is missing");
    assert_eq!(texts(&n), ["one", "two", "after the copy"]);
    n.stop();
    let dir = ledger::beside(&n.root(), "ledger");
    std::fs::remove_dir_all(&dir).unwrap();
    n.start();
    fact(&n, "young");
    n.call("backup.restore", json!({ "name": name, "confirm": true }));
    fact(&n, "last");
    assert_eq!(texts(&n), ["one", "two", "young", "last"]);
    n.start();
    assert_eq!(texts(&n), ["one", "two", "young", "last"]);
    // Cut between the two renames: the next start takes the one that is ready.
    n.stop();
    std::fs::rename(&dir, ledger::made_ready(&dir)).unwrap();
    n.start();
    assert_eq!(texts(&n), ["one", "two", "young", "last"]);
}

#[test]
fn damaged_and_missing_segments_are_filled_from_the_copy() {
    let mut n = Node::new();
    let long = "x ".repeat(8000);
    for i in 0..600 {
        fact(&n, &format!("f{i}. {long}"));
    }
    let name = now(&n);
    fact(&n, "after the copy");
    let all: Vec<String> = texts(&n);
    let dir = ledger::beside(&n.root(), "ledger");
    let count = |n: &Node| n.e().ledger.ids().unwrap().len();
    let had = count(&n);
    n.stop();
    let one = ledger::path_of(&dir, 1);
    let mut bytes = std::fs::read(&one).unwrap();
    bytes[100_000..140_000].fill(0);
    std::fs::write(&one, bytes).unwrap();
    std::fs::remove_file(ledger::path_of(&dir, 2)).unwrap();
    n.start();
    assert!(count(&n) < had);
    let v = n.call("backup.restore", json!({ "name": name, "confirm": true }));
    assert_eq!(v["ledger"], "missing or damaged parts come back");
    let ids: Vec<u64> = n.e().ledger.ids().unwrap().iter().map(|e| e.0).collect();
    let lost: Vec<u64> = (1..=had as u64).filter(|s| !ids.contains(s)).collect();
    assert_eq!((lost, texts(&n) == all), (vec![], true));
    assert!(n.e().ledger.torn().is_empty());
}

#[test]
fn without_a_server_the_command_does_it_and_with_one_it_does_not() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let name = now(&n);
    let wish = json!({ "name": name, "id": id, "confirm": true });
    let run =
        |n: &Node, method: &str, p: &Value| offline(&n.root(), None, "me", method, p, T0 + 5000);
    assert!(run(&n, "backup.restore", &wish)
        .unwrap_err()
        .contains("runs the bots"));
    n.stop();
    std::fs::remove_dir_all(n.root().join(&id)).unwrap();
    let list = run(&n, "backup.list", &json!({})).unwrap().unwrap();
    assert_eq!(list["copies"][0]["name"], json!(name));
    assert_eq!(
        run(&n, "ledger.verify", &json!({})).unwrap().unwrap()["ok"],
        true
    );
    assert_eq!(
        run(&n, "backup.restore", &wish).unwrap().unwrap()["restored"],
        true
    );
    n.start();
    assert_eq!(n.call("get", json!({ "id": id }))["state"], "stopped");
    assert!(n
        .records("decision")
        .iter()
        .any(|r| r["action"] == "restored"));
}

#[test]
fn a_copy_of_another_node_brings_no_rights_with_it() {
    let n = Node::new();
    let id = n.bot(program(true));
    now(&n);
    let from = n.root().with_file_name("constructs-backup");
    let mut other = Node::new();
    other.stop();
    let name = {
        let (all, _) = copies_in(&from);
        all[0].1.name.clone()
    };
    // Another user on another machine that has nothing yet.
    let wish = json!({ "name": name, "from": from, "confirm": true });
    let v = offline(&other.root(), None, "me", "backup.restore", &wish, T0)
        .unwrap()
        .unwrap();
    assert_eq!(v["bots"][0]["id"], json!(id));
    other.start();
    let b = other.call("get", json!({ "id": id }));
    assert_eq!(
        (&b["tested"], &b["state"]),
        (&json!(false), &json!("stopped"))
    );
    let asks = b["versions"][0]["asks"].as_array().unwrap();
    assert!(
        asks.iter()
            .any(|a| a.as_str().unwrap().contains("acme/app")),
        "{asks:?}"
    );
    assert_eq!(other.refused("start", json!({ "id": id })), "not_tested");
    assert_eq!(other.refused("trial", json!({ "id": id })), "needs_consent");
}

#[test]
fn the_user_s_folder_holds_the_copies_and_one_that_is_away_is_said() {
    let n = Node::new();
    let id = n.bot(program(true));
    let disk = n.dir.join("disk");
    let settings = n.dir.join("constructs.json");
    std::fs::write(
        &settings,
        json!({ "backup_dir": disk.join("deck") }).to_string(),
    )
    .unwrap();
    *n.host.settings.lock().unwrap() = Some(settings);
    n.after(1);
    n.after(700);
    let v = n.call("backup.list", json!({}));
    assert!(
        v["error"].as_str().unwrap().contains("is not there"),
        "{v:?}"
    );
    assert!(
        !disk.exists(),
        "a disk that is away is no folder on this one"
    );
    // The registry is there all the same, without a value of a secret.
    let registry = n.root().with_file_name("constructs-backup").join(REGISTRY);
    let text = std::fs::read_to_string(&registry).unwrap();
    let r: Value = serde_json::from_str(&text).unwrap();
    let b = &r["components"]["bots"]["bots"][0];
    assert_eq!((&b["id"], &r["secrets"]), (&json!(id), &json!(["github"])));
    assert!(Path::new(b["spec"].as_str().unwrap()).is_file());
    assert!(!text.contains("s3cret") && r["restore"].as_array().unwrap().len() > 3);
    std::fs::create_dir(&disk).unwrap();
    n.after(3700);
    let v = n.call("backup.list", json!({}));
    assert_eq!(
        (v["copies"].as_array().unwrap().len(), &v["error"]),
        (1, &Value::Null)
    );
    assert!(v["dir"].as_str().unwrap().contains("disk"));
    assert!(Path::new(v["dir"].as_str().unwrap())
        .join(REGISTRY)
        .is_file());
}

#[test]
fn the_last_copy_with_a_bot_that_is_broken_now_does_not_go() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, false));
    let good = now(&n);
    n.stop();
    std::fs::write(n.root().join(&id).join("bot.json"), "{").unwrap();
    n.start();
    for _ in 0..8 {
        n.host.now.fetch_add(1000, Ordering::Relaxed);
        now(&n);
    }
    let v = n.call("backup.list", json!({}));
    let names: Vec<&str> = v["copies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(
        names.len() == OTHERS_KEPT + 1 && names.contains(&good.as_str()),
        "{names:?}"
    );
    assert!(v["copies"][0]["left_out"][0]
        .as_str()
        .unwrap()
        .contains(&id));
}

#[test]
fn a_manifest_does_not_lead_out_of_its_folder() {
    let n = Node::new();
    n.bot(whole(&n.dir, false));
    let name = now(&n);
    let dir = places(&n).copies.join(&name);
    let mut m = read_manifest(&dir).unwrap();
    let of = m.files.values().next().unwrap().clone();
    for bad in ["../x", "/etc/x", "constructs/../../x"] {
        let mut m = m.clone();
        m.files.insert(bad.into(), of.clone());
        let text = json!(m).to_string();
        std::fs::write(dir.join("manifest.sha256"), crate::digest(text.as_bytes())).unwrap();
        std::fs::write(dir.join("manifest.json"), text).unwrap();
        assert!(
            read_manifest(&dir).unwrap_err().contains("outside"),
            "{bad}"
        );
    }
    m.bots.insert("bot-../../x".into(), "x".into());
    let text = json!(m).to_string();
    std::fs::write(dir.join("manifest.sha256"), crate::digest(text.as_bytes())).unwrap();
    std::fs::write(dir.join("manifest.json"), text).unwrap();
    assert!(read_manifest(&dir).is_err());
}

#[test]
fn a_ledger_written_shorter_keeps_all_of_a_bot_that_cannot_be_read() {
    let mut n = Node::new();
    let id = n.bot(whole(&n.dir, true));
    n.stop();
    std::fs::write(n.root().join(&id).join("tasks.json"), "{\"tasks\": ").unwrap();
    n.start();
    assert_eq!(
        n.call("list", json!({}))["broken"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let l = &n.e().ledger;
    let long = "x ".repeat(8000);
    for i in 0..320 {
        let bot = if i % 2 == 0 { id.as_str() } else { "bot-gone" };
        let r = Record {
            kind: "fact".into(),
            bot: Some(bot.into()),
            task: Some("T-1".into()),
            text: format!("fact{i}. {long}"),
            ..Default::default()
        };
        l.append(r, &[]).unwrap();
    }
    let facts = |bot: &str| {
        let q = Query {
            bot: Some(bot.into()),
            kind: Some("fact".into()),
            limit: 1000,
            ..Default::default()
        };
        l.search(&q).unwrap().0.len()
    };
    l.shrink(1, &open_work(n.e()), &AtomicBool::new(false))
        .unwrap();
    assert!(facts("bot-gone") < 100, "it was written shorter");
    assert_eq!(facts(&id), 160);
}
