//! A planted secret and a planted private project appear nowhere they must
//! not. Where they may: a session's own transcript, and the server's keys in
//! the kit of the attempt that uses that server.

use std::collections::BTreeMap;
use std::path::Path;

use deck_accounts::{archive, harness_sync, pack, transfer};
use deck_agent::guard::paths;
use deck_catalog::item::{Kind as ItemKind, Origin};
use deck_catalog::ops::{self, Agent, By as Asks};
use deck_catalog::Catalogue;
use deck_constructs::book::{Ask, Book, Kind as HoldKind, Subject};
use deck_constructs::hold::TaskBook;
use deck_constructs::secrets;
use deck_work::curate::{End, Kept};
use deck_work::effects::{self, once, Kind, Named, Target};
use deck_work::kit::{self, Content, Item, Kit};
use deck_work::learn::{self, Cause, Event};
use deck_work::plan::{Plan, ReviewOf, Step};
use deck_work::policy::{
    bound, leaves, Call, CallPath, Class, Knows, Loaded, Policy, Rulebook, What, Who,
};
use deck_work::review::{self, Finding, Proof, Said, Verdict};
use deck_work::task::{EffectSaid, Handover, List, Note, Open, Task, Tasks};
use serde_json::{json, Value};

use crate::world::{git, Chat, NoSandbox, World};

/// In the server's list, and like nothing one would call a key.
const KNOWN: &str = "canary7-walrus-lantern";
/// What only the private project says.
const PRIVATE: &str = "orchid budget nine nine two one";
const T: &str = "5b2f7c1e-0000-4000-8000-0000000000aa";
const P: &str = "5b2f7c1e-0000-4000-8000-0000000000bb";

/// Known to nobody, but with the shape of a token. (Put together here, so
/// that no search for tokens finds one in the repository.)
fn shaped() -> String {
    format!("ghp_{}", "Ab3".repeat(12))
}

/// Both in one text, as a careless program says them.
fn spill(what: &str) -> String {
    format!("{what} with {KNOWN} and {}", shaped())
}

fn has(text: &str, what: &str) -> bool {
    text.to_lowercase().contains(&what.to_lowercase())
}

/// None of the two stands in it.
fn clean(name: &str, text: &str) {
    for secret in [KNOWN, &shaped()] {
        assert!(!has(text, secret), "{name} has the secret: {text}");
    }
}

/// Every file below, by its path from there.
fn files(dir: &Path) -> Vec<(String, String)> {
    let all = pack::files_under(dir).unwrap();
    let text = |p: &Path| String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned();
    all.into_iter().map(|(n, p)| (n, text(&p))).collect()
}

fn world() -> World {
    World::new("leak", vec![("vault:QUEUE".into(), KNOWN.into())])
}

fn open(w: &World, id: &str, cwd: &str, goal: &str, class: Option<Class>) {
    let o = Open {
        id: Some(id.into()),
        title: spill("Mend"),
        goal: goal.into(),
        accept: vec![spill("it runs")],
        cwd: Some(cwd.into()),
        ..Default::default()
    };
    let user = Default::default();
    w.desk().open(&o, &user, None, class, None).unwrap();
}

fn note(w: &World, id: &str, kind: &str, more: Value) {
    let n = Note {
        id: id.into(),
        kind: kind.into(),
        text: spill("I saw it"),
    };
    let mut params = json!(n);
    let more = more.as_object().unwrap().clone();
    params.as_object_mut().unwrap().extend(more);
    w.desk().note(&n, &params, &w.worker(id)).unwrap();
}

#[test]
fn a_planted_secret_is_in_nothing_that_is_kept_shown_or_handed_on() {
    let w = world();
    let cwd = w.project("shop");
    std::fs::write(Path::new(&cwd).join(".env"), spill("KEY")).unwrap();
    let step = format!("{T}/build");
    let check = format!("{T}/check");
    let mut said: Vec<(String, String)> = Vec::new();
    let mut hear = |name: &str, text: String| said.push((name.into(), text));

    // The task, its plan and the first attempt of the step.
    open(&w, T, &cwd, &spill("The queue stands still"), None);
    w.turn();
    let one = |id: &str, writes, review| Step {
        id: id.into(),
        title: spill(id),
        task: spill("The queue stands still"),
        writes,
        review,
        ..Default::default()
    };
    let of = ReviewOf {
        of: "build".into(),
        required: true,
    };
    let plan = Plan {
        steps: vec![one("build", true, None), one("check", false, Some(of))],
        ..Default::default()
    };
    let rev = w.task(T).rev;
    let main = w.worker(T);
    w.desk().plan(T, rev, plan, &main, &|_| Ok(())).unwrap();
    assert_eq!(w.turn()[0].0, step);
    let mut chat = Chat::of(&w, &step);
    let stat = chat.did("queue stat", &spill("2 writers"), true);
    chat.did(&spill("queue drain --force"), &spill("locked"), false);
    let drain = chat.did("queue drain", "0 left", true);
    let after = chat.did("queue stat", &spill("0 left"), true);
    let first = chat.id.clone();
    chat.says(&spill("I look into the queue"));
    // What Deck's own model reads to say what the session was about.
    let excerpt = archive::transcript_excerpt(&w.transcript(&first), &w.secrets);
    assert!(excerpt.contains("I look into the queue"), "{excerpt}");
    hear("the excerpt", excerpt);
    for (kind, more) in [
        ("fact", json!({ "data": { "seen": spill("there") } })),
        ("hypothesis", json!({ "data": { "rejected": true } })),
        (
            "attempt",
            json!({ "way": spill("restart"), "conditions": spill("as it was") }),
        ),
        (
            "attempt",
            json!({ "way": "drain", "conditions": "as it was" }),
        ),
        ("next", json!({})),
    ] {
        note(&w, &step, kind, more);
    }

    // An effect whose end nobody saw, to an address with a password in it.
    let push = Named {
        kind: Kind::Push,
        place: Some(format!("https://x:{KNOWN}@git.example.com/acme/shop.git")),
        what: Some("work".into()),
        dir: cwd.clone(),
        ..Default::default()
    };
    let begins = once::Begins {
        kind: Kind::Push,
        target: effects::target(&push, &|_, _| None),
    };
    assert!(begins.target.is_some());
    let a = w.task(&step).attempt.unwrap();
    let begin = |token| {
        let all = [begins.clone()];
        once::begin(&w.tasks, &step, token, "Bash", "d", &all, 1)
    };
    begin(&a.token).unwrap();
    // The session of before hears it when it is refused.
    let over = Handover {
        id: step.clone(),
        rev: w.task(&step).rev,
        to: None,
        why: spill("it goes round in circles"),
    };
    w.desk().handover(&over, &Default::default()).unwrap();
    assert_eq!(w.turn()[0].0, step);
    let a = w.task(&step).attempt.unwrap();
    hear("the refusal of an effect", begin(&a.token).unwrap_err());
    hear("the brief of the next attempt", w.brief(&step));
    let proof = EffectSaid {
        id: step.clone(),
        effect: "E1".into(),
        done: true,
        proof: spill("it is there"),
    };
    w.desk().effect(&proof, &w.worker(&step)).unwrap();

    // The kit: a server's key is for that server alone.
    let run = w.task(&step).run().unwrap();
    let item = |kind: &str, name: &str| Item {
        id: format!("user/{kind}/{name}"),
        kind: kind.into(),
        ..Default::default()
    };
    let kit = Kit {
        attempt: run.clone(),
        items: vec![item("mcp", "queue"), item("skill", "drain")],
        ..Default::default()
    };
    let content = |i: &Item| {
        let of = match i.kind.as_str() {
            "mcp" => Content::Server(json!({ "command": "queue", "env": { "KEY": KNOWN } })),
            _ => Content::Files(BTreeMap::from([("SKILL.md".into(), b"Drain it.".to_vec())])),
        };
        Some((String::new(), of))
    };
    let written = kit::write(&w.data(), &kit, None, &content).unwrap();
    hear("the kit in words", written.instructions);
    hear(
        "the kit as it is shown",
        json!(kit::read(&w.data(), &run).0).to_string(),
    );
    let keys = std::fs::read_to_string(&written.mcp_config).unwrap();
    assert!(keys.contains(KNOWN), "the server gets its key");
    kit::clear(&w.data(), &run).unwrap();

    // Done, sent back, mended, passed.
    let author = |w: &World| {
        let by = w.worker(&step);
        w.desk().done(&step, None, &spill("built"), &by).unwrap();
    };
    author(&w);
    assert_eq!(w.turn()[0].0, check);
    hear("the brief of the reviewer", w.brief(&check));
    let now = review::tree(Path::new(&cwd)).unwrap();
    let finding = Finding {
        text: spill("the test was left out"),
        blocks: true,
        proof: Proof::Command {
            command: spill("queue test"),
            output: spill("no test"),
        },
    };
    let verdict = |verdict, findings| Said {
        id: step.clone(),
        verdict,
        tree: now.clone(),
        findings,
    };
    let no = verdict(Verdict::Changes, vec![finding]);
    w.desk().review(no, &w.worker(&check), &now).unwrap();
    assert_eq!(w.turn()[0].0, step);
    hear("the brief with the findings", w.brief(&step));
    author(&w);
    assert_eq!(w.turn()[0].0, check);
    let yes = verdict(Verdict::Passed, vec![]);
    let t = w.desk().review(yes, &w.worker(&check), &now).unwrap();
    hear("the brief of whoever is above", w.brief(T));
    w.desk().done(T, None, &spill("mended"), &main).unwrap();

    // What it teaches. The model says the secret back, wherever it can.
    let calls = learn::calls(&w.transcript(&first), &first);
    assert!(calls.iter().any(|c| c.said.contains(KNOWN)), "it was there");
    let records = w.records(&step);
    assert!(learn::worth(&t, &records, &[]).is_some());
    let at = |id: &str| json!({ "session": first, "tool_use_id": id });
    let answer = json!({ "title": spill("Stuck queue"), "item": {
        "signs": ["2 writers", spill("queue stands still")],
        "facts": [{ "text": spill("two writers block it"), "source": format!("{first}/{stat}") }],
        "hypotheses": [spill("the lock")],
        "steps": [{ "text": spill("Empty it"), "command": "queue drain", "call": at(&drain) }],
        "check": { "text": spill("It is empty"), "command": "queue stat", "call": at(&after) },
    }});
    let prompt = std::cell::RefCell::new(String::new());
    let ask = |_: &str, p: &str| {
        prompt.replace(p.to_string());
        Ok(answer.to_string())
    };
    let event = Event {
        cause: Cause::Task { task: step.clone() },
        goal: &t.goal,
        records: &records,
        calls: &calls,
        scope: "shop",
        outcome: t.result.clone(),
        text: None,
        origin: Origin::Agent { task: step.clone() },
        secrets: &w.secrets,
    };
    let learnt = learn::learn(&w.all, &w.ledger, &event, &ask, &NoSandbox, 5).unwrap();
    let id = learnt.item.clone().expect("it is kept");
    hear("what the learning model reads", prompt.take());
    hear("what learning answers", json!(learnt).to_string());
    let agent = Asks::Agent(Agent {
        task: Some("t2".into()),
        project: Some("shop".into()),
        hidden: false,
    });
    for by in [&Asks::User, &agent] {
        for (method, params) in [("list", json!({})), ("show", json!({ "id": id }))] {
            let reply = learn::call(&w.all, method, &params, by, 6).unwrap();
            hear("a learned item", reply.unwrap().to_string());
        }
    }

    // A role that the agent makes, changes, and brings in from a file.
    let role = |method: &str, params: Value| {
        let clean = |t: &str| secrets::clean(t, &w.secrets);
        let done = ops::call(&w.all, method, &params, &agent, &|_| Vec::new(), &clean, 6);
        done.unwrap().unwrap()
    };
    let words = json!({ "purpose": spill("Mends"), "instructions": spill("Drain it"),
        "result": spill("a report"), "accept": [spill("it runs")] });
    let new = json!({ "id": "mender", "title": spill("Mender"), "note": spill("new"),
        "role": words });
    let made = role("create", new.clone());
    hear("a role", made.to_string());
    let mut edit = new;
    edit["revision"] = made["item"]["revision"].clone();
    hear("an edited role", role("edit", edit).to_string());
    let mut file = role("export", json!({ "id": "mender" }));
    file["title"] = json!(spill("Mender"));
    file["version"]["body"]["purpose"] = json!(spill("Mends"));
    let import = json!({ "as": "mender-2", "role": file });
    hear("an imported role", role("import", import).to_string());

    // What the curator keeps of the review.
    let mut kept = Kept::default();
    let mut under = t.clone();
    under.attempt.as_mut().unwrap().role = Some(Default::default());
    let end = End {
        secrets: &w.secrets,
        now_ms: 7,
        ..Default::default()
    };
    kept.ended(&under, end);
    let kept = json!(kept).to_string();
    assert!(kept.contains("the test was left out"), "{kept}");
    hear("the curator's file", kept);

    // What an agent and Deck are answered, and all that is on disk.
    let all = w.tasks.all().unwrap();
    for t in &all {
        hear(
            "task show",
            json!(w.desk().show(&t.id).unwrap()).to_string(),
        );
    }
    let tasks = all.iter().map(Task::short).collect();
    hear("task list", json!(List { tasks, now_ms: 0 }).to_string());
    for (name, text) in &said {
        clean(name, text);
    }
    let on_disk = files(&w.data());
    let of = |folder: &str| {
        on_disk
            .iter()
            .filter(|(n, _)| n.starts_with(folder))
            .count()
    };
    assert!(of("tasks/") >= 3 && of("ledger/") > 0 && of("catalog/") > 0 && of("sessions/") > 0);
    for (name, text) in &on_disk {
        if !name.starts_with("sessions/") {
            clean(name, text);
        }
    }
}

#[test]
fn a_role_and_an_excerpt_without_a_secret_are_kept_as_they_were_said() {
    let w = world();
    let text = "Read the token from the vault and never print it.\n\tPorts 8080-8090, \
https://host.example:8443/a?b=c, commit 9c5d374, \"password: ask the user\", me@example.com; \
`git push origin work` \u{2014} \u{433}\u{43e}\u{442}\u{43e}\u{432}\u{43e}";
    let clean = |t: &str| secrets::clean(t, &w.secrets);
    let role = json!({ "purpose": text, "instructions": text, "accept": [text] });
    let new = json!({ "id": "reader", "title": "Token reader", "note": text, "role": role });
    let nobody = |_: &str| Vec::new();
    let made = ops::call(&w.all, "create", &new, &Asks::User, &nobody, &clean, 6);
    let made = made.unwrap().unwrap();
    for (field, said) in role.as_object().unwrap() {
        assert_eq!(&made["version"]["body"][field], said, "{field}");
    }
    assert_eq!(made["item"]["title"], new["title"]);
    assert_eq!(made["version"]["note"], new["note"]);

    let row = json!({ "type": "user", "message": { "content": text } }).to_string();
    let excerpt = archive::transcript_excerpt(&row, &w.secrets);
    assert_eq!(excerpt, format!("[USER] {text}\n"));
}

/// A call that has to wait for the user is kept with all it says: one with a
/// secret is not kept at all.
fn held(command: &str) -> (Result<String, String>, Vec<(String, String)>) {
    let (w, _, said) = asked(command);
    (said, files(&w.data()))
}

fn asked(command: &str) -> (World, TaskBook, Result<String, String>) {
    let w = world();
    let book = TaskBook::open(&w.data(), paths::files).unwrap();
    let book = book.knowing(|| vec![("vault:QUEUE".into(), KNOWN.into())]);
    let input = json!({ "command": command });
    let ask = Ask {
        subject: Subject::Task {
            task: T.into(),
            attempt: format!("{T}/a1"),
        },
        kind: HoldKind::Call,
        tool: "Bash".into(),
        digest: book.digest("Bash", None, &input).unwrap(),
        call: input,
        cwd: None,
        rule: "policy:deploy".into(),
        risk: "acts outside the worktree".into(),
    };
    let said = book.put(&ask, 1).map(|s| format!("{s:?}"));
    (w, book, said)
}

#[test]
fn what_is_said_about_a_question_is_kept_without_the_servers_secrets() {
    let (w, book, said) = asked("deploy --now");
    said.unwrap();
    let id = book.open(None)[0].id.clone();
    let advice = spill("Do it");
    let shown = book.advise(T, &id, Some(&advice), Some(&advice)).unwrap();
    let no = json!({ "answer": "decline", "text": spill("Not now") });
    let no = serde_json::from_value(no).unwrap();
    let after = book.answer(&id, shown.seq, &no, 2).unwrap();
    for text in [json!(shown).to_string(), json!(after).to_string()] {
        clean("the question", &text);
        assert!(text.contains("Do it"), "{text}");
    }
    let on_disk = files(&w.data());
    on_disk.iter().for_each(|(name, text)| clean(name, text));
}

#[test]
fn a_call_with_a_token_in_it_is_not_held() {
    let (said, on_disk) = held(&format!("deploy --token {}", shaped()));
    clean("the refusal", &said.unwrap_err());
    on_disk.iter().for_each(|(name, text)| clean(name, text));
    assert!(held("deploy --now").0.is_ok());
}

#[test]
fn a_call_with_a_value_of_the_servers_list_is_not_held() {
    let (said, on_disk) = held(&format!("deploy --with {KNOWN}"));
    clean("the refusal", &said.unwrap_err());
    on_disk.iter().for_each(|(name, text)| clean(name, text));
}

#[test]
fn an_address_without_an_owner_keeps_its_password_to_itself() {
    let push = Named {
        kind: Kind::Push,
        place: Some(format!("https://x:{KNOWN}@git.example.com/shop.git")),
        what: Some("work".into()),
        ..Default::default()
    };
    let target = effects::target(&push, &|_, _| None);
    assert!(matches!(target, Some(Target::Ref { .. })));
    clean("the target", &json!(target).to_string());
}

/// Every commit of a bundle, which is packed, in words.
fn history(dir: &Path, bundle: &[u8]) -> String {
    let (file, to) = (dir.join("a.bundle"), dir.join("unpacked"));
    std::fs::write(&file, bundle).unwrap();
    let (from, into) = (file.to_string_lossy(), to.to_string_lossy());
    git(dir, &["clone", "-q", "--mirror", &from, &into]);
    let log = ["log", "--all", "--format=fuller", "-p", "--text"];
    let log = std::process::Command::new("git")
        .arg("-C")
        .arg(&to)
        .args(log)
        .output();
    let log = log.unwrap();
    assert!(log.status.success(), "{log:?}");
    String::from_utf8_lossy(&log.stdout).into_owned()
}

fn finished(t: &transfer::Transfer, begun: Value) -> String {
    let job = begun["job"].as_str().unwrap().to_string();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while t.status(&job).unwrap()["state"] == "running" {
        assert!(std::time::Instant::now() < end, "{job}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let state = t.status(&job).unwrap();
    assert_eq!(state["state"], "done", "{state}");
    job
}

/// By design the history that was committed and the addresses of the remotes go
/// as they are: a secret in those is not looked for. An exception that is open:
/// a repository's own .claude settings travel with it, keys included, for after
/// a move there is no other copy of them.
#[test]
fn a_transfer_and_sync_leave_the_keys_where_they_are() {
    let w = world();
    let cwd = w.project("shop");
    std::fs::write(Path::new(&cwd).join(".env"), spill("KEY")).unwrap();
    std::fs::write(Path::new(&cwd).join("new.txt"), "not committed").unwrap();
    // The repository's own harness, which git does not have.
    let shop = Path::new(&cwd);
    std::fs::write(shop.join(".git/info/exclude"), ".claude/\n").unwrap();
    std::fs::create_dir_all(shop.join(".claude")).unwrap();
    let rule = format!("Bash({})", spill("queue drain"));
    let local = json!({ "model": "large", "env": { "KEY": spill("k") }, "apiKeyHelper": spill("h"),
        "permissions": { "allow": ["Bash(queue stat)", rule] } });
    let own = shop.join(".claude/settings.local.json");
    std::fs::write(&own, local.to_string()).unwrap();
    std::fs::write(shop.join(".claude/.env"), spill("KEY")).unwrap();
    let own_settings = files(&shop.join(".claude"));
    open(&w, T, &cwd, "The queue stands still", None);
    let home = w.dir.join("home");
    let claude = home.join(".claude");
    std::fs::create_dir_all(claude.join("skills/drain")).unwrap();
    let write = |name: &str, text: String| std::fs::write(claude.join(name), text).unwrap();
    write("skills/drain/SKILL.md", "Drain it.".into());
    write(".credentials.json", spill("login"));
    write(".env", format!("QUEUE={KNOWN}\n"));
    write(
        "settings.local.json",
        json!({ "model": spill("m") }).to_string(),
    );
    let settings = json!({ "model": "large", "env": { "KEY": spill("k") } });
    write("settings.json", settings.to_string());
    let server = json!({ "command": "queue", "env": { "KEY": spill("k") } });
    let global = json!({ "mcpServers": { "queue": server } });
    std::fs::write(home.join(".claude.json"), global.to_string()).unwrap();

    let t = transfer::Transfer::new(transfer::Places {
        work: w.dir.join("work"),
        claude_home: claude.clone(),
        worktrees: w.dir.join("worktrees"),
        removable: None,
    });
    let chosen = [
        json!({ "kind": "repo", "repo": cwd, "whole": true, "sessions": [] }),
        json!({ "kind": "harness", "items": ["skills/drain"] }),
    ];
    for params in chosen {
        let job = finished(&t, t.export_start(&params).unwrap());
        let packs = pack::files_under(&w.dir.join("work")).unwrap();
        let mut seen = BTreeMap::new();
        for (_, path) in packs {
            let mut pack = pack::Reader::new(std::fs::File::open(path).unwrap()).unwrap();
            while let Some(entry) = pack.next_entry().unwrap() {
                let body = pack.read_body(&entry).unwrap();
                if entry.name.starts_with("wt/0/files/.claude/") {
                    continue;
                }
                assert!(!entry.name.contains(".env"), "{}", entry.name);
                let mut text = String::from_utf8_lossy(&body).into_owned();
                if entry.name == "repo.bundle" {
                    text = history(&w.dir, &body);
                }
                clean(&entry.name, &text);
                seen.insert(entry.name, text);
            }
        }
        if params["kind"] == "repo" {
            assert!(seen["repo.bundle"].contains("two"), "the history is there");
            // To another machine, and gone from this one: a MOVE.
            let there = w.dir.join("there");
            let to = transfer::Transfer::new(transfer::Places {
                work: there.join("work"),
                claude_home: there.join(".claude"),
                worktrees: there.join("worktrees"),
                removable: None,
            });
            let read = json!({ "job": job, "offset": 0, "length": transfer::MAX_CHUNK });
            let all = t.export_read(&read).unwrap();
            assert_eq!(all["eof"], true);
            let moved = there.join("shop");
            let start = json!({ "kind": "repo", "path": moved });
            let import = to.import_start(&start).unwrap();
            let put = json!({ "job": import["job"], "offset": 0, "data": all["data"] });
            to.import_write(&put).unwrap();
            let size = t.status(&job).unwrap()["size"].clone();
            let commit = json!({ "job": import["job"], "size": size, "on_conflict": "skip" });
            to.import_commit(&commit).unwrap();
            finished(&to, import);
            finished(&t, t.remove_start(&params).unwrap());
            assert!(!shop.exists());
            assert_eq!(
                files(&moved.join(".claude")),
                own_settings,
                "they arrive whole"
            );
            assert!(!moved.join(".env").exists());
        } else {
            assert!(!seen.is_empty(), "{params}");
        }
        t.finish(&job).unwrap();
    }

    let places = harness_sync::Places {
        claude_home: claude,
        global_config: home.join(".claude.json"),
        home,
        data: w.dir.join("sync"),
    };
    let shown = harness_sync::call_in(&places, "manifest", &json!({})).unwrap();
    let ids = shown["objects"].as_array().unwrap().iter();
    let ids: Vec<Value> = ids.map(|o| o["id"].clone()).collect();
    assert!(
        ids.contains(&json!("mcp/queue")) && ids.len() >= 3,
        "{ids:?}"
    );
    let got = harness_sync::call_in(&places, "get", &json!({ "ids": ids })).unwrap();
    clean("the list of SYNC", &shown.to_string());
    clean("what SYNC gives", &got.to_string());
}

// ---- the private project ----

struct Here<'a>(&'a World);
impl Knows for Here<'_> {
    fn real(&self, path: &str) -> String {
        path.into()
    }
    fn session(&self, id: &str) -> Result<Who, String> {
        let mut who = Who::default();
        bound::read(&self.0.data(), id)?.on(&mut who);
        Ok(who)
    }
    fn here(&self) -> String {
        "node-a".into()
    }
}

#[test]
fn a_private_project_is_in_nothing_of_another_one() {
    let w = world();
    let (shop, orchid) = (w.project("shop"), w.project("orchid"));
    let rules = json!({ "projects": { orchid.clone(): {
        "data": "private", "accounts": ["one:a"], "nodes": ["node-a"],
    }}});
    let book = Rulebook::new(Loaded::of(Ok(Some(rules.to_string()))));
    let who = |cwd: &str, account: &str| Who {
        cwd: Some(cwd.into()),
        provider: account.split_once(':').map(|(p, _)| p.into()),
        account: Some(account.into()),
        ..Default::default()
    };

    // Its own task, with its words in all that is said of it.
    open(&w, P, &orchid, PRIVATE, book.class_of(&orchid));
    open(&w, T, &shop, "The queue stands still", book.class_of(&shop));
    assert_eq!(w.turn().len(), 2);
    let mut own = Chat::of(&w, P);
    own.did("cat plan.txt", PRIVATE, true);
    let n = Note {
        id: P.into(),
        kind: "fact".into(),
        text: PRIVATE.into(),
    };
    w.desk().note(&n, &json!(n), &w.worker(P)).unwrap();
    w.desk().done(P, None, PRIVATE, &w.worker(P)).unwrap();
    let private = w.task(P);
    assert_eq!(private.class, Some(Class::Private));

    // A session of the other project may not read it with another account, and
    // with the right one it is as private from then on.
    let mut other = Chat::of(&w, T);
    let read = Call {
        tool: "Read".into(),
        paths: vec![CallPath {
            path: format!("{orchid}/plan.txt"),
            deep: false,
        }],
        ..Default::default()
    };
    let no = book.judge(&who(&shop, "two:a"), &read);
    assert!(!no.decision.allowed() && no.seen.is_empty());
    assert!(!has(&format!("{no:?}"), PRIVATE));
    let yes = book.judge(&who(&shop, "one:a"), &read);
    assert!(yes.decision.allowed());
    let class = book.class_with(&who(&shop, "one:a"), &yes.seen);
    let session = other.id.clone();
    bound::raise(&w.data(), &session, class, &yes.seen).unwrap();
    other.used("Read", json!({ "file_path": "plan.txt" }), PRIVATE, true);
    let mut raised = who(&shop, "two:a");
    bound::read(&w.data(), &session).unwrap().on(&mut raised);
    assert!(!book.decide(&raised, &What::Send).allowed());

    // Whoever asks from the other project does not see that it is there.
    let project = |t: &Task| What::See {
        project: t.cwd.clone(),
    };
    let all = w.tasks.all().unwrap();
    let agent = who(&shop, "two:a");
    let seen: Vec<&Task> = all
        .iter()
        .filter(|t| book.decide(&agent, &project(t)).allowed())
        .collect();
    assert_eq!(seen.iter().map(|t| &*t.id).collect::<Vec<_>>(), [T]);
    let mut shown = json!(seen).to_string();
    let rows = seen.iter().flat_map(|t| w.records(&t.id));
    shown += &json!(rows.collect::<Vec<_>>()).to_string();
    shown += &w.brief(T);
    assert!(!has(&shown, PRIVATE) && !has(&shown, "orchid"), "{shown}");
    assert!(book
        .decide(&who(&orchid, "one:a"), &project(&private))
        .allowed());

    // No other account learns from it, the curator keeps none of its words.
    let of = [(session.clone(), bound::read(&w.data(), &session).unwrap())];
    let reader = who(&shop, "two:a");
    assert!(learn::may_read(&book, &reader, &orchid, &[]).is_err());
    assert!(learn::may_read(&book, &reader, &shop, &of).is_err());
    assert!(learn::may_read(&book, &reader, &shop, &[]).is_ok());
    let mut kept = Kept::default();
    let mut ended = private.clone();
    ended.attempt.as_mut().unwrap().role = Some(Default::default());
    ended.reviews.push(review::Review {
        id: "R1".into(),
        by: String::new(),
        session: String::new(),
        at_ms: 1,
        verdict: Verdict::Changes,
        tree: String::new(),
        findings: vec![Finding {
            text: PRIVATE.into(),
            blocks: true,
            proof: Proof::Place {
                file: "queue.txt".into(),
                line: 1,
            },
        }],
    });
    kept.ended(&ended, End::default());
    assert!(!has(&json!(kept).to_string(), PRIVATE));
    assert!(w.all.list(ItemKind::Learned).unwrap().is_empty());

    // Nor does it leave by a transfer, SYNC, a clone or an excerpt; and
    // whoever does not say where to gets nothing.
    let here = Here(&w);
    let read_it = json!([{ "session_id": session, "cwd": shop }]);
    let ways = [
        ("deck.transfer.export.start", json!({ "repo": orchid })),
        (
            "deck.transfer.export.start",
            json!({ "repo": shop, "sessions": read_it }),
        ),
        (
            "deck.harness.sync.get",
            json!({ "repos": [{ "key": "k", "root": orchid }] }),
        ),
        ("deck.archive.excerpt", json!({ "id": session })),
    ];
    for (method, params) in ways {
        let to = |node: &str, account: &str| {
            let mut p = params.clone();
            (p["to"], p["account"]) = (json!(node), json!(account));
            leaves(&book, method, &p, &here)
        };
        assert!(leaves(&book, method, &params, &here).is_err(), "{method}");
        let no = to("node-b", "two:a").unwrap_err();
        assert!(!has(&no, PRIVATE), "{method}");
        assert!(to("node-a", "one:a").is_ok(), "{method}");
    }

    // On disk its words are in its own files, the ledger and the transcripts.
    let own = format!("tasks/{P}");
    let mut found = 0;
    for (name, text) in files(&w.data()) {
        let may = [&*own, "ledger/", "sessions/"];
        let may = may.iter().any(|m| name.starts_with(m));
        assert!(may || !has(&text, PRIVATE), "{name}");
        found += usize::from(has(&text, PRIVATE));
    }
    assert!(found >= 4, "it was planted: {found}");
}
