//! The thread that measures this node, from the start of the server to its
//! end, whether or not a Deck is there. What it leaves for the replies is
//! the series, under a lock it holds for a moment each time, and the brief,
//! which is made here and waits for nobody.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use deck_health::brief::COVERS_MS;
use deck_health::engine::{mono_ms, utc_ms, Detail, Machine, Series, Writer};
use deck_health::history::{Limiter, Trouble, MINUTE_MS};
use deck_health::rules::Limits;
use deck_health::wire::{node_header, Brief, Row};
use serde_json::Value;

use super::{lock, roots, server_cells};
use crate::api::health_calls;
use crate::thread_spawn::spawn_named;

/// The room on the disk is asked for so often.
const SPACE: Duration = Duration::from_secs(5 * 60);
/// A disk that hangs does not hold up the end of the server any longer.
const STOP: Duration = Duration::from_secs(3);
/// A client that sent no pulse for so long, three of them, has left its interface
/// to the others.
const ROUTE_LEFT: Duration = Duration::from_secs(45);

/// What the thread and the replies share.
pub(super) struct Health {
    /// Empty until the files of before are read.
    pub(super) series: OnceLock<Arc<Mutex<Series>>>,
    pub(super) limiter: Mutex<Limiter>,
    detail: Detail,
    /// How often it measures, ms: usually and in detail. 0: it does not.
    every: [AtomicU64; 2],
    brief: Mutex<Option<Ready>>,
    route: Mutex<Route>,
    thread: OnceLock<Thread>,
    ends: AtomicBool,
}

/// The brief of the last finished sample.
struct Ready {
    brief: Brief,
    /// When that was taken.
    at: Instant,
    /// Its losses are those of the interface with this address.
    route: Option<IpAddr>,
}

static HEALTH: OnceLock<Health> = OnceLock::new();

pub(super) fn health() -> Option<&'static Health> {
    HEALTH.get()
}

impl Health {
    pub(super) fn new() -> Health {
        Health {
            series: OnceLock::new(),
            limiter: Mutex::new(Limiter::new(mono_ms())),
            detail: Detail::default(),
            every: Default::default(),
            brief: Mutex::default(),
            route: Mutex::default(),
            thread: OnceLock::new(),
            ends: AtomicBool::new(false),
        }
    }

    /// Of a server that does not measure: a run without a row.
    pub(super) fn has_nothing(&self) {
        let series = Series::open(None, node_header(), Limits::default(), Default::default());
        let _ = self.series.set(Arc::new(Mutex::new(series)));
    }

    /// `until`, UTC. A server that does not measure has no detail either.
    pub(super) fn set_detail(&self, on: bool) -> Option<u64> {
        let until = self.detail.set(on && self.thread.get().is_some());
        if let Some(thread) = self.thread.get() {
            thread.unpark();
        }
        until
    }

    pub(super) fn in_detail(&self) -> bool {
        self.detail.on()
    }

    /// How often it measures now, and until when in detail.
    pub(super) fn pace(&self) -> (u64, Option<u64>) {
        let every = &self.every[usize::from(self.detail.on())];
        (every.load(Relaxed), self.detail.until())
    }

    /// For a client that came to the address `iface`: of what is not of its
    /// interface nothing is told.
    pub(super) fn brief(&self, iface: Option<IpAddr>) -> Brief {
        let iface = iface.map(|ip| ip.to_canonical());
        if let Some(ip) = iface {
            lock(&self.route).ask(ip, Instant::now());
        }
        let ready = lock(&self.brief);
        let Some(ready) = ready.as_ref() else {
            return Brief::default();
        };
        let mut brief = ready.brief.clone();
        brief.age_ms = i64::try_from(ready.at.elapsed().as_millis()).ok();
        if iface.is_none() || iface != ready.route {
            (brief.net_err, brief.net_drop, brief.span_ms) = (None, None, None);
        }
        brief
    }
}

// ---- the interface ---------------------------------------------------------------

/// Whose interface the figures of the network are of. The node has one row for
/// all its clients, so one address is measured: that of the client who asked
/// first, until it has not asked for [`ROUTE_LEFT`], or no interface has it.
/// Whoever comes to another one is told no losses, rather than those of an
/// interface that is not its own.
#[derive(Debug, Default)]
struct Route(Option<Held>);

#[derive(Debug)]
struct Held {
    ip: IpAddr,
    asked: Instant,
    /// Looked for, and no interface has it.
    missing: bool,
}

impl Route {
    fn ask(&mut self, ip: IpAddr, now: Instant) {
        match &mut self.0 {
            Some(held) if held.ip == ip => held.asked = now,
            Some(held)
                if !held.missing && now.saturating_duration_since(held.asked) < ROUTE_LEFT => {}
            held => {
                *held = Some(Held {
                    ip,
                    asked: now,
                    missing: false,
                })
            }
        }
    }

    fn ip(&self) -> Option<IpAddr> {
        self.0.as_ref().map(|held| held.ip)
    }

    fn found(&mut self, ip: IpAddr, known: bool) {
        if let Some(held) = self.0.as_mut().filter(|held| held.ip == ip) {
            held.missing = !known;
        }
    }
}

/// The rows a brief is made of; their time is the monotonic one, so a clock that
/// is set neither ages them nor counts them twice.
struct Last {
    header: Vec<String>,
    net: [Option<usize>; 2],
    rows: VecDeque<Row>,
    route: Option<IpAddr>,
}

impl Last {
    fn new(header: Vec<String>) -> Last {
        let place = |col: &str| header.iter().position(|h| h == col);
        Last {
            net: ["net_err", "net_drop"].map(place),
            header,
            rows: VecDeque::new(),
            route: None,
        }
    }

    /// `route`: the address whose interface the row is of, if it is of one.
    fn push(&mut self, mut row: Row, route: Option<IpAddr>) {
        let forget = |row: &mut Row| {
            for at in self.net.iter().flatten() {
                row.v[*at] = None;
            }
        };
        if route.is_none() {
            forget(&mut row);
        }
        if self.route != route {
            self.rows.iter_mut().for_each(forget);
            self.route = route;
        }
        let since = row.at.saturating_sub(COVERS_MS);
        self.rows.retain(|r| r.at > since);
        self.rows.push_back(row);
    }

    fn brief(&self, fixed: &std::collections::BTreeMap<String, i64>) -> Brief {
        let rows: Vec<&Row> = self.rows.iter().collect();
        let now = rows.last().map_or(0, |r| r.at);
        Brief::of(&rows, &self.header, fixed, now)
    }
}

// ---- the thread ------------------------------------------------------------------

impl Health {
    /// `folder` is that of this server; its history is in `health/` there.
    fn measures(&self, folder: &Path, limits: Limits) {
        let writer = Writer::start(|work| spawn_named("deck-health-disk", work).map(drop))
            .map_err(|err| tracing::warn!(%err, "no thread to write down how this node is"))
            .ok();
        let files = writer.is_some().then(|| folder.join("health"));
        let series = Series::open(files, node_header(), limits, Default::default());
        match series.history.state().trouble {
            None => {}
            // (After an update: by the server that is about to end.)
            Some(Trouble::Taken) => tracing::info!("the history of this node is still in use"),
            Some(why) => tracing::warn!(?why, "the history of this node cannot be written"),
        }
        let mut last = Last::new(series.history.about().header.clone());
        let series = Arc::new(Mutex::new(series));
        let _ = self.series.set(Arc::clone(&series));

        let mut machine = Machine::new(folder.to_path_buf());
        let mut about = Default::default();
        let mut minute = utc_ms() / MINUTE_MS;
        let mut looked: Option<Instant> = None;
        while !self.ends.load(Relaxed) {
            let left = machine.left(self.detail.on());
            if !left.is_zero() {
                // (`set_detail` and `stop` wake it.)
                std::thread::park_timeout(left);
                continue;
            }
            if let Some(writer) = &writer {
                if looked.is_none_or(|at| at.elapsed() >= SPACE) {
                    looked = Some(Instant::now());
                    writer.look_at(machine.collector.space());
                }
            }
            let ip = lock(&self.route).ip();
            machine.collector.route(ip);
            let look = machine.look(roots, self.detail.on());
            let at = Instant::now();
            let route = ip.filter(|_| machine.collector.route_known());
            if let Some(ip) = ip {
                lock(&self.route).found(ip, route.is_some());
            }
            for (detail, every) in self.every.iter().enumerate() {
                every.store(machine.every_ms(detail == 1), Relaxed);
            }
            let (mut v, span) = (look.taken.v, look.taken.span_ms);
            v.extend(server_cells());
            // The durations of a minute are taken with the first row after it,
            // and still belong to it.
            let now = utc_ms() / MINUTE_MS;
            let over = now != minute;
            minute = now;
            let calls = match over {
                true => health_calls::take(),
                false => health_calls::look(),
            };
            let says = (machine.collector.caps(), machine.collector.fixed());
            let row = Row {
                seq: 0,
                at: mono_ms(),
                up: 0,
                span,
                v: v.clone(),
            };
            last.push(row, route);
            let ready = Ready {
                brief: last.brief(&says.1),
                at,
                route,
            };
            {
                let mut series = lock(&series);
                if says != about {
                    series.history.set_about(says.0.clone(), says.1.clone());
                    about = says;
                }
                if over {
                    series.history.push_calls(calls.clone());
                }
                series.put(v, span, Vec::new(), &calls, look.top);
            }
            *lock(&self.brief) = Some(ready);
            if let Some(writer) = &writer {
                Series::write_by(&series, writer);
            }
        }
    }

    /// Writes down what is not yet, and measures no more.
    fn stop(&self) {
        if self.ends.swap(true, Relaxed) {
            return;
        }
        let Some(thread) = self.thread.get() else {
            return;
        };
        thread.unpark();
        let Some(series) = self.series.get().map(Arc::clone) else {
            return;
        };
        let (done, written) = mpsc::channel();
        let spawned = spawn_named("deck-health-stop", move || {
            lock(&series).history.push_calls(health_calls::take());
            Series::stop(&series);
            let _ = done.send(lock(&series).history.state().trouble);
        });
        match (spawned, written.recv_timeout(STOP)) {
            (Ok(_), Ok(None)) => {}
            (_, why) => tracing::warn!(?why, "the last of how this node is was not written down"),
        }
    }
}

/// `health.json` (ADR 0020, "Settings"): whether it measures, and the limits.
/// What is not understood is told and stays as it is without the file.
fn settings(text: Option<&str>) -> (bool, Limits) {
    let Some(text) = text else {
        return (true, Limits::default());
    };
    let json = serde_json::from_str::<Value>(text).ok();
    let Some(json) = json.filter(Value::is_object) else {
        tracing::warn!("health.json is no JSON object: nothing of it counts");
        return (true, Limits::default());
    };
    let collect = json.get("collect").map(Value::as_bool);
    if collect == Some(None) {
        tracing::warn!("health.json: `collect` is neither true nor false");
    }
    let (limits, refused) = Limits::read(json.get("limits").unwrap_or(&Value::Null));
    if !refused.is_empty() {
        tracing::warn!(?refused, "health.json: these limits make no sense");
    }
    (collect.flatten().unwrap_or(true), limits)
}

/// Once, when the server has its socket. (An update's new server gets the folder
/// of the history a moment later, when the old one has ended.)
pub(crate) fn start() {
    let file = crate::config::config_dir().join("health.json");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            tracing::warn!(%err, "health.json cannot be read");
            None
        }
    };
    let (collect, limits) = settings(text.as_deref());
    if HEALTH.set(Health::new()).is_err() {
        return;
    }
    let h = HEALTH.get().expect("just set");
    if !collect {
        tracing::info!("health.json: this node is not measured");
        return h.has_nothing();
    }
    // Next to the socket: each server of this machine has its own.
    let socket = crate::api::socket_path();
    let folder = socket.parent().unwrap_or(Path::new(".")).to_path_buf();
    match spawn_named("deck-health", move || h.measures(&folder, limits)) {
        Ok(thread) => {
            let _ = h.thread.set(thread.thread().clone());
        }
        Err(err) => {
            tracing::warn!(%err, "no thread to measure this node");
            h.has_nothing();
        }
    }
}

/// At the end of the server, also after an update has taken its panes.
pub(crate) fn stop() {
    if let Some(h) = health() {
        h.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "198.51.100.4";
    const B: &str = "203.0.113.9";

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn the_first_client_has_the_interface_until_it_is_gone() {
        let (mut route, at) = (Route::default(), Instant::now());
        route.ask(ip(A), at);
        route.found(ip(A), true);
        route.ask(ip(B), at + ROUTE_LEFT / 2);
        assert_eq!(route.ip(), Some(ip(A)));
        // It goes on: the other one waits longer.
        route.ask(ip(A), at + ROUTE_LEFT / 2);
        route.ask(ip(B), at + ROUTE_LEFT);
        assert_eq!(route.ip(), Some(ip(A)));
        route.ask(ip(B), at + ROUTE_LEFT * 2);
        assert_eq!(route.ip(), Some(ip(B)));
        // An address nobody here has keeps nobody out.
        route.found(ip(B), false);
        route.ask(ip(A), at + ROUTE_LEFT * 2);
        assert_eq!(route.ip(), Some(ip(A)));
    }

    #[test]
    fn losses_of_two_interfaces_are_never_added_up() {
        let header: Vec<String> = node_header().iter().map(|c| c.to_string()).collect();
        let mut last = Last::new(header.clone());
        let mut at = 0;
        let mut push = |last: &mut Last, err, route: Option<&str>| {
            at += 5000;
            let mut v = vec![None; header.len()];
            for (col, n) in [("net_err", err), ("cpu_pm", 400)] {
                v[header.iter().position(|h| h == col).unwrap()] = Some(n);
            }
            let row = Row {
                at,
                span: 5000,
                v,
                ..Row::default()
            };
            last.push(row, route.map(ip));
            let brief = last.brief(&Default::default());
            (brief.net_err, brief.span_ms, brief.cpu_pm)
        };
        assert_eq!(push(&mut last, 9, None), (None, None, Some(400)));
        assert_eq!(
            push(&mut last, 1, Some(A)),
            (Some(1), Some(5000), Some(400))
        );
        assert_eq!(push(&mut last, 2, Some(A)).0, Some(3));
        assert_eq!(push(&mut last, 4, Some(A)).0, Some(7));
        // Fifteen seconds of them, not more.
        assert_eq!(
            push(&mut last, 0, Some(A)),
            (Some(6), Some(15_000), Some(400))
        );
        assert_eq!(
            push(&mut last, 5, Some(B)),
            (Some(5), Some(5000), Some(400))
        );
        assert_eq!(push(&mut last, 5, None).0, None);
    }

    #[test]
    fn a_client_gets_losses_only_of_its_own_interface() {
        let h = Health::new();
        *lock(&h.brief) = Some(Ready {
            brief: Brief {
                cpu_pm: Some(410),
                net_err: Some(3),
                span_ms: Some(15_000),
                ..Brief::default()
            },
            at: Instant::now(),
            route: Some(ip(A)),
        });
        let own = h.brief(Some(ip("::ffff:198.51.100.4")));
        assert_eq!((own.net_err, own.span_ms), (Some(3), Some(15_000)));
        for other in [None, Some(ip(B))] {
            let brief = h.brief(other);
            assert_eq!((brief.net_err, brief.span_ms), (None, None));
            assert_eq!(brief.cpu_pm, Some(410));
            assert!(brief.age_ms.is_some());
        }
    }

    #[test]
    fn a_file_that_is_not_understood_changes_nothing() {
        let plain = (true, Limits::default());
        for text in [None, Some("{"), Some("[]"), Some(r#"{"collect":"no"}"#)] {
            assert_eq!(settings(text), plain, "{text:?}");
        }
        assert!(!settings(Some(r#"{"collect":false}"#)).0);
        let (collect, limits) = settings(Some(r#"{"limits":{"join_ms":1000,"gap_ms":-1}}"#));
        assert!(collect && limits.join_ms == 1000);
        assert_eq!(limits.gap_ms, Limits::default().gap_ms);
    }
}
