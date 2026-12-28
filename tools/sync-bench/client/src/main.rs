//! What Deck's start costs on a slow link, measured with Deck's own
//! connection code (`endpoint.rs`, `bridge.rs`, `herdr.rs`).
//!
//! `sync-bench base ADDRESS STATE SECONDS`: starts as Deck did before the
//! node stream (`deck.agent.list`, then one `deck.agent.subscribe` for every
//! agent) and meanwhile makes the calls a person makes: a ping a second, the
//! end of a transcript, a message to a chat. `STATE` is written by
//! `hosts.py --state`. Prints one JSON object with what was measured.

// Deck's own sources: what this program does not call is not dead there.
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/bridge.rs"]
mod bridge;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/endpoint.rs"]
mod endpoint;
#[allow(dead_code)]
#[path = "../../../../src-tauri/src/herdr.rs"]
mod herdr;

/// The two things those sources take from the rest of Deck.
mod archive {
    pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
        std::process::Command::new(program)
    }
}
mod servers {
    pub const APP_DIRS: &[&str] = &["herdr", "deck-server"];
}

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use endpoint::Endpoint;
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

    fn call(&self, kind: &'static str, method: &str, params: Value) -> Option<Value> {
        let from = Instant::now();
        let result = herdr::call(&self.at, method, params);
        let mut seen = self.seen.lock().unwrap();
        let calls = seen.calls.entry(kind).or_default();
        match result {
            Ok(v) => {
                calls.ms.push(from.elapsed().as_millis() as u64);
                Some(v)
            }
            Err(e) => {
                calls.failed.push(e.to_string());
                None
            }
        }
    }

    /// One agent's stream, as `src-tauri/src/agent.rs` keeps it.
    fn subscribe(&self, pane: &str, until: u64, agents: u64, turns: &Mutex<Vec<(String, u64)>>) {
        let Ok(mut stream) = self.at.connect(None) else {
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
    let bench = Arc::new(Bench {
        at: Endpoint::parse(address).expect("an address"),
        began: Instant::now(),
        seen: Mutex::default(),
        stop: AtomicBool::new(false),
        synced: AtomicU64::new(0),
        all_synced_ms: AtomicU64::new(0),
        streams: AtomicU64::new(0),
    });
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

    let mut probes = Vec::new();
    let mut every = |period: u64, probe: Arc<dyn Fn(&Bench, u64) + Send + Sync>| {
        let bench = bench.clone();
        probes.push(std::thread::spawn(move || {
            let mut running = Vec::new();
            for n in 0..seconds.saturating_sub(1) / period {
                let (at, bench) = (Duration::from_secs(n * period), bench.clone());
                let probe = probe.clone();
                running.push(std::thread::spawn(move || {
                    std::thread::sleep(at);
                    probe(&bench, n);
                }));
            }
            for r in running {
                let _ = r.join();
            }
        }));
    };
    every(1, Arc::new(|b, _| drop(b.call("ping", "ping", json!({})))));
    let chat = agents[0].1.clone();
    every(
        10,
        Arc::new(move |b, _| {
            let params = json!({ "session_id": chat, "tail": 1024 * 1024 });
            b.call("transcript", "deck.transcript.read", params);
        }),
    );
    // A message is answered when the chat's own stream shows the turn's end.
    let sent = Arc::new(Mutex::new(Vec::new()));
    {
        let (sent, pane) = (sent.clone(), agents[agents.len() / 2].0.clone());
        every(
            10,
            Arc::new(move |b, _| {
                let at = b.ms();
                let params = json!({ "pane_id": pane, "text": "generated message" });
                if b.call("send", "deck.agent.send", params).is_some() {
                    sent.lock().unwrap().push((pane.clone(), at));
                }
            }),
        );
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
    let seen = bench.seen.lock().unwrap();
    let calls: BTreeMap<_, _> = seen
        .calls
        .iter()
        .map(|(k, c)| {
            let mut v = spread(&c.ms);
            v["failed"] = json!(c.failed.len());
            v["first_error"] = json!(c.failed.first());
            (*k, v)
        })
        .collect();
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
        "answers": answers,
        "rss_kb": memory("VmRSS:"),
        "peak_rss_kb": memory("VmHWM:"),
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, address, state, seconds] = args.as_slice() else {
        eprintln!("usage: sync-bench base ADDRESS STATE SECONDS");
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
        other => panic!("unknown mode {other}"),
    };
    println!("{report}");
    endpoint::close_all();
    std::process::exit(0);
}
