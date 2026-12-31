//! `health`: one Deck beside a server, as steady as it can be, for
//! `tools/health-bench` (#170). It has the node stream, a call of a person
//! ([`Conf::probe_ms`]) and pings, and what [`Conf::mode`] adds:
//!
//! * `off`: nothing; `background`: the pulse; `view`: the pulse and new rows
//!   every 5 s by cursor, as an open screen; `detail`: `view` with the lease.
//!
//! With [`Conf::desk`] (and built with `--features desk`) it is not this file
//! that sends beats and reads, but Deck's own engine (`src-tauri/src/health/`),
//! asked for a view every 5 s as the window does; each `view` it gave is told.
//!
//! It says on stdout, a JSON object a line, when it is `synced`, when its time
//! begins (`from`) and ends (`to`), with [`Conf::watch`] each `beat`, `page`
//! and `event` as well. The last line is the report. A line on stdin ends it.

use std::io::BufRead;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use deck_health::engine::utc_ms;
use deck_health::wire::{Ask, Page};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{Agents, Deck};
use crate::bridge::Cancel;
use crate::herdr::{call_with, HerdrError, How};
use crate::{health, history, lanes, Bench};

/// How often an open screen asks for what is new.
const READ: Duration = Duration::from_secs(5);
/// The lease is at most 5 minutes.
const RENEW: Duration = Duration::from_secs(240);
/// What the charts of the screen draw.
const DRAWN: &[&str] = &[
    "cpu_pm", "mem_avail_mib", "swap_in_bs", "swap_out_bs", "psi_mem_pm", "disk_lat_us", "disk_queue_c", "net_rx_bs", "net_tx_bs",
    "net_err", "net_drop", "q_bytes", "q_oldest_ms", "calls_open", "agents_active", "agents_stalled", "own_cpu_pm", "own_rss_kib",
];

/// `HEALTH`, a JSON object.
#[derive(Deserialize)]
struct Conf {
    mode: String,
    /// Before its time begins, s.
    #[serde(default)]
    warm: u64,
    /// Between two first pages of a short chat (P1).
    probe_ms: u64,
    /// Between two pings (P0).
    ping_ms: u64,
    /// Sessions with a transcript: a short one and a long one.
    small: String,
    big: String,
    /// P3 history the whole time.
    #[serde(default)]
    history: bool,
    #[serde(default)]
    watch: bool,
    /// Deck's own engine does it.
    #[serde(default)]
    desk: bool,
    /// The window is said to be so late, ms (`desk` only).
    #[serde(default)]
    #[cfg_attr(not(feature = "desk"), allow(dead_code))]
    late_ms: Option<f64>,
}

/// Bytes of JSON that health has cost, with the lines around it, and what came.
#[derive(Default)]
struct Paid {
    up: AtomicU64,
    down: AtomicU64,
    beats: AtomicU64,
    missed: AtomicU64,
    briefs: AtomicU64,
    reads: AtomicU64,
    rows: AtomicU64,
    /// Rows that should be there by their numbers and never came.
    holes: AtomicU64,
    /// Pages that had to wait for the server's limit.
    waits: AtomicU64,
}

impl Paid {
    fn line(&self, method: &str, params: &Value, result: &Value) {
        let up = json!({ "id": "deck-100", "method": method, "params": params });
        let down = json!({ "id": "deck-100", "result": result });
        self.up.fetch_add(up.to_string().len() as u64 + 1, Relaxed);
        self.down.fetch_add(down.to_string().len() as u64 + 1, Relaxed);
    }

    fn told(&self) -> Value {
        let n = |n: &AtomicU64| n.load(Relaxed);
        json!({
            "up": n(&self.up), "down": n(&self.down), "beats": n(&self.beats), "missed": n(&self.missed),
            "briefs": n(&self.briefs), "reads": n(&self.reads), "rows": n(&self.rows), "holes": n(&self.holes),
            "waits": n(&self.waits),
        })
    }
}

/// Where the rows that are here end.
#[derive(Default)]
struct Cursor {
    run: Option<String>,
    after: u64,
    have: Option<String>,
    top_at: Option<u64>,
}

struct Monitor {
    deck: Arc<Deck>,
    conf: Conf,
    paid: Paid,
    over: Cancel,
    /// Kind, when it began, how long it took, and why it failed.
    calls: Mutex<Vec<(&'static str, u64, f64, Option<String>)>>,
    errors: Mutex<Vec<String>>,
}

fn say(what: &str, mut of: Value) {
    of["at"] = json!(what);
    of["t"] = json!(utc_ms());
    println!("{of}");
}

impl Monitor {
    fn see(&self, what: &str, of: impl FnOnce() -> Value) {
        if self.conf.watch {
            say(what, of());
        }
    }

    /// Whether it goes on after so long.
    fn rest(&self, until: Instant) -> bool {
        while !self.over.is_cancelled() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
        false
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, HerdrError> {
        let how = How {
            cancel: Some(&self.over),
            ..How::default()
        };
        call_with(&self.deck.bench.at, method, params, how)
    }

    /// The same of a person: how long it takes is what is measured.
    fn probe(&self, kind: &'static str, method: &str, params: Value) {
        let (at, from) = (utc_ms(), Instant::now());
        let failed = call_with(&self.deck.bench.at, method, params, How::default()).err();
        let ms = from.elapsed().as_secs_f64() * 1000.0;
        let failed = failed.map(|e| match e {
            HerdrError::Timeout { .. } => "timeout".to_string(),
            e => e.to_string(),
        });
        self.calls.lock().unwrap().push((kind, at, ms, failed));
    }

    /// One after each `period`, whether or not the last one has ended.
    fn probes(self: &Arc<Self>, period: Duration, one: fn(&Monitor)) -> JoinHandle<()> {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut next = Instant::now();
            let mut open = Vec::new();
            while me.rest(next) {
                next += period;
                let me = me.clone();
                open.push(std::thread::spawn(move || one(&me)));
                open.retain(|t| !t.is_finished());
            }
            super::join(open);
        })
    }

    // ---- Deck's own engine ---------------------------------------------------------

    /// All that Deck does for health, in one thread: the engine has its own.
    #[cfg(feature = "desk")]
    fn desk(&self) {
        use health::engine::{Health, Known, Setup};
        let at = self.deck.bench.at.clone();
        let known = Known {
            at: at.clone(),
            connected: true,
        };
        let data = super::file("COPY_DIR").with_file_name("desk");
        std::fs::create_dir_all(&data).expect("a folder for Deck's data");
        let engine = Health::start(Setup::new(&data, Box::new(move || vec![known.clone()])));
        let (mut next, mut lease) = (Instant::now(), Instant::now());
        while self.rest(next) {
            next = (next + READ).max(Instant::now());
            health::window(self.conf.late_ms.or(Some(0.0)), Some(0.0), false);
            if self.conf.mode == "detail" && Instant::now() >= lease {
                lease += RENEW;
                if let Err(e) = engine.detail(&at, true) {
                    self.failed(format!("detail: {e}"), Instant::now());
                }
            }
            if self.conf.mode == "background" {
                continue;
            }
            let view = engine.view(&at, 900_000, "bench");
            self.paid.reads.fetch_add(1, Relaxed);
            self.see("view", || {
                json!({
                    "support": view.support, "connected": view.connected, "early": view.early, "cover": view.cover,
                    "chain": view.chain, "findings": view.findings, "events": view.events,
                })
            });
        }
        engine.stop();
    }

    #[cfg(not(feature = "desk"))]
    fn desk(&self) {
        panic!("Deck's own engine is only in a client built with `--features desk`");
    }

    // ---- what is measured ----------------------------------------------------------

    fn beats(&self) {
        let mut next = Instant::now();
        while self.rest(next) {
            next += health::BEAT;
            let at = &self.deck.bench.at;
            let from = Instant::now();
            let Some(beat) = health::pulse(at) else {
                self.see("beat", || json!({ "down": true }));
                continue;
            };
            let local: Option<IpAddr> = lanes::talk(&at.machine()).and_then(|link| link.local());
            let params = local.map_or(json!({}), |ip| json!({ "iface": ip }));
            let reply = json!({ "b": beat.brief });
            self.paid.line("deck.health.pulse", &params, &reply);
            self.paid.beats.fetch_add(1, Relaxed);
            self.paid.missed.fetch_add(u64::from(beat.rtt_us.is_none()), Relaxed);
            self.paid.briefs.fetch_add(u64::from(beat.brief.is_some()), Relaxed);
            self.see("beat", || {
                json!({
                    "rtt_us": beat.rtt_us, "missed": beat.missed, "b": beat.brief,
                    "ms": from.elapsed().as_millis() as u64,
                })
            });
        }
    }

    /// A page, after as long as the server wants.
    fn page(&self, ask: &Ask) -> Option<Page> {
        let params = serde_json::to_value(ask).expect("JSON");
        loop {
            let from = Instant::now();
            let reply = self.call("deck.health.read", params.clone());
            self.paid.reads.fetch_add(1, Relaxed);
            let reply = match reply {
                Ok(reply) => reply,
                Err(HerdrError::Cancelled { .. }) => return None,
                Err(e) => {
                    self.failed(format!("read: {e}"), from);
                    return None;
                }
            };
            self.paid.line("deck.health.read", &params, &reply);
            if let Some(ms) = reply["wait_ms"].as_u64() {
                self.paid.waits.fetch_add(1, Relaxed);
                if !self.rest(Instant::now() + Duration::from_millis(ms)) {
                    return None;
                }
                continue;
            }
            match serde_json::from_value(reply) {
                Ok(page) => return Some(page),
                Err(e) => {
                    self.failed(format!("no page: {e}"), from);
                    return None;
                }
            }
        }
    }

    fn failed(&self, why: String, from: Instant) {
        self.see("failed", || json!({ "why": why, "ms": from.elapsed().as_millis() as u64 }));
        self.errors.lock().unwrap().push(why);
    }

    /// The chart of the last hour, once: what opening the screen costs.
    fn opens(&self) {
        let now = utc_ms();
        let mut ask = Ask {
            from: Some(now.saturating_sub(3_600_000)),
            to: Some(now + 60_000),
            step: 60_000,
            cols: DRAWN.iter().map(|c| c.to_string()).collect(),
            ..Ask::default()
        };
        while let Some(page) = self.page(&ask) {
            let Some(next) = page.next else {
                break;
            };
            ask.to = Some(next);
        }
    }

    /// All that is newer than `cur`, page after page.
    fn news(&self, cur: &mut Cursor) {
        loop {
            let ask = Ask {
                // (The first time from the oldest there is.)
                run: Some(cur.run.clone().unwrap_or_else(|| "none".into())),
                after: Some(cur.after),
                have: cur.have.clone(),
                top_at: cur.top_at,
                // (Whoever looks for faults wants all of them.)
                cols: match self.conf.watch {
                    true => Vec::new(),
                    false => DRAWN.iter().map(|c| c.to_string()).collect(),
                },
                ..Ask::default()
            };
            let Some(page) = self.page(&ask) else {
                return;
            };
            if page.of != cur.run {
                cur.run = page.of.clone();
                cur.after = page.rows.first().map_or(0, |r| r.seq - 1);
            }
            for row in &page.rows {
                let hole = row.seq.saturating_sub(cur.after + 1);
                self.paid.holes.fetch_add(hole, Relaxed);
                cur.after = cur.after.max(row.seq);
            }
            self.paid.rows.fetch_add(page.rows.len() as u64, Relaxed);
            if let Some(about) = &page.about {
                cur.have = Some(about.hash.clone());
            }
            cur.top_at = page.top.as_ref().map(|t| t.at).or(cur.top_at);
            self.see("page", || json!(page));
            match page.next {
                Some(next) => cur.after = cur.after.max(next),
                None => return,
            }
        }
    }

    fn reads(&self) {
        let mut cursor = Cursor::default();
        self.opens();
        let mut next = Instant::now();
        while self.rest(next) {
            next = (next + READ).max(Instant::now());
            self.news(&mut cursor);
        }
    }

    fn lease(&self) {
        let mut next = Instant::now();
        while self.rest(next) {
            next += RENEW;
            let params = json!({ "on": true });
            let from = Instant::now();
            match self.call("deck.health.detail", params.clone()) {
                Ok(reply) => self.paid.line("deck.health.detail", &params, &reply),
                Err(e) => self.failed(format!("detail: {e}"), from),
            }
        }
        let how = How::default();
        let _ = call_with(&self.deck.bench.at, "deck.health.detail", json!({ "on": false }), how);
    }

    /// What was sent until now, by everybody.
    fn mark(&self, what: &str) {
        say(what, json!({ "paid": self.paid.told(), "lanes": lanes::lanes() }));
    }
}

pub(super) fn run(address: &str, agents: &Arc<Agents>, seconds: u64) -> Value {
    let conf = std::env::var("HEALTH").expect("tools/health-bench sets HEALTH");
    let conf: Conf = serde_json::from_str(&conf).expect("HEALTH is JSON");
    let [beats, reads, lease] = match conf.mode.as_str() {
        "off" => [false, false, false],
        "background" => [true, false, false],
        "view" => [true, true, false],
        "detail" => [true, true, true],
        other => panic!("unknown mode {other}"),
    };
    let bench = Bench::new(address);
    let deck = Deck::start(&bench, agents, &Arc::default(), None);
    // (Both lanes are up, too: the pulse dials none.)
    let ping = || bench.call("first_ping", "ping", json!({})).is_some();
    let synced = super::wait(|| deck.is_synced()) && super::wait(ping);
    say("synced", json!({ "ok": synced, "ms": bench.ms() }));

    let me = Arc::new(Monitor {
        deck: deck.clone(),
        conf,
        paid: Paid::default(),
        over: Cancel::default(),
        calls: Mutex::default(),
        errors: Mutex::default(),
    });
    {
        let over = me.over.clone();
        std::thread::spawn(move || {
            // (No line at all, only the end: nobody is there to end it early.)
            if std::io::stdin().lock().lines().next().is_some() {
                over.cancel();
            }
        });
    }
    let page = |me: &Monitor| {
        let params = json!({ "session_id": me.conf.small });
        me.probe("page", "deck.transcript.page", params);
    };
    let ping = |me: &Monitor| me.probe("ping", "ping", json!({}));
    let mut work = vec![
        me.probes(Duration::from_millis(me.conf.probe_ms), page),
        me.probes(Duration::from_millis(me.conf.ping_ms), ping),
    ];
    let desk = me.conf.desk && beats;
    let does: [(bool, fn(&Monitor)); 4] = [
        (desk, Monitor::desk),
        (beats && !desk, Monitor::beats),
        (reads && !desk, Monitor::reads),
        (lease && !desk, Monitor::lease),
    ];
    for (_, one) in does.into_iter().filter(|(on, _)| *on) {
        let me = me.clone();
        work.push(std::thread::spawn(move || one(&me)));
    }
    if me.conf.history {
        let big = vec![(String::new(), me.conf.big.clone(), 0)];
        work.push(history(&bench, &big, &me.over));
    }

    me.rest(Instant::now() + Duration::from_secs(me.conf.warm));
    let from = utc_ms();
    me.mark("from");
    me.rest(Instant::now() + Duration::from_secs(seconds));
    let to = utc_ms();
    me.mark("to");
    me.over.cancel();
    super::join(work);

    let calls = me.calls.lock().unwrap();
    let of = |kind: &str| {
        let these = calls.iter().filter(|c| c.0 == kind && (from..to).contains(&c.1));
        let (ok, bad): (Vec<_>, Vec<_>) = these.partition(|c| c.3.is_none());
        let timeouts = bad.iter().filter(|c| c.3.as_deref() == Some("timeout")).count();
        json!({
            "ms": ok.iter().map(|c| (c.2 * 10.0).round() / 10.0).collect::<Vec<_>>(),
            "timeouts": timeouts,
            "failed": bad.len() - timeouts,
            "first_error": bad.first().map(|c| &c.3),
        })
    };
    let errors = me.errors.lock().unwrap();
    let report = json!({
        "health_mode": me.conf.mode,
        "synced": synced,
        "from": from,
        "to": to,
        "calls": { "page": of("page"), "ping": of("ping") },
        "health": me.paid.told(),
        "errors": errors.len(),
        "first_error": errors.first(),
    });
    deck.stop();
    report
}
