//! Deck as it starts with the node stream (docs/adr/0017-node-sync.md): its
//! own `node/`, with this program in the place of the webview.
//!
//! * `node`: cold, with the probes and the report of `base`; `warm`: the same
//!   with the copy of a start just before;
//! * `restarts`: a cold start, five warm ones, five that are stopped while
//!   they synchronize, and one after them;
//! * `cut`, `server`, `hosts`: the link is cut for `CUT` seconds, the server
//!   or the hosts start again, 5 s after everything was known;
//! * `cursor`: starts with a cursor the server cannot go on from;
//! * `probes`: 100 pings and 100 first pages of a transcript, while P3 history
//!   loads the whole time (and `hosts.py --rate` makes events).
//!
//! * `health`: for `tools/health-bench`, in `after/monitor.rs`.
//!
//! `run.sh` does what needs another process ([`order`]). Each mode ends with
//! `check`: what Deck has against what the hosts have.

mod monitor;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bridge::Cancel;
use crate::herdr::{How, Result};
use crate::node::{Node, Nodes, Out, Wire};
use crate::runtime::{HerdrRuntime, SharedRuntime};
use crate::{every, history, lanes, memory, spread, Bench};

const SERVER: &str = "bench";
/// Longer than any of it should take; what is not there by then is reported
/// as missing.
const PATIENCE: Duration = Duration::from_secs(120);

/// Pane, session and last event, as `hosts.py --state` has them.
type Agents = Vec<(String, String, u64)>;

fn file(name: &str) -> PathBuf {
    let path = std::env::var_os(name);
    path.unwrap_or_else(|| panic!("run.sh sets {name}")).into()
}

/// Has `run.sh` do something outside of this process; returns when it is done.
fn order(what: &str) {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Relaxed) + 1;
    std::fs::write(file("ORDERS"), format!("{n} {what}\n")).expect("run.sh reads orders");
    let done = || std::fs::read_to_string(file("DONE")).is_ok_and(|d| d.trim() == n.to_string());
    assert!(wait(done), "run.sh did not {what}");
}

/// Whether it came true in time.
fn wait(is: impl Fn() -> bool) -> bool {
    let until = Instant::now() + PATIENCE;
    while !is() {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Bytes that left each end of the link so far, as `link.py` counts them.
fn on_link() -> (u64, u64) {
    let text = std::fs::read_to_string(file("LINK_STATS")).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let of = |way: &str| v[way]["bytes"].as_u64().unwrap_or(0);
    (of("a_to_b"), of("b_to_a"))
}

/// Deck's connection to the server, with a meter on the stream.
struct Meter {
    rt: SharedRuntime,
    bench: Arc<Bench>,
    bytes: Mutex<BTreeMap<String, u64>>,
    /// How the server answered each stream.
    modes: Mutex<Vec<String>>,
    /// When the server last said that nothing else is on its way.
    whole_ms: AtomicU64,
    /// Said instead of what the copy has, once.
    forged: Mutex<Option<(&'static str, Value)>>,
}

impl Meter {
    fn saw(&self, line: &Value) {
        let size = |v: &Value| v.to_string().len() as u64;
        let all = size(line) + 1;
        let mut bytes = self.bytes.lock().unwrap();
        let mut add = |kind: &str, n| *bytes.entry(kind.into()).or_default() += n;
        if let Some(head) = line.get("result") {
            add("head", all);
            let mode = head["mode"].as_str().unwrap_or("none");
            self.modes.lock().unwrap().push(mode.into());
            return;
        }
        let mut of_items = 0;
        for item in line["data"]["items"].as_array().into_iter().flatten() {
            let kind = item["kind"].as_str().unwrap_or("item");
            let ids = if item.get("ids").is_some() {
                "/ids"
            } else {
                ""
            };
            add(&format!("{kind}{ids}"), size(item));
            of_items += size(item);
        }
        add(line["event"].as_str().unwrap_or("reply"), all - of_items);
    }
}

impl Wire for Meter {
    fn call(&self, method: &str, params: Value, how: How) -> Result<Value> {
        Wire::call(&self.rt, method, params, how)
    }

    fn stream(
        &self,
        method: &str,
        mut params: Value,
        cancel: &Cancel,
        on_line: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()> {
        if let Some((key, value)) = self.forged.lock().unwrap().take() {
            params[key] = value;
        }
        self.bench.streams.fetch_add(1, Relaxed);
        Wire::stream(&self.rt, method, params, cancel, &mut |line| {
            self.saw(&line);
            let whole = line.get("event").is_some() && line["data"]["more"] != true;
            let goes_on = on_line(line);
            if whole {
                self.whole_ms.store(self.bench.ms(), Relaxed);
            }
            goes_on
        })
    }
}

/// What a user was told, over all starts with the same copy.
#[derive(Default)]
struct Memory {
    /// Ids that a Deck without a copy found there.
    known: BTreeSet<String>,
    first_seen: bool,
    told: BTreeSet<(String, String, String)>,
    repeated: u64,
}

/// What the webview shows.
#[derive(Default)]
struct Screen {
    status: Value,
    agents: BTreeMap<String, Value>,
    shown_ms: Option<u64>,
    /// Every agent is there and up to date, since when, and what it took.
    synced: Option<Value>,
    /// The number of a chat's newest answer, each time it was another one.
    replies: Vec<(String, u64, u64)>,
}

fn reply_id(agent: &Value) -> Option<&str> {
    agent["last_reply"]["id"].as_str()
}

fn ask_ids(agent: &Value) -> BTreeSet<&str> {
    let asks = agent["asks"].as_array().into_iter().flatten();
    asks.filter_map(|a| a["request_id"].as_str()).collect()
}

impl Screen {
    fn live(&self) -> bool {
        self.status["state"] == "live"
    }

    fn has(&self, pane: &str) -> bool {
        self.agents.get(pane).is_some_and(|a| a["away"] != true)
    }

    fn up_to_date(&self, agents: &Agents) -> usize {
        let there = agents.iter().filter(|a| self.live() && self.has(&a.0));
        there.count()
    }

    fn draw(&mut self, event: &Value, now: u64) {
        self.status = event["status"].clone();
        for (pane, agent) in event["agents"].as_object().into_iter().flatten() {
            if agent.is_null() {
                self.agents.remove(pane);
                continue;
            }
            let turn = reply_id(agent).and_then(|id| id.rsplit('-').next()?.parse().ok());
            let before = self.agents.insert(pane.clone(), agent.clone());
            if let Some(turn) = turn {
                if before.as_ref().and_then(reply_id) != reply_id(agent) {
                    self.replies.push((pane.clone(), turn, now));
                }
            }
        }
        if self.shown_ms.is_none() && (event["tree"].is_object() || !self.agents.is_empty()) {
            self.shown_ms = Some(now);
        }
    }
}

/// Events go to the thread that draws; `None`: it ends.
struct Webview(Sender<Option<Value>>);

impl Out for Webview {
    fn emit(&self, event: &str, payload: Value) {
        if event == crate::node::EVENT {
            let _ = self.0.send(Some(payload));
        }
    }

    fn names(&self, _: &[Value], _: &[Value]) {}
}

/// One Deck, from its start to its end.
struct Deck {
    bench: Arc<Bench>,
    agents: Arc<Agents>,
    nodes: Arc<Nodes>,
    /// This connection's, as `servers.rs` keeps it.
    stop: Arc<AtomicBool>,
    meter: Arc<Meter>,
    screen: Arc<Mutex<Screen>>,
    memory: Arc<Mutex<Memory>>,
    began_ms: u64,
    /// Something is cut or starting: calls are counted apart.
    broken: AtomicBool,
    did: Mutex<Did>,
    webview: Sender<Option<Value>>,
    draws: Mutex<Option<JoinHandle<()>>>,
}

/// What was asked of the agents.
#[derive(Default)]
struct Did {
    /// By pane: outcomes `ok` and `not_confirmed`, and when each `ok` was sent.
    sent: BTreeMap<String, (Vec<u64>, u64)>,
    refused: u64,
    /// Requests by the outcome of their answer.
    answered: BTreeMap<String, String>,
}

impl Deck {
    fn start(
        bench: &Arc<Bench>,
        agents: &Arc<Agents>,
        memory: &Arc<Mutex<Memory>>,
        forged: Option<(&'static str, Value)>,
    ) -> Arc<Deck> {
        let began_ms = bench.ms();
        let link = on_link();
        let (webview, events) = channel();
        let nodes = Arc::new(Nodes::new(
            &file("COPY_DIR"),
            Arc::new(Webview(webview.clone())),
        ));
        let meter = Arc::new(Meter {
            rt: Arc::new(HerdrRuntime::new(bench.at.clone())),
            bench: bench.clone(),
            bytes: Mutex::default(),
            modes: Mutex::default(),
            whole_ms: AtomicU64::new(0),
            forged: Mutex::new(forged),
        });
        let screen = Arc::new(Mutex::new(Screen::default()));
        let stop = Arc::new(AtomicBool::new(false));
        nodes.start(SERVER, &bench.at.address(), meter.clone(), stop.clone());
        let node = nodes.get(SERVER).expect("just started");
        let draws = {
            let (bench, agents, memory) = (bench.clone(), agents.clone(), memory.clone());
            let (screen, meter) = (screen.clone(), meter.clone());
            std::thread::spawn(move || {
                while let Ok(Some(event)) = events.recv() {
                    let now = bench.ms() - began_ms;
                    {
                        let mut screen = screen.lock().unwrap();
                        screen.draw(&event, now);
                        if screen.synced.is_none() && screen.up_to_date(&agents) == agents.len() {
                            let (up, down) = on_link();
                            screen.synced = Some(json!({
                                "ms": now,
                                "event_bytes": meter.bytes.lock().unwrap().values().sum::<u64>(),
                                "link_up": up - link.0,
                                "link_down": down - link.1,
                            }));
                        }
                        tell(&node, &event, &screen, &mut memory.lock().unwrap());
                    }
                    node.ack(event["n"].as_u64().unwrap_or(0));
                }
            })
        };
        Arc::new(Deck {
            bench: bench.clone(),
            agents: agents.clone(),
            nodes,
            stop,
            meter,
            screen,
            memory: memory.clone(),
            began_ms,
            broken: AtomicBool::new(false),
            did: Mutex::default(),
            webview,
            draws: Mutex::new(Some(draws)),
        })
    }

    fn stop(&self) {
        self.nodes.stop(SERVER, &self.stop);
        let _ = self.webview.send(None);
        if let Some(draws) = self.draws.lock().unwrap().take() {
            let _ = draws.join();
        }
        lanes::close_all();
    }

    fn is_synced(&self) -> bool {
        self.screen.lock().unwrap().synced.is_some()
    }

    /// What this start took so far.
    fn start_report(&self, name: &str) -> Value {
        let screen = self.screen.lock().unwrap();
        json!({
            "start": name,
            "modes": *self.meter.modes.lock().unwrap(),
            "shown_ms": screen.shown_ms,
            "synced": screen.synced,
            "agents": screen.up_to_date(&self.agents),
            "bytes_by_type": *self.meter.bytes.lock().unwrap(),
        })
    }

    /// A probe, counted apart when it met what the scenario broke.
    fn probe<T>(
        &self,
        [kind, broken]: [&'static str; 2],
        work: impl FnOnce() -> std::result::Result<T, String>,
    ) -> Option<T> {
        let was_broken = self.broken.load(Relaxed);
        let from = Instant::now();
        let result = work();
        let broken = (was_broken || self.broken.load(Relaxed)).then_some(broken);
        self.bench.note(broken.unwrap_or(kind), from, result)
    }

    fn call(&self, kinds: [&'static str; 2], method: &str, params: Value) -> Option<Value> {
        let call = || crate::herdr::call_with(&self.bench.at, method, params, How::default());
        self.probe(kinds, || call().map_err(|e| e.to_string()))
    }

    fn ping(&self) {
        self.call(["ping", "ping_broken"], "ping", json!({}));
    }

    /// The end of a transcript, as a chat that is opened shows it first.
    fn page(&self, session: &str) -> Option<Value> {
        let params = json!({ "session_id": session });
        self.call(
            ["transcript", "transcript_broken"],
            "deck.transcript.page",
            params,
        )
    }

    /// `deck.agent.<method>` as the user's click does it, and its outcome.
    fn command(&self, kinds: [&'static str; 2], pane: &str, method: &str, params: Value) -> String {
        let node = self.nodes.get(SERVER).expect("it runs");
        let mut state = String::new();
        self.probe(kinds, || {
            let outcome = json!(node.command(pane, method, params));
            state = outcome["state"].as_str().unwrap_or_default().into();
            let error = || {
                outcome["error"]
                    .as_str()
                    .unwrap_or("no outcome")
                    .to_string()
            };
            (state == "ok").then_some(()).ok_or_else(error)
        });
        state
    }

    fn send(&self, pane: &str) {
        let at = self.bench.ms() - self.began_ms;
        let params = json!({ "text": "generated message" });
        let outcome = self.command(["send", "send_broken"], pane, "send", params);
        let mut did = self.did.lock().unwrap();
        if outcome == "refused" {
            did.refused += 1;
            return;
        }
        let sent = did.sent.entry(pane.into()).or_default();
        match outcome.as_str() {
            "ok" => sent.0.push(at),
            _ => sent.1 += 1,
        }
    }

    /// Allows the first request on the screen that was not answered yet.
    fn respond(&self) {
        let open = {
            let screen = self.screen.lock().unwrap();
            let mut did = self.did.lock().unwrap();
            let asks = screen.agents.iter().flat_map(|(pane, agent)| {
                let asks = agent["asks"].as_array().into_iter().flatten();
                let asks = asks.filter(|a| a["answerable"] == true);
                asks.filter_map(move |a| {
                    Some((pane.clone(), a["request_id"].as_str()?.to_string()))
                })
            });
            let open = asks
                .into_iter()
                .find(|(_, id)| !did.answered.contains_key(id));
            if let Some((_, id)) = &open {
                did.answered.insert(id.clone(), "on its way".into());
            }
            open
        };
        let Some((pane, id)) = open else {
            return;
        };
        let params = json!({
            "request_id": id, "response": { "behavior": "allow", "updatedInput": {} },
        });
        let outcome = self.command(["respond", "respond_broken"], &pane, "respond", params);
        self.did.lock().unwrap().answered.insert(id, outcome);
    }

    /// What a person does meanwhile: the calls of `base`, and an answer to a
    /// request as often as a message.
    fn person(self: &Arc<Deck>, seconds: u64, period: u64) -> Vec<JoinHandle<()>> {
        let deck = self.clone();
        let mut probes = every(&self.bench, seconds, 1, move |_, _| deck.ping());
        let deck = self.clone();
        probes.extend(every(&self.bench, seconds, period, move |_, _| {
            deck.send(&deck.agents[deck.agents.len() / 2].0);
        }));
        let deck = self.clone();
        probes.extend(every(&self.bench, seconds, period, move |_, _| {
            deck.respond()
        }));
        probes
    }

    /// The k-th message to a chat was answered by its k-th answer; one that
    /// came with a later one counts too.
    fn answers(&self) -> Value {
        let (screen, did) = (self.screen.lock().unwrap(), self.did.lock().unwrap());
        let mut answered = Vec::new();
        let mut unanswered = 0;
        for (pane, (sent, _)) in &did.sent {
            let mut sent = sent.clone();
            sent.sort_unstable();
            for (n, at) in (1..).zip(sent) {
                let reply = screen.replies.iter().find(|r| r.0 == *pane && r.1 >= n);
                match reply {
                    Some((_, _, end)) => answered.push(end.saturating_sub(at)),
                    None => unanswered += 1,
                }
            }
        }
        let mut answers = spread(&answered);
        answers["unanswered"] = json!(unanswered);
        answers
    }

    /// What Deck has against what the hosts have, once neither changes.
    fn check(&self) -> Value {
        let from = Instant::now();
        loop {
            order("quiet");
            let mut found = self.compare();
            if found["wrong"] == 0 || from.elapsed() > Duration::from_secs(30) {
                found["settled_ms"] = json!(from.elapsed().as_millis() as u64);
                return found;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    fn compare(&self) -> Value {
        let truth = std::fs::read_to_string(file("TRUTH")).expect("written by hosts.py");
        let truth: Vec<Value> = serde_json::from_str(&truth).expect("JSON");
        let facts = std::fs::read_to_string(file("FACTS")).expect("the log of hosts.py");
        let facts: Vec<Value> = facts
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let screen = self.screen.lock().unwrap();
        let memory = self.memory.lock().unwrap();
        let did = self.did.lock().unwrap();
        let told: BTreeSet<&str> = memory.told.iter().map(|(_, _, id)| id.as_str()).collect();

        let mut wrong: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut note = |what, id: &str| wrong.entry(what).or_default().push(id.into());
        if !screen.live() {
            note("not_live", SERVER);
        }
        let mut no_reply_known = 0;
        let mut expected = BTreeSet::new();
        for host in &truth {
            let pane = host["pane"].as_str().unwrap_or_default();
            expected.insert(pane);
            let Some(agent) = screen.agents.get(pane).filter(|_| screen.has(pane)) else {
                note("missing", pane);
                continue;
            };
            let asks: BTreeSet<&str> = host["asks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if agent["status"] != if asks.is_empty() { "idle" } else { "blocked" } {
                note("status", pane);
            }
            if ask_ids(agent) != asks {
                note("asks", pane);
            }
            let reply = host["reply"].as_str();
            match reply {
                Some(_) if reply_id(agent) != reply => note("last_reply", pane),
                Some(_) => {}
                None => no_reply_known += 1,
            }
            for id in asks.into_iter().chain(reply) {
                if !told.contains(id) && !memory.known.contains(id) {
                    note("not_told", id);
                }
            }
        }
        let mut sessions = BTreeSet::new();
        for (pane, agent) in &screen.agents {
            if !expected.contains(pane.as_str()) {
                note("extra", pane);
            }
            if !sessions.insert(agent["session"].as_str()) {
                note("session_twice", pane);
            }
        }
        // The hosts' side of what was asked of them.
        let count = |kind: &str, key: &str, id: &str| {
            let these = facts.iter().filter(|f| f["kind"] == kind && f[key] == id);
            these.count() as u64
        };
        let (mut ok, mut not_confirmed) = (0, 0);
        for (pane, (sent, open)) in &did.sent {
            let (sent, got) = (sent.len() as u64, count("sent", "pane", pane));
            (0..sent.saturating_sub(got)).for_each(|_| note("message_lost", pane));
            (0..got.saturating_sub(sent + open)).for_each(|_| note("message_twice", pane));
            ok += sent;
            not_confirmed += open;
        }
        for (id, outcome) in &did.answered {
            let got = count("answered", "id", id);
            if outcome == "ok" && got == 0 {
                note("decision_lost", id);
            }
            if got > 1 || (outcome == "refused" && got > 0) {
                note("decision_twice", id);
            }
        }
        (0..memory.repeated).for_each(|_| note("told_twice", SERVER));

        let of = |state: &str| did.answered.values().filter(|o| *o == state).count();
        json!({
            "wrong": wrong.values().map(Vec::len).sum::<usize>(),
            "by_kind": wrong.iter().map(|(k, ids)| (k, ids.len())).collect::<BTreeMap<_, _>>(),
            "examples": wrong.iter().map(|(k, ids)| (k, &ids[..ids.len().min(3)])).collect::<BTreeMap<_, _>>(),
            "agents": truth.len(),
            "without_a_reply": no_reply_known,
            "told": memory.told.len(),
            "sends": { "ok": ok, "not_confirmed": not_confirmed, "refused": did.refused },
            "decisions": { "ok": of("ok"), "not_confirmed": of("not_confirmed"), "refused": of("refused") },
        })
    }
}

/// The user is told what is new, which `node` keeps before the next event.
fn tell(node: &Node, event: &Value, screen: &Screen, memory: &mut Memory) {
    let news = event["news"].as_array().cloned().unwrap_or_default();
    let text = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_string();
    if screen.live() && !memory.first_seen {
        memory.first_seen = true;
        let new: BTreeSet<String> = news.iter().map(|item| text(item, "id")).collect();
        for agent in screen.agents.values() {
            let ids = ask_ids(agent).into_iter().chain(reply_id(agent));
            let known = ids.filter(|id| !new.contains(*id)).map(str::to_string);
            memory.known.extend(known);
        }
    }
    if news.is_empty() {
        return;
    }
    for item in &news {
        let id = (text(item, "session"), text(item, "what"), text(item, "id"));
        if !memory.told.insert(id) {
            memory.repeated += 1;
        }
    }
    let items: Vec<_> = serde_json::from_value(news.into()).expect("news as it was given");
    node.told(&items);
}

/// The modes of this file.
pub fn run(mode: &str, address: &str, agents: Agents, seconds: u64) -> Value {
    let agents = Arc::new(agents);
    forget_copy();
    let mut report = match mode {
        "node" => like_base(address, &agents, seconds, false),
        "warm" => like_base(address, &agents, seconds, true),
        "restarts" => restarts(address, &agents),
        "cut" | "server" | "hosts" => broken(mode, address, &agents, seconds),
        "cursor" => cursor(address, &agents),
        "probes" => probes(address, &agents, seconds),
        "health" => monitor::run(address, &agents, seconds),
        other => panic!("unknown mode {other}"),
    };
    report["mode"] = json!(mode);
    report["agents"] = json!(agents.len());
    report["rss_kb"] = json!(memory("VmRSS:"));
    report["peak_rss_kb"] = json!(memory("VmHWM:"));
    report
}

fn forget_copy() {
    let dir = file("COPY_DIR");
    if dir.exists() {
        std::fs::remove_dir_all(dir).expect("the copy goes");
    }
}

fn rest(bench: &Bench, seconds: u64) {
    let left = Duration::from_secs(seconds).saturating_sub(bench.began.elapsed());
    std::thread::sleep(left);
}

fn join(probes: Vec<JoinHandle<()>>) {
    for p in probes {
        let _ = p.join();
    }
}

/// The schedule and the report of `base`.
fn like_base(address: &str, agents: &Arc<Agents>, seconds: u64, warm: bool) -> Value {
    let memory = Arc::default();
    if warm {
        let before = Deck::start(&Bench::new(address), agents, &memory, None);
        wait(|| before.is_synced());
        before.stop();
    }
    let bench = Bench::new(address);
    let deck = Deck::start(&bench, agents, &memory, None);
    let ping = bench.call("first_ping", "ping", json!({}));
    let connected = ping.is_some().then(|| bench.ms());

    let mut probes = deck.person(seconds, 10);
    // The first one is opened while the node synchronizes.
    let first_page = Arc::new(Mutex::new(Value::Null));
    {
        let (deck, first_page) = (deck.clone(), first_page.clone());
        probes.extend(every(&bench, seconds, 10, move |b, n| {
            let (at, synced) = (b.ms(), deck.is_synced());
            let page = deck.page(&deck.agents[0].1);
            if n == 0 {
                *first_page.lock().unwrap() = json!({
                    "asked_ms": at, "ms": page.map(|_| b.ms() - at), "synced_before": synced,
                });
            }
        }));
    }
    join(probes);
    rest(&bench, seconds);

    let lanes = lanes::lanes();
    let start = deck.start_report(if warm { "warm" } else { "cold" });
    let bytes = start["bytes_by_type"].as_object().into_iter().flatten();
    let report = json!({
        "seconds": bench.ms() / 1000,
        "connected_ms": connected,
        "shown_ms": start["shown_ms"],
        "streams": bench.streams.load(Relaxed),
        "synced_agents": start["agents"],
        "synced_ms": start["synced"]["ms"],
        "event_bytes": bytes.filter_map(|(_, n)| n.as_u64()).sum::<u64>(),
        "bytes_by_type": start["bytes_by_type"],
        "synced": start["synced"],
        "stream_modes": start["modes"],
        "first_page": *first_page.lock().unwrap(),
        "calls": bench.calls(),
        "lanes": lanes,
        "answers": deck.answers(),
        "check": deck.check(),
    });
    deck.stop();
    report
}

fn restarts(address: &str, agents: &Arc<Agents>) -> Value {
    let bench = Bench::new(address);
    let memory = Arc::default();
    let mut starts = Vec::new();
    let mut start = |name: &str| {
        let deck = Deck::start(&bench, agents, &memory, None);
        wait(|| deck.is_synced());
        // (What comes too late would be missed.)
        std::thread::sleep(Duration::from_secs(1));
        starts.push(deck.start_report(name));
        deck
    };
    start("cold").stop();
    for _ in 0..5 {
        start("warm").stop();
    }
    forget_copy();
    memory.lock().unwrap().first_seen = false;
    let mut stopped = Vec::new();
    for _ in 0..5 {
        let deck = Deck::start(&bench, agents, &memory, None);
        wait(|| deck.is_synced() || deck.meter.bytes.lock().unwrap().contains_key("agent"));
        deck.stop();
        stopped.push(deck.start_report("stopped"));
    }
    let last = start("after those");
    let check = last.check();
    last.stop();
    starts.splice(6..6, stopped);
    json!({
        "seconds": bench.ms() / 1000,
        "streams": bench.streams.load(Relaxed),
        "starts": starts,
        "check": check,
    })
}

fn broken(what: &str, address: &str, agents: &Arc<Agents>, seconds: u64) -> Value {
    let bench = Bench::new(address);
    let deck = Deck::start(&bench, agents, &Arc::default(), None);
    let probes = deck.person(seconds, 5);
    wait(|| deck.is_synced());
    std::thread::sleep(Duration::from_secs(5));

    let start = deck.start_report("cold");
    let bytes_before = on_link();
    let epoch = deck.screen.lock().unwrap().status["epoch"].clone();
    deck.broken.store(true, Relaxed);
    let from = bench.ms();
    if what == "cut" {
        order("cut");
        let seconds = std::env::var("CUT").ok().and_then(|s| s.parse().ok());
        std::thread::sleep(Duration::from_secs(seconds.unwrap_or(20)));
        order("restore");
    } else {
        order(what);
    }
    let back = bench.ms();
    let up_to_date = || {
        let screen = deck.screen.lock().unwrap();
        let heard = deck.meter.whole_ms.load(Relaxed) > back;
        let another = what != "server" || screen.status["epoch"] != epoch;
        let connected = |a: &(String, String, u64)| screen.agents[&a.0]["connected"] == true;
        heard
            && another
            && screen.up_to_date(agents) == agents.len()
            && agents.iter().all(connected)
    };
    let recovered = wait(up_to_date).then(|| bench.ms());
    deck.broken.store(false, Relaxed);
    let bytes_after = on_link();

    join(probes);
    rest(&bench, seconds);
    let report = json!({
        "seconds": bench.ms() / 1000,
        "streams": bench.streams.load(Relaxed),
        "stream_modes": *deck.meter.modes.lock().unwrap(),
        "start": start,
        "broken_at_ms": from,
        "back_after_ms": back - from,
        "up_to_date_ms": recovered.map(|ms| ms - back),
        "link_up": bytes_after.0 - bytes_before.0,
        "link_down": bytes_after.1 - bytes_before.1,
        "calls": bench.calls(),
        "lanes": lanes::lanes(),
        "check": deck.check(),
    });
    deck.stop();
    report
}

fn cursor(address: &str, agents: &Arc<Agents>) -> Value {
    let bench = Bench::new(address);
    let memory = Arc::default();
    // (The server's floor is 0 until it has had to forget something that is
    // gone: it may well go on from there.)
    let starts = [
        ("cold", None),
        ("another epoch", Some(("epoch", json!("another")))),
        ("cursor 0", Some(("cursor", json!(0)))),
        (
            "a cursor of the future",
            Some(("cursor", json!(1u64 << 40))),
        ),
    ];
    let mut reports = Vec::new();
    for (name, forged) in starts {
        let deck = Deck::start(&bench, agents, &memory, forged);
        wait(|| deck.is_synced());
        std::thread::sleep(Duration::from_secs(1));
        let mut report = deck.start_report(name);
        report["check"] = deck.check();
        reports.push(report);
        deck.stop();
    }
    json!({
        "seconds": bench.ms() / 1000,
        "streams": bench.streams.load(Relaxed),
        "starts": reports,
    })
}

/// So many pings and first pages make a run of `probes`.
const EACH: u64 = 100;

/// Whether so many were answered: a run that had time for fewer proves nothing,
/// though none of them failed.
fn reached(calls: &Value) -> bool {
    let answered = |kind: &str| calls[kind]["count"].as_u64().unwrap_or(0);
    ["ping", "transcript"].iter().all(|kind| answered(kind) >= EACH)
}

/// Until there were 100 of each, or `seconds` are over.
fn probes(address: &str, agents: &Arc<Agents>, seconds: u64) -> Value {
    let bench = Bench::new(address);
    let deck = Deck::start(&bench, agents, &Arc::default(), None);
    let over = Cancel::default();
    let history = history(&bench, agents, &over);
    let pings = {
        let deck = deck.clone();
        every(&bench, seconds.min(EACH + 1), 1, move |_, _| deck.ping())
    };
    let end = Duration::from_secs(seconds);
    // One after another: nobody opens a chat before the last one is shown.
    for (_, session, _) in agents.iter().take(4).cycle().take(EACH as usize) {
        if bench.began.elapsed() > end {
            break;
        }
        deck.page(session);
    }
    join(pings);
    let lanes = lanes::lanes();
    over.cancel();
    let _ = history.join();
    let calls = json!(bench.calls());
    let report = json!({
        "wanted": EACH,
        "reached": reached(&calls),
        "seconds": bench.ms() / 1000,
        "streams": bench.streams.load(Relaxed),
        "start": deck.start_report("cold"),
        "calls": calls,
        "lanes": lanes,
        "check": deck.check(),
    });
    deck.stop();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fewer_probes_than_wanted_are_not_a_pass() {
        let calls = |pings: u64, pages: u64| {
            json!({ "ping": { "count": pings, "failed": 0 }, "transcript": { "count": pages, "failed": 0 } })
        };
        assert!(reached(&calls(101, 100)));
        assert!(!reached(&calls(101, 67)));
        assert!(!reached(&calls(99, 100)));
        assert!(!reached(&json!({})));
    }
}
