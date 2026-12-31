//! One unusual piece of work, start to end: the queue of a shop stands still,
//! and the cause is not the one everybody guesses. Its program dies while it
//! makes a pull request, the server is new, an account is used up, another
//! provider finishes and a third session reviews. Then a like case, and one
//! that only looks like it. One line `ORCH {...}` for each criterion of #143.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use deck_agent::provider::Outcome;
use deck_catalog::item::Origin;
use deck_catalog::ops::{self, Agent, By as Asks};
use deck_catalog::resolve::{assign, resolved};
use deck_catalog::Disk;
use deck_constructs::secrets::clean;
use deck_constructs::turn::At;
use deck_usage::reader::{History, Reader};
use deck_usage::record::Who as Payer;
use deck_usage::recorder::Recorder;
use deck_usage::report::{Names, Reports};
use deck_usage::store::{Limits, Store};
use deck_usage::wire::ReportAsk;
use deck_work::apply::{fit, hand, Around, Fit};
use deck_work::effects::{once, Kind, State};
use deck_work::learn::{self, Cause, Event};
use deck_work::plan::{Plan, ReviewOf, Step};
use deck_work::review::{self, Finding, Proof, Said, Verdict};
use deck_work::task::{EffectSaid, Note, On, Open, RoleRef};
use serde_json::{json, Value};

use crate::world::{caller, Chat, Gate, NoSandbox, World, MIN, NOW};

const T: &str = "queue-1";
const FIX: &str = "queue-1/fix";
const CHECK: &str = "queue-1/check";
const ROLE: &str = "queue-doctor";

/// Says each criterion as a line of its own, and fails at the end.
#[derive(Default)]
struct Told(RefCell<Vec<String>>);

impl Told {
    fn say(&self, criterion: &str, ok: bool, what: &str) {
        let line = json!({ "criterion": criterion, "ok": ok, "with": "fake", "what": what });
        println!("ORCH {line}");
        if !ok {
            self.0.borrow_mut().push(criterion.into());
        }
    }
}

#[test]
fn every_provider_keeps_one_contract() {
    crate::contract::holds();
    let what = "claude, codex, gemini and demo: one end a turn, each question answered once, \
a lost turn is not called done, a conversation is opened again (recorded and made-up lines)";
    Told::default().say("A1.contract", true, what);
}

fn note(w: &World, id: &str, kind: &str, text: &str, more: Value) {
    let n = Note {
        id: id.into(),
        kind: kind.into(),
        text: text.into(),
    };
    let mut params = json!(n);
    let more = more.as_object().unwrap().clone();
    params.as_object_mut().unwrap().extend(more);
    w.desk().note(&n, &params, &w.worker(id)).unwrap();
}

fn open(w: &World, id: &str, cwd: &str, goal: &str, role: Option<&str>) {
    let o = Open {
        id: Some(id.into()),
        title: "Queue".into(),
        goal: goal.into(),
        accept: vec!["the queue moves".into()],
        cwd: Some(cwd.into()),
        role: role.map(Into::into),
        ..Default::default()
    };
    let user = Default::default();
    w.desk().open(&o, &user, None, None, None).unwrap();
}

/// The host of the repository: what was really made there.
#[derive(Default)]
struct Host(RefCell<Vec<String>>);

struct NoNames;
impl Names for NoNames {
    fn account(&self, _: &str) -> Option<String> {
        None
    }
    fn session(&self, _: &str) -> (Option<String>, Option<String>) {
        (None, None)
    }

    fn construct(&self, _: &str) -> Option<String> {
        None
    }

    fn bot_task(&self, _: &str, _: &str) -> Option<String> {
        None
    }
}

/// What a run cost, as its host notes it.
fn spent(w: &World, store: &Store, key: &str, cons: &str, stage: &str) {
    let who = Payer {
        cons: Some(cons.into()),
        stage: Some(stage.into()),
        src: Some("internal".into()),
        task: Some(T.into()),
        ..Default::default()
    };
    let at = NOW + 1000;
    let mut run = Recorder::new(key, who, at).of("demo");
    let usage = json!({ "input_tokens": 100, "output_tokens": 10 });
    let message = json!({ "id": key, "model": "demo-1", "usage": usage });
    let begins = json!({ "type": "message_start", "message": message });
    run.hear(&json!({ "type": "stream_event", "event": begins }), at);
    let ends = json!({ "type": "message_delta", "usage": { "output_tokens": 10 } });
    run.hear(&json!({ "type": "stream_event", "event": ends }), at);
    store.note(&run.over(), w.now.get()).unwrap();
}

#[test]
fn an_unusual_piece_of_work_from_its_first_line_to_what_it_teaches() {
    let told = Told::default();
    let mut w = World::new("whole", Vec::new());
    let shop = w.project("shop");
    let host = Host::default();

    // The policy lets this project push and make pull requests.
    let rules =
        json!({ "projects": { shop.clone(): { "effects": { "push": "allow", "pr": "allow" } } } });
    w.gate = Gate::of(Some(rules));

    // A role that whoever does the work makes for it.
    open(
        &w,
        T,
        &shop,
        "The queue stands still, nobody knows why",
        None,
    );
    w.turn();
    let agent = |task: &str| {
        Asks::Agent(Agent {
            task: Some(task.into()),
            project: Some("shop".into()),
            hidden: false,
        })
    };
    let roles = Disk::new(w.data().join("catalog"));
    let role = |method: &str, params: Value, by: &Asks| {
        let nobody = |_: &str| Vec::new();
        ops::call(
            &roles,
            method,
            &params,
            by,
            &nobody,
            ops::Clean {
                text: &|t| clean(t, &[]),
                secret: &|t| clean(t, &[]) != t,
            },
            NOW,
        )
        .unwrap()
    };
    let new = json!({ "id": ROLE, "role": { "purpose": "Finds out why a queue stands still",
        "instructions": "Look who writes before anything is restarted" } });
    role("create", new, &agent(FIX)).unwrap();
    let mine = assign(&w.all, ROLE, Some(FIX), Some("shop")).unwrap();
    let others_not = assign(&w.all, ROLE, Some("queue-2"), Some("shop")).is_err();
    let of = RoleRef {
        id: ROLE.into(),
        version: mine.version,
        hash: mine.hash.clone(),
    };
    w.ways.roles.borrow_mut().insert(ROLE.into(), of);

    let fix = Step {
        id: "fix".into(),
        task: "Find out why the queue stands still, and mend it".into(),
        role: Some(ROLE.into()),
        writes: true,
        ..Default::default()
    };
    let check = Step {
        id: "check".into(),
        task: "Is it the cause, and is it gone?".into(),
        review: Some(ReviewOf {
            of: "fix".into(),
            required: true,
        }),
        ..Default::default()
    };
    let plan = Plan {
        steps: vec![fix, check],
        ..Default::default()
    };
    let main = w.worker(T);
    let rev = w.task(T).rev;
    w.desk().plan(T, rev, plan, &main, &|_| Ok(())).unwrap();

    // The first program looks, guesses, and dies while it makes the PR.
    let begun = w.turn();
    assert_eq!(begun.len(), 1, "the review waits for what it is of");
    let first = begun[0].1.clone();
    let mut chat = Chat::of(&w, FIX);
    let private_words = "I think aloud: maybe the moon";
    chat.says(private_words);
    let stat = chat.did("queue stat", "2 writers", true);
    chat.did("queue restart", "still 2 writers", false);
    let first_session = chat.id.clone();
    note(&w, FIX, "fact", "queue stat shows 2 writers", json!({}));
    let guess = json!({ "data": { "rejected": true } });
    note(&w, FIX, "hypothesis", "The queue is only slow", guess);
    let tried = json!({ "way": "restart", "conditions": "as it was", "data": { "ok": false } });
    note(&w, FIX, "attempt", "A restart changes nothing", tried);
    let late = w.worker(FIX);
    let pr = json!({ "command": "gh pr create --repo acme/shop --head fix-queue --fill" });
    let make = |w: &World| {
        let t = w.task(FIX);
        let all = w.gate.judge(&caller(&t), "Bash", &pr).into_iter();
        let all = all.map(|(kind, target)| once::Begins {
            kind,
            target: Some(target),
        });
        let all: Vec<once::Begins> = all.collect();
        assert!(all.len() == 1 && all[0].kind == Kind::Pr, "{all:?}");
        let a = t.attempt.unwrap();
        once::begin(&w.tasks, FIX, &a.token, "Bash", "d", &all, NOW)?;
        host.0.borrow_mut().push("fix-queue".into());
        Ok::<(), String>(())
    };
    make(&w).unwrap();
    assert_eq!(chat.dies(), Outcome::Lost);

    // A new server finds the program gone. The next one is told what is known.
    w.restart();
    w.later(MIN);
    w.desk().loaded(|t| Some(t.id != FIX)).unwrap();
    let unknown = w.task(FIX).effects[0].state == State::Unknown;
    assert_eq!(w.turn().len(), 1);
    let brief = w.brief(FIX);
    let kept = [
        "queue stat shows 2 writers",
        "A restart changes nothing",
        "only slow",
    ];
    let knows = kept.iter().all(|k| brief.contains(k)) && !brief.contains(private_words);
    let refused = make(&w).unwrap_err();
    let asks_first = refused.contains("nobody knows whether");
    let n = w.task(FIX).attempt.unwrap();
    let before_limit = n.provider.clone();

    // Its account is used up: another provider goes on.
    let mut chat = Chat::of(&w, FIX);
    chat.ends(Outcome::Limit);
    let until = w.now.get() + 60 * MIN;
    let d = w.desk();
    d.stopped(&mut w.rests(), FIX, n.n, "limit", Some(until))
        .unwrap();
    let next = w.turn();
    let switched = next.len() == 1 && next[0].1 != before_limit;
    told.say(
        "A2.change-of-provider",
        switched && w.task(FIX).switches.len() == 1 && first != "demo" && knows,
        "after a dead program and a used up account another provider goes on by the brief: facts, \
ways and the wrong guess are in it, the talk is not",
    );
    let mut chat = Chat::of(&w, FIX);
    let look = EffectSaid {
        id: FIX.into(),
        effect: "E1".into(),
        done: true,
        proof: "the host lists fix-queue".into(),
    };
    w.desk().effect(&look, &w.worker(FIX)).unwrap();
    let there = make(&w).unwrap_err().contains("it is there already");
    let said = Note {
        id: FIX.into(),
        kind: "fact".into(),
        text: "I am still here".into(),
    };
    let too_late = w.desk().note(&said, &json!(said), &late);
    let too_late = too_late.is_err_and(|e| e.0 == "late");
    told.say(
        "A2.no-double-actions",
        unknown && asks_first && there && too_late && host.0.borrow().len() == 1,
        "a pull request cut in the middle is looked at before anything is made again: one is \
there; the attempt of before changes nothing any more",
    );

    // It finds the cause. The reviewer is another session, and has a point.
    let drain = chat.did("queue drain --one-writer", "0 left", true);
    let after = chat.did("queue stat", "1 writer, 0 left", true);
    chat.says("Two writers blocked it.");
    chat.ends(Outcome::Completed);
    let last_session = chat.id.clone();
    let way = json!({ "way": "drain", "conditions": "one writer", "data": { "ok": true } });
    note(&w, FIX, "attempt", "Emptied it with one writer", way);
    let fixed = Path::new(&shop).join("queue.txt");
    std::fs::write(&fixed, "one\n").unwrap();
    let done = |w: &World| {
        let by = w.worker(FIX);
        w.desk().done(FIX, None, "the queue moves", &by).unwrap()
    };
    let waits = done(&w).wait.is_some_and(|w| w.on == On::Review);
    let verdict = |w: &World, verdict, findings| {
        assert_eq!(w.turn()[0].0, CHECK);
        let now = review::tree(Path::new(&shop)).unwrap();
        let said = Said {
            id: FIX.into(),
            verdict,
            tree: now.clone(),
            findings,
        };
        w.desk().review(said, &w.worker(CHECK), &now).unwrap()
    };
    let finding = Finding {
        text: "nothing says that there is one writer".into(),
        blocks: true,
        proof: Proof::Place {
            file: "queue.txt".into(),
            line: 1,
        },
    };
    let back = verdict(&w, Verdict::Changes, vec![finding]);
    let reviewer = w.task(CHECK).attempt.unwrap().session;
    assert_eq!(w.turn()[0].0, FIX);
    let hears = w
        .brief(FIX)
        .contains("nothing says that there is one writer");
    std::fs::write(&fixed, "one\n# one writer\n").unwrap();
    done(&w);
    let t = verdict(&w, Verdict::Passed, Vec::new());
    let apart = ![&first_session, &last_session].contains(&&reviewer);
    told.say(
        "E2E.independent-review",
        waits && !back.at.over() && hears && t.at == At::Done && apart,
        "the work is done only when a session of another task passed the very state of the \
files; its finding went back once",
    );
    w.desk().done(T, None, "the queue moves", &main).unwrap();

    // What it teaches: one scripted answer, checked against the real calls.
    let records = w.records(FIX);
    let mut calls = Vec::new();
    for session in learn::sessions(&t, &records) {
        calls.extend(learn::calls(&w.transcript(&session), &session));
    }
    assert!(learn::worth(&t, &records, &[]).is_some());
    let at = |session: &str, id: &str| json!({ "session": session, "tool_use_id": id });
    let answer = json!({ "title": "A queue with two writers", "item": {
        "signs": ["queue stands still", "2 writers"],
        "facts": [{ "text": "two writers block it", "source": format!("{first_session}/{stat}") }],
        "hypotheses": ["It is only slow: wrong, a restart changed nothing"],
        "steps": [{ "text": "Empty it with one writer", "command": "queue drain --one-writer",
            "call": at(&last_session, &drain) }],
        "check": { "text": "One writer is left", "command": "queue stat", "call": at(&last_session, &after) },
    }});
    let ask = |_: &str, _: &str| Ok(answer.to_string());
    let event = Event {
        cause: Cause::Task { task: FIX.into() },
        goal: &t.goal,
        records: &records,
        calls: &calls,
        scope: "shop",
        outcome: t.result.clone(),
        text: None,
        origin: Origin::Agent { task: FIX.into() },
        secrets: &[],
    };
    let learnt = learn::learn(&w.all, &w.ledger, &event, &ask, &NoSandbox, NOW).unwrap();
    let id = learnt.item.unwrap_or_else(|| panic!("{:?}", learnt.why));

    // The role is the user's to take; then the next task has it too.
    let show = role("show", json!({ "id": ROLE }), &Asks::User).unwrap();
    let take = json!({ "id": ROLE, "revision": show["item"]["revision"], "version": mine.version });
    let taken = role("rollback", take, &Asks::User).unwrap();
    let interventions = 1;
    let again = assign(&w.all, ROLE, Some("queue-2"), Some("shop"));
    let again = again.is_ok_and(|r| r.hash == mine.hash);

    // A like case; both accounts are used up on the way.
    let learned = id.clone();
    let next_task = |id: &str, goal: &str, role: Option<&str>, fact: &str| {
        open(&w, id, &shop, goal, role);
        assert_eq!(w.turn().len(), 1);
        note(&w, id, "fact", fact, json!({}));
        let around = Around {
            lines: learn::lines(goal, &w.records(id), &[]),
            scope: Some("shop".into()),
        };
        let offers = learn::offered(&w.all, &agent(id));
        let (item, body) = offers.into_iter().find(|(i, _)| i.id == learned)?;
        let fits = fit(&body, &around);
        Some((item.active, hand(&body, &fits), fits))
    };
    w.later(120 * MIN);
    let like = next_task(
        "queue-2",
        "The queue stands still once more",
        Some(ROLE),
        "queue stat shows 2 writers",
    );
    let under = w.task("queue-2").attempt.unwrap().role;
    let under = under.is_some_and(|r| r.id == ROLE && r.hash == mine.hash);
    told.say(
        "A3.role-used-again",
        others_not && again && under,
        "a role an agent made is for its own task until the user takes it; then the attempt of \
the next one works under the very same",
    );
    let (version, words, fits) = like.expect("the item counts");
    let whole = fits == Fit::Whole && words.contains("queue drain --one-writer");
    let used = learn::takes_note("queue-2", &id, version, w.now.get());
    w.ledger.append(used, &[]).unwrap();
    let until = w.now.get() + 30 * MIN;
    for _ in 0..2 {
        let a = w.task("queue-2").attempt.unwrap();
        let d = w.desk();
        let mut rests = w.rests();
        d.stopped(&mut rests, "queue-2", a.n, "limit", Some(until))
            .unwrap();
        w.turn();
    }
    let waiting = w.task("queue-2");
    let stands =
        waiting.at == At::Waiting && waiting.wait.is_some_and(|w| w.until_ms == Some(until));
    w.later(29 * MIN);
    let early = w.turn().is_empty();
    w.later(2 * MIN);
    let goes = w.turn().iter().any(|(t, _)| t == "queue-2");
    told.say(
        "A2.goes-on-by-itself",
        stands && early && goes,
        "with every account used up the task waits until the time the limit names, then begins \
without anybody",
    );
    let end = |id: &str| {
        let by = w.worker(id);
        w.desk().done(id, None, "the queue moves", &by).unwrap()
    };
    end("queue-2");
    let uses = learn::taken(&w.records("queue-2"));
    assert_eq!(uses, [(id.clone(), version)]);
    learn::ended(&w.all, (&id, version), "queue-2", true, NOW).unwrap();
    told.say(
        "A3.item-used-again",
        whole,
        "what the first task taught is handed whole to one with the same signs, with the step \
that worked and the guess that was wrong",
    );

    // The control: it looks the same, and the cause is another.
    let other = next_task(
        "queue-3",
        "The queue stands still",
        None,
        "queue stat shows 1 writer, the disk is full",
    );
    let (_, words, fits) = other.expect("the item counts");
    let missing = Fit::Similar {
        missing: vec!["2 writers".into()],
    };
    told.say(
        "A3.control-case",
        fits == missing && words.contains("Only similar, missing: 2 writers"),
        "with another cause it is named as only similar, and what is missing is said; whether a \
model then keeps from the wrong conclusion only real runs show",
    );
    end("queue-3");

    // Back again: an item that fails, a role that was changed.
    for task in ["queue-4", "queue-5"] {
        learn::ended(&w.all, (&id, version), task, false, NOW).unwrap();
    }
    let gone = learn::offered(&w.all, &agent("queue-6")).is_empty();
    let edit = json!({ "id": ROLE, "revision": taken["item"]["revision"],
        "role": { "instructions": "Restart it" } });
    let edited = role("edit", edit, &Asks::User).unwrap();
    let changed = resolved(&w.all, ROLE, 0).unwrap().hash != mine.hash;
    let back =
        json!({ "id": ROLE, "revision": edited["item"]["revision"], "version": mine.version });
    role("rollback", back, &Asks::User).unwrap();
    let same = resolved(&w.all, ROLE, 0).unwrap().hash == mine.hash;
    told.say(
        "A3.rollback",
        gone && changed && same,
        "two failures take the item back; the role of before is the same to the byte",
    );

    // Nobody was asked anything; where the policy does not name pull requests
    // the same one is a question.
    let (calls, questions) = (w.gate.calls.get(), w.gate.asks.get());
    let silent = Gate::of(Some(json!({ "projects": { shop.clone(): {} } })));
    silent.judge(&caller(&w.task(FIX)), "Bash", &pr);
    told.say(
        "A2.no-questions",
        calls >= 7 && questions == 0 && silent.asks.get() == 1,
        "every call went through the policy, and it asks about none; without the rule for pull \
requests it asks",
    );

    // What it cost: made-up figures, real sorting.
    let store = Store::open(&w.data().join("usage"), "one").unwrap();
    spent(&w, &store, "work", "worker", "execution");
    spent(&w, &store, "look", "worker", "review");
    spent(&w, &store, "learn", "component/learning", "service");
    spent(&w, &store, "curate", "component/curator", "service");
    let facts = Mutex::default();
    let projects = w.dir.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    let mut reader = Reader::open(&store, &projects, Limits::default());
    let now = NOW + 60 * MIN;
    let history = History::default();
    let mut on = |_: std::time::Duration| true;
    reader
        .pass(&store, &facts, &history, None, now, &mut on)
        .unwrap();
    let asked = ReportAsk {
        edges: vec![NOW, NOW + 60 * MIN],
    };
    let facts = facts.lock().unwrap();
    let report = Reports::default().report(&store, &facts, &asked, &NoNames, now);
    let report = report.unwrap();
    let keys = |slice: &deck_usage::wire::Slice| {
        let of = |g: &deck_usage::wire::Group| (g.key.clone(), g.cell[1]);
        slice.rows.iter().map(of).collect::<BTreeSet<_>>()
    };
    let has = |of: &BTreeSet<(String, Option<u64>)>, key: &str, out| {
        of.contains(&(key.into(), Some(out)))
    };
    let (stages, payers) = (keys(&report.groups.stages), keys(&report.groups.consumers));
    told.say(
        "A4.costs-apart",
        has(&stages, "execution", 10)
            && has(&stages, "review", 10)
            && has(&stages, "service", 20)
            && has(&payers, "component/learning", 10)
            && has(&payers, "component/curator", 10)
            && report.overhead.known[1] == Some(30),
        "the report has the review, the learning and the curator apart from the work, and counts \
them as overhead (made-up figures)",
    );

    // The report of the run: numbers, no name, path or word of the work.
    let of = |t: &str| w.task(t);
    let end = json!({ "scenario": "one unusual task, one like it, one control case",
        "with": "fake", "tasks": 3, "attempts": of(FIX).attempt.unwrap().n,
        "changes_of_provider": of(FIX).switches.len() + of("queue-2").switches.len(),
        "reviews": of(FIX).reviews.len(), "pull_requests": host.0.borrow().len(),
        "calls": calls, "questions": questions, "user_interventions": interventions,
        "tokens_out": { "work": 10, "overhead": 30, "made_up": true } });
    println!("ORCH-REPORT {end}");
    let words = end.to_string();
    let none = [&*shop, "2 writers", "acme", "fix-queue", private_words];
    assert!(none.iter().all(|n| !words.contains(n)), "{words}");
    assert_eq!(of(T).at, At::Done);
    let failed = told.0.borrow();
    assert!(failed.is_empty(), "not ok: {failed:?}");
}
