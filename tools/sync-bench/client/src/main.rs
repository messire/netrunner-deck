//! What Deck's start costs on a slow link, measured with Deck's own
//! connection code (`endpoint.rs`, `bridge.rs`, `herdr.rs`).
//!
//! `sync-bench base ADDRESS STATE SECONDS`: starts as Deck did before the
//! node stream (`deck.agent.list`, then one `deck.agent.subscribe` for every
//! agent) and meanwhile makes the calls a person makes: a ping a second, the
//! end of a transcript, a message to a chat. `STATE` is written by
//! `hosts.py --state`. Prints one JSON object with what was measured.
//!
//! `sync-bench transport …`: is a person heard while history loads? One large
//! P3 transcript after another the whole time, and meanwhile a ping a second
//! and every 5 s a message and an answer to an open request (the first agents
//! have them: `hosts.py --holds N`, at least a fifth of SECONDS).
//!
//! The other modes start as Deck does now, with one stream for the node, and
//! are in `after.rs`; `node` reports what `base` does.

mod after;

// Deck's own sources: what this program does not call is not dead there.
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/bridge.rs"]
mod bridge;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/data_file.rs"]
mod data_file;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/endpoint.rs"]
mod endpoint;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/health.rs"]
mod health;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/herdr.rs"]
mod herdr;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/lanes.rs"]
mod lanes;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/node/mod.rs"]
mod node;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/runtime.rs"]
mod runtime;

/// What those sources take from the rest of Deck.
#[allow(dead_code)]
mod archive {
    pub struct Store;

    impl Store {
        pub fn learn_names(&self, _: &[serde_json::Value], _: &[serde_json::Value]) {}
    }

    pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
        std::process::Command::new(program)
    }
}
#[allow(dead_code)]
mod servers {
    pub const APP_DIRS: &[&str] = &["herdr", "deck-server"];

    pub struct Registry;

    impl Registry {
        pub fn primary_id(&self) -> Option<String> {
            None
        }
    }
}

// `node/commands.rs` is only compiled here. It needs Tauri by name, and the
// real one would bring a whole webview: this crate is `tauri` for it.
extern crate self as tauri;
use command::command;

#[allow(dead_code)]
pub struct AppHandle;

#[allow(dead_code)]
pub trait Emitter {
    fn emit(&self, event: &str, payload: impl serde::Serialize) -> Result<(), String>;
}

#[allow(dead_code)]
pub trait Manager {
    fn state<T: 'static>(&self) -> &T;
}

impl Emitter for AppHandle {
    fn emit(&self, _: &str, _: impl serde::Serialize) -> Result<(), String> {
        unreachable!("the bench has no window")
    }
}

impl Manager for AppHandle {
    fn state<T: 'static>(&self) -> &T {
        unreachable!("the bench has no window")
    }
}

#[allow(dead_code)]
async fn blocking<T, E>(work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    work()
}

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bridge::Cancel;
use endpoint::Endpoint;
use herdr::How;
use lanes::{Need, Prio};
use serde_json::{json, Value};

/// One kind of call: how long each took, and how many failed.
#[derive(Default)]
struct Calls {
    ms: Vec<u64>,
    failed: Vec<String>,
}

#[derive(Default)]
struct Seen {
    calls: BTreeMap<&'static str, Calls>,
    /// Bytes of events by their type, as the client got them.
    bytes: BTreeMap<String, u64>,
}

struct Bench {
    at: Endpoint,
    began: Instant,
    seen: Mutex<Seen>,
    stop: AtomicBool,
    /// Agents whose stream has reached the event it had at the start.
    synced: AtomicU64,
    all_synced_ms: AtomicU64,
    streams: AtomicU64,
}

impl Bench {
    fn ms(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn new(address: &str) -> Arc<Bench> {
        Arc::new(Bench {
            at: Endpoint::parse(address).expect("an address"),
            began: Instant::now(),
            seen: Mutex::default(),
            stop: AtomicBool::new(false),
            synced: AtomicU64::new(0),
            all_synced_ms: AtomicU64::new(0),
            streams: AtomicU64::new(0),
        })
    }

    fn call(&self, kind: &'static str, method: &str, params: Value) -> Option<Value> {
        self.call_with(kind, method, params, How::default())
    }

    fn call_with(&self, kind: &'static str, method: &str, params: Value, how: How) -> Option<Value> {
        let from = Instant::now();
        let result = herdr::call_with(&self.at, method, params, how).map_err(|e| e.to_string());
        self.note(kind, from, result)
    }

    /// A call that began at `from` has ended.
    fn note<T>(&self, kind: &'static str, from: Instant, result: Result<T, String>) -> Option<T> {
        let mut seen = self.seen.lock().unwrap();
        let calls = seen.calls.entry(kind).or_default();
        match result {
            Ok(v) => {
                calls.ms.push(from.elapsed().as_millis() as u64);
                Some(v)
            }
            Err(e) => {
                calls.failed.push(e);
                None
            }
        }
    }

    /// One agent's stream, as `src-tauri/src/agent.rs` keeps it.
    fn subscribe(&self, pane: &str, until: u64, agents: u64, turns: &Mutex<Vec<(String, u64)>>) {
        let need = Need {
            method: "deck.agent.subscribe",
            prio: Prio::P2,
            deadline: Instant::now() + Duration::from_secs(25),
            cancel: None,
        };
        let Ok(mut stream) = self.at.connect(need, true) else {
            return;
        };
        let request = json!({ "id": "s", "method": "deck.agent.subscribe", "params": { "pane_id": pane } });
        if writeln!(stream, "{request}").is_err() {
            return;
        }
        self.streams.fetch_add(1, Ordering::Relaxed);
        let mut reached = false;
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            let msg = v.pointer("/data/msg").unwrap_or(&Value::Null);
            let mut kind = msg["type"].as_str().unwrap_or("reply").to_string();
            if let Some(sub) = msg["subtype"].as_str() {
                kind = format!("{kind}/{sub}");
            }
            *self.seen.lock().unwrap().bytes.entry(kind).or_default() += line.len() as u64 + 1;
            if msg["type"] == "result" {
                turns.lock().unwrap().push((pane.to_string(), self.ms()));
            }
            let seq = v.pointer("/data/seq").and_then(Value::as_u64);
            if !reached && seq.is_some_and(|s| s >= until) {
                reached = true;
                if self.synced.fetch_add(1, Ordering::Relaxed) + 1 == agents {
                    self.all_synced_ms.store(self.ms(), Ordering::Relaxed);
                }
            }
        }
    }

    /// What the calls took, by kind.
    fn calls(&self) -> BTreeMap<&'static str, Value> {
        let seen = self.seen.lock().unwrap();
        let of = |c: &Calls| {
            let mut v = spread(&c.ms);
            v["failed"] = json!(c.failed.len());
            let late = c.ms.iter().filter(|ms| **ms > 15_000).count();
            let timed_out = c.failed.iter().filter(|e| e.contains("timed out")).count();
            v["over_15s"] = json!(late + timed_out);
            v["first_error"] = json!(c.failed.first());
            v
        };
        seen.calls.iter().map(|(k, c)| (*k, of(c))).collect()
    }
}

/// Run `probe` every `period` seconds, whether or not the last one has ended.
fn every(
    bench: &Arc<Bench>,
    seconds: u64,
    period: u64,
    probe: impl Fn(&Bench, u64) + Send + Sync + 'static,
) -> Vec<JoinHandle<()>> {
    let probe = Arc::new(probe);
    (0..seconds.saturating_sub(1) / period)
        .map(|n| {
            let (bench, probe) = (bench.clone(), probe.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(n * period));
                probe(&bench, n);
            })
        })
        .collect()
}

fn spread(ms: &[u64]) -> Value {
    let mut ms = ms.to_vec();
    ms.sort_unstable();
    let at = |q: f64| ms.get(((ms.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({ "count": ms.len(), "p50_ms": at(0.5), "p95_ms": at(0.95), "max_ms": ms.last() })
}

/// A line of `/proc/self/status`, in KB.
fn memory(key: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = text.lines().find(|l| l.starts_with(key))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn base(address: &str, agents: Vec<(String, String, u64)>, seconds: u64) -> Value {
    let bench = Bench::new(address);
    let ping = bench.call("first_ping", "ping", json!({}));
    let connected = ping.is_some().then(|| bench.ms());
    bench.call("tree", "pane.list", json!({}));
    let list = bench.call("list", "deck.agent.list", json!({}));
    let shown = list.is_some().then(|| bench.ms());

    let turns = Arc::new(Mutex::new(Vec::new()));
    let total = agents.len() as u64;
    for (pane, _, seq) in agents.clone() {
        let (bench, turns) = (bench.clone(), turns.clone());
        std::thread::spawn(move || bench.subscribe(&pane, seq, total, &turns));
    }

    let mut probes = every(&bench, seconds, 1, |b, _| drop(b.call("ping", "ping", json!({}))));
    let chat = agents[0].1.clone();
    probes.extend(every(&bench, seconds, 10, move |b, _| {
        let params = json!({ "session_id": chat, "tail": 1024 * 1024 });
        b.call("transcript", "deck.transcript.read", params);
    }));
    // A message is answered when the chat's own stream shows the turn's end.
    let sent = Arc::new(Mutex::new(Vec::new()));
    {
        let (sent, pane) = (sent.clone(), agents[agents.len() / 2].0.clone());
        probes.extend(every(&bench, seconds, 10, move |b, _| {
            let at = b.ms();
            let params = json!({ "pane_id": pane, "text": "generated message" });
            if b.call("send", "deck.agent.send", params).is_some() {
                sent.lock().unwrap().push((pane.clone(), at));
            }
        }));
    }
    for p in probes {
        let _ = p.join();
    }
    while bench.ms() < seconds * 1000 {
        std::thread::sleep(Duration::from_millis(100));
    }
    bench.stop.store(true, Ordering::Relaxed);

    // The n-th message to a chat was answered by the n-th end of its turns.
    let turns = turns.lock().unwrap();
    let mut answered = Vec::new();
    let mut unanswered = 0;
    let mut sent = sent.lock().unwrap().clone();
    sent.sort_by_key(|s| s.1);
    for (n, (pane, at)) in sent.iter().enumerate() {
        match turns.iter().filter(|(p, _)| p == pane).nth(n) {
            Some((_, end)) => answered.push(end.saturating_sub(*at)),
            None => unanswered += 1,
        }
    }
    let calls = bench.calls();
    let seen = bench.seen.lock().unwrap();
    let mut answers = spread(&answered);
    answers["unanswered"] = json!(unanswered);
    let synced_ms = bench.all_synced_ms.load(Ordering::Relaxed);
    json!({
        "mode": "base",
        "agents": total,
        "seconds": bench.ms() / 1000,
        "connected_ms": connected,
        "shown_ms": shown,
        "streams": bench.streams.load(Ordering::Relaxed),
        "synced_agents": bench.synced.load(Ordering::Relaxed),
        "synced_ms": (synced_ms > 0).then_some(synced_ms),
        "event_bytes": seen.bytes.values().sum::<u64>(),
        "bytes_by_type": seen.bytes,
        "calls": calls,
        "lanes": lanes::lanes(),
        "answers": answers,
        "rss_kb": memory("VmRSS:"),
        "peak_rss_kb": memory("VmHWM:"),
    })
}

/// One large P3 transcript after another until `over`.
fn history(bench: &Arc<Bench>, agents: &[(String, String, u64)], over: &Cancel) -> JoinHandle<()> {
    let (bench, over) = (bench.clone(), over.clone());
    let chats: Vec<String> = agents.iter().take(4).map(|a| a.1.clone()).collect();
    std::thread::spawn(move || {
        for chat in chats.iter().cycle() {
            if over.is_cancelled() {
                break;
            }
            let params = json!({ "session_id": chat, "tail": 2 * 1024 * 1024 });
            // Longer than Deck waits: what is measured is the others.
            let how = How {
                prio: Some(Prio::P3),
                timeout: Some(Duration::from_secs(600)),
                cancel: Some(&over),
            };
            if bench.call_with("history", "deck.transcript.read", params, how).is_none() {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    })
}

fn transport(address: &str, agents: Vec<(String, String, u64)>, seconds: u64) -> Value {
    let bench = Bench::new(address);
    bench.call("first_ping", "ping", json!({}));
    let over = Cancel::default();
    let history = history(&bench, &agents, &over);
    let mut probes = every(&bench, seconds, 1, |b, _| drop(b.call("ping", "ping", json!({}))));
    let pane = agents[agents.len() / 2].0.clone();
    probes.extend(every(&bench, seconds, 5, move |b, _| {
        let params = json!({ "pane_id": pane, "text": "generated message" });
        b.call("send", "deck.agent.send", params);
    }));
    // The last event of an agent with an open request is that request.
    probes.extend(every(&bench, seconds, 5, move |b, n| {
        let (pane, _, seq) = &agents[n as usize];
        let params = json!({
            "pane_id": pane,
            "request_id": format!("req-{n}-{seq}"),
            "response": { "behavior": "allow", "updatedInput": {} },
        });
        b.call("respond", "deck.agent.respond", params);
    }));
    for p in probes {
        let _ = p.join();
    }
    while bench.ms() < seconds * 1000 {
        std::thread::sleep(Duration::from_millis(100));
    }
    let at_the_end = lanes::lanes();
    over.cancel();
    let _ = history.join();
    json!({
        "mode": "transport",
        "seconds": bench.ms() / 1000,
        "calls": bench.calls(),
        "lanes": at_the_end,
        "peak_rss_kb": memory("VmHWM:"),
    })
}

/// The exit status of a run that measured less than it should. The report is
/// whole all the same.
const TOO_FEW: i32 = 3;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, address, state, seconds] = args.as_slice() else {
        eprintln!("usage: sync-bench MODE ADDRESS STATE SECONDS");
        std::process::exit(2);
    };
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(state).expect("the hosts' state file")).expect("JSON");
    let agents: Vec<(String, String, u64)> = state
        .as_array()
        .expect("a list")
        .iter()
        .map(|a| {
            let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
            (text("pane"), text("session"), a["seq"].as_u64().unwrap_or(0))
        })
        .collect();
    let seconds = seconds.parse().expect("seconds");
    let report = match mode.as_str() {
        "base" => base(address, agents, seconds),
        "transport" => transport(address, agents, seconds),
        other => after::run(other, address, agents, seconds),
    };
    println!("{report}");
    lanes::close_all();
    let too_few = report["reached"] == false;
    if too_few {
        eprintln!("fewer probes were answered than wanted: give it more SECONDS");
    }
    std::process::exit(if too_few { TOO_FEW } else { 0 });
}
