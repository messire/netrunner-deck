//! A node against a server that says what a test tells it to.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Instant;

use super::copy::tests::Temp;
use super::fold::tests::{case, lines};
use super::ops::Outcome;
use super::*;

const AT: &str = "dev@box.example.com:/run/a.sock";

const QUICK: Pace = Pace {
    silence: Duration::from_secs(60),
    poll: Duration::from_millis(200),
    frame: Duration::from_millis(5),
    confirm: Duration::from_millis(800),
    read: Duration::from_secs(10),
    longest: Duration::from_secs(60),
    save: Duration::from_millis(5),
    retry: Duration::from_millis(100),
};

fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(found) = look() {
            return found;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("never: {what}");
}

/// Long enough for something that must not happen.
fn a_while() {
    std::thread::sleep(Duration::from_millis(300));
}

/// So many unread lines of a chat's replay fill the lane: like the real server,
/// this one answers nothing else on it until some are read.
const KEPT: usize = 16;

struct Stream {
    method: String,
    params: Value,
    lines: Sender<Value>,
    unread: Arc<AtomicUsize>,
}

type Answer = Result<Value>;

#[derive(Default)]
struct Server {
    lacks: Mutex<HashSet<&'static str>>,
    answers: Mutex<HashMap<String, VecDeque<Answer>>>,
    /// Every time, when there is no other answer.
    always: Mutex<HashMap<&'static str, Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    /// Those that were not looked at yet, by [`Server::stream`].
    streams: Mutex<VecDeque<Stream>>,
    opened: Mutex<Vec<String>>,
    open: Mutex<HashMap<String, usize>>,
    /// The most of one method that were open at once.
    most: Mutex<HashMap<String, usize>>,
    /// The unread lines of each replay that is open.
    unread: Mutex<Vec<Arc<AtomicUsize>>>,
    /// How long the link takes for a line.
    slow: Mutex<Duration>,
    /// These are on their way until it is taken out.
    held: Mutex<HashSet<&'static str>>,
}

fn unknown(method: &str) -> HerdrError {
    HerdrError::Api {
        method: method.into(),
        message: format!("unknown method {method}"),
    }
}

impl Wire for Server {
    fn call(&self, method: &str, params: Value, _: How) -> Result<Value> {
        lock(&self.calls).push((method.into(), params));
        while lock(&self.held).contains(method) {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.has_room(method)?;
        let mut answers = lock(&self.answers);
        let answer = answers.get_mut(method).and_then(VecDeque::pop_front);
        let always = || lock(&self.always).get(method).cloned();
        answer.unwrap_or_else(|| always().ok_or_else(|| unknown(method)))
    }

    fn stream(
        &self,
        method: &str,
        params: Value,
        cancel: &Cancel,
        on_line: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()> {
        lock(&self.opened).push(method.into());
        if lock(&self.lacks).contains(method) {
            return Err(unknown(method));
        }
        let (tx, rx) = channel();
        let count = |by: isize| {
            let mut open = lock(&self.open);
            let now = open.entry(method.into()).or_default();
            *now = now.saturating_add_signed(by);
            let mut most = lock(&self.most);
            let most = most.entry(method.into()).or_default();
            *most = (*most).max(*now);
        };
        count(1);
        let unread = Arc::new(AtomicUsize::new(0));
        if method == "deck.agent.subscribe" {
            lock(&self.unread).push(unread.clone());
        }
        lock(&self.streams).push_back(Stream {
            method: method.into(),
            params,
            lines: tx,
            unread: unread.clone(),
        });
        let slow = *lock(&self.slow);
        let mut on_line = |line| {
            std::thread::sleep(slow);
            let more = on_line(line);
            unread.fetch_sub(1, Ordering::SeqCst);
            more
        };
        let result = loop {
            if cancel.is_cancelled() {
                break Err(HerdrError::Cancelled {
                    method: method.into(),
                });
            }
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok(line) if line.get("error").is_some() => {
                    break Err(HerdrError::Api {
                        method: method.into(),
                        message: line["error"]["message"].to_string(),
                    })
                }
                Ok(line) if on_line(line.clone()) => {}
                Ok(_) => break Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(io::Error::new(io::ErrorKind::UnexpectedEof, "stream closed").into())
                }
            }
        };
        lock(&self.unread).retain(|u| !Arc::ptr_eq(u, &unread));
        count(-1);
        result
    }
}

impl Server {
    /// Waits until a full lane moves on.
    fn has_room(&self, method: &str) -> Result<()> {
        let unread = || -> usize {
            let all = lock(&self.unread);
            all.iter().map(|u| u.load(Ordering::SeqCst)).sum()
        };
        let before = unread();
        let end = Instant::now() + Duration::from_secs(1);
        while before >= KEPT && unread() >= before {
            if Instant::now() > end {
                let method = method.into();
                return Err(HerdrError::Timeout { method });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    /// The next stream of `method` that is opened.
    fn stream_of(&self, method: &str) -> Stream {
        until(method, || {
            let mut streams = lock(&self.streams);
            let at = streams.iter().position(|s| s.method == method)?;
            streams.remove(at)
        })
    }

    fn answer(&self, method: &str, answer: Answer) {
        let mut answers = lock(&self.answers);
        answers.entry(method.into()).or_default().push_back(answer);
    }

    fn called(&self, method: &str) -> Vec<Value> {
        let calls = lock(&self.calls);
        let of_it = calls.iter().filter(|(m, _)| m == method);
        of_it.map(|(_, params)| params.clone()).collect()
    }

    fn opened(&self, method: &str) -> usize {
        lock(&self.opened).iter().filter(|m| *m == method).count()
    }
}

impl Stream {
    fn say(&self, line: Value) {
        self.unread.fetch_add(1, Ordering::SeqCst);
        // (A stream that was given up does not hear it.)
        let _ = self.lines.send(line);
    }

    fn say_all(&self, lines: Vec<Value>) {
        lines.into_iter().for_each(|line| self.say(line));
    }

    fn batch(&self, to: u64, items: Value) {
        self.say(json!({ "event": "deck.node.batch", "data": { "to": to, "items": items } }));
    }
}

/// What reached the webview.
#[derive(Default)]
struct Page(Mutex<Vec<(String, Value)>>);

impl Out for Page {
    fn emit(&self, event: &str, payload: Value) {
        lock(&self.0).push((event.into(), payload));
    }
    fn names(&self, _: &[Value], _: &[Value]) {}
}

impl Page {
    fn events(&self, name: &str) -> Vec<Value> {
        let all = lock(&self.0);
        let of_it = all.iter().filter(|(event, _)| event == name);
        of_it.map(|(_, payload)| payload.clone()).collect()
    }
}

struct Deck {
    server: Arc<Server>,
    page: Arc<Page>,
    node: Arc<Node>,
}

fn deck_at(root: &Temp, address: &str, server: Arc<Server>, pace: Pace) -> Deck {
    let page = Arc::new(Page::default());
    let node = Node::start(
        "deck-server",
        address,
        &root.0,
        server.clone(),
        page.clone(),
        pace,
    );
    Deck { server, page, node }
}

fn deck(root: &Temp) -> Deck {
    deck_at(root, AT, Arc::default(), QUICK)
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.node.stop();
    }
}

impl Deck {
    fn stage(&self) -> Value {
        self.node.whole()["status"]["state"].clone()
    }

    fn reaches(&self, stage: &str) {
        until(stage, || (self.stage() == stage).then_some(()));
    }

    fn news(&self) -> Vec<String> {
        let whole = self.node.whole();
        let news = whole["news"].as_array().unwrap().iter();
        news.map(|n| n["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// Up to date with the state of the contract's first case.
    fn connected(&self) -> Stream {
        let stream = self.server.stream_of("deck.agent.node");
        stream.say_all(lines(&case("a first snapshot")));
        self.reaches("live");
        stream
    }

    /// Connected again to the same server process, which has nothing new.
    fn continued(&self) -> Stream {
        let stream = self.server.stream_of("deck.agent.node");
        stream.say(head("node-a", "e1", "delta"));
        let cursor = stream.params["cursor"].clone();
        stream.say(json!({ "event": "deck.node.live", "data": { "rev": cursor } }));
        self.reaches("live");
        stream
    }
}

fn head(node: &str, epoch: &str, mode: &str) -> Value {
    json!({ "id": "n", "result": {
        "protocol": 1, "node_id": node, "epoch": epoch, "ops": 3, "mode": mode, "features": ["op"],
    } })
}

const SECOND: &str = "11111111-2222-4333-8444-555555555555";

fn second_chat(rev: u64, more: Value) -> Value {
    let mut set = json!({ "session": SECOND, "status": "idle", "asks": [] });
    for (key, value) in more.as_object().unwrap() {
        set[key] = value.clone();
    }
    json!({ "rev": rev, "kind": "agent", "id": "w1:p2", "h": format!("22{rev:014x}"), "set": set })
}

fn answered(rev: u64) -> Value {
    let reply = json!({ "id": format!("m{rev}"), "at": rev });
    second_chat(rev, json!({ "last_reply": reply }))
}

/// `m9`, later than all that a new node had when Deck met it.
fn new_answer() -> Value {
    let reply = json!({ "id": "m9", "at": copy::now_ms() + 60_000 });
    second_chat(9, json!({ "last_reply": reply }))
}

fn refused(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Refused { .. })
}

// ---- the copy and what was told ----------------------------------------------------

#[test]
fn five_restarts_repeat_nothing() {
    let temp = Temp::new("restarts");
    let first = deck(&temp);
    let stream = first.connected();
    assert!(first.news().is_empty(), "a new node tells nothing old");
    // The first answer that Deck could look up is dated by the server's clock.
    let at = copy::now_ms() + 60_000;
    let reply = json!({ "last_reply": { "id": "m9", "at": at } });
    stream.batch(9, json!([second_chat(9, reply)]));
    until("the answer", || (first.news() == ["m9"]).then_some(()));
    let state = first.node.whole();
    drop(first);

    // Deck ended before it was told: it is told again.
    let again = deck(&temp);
    let _node = again.continued();
    assert_eq!(again.news(), ["m9"]);
    let item = json!({ "session": SECOND, "what": "reply", "id": "m9", "at": at });
    again.node.told(&[serde_json::from_value(item).unwrap()]);
    assert!(again.news().is_empty());
    drop(again);

    for _ in 0..5 {
        let deck = deck(&temp);
        let stream = deck.continued();
        assert_eq!(
            (&stream.params["epoch"], &stream.params["cursor"]),
            (&json!("e1"), &json!(9))
        );
        let now = deck.node.whole();
        assert_eq!(now["tree"], state["tree"]);
        assert_eq!(now["agents"]["w1:p2"], state["agents"]["w1:p2"]);
        assert_eq!(now["news"], json!([]));
        let told = Told::read(&deck.node.dir).unwrap().unwrap();
        assert!(told.is_of("node-a"));
    }
}

#[test]
fn the_copy_is_shown_before_the_server_answers_and_cannot_be_answered() {
    let temp = Temp::new("stale");
    drop({
        let deck = deck(&temp);
        deck.connected();
        deck
    });
    let deck = deck(&temp);
    let whole = until("the copy", || {
        let whole = deck.node.whole();
        (!whole["tree"].is_null()).then_some(whole)
    });
    assert_eq!(whole["status"]["state"], "stale");
    assert!(whole["status"]["as_of_ms"].is_u64());
    let ask = &whole["agents"]["w1:p1"]["asks"][0];
    assert_eq!(
        (&ask["more"], &ask["answerable"]),
        (&json!(true), &json!(false))
    );
    let answer = || json!({ "request_id": "req-1", "response": {} });
    assert!(refused(&deck.node.command("w1:p1", "respond", answer())));

    // Live, and still not seen whole.
    let _node = deck.continued();
    assert!(refused(&deck.node.command("w1:p1", "respond", answer())));
    assert!(deck.server.called("deck.agent.respond").is_empty());
    let input = json!({ "request_id": "req-1", "tool": "Bash", "input": { "command": "echo hi" } });
    deck.server.answer("deck.agent.ask", Ok(input));
    deck.node.ask("w1:p1", "req-1").unwrap();
    let ask = deck.node.whole()["agents"]["w1:p1"]["asks"][0].clone();
    assert_eq!(
        (&ask["answerable"], &ask["input"]["command"]),
        (&json!(true), &json!("echo hi"))
    );
}

#[test]
fn a_second_deck_works_without_a_copy_and_writes_nothing() {
    let temp = Temp::new("second");
    let first = deck(&temp);
    let _first = first.connected();
    let second = deck(&temp);
    let stream = second.connected();
    assert!(stream.params.get("epoch").is_none());
    let file = || std::fs::read(first.node.dir.join(told::FILE)).ok();
    let before = until("told.json", file);
    stream.batch(
        9,
        json!([second_chat(9, json!({ "asks": [{ "request_id": "r9" }] }))]),
    );
    until("the request", || (second.news() == ["r9"]).then_some(()));
    let item = json!({ "session": SECOND, "what": "ask", "id": "r9" });
    second.node.told(&[serde_json::from_value(item).unwrap()]);
    assert!(second.news().is_empty());
    a_while();
    assert_eq!(file(), Some(before));

    // The first one ends, the connection of the second goes on.
    drop(first);
    until("the folder", || {
        lock(&second.node.disk).copy.is_some().then_some(())
    });
    let state = second.node.whole();
    drop(second);
    let third = deck(&temp);
    let _node = third.continued();
    let ask = |whole: &Value| whole["agents"]["w1:p2"]["asks"][0]["request_id"].clone();
    assert_eq!(
        (ask(&state), ask(&third.node.whole())),
        (json!("r9"), json!("r9"))
    );
    assert!(third.news().is_empty(), "what the second told was written");
}

#[test]
fn what_was_told_is_written_together_and_at_the_end() {
    let temp = Temp::new("together");
    let pace = Pace {
        save: Duration::from_secs(3600),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, Arc::default(), pace);
    let stream = deck.connected();
    let file = deck.node.dir.join(told::FILE);
    let first = until("told.json", || std::fs::read(&file).ok());
    for rev in 9..30 {
        let id = format!("r{rev}");
        stream.batch(
            rev,
            json!([second_chat(rev, json!({ "asks": [{ "request_id": id }] }))]),
        );
        until("the request", || {
            (deck.news() == [id.clone()]).then_some(())
        });
        let item = json!({ "session": SECOND, "what": "ask", "id": id });
        deck.node.told(&[serde_json::from_value(item).unwrap()]);
    }
    assert_eq!(std::fs::read(&file).unwrap(), first);
    deck.node.stop();
    let last = String::from_utf8(std::fs::read(&file).unwrap()).unwrap();
    assert!(
        last.contains("r29") && !last.contains("r28"),
        "only what is open"
    );
}

#[test]
fn while_told_json_cannot_be_read_nothing_is_told_or_written() {
    let temp = Temp::new("unreadable");
    let file = copy::folder(&temp.0, AT).join(told::FILE);
    // (A folder in its place: there, but not to be read.)
    std::fs::create_dir_all(&file).unwrap();
    let deck = deck(&temp);
    let stream = deck.connected();
    stream.batch(
        9,
        json!([second_chat(9, json!({ "asks": [{ "request_id": "r9" }] }))]),
    );
    until("the request", || {
        let whole = deck.node.whole();
        (whole["agents"]["w1:p2"]["asks"][0]["request_id"] == "r9").then_some(())
    });
    a_while();
    assert!(deck.news().is_empty());
    assert!(file.is_dir());

    // (Not to be looked at between the two.)
    let swap = lock(&deck.node.told_file);
    std::fs::remove_dir(&file).unwrap();
    let mut told = Told::new("node-a");
    let item =
        json!({ "session": "60eef6dd-b9b4-4735-8aa2-174874c082f1", "what": "ask", "id": "req-1" });
    told.tell(&[serde_json::from_value(item).unwrap()]);
    // Whole at once, as another Deck writes it.
    copy::replace(&file, json!(told).to_string().as_bytes()).unwrap();
    drop(swap);
    until("news", || (deck.news() == ["r9"]).then_some(()));
}

#[test]
fn after_a_told_json_that_does_not_fit_everything_is_told_again() {
    for content in ["{", r#"{"version":2,"node_id":"node-a","sessions":{}}"#] {
        let temp = Temp::new("told-lost");
        let first = deck(&temp);
        let stream = first.connected();
        stream.batch(9, json!([new_answer()]));
        let file = first.node.dir.join(told::FILE);
        until("the answer", || (first.news() == ["m9"]).then_some(()));
        until("told.json", || file.exists().then_some(()));
        drop(first);
        std::fs::write(&file, content).unwrap();
        let again = deck(&temp);
        let _node = again.continued();
        let news = again.news();
        assert!(news.contains(&"m9".into()) && news.contains(&"req-1".into()));
        until("a file that fits", || {
            let told = Told::read(&again.node.dir).unwrap().unwrap();
            told.is_of("node-a").then_some(())
        });
    }
}

/// Up to date again after a restart: with what the copy says.
fn is_kept(temp: &Temp, deck: Deck) {
    until("the copy", || {
        lock(&deck.node.disk).copy.is_some().then_some(())
    });
    drop(deck);
    let again = deck_at(temp, AT, Arc::default(), QUICK);
    let stream = again.continued();
    assert_eq!(
        (&stream.params["epoch"], &stream.params["cursor"]),
        (&json!("e1"), &json!(9))
    );
}

#[test]
fn a_copy_that_could_not_be_written_is_kept_again_later() {
    let temp = Temp::new("write-again");
    let deck = deck(&temp);
    let stream = deck.connected();
    {
        let mut disk = lock(&deck.node.disk);
        let fails = |_: &mut Copy| Err(io::Error::other("somebody has the file open"));
        deck.node.keep(&mut disk, fails);
        assert!(disk.copy.is_none() && disk.lock.is_some());
    }
    stream.batch(9, json!([new_answer()]));
    until("the answer", || (deck.news() == ["m9"]).then_some(()));
    is_kept(&temp, deck);
}

#[test]
fn a_copy_that_could_not_be_opened_is_kept_later() {
    let temp = Temp::new("open-again");
    // (A folder in its place: there, but not to be read or written.)
    let log = copy::folder(&temp.0, AT).join("log-0.jsonl");
    std::fs::create_dir_all(&log).unwrap();
    let deck = deck(&temp);
    let stream = deck.connected();
    stream.batch(9, json!([new_answer()]));
    until("the answer", || (deck.news() == ["m9"]).then_some(()));
    assert!(lock(&deck.node.disk).copy.is_none());
    std::fs::remove_dir(&log).unwrap();
    is_kept(&temp, deck);
}

#[test]
fn old_answers_are_told_apart_by_the_clock_of_the_server() {
    let temp = Temp::new("clock");
    let deck = deck(&temp);
    let stream = deck.server.stream_of("deck.agent.node");
    let mut first = lines(&case("a first snapshot"));
    // It is a day behind this machine.
    let now = copy::now_ms() - 24 * 3600 * 1000;
    first[0]["result"]["now"] = json!(now);
    stream.say_all(first);
    deck.reaches("live");
    let reply = |rev: u64, at: u64| {
        second_chat(
            rev,
            json!({ "last_reply": { "id": format!("m{rev}"), "at": at } }),
        )
    };
    stream.batch(9, json!([reply(9, now - 1)]));
    let seen = |rev: u64| {
        lock(&deck.node.state)
            .fold
            .agent("w1:p2")
            .is_some_and(|a| a.rev == rev)
    };
    until("rev 9", || seen(9).then_some(()));
    assert!(deck.news().is_empty());
    stream.batch(10, json!([reply(10, now + 1)]));
    until("rev 10", || seen(10).then_some(()));
    assert_eq!(deck.news(), ["m10"]);
}

const THIRD: &str = "22222222-2222-4333-8444-555555555555";

/// Answer `m<n>` in the second chat, and in a third one.
fn both_answered(rev: u64, n: u64) -> Value {
    let set = |session: &str| {
        json!({ "session": session, "status": "idle", "asks": [],
            "last_reply": { "id": format!("m{n}"), "at": n } })
    };
    let item = |rev: u64, pane: &str, session: &str| {
        json!({ "rev": rev, "kind": "agent", "id": pane, "h": format!("22{rev:014x}"),
            "set": set(session) })
    };
    json!([item(rev, "w1:p2", SECOND), item(rev + 1, "w1:p3", THIRD)])
}

fn tell_reply(deck: &Deck, session: &str, n: u64) {
    let item = json!({ "session": session, "what": "reply", "id": format!("m{n}"), "at": n });
    deck.node.told(&[serde_json::from_value(item).unwrap()]);
}

/// Answers `m<n>` as `deck.agent.replies` gives them.
fn replies(of: std::ops::RangeInclusive<u64>) -> Value {
    of.map(|n| json!({ "id": format!("m{n}"), "at": n }))
        .collect()
}

fn counts(whole: &Value) -> Vec<Option<u64>> {
    let news = whole["news"].as_array().unwrap().iter();
    news.map(|n| n["count"].as_u64()).collect()
}

/// Up to date, with an answer told in both chats, by a clock at 0.
fn told_of_both(temp: &Temp) -> (Deck, Stream) {
    let deck = deck(temp);
    let stream = deck.server.stream_of("deck.agent.node");
    let mut first = lines(&case("a first snapshot"));
    first[0]["result"]["now"] = json!(1);
    stream.say_all(first);
    deck.reaches("live");
    stream.batch(10, both_answered(9, 100));
    until("two answers", || (deck.news().len() == 2).then_some(()));
    tell_reply(&deck, SECOND, 100);
    tell_reply(&deck, THIRD, 100);
    assert!(deck.news().is_empty());
    (deck, stream)
}

#[test]
fn the_answers_since_the_last_one_told_are_counted_after_the_news() {
    let temp = Temp::new("count");
    let (deck, stream) = told_of_both(&temp);
    let before = deck.server.called("deck.agent.replies").len();
    let had = deck.page.events(EVENT).len();
    // The second chat comes in two parts, the third is left for another call.
    let first = json!({ "sessions": { SECOND: replies(101..=102) },
        "more": [SECOND], "unread": [THIRD] });
    let second = json!({ "sessions": { SECOND: replies(103..=104), THIRD: replies(104..=104) } });
    deck.server.answer("deck.agent.replies", Ok(first));
    deck.server.answer("deck.agent.replies", Ok(second));
    stream.batch(12, both_answered(11, 104));

    let event = until("the news", || {
        let events = deck.page.events(EVENT);
        let mut new = events.into_iter().skip(had);
        new.find(|e| e["news"].as_array().is_some_and(|n| !n.is_empty()))
    });
    assert_eq!(counts(&event), [None, None], "the news waits for nothing");
    until("the count", || {
        (counts(&deck.node.whole()) == [Some(4), None]).then_some(())
    });
    a_while();
    let calls = deck.server.called("deck.agent.replies").split_off(before);
    let asked = |session: &str, n: u64| json!({ "session": session, "after": format!("m{n}") });
    assert_eq!(
        calls,
        [
            json!({ "sessions": [asked(SECOND, 100), asked(THIRD, 100)] }),
            json!({ "sessions": [asked(SECOND, 102), asked(THIRD, 100)] }),
        ]
    );

    // Told: the next count begins there.
    tell_reply(&deck, SECOND, 104);
    tell_reply(&deck, THIRD, 104);
    assert!(deck.news().is_empty());
}

#[test]
fn answers_that_cannot_be_counted_are_not_asked_for_without_end() {
    let temp = Temp::new("no-count");
    let (deck, stream) = told_of_both(&temp);
    let before = deck.server.called("deck.agent.replies").len();
    let calls = || deck.server.called("deck.agent.replies").len() - before;
    // One is too far back, the other is never read.
    let far = json!({ "sessions": { SECOND: replies(104..=104) },
        "far": [SECOND], "unread": [THIRD] });
    let unread = json!({ "sessions": {}, "unread": [THIRD] });
    deck.server.answer("deck.agent.replies", Ok(far));
    deck.server.answer("deck.agent.replies", Ok(unread));
    stream.batch(12, both_answered(11, 104));
    until("two calls", || (calls() == 2).then_some(()));
    a_while();
    assert_eq!(calls(), 2);
    assert_eq!(counts(&deck.node.whole()), [None, None]);

    // Without a reply: once, and again over the next connection.
    stream.batch(14, both_answered(13, 105));
    until("the third call", || (calls() == 3).then_some(()));
    a_while();
    assert_eq!(calls(), 3);
    let found = json!({ "sessions": { SECOND: replies(101..=105), THIRD: replies(101..=105) } });
    deck.server.answer("deck.agent.replies", Ok(found));
    drop(stream);
    let _stream = deck.continued();
    until("the count", || {
        (counts(&deck.node.whole()) == [Some(5), Some(5)]).then_some(())
    });
    assert_eq!(calls(), 4);
}

#[test]
fn two_nodes_with_equal_panes_stay_apart() {
    let temp = Temp::new("two");
    let one = deck(&temp);
    let two = deck_at(
        &temp,
        "dev@other.example.com:/run/a.sock",
        Arc::default(),
        QUICK,
    );
    let (in_one, _in_two) = (one.connected(), two.connected());
    in_one.batch(
        9,
        json!([{ "rev": 9, "kind": "pane", "id": "w1:p2", "gone": true }]),
    );
    let agents = |deck: &Deck| deck.node.whole()["agents"].as_object().unwrap().len();
    in_one.batch(
        10,
        json!([{ "rev": 10, "kind": "agent", "id": "w1:p2", "gone": true }]),
    );
    until("gone in one", || (agents(&one) == 1).then_some(()));
    assert_eq!(agents(&two), 2);
}

#[test]
fn another_node_at_the_address_is_taken_anew() {
    let temp = Temp::new("other-node");
    drop({
        let deck = deck(&temp);
        deck.connected();
        deck
    });
    let deck = deck(&temp);
    let stream = deck.server.stream_of("deck.agent.node");
    assert!(stream.params.get("digest").is_some());
    stream.say(head("node-b", "e7", "reconcile"));
    let stream = deck.server.stream_of("deck.agent.node");
    assert_eq!(stream.params, json!({ "protocol": 1 }));
    stream.say(head("node-b", "e7", "snapshot"));
    stream.batch(
        1,
        json!([second_chat(1, json!({ "asks": [{ "request_id": "old" }] }))]),
    );
    stream.say(json!({ "event": "deck.node.live", "data": { "rev": 1 } }));
    deck.reaches("live");
    assert!(deck.news().is_empty(), "it is a new node");
}

// ---- the connection ----------------------------------------------------------------

/// However slow the machine is: a connection that was given up before it was
/// up to date is only opened again.
#[test]
fn silence_ends_a_connection_and_the_next_goes_on() {
    let temp = Temp::new("silence");
    let pace = Pace {
        silence: Duration::from_millis(300),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, Arc::default(), pace);
    let mut open = Vec::new();
    loop {
        let stream = deck.server.stream_of("deck.agent.node");
        if stream.params["cursor"] == 8 {
            break;
        }
        assert!(stream.params["cursor"].is_null());
        stream.say_all(lines(&case("a first snapshot")));
        // Not closed by the server.
        open.push(stream);
    }
    let status = deck.node.whole()["status"].clone();
    assert_eq!(status["state"], "offline");
    assert!(status["as_of_ms"].is_u64());
}

#[test]
fn a_webview_that_is_busy_gets_one_event_and_a_new_one_everything() {
    let temp = Temp::new("page");
    let deck = deck(&temp);
    let stream = deck.connected();
    let after = |n: u64| -> Vec<Value> {
        let events = deck.page.events(EVENT).into_iter();
        events.filter(|e| e["n"].as_u64() > Some(n)).collect()
    };
    let taken = |rev: u64| {
        until("the record", || {
            let state = lock(&deck.node.state);
            (state.fold.agent("w1:p2")?.rev == rev).then_some(())
        })
    };
    let n = deck.node.whole()["n"].as_u64().unwrap();
    stream.batch(9, json!([answered(9)]));
    let first = until("an event", || after(n).pop());
    assert_eq!(first["n"], n + 1);
    for rev in 10..60 {
        stream.batch(rev, json!([answered(rev)]));
    }
    taken(59);
    a_while();
    assert_eq!(after(n).len(), 1, "not confirmed yet");

    deck.node.ack(n + 1);
    let next = until("what came meanwhile", || after(n + 1).pop());
    assert_eq!(next["n"], n + 2);
    assert_eq!(next["agents"]["w1:p2"]["last_reply"]["id"], "m59");
    assert!(next.get("tree").is_none());

    // The page was loaded again and never confirms the last one.
    let whole = deck.node.whole();
    assert_eq!(whole["agents"].as_object().unwrap().len(), 2);
    let n = whole["n"].as_u64().unwrap();
    stream.batch(60, json!([answered(60)]));
    let next = until("the next", || after(n).pop());
    assert_eq!(next["n"], n + 1);
}

fn new_pane(rev: u64, id: &str) -> Value {
    json!({ "rev": rev, "kind": "pane", "id": id, "h": "3000000000000001",
            "set": { "workspace_id": "w1", "tab_id": "w1:t1", "pos": rev } })
}

#[test]
fn a_pane_that_was_opened_is_not_lost_with_an_event() {
    let temp = Temp::new("opened");
    let deck = deck(&temp);
    let stream = deck.connected();
    deck.node.whole();
    stream.batch(9, json!([new_pane(9, "w1:p3")]));
    let event = until("the event", || {
        let mut events = deck.page.events(EVENT).into_iter();
        events.find(|e| e.get("opened").is_some())
    });
    assert_eq!(event["opened"], json!(["w1:p3"]));
    // Another comes while that event is on its way, and the page asks for all.
    stream.batch(10, json!([new_pane(10, "w1:p4")]));
    until("the pane", || {
        let state = lock(&deck.node.state);
        let key = (Kind::Pane, "w1:p4".to_string());
        state.fold.tree().contains_key(&key).then_some(())
    });
    assert_eq!(deck.node.whole()["opened"], json!(["w1:p3", "w1:p4"]));
    assert!(deck.node.whole().get("opened").is_none());
}

#[test]
fn nothing_is_told_after_a_server_was_disconnected() {
    let temp = Temp::new("late");
    let deck = deck(&temp);
    let stream = deck.connected();
    for rev in 9..200 {
        stream.batch(rev, json!([answered(rev)]));
        if let Some(last) = deck.page.events(EVENT).last() {
            deck.node.ack(last["n"].as_u64().unwrap());
        }
    }
    deck.node.stop();
    let events = deck.page.events(EVENT).len();
    if let Some(last) = deck.page.events(EVENT).last() {
        deck.node.ack(last["n"].as_u64().unwrap());
    }
    a_while();
    assert_eq!(deck.page.events(EVENT).len(), events);
}

#[test]
fn a_late_stop_does_not_end_the_next_connection() {
    let temp = Temp::new("again");
    let nodes = Nodes::new(&temp.0, Arc::new(Page::default()));
    let server = Arc::new(Server::default());
    let (first, second) = (Stop::default(), Stop::default());
    nodes.start("deck-server", AT, server.clone(), first.clone());
    let _one = server.stream_of("deck.agent.node");
    nodes.start("deck-server", AT, server.clone(), second.clone());
    // The one before gave the folder back first.
    let _two = server.stream_of("deck.agent.node");
    let node = nodes.get("deck-server").unwrap();
    assert!(lock(&node.disk).lock.is_some());
    nodes.stop("deck-server", &first);
    assert!(Arc::ptr_eq(&nodes.get("deck-server").unwrap(), &node));
    nodes.stop("deck-server", &second);
    assert!(nodes.get("deck-server").is_none());
    // Disconnected before it was started.
    nodes.start("deck-server", AT, server.clone(), second);
    assert!(nodes.get("deck-server").is_none());
}

// ---- an older server ----------------------------------------------------------------

fn older_server(chats: usize, waiting: &[usize]) -> Arc<Server> {
    let server = Arc::new(Server::default());
    lock(&server.lacks).extend(["deck.agent.node", "deck.agent.chat"]);
    let agents: Vec<Value> = (0..chats)
        .map(|n| {
            let open: Vec<String> = waiting
                .iter()
                .filter(|w| **w == n)
                .map(|w| format!("r{w}"))
                .collect();
            json!({ "pane_id": format!("w1:p{n}"), "epoch": "h", "connected": true, "status": "idle",
                    "session_id": format!("s{n}"), "open_requests": open, "main": false })
        })
        .collect();
    let list = json!({ "agents": agents, "orchestra": true });
    lock(&server.always).insert("deck.agent.list", list);
    server
}

fn request(pane: &str, id: &str) -> Value {
    let request =
        json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" } });
    let msg = json!({ "type": "control_request", "request_id": id, "request": request });
    json!({ "event": "deck.agent.event", "data": { "pane_id": pane, "epoch": "h", "seq": 1, "msg": msg } })
}

#[test]
fn an_older_server_is_asked_for_the_waiting_chats_only() {
    let temp = Temp::new("older");
    let server = older_server(100, &[7, 42]);
    let pace = Pace {
        poll: Duration::from_secs(1),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, server.clone(), pace);
    deck.reaches("older");
    for n in [42, 7] {
        let stream = server.stream_of("deck.agent.subscribe");
        let pane = format!("w1:p{n}");
        assert_eq!(stream.params["pane_id"], pane, "in the order of their ids");
        stream.say(request(&pane, &format!("r{n}")));
    }
    let whole = until("both requests", || {
        let whole = deck.node.whole();
        let can = |n: usize| whole["agents"][format!("w1:p{n}")]["asks"][0]["answerable"] == true;
        (can(7) && can(42)).then_some(whole)
    });
    assert_eq!(whole["agents"].as_object().unwrap().len(), 100);
    assert_eq!(whole["tree"], Value::Null);
    assert_eq!(whole["news"], json!([]));
    assert!(!whole["status"]["missing"].as_array().unwrap().is_empty());
    // Two lists later nothing was read again.
    let lists = server.called("deck.agent.list").len();
    until("two lists", || {
        (server.called("deck.agent.list").len() > lists + 1).then_some(())
    });
    assert_eq!(server.opened("deck.agent.subscribe"), 2);

    let chats = Chats::default();
    chats.open(deck.node.clone(), "w1:p3");
    let shown = server.stream_of("deck.agent.subscribe");
    assert_eq!(shown.params["pane_id"], "w1:p3");
    assert_eq!(server.opened("deck.agent.subscribe"), 3);
    assert_eq!(lock(&server.most)["deck.agent.subscribe"], 1);
    chats.close(1);

    // It was updated: the stream is tried again, and is there.
    assert_eq!(server.opened("deck.agent.node"), 1);
    lock(&server.lacks).clear();
    deck.node.reachable();
    deck.connected();
}

#[test]
fn a_chat_of_an_older_server_that_broke_is_read_again_and_a_silent_one_is_not() {
    let temp = Temp::new("older-again");
    let server = older_server(3, &[1, 2]);
    let pace = Pace {
        poll: Duration::from_millis(20),
        read: Duration::from_millis(500),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, server.clone(), pace);
    // The first chat breaks a few times; the other says nothing of its request.
    let (mut broke, mut open) = (0, Vec::new());
    let lists = || server.called("deck.agent.list").len();
    let mut quiet_since = lists();
    // (No chat waits longer than 16 lists, and one that is silent is read for
    // less than 30.)
    until("no chat is read any more", || {
        let stream = lock(&server.streams).pop_front();
        let Some(stream) = stream else {
            return (lists() > quiet_since + 100).then_some(());
        };
        quiet_since = lists();
        if stream.params["pane_id"] == "w1:p2" {
            stream.say(json!({ "id": "s", "result": { "epoch": "h" } }));
            open.push(stream);
        } else if broke < 3 {
            broke += 1;
        } else {
            stream.say(request("w1:p1", "r1"));
            open.push(stream);
        }
        None
    });
    assert_eq!(broke, 3);
    let whole = deck.node.whole();
    let ask = |pane: &str| whole["agents"][pane]["asks"][0]["answerable"].clone();
    assert_eq!((ask("w1:p1"), ask("w1:p2")), (json!(true), json!(false)));
}

/// The replay of an old chat on a slow link, with the request at its end.
#[test]
fn a_long_replay_is_read_to_its_end() {
    let temp = Temp::new("long");
    let server = older_server(2, &[1]);
    *lock(&server.slow) = Duration::from_millis(5);
    let pace = Pace {
        silence: Duration::from_millis(200),
        poll: Duration::from_millis(50),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, server.clone(), pace);
    let stream = server.stream_of("deck.agent.subscribe");
    let lists = server.called("deck.agent.list").len();
    let old = json!({ "event": "deck.agent.event", "data": { "pane_id": "w1:p1", "epoch": "h", "seq": 1, "msg": {} } });
    // All that the server has of it is on its way at once.
    stream.say_all(vec![old.clone(); 150]);
    until("a list beside a full lane", || {
        (server.called("deck.agent.list").len() > lists + 1).then_some(())
    });
    assert!(stream.unread.load(Ordering::SeqCst) > KEPT);
    let lists = server.called("deck.agent.list").len();
    let started = Instant::now();
    while started.elapsed() < pace.silence * 4 {
        stream.say(old.clone());
        std::thread::sleep(Duration::from_millis(10));
    }
    // The other chats are not forgotten meanwhile.
    until("a list", || {
        stream.say(old.clone());
        (server.called("deck.agent.list").len() > lists).then_some(())
    });
    stream.say(request("w1:p1", "r1"));
    until("the request", || {
        let whole = deck.node.whole();
        (whole["agents"]["w1:p1"]["asks"][0]["answerable"] == true).then_some(())
    });
    assert_eq!(server.opened("deck.agent.subscribe"), 1);
}

#[test]
fn a_chat_that_was_cut_off_by_the_limit_is_read_again() {
    let temp = Temp::new("limit");
    let server = older_server(2, &[1]);
    let pace = Pace {
        poll: Duration::from_millis(20),
        longest: Duration::from_millis(100),
        ..QUICK
    };
    let deck = deck_at(&temp, AT, server.clone(), pace);
    // More often than a silent chat would be.
    let mut stream = server.stream_of("deck.agent.subscribe");
    for _ in 0..5 {
        stream = until("the next try", || {
            stream.say(json!({ "event": "deck.agent.event", "data": { "msg": {} } }));
            lock(&server.streams).pop_front()
        });
    }
    until("the request", || {
        // (On a slow machine this one may be cut off too.)
        if let Some(next) = lock(&server.streams).pop_front() {
            stream = next;
        }
        stream.say(request("w1:p1", "r1"));
        let whole = deck.node.whole();
        (whole["agents"]["w1:p1"]["asks"][0]["answerable"] == true).then_some(())
    });
}

#[test]
fn an_answer_is_shown_again_only_by_a_list_that_began_after_it() {
    let mut state = State::default();
    let set = json!({ "asks": [{ "request_id": "r1", "more": true }] });
    state.has_older(BTreeMap::from([("p".to_string(), Arc::new(set))]));
    let before = Instant::now();
    std::thread::sleep(Duration::from_millis(20));
    state.hide(("p".into(), "r1".into()), u64::MAX);
    state.unhide(|answered| answered.at < before);
    assert_eq!(state.answered.len(), 1);
    std::thread::sleep(Duration::from_millis(20));
    let after = Instant::now();
    state.unhide(|answered| answered.at < after);
    assert!(state.answered.is_empty());
}

#[test]
fn what_is_not_a_deck_server_is_left_alone() {
    let not = HerdrError::Api {
        method: "deck.agent.node".into(),
        message: "invalid request: unknown variant `deck.agent.node`".into(),
    };
    assert_eq!(not_here(&not), Some(Way::None));
    assert_eq!(not_here(&unknown("deck.agent.node")), Some(Way::Older));
    let other = HerdrError::Shape("x".into());
    assert_eq!(not_here(&other), None);
}

// ---- the chat on screen ---------------------------------------------------------------

fn snapshot(epoch: &str, seq: u64) -> Value {
    json!({ "event": "deck.chat.snapshot", "data": {
        "pane_id": "w1:p1", "epoch": epoch, "seq": seq, "resumed": false, "events": [] } })
}

fn token(seq: u64) -> Value {
    json!({ "event": "deck.chat.event", "data": { "seq": seq, "msg": { "type": "assistant" } } })
}

#[test]
fn nothing_of_a_chat_that_was_left_reaches_the_webview() {
    let temp = Temp::new("left");
    let deck = deck(&temp);
    let _node = deck.connected();
    let chats = Chats::default();
    let first = chats.open(deck.node.clone(), "w1:p1");
    let left = deck.server.stream_of("deck.agent.chat");
    left.say(snapshot("h", 1));
    until("the first chat", || deck.page.events(chat::EVENT).pop());
    chats.ack(first, 1);
    let second = chats.open(deck.node.clone(), "w1:p2");
    let seen = deck.page.events(chat::EVENT).len();
    left.say_all((2..50).map(token).collect());
    let stream = deck.server.stream_of("deck.agent.chat");
    stream.say(snapshot("k", 1));
    let shown = until("the second chat", || {
        deck.page.events(chat::EVENT).get(seen).cloned()
    });
    assert_eq!(
        (&shown["gen"], &shown["pane_id"]),
        (&json!(second), &json!("w1:p2"))
    );
    a_while();
    let late = deck.page.events(chat::EVENT)[seen..].to_vec();
    assert!(late.iter().all(|e| e["gen"] == second));
    // Closing the one before does not end this one.
    chats.close(first);
    chats.ack(second, 1);
    stream.say(token(2));
    until("still open", || {
        deck.page.events(chat::EVENT).get(seen + 1).cloned()
    });
}

#[test]
fn a_chat_goes_on_after_a_break_and_ends_with_its_pane() {
    let temp = Temp::new("chat");
    let deck = deck(&temp);
    let node = deck.connected();
    let chats = Chats::default();
    let gen = chats.open(deck.node.clone(), "w1:p1");
    let stream = deck.server.stream_of("deck.agent.chat");
    stream.say_all(vec![snapshot("h", 4), token(6)]);
    // The webview confirms all it gets.
    let lines = || -> Vec<Value> {
        let events = deck.page.events(chat::EVENT);
        if let Some(last) = events.last() {
            chats.ack(gen, last["n"].as_u64().unwrap());
        }
        let lines = events
            .iter()
            .flat_map(|e| e["lines"].as_array().unwrap().clone());
        lines.collect()
    };
    let has = |event: &str| lines().iter().any(|l| l["event"] == event);
    until("the event", || has("deck.chat.event").then_some(()));
    drop(stream);
    until("the break", || has("deck.chat.link").then_some(()));
    let stream = deck.server.stream_of("deck.agent.chat");
    assert_eq!(
        stream.params,
        json!({ "pane_id": "w1:p1", "epoch": "h", "after_seq": 6 })
    );

    node.batch(
        9,
        json!([
            { "rev": 9, "kind": "pane", "id": "w1:p1", "gone": true },
            { "rev": 10, "kind": "agent", "id": "w1:p1", "gone": true },
        ]),
    );
    until("the pane is gone", || {
        deck.node.whole()["agents"]
            .get("w1:p1")
            .is_none()
            .then_some(())
    });
    drop(stream);
    until("closed", || has("deck.chat.closed").then_some(()));
    a_while();
    assert_eq!(deck.server.opened("deck.agent.chat"), 2);
}

/// Its host is still coming back after a restart of the server.
#[test]
fn a_chat_the_server_does_not_know_yet_is_tried_again() {
    let temp = Temp::new("not-yet");
    let deck = deck(&temp);
    let _node = deck.connected();
    let chats = Chats::default();
    chats.open(deck.node.clone(), "w1:p1");
    let error = json!({ "code": "agent_not_found", "message": "no headless agent in pane w1:p1" });
    let first = deck.server.stream_of("deck.agent.chat");
    first.say(json!({ "id": "c", "error": error }));
    let stream = deck.server.stream_of("deck.agent.chat");
    assert_eq!(stream.params["after_seq"], Value::Null);
    // The server answered: that is no lost link.
    let told = deck.page.events(chat::EVENT);
    let events: Vec<_> = told
        .iter()
        .flat_map(|e| e["lines"].as_array().unwrap())
        .collect();
    assert_eq!(
        events,
        [&json!({ "event": "deck.chat.absent", "data": {} })]
    );
}

/// A break is shown until the chat's stream is back: not for the rest of a long pause.
#[test]
fn a_chat_is_opened_again_as_soon_as_its_node_is_back() {
    let temp = Temp::new("back");
    let deck = deck(&temp);
    let node = deck.connected();
    let chats = Chats::default();
    chats.open(deck.node.clone(), "w1:p1");
    let stream = deck.server.stream_of("deck.agent.chat");
    stream.say(snapshot("h", 4));
    until("the first chat", || deck.page.events(chat::EVENT).pop());
    drop(node);
    drop(stream);
    until("the break", || (deck.stage() != "live").then_some(()));
    // The server is away for so many tries that the next pause is up to 10 s.
    for _ in 0..6 {
        drop(deck.server.stream_of("deck.agent.chat"));
    }
    let _node = deck.continued();
    let back = Instant::now();
    let stream = deck.server.stream_of("deck.agent.chat");
    assert!(
        back.elapsed() < Duration::from_secs(1),
        "{:?}",
        back.elapsed()
    );
    assert_eq!(stream.params["after_seq"], 4);
}

// ---- commands ---------------------------------------------------------------------------

#[test]
fn a_request_in_a_closed_chat_is_told_and_answered_once() {
    let temp = Temp::new("hold");
    let deck = deck(&temp);
    let stream = deck.connected();
    let ask = json!({ "request_id": "r9", "tool": "Bash", "input": { "command": "ls" } });
    let waits = json!({ "status": "blocked", "asks": [ask] });
    stream.batch(9, json!([second_chat(9, waits.clone())]));
    until("the request", || (deck.news() == ["r9"]).then_some(()));

    let asks = || {
        deck.node.whole()["agents"]["w1:p2"]["asks"]
            .as_array()
            .unwrap()
            .len()
    };
    let answer = || json!({ "request_id": "r9", "response": { "behavior": "allow" } });
    deck.server.answer(
        "deck.agent.respond",
        Ok(json!({ "queued": false, "rev": 11, "ops": 4 })),
    );
    let outcome = deck.node.command("w1:p2", "respond", answer());
    assert!(matches!(outcome, Outcome::Ok { .. }));
    assert_eq!(asks(), 0, "hidden at once");
    assert!(refused(&deck.node.command("w1:p2", "respond", answer())));
    assert_eq!(deck.server.called("deck.agent.respond").len(), 1);

    // An older record is still on its way.
    stream.batch(10, json!([second_chat(10, waits)]));
    until("rev 10", || {
        let state = lock(&deck.node.state);
        (state.fold.agent("w1:p2")?.rev == 10).then_some(())
    });
    assert_eq!(asks(), 0);
    stream.batch(11, json!([second_chat(11, json!({}))]));
    until("rev 11", || {
        lock(&deck.node.state).answered.is_empty().then_some(())
    });
    assert_eq!(asks(), 0);
}

fn broken() -> HerdrError {
    io::Error::new(io::ErrorKind::UnexpectedEof, "broken").into()
}

fn no_connection(kind: io::ErrorKind) -> HerdrError {
    HerdrError::Connect {
        path: AT.into(),
        source: kind.into(),
        hint: "",
    }
}

#[test]
fn an_interrupt_does_not_overtake_the_message_it_is_for() {
    let temp = Temp::new("interrupt");
    let deck = deck(&temp);
    let stream = deck.connected();
    stream.batch(8, json!([second_chat(8, json!({}))]));
    let status = |wanted: &str| {
        until(wanted, || {
            let state = lock(&deck.node.state);
            let agent = state.fold.agent("w1:p2")?;
            (agent.set["status"] == wanted).then_some(())
        });
    };
    status("idle");
    let (send, interrupt) = ("deck.agent.send", "deck.agent.interrupt");
    lock(&deck.server.always).extend([(send, json!({})), (interrupt, json!({}))]);
    let interrupts = || deck.server.called(interrupt).len();
    lock(&deck.server.held).insert(send);
    std::thread::scope(|threads| {
        threads.spawn(|| deck.node.command("w1:p2", "send", json!({ "text": "hi" })));
        until("sent", || {
            (!deck.server.called(send).is_empty()).then_some(())
        });
        // Another chat's has nothing to wait for.
        deck.node.command("w1:p1", "interrupt", json!({}));
        let others = interrupts();
        threads.spawn(|| deck.node.command("w1:p2", "interrupt", json!({})));
        a_while();
        let before = interrupts();
        lock(&deck.server.held).remove(send);
        assert_eq!((others, before), (1, 1), "it would come before the message");
        until("the interrupt", || (interrupts() == 2).then_some(()));
        // What is sent after it does not delay it, and is not hit by it.
        until("sent", || lock(&deck.node.sending).is_empty().then_some(()));
        let from = lock(&deck.server.calls).len();
        lock(&deck.server.held).insert(send);
        threads.spawn(|| deck.node.command("w1:p2", "send", json!({ "text": "A" })));
        until("sent", || {
            (deck.server.called(send).len() == 2).then_some(())
        });
        threads.spawn(|| deck.node.command("w1:p2", "interrupt", json!({})));
        until("pressed", || {
            (lock(&deck.node.sending).len() == 2).then_some(())
        });
        threads.spawn(|| deck.node.command("w1:p2", "send", json!({ "text": "B" })));
        until("sent too", || {
            (lock(&deck.node.sending).len() == 3).then_some(())
        });
        a_while();
        lock(&deck.server.held).remove(send);
        until("all", || lock(&deck.node.sending).is_empty().then_some(()));
        let calls = lock(&deck.server.calls)[from..].to_vec();
        let ours = calls.iter().filter(|(m, _)| m == send || m == interrupt);
        let order: Vec<&str> = ours
            .map(|(m, params)| params["text"].as_str().unwrap_or(m))
            .collect();
        assert_eq!(order, ["A", interrupt, "B"]);

        // A turn runs: it is for that one, and goes at once.
        lock(&deck.server.held).insert(send);
        stream.batch(9, json!([second_chat(9, json!({ "status": "working" }))]));
        status("working");
        threads.spawn(|| {
            deck.node
                .command("w1:p2", "send", json!({ "text": "more" }))
        });
        until("sent", || {
            (deck.server.called(send).len() == 4).then_some(())
        });
        deck.node.command("w1:p2", "interrupt", json!({}));
        let at_once = interrupts();
        lock(&deck.server.held).remove(send);
        assert_eq!(at_once, 4);
    });
}

#[test]
fn what_became_of_a_command() {
    let temp = Temp::new("ops");
    let deck = deck(&temp);
    let _node = deck.connected();
    let send = |answer: Answer, op: Vec<Answer>| {
        deck.server.answer("deck.agent.send", answer);
        op.into_iter()
            .for_each(|a| deck.server.answer("deck.agent.op", a));
        let outcome = deck.node.command("w1:p1", "send", json!({ "text": "hi" }));
        assert!(lock(&deck.server.answers)["deck.agent.op"].is_empty());
        outcome
    };
    let ok = |result: Value| Outcome::Ok { result };
    let unsure = |outcome: &Outcome| matches!(outcome, Outcome::NotConfirmed { .. });
    deck.server.answer("deck.agent.op", Ok(Value::Null));
    lock(&deck.server.answers)
        .get_mut("deck.agent.op")
        .unwrap()
        .clear();

    let reply = json!({ "queued": false, "ops": 5 });
    assert_eq!(send(Ok(reply.clone()), vec![]), ok(reply.clone()));
    assert!(refused(&send(Err(unknown("deck.agent.send")), vec![])));
    // Nobody was there to take it.
    assert!(refused(&send(
        Err(no_connection(io::ErrorKind::NotFound)),
        vec![]
    )));
    assert!(deck.server.called("deck.agent.op").is_empty());

    let done = json!({ "state": "done", "result": reply, "ops": 6 });
    let running = json!({ "state": "running", "ops": 6 });
    let ops = vec![Err(broken()), Ok(running), Ok(done)];
    assert_eq!(send(Err(broken()), ops), ok(reply));
    let failed = json!({ "state": "done", "error": { "code": "x", "message": "no" }, "ops": 6 });
    assert!(refused(&send(Err(broken()), vec![Ok(failed)])));
    let never = json!({ "state": "refused", "ops": 7 });
    let gone = no_connection(io::ErrorKind::ConnectionAborted);
    assert!(refused(&send(Err(gone), vec![Ok(never)])));
    assert!(unsure(&send(
        Err(broken()),
        vec![Ok(json!({ "state": "unknown", "ops": 7 }))]
    )));
    // Another process answers.
    assert!(unsure(&send(
        Err(broken()),
        vec![Err(unknown("other_epoch"))]
    )));

    let sent = deck.server.called("deck.agent.send");
    assert_eq!(sent.len(), 8, "never sent again");
    let ids: HashSet<&str> = sent
        .iter()
        .map(|p| p["op"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(
        (&sent[0]["op"]["epoch"], &sent[0]["op"]["ops"]),
        (&json!("e1"), &json!(0))
    );
    assert_eq!(sent[1]["op"]["ops"], 5);
    let asked = deck.server.called("deck.agent.op");
    assert!(asked
        .iter()
        .all(|p| ids.contains(p["id"].as_str().unwrap())));
}

#[test]
fn what_became_of_a_message() {
    let temp = Temp::new("fate");
    let deck = deck(&temp);
    let _node = deck.connected();
    let ask = |answer: Answer| {
        deck.server.answer("deck.agent.op", answer);
        deck.node.fate("w1:p1", "u-1")
    };
    let begun = json!({ "state": "begun", "written": false });
    assert_eq!(ask(Ok(begun.clone())).unwrap(), Some(begun));
    // An older server asks for `op.id`; one before that has no such method.
    assert_eq!(ask(Err(unknown("deck.agent.op"))).unwrap(), None);
    // (The answer about a command is none about a message.)
    assert_eq!(ask(Ok(json!({ "state": "unknown" }))).unwrap(), None);
    // The link says nothing of what the server knows.
    assert!(ask(Err(broken())).is_err());
    let asked = json!({ "pane_id": "w1:p1", "uuid": "u-1" });
    assert_eq!(deck.server.called("deck.agent.op")[0], asked);
}

#[test]
fn without_the_feature_a_broken_link_is_not_confirmed() {
    let temp = Temp::new("no-op");
    let deck = deck_at(&temp, AT, older_server(1, &[]), QUICK);
    deck.reaches("older");
    deck.server.answer("deck.agent.send", Err(broken()));
    let outcome = deck.node.command("w1:p0", "send", json!({ "text": "hi" }));
    assert!(matches!(outcome, Outcome::NotConfirmed { .. }));
    assert!(deck.server.called("deck.agent.send")[0].get("op").is_none());
    assert!(deck.server.called("deck.agent.op").is_empty());
}

#[test]
fn a_directory_is_asked_for_once_also_after_a_restart() {
    let temp = Temp::new("dirs");
    let first = deck(&temp);
    first.connected();
    let dir = json!({ "hash": "beef", "kind": "models", "items": [{ "value": "m-1" }] });
    first.server.answer("deck.agent.dir", Ok(dir.clone()));
    assert_eq!(first.node.directory("beef").unwrap(), dir);
    assert_eq!(first.node.directory("beef").unwrap(), dir);
    assert_eq!(first.server.called("deck.agent.dir").len(), 1);
    drop(first);
    let again = deck(&temp);
    again.reaches("stale");
    until("the copy", || {
        (!again.node.whole()["tree"].is_null()).then_some(())
    });
    assert_eq!(again.node.directory("beef").unwrap(), dir);
}

#[test]
fn a_removed_server_leaves_nothing() {
    let temp = Temp::new("removed");
    let nodes = Nodes::new(&temp.0, Arc::new(Page::default()));
    let server = Arc::new(Server::default());
    nodes.start("deck-server", AT, server.clone(), Stop::default());
    let stream = server.stream_of("deck.agent.node");
    stream.say_all(lines(&case("a first snapshot")));
    let dir = copy::folder(&temp.0.join("nodes"), AT);
    until("the copy", || dir.join(told::FILE).exists().then_some(()));
    nodes.forget(AT);
    assert!(!dir.exists());
    assert!(nodes.state().is_empty());
}
