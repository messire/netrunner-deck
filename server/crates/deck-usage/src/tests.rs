mod bots;
mod screen;
mod whose;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use crate::facts::{Facts, Import, Line, Origin, Proc, Total};
use crate::figures::{Figures, Usages};
use crate::reader::{History, Reader};
use crate::record::{Kind, Record, Who};
use crate::recorder::Recorder;
use crate::report::{Names, Reports, Tally, REPLY_MAX};
use crate::stage::{self, From, Passed};
use crate::store::{Limits, Store};
use crate::wire::{By, CallsAsk, Cell, DetailAsk, Report, ReportAsk, Slice, Sort, Where, HEADER};
use crate::{ms_of, DAY_MS, QUARTER_MS};

/// One chat with a subagent, a clean end, a resume, and a second one that was
/// killed: a real one, without its texts.
const SESSION: &str = include_str!("../fixtures/session.jsonl");
const SUBAGENT: &str = include_str!("../fixtures/subagent.jsonl");
const SESS: &str = "00000001-0000-4000-8000-000000000000";
const OWNER: &str = "00000002-0000-4000-8000-000000000000";
const HAIKU: &str = "claude-haiku-5-5";
/// Stands in the fixtures wherever a conversation has a text or a path.
const MARKER: &str = "PLANTED-MARKER";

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

fn temp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("deck-usage-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A node: its transcripts, its store and one server.
struct Node {
    dir: PathBuf,
    store: Store,
    facts: Mutex<Facts>,
    history: History,
    now: u64,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn at(text: &str) -> u64 {
    ms_of(text).unwrap()
}

impl Node {
    fn new() -> Node {
        let dir = temp();
        std::fs::create_dir_all(dir.join("projects/-work")).unwrap();
        Node {
            store: Store::open(&dir.join("usage"), "one").unwrap(),
            dir,
            facts: Mutex::default(),
            history: History::default(),
            // (Long after the files were written.)
            now: 4_000_000_000_000,
        }
    }

    fn facts(&self) -> MutexGuard<'_, Facts> {
        self.facts.lock().unwrap()
    }

    fn note(&self, lines: &[Line]) {
        self.store.note(lines, at("2026-12-29T00:00:00Z")).unwrap();
        self.store.refresh(&mut self.facts()).unwrap();
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir.join("projects/-work").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn session(&self, sess: &str, text: &str) {
        self.write(&format!("{sess}.jsonl"), text);
    }

    fn subagent(&self, sess: &str, text: &str) {
        self.write(&format!("{sess}/subagents/agent-a.jsonl"), text);
    }

    /// A pass by a server that has just started. `now`: `quiet` or not.
    fn pass(&self, quiet: bool) {
        let now = if quiet { self.now } else { 0 };
        let limits = Limits {
            days: 100_000,
            ..Default::default()
        };
        let mut reader = Reader::open(&self.store, &self.dir.join("projects"), limits);
        reader
            .pass(
                &self.store,
                &self.facts,
                &self.history,
                None,
                now,
                &mut |_| true,
            )
            .unwrap();
    }

    fn report(&self, from: &str, to: &str) -> Report {
        self.edges(vec![at(from), at(to)])
    }

    fn edges(&self, edges: Vec<u64>) -> Report {
        let r = Reports::default()
            .report(
                &self.store,
                &self.facts(),
                &ReportAsk { edges },
                &NoNames,
                0,
            )
            .unwrap();
        adds_up(&r);
        r
    }

    fn day(&self) -> Report {
        self.report("2026-12-29T00:00:00Z", "2026-12-30T00:00:00Z")
    }

    fn records(&self) -> Vec<Record> {
        let days = self.store.days();
        days.iter().flat_map(|d| self.store.day(d).0).collect()
    }
}

fn f(cell: &Cell, name: &str) -> Option<u64> {
    cell[HEADER.iter().position(|h| *h == name).unwrap()]
}

/// `in, out, cr, cw`.
fn tokens(cell: &Cell) -> [u64; 4] {
    ["in", "out", "cr", "cw"].map(|n| f(cell, n).unwrap())
}

fn cell<'a>(slice: &'a Slice, key: &str) -> &'a Cell {
    let found = slice.rows.iter().find(|r| r.key == key);
    &found
        .unwrap_or_else(|| panic!("no {key} in {slice:?}"))
        .cell
}

fn keys(slice: &Slice) -> Vec<&str> {
    slice.rows.iter().map(|r| r.key.as_str()).collect()
}

/// Every column and every slice has the same sum.
fn adds_up(r: &Report) {
    let sum = |cells: Vec<Cell>, i: usize| cells.iter().filter_map(|c| c[i]).sum::<u64>();
    let g = &r.groups;
    let slices = [
        &g.nodes,
        &g.identities,
        &g.providers,
        &g.models,
        &g.consumers,
        &g.sources,
        &g.stages,
    ];
    for (i, name) in HEADER.iter().enumerate() {
        // (Rounded to millionths, each by itself.)
        let near = |n: u64| {
            n.abs_diff(r.total[i].unwrap_or(0)) <= if name.contains("est") { 40 } else { 0 }
        };
        assert!(near(sum(r.buckets.clone(), i)), "{name} by time");
        for s in slices {
            let cells = s.rows.iter().map(|r| r.cell);
            let all = cells.chain(s.other.iter().map(|o| o.cell)).collect();
            assert!(near(sum(all, i)), "{name} in {s:?}");
        }
    }
    let mut over =
        f(&r.overhead.known, "calls").unwrap() + f(&r.overhead.unknown, "calls").unwrap();
    over += g
        .stages
        .rows
        .iter()
        .filter(|r| r.key == "execution")
        .filter_map(|r| f(&r.cell, "calls"))
        .sum::<u64>();
    assert_eq!(Some(over), f(&r.total, "calls"));
}

fn usage(input: u64, out: u64, cr: u64, cw: u64) -> Usages {
    let f = Figures {
        input,
        out,
        cr,
        cw,
        cw1h: 0,
    };
    Usages::from([(HAIKU.to_string(), f)])
}

fn proc(sess: &str, n: u64, at: u64, base: Option<Usages>, settled: bool) -> Line {
    Line::Proc(Proc {
        key: format!("{sess}/e/{n}"),
        sess: Some(sess.into()),
        at,
        prov: None,
        who: Who {
            acct: Some("acct-a".into()),
            cons: Some("session".into()),
            ..Default::default()
        },
        base,
        settled,
    })
}

fn total(sess: &str, n: u64, seq: u64, at: u64, usage: Usages) -> Line {
    Line::Total(Total {
        key: format!("{sess}/e/{n}"),
        seq,
        at,
        usage,
        ..Default::default()
    })
}

/// The three processes of the fixture and what each said.
fn processes(killed_is_settled: bool) -> Vec<Line> {
    let t = |s: &str| at(&format!("2026-12-29T10:27:{s}Z"));
    vec![
        proc(SESS, 1, t("50.500"), Some(Usages::new()), true),
        total(SESS, 1, 5, t("51.680"), usage(1210, 18, 2715, 3821)),
        total(SESS, 1, 9, t("55.090"), usage(1216, 167, 15869, 9176)),
        proc(
            SESS,
            2,
            t("56.500"),
            Some(usage(1216, 167, 15869, 9176)),
            true,
        ),
        total(SESS, 2, 14, t("57.590"), usage(1218, 171, 22850, 9217)),
        proc(
            SESS,
            3,
            t("59.000"),
            Some(usage(1218, 171, 22850, 9217)),
            killed_is_settled,
        ),
        total(SESS, 3, 19, t("59.870"), usage(1220, 175, 29871, 9258)),
    ]
}

fn real() -> Node {
    let n = Node::new();
    n.session(SESS, SESSION);
    n.subagent(SESS, SUBAGENT);
    n.note(&processes(true));
    n
}

#[test]
fn a_chat_adds_up_to_what_claude_says_it_spent() {
    let n = real();
    n.pass(true);
    let r = n.day();
    assert_eq!(f(&r.total, "calls"), Some(6));
    assert_eq!(tokens(&r.total), [1220, 175, 29871, 9258]);
    let rest = r.coverage.rest.unwrap();
    assert_eq!(tokens(&rest), [1208, 14, 0, 0]);
    assert_eq!(f(&rest, "calls"), Some(0));
    // Its calls, their time and a price nobody knows are missing.
    for r in [&rest, &r.total] {
        assert_eq!((f(r, "more"), f(r, "no_ms")), (Some(1), Some(1)));
    }
    assert_eq!(f(&rest, "no_est"), Some(0));
    assert_eq!(f(&rest, "no_in"), Some(0));
    let mut strange = Record::new(Kind::Call, "rest/x".into(), 1);
    (strange.model, strange.input) = ("no-such-model".into(), Some(5));
    let t = Tally::of(&strange, true).cell();
    assert_eq!((f(&t, "no_est"), f(&t, "more")), (Some(1), Some(1)));
    assert_eq!(r.coverage.no_total, 0);
    assert_eq!((r.coverage.unsettled, r.coverage.history_gap), (None, None));
    // Nobody knows what the rest was: it is no overhead.
    assert_eq!(tokens(&r.overhead.unknown), [1208, 14, 0, 0]);
    assert_eq!(tokens(&r.overhead.known), [0; 4]);
    // On a subscription nothing is paid, and the estimate is none.
    assert_eq!(f(&r.total, "paid"), None);
    assert_eq!(f(&r.total, "no_paid"), Some(6));
    // Claude Code's own estimate of the same: 0.00092135 after one turn.
    let mut first = usage(1210, 18, 2715, 3821)[HAIKU];
    first.cw1h = 3821;
    assert_eq!(
        crate::price::estimate(HAIKU, &first, 100, true),
        Some(921_350)
    );
    assert_eq!(cell(&r.groups.marks, "resume")[4], Some(2));
}

#[test]
fn a_resume_after_a_kill_stays_beside_the_total() {
    let n = Node::new();
    n.session(SESS, SESSION);
    n.subagent(SESS, SUBAGENT);
    let mut lines = processes(false);
    // It began with more than its base says.
    lines.pop();
    lines.push(total(
        SESS,
        3,
        19,
        at("2026-12-29T10:27:59.870Z"),
        usage(1320, 175, 29871, 9258),
    ));
    n.note(&lines);
    n.pass(true);
    let r = n.day();
    assert_eq!(tokens(&r.coverage.unsettled.unwrap()), [100, 0, 0, 0]);
    assert_eq!(tokens(&r.total), [1220, 175, 29871, 9258]);
}

#[test]
fn cut_at_every_line_it_is_the_same() {
    let whole = real();
    whole.pass(true);
    let want = whole.day();
    let shown = |mut r: Report| {
        r.store_id = String::new();
        for g in &mut r.groups.nodes.rows {
            g.key = String::new();
        }
        r
    };
    let cuts: Vec<usize> = SESSION.match_indices('\n').map(|(i, _)| i + 1).collect();
    for cut in cuts {
        let n = Node::new();
        n.note(&processes(true));
        // (In the middle of the next line, too.)
        n.session(SESS, &SESSION[..(cut + 40).min(SESSION.len())]);
        n.pass(false);
        n.session(SESS, SESSION);
        n.subagent(SESS, &SUBAGENT[..cut.min(SUBAGENT.len())]);
        n.pass(false);
        n.subagent(SESS, SUBAGENT);
        n.pass(true);
        assert_eq!(shown(n.day()), shown(want.clone()), "cut at {cut}");
        assert_eq!(n.records().len(), 6, "each call once, cut at {cut}");
        // Read all over again, by a server that knows only the files.
        std::fs::remove_file(n.dir.join("usage/files.json")).unwrap();
        *n.facts() = Facts::default();
        let again = Node {
            store: Store::open(&n.dir.join("usage"), "two").unwrap(),
            dir: n.dir.clone(),
            facts: Mutex::default(),
            history: History::default(),
            now: n.now,
        };
        again.pass(true);
        assert_eq!(shown(again.day()), shown(want.clone()), "again {cut}");
    }
}

#[test]
fn no_text_and_no_path_is_kept() {
    let n = real();
    let mut rec = Recorder::new("r", Who::default(), 5);
    rec.hear(
        &json!({ "type": "assistant", "message": { "id": "m", "model": HAIKU,
        "content": [{ "type": "text", "text": MARKER }] } }),
        6,
    );
    rec.hear(
        &json!({ "type": "result", "result": MARKER, "modelUsage": {} }),
        7,
    );
    n.note(&rec.over());
    n.session(
        "00000009-0000-4000-8000-000000000000",
        &format!("{{ {MARKER}\n"),
    );
    n.pass(true);
    assert!(!n.records().is_empty());
    let mut files = 0;
    let mut dirs = vec![n.dir.join("usage")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
                continue;
            }
            files += 1;
            let text = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
            assert!(!text.contains(MARKER), "{:?}", e.path());
            assert!(!text.contains("-work"), "{:?}", e.path());
        }
    }
    assert!(files >= 5, "{files}");
}

// ---- made-up conversations --------------------------------------------------------

fn iso(ms: u64) -> String {
    let t = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap();
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

/// Lines of a transcript, each a second after the one before.
struct Talk {
    at: u64,
    n: usize,
    text: String,
    name: &'static str,
}

impl Talk {
    fn new(name: &'static str, from: &str) -> Talk {
        Talk {
            at: at(from),
            n: 0,
            text: String::new(),
            name,
        }
    }

    fn row(&mut self, mut v: Value) {
        self.at += 1000;
        self.n += 1;
        v["timestamp"] = json!(iso(self.at));
        if v["uuid"].is_null() && v["type"] != "api-request" {
            v["uuid"] = json!(format!("row-{}-{}", self.name, self.n));
        }
        self.text += &format!("{v}\n");
    }

    fn said(&mut self, uuid: &str) {
        self.row(json!({ "type": "user", "uuid": uuid, "message": { "content": MARKER } }));
    }

    fn request(&mut self, id: &str) {
        self.row(json!({ "type": "api-request", "id": format!("req-{id}") }));
    }

    fn line(&mut self, id: &str, stop: Option<&str>, agent: Option<&str>) {
        self.row(
            json!({ "type": "assistant", "requestRef": format!("req-{id}"),
            "attributionAgent": agent, "isSidechain": agent.is_some(),
            "message": { "id": id, "model": "claude-opus-5-6", "stop_reason": stop,
                "usage": { "input_tokens": 1, "output_tokens": 10,
                    "cache_read_input_tokens": 100, "cache_creation_input_tokens": 1000 } } }),
        );
    }

    fn call(&mut self, id: &str) {
        self.request(id);
        self.line(id, Some("end_turn"), None);
    }

    fn sub(&mut self, id: &str, agent: &str) {
        self.request(id);
        self.line(id, Some("end_turn"), Some(agent));
    }
}

const MAIN: &str = "0000000a-0000-4000-8000-000000000000";
const WORKER: &str = "0000000b-0000-4000-8000-000000000000";
const REVIEW: &str = "0000000c-0000-4000-8000-000000000000";

fn chat(sess: &str, cons: &str, from: u64) -> Line {
    let Line::Proc(mut p) = proc(sess, 1, from, None, false) else {
        unreachable!()
    };
    p.who.cons = Some(cons.into());
    Line::Proc(p)
}

fn pass_on(n: &Node, msg: &str, sess: &str, cons: &str, from: From, review: bool) -> Origin {
    let p = Passed {
        msg: msg.into(),
        sess: sess.into(),
        at: at("2026-12-29T09:00:00Z") + n.facts().since(sess).map_or(0, |_| 1),
        cons: cons.into(),
        from,
        review,
    };
    let o = stage::origin(&n.facts(), p);
    n.note(&[Line::Origin(o.clone())]);
    o
}

/// A task from Slack: MAIN, a worker with two kinds of subagents, a review and
/// its second round, the report to MAIN, the styled answer.
fn whole_task() -> Node {
    let n = Node::new();
    let begin = at("2026-12-29T08:59:00Z");
    n.note(&[
        chat(MAIN, "main", begin),
        chat(WORKER, "worker", begin),
        chat(REVIEW, "worker", begin),
    ]);
    pass_on(
        &n,
        "ask",
        MAIN,
        "main",
        From::Person(Some("slack".into())),
        false,
    );
    let by = || From::Agent(Some(MAIN.into()));
    pass_on(&n, "do", WORKER, "worker", by(), false);
    pass_on(&n, "look", REVIEW, "worker", by(), true);
    let again = pass_on(&n, "look-again", REVIEW, "worker", by(), false);
    assert_eq!(again.who.stage.as_deref(), Some("recheck"));
    pass_on(
        &n,
        "done",
        MAIN,
        "main",
        From::Signal(vec![WORKER.into(), REVIEW.into()]),
        false,
    );

    let mut main = Talk::new("main", "2026-12-29T09:00:00Z");
    main.said("ask");
    main.call("m1");
    // What Claude Code puts there itself goes on with the same task.
    main.said("a-notification");
    main.call("m2");
    main.said("done");
    main.call("m3");
    n.session(MAIN, &main.text);
    let mut worker = Talk::new("worker", "2026-12-29T09:01:00Z");
    worker.said("do");
    worker.call("w1");
    n.session(WORKER, &worker.text);
    let mut sub = Talk::new("sub", "2026-12-29T09:01:10Z");
    sub.said("inner");
    sub.sub("s1", "general-purpose");
    sub.sub("s2", "code-quality-reviewer");
    sub.sub("s3", "something-of-the-user");
    n.subagent(WORKER, &sub.text);
    let mut review = Talk::new("review", "2026-12-29T09:02:00Z");
    review.said("look");
    review.call("r1");
    review.said("look-again");
    review.request("lost");
    review.call("r2");
    n.session(REVIEW, &review.text);

    let who = Who {
        cons: Some("component/slack".into()),
        stage: Some("styling".into()),
        src: Some("slack".into()),
        task: Some("ask".into()),
        ..Default::default()
    };
    let mut styled = Recorder::new("s", who, at("2026-12-29T09:03:00Z"));
    let when = at("2026-12-29T09:03:05Z");
    styled.hear(
        &json!({ "type": "stream_event", "event": { "type": "message_start", "message": {
        "id": "p1", "model": HAIKU, "usage": { "input_tokens": 1, "output_tokens": 1,
            "cache_read_input_tokens": 100, "cache_creation_input_tokens": 1000 } } } }),
        when,
    );
    styled.hear(
        &json!({ "type": "stream_event", "event": { "type": "message_delta",
        "usage": { "output_tokens": 10 } } }),
        when,
    );
    styled.hear(
        &json!({ "type": "result", "duration_api_ms": 700, "modelUsage": { HAIKU: {
        "inputTokens": 1, "outputTokens": 10, "cacheReadInputTokens": 100,
        "cacheCreationInputTokens": 1000 } } }),
        when,
    );
    n.note(&styled.over());
    n
}

#[test]
fn a_task_with_nested_agents_a_second_review_and_a_bot_is_each_call_once() {
    let n = whole_task();
    n.pass(true);
    let r = n.day();
    assert_eq!(f(&r.total, "calls"), Some(10));
    assert_eq!(tokens(&r.total), [10, 100, 1000, 10000]);
    let calls = |s: &Slice, key: &str| f(cell(s, key), "calls").unwrap();
    let g = &r.groups;
    for (stage, of) in [
        ("messages", 2),
        ("coordination", 1),
        ("execution", 2),
        ("review", 2),
        ("recheck", 1),
        ("styling", 1),
        ("unknown", 1),
    ] {
        assert_eq!(calls(&g.stages, stage), of, "{stage}");
    }
    assert_eq!(calls(&g.consumers, "main"), 3);
    assert_eq!(calls(&g.consumers, "worker"), 6);
    assert_eq!(calls(&g.consumers, "component/slack"), 1);
    assert_eq!(keys(&g.sources), ["slack"]);
    assert_eq!(calls(&g.marks, "retry"), 1);
    assert_eq!(r.coverage.unlisted.requests, 1);
    assert_eq!(f(&r.overhead.known, "calls"), Some(7));
    assert_eq!(f(&r.overhead.unknown, "calls"), Some(1));

    // All of it is one task, and a retry is no call of its own.
    let ask = |by| DetailAsk {
        from: at("2026-12-29T00:00:00Z"),
        to: at("2026-12-30T00:00:00Z"),
        only: Where::default(),
        by,
        sort: Sort::Tokens,
        cursor: None,
        limit: None,
    };
    let detail = |a: DetailAsk| {
        Reports::default()
            .detail(&n.store, &n.facts(), &a, &NoNames, 0)
            .unwrap()
    };
    let tasks = detail(ask(By::Task));
    assert_eq!(tasks.rows.len(), 1);
    assert_eq!(
        (tasks.rows[0].key.as_str(), tasks.rows[0].cell),
        ("ask", r.total)
    );
    // Down to the agent, a page at a time.
    let mut agents = Vec::new();
    let mut a = ask(By::Agent);
    a.only.session = Some(WORKER.into());
    a.limit = Some(1);
    loop {
        let page = detail(a.clone());
        agents.extend(page.rows.into_iter().map(|r| r.key));
        a.cursor = page.next;
        if a.cursor.is_none() {
            break;
        }
    }
    let four = [
        "code-quality-reviewer",
        "general-purpose",
        "main",
        "something-of-the-user",
    ];
    assert_eq!(agents, four);

    // Read a second time, nothing changes.
    std::fs::remove_file(n.dir.join("usage/files.json")).unwrap();
    n.pass(true);
    assert_eq!(n.day(), r);

    let mut ids = Vec::new();
    let mut a = CallsAsk {
        from: at("2026-12-29T00:00:00Z"),
        to: at("2026-12-30T00:00:00Z"),
        only: Where::default(),
        cursor: None,
        limit: Some(3),
    };
    loop {
        let page = Reports::default()
            .calls(&n.store, &n.facts(), &a, 0)
            .unwrap();
        ids.extend(page.rows.into_iter().map(|c| c.id));
        a.cursor = page.next;
        if a.cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        ids,
        ["p1", "r2", "r1", "s3", "s2", "s1", "w1", "m3", "m2", "m1"]
    );
}

#[test]
fn a_call_over_midnight_whose_first_part_was_written_is_one_call() {
    let n = Node::new();
    n.note(&[chat(MAIN, "main", 1)]);
    let mut t = Talk::new("main", "2026-12-28T23:59:55Z");
    t.said("x");
    t.request("m1");
    t.line("m1", Some("tool_use"), None);
    let first = t.text.clone();
    n.session(MAIN, &first);
    n.pass(true);
    assert_eq!(n.records().len(), 1);
    // Another tool of the same message, on the next day.
    t.at += 10_000;
    t.line("m1", Some("tool_use"), None);
    t.call("m2");
    n.session(MAIN, &t.text);
    n.pass(true);
    assert_eq!(n.store.days().len(), 2);
    assert_eq!(n.records().len(), 3);
    let r = n.report("2026-12-28T00:00:00Z", "2026-12-29T00:00:00Z");
    assert_eq!(f(&r.total, "calls"), Some(1));
    assert_eq!(f(&r.total, "ms"), Some(12_000));
    assert_eq!(f(&n.day().total, "calls"), Some(1));
}

#[test]
fn what_is_not_known_is_null_and_counted() {
    let n = Node::new();
    n.note(&[chat(MAIN, "main", 1)]);
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    // Cut before its end, and no request to know its time from.
    t.line("m1", None, None);
    n.session(MAIN, &t.text);
    n.pass(true);
    let r = n.day();
    assert_eq!((f(&r.total, "out"), f(&r.total, "no_out")), (None, Some(1)));
    assert_eq!((f(&r.total, "ms"), f(&r.total, "est")), (None, None));
    assert_eq!((f(&r.total, "in"), f(&r.total, "cr")), (Some(1), Some(100)));
    assert_eq!(r.coverage.incomplete, 1);
    // A known one beside it: the sum, and that one is missing.
    t.call("m2");
    n.session(MAIN, &t.text);
    n.pass(true);
    let r = n.day();
    assert_eq!(
        (f(&r.total, "out"), f(&r.total, "no_out")),
        (Some(10), Some(1))
    );
    // A day without any call has no gap at all.
    let none = n.report("2026-12-20T00:00:00Z", "2026-12-21T00:00:00Z");
    assert_eq!(
        (f(&none.total, "out"), f(&none.total, "paid")),
        (Some(0), Some(0))
    );
    assert_eq!(none.coverage.from, r.coverage.from);
}

#[test]
fn a_kill_in_the_middle_of_a_turn_makes_no_false_rest() {
    let n = Node::new();
    let begin = at("2026-12-29T09:00:00Z");
    let all = |calls: u64| {
        let mut u = usage(calls + 50, 10 * calls, 100 * calls, 1000 * calls);
        let f = u.remove(HAIKU).unwrap();
        Usages::from([("claude-opus-5-6".to_string(), f)])
    };
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.said("x");
    t.call("m1");
    let told = t.at + 1;
    t.said("y");
    t.call("m2");
    n.session(MAIN, &t.text);
    let mut lines = vec![
        proc(MAIN, 1, begin, Some(Usages::new()), true),
        total(MAIN, 1, 3, told, all(1)),
    ];
    n.note(&lines);
    n.pass(true);
    let r = n.day();
    assert_eq!(tokens(&r.coverage.rest.unwrap()), [50, 0, 0, 0]);
    assert_eq!(r.coverage.no_total, 0, "it still runs");
    // The next one starts: this one never told what it spent at the end.
    lines = vec![proc(MAIN, 4, t.at + 10, None, false)];
    n.note(&lines);
    let r = n.day();
    assert_eq!(tokens(&r.coverage.rest.unwrap()), [50, 0, 0, 0]);
    assert_eq!(r.coverage.no_total, 1);
    assert_eq!(f(&r.total, "calls"), Some(2));
    // The same total again, by a replay: nothing new.
    n.note(&[total(MAIN, 1, 3, told + 5000, all(1))]);
    assert_eq!(n.day(), r);
    // Less than its calls: not usable, and never below zero.
    n.note(&[total(MAIN, 1, 4, told + 1, usage(0, 0, 0, 0)), {
        let mut u = all(1);
        u.values_mut().for_each(|f| f.cr = 1);
        total(MAIN, 1, 5, told + 2, u)
    }]);
    let r = n.day();
    assert_eq!((r.coverage.rest, r.coverage.no_total), (None, 2));
}

#[test]
fn a_rest_stands_where_it_was_told_and_the_past_stays() {
    let n = Node::new();
    let day = at("2026-12-28T00:00:00Z");
    n.session(MAIN, "");
    n.note(&[
        proc(MAIN, 1, day, Some(Usages::new()), true),
        total(MAIN, 1, 1, day + 1000, usage(100, 1, 0, 0)),
    ]);
    let past = |n: &Node| {
        n.report("2026-12-28T00:00:00Z", "2026-12-29T00:00:00Z")
            .total
    };
    let before = past(&n);
    n.note(&[total(MAIN, 1, 2, day + DAY_MS + 1000, usage(130, 2, 0, 0))]);
    assert_eq!(past(&n), before);
    assert_eq!(tokens(&n.day().total), [30, 1, 0, 0]);
}

#[test]
fn a_conversation_from_outside_counts_from_when_deck_took_it_up() {
    let n = Node::new();
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.call("before");
    n.session(MAIN, &t.text);
    n.pass(true);
    let r = n.day();
    assert_eq!((f(&r.total, "calls"), r.coverage.undecided), (Some(0), 1));
    n.note(&[chat(MAIN, "session", t.at + 1)]);
    t.call("after");
    n.session(MAIN, &t.text);
    n.pass(true);
    let r = n.day();
    assert_eq!((f(&r.total, "calls"), r.coverage.undecided), (Some(1), 0));
    // An older host said nothing of where its totals begin.
    n.note(&[total(MAIN, 1, 1, t.at + 5, usage(9000, 1, 1, 1))]);
    let r = n.day();
    assert_eq!((r.coverage.rest, r.coverage.no_total), (None, 1));
}

#[test]
fn an_old_conversation_shows_its_gap_beside_the_total() {
    let mut n = Node::new();
    n.session(SESS, SESSION);
    n.subagent(SESS, SUBAGENT);
    n.history.known = HashSet::from([SESS.to_string()]);
    n.pass(true);
    let r = n.day();
    assert_eq!(tokens(&r.total), [12, 161, 29871, 9258]);
    assert_eq!(tokens(&r.coverage.history_gap.unwrap()), [1208, 14, 0, 0]);
    assert_eq!(r.coverage.rest, None);
    assert_eq!(keys(&r.groups.identities), [OWNER]);
    assert_eq!(keys(&r.groups.stages), ["unknown"]);
}

#[test]
fn a_total_told_again_days_later_is_one_gap() {
    let mut n = Node::new();
    n.history.known = HashSet::from([MAIN.to_string()]);
    let mut t = Talk::new("main", "2026-12-27T09:00:00Z");
    let cost = |t: &mut Talk, input: u64| {
        t.row(
            json!({ "type": "cost-state", "modelUsage": { "claude-opus-5-6": {
            "inputTokens": input, "outputTokens": 0, "cacheReadInputTokens": 0,
            "cacheCreationInputTokens": 0 } } }),
        );
    };
    t.call("m1");
    cost(&mut t, 101);
    n.session(MAIN, &t.text);
    n.pass(true);
    t.at = at("2026-12-29T09:00:00Z");
    t.call("m2");
    cost(&mut t, 152);
    n.session(MAIN, &t.text);
    n.pass(true);
    let r = n.report("2026-12-27T00:00:00Z", "2026-12-30T00:00:00Z");
    assert_eq!(f(&r.total, "calls"), Some(2));
    assert_eq!(tokens(&r.coverage.history_gap.unwrap()), [150, 0, 0, 0]);
}

#[test]
fn what_came_with_a_moved_conversation_is_the_other_nodes() {
    let (a, b) = (Node::new(), Node::new());
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.said("x");
    t.call("a1");
    let moved = |n: &Node, t: &Talk| {
        let last: Value = serde_json::from_str(t.text.lines().last().unwrap()).unwrap();
        n.note(&[Line::Import(Import {
            sess: MAIN.into(),
            last: last["uuid"].as_str().map(str::to_string),
            last_at: t.at,
            at: t.at + 1,
        })]);
        n.session(MAIN, &t.text);
        n.note(&[proc(MAIN, t.at, t.at + 1, None, false)]);
    };
    a.note(&[proc(MAIN, 1, 1, None, false)]);
    a.session(MAIN, &t.text);
    a.pass(true);
    moved(&b, &t);
    b.pass(true);
    assert_eq!(f(&b.day().total, "calls"), Some(0));
    t.call("b1");
    b.session(MAIN, &t.text);
    b.pass(true);
    moved(&a, &t);
    a.pass(true);
    t.call("a2");
    a.session(MAIN, &t.text);
    a.pass(true);
    // And to B again: what A did meanwhile is not B's.
    moved(&b, &t);
    b.pass(true);
    t.call("b2");
    b.session(MAIN, &t.text);
    b.pass(true);
    let (ra, rb) = (a.day(), b.day());
    // Four calls, each on the node it was made on.
    assert_eq!((f(&ra.total, "calls"), ra.coverage.foreign), (Some(2), 1));
    // (a1 is from before B had the conversation at all.)
    assert_eq!((f(&rb.total, "calls"), rb.coverage.foreign), (Some(2), 1));
}

#[test]
fn a_fork_repeats_no_call_whichever_is_read_first() {
    for swap in [false, true] {
        let n = Node::new();
        n.note(&[chat(MAIN, "session", 1), chat(WORKER, "session", 1)]);
        let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
        t.call("m1");
        let mut fork = Talk::new("main", "2026-12-29T09:00:00Z");
        fork.call("m1");
        fork.call("f2");
        let both = [(MAIN, &t.text), (WORKER, &fork.text)];
        for i in if swap { [1, 0] } else { [0, 1] } {
            n.session(both[i].0, both[i].1);
            n.pass(true);
        }
        let r = n.day();
        assert_eq!(f(&r.total, "calls"), Some(2));
        let ask = DetailAsk {
            from: at("2026-12-29T00:00:00Z"),
            to: at("2026-12-30T00:00:00Z"),
            only: Where::default(),
            by: By::Session,
            sort: Sort::Calls,
            cursor: None,
            limit: None,
        };
        let d = Reports::default()
            .detail(&n.store, &n.facts(), &ask, &NoNames, 0)
            .unwrap();
        let of: Vec<_> = d.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(of, [MAIN, WORKER]);
    }
}

#[test]
fn a_run_without_a_transcript_is_recorded_from_its_stream() {
    let start = |id: &str| {
        json!({ "type": "stream_event", "event": { "type": "message_start", "message": {
            "id": id, "model": HAIKU,
            "usage": { "input_tokens": 2, "output_tokens": 4, "cache_read_input_tokens": 10,
                "cache_creation_input_tokens": 0 } } } })
    };
    let delta = |out: u64| {
        json!({ "type": "stream_event", "event": { "type": "message_delta",
            "usage": { "output_tokens": out } } })
    };
    let result = |input: u64, ms: u64| {
        json!({ "type": "result", "duration_api_ms": ms, "modelUsage": { HAIKU: {
            "inputTokens": input, "outputTokens": 200, "cacheReadInputTokens": 20,
            "cacheCreationInputTokens": 0 } } })
    };
    let who = Who {
        cons: Some("construct/b".into()),
        stage: Some("monitoring".into()),
        ..Default::default()
    };
    let noon = at("2026-12-29T12:00:00Z");
    let two = Node::new();
    let other = Store::open(&two.dir.join("usage"), "two").unwrap();
    assert_eq!(other.id(), two.store.id());

    let mut r = Recorder::new("1", who.clone(), noon);
    r.hear(&start("c1"), noon + 1);
    let agent = json!({ "type": "assistant", "message": { "id": "c1", "model": HAIKU,
        "content": [{ "type": "tool_use", "name": "Agent" }] } });
    r.hear(&agent, noon + 2);
    r.hear(&delta(50), noon + 3);
    r.hear(&start("c2"), noon + 4);
    r.hear(&delta(60), noon + 5);
    r.hear(&result(500, 900), noon + 6);
    two.note(&r.over());
    // Another server of the same user, cut before its end.
    let mut r = Recorder::new("2", who, noon);
    r.hear(&start("c3"), noon + 1);
    other.note(&r.over(), noon).unwrap();
    two.store.refresh(&mut two.facts()).unwrap();

    let r = two.day();
    assert_eq!(
        (f(&r.total, "calls"), f(&r.total, "more")),
        (Some(3), Some(1))
    );
    assert_eq!(
        (f(&r.total, "in"), f(&r.total, "out")),
        (Some(502), Some(200))
    );
    assert_eq!(
        f(&r.total, "no_out"),
        Some(1),
        "the cut one had only a placeholder"
    );
    assert_eq!(
        (f(&r.total, "ms"), f(&r.total, "rest_ms")),
        (Some(900), Some(900))
    );
    assert_eq!(f(&r.total, "no_ms"), Some(1));
    assert_eq!(r.coverage.no_total, 1);
    // The rest of a run is work of that run.
    assert_eq!(keys(&r.groups.stages), ["monitoring"]);
    assert_eq!(keys(&r.groups.consumers), ["construct/b"]);

    // Another provider's, with its rest.
    let n = Node::new();
    let mut r = Recorder::new("4", Who::default(), noon).of("made-up");
    r.hear(&start("made-up:t/1"), noon + 1);
    r.hear(&start("made-up:t/2"), noon + 2);
    r.hear(&result(500, 900), noon + 3);
    n.note(&r.over());
    let r = n.day();
    assert_eq!(f(&r.total, "calls"), Some(2));
    assert!(f(&r.total, "rest") > Some(0));
    assert_eq!(keys(&r.groups.providers), ["made-up"]);

    let mut one = Recorder::new("3", Who::default(), noon);
    one.hear(&start("c9"), noon);
    one.hear(&delta(5), noon);
    one.hear(&result(2, 700), noon);
    let ms = one.over().into_iter().find_map(|l| match l {
        Line::Call(r) => r.ms,
        _ => None,
    });
    assert_eq!(ms, Some(700));
}

#[test]
fn days_of_any_zone_and_long_names_fit_one_reply() {
    let n = Node::new();
    let noon = at("2026-03-29T12:00:00Z");
    let lines: Vec<Line> = (0..600u64)
        .map(|i| {
            let mut r = Record::new(Kind::Call, format!("c{i}"), noon - DAY_MS + i * 300_000);
            r.prov = "claude".into();
            r.model = format!("claude-model-with-a-long-name-{}", i % 70);
            r.who.cons = Some(format!(
                "construct/a-bot-with-a-rather-long-name-{}",
                i % 90
            ));
            r.who.acct = Some(format!("aaaaaaaa-0000-4000-8000-{:012}", i % 60));
            r.who.src = Some(format!("a-source-nobody-thought-of-{}", i % 50));
            r.who.stage = Some(["execution", "review"][i as usize % 2].into());
            (r.input, r.out) = (Some(987_654_321), Some(1_234_567));
            (r.cr, r.cw) = (Some(98_765_432_101), Some(3_456_789_012));
            Line::Call(Box::new(r))
        })
        .collect();
    n.note(&lines);
    // Berlin puts its clocks forward on the 29th: 23 hours.
    let r = n.edges(vec![
        at("2026-03-27T23:00:00Z"),
        at("2026-03-28T23:00:00Z"),
        at("2026-03-29T22:00:00Z"),
        at("2026-03-30T22:00:00Z"),
    ]);
    let by_day: Vec<_> = r.buckets.iter().map(|b| f(b, "calls").unwrap()).collect();
    assert_eq!(by_day, [132, 276, 192]);
    let edges = (0..=93)
        .map(|i| at("2026-01-01T00:00:00Z") + i * DAY_MS)
        .collect();
    let r = n.edges(edges);
    let size = serde_json::to_string(&r).unwrap().len();
    assert!(size <= REPLY_MAX, "{size}");
    assert!(r.groups.consumers.other.is_some());
    let odd = ReportAsk {
        edges: vec![QUARTER_MS, QUARTER_MS * 2 + 1],
    };
    let no = Reports::default().report(&n.store, &n.facts(), &odd, &NoNames, 0);
    assert_eq!(no.unwrap_err().0, "invalid_params");
}

#[test]
fn old_days_and_old_notes_go() {
    let n = Node::new();
    let now = at("2026-12-29T00:00:00Z");
    let old = at("2025-06-01T00:00:00Z");
    let limits = Limits::default();
    let record = |at| Record::new(Kind::Call, format!("c{at}"), at);
    n.store
        .add(&[record(old), record(now)], old, limits)
        .unwrap();
    for at in [old, now] {
        let o = Origin {
            msg: MAIN.into(),
            sess: MAIN.into(),
            at,
            ..Default::default()
        };
        n.store.note(&[Line::Origin(o)], at).unwrap();
        let look = crate::bots::Counter::new(1).look("bot-demo", at);
        let look = crate::bots::Note::Looks(look);
        n.store.note_bots(&[look], at).unwrap();
    }
    n.store.clean(now, limits).unwrap();
    assert_eq!(n.store.days(), ["2026-12-29"]);
    let notes = |part| std::fs::read_dir(n.dir.join(part)).unwrap().count();
    assert_eq!((notes("usage/runs"), notes("usage/bots")), (1, 1));
    // Read again from its beginning, an old transcript brings none back.
    n.store.add(&[record(old)], now, limits).unwrap();
    assert_eq!(n.store.days(), ["2026-12-29"]);
    let small = Limits { bytes: 1, ..limits };
    n.store.clean(now, small).unwrap();
    assert_eq!(n.store.days(), Vec::<String>::new());
}

#[test]
fn one_reads_and_a_cut_line_is_ended() {
    let n = Node::new();
    let held = n.store.lock().unwrap();
    assert!(held.is_some());
    assert!(n.store.lock().unwrap().is_none());
    drop(held);
    assert!(n.store.lock().unwrap().is_some());
    let limits = Limits::default();
    let when = at("2026-12-29T00:00:00Z");
    let file = n.dir.join("usage/calls/2026-12-29.jsonl");
    n.store
        .add(&[Record::new(Kind::Call, "a".into(), when)], when, limits)
        .unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("{\"id\":\"cut");
    std::fs::write(&file, text).unwrap();
    n.store
        .add(&[Record::new(Kind::Call, "b".into(), when)], when, limits)
        .unwrap();
    let (records, bad) = n.store.day("2026-12-29");
    assert_eq!((records.len(), bad), (2, 1));
}

#[test]
fn a_reader_told_to_stop_goes_on_later() {
    let n = whole_task();
    let mut reader = Reader::open(
        &n.store,
        &n.dir.join("projects"),
        Limits {
            days: 100_000,
            ..Default::default()
        },
    );
    for i in 1..=5 {
        let mut stop = |_: Duration| false;
        let pass = reader
            .pass(&n.store, &n.facts, &n.history, None, n.now, &mut stop)
            .unwrap();
        assert_eq!(pass.status.importing, i < 5, "{i}");
    }
    assert_eq!(f(&n.day().total, "calls"), Some(10));
}

/// A server that goes on: 20 answers in a minute, each read on its own.
/// Returns how often it wrote down how far it is.
fn goes_on(n: &Node, reader: &mut Reader, lines: &[&str]) -> usize {
    let index = n.dir.join("usage/files.json");
    let one = HashSet::from([SESS.to_string()]);
    let mut text = String::new();
    let mut writes = 0;
    for (i, line) in lines.iter().enumerate() {
        text.push_str(line);
        n.session(SESS, &text);
        // Whatever is written now has another text.
        let _ = std::fs::rename(&index, index.with_extension("before"));
        let now = i as u64 * 60_000 / lines.len() as u64;
        reader
            .pass(&n.store, &n.facts, &n.history, Some(&one), now, &mut |_| {
                true
            })
            .unwrap();
        if index.is_file() {
            writes += 1;
        } else {
            let _ = std::fs::rename(index.with_extension("before"), &index);
        }
    }
    writes
}

fn reader(n: &Node) -> Reader {
    let limits = Limits {
        days: 100_000,
        ..Default::default()
    };
    Reader::open(&n.store, &n.dir.join("projects"), limits)
}

fn marks(n: &Node) -> Vec<String> {
    let all: Value = n.store.load("files.json");
    let files = all["files"].as_object();
    files.map_or(Vec::new(), |f| f.keys().cloned().collect())
}

#[test]
fn a_busy_minute_writes_the_index_twice_at_most_and_a_crash_loses_no_sum() {
    let want = real();
    want.pass(true);
    let n = Node::new();
    n.note(&processes(true));
    n.subagent(SESS, SUBAGENT);
    let lines: Vec<&str> = SESSION.split_inclusive('\n').collect();
    let mut first = reader(&n);
    let writes = goes_on(&n, &mut first, &lines);
    assert!(lines.len() >= 20 && (1..=2).contains(&writes), "{writes}");
    let before = std::fs::read_to_string(n.dir.join("usage/files.json")).unwrap();
    // A crash before that: the next server reads those lines once more.
    let sums = |n: &Node| {
        n.pass(true);
        n.day().total
    };
    assert_eq!(sums(&n), sums(&want));
    n.write("../../usage/files.json", &before);
    assert_eq!(sums(&n), sums(&want));
}

#[test]
fn what_was_not_written_down_is_with_the_next_pass_after_a_minute() {
    let n = real();
    let mut r = reader(&n);
    let one = HashSet::from([SESS.to_string()]);
    let mut pass = |now: u64| {
        r.pass(&n.store, &n.facts, &n.history, Some(&one), now, &mut |_| {
            true
        })
        .unwrap();
        std::fs::read_to_string(n.dir.join("usage/files.json")).unwrap()
    };
    n.session(SESS, &SESSION[..SESSION.len() / 2]);
    let old = pass(0);
    n.session(SESS, SESSION);
    assert_eq!(pass(59_000), old);
    let new = pass(60_000);
    assert_ne!(new, old);
    assert_eq!(pass(200_000), new);
}

#[test]
fn the_mark_of_a_transcript_goes_with_it_and_only_then() {
    let n = real();
    let gone = "00000008-0000-4000-8000-000000000000";
    let left = "00000009-0000-4000-8000-000000000000";
    for sess in [gone, left] {
        n.note(&[chat(sess, "session", at("2026-12-29T00:00:00Z"))]);
        n.session(sess, SESSION);
    }
    n.pass(true);
    let all = marks(&n);
    assert_eq!(all.len(), 4, "{all:?}");
    let projects = n.dir.join("projects");

    // The folder is not there just now, or is none.
    std::fs::rename(&projects, n.dir.join("away")).unwrap();
    n.pass(true);
    assert_eq!(marks(&n), all);
    std::fs::write(&projects, "").unwrap();
    n.pass(true);
    assert_eq!(marks(&n), all);
    std::fs::remove_file(&projects).unwrap();
    std::fs::rename(n.dir.join("away"), &projects).unwrap();

    std::fs::remove_file(projects.join(format!("-work/{gone}.jsonl"))).unwrap();
    let mut r = reader(&n);
    let one = HashSet::from([left.to_string()]);
    let mut pass = |only, go: bool| {
        r.pass(&n.store, &n.facts, &n.history, only, n.now, &mut |_| go)
            .unwrap()
    };
    pass(Some(&one), true);
    assert_eq!(
        marks(&n),
        all,
        "one conversation says nothing of the others"
    );
    pass(None, true);
    let now = marks(&n);
    assert_eq!(now.len(), 3);
    assert!(!now.iter().any(|k| k.starts_with(gone)), "{now:?}");

    // Deck forgot it long ago, but its file is there: it goes on from its mark.
    let mut later = Node::new();
    std::fs::remove_dir_all(&later.dir).unwrap();
    later.dir = n.dir.clone();
    later.store = Store::open(&n.dir.join("usage"), "two").unwrap();
    std::fs::remove_dir_all(n.dir.join("usage/runs")).unwrap();
    std::fs::create_dir_all(n.dir.join("usage/runs")).unwrap();
    later.pass(true);
    assert_eq!(marks(&n), now);
}

#[test]
fn an_index_from_before_is_gone_on_from() {
    let n = real();
    n.pass(true);
    let day = n.store.day_len("2026-12-29");
    let mut r = reader(&n);
    let pass = r
        .pass(&n.store, &n.facts, &n.history, None, n.now, &mut |_| true)
        .unwrap();
    assert_eq!((pass.read, n.store.day_len("2026-12-29")), (0, day));
}

#[test]
fn before_the_first_reading_nothing_looks_complete() {
    let n = real();
    let r = n.day();
    assert_eq!(
        (r.coverage.importing, f(&r.total, "calls")),
        (true, Some(0))
    );
    n.pass(true);
    assert!(!n.day().coverage.importing);
}

#[test]
fn a_base_is_only_proven_after_a_clean_end() {
    let dir = temp();
    let file = |text: &str| {
        let path = dir.join("t.jsonl");
        std::fs::write(&path, text).unwrap();
        path
    };
    let of = |p: &Path, cut| crate::base::of(Some(p), cut);
    assert_eq!(crate::base::of(None, false), (Some(Usages::new()), true));
    let end = SESSION.rfind("{\"type\":\"cost-state\"").unwrap();
    let clean = end + SESSION[end..].find('\n').unwrap() + 1;
    let (base, proven) = of(&file(&SESSION[..clean]), false);
    assert_eq!(base.unwrap()[HAIKU].input, 1218);
    assert!(proven);
    assert!(!of(&file(&SESSION[..clean]), true).1, "a rewind");
    // Killed after more calls.
    let (base, proven) = of(&file(SESSION), false);
    assert!(base.is_some() && !proven);
    // Killed in its first life.
    let mut t = Talk::new("main", "2026-12-29T09:00:00Z");
    t.said("x");
    assert_eq!(of(&file(&t.text), false), (Some(Usages::new()), true));
    t.call("m1");
    assert_eq!(of(&file(&t.text), false), (None, false));
    // The last end is far back.
    let far = format!(
        "{}{}",
        &SESSION[..clean],
        "{\"type\":\"x\"}\n".repeat(200_000)
    );
    assert!(of(&file(&far), false).1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn who_begins_what() {
    let n = Node::new();
    let person = || From::Person(Some("desktop".into()));
    let o = |msg: &str, sess: &str, cons: &str, from: From, review: bool| {
        let o = pass_on(&n, msg, sess, cons, from, review);
        let who = o.who;
        (
            who.task.unwrap(),
            who.stage.unwrap(),
            who.src.unwrap_or_default(),
        )
    };
    let is = |t: &str, st: &str, sr: &str| (t.to_string(), st.to_string(), sr.to_string());
    assert_eq!(
        o("a", MAIN, "main", person(), false),
        is("a", "coordination", "desktop")
    );
    let main = || From::Agent(Some(MAIN.into()));
    assert_eq!(
        o("b", WORKER, "worker", main(), false),
        is("a", "execution", "desktop")
    );
    // The user has moved on, but MAIN still works on the first message.
    n.facts().taken(MAIN, "a");
    o("c", MAIN, "main", person(), false);
    assert_eq!(
        o("d", REVIEW, "worker", main(), true),
        is("a", "review", "desktop")
    );
    n.facts().taken(MAIN, "c");
    assert_eq!(
        o("e", REVIEW, "worker", main(), false),
        is("c", "recheck", "desktop")
    );
    let both = From::Signal(vec![WORKER.into(), REVIEW.into()]);
    assert_eq!(
        o("f", MAIN, "main", both, false),
        is("shared", "coordination", "desktop")
    );
    assert_eq!(
        o("g", REVIEW, "worker", From::GoOn, false),
        is("c", "recheck", "desktop")
    );
    let bot = From::Bot {
        task: "bot/b/7".into(),
        by: Some("b/r".into()),
    };
    assert_eq!(
        o("h", SESS, "construct/b", bot, false),
        is("bot/b/7", "execution", "schedule")
    );
    // Who did not say through what stays unknown, not a source of its own.
    let silent = pass_on(&n, "i", SESS, "main", From::Person(None), false);
    assert_eq!(silent.who.src, None);
}
