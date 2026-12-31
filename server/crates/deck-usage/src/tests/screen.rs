//! What TELEMETRY is given for one task and over a change of the clocks (#212):
//! `src/fixtures/usage-task.json` is what the server really answers, and
//! `src/usage-task.test.ts` works the same out by hand from its calls.

use super::whose::one_task;
use super::*;

const FILE: &str = "../../../src/fixtures/usage-task.json";

/// The answer to the columns that begin at these times.
fn report(n: &Node, edges: &[&str]) -> Value {
    json!(n.edges(edges.iter().map(|t| at(t)).collect()))
}

/// A period of three days in Berlin, which changes its clocks on the second:
/// one call just before that day, one in its first second, one in its last
/// hour, three when the third begins.
fn over_a_change(before: &str, first: &str, last: &str, after: &str) -> Node {
    let n = Node::new();
    n.note(&[chat(MAIN, "main", at("2026-01-01T00:00:00Z"))]);
    let mut t = Talk::new("main", before);
    for (i, time) in [before, first, last, after, after, after]
        .iter()
        .enumerate()
    {
        // (A row stands a second after the one before.)
        t.at = at(time) - 1000 + i as u64;
        t.call(&format!("c{i}"));
    }
    n.session(MAIN, &t.text);
    n.pass(true);
    n
}

#[test]
fn what_the_screen_is_given_is_what_the_server_answers() {
    let n = one_task();
    // The day before the period: the data begin earlier, and it is in no sum.
    let earlier = "0000000e-0000-4000-8000-000000000000";
    n.note(&[chat(earlier, "main", at("2026-12-26T00:00:00Z"))]);
    let mut t = Talk::new("earlier", "2026-12-27T09:00:00Z");
    t.call("e1");
    n.session(earlier, &t.text);
    n.pass(true);
    let detail = |by| {
        let ask = DetailAsk {
            from: at("2026-12-28T00:00:00Z"),
            to: at("2026-12-31T00:00:00Z"),
            only: Where::default(),
            by,
            sort: Sort::Tokens,
            cursor: None,
            limit: None,
        };
        let d = Reports::default().detail(&n.store, &n.facts(), &ask, &NoNames, 0);
        json!(d.unwrap())
    };
    let ask = CallsAsk {
        from: at("2026-12-28T00:00:00Z"),
        to: at("2026-12-31T00:00:00Z"),
        only: Where::default(),
        cursor: None,
        limit: None,
    };
    let calls = Reports::default().calls(&n.store, &n.facts(), &ask, 0);
    let days = |hour: &str| ["28", "29", "30", "31"].map(|d| format!("2026-12-{d}T{hour}:00:00Z"));
    let in_zone = |hour| report(&n, &days(hour).each_ref().map(|t| t.as_str()));
    let spring = over_a_change(
        "2026-03-28T22:59:00Z",
        "2026-03-28T23:00:00Z",
        "2026-03-29T21:30:00Z",
        "2026-03-29T22:00:00Z",
    );
    let autumn = over_a_change(
        "2026-10-24T21:59:00Z",
        "2026-10-24T22:00:00Z",
        "2026-10-25T22:30:00Z",
        "2026-10-25T23:00:00Z",
    );
    let mut all = vec![
        ("report UTC", in_zone("00")),
        ("report Pacific/Honolulu", in_zone("10")),
        ("detail task", detail(By::Task)),
        ("detail session", detail(By::Session)),
        ("detail stage", detail(By::Stage)),
        ("calls", json!(calls.unwrap())),
        (
            "report Europe/Berlin spring",
            report(
                &spring,
                &[
                    "2026-03-27T23:00:00Z",
                    "2026-03-28T23:00:00Z",
                    "2026-03-29T22:00:00Z",
                    "2026-03-30T22:00:00Z",
                ],
            ),
        ),
        (
            "report Europe/Berlin autumn",
            report(
                &autumn,
                &[
                    "2026-10-23T22:00:00Z",
                    "2026-10-24T22:00:00Z",
                    "2026-10-25T23:00:00Z",
                    "2026-10-26T23:00:00Z",
                ],
            ),
        ),
    ];
    // The one thing that is made up anew for each store.
    let text = |v: &mut Value| {
        let id = v["store_id"].as_str().unwrap().to_string();
        v.to_string().replace(&id, "5f0c7e1a9b3d4c21")
    };
    let lines: Vec<_> = (all.iter_mut())
        .map(|(name, v)| format!("  \"{name}\": {}", text(v)))
        .collect();
    let now = format!("{{\n{}\n}}\n", lines.join(",\n"));
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(FILE);
    if std::env::var_os("DECK_WRITE_SAMPLES").is_some() {
        std::fs::write(&path, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    let read = |t: &str| serde_json::from_str::<Value>(t).unwrap_or_default();
    // (Not `assert_eq`: that would print both.)
    assert!(
        read(&kept) == read(&now),
        "the answers changed: run it with DECK_WRITE_SAMPLES=1, then src/usage-task.test.ts"
    );
}

#[test]
fn the_last_call_of_a_conversation_is_counted_when_it_ended_not_when_the_file_rests() {
    let n = Node::new();
    n.note(&[chat(MAIN, "main", at("2026-12-29T08:59:00Z"))]);
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.call("m1");
    n.session(MAIN, &t.text);
    n.pass(false);
    assert_eq!(f(&n.day().total, "calls"), Some(1));
    // Seen again with nothing new: not written twice.
    n.pass(false);
    assert_eq!(n.records().len(), 1);
    // It had more to say, and the one after it has no end yet.
    t.line("m1", Some("end_turn"), None);
    t.request("m2");
    t.line("m2", None, None);
    n.session(MAIN, &t.text);
    n.pass(false);
    let r = n.day();
    assert_eq!(
        (f(&r.total, "calls"), f(&r.total, "no_out")),
        (Some(1), Some(0))
    );
    assert_eq!(tokens(&r.total), [1, 10, 100, 1000]);
    n.pass(true);
    let r = n.day();
    assert_eq!(
        (f(&r.total, "calls"), f(&r.total, "no_out")),
        (Some(2), Some(1))
    );
}
