//! What the node is told of a run that is over: once, whatever became of it.

use super::*;

const TIME: Option<Why> = Some(Why::Time);
const EVENT: Option<Why> = Some(Why::Event);

type Told = (Option<Why>, bool, Out, u32);

/// What was told since the last time.
fn over(n: &Node) -> Vec<Ran> {
    std::mem::take(&mut n.host.over.lock().unwrap())
}

/// The same without the looks that found nothing.
fn told(n: &Node) -> Vec<Told> {
    let runs = over(n).into_iter().filter(|r| !r.look);
    runs.map(|r| (r.why, r.again, r.out, r.asked)).collect()
}

fn says(n: &Node, answer: Result<&str, AskError>) {
    let answer = answer.map(str::to_string);
    n.host.answers.lock().unwrap().push_back(answer);
}

fn later() -> Result<&'static str, AskError> {
    Err(AskError::Later {
        reason: "limit".into(),
        until_ms: None,
    })
}

fn broke() -> Result<&'static str, AskError> {
    Err(AskError::Failed("broke".into()))
}

/// A bot of events that takes what is there already.
fn events(n: &Node, change: impl FnOnce(&mut Value)) -> String {
    let mut s = spec();
    s["backfill"] = json!(true);
    change(&mut s);
    let id = n.started(s);
    over(n);
    id
}

#[test]
fn a_look_that_finds_nothing_asks_nobody_and_one_that_does_is_an_event() {
    let n = node();
    let id = events(&n, |_| {});
    n.after(0, &id);
    n.after(60, &id);
    let looks = over(&n);
    assert_eq!(looks.len(), 2);
    assert!(looks.iter().all(|r| r.look && r.asked == 0));
    assert_eq!(
        (looks[1].at_ms, looks[1].end_ms),
        (T0 + 60_000, T0 + 60_000)
    );
    assert_ne!(looks[0].who.run, looks[1].who.run);
    assert!(looks[0].who.token.is_empty());

    n.prints("check", vec![pr("a")], End::Exit(0));
    n.after(60, &id);
    let all = over(&n);
    let r = &all[..][0];
    assert_eq!((all.len(), r.look), (1, false));
    assert_eq!(
        (r.why, r.again, r.out, r.asked),
        (EVENT, false, Out::Confirmed, 1)
    );
    assert_eq!(r.done, ["acme/app#1@a:review"]);

    // The same event again is no work; [skip] is, for the model.
    n.after(60, &id);
    says(&n, Ok("[skip]"));
    n.prints("check", vec![pr("b")], End::Exit(0));
    n.after(60, &id);
    assert_eq!(told(&n), [(EVENT, false, Out::Nothing, 1)]);
}

#[test]
fn a_failed_write_and_its_repetition_are_two_runs_and_one_result() {
    let n = node();
    n.prints("act", vec![json!({ "error": "busy" })], End::Exit(75));
    let id = events(&n, |_| {});
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.after(0, &id);
    n.prints("act", vec![], End::Exit(0));
    n.after(10, &id);
    let all = over(&n);
    let is: Vec<Told> = all
        .iter()
        .map(|r| (r.why, r.again, r.out, r.asked))
        .collect();
    // Written again, not thought again.
    let twice = [
        (EVENT, false, Out::Failed, 1),
        (EVENT, true, Out::Confirmed, 0),
    ];
    assert_eq!(is, twice);
    assert_eq!((all[0].done.len(), all[1].done.len()), (0, 1));
}

#[test]
fn what_was_found_written_is_confirmed_too() {
    let n = node();
    let id = events(&n, |_| {});
    n.prints("act", vec![], End::Timeout);
    n.prints("check", vec![pr("a")], End::Exit(0));
    n.after(0, &id);
    n.after(60, &id);
    let last = [
        (EVENT, false, Out::Failed, 1),
        (EVENT, true, Out::Confirmed, 0),
    ];
    assert_eq!(told(&n), last);
}

#[test]
fn a_limit_a_source_that_says_when_and_a_source_that_is_away() {
    let n = node();
    let id = events(&n, |_| {});
    // The limit: Claude was not asked.
    n.prints("check", vec![pr("a")], End::Exit(0));
    says(&n, later());
    n.after(0, &id);
    assert_eq!(told(&n), [(EVENT, false, Out::Refused, 0)]);
    let wait = json!({ "error": "slow down", "retry_after_s": 100 });
    n.prints("act", vec![wait], End::Exit(75));
    n.after(60, &id);
    assert_eq!(told(&n), [(EVENT, false, Out::Waits, 1)]);

    n.prints("check", vec![], End::Exit(9));
    n.after(60, &id);
    assert_eq!(told(&n)[0], (TIME, false, Out::Failed, 0));
    let limit = json!({ "error": "later", "kind": "rate_limit" });
    n.prints("check", vec![limit], End::Exit(1));
    n.after(60, &id);
    assert_eq!(told(&n)[0].2, Out::Waits);
}

#[test]
fn of_several_events_the_worst_end_counts_and_every_result() {
    let n = node();
    let id = events(&n, |_| {});
    n.prints("check", vec![pr("a"), pr("b"), pr("c")], End::Exit(0));
    says(&n, Ok("fine"));
    says(&n, broke());
    says(&n, Ok("[skip]"));
    n.after(0, &id);
    let all = over(&n);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].out, all[0].asked), (Out::Failed, 3));
    assert_eq!(all[0].done, ["acme/app#1@a:review"]);
}

#[test]
fn a_limit_after_the_first_event_is_not_told_as_one_before_any_call() {
    let n = node();
    let id = events(&n, |_| {});
    n.prints("check", vec![pr("a"), pr("b")], End::Exit(0));
    says(&n, Ok("[skip]"));
    says(&n, later());
    n.after(0, &id);
    assert_eq!(told(&n), [(EVENT, false, Out::Stopped, 1)]);
}

#[test]
fn without_a_program_that_looks_or_writes_it_is_time_and_claude_s_word() {
    let n = node();
    let id = events(&n, |s| {
        s["work"] = json!({ "agent": { "prompt": "Say it." } });
        s["permissions"] = json!({});
        s["secrets"] = json!([]);
    });
    says(&n, broke());
    n.after(60, &id);
    n.after(10, &id);
    let all = told(&n);
    assert_eq!(all[0], (TIME, false, Out::Failed, 1));
    assert_eq!(all[1], (TIME, true, Out::Said, 1));
}

#[test]
fn a_whole_claude_confirms_nothing_by_itself() {
    let n = node();
    let id = whole_started(&n);
    over(&n);
    let is = |answer, s| {
        says(&n, answer);
        n.after(s, &id);
        told(&n)
    };
    assert_eq!(is(Ok("[skip]"), 0), [(TIME, false, Out::Nothing, 1)]);
    assert_eq!(is(Ok("answered two"), 60), [(TIME, false, Out::Said, 1)]);
    let wait = "[wait] the build; until 2100-01-01T00:00:00Z";
    assert_eq!(is(Ok(wait), 60), [(TIME, false, Out::Waits, 1)]);
    assert_eq!(is(later(), 60), [(TIME, false, Out::Refused, 0)]);
    assert_eq!(is(broke(), 60), [(TIME, false, Out::Failed, 1)]);
    // The next one makes up for it, and says so itself.
    assert_eq!(
        is(Ok("[failed] no room"), 60),
        [(TIME, true, Out::Failed, 1)]
    );
}

#[test]
fn the_day_s_calls_are_used_up_and_nobody_is_asked() {
    let n = node();
    let mut s = whole(&n.dir);
    s["limits"]["ai_per_day"] = json!(1);
    let id = n.made(s);
    n.call("approve", json!({ "id": id, "version": 1 }));
    n.settle(&id);
    n.call("start", json!({ "id": id }));
    n.after(0, &id);
    n.after(60, &id);
    let is = [(TIME, false, Out::Said, 1), (TIME, false, Out::Refused, 0)];
    assert_eq!(told(&n), is);
}

/// A session that does `then` once it works.
fn session(
    n: &Node,
    then: impl Fn(&AtomicBool) -> Result<String, AskError> + Send + Sync + 'static,
) {
    *n.host.session.lock().unwrap() = Some(Arc::new(move |w: &Whole, stop: &AtomicBool| {
        (w.on)(Sign::Working);
        then(stop)
    }));
}

#[test]
fn a_limit_in_the_middle_of_the_work_cuts_it() {
    let n = node();
    let id = whole_started(&n);
    session(&n, |_| later().map(str::to_string));
    n.after(0, &id);
    session(&n, |_| Ok("looked first".into()));
    n.after(60, &id);
    let is = [(TIME, false, Out::Stopped, 1), (TIME, true, Out::Said, 1)];
    assert_eq!(told(&n), is);
    // It never got as far as a tool, but had begun to answer.
    *n.host.session.lock().unwrap() = Some(Arc::new(|w: &Whole, _: &AtomicBool| {
        (w.on)(Sign::Cost(&json!({ "ai": 1, "out": 12 })));
        later().map(str::to_string)
    }));
    n.after(60, &id);
    assert_eq!(told(&n), [(TIME, false, Out::Stopped, 1)]);
}

#[test]
fn a_pause_the_end_of_the_server_and_a_bot_that_is_gone_stop_a_run() {
    let mut n = node();
    let id = whole_started(&n);
    let stopped = [(TIME, false, Out::Stopped, 1)];
    session(&n, waits_for);
    let begins = |n: &Node| {
        n.host.now.fetch_add(60_000, Ordering::Relaxed);
        n.e().tick(n.host.now_ms());
        for _ in 0..4000 {
            let now = n.e().goes_on_now(&id);
            if now.iter().any(|g| g.asked) {
                assert_eq!((now.len(), now[0].why, now[0].again), (1, TIME, false));
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("it never began");
    };
    begins(&n);
    n.call("pause", json!({ "id": id }));
    n.settle(&id);
    assert_eq!(told(&n), stopped);
    assert_eq!(n.e().goes_on_now(&id), []);

    let clean = |n: &Node| {
        // What was cut is told to the next one: here it is only in the way.
        let forget = |l: &mut Live| l.sessions.cut.clear();
        n.e().with(&id, forget).unwrap();
    };
    clean(&n);
    n.call("start", json!({ "id": id }));
    begins(&n);
    n.restart();
    assert_eq!(told(&n), stopped, "once, though it was found cut again");

    clean(&n);
    begins(&n);
    n.e().lock().remove(&id).unwrap().halt();
    for _ in 0..4000 {
        if !n.host.over.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(told(&n), stopped);
}

#[test]
fn an_error_of_the_node_itself_is_a_failure() {
    let n = node();
    let id = whole_started(&n);
    session(&n, |_| panic!("on purpose"));
    n.after(0, &id);
    assert_eq!(told(&n), [(TIME, false, Out::Failed, 1)]);
    assert!(n.get(&id)["reason"].as_str().unwrap().contains("its own"));
}

#[test]
fn what_an_earlier_life_left_is_told_with_what_was_known_of_it() {
    let mut n = node();
    let id = whole_started(&n);
    over(&n);
    n.e().shutdown();
    let file = n.dir.join(&id).join("runs.json");
    // The second one is of a server that did not note why it ran.
    let open = json!({ "open": [
        { "bot": id, "version": 1, "run": "a.1", "token": "t", "since_ms": T0 - 5000, "why": "answer", "again": true },
        { "bot": id, "version": 1, "run": "a.2", "token": "t", "since_ms": T0 },
    ] });
    std::fs::write(&file, open.to_string()).unwrap();
    n.restart();
    let all = over(&n);
    assert_eq!((all[0].why, all[0].again), (Some(Why::Answer), true));
    assert_eq!((all[0].out, all[0].asked), (Out::Stopped, 1));
    assert_eq!((all[0].at_ms, all[0].end_ms), (T0 - 5000, T0));
    assert_eq!((all[1].why, all[1].who.run.as_str()), (None, "a.2"));
    assert_eq!(all.len(), 2);
    n.restart();
    assert_eq!(over(&n), []);
}

#[test]
fn last_words_that_were_handed_over_are_the_end_of_a_run_an_earlier_life_left() {
    let mut n = node();
    let id = whole_started(&n);
    let who = RunRef {
        bot: id.clone(),
        version: 1,
        run: "a.1".into(),
        ..Default::default()
    };
    ledger::hand_over(n.e(), &who, 1, "answered two", &Value::Null);
    n.e().shutdown();
    let file = n.dir.join(&id).join("runs.json");
    let open = json!({ "open": [
        { "bot": id, "version": 1, "run": "a.1", "token": "t", "since_ms": T0, "why": "time" },
    ] });
    std::fs::write(&file, open.to_string()).unwrap();
    over(&n);
    n.restart();
    assert_eq!(told(&n), [(TIME, false, Out::Said, 1)]);
    assert_eq!(n.asked(), 0);
}

#[test]
fn a_task_is_an_event_until_the_time_it_waited_for_wakes_it() {
    let n = node();
    let mut s = whole(&n.dir);
    s["contract"] = json!(2);
    s["queue"] = json!({ "active": 1 });
    let id = queue_started(&n, s);
    let event = json!({ "key": "T-1", "title": "Look at the demo" });
    says(&n, Ok("[wait] the build; until 2027-01-15T08:01:00Z"));
    n.call("event", json!({ "id": id, "event": event }));
    n.settle(&id);
    assert_eq!(told(&n), [(EVENT, false, Out::Waits, 1)]);
    let key = (id.clone(), "T-1".to_string());
    assert_eq!(n.e().titles()[&key], "Look at the demo");

    says(&n, broke());
    n.after(61, &id);
    assert_eq!(told(&n), [(TIME, false, Out::Failed, 1)]);
    n.after(60, &id);
    assert_eq!(told(&n), [(EVENT, true, Out::Said, 1)]);
    // Its event is through; what it was called is still known.
    assert_eq!(n.e().titles()[&key], "Look at the demo");
}

#[test]
fn a_trial_that_asks_the_model_is_no_work_of_the_bot() {
    let n = node();
    n.prints("check", vec![pr("a")], End::Exit(0));
    let id = n.started(spec());
    let all = over(&n);
    assert_eq!(all.len(), 1);
    let service = (Some(Why::Service), Out::Said, 1);
    assert_eq!((all[0].why, all[0].out, all[0].asked), service);
    assert!(!all[0].who.run.is_empty() && all[0].done.is_empty());
    // One that only looks whether all is there asks nothing.
    whole_started(&n);
    assert_eq!(over(&n), []);
    assert_eq!(n.e().names()[&id], "PR Reviewer");
}

#[test]
fn a_bot_goes_by_its_last_name_also_when_it_is_gone() {
    let n = node();
    n.prints("check", vec![pr("a")], End::Exit(0));
    let id = events(&n, |_| {});
    n.after(0, &id);
    let change = json!({ "name": "Other" });
    let revision = n.get(&id)["revision"].clone();
    n.call(
        "update",
        json!({ "id": id, "revision": revision, "set": change }),
    );
    n.call("trial", json!({ "id": id, "version": 2, "apply": true }));
    n.settle(&id);
    assert_eq!(n.e().names()[&id], "Other");
    n.after(60, &id);
    n.call("delete", json!({ "id": id }));
    assert_eq!(n.e().names().len(), 1);
    assert_eq!(n.e().names().get("bot-nobody"), None);
}
