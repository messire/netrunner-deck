//! What a bot's spend was for (#219): a made-up day of one bot, its sums
//! worked out by hand.

use super::*;
use crate::bots::{by, result, Counter, Looks, Note, Out, Run, Running, Why};
use crate::report::BOTS_MAX;
use crate::wire::{Bot, BotAsk, BotPart, Bots, BotsAsk, Group};
use std::collections::HashMap;

const BOT: &str = "bot-demo";
const OPUS: &str = "claude-opus-5-6";
/// Input, output, cache read and cache write of a call of [`Talk`]; at
/// Opus' prices 4,000 + 200,000 + 20,000 + 5,000,000 billionths of a USD.
const CALL: [u64; 4] = [1, 10, 100, 1000];
const CALL_USD: u64 = 5224;

struct Named;
impl Names for Named {
    fn account(&self, _: &str) -> Option<String> {
        None
    }
    fn session(&self, _: &str) -> (Option<String>, Option<String>) {
        (None, None)
    }
    fn construct(&self, bot: &str) -> Option<String> {
        (bot == BOT).then(|| "Demo reviewer".into())
    }
    fn bot_task(&self, bot: &str, key: &str) -> Option<String> {
        (bot == BOT && key == "dev/app#2").then(|| "Look at the demo".into())
    }
}

/// A time of the day the tests are about; `-`: of the day before.
fn on(time: &str) -> u64 {
    match time.strip_prefix('-') {
        Some(time) => at(&format!("2026-12-28T{time}:00Z")),
        None => at(&format!("2026-12-29T{time}:00Z")),
    }
}

/// The id the engine gives a run that begins then.
fn id(time: &str) -> String {
    format!("{:x}.7", on(time))
}

fn ran(time: &str, end: &str, why: Why, out: Out, ask: u32, done: &[&str]) -> Run {
    Run {
        bot: BOT.into(),
        run: id(time),
        v: 1,
        at: on(time),
        end: on(end),
        why: Some(why),
        again: false,
        out,
        ask,
        done: done.iter().map(|k| result(BOT, k)).collect(),
    }
}

/// `claude -p` for the run that began at `time`: its calls (id, model,
/// tokens) at `when`, and what its result says beyond them.
fn asks(
    run: Option<String>,
    key: Option<&str>,
    when: &str,
    calls: &[(&str, &str, [u64; 4])],
    beyond: u64,
    sub: bool,
) -> Vec<Line> {
    let who = Who {
        cons: Some(format!("construct/{BOT}")),
        task: Some(key.map_or(format!("bot/{BOT}"), |k| format!("bot/{BOT}/{k}"))),
        stage: Some("monitoring".into()),
        src: Some("schedule".into()),
        by: run,
        ..Default::default()
    };
    let mut r = Recorder::new(calls[0].0, who, on(when));
    let mut all = json!({});
    for (id, model, [input, out, cr, cw]) in calls {
        let usage = json!({ "input_tokens": input, "output_tokens": 1,
            "cache_read_input_tokens": cr, "cache_creation_input_tokens": cw });
        r.hear(
            &json!({ "type": "stream_event", "event": { "type": "message_start",
                "message": { "id": id, "model": model, "usage": usage } } }),
            on(when),
        );
        r.hear(
            &json!({ "type": "stream_event", "event": { "type": "message_delta",
                "usage": { "output_tokens": out } } }),
            on(when),
        );
        all[model] = json!({ "inputTokens": input + beyond, "outputTokens": out,
            "cacheReadInputTokens": cr, "cacheCreationInputTokens": cw });
    }
    if sub {
        let tool = json!([{ "type": "tool_use", "name": "Agent" }]);
        r.hear(
            &json!({ "type": "assistant", "message": { "content": tool } }),
            on(when),
        );
    }
    r.hear(
        &json!({ "type": "result", "duration_api_ms": 700, "modelUsage": all }),
        on(when),
    );
    r.over()
}

/// All that servers and `claude` wrote down of that day.
fn told() -> (Vec<Line>, Vec<Note>) {
    let mut lines = vec![chat(WORKER, &format!("construct/{BOT}"), on("09:09"))];
    let own = |time: &str| by(BOT, &id(time));
    let one = |id, model| (id, model, CALL);
    // An empty check that asked the model.
    lines.extend(asks(
        own("09:00"),
        None,
        "09:01",
        &[one("a1", OPUS)],
        0,
        false,
    ));
    // An event, with 5 tokens that no call names; it opened a session, below.
    lines.extend(asks(
        own("09:10"),
        Some("dev/app#1"),
        "09:11",
        &[one("b1", OPUS)],
        5,
        false,
    ));
    // Another one fails, and is tried again on two models, one without a price.
    let small = ("c1", HAIKU, [10, 20, 0, 0]);
    lines.extend(asks(
        own("09:20"),
        Some("dev/app#2"),
        "09:21",
        &[small],
        0,
        false,
    ));
    lines.extend(asks(
        own("09:40"),
        Some("dev/app#2"),
        "09:41",
        &[one("d1", OPUS), one("d2", "no-such-model")],
        0,
        false,
    ));
    // Over midnight: begun the day before, its call and its end are here.
    lines.extend(asks(
        own("-23:55"),
        Some("dev/app#0"),
        "00:05",
        &[one("e1", OPUS)],
        0,
        false,
    ));
    // Nobody said how this one ended; what its subagent spent is not listed.
    lines.extend(asks(
        own("10:00"),
        None,
        "10:01",
        &[one("f1", OPUS)],
        0,
        true,
    ));
    // It still goes on.
    lines.extend(asks(
        own("10:10"),
        None,
        "10:11",
        &[one("g1", OPUS)],
        0,
        false,
    ));
    // From before runs were named, and one that names another bot's.
    lines.extend(asks(None, None, "08:00", &[one("h1", OPUS)], 0, false));
    let other = by("bot-demo-2", &id("08:30"));
    lines.extend(asks(other, None, "08:31", &[one("i1", OPUS)], 0, false));

    let mut again = ran(
        "09:40",
        "09:42",
        Why::Event,
        Out::Confirmed,
        2,
        &["dev/app#2"],
    );
    again.again = true;
    let mut count = Counter::new(1);
    let looks = ["08:00", "08:01", "08:20"].map(|t| Note::Looks(count.look(BOT, on(t))));
    let runs = [
        ran("09:00", "09:02", Why::Time, Out::Nothing, 1, &[]),
        ran(
            "09:10",
            "09:12",
            Why::Event,
            Out::Confirmed,
            1,
            &["dev/app#1"],
        ),
        ran("09:20", "09:22", Why::Event, Out::Failed, 1, &[]),
        again,
        ran(
            "-23:55",
            "00:06",
            Why::Event,
            Out::Confirmed,
            1,
            &["dev/app#0"],
        ),
        ran("11:00", "11:00", Why::Time, Out::Refused, 0, &[]),
    ];
    (
        lines,
        runs.map(Note::Run).into_iter().chain(looks).collect(),
    )
}

/// The session the run of 09:10 opened: a call, one of its subagent, and one
/// after the user wrote there.
fn opened(n: &Node) {
    let cons = format!("construct/{BOT}");
    let from = From::Bot {
        task: format!("bot/{BOT}/dev/app#1"),
        by: by(BOT, &id("09:10")),
    };
    let person = From::Person(None);
    for (msg, time, from) in [("do", "09:12", from), ("user", "09:29", person)] {
        let passed = Passed {
            msg: msg.into(),
            sess: WORKER.into(),
            at: on(time),
            cons: cons.clone(),
            from,
            review: false,
        };
        let o = stage::origin(&n.facts(), passed);
        n.note(&[Line::Origin(o)]);
    }
    let mut t = Talk::new("worker", "2026-12-29T09:13:00Z");
    t.said("do");
    t.call("w1");
    let mut sub = Talk::new("sub", "2026-12-29T09:13:10Z");
    sub.said("inner");
    sub.sub("s1", "general-purpose");
    t.at = on("09:30");
    t.said("user");
    t.call("w2");
    n.session(WORKER, &t.text);
    n.subagent(WORKER, &sub.text);
}

fn day_of_a_bot() -> Node {
    let n = Node::new();
    let (lines, notes) = told();
    n.note(&lines);
    n.store.note_bots(&notes, on("12:00")).unwrap();
    n.store.refresh(&mut n.facts()).unwrap();
    opened(&n);
    n.pass(true);
    n
}

fn ask(n: &Node, from: &str, to: &str, bot: &str, running: &[Running]) -> Bot {
    let ask = BotAsk {
        from: at(from),
        to: at(to),
        bot: bot.into(),
    };
    let b = Reports::default()
        .bot(&n.store, &n.facts(), &ask, &Named, running, 0)
        .unwrap();
    // Always the consumer's own cell, and the parts are the whole.
    let r = n.report(from, to);
    let key = format!("construct/{bot}");
    let its = r.groups.consumers.rows.iter().find(|g| g.key == key);
    assert_eq!(b.total, its.map_or([Some(0); HEADER.len()], |g| g.cell));
    let parts = b.rows.iter().map(|r| r.cell).chain([b.untied]);
    let parts: Vec<Cell> = parts.collect();
    for (i, name) in HEADER.iter().enumerate() {
        let sum: u64 = parts.iter().filter_map(|c| c[i]).sum();
        assert_eq!(sum, b.total[i].unwrap_or(0), "{name}");
    }
    // Among all of them it is the same, field by field.
    let all = every(n, from, to, bot, running);
    match all.bots.iter().find(|o| o.bot == bot) {
        Some(one) => same(&all, one, &b),
        None => assert_eq!((b.rows.len(), b.looks, b.results), (0, 0, 0)),
    }
    b
}

fn every(n: &Node, from: &str, to: &str, bot: &str, running: &[Running]) -> Bots {
    let ask = BotsAsk {
        from: at(from),
        to: at(to),
    };
    let running = HashMap::from([(bot.to_string(), running.to_vec())]);
    Reports::default()
        .bots(&n.store, &n.facts(), &ask, &Named, &running, 0)
        .unwrap()
}

fn same(all: &Bots, one: &BotPart, b: &Bot) {
    let mut told = serde_json::to_value(one).unwrap();
    for (key, value) in serde_json::to_value(b).unwrap().as_object().unwrap() {
        let have = match key.as_str() {
            "v" => json!(all.v),
            "store_id" => json!(all.store_id),
            "now" => json!(all.now),
            "header" => json!(all.header),
            "since" => json!(all.since),
            key => told[key].take(),
        };
        assert_eq!(have, *value, "{key} of {}", b.bot);
    }
}

fn today(n: &Node) -> Bot {
    let running = [Running {
        run: id("10:10"),
        at: on("10:10"),
        why: Some(Why::Time),
        again: false,
        asked: true,
    }];
    let (from, to) = ("2026-12-29T00:00:00Z", "2026-12-30T00:00:00Z");
    ask(n, from, to, BOT, &running)
}

/// Runs, those that asked, calls, tokens and the estimate of a row.
fn row(b: &Bot, why: Option<Why>, again: bool, out: Out) -> (u64, u64, u64, [u64; 4], Option<u64>) {
    let is = |r: &&crate::wire::BotRow| (r.why, r.again, r.out) == (why, again, out);
    let r = b.rows.iter().find(is).unwrap();
    let calls = f(&r.cell, "calls").unwrap();
    (r.runs, r.asked, calls, tokens(&r.cell), f(&r.cell, "est"))
}

fn by_hand(b: &Bot) {
    let (time, event) = (Some(Why::Time), Some(Why::Event));
    let usd = Some(CALL_USD);
    assert_eq!(row(b, time, false, Out::Nothing), (1, 1, 1, CALL, usd));
    // The runs of 09:10 (its call, its rest, its session with a subagent) and
    // of the night before, which is counted there.
    assert_eq!(
        row(b, event, false, Out::Confirmed),
        (1, 1, 4, [9, 40, 400, 4000], Some(4 * CALL_USD + 20))
    );
    assert_eq!(
        row(b, event, false, Out::Failed),
        (1, 1, 1, [10, 20, 0, 0], Some(11))
    );
    // The model without a price is missing in the estimate, and said to be.
    assert_eq!(
        row(b, event, true, Out::Confirmed),
        (1, 1, 2, [2, 20, 200, 2000], usd)
    );
    let missing = |b: &Bot| f(&b.total, "no_est");
    assert_eq!(missing(b), Some(1));
    assert_eq!(row(b, None, false, Out::Unknown), (1, 1, 1, CALL, usd));
    assert_eq!(row(b, time, false, Out::Running), (1, 1, 1, CALL, usd));
    assert_eq!(
        row(b, time, false, Out::Refused),
        (1, 0, 0, [0; 4], Some(0))
    );
    assert_eq!(b.rows.len(), 7);
    // Before runs were named, another bot's, and what the user asked for.
    assert_eq!(f(&b.untied, "calls"), Some(3));
    assert_eq!(tokens(&b.untied), [3, 30, 300, 3000]);
    // A failed try and its repetition are one result.
    assert_eq!((b.results, b.looks), (3, 3));
    assert_eq!(f(&b.total, "calls"), Some(13));
    assert_eq!(
        f(&b.total, "more"),
        Some(2),
        "a rest, and a subagent's calls"
    );
    assert_eq!(b.since, Some(on("00:06")));
    assert_eq!(b.name.as_deref(), Some("Demo reviewer"));
}

#[test]
fn a_bot_s_day_is_what_was_worked_out_by_hand_however_often_it_is_read() {
    let n = day_of_a_bot();
    let first = today(&n);
    by_hand(&first);

    // The same lines again, in another server's file, and every transcript.
    let (lines, notes) = told();
    let other = Store::open(&n.dir.join("usage"), "two").unwrap();
    other.note(&lines, on("13:00")).unwrap();
    other.note_bots(&notes, on("13:00")).unwrap();
    std::fs::remove_file(n.dir.join("usage/files.json")).unwrap();
    *n.facts() = Facts::default();
    other.refresh(&mut n.facts()).unwrap();
    n.pass(true);
    let again = today(&n);
    by_hand(&again);
    assert_eq!(again, first);
}

#[test]
fn a_run_over_midnight_is_counted_once_and_paid_where_it_was_asked() {
    let n = day_of_a_bot();
    let before = ask(&n, "2026-12-28T00:00:00Z", "2026-12-29T00:00:00Z", BOT, &[]);
    let event = Some(Why::Event);
    assert_eq!(
        row(&before, event, false, Out::Confirmed),
        (1, 1, 0, [0; 4], Some(0))
    );
    assert_eq!((before.results, before.rows.len()), (0, 1));
    // Its cost and its result alone.
    let night = ask(&n, "2026-12-29T00:00:00Z", "2026-12-29T00:15:00Z", BOT, &[]);
    assert_eq!(
        row(&night, event, false, Out::Confirmed),
        (0, 0, 1, CALL, Some(CALL_USD))
    );
    assert_eq!(night.results, 1);
    // A bot nobody knows, and a time nothing was in.
    let (from, to) = ("2026-12-29T00:00:00Z", "2026-12-30T00:00:00Z");
    let none = ask(&n, from, to, "bot-gone", &[]);
    assert_eq!((none.name, none.rows.len(), none.results), (None, 0, 0));
}

#[test]
fn a_store_from_before_has_everything_untied_and_an_older_server_reads_the_new_one() {
    let n = Node::new();
    n.note(&asks(None, None, "08:00", &[("h1", OPUS, CALL)], 0, false));
    let old = today(&n);
    assert_eq!(old.untied, old.total);
    assert_eq!((old.since, old.results, old.looks), (None, 0, 0));
    // (The run its engine has is there all the same.)
    assert_eq!(old.rows.len(), 1);

    // What an older one takes its lines from has none it does not know.
    let n = day_of_a_bot();
    let runs = std::fs::read_dir(n.dir.join("usage/runs")).unwrap();
    for file in runs {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            let t = v["t"].as_str().unwrap();
            assert!(["call", "origin", "proc", "total", "import"].contains(&t));
        }
    }
    assert_eq!(n.day().coverage.bad_lines, 0);
}

#[test]
fn a_call_written_without_its_run_is_found_by_its_message_or_its_process() {
    let n = Node::new();
    let own = by(BOT, &id("09:00"));
    let mut lines = asks(own.clone(), None, "09:01", &[("a1", OPUS, CALL)], 0, false);
    for l in &mut lines {
        if let Line::Call(r) = l {
            r.who.by = None;
        }
    }
    n.note(&lines);
    let mut r = Record::new(Kind::Call, "w1".into(), on("09:02"));
    r.who.cons = Some(format!("construct/{BOT}"));
    r.msg = Some("do".into());
    r.input = Some(7);
    n.store.add(&[r], on("09:03"), Limits::default()).unwrap();
    n.note(&[Line::Origin(Origin {
        msg: "do".into(),
        sess: WORKER.into(),
        at: on("09:01"),
        who: Who {
            by: own,
            ..Default::default()
        },
        review: false,
    })]);
    let b = today(&n);
    assert_eq!(f(&b.untied, "calls"), Some(0));
    assert_eq!(row(&b, None, false, Out::Unknown).2, 2);
}

#[test]
fn names_are_looked_up_and_never_written_down() {
    let n = day_of_a_bot();
    let edges = vec![on("00:00"), on("12:00")];
    let mut reports = Reports::default();
    let facts = n.facts();
    let mut consumers = |names: &dyn Names| -> Vec<Group> {
        let ask = ReportAsk {
            edges: edges.clone(),
        };
        let r = reports.report(&n.store, &facts, &ask, names, 0).unwrap();
        r.groups.consumers.rows
    };
    // Called something else, or gone: the same row.
    let (named, plain) = (consumers(&Named), consumers(&NoNames));
    assert_eq!((named.len(), plain.len()), (1, 1));
    assert_eq!(named[0].name.as_deref(), Some("Demo reviewer"));
    assert_eq!(plain[0].name, None);
    assert_eq!(
        (&named[0].key, named[0].cell),
        (&plain[0].key, plain[0].cell)
    );

    let ask = DetailAsk {
        from: on("00:00"),
        to: on("12:00"),
        only: Where::default(),
        by: By::Task,
        sort: Sort::Tokens,
        cursor: None,
        limit: None,
    };
    let d = reports.detail(&n.store, &facts, &ask, &Named, 0).unwrap();
    let title = |key: &str| {
        let row = d.rows.iter().find(|r| r.key == key);
        row.unwrap_or_else(|| panic!("no {key}")).title.clone()
    };
    // (A source may have a `/` in its keys.)
    let titled = title("bot/bot-demo/dev/app#2");
    assert_eq!(titled.as_deref(), Some("Look at the demo"));
    assert_eq!(title("bot/bot-demo/dev/app#1"), None);
    assert_eq!(title("bot/bot-demo"), None);

    for part in ["runs", "bots", "calls"] {
        for file in std::fs::read_dir(n.dir.join("usage").join(part)).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("Demo reviewer") && !text.contains("Look at"));
            if part == "bots" {
                // What it did it for is only a hash there.
                assert!(!text.contains("dev/app"), "{text}");
            }
        }
    }
}

#[test]
fn looks_are_a_line_a_quarter() {
    let mut c = Counter::new(0xabc);
    for t in ["08:00", "08:05", "08:14"] {
        assert_eq!(c.over(on(t)), []);
        c.look(BOT, on(t));
    }
    c.look("bot-2", on("08:20"));
    let quarter = on("08:00") / QUARTER_MS;
    let line = Looks {
        bot: BOT.into(),
        id: format!("{quarter}.abc"),
        at: on("08:00"),
        n: 3,
    };
    assert_eq!(c.over(on("08:20")), [Note::Looks(line.clone())]);
    assert_eq!(c.over(on("08:29")), []);
    assert_eq!(c.over(u64::MAX).len(), 1);

    // The largest counts, in whatever order they are read; another life of
    // the server counts for itself.
    let mut facts = Facts::default();
    for (id, n) in [("1.a", 2), ("1.a", 5), ("1.a", 3), ("1.b", 4)] {
        facts.bots.take(Note::Looks(Looks {
            id: id.into(),
            n,
            ..line.clone()
        }));
    }
    assert_eq!(facts.bots.looks(BOT, on("08:00"), on("08:15")), 9);
}

#[test]
fn the_first_word_about_a_run_stays() {
    let mut facts = Facts::default();
    let said = ran("09:00", "09:02", Why::Event, Out::Confirmed, 1, &["k"]);
    let cut = ran("09:00", "10:00", Why::Event, Out::Stopped, 1, &[]);
    facts.bots.take(Note::Run(said.clone()));
    facts.bots.take(Note::Run(cut));
    assert_eq!(facts.bots.run(BOT, &said.run), Some(&said));
    assert_eq!(facts.bots.results(BOT, on("09:00"), on("09:15")), 1);
}

#[test]
fn a_chain_a_run_began_names_it_as_long_as_it_is_one() {
    let n = Node::new();
    let cons = format!("construct/{BOT}");
    let own = by(BOT, "1.1");
    let from = |by: &Option<String>| From::Bot {
        task: "bot/b".into(),
        by: by.clone(),
    };
    let of = |o: Origin| o.who.by;
    assert_eq!(of(pass_on(&n, "a", WORKER, &cons, from(&own), false)), own);
    let agent = || From::Agent(Some(WORKER.into()));
    assert_eq!(of(pass_on(&n, "b", REVIEW, &cons, agent(), true)), own);
    assert_eq!(of(pass_on(&n, "c", REVIEW, &cons, From::GoOn, false)), own);
    let both = || From::Signal(vec![WORKER.into(), REVIEW.into()]);
    assert_eq!(of(pass_on(&n, "d", SESS, &cons, both(), false)), own);
    // Two runs, and a person: nobody's.
    let other = by(BOT, "1.2");
    pass_on(&n, "e", REVIEW, &cons, from(&other), false);
    n.facts().taken(REVIEW, "e");
    assert_eq!(of(pass_on(&n, "f", SESS, &cons, both(), false)), None);
    let person = From::Person(None);
    assert_eq!(of(pass_on(&n, "g", WORKER, &cons, person, false)), None);
}

/// Another bot's run at `time`, with a call and the line on how it ended.
fn round(bot: &str, time: u64, n: u64, out: Out) -> (Vec<Line>, Note) {
    let run = format!("{time:x}.{n}");
    let mut r = Record::new(Kind::Call, format!("{bot}-{run}"), time + 1000);
    r.model = OPUS.into();
    r.prov = "claude".into();
    r.who.cons = Some(format!("construct/{bot}"));
    r.who.by = by(bot, &run);
    (r.input, r.out, r.cr, r.cw) = (Some(1), Some(10), Some(100), Some(1000));
    let note = Note::Run(Run {
        bot: bot.into(),
        run,
        v: 1,
        at: time,
        end: time + 2000,
        why: Some(Why::Time),
        again: false,
        out,
        ask: 1,
        done: Vec::new(),
    });
    (vec![Line::Call(Box::new(r))], note)
}

#[test]
fn every_bot_at_once_is_the_same_as_each_by_itself() {
    let n = day_of_a_bot();
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    for i in 0..12 {
        let (l, note) = round("bot-b", on("06:00") + i * 60_000, i, Out::Nothing);
        lines.extend(l);
        notes.push(note);
    }
    // One that only looked, and one that was there on another day.
    let mut looks = Counter::new(9);
    notes.push(Note::Looks(looks.look("bot-c", on("07:00"))));
    let (l, note) = round("bot-d", on("-07:00"), 1, Out::Said);
    lines.extend(l);
    notes.push(note);
    n.note(&lines);
    n.store.note_bots(&notes, on("12:00")).unwrap();
    n.store.refresh(&mut n.facts()).unwrap();

    let (from, to) = ("2026-12-29T00:00:00Z", "2026-12-30T00:00:00Z");
    let all = every(&n, from, to, BOT, &[]);
    let ids: Vec<&str> = all.bots.iter().map(|b| b.bot.as_str()).collect();
    assert_eq!(ids, [BOT, "bot-b", "bot-c"]);
    assert_eq!(all.more, 0);
    // (`ask` sets each against the list, and against the report.)
    for bot in ids {
        ask(&n, from, to, bot, &[]);
    }
    let b = &all.bots[1];
    assert_eq!((b.rows[0].asked, b.rows[0].out), (12, Out::Nothing));
    assert_eq!(b.first, Some(on("06:00")));
    assert_eq!(b.last, Some(on("06:11") + 2000));
    let c = &all.bots[2];
    assert_eq!((c.looks, c.rows.len()), (1, 0));
    assert_eq!((c.first, c.last), (Some(on("07:00")), Some(on("07:00"))));

    // Another period: another bot, and what was before stays what it was.
    let before = every(&n, "2026-12-28T00:00:00Z", from, BOT, &[]);
    let ids: Vec<&str> = before.bots.iter().map(|b| b.bot.as_str()).collect();
    assert_eq!(ids, ["bot-d", BOT]);

    // All of it told again, by another server: nothing grows.
    let other = Store::open(&n.dir.join("usage"), "two").unwrap();
    other.note(&lines, on("13:00")).unwrap();
    other.note_bots(&notes, on("13:00")).unwrap();
    other.refresh(&mut n.facts()).unwrap();
    assert_eq!(every(&n, from, to, BOT, &[]), all);
}

#[test]
fn what_tells_the_run_may_be_read_after_the_call() {
    let n = Node::new();
    let mut r = Record::new(Kind::Call, "w1".into(), on("09:02"));
    r.who.cons = Some(format!("construct/{BOT}"));
    r.msg = Some("do".into());
    r.input = Some(7);
    n.store.add(&[r], on("09:03"), Limits::default()).unwrap();
    let ask = BotsAsk {
        from: on("00:00"),
        to: on("12:00"),
    };
    let mut reports = Reports::default();
    let mut untied = |n: &Node| {
        let none = HashMap::new();
        let all = reports.bots(&n.store, &n.facts(), &ask, &Named, &none, 0);
        f(&all.unwrap().bots[0].untied, "calls")
    };
    assert_eq!(untied(&n), Some(1));
    n.note(&[Line::Origin(Origin {
        msg: "do".into(),
        sess: WORKER.into(),
        at: on("09:01"),
        who: Who {
            by: by(BOT, &id("09:00")),
            ..Default::default()
        },
        review: false,
    })]);
    assert_eq!(untied(&n), Some(0));
}

#[test]
fn too_many_bots_for_one_reply_are_counted() {
    let n = Node::new();
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    for bot in 0..200u64 {
        for i in 0..=bot % 3 {
            let (l, note) = round(&format!("bot-{bot:03}"), on("06:00"), i, Out::Nothing);
            lines.extend(l);
            notes.push(note);
        }
    }
    n.note(&lines);
    n.store.note_bots(&notes, on("12:00")).unwrap();
    n.store.refresh(&mut n.facts()).unwrap();
    let all = every(&n, "2026-12-29T00:00:00Z", "2026-12-30T00:00:00Z", BOT, &[]);
    assert!(serde_json::to_string(&all).unwrap().len() <= REPLY_MAX);
    assert!(all.bots.len() > 60 && BOTS_MAX < REPLY_MAX);
    assert_eq!(all.bots.len() as u64 + all.more, 200);
    // Those that spent most are there.
    assert_eq!(all.bots[0].rows[0].runs, 3);
}

/// What the list costs beside the report, on a store of a busy month:
/// `cargo test --release -p deck-usage -- --ignored --nocapture time_of`.
#[test]
#[ignore = "measures by hand"]
fn time_of_all_bots_on_a_big_store() {
    let n = Node::new();
    let day0 = at("2026-11-29T00:00:00Z");
    for day in 0..30 {
        let (mut lines, mut notes) = (Vec::new(), Vec::new());
        for i in 0..40 * 96u64 {
            let bot = format!("bot-{:02}", i % 40);
            let time = day0 + day * DAY_MS + (i / 40) * QUARTER_MS + i % 40;
            let (l, note) = round(&bot, time, i, Out::Nothing);
            lines.extend(l);
            notes.push(note);
        }
        let now = day0 + (day + 1) * DAY_MS;
        n.store.note(&lines, now).unwrap();
        n.store.note_bots(&notes, now).unwrap();
    }
    n.store.refresh(&mut n.facts()).unwrap();
    let (from, to) = (day0, day0 + 30 * DAY_MS);
    let facts = n.facts();
    let time = |what: &str, work: &mut dyn FnMut() -> usize| {
        let begun = std::time::Instant::now();
        let bytes = work();
        let took = begun.elapsed().as_secs_f64() * 1e3;
        // (Linux only; pages of 4 kB.)
        let held = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let held = held.split(' ').nth(1).and_then(|n| n.parse::<u64>().ok());
        let held = held.unwrap_or(0) * 4 / 1024;
        println!("{what}: {took:.1} ms, {bytes} bytes, {held} MB held");
    };
    let size = |v: Value| v.to_string().len();
    let report = |r: &mut Reports| {
        let edges = (0..=30).map(|d| from + d * DAY_MS).collect();
        let r = r.report(&n.store, &facts, &ReportAsk { edges }, &NoNames, 0);
        size(serde_json::to_value(r.unwrap()).unwrap())
    };
    let bots = |r: &mut Reports| {
        let (ask, none) = (BotsAsk { from, to }, HashMap::new());
        let r = r.bots(&n.store, &facts, &ask, &NoNames, &none, 0);
        size(serde_json::to_value(r.unwrap()).unwrap())
    };
    println!("{} calls and runs of 40 bots in 30 days", 30 * 40 * 96);
    let mut r = Reports::default();
    time("report, first", &mut || report(&mut r));
    time("bots after it, first", &mut || bots(&mut r));
    time("report, second", &mut || report(&mut r));
    time("bots, second", &mut || bots(&mut r));
    let mut r = Reports::default();
    time("bots with nothing read before", &mut || bots(&mut r));
}
