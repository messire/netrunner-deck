//! What measures on Deck's side while Deck runs (ADR 0020), and what the
//! window's commands talk to. It knows nothing of Tauri: [`Setup::known`] tells
//! it which servers there are.
//!
//! * One thread looks at this computer (`desk`) and every 15 s at the link of
//!   every connected server (`link`). It touches no disk and waits for nobody.
//! * A thread per server sends its beats, so that one that hangs keeps nobody.
//! * One [`Writer`] has the disk, for all series; it also asks which servers
//!   there are, since that can wait for a file.
//! * What a node keeps itself is read only for a screen (`fetch.rs`).
//!
//! In Deck's data: `health/desk/`, `health/links/<hash of the address>/`, and
//! `health.json` beside them with `{"collect": bool, "limits": {…}}`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime};

use deck_health::collect::{address_towards, Faults};
use deck_health::engine::{lock, utc_ms, Detail, Machine, Series, Writer};
use deck_health::history::{self, gaps_in_aggs, gaps_in_rows};
use deck_health::rules::Limits;
use deck_health::view::View;
use deck_health::wire::{desk_header, Brief, Calls, LINK};
use serde_json::Value;

use super::fetch::Fetch;
use super::show::{self, stale_after, Input, Period, Told, MINUTE};
use super::{calls, calls_now, is_old, last_beat, link_cells, pulse, queues, window_cells, BEAT};
use crate::bridge::Link;
use crate::endpoint::{Endpoint, Machine as Place};
use crate::herdr::HerdrError;
use crate::lanes;
use crate::node::folder;

/// The files of this computer's series, and those of all links together: with
/// both Deck takes what one node may.
const DESK_QUOTA: u64 = 8 * 1024 * 1024;
const LINKS_QUOTA: u64 = 24 * 1024 * 1024;
/// How long a link's files stay that belong to no server Deck knows.
const LEFT: Duration = Duration::from_secs(8 * 24 * 3600);
const LOOK_AT_DISK: Duration = Duration::from_secs(300);
/// The end of Deck waits for the last batches no longer than this.
const STOP: Duration = Duration::from_secs(2);
/// What the rules and the diagnosis want to see of now, of Deck's own series.
const LATELY: u64 = 5 * MINUTE;

/// A server Deck is to know.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub at: Endpoint,
    /// The user has it connected, whether it is reached or not.
    pub connected: bool,
}

pub type Servers = Box<dyn Fn() -> Vec<Known> + Send + Sync>;

pub struct Setup {
    /// Deck's data folder.
    pub data: PathBuf,
    pub known: Servers,
    /// Between two beats, and between two rows of a link.
    pub every: Duration,
}

impl Setup {
    pub fn new(data: &Path, known: Servers) -> Setup {
        Setup {
            data: data.to_path_buf(),
            known,
            every: BEAT,
        }
    }
}

/// `health.json`; what is wrong in it is told in the log and is as if not there.
fn settings(file: &Path) -> (bool, Limits) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return (true, Limits::default());
    };
    let json: Value = serde_json::from_str(&text).unwrap_or_else(|err| {
        tracing::warn!(%err, "health.json is not read");
        Value::Null
    });
    let (limits, refused) = Limits::read(&json["limits"]);
    if !refused.is_empty() {
        tracing::warn!(?refused, "limits in health.json are not possible");
    }
    (json["collect"].as_bool().unwrap_or(true), limits)
}

type Shared = Arc<Mutex<Series>>;

/// One server.
struct Node {
    at: Endpoint,
    connected: AtomicBool,
    /// Opened, which reads files, by whoever may wait for a disk.
    series: OnceLock<Shared>,
    opening: AtomicBool,
    fetch: Arc<Fetch>,
    detail: Detail,
    /// Asks its thread for a beat; there is one while it is connected.
    beats: Mutex<Option<SyncSender<()>>>,
    /// The last brief, and when it came: also of a beat before the newest.
    brief: Mutex<Option<(Brief, Instant)>>,
    /// The address here that the way to it leaves by.
    route: Mutex<Option<IpAddr>>,
    row: Mutex<Before>,
}

/// What the last row of a link went by.
#[derive(Default)]
struct Before {
    at: Option<Instant>,
    faults: Option<Faults>,
    brief: Option<Instant>,
}

#[derive(Default)]
struct Wake {
    stop: bool,
    /// Something changed: look again who is there, and send beats at once.
    again: bool,
}

struct Inner {
    root: PathBuf,
    known: Servers,
    every: Duration,
    collect: bool,
    limits: Limits,
    writer: Option<Writer>,
    desk: OnceLock<Shared>,
    /// The way the network's figures of `desk` are of, if they are of one.
    route: Mutex<Option<IpAddr>>,
    nodes: Mutex<HashMap<Endpoint, Arc<Node>>>,
    /// Held while it is found out who is there.
    asking: Mutex<()>,
    wake: Mutex<Wake>,
    woken: Condvar,
}

/// Deck's half of System Health, for as long as Deck runs.
pub struct Health {
    inner: Arc<Inner>,
    /// Closed when the measuring thread is over.
    over: Mutex<Option<Receiver<()>>>,
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    let thread = std::thread::Builder::new().name(name.into());
    thread.spawn(work).map(drop)
}

impl Health {
    /// Begins to measure, unless `health.json` says no.
    pub fn start(setup: Setup) -> Health {
        let root = setup.data.join("health");
        let (collect, limits) = settings(&setup.data.join("health.json"));
        let writer = Writer::start(|work| spawn("deck-health-disk", work));
        let inner = Arc::new(Inner {
            root,
            known: setup.known,
            every: setup.every,
            collect,
            limits,
            writer: writer
                .inspect_err(|err| tracing::warn!(%err, "System Health does not measure"))
                .ok(),
            desk: OnceLock::new(),
            route: Mutex::default(),
            nodes: Mutex::default(),
            asking: Mutex::default(),
            wake: Mutex::default(),
            woken: Condvar::new(),
        });
        let mut over = None;
        if inner.collect && inner.writer.is_some() {
            let (tell, told) = channel();
            let its = inner.clone();
            let started = spawn("deck-health", move || {
                let _tell: std::sync::mpsc::Sender<()> = tell;
                its.measure();
            });
            over = started.is_ok().then_some(told);
        }
        Health {
            inner,
            over: Mutex::new(over),
        }
    }

    /// What there is of `at` for the last `range` ms, at once; what is missing
    /// comes with the next views. It waits for neither a node nor a disk.
    pub fn view(&self, at: &Endpoint, range: u64, ticket: &str) -> View {
        let node = self.inner.node(at);
        self.inner.open(&node);
        node.fetch.ask(ticket, range);
        self.inner.view(&node, range)
    }

    /// The screen with that ticket is closed, or shows something else.
    pub fn cancel(&self, ticket: &str) {
        for node in self.inner.all() {
            if node.fetch.cancel(ticket) {
                return;
            }
        }
    }

    /// Both sides are measured in detail, or no longer; until when, by Deck's
    /// clock. Asks the node.
    pub fn detail(&self, at: &Endpoint, on: bool) -> Result<Option<u64>, HerdrError> {
        let node = self.inner.node(at);
        if !on {
            node.detail.set(false);
        }
        let until = node.fetch.detail(on)?;
        node.detail.set(until.is_some());
        // (Else the first row would wait for the end of the usual pace.)
        self.again();
        Ok(until)
    }

    /// The server there answers again, perhaps as another build.
    pub fn renew(&self, at: &Endpoint) {
        self.inner.node(at).fetch.again();
        self.again();
    }

    /// Other servers are connected.
    pub fn again(&self) {
        lock(&self.inner.wake).again = true;
        self.inner.woken.notify_all();
    }

    /// The server is removed: nothing of it stays. Its files go on the thread
    /// that has the disk.
    pub fn forget(&self, at: &Endpoint) {
        let asking = lock(&self.inner.asking);
        let node = lock(&self.inner.nodes).remove(at);
        drop(asking);
        if let Some(node) = node {
            node.end();
        }
        super::forget(at);
        let dir = self.inner.folder(at);
        let remove = move || match std::fs::remove_dir_all(dir) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(%err, "the health of a removed server is still there");
            }
            _ => {}
        };
        let writer = self.inner.writer.as_ref();
        if !writer.is_some_and(|writer| writer.run(remove.clone())) {
            let _ = spawn("deck-health-forget", remove);
        }
    }

    /// An orderly end: what is not written yet is, unless the disk hangs.
    pub fn stop(&self) {
        lock(&self.inner.wake).stop = true;
        self.inner.woken.notify_all();
        let Some(over) = lock(&self.over).take() else {
            return;
        };
        let (tell, told) = channel();
        let inner = self.inner.clone();
        let _ = spawn("deck-health-stop", move || {
            let _ = over.recv();
            inner.last_batches();
            let _ = tell.send(());
        });
        if told.recv_timeout(STOP).is_err() {
            tracing::warn!("the last minutes of System Health are not written");
        }
    }
}

impl Drop for Health {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Node {
    fn new(at: &Endpoint) -> Arc<Node> {
        Arc::new(Node {
            at: at.clone(),
            connected: AtomicBool::new(false),
            series: OnceLock::new(),
            opening: AtomicBool::new(false),
            fetch: Fetch::new(at),
            detail: Detail::default(),
            beats: Mutex::default(),
            brief: Mutex::default(),
            route: Mutex::default(),
            row: Mutex::default(),
        })
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    fn end(&self) {
        self.connected.store(false, Ordering::Relaxed);
        lock(&self.beats).take();
        self.fetch.stop();
    }

    /// One beat now, or when the one under way is over; waits for nothing.
    fn beat(&self) {
        if let Some(beats) = &*lock(&self.beats) {
            let _ = beats.try_send(());
        }
    }

    /// Its thread: a beat for each that is asked for, until nobody can ask.
    fn beats(&self, asked: Receiver<()>) {
        let mut came_by: Weak<Link> = Weak::new();
        for () in asked {
            let talk = lanes::talk(&self.at.machine());
            if let Some(brief) = pulse(&self.at).and_then(|beat| beat.brief) {
                if let Some(brief) = Brief::from_wire(&brief) {
                    *lock(&self.brief) = Some((brief, Instant::now()));
                }
            }
            // (A name is looked up, which may take a while: once for a link.)
            let talk = talk.filter(|link| !std::ptr::eq(came_by.as_ptr(), Arc::as_ptr(link)));
            if let (Some(link), Place::Ssh(host)) = (talk, self.at.machine()) {
                came_by = Arc::downgrade(&link);
                *lock(&self.route) = address_towards(&host.host);
            }
        }
    }
}

impl Inner {
    // ---- who is there --------------------------------------------------------------

    fn all(&self) -> Vec<Arc<Node>> {
        lock(&self.nodes).values().cloned().collect()
    }

    fn node(&self, at: &Endpoint) -> Arc<Node> {
        let mut nodes = lock(&self.nodes);
        nodes
            .entry(at.clone())
            .or_insert_with(|| Node::new(at))
            .clone()
    }

    fn folder(&self, at: &Endpoint) -> PathBuf {
        folder(&self.root.join("links"), &at.address())
    }

    /// Those that are there, on a thread that may wait.
    fn who(self: &Arc<Self>) {
        let _asking = lock(&self.asking);
        let known = (self.known)();
        lock(&self.nodes).retain(|at, node| {
            let stays = known.iter().any(|k| k.at == *at);
            if !stays {
                node.end();
            }
            stays
        });
        for Known { at, connected } in known {
            let node = self.node(&at);
            node.connected.store(connected, Ordering::Relaxed);
            let mut beats = lock(&node.beats);
            if !connected {
                beats.take();
            } else if beats.is_none() {
                let (tell, asked) = sync_channel(1);
                let _ = tell.try_send(());
                let (its, inner) = (node.clone(), self.clone());
                let started = spawn("deck-health-beat", move || {
                    inner.series(&its);
                    drop(inner);
                    its.beats(asked);
                });
                *beats = started.is_ok().then_some(tell);
            }
        }
        self.share_out();
    }

    /// Has the link's own series opened, if nobody does yet: one that is not
    /// connected has no thread for it.
    fn open(self: &Arc<Self>, node: &Arc<Node>) {
        let there = node.series.get().is_some();
        if there || node.is_connected() || node.opening.swap(true, Ordering::AcqRel) {
            return;
        }
        let (its, inner) = (node.clone(), self.clone());
        let _ = spawn("deck-health-open", move || {
            inner.series(&its);
        });
    }

    /// The link's own series: reads its files the first time.
    fn series<'a>(&self, node: &'a Node) -> &'a Shared {
        node.series.get_or_init(|| {
            let dir = self.writer.is_some().then(|| self.folder(&node.at));
            let kept = history::Limits {
                quota: share(lock(&self.nodes).len()),
                ..history::Limits::default()
            };
            let series = Series::open(dir, LINK.to_vec(), self.limits.clone(), kept);
            Arc::new(Mutex::new(series))
        })
    }

    /// Each link's files may take their part of what there is for all.
    fn share_out(&self) {
        let nodes = self.all();
        for series in nodes.iter().filter_map(|node| node.series.get()) {
            lock(series).history.set_quota(share(nodes.len()));
        }
    }

    /// Files of links to servers that are not known any more. Not at once: the
    /// list of servers may have been lost.
    fn tidy(&self) {
        let known: Vec<PathBuf> = (self.known)().iter().map(|k| self.folder(&k.at)).collect();
        let dirs = std::fs::read_dir(self.root.join("links"));
        for dir in dirs.into_iter().flatten().flatten().map(|d| d.path()) {
            let files = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            let used = files.filter_map(|f| f.metadata().ok()?.modified().ok());
            let used = used.max().unwrap_or(SystemTime::UNIX_EPOCH);
            let old = SystemTime::now()
                .duration_since(used)
                .is_ok_and(|age| age > LEFT);
            if old && !known.contains(&dir) {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    // ---- the measuring thread --------------------------------------------------------

    fn measure(self: Arc<Self>) {
        let Some(writer) = self.writer.clone() else {
            return;
        };
        let its = self.clone();
        writer.run(move || {
            its.who();
            its.tidy();
        });
        // (The only file this thread ever reads, before its first look.)
        let desk = self.desk.get_or_init(|| {
            let kept = history::Limits {
                quota: DESK_QUOTA,
                ..history::Limits::default()
            };
            let dir = self.root.join("desk");
            let series = Series::open(Some(dir), desk_header(), self.limits.clone(), kept);
            Arc::new(Mutex::new(series))
        });
        let mut machine = Machine::new(self.root.clone());
        let mut disk: Option<Instant> = None;
        let mut beat = Instant::now() + self.every;
        // A row has the beat before it.
        let mut row = Instant::now() + self.every / 5;
        loop {
            let nodes = self.all();
            let until = nodes.iter().filter_map(|n| n.detail.until()).max();
            let detail = until.is_some();
            let now = Instant::now();
            let due = |at: Instant| at.saturating_duration_since(now);
            let left = machine.left(detail).min(due(beat)).min(due(row));
            let wake = lock(&self.wake);
            let asleep = |w: &mut Wake| !w.stop && !w.again;
            let waited = self.woken.wait_timeout_while(wake, left, asleep);
            let mut wake = waited.unwrap_or_else(std::sync::PoisonError::into_inner).0;
            if wake.stop {
                return;
            }
            let again = std::mem::take(&mut wake.again);
            drop(wake);
            let now = Instant::now();
            if again || now >= beat {
                let its = self.clone();
                writer.run(move || its.who());
                nodes.iter().for_each(|node| node.beat());
                if !again {
                    beat = next(beat, self.every, now);
                }
            }
            if now >= row {
                self.rows(&nodes, &writer);
                let route = route_of(&nodes);
                machine.collector.route(route);
                *lock(&self.route) = route.filter(|_| machine.collector.route_known());
                row = next(row, self.every, now);
            }
            if machine.left(detail).is_zero() {
                look(&mut machine, desk, until);
                Series::write_by(desk, &writer);
                if disk.is_none_or(|at| at.elapsed() >= LOOK_AT_DISK) {
                    disk = Some(now);
                    writer.look_at(machine.collector.space());
                }
            }
        }
    }

    /// One row for each connected server.
    fn rows(&self, nodes: &[Arc<Node>], writer: &Writer) {
        // Several links leave by the same interface.
        let mut faults: HashMap<IpAddr, Option<Faults>> = HashMap::new();
        for node in nodes.iter().filter(|node| node.is_connected()) {
            // (Its files are still being read.)
            let Some(series) = node.series.get() else {
                continue;
            };
            let route = *lock(&node.route);
            let faults = route.and_then(|ip| {
                let of = faults.entry(ip).or_insert_with(|| Faults::of(ip));
                of.clone()
            });
            self.row(node, series, faults);
            Series::write_by(series, writer);
        }
    }

    fn row(&self, node: &Node, series: &Shared, faults: Option<Faults>) {
        let mut cells = link_cells(&node.at);
        let mut put = |name: &str, value| show::put(&mut cells, name, value);
        let now = Instant::now();
        let mut before = lock(&node.row);
        let since = before.faults.as_ref().zip(faults.as_ref());
        let since = since.and_then(|(before, now)| now.since(before));
        put(
            "net_err",
            since.and_then(|(err, _)| i64::try_from(err).ok()),
        );
        put(
            "net_drop",
            since.and_then(|(_, drop)| i64::try_from(drop).ok()),
        );
        before.faults = faults;
        if let Some((brief, came)) = lock(&node.brief).clone() {
            let since = now.saturating_duration_since(came).as_millis() as i64;
            // Its age as of now; one without an age says nothing.
            let age = brief.age_ms.map(|age| age.saturating_add(since));
            if age.is_some_and(|age| age <= deck_health::diagnose::BRIEF_OLD_MS as i64) {
                put("b_age_ms", age);
                put("b_cpu_pm", brief.cpu_pm);
                put("b_mem_avail_pm", brief.mem_avail_pm);
                put("b_psi_mem_pm", brief.psi_mem_pm);
                put("b_q_bytes", brief.q_bytes);
                put("b_q_oldest_ms", brief.q_oldest_ms);
                // Counted once: they are of the time before that brief.
                if before.brief != Some(came) {
                    put("b_net_err", brief.net_err);
                    put("b_net_drop", brief.net_drop);
                }
            }
            before.brief = Some(came);
        }
        let span = before.at.map(|at| now.saturating_duration_since(at));
        // After a pause this row stands for its own moment, not for all of it.
        let span = span.filter(|span| *span <= self.every * 3);
        before.at = Some(now);
        drop(before);
        let so_far = calls_now(&node.at);
        let at = utc_ms();
        let last = at / MINUTE != (at + self.every.as_millis() as u64) / MINUTE;
        let new = if last { calls(&node.at) } else { Vec::new() };
        let mut series = lock(series);
        series.history.set_pace(self.every.as_millis() as u64, None);
        let span = span.map_or(0, |span| span.as_millis() as u64);
        series.put(cells, span, new, &so_far, None);
    }

    fn last_batches(&self) {
        let nodes = self.all();
        for node in &nodes {
            node.end();
        }
        // What was handed over comes first.
        if let Some(writer) = &self.writer {
            let (tell, told) = channel::<()>();
            if writer.run(move || drop(tell)) {
                let _ = told.recv_timeout(STOP);
            }
        }
        if let Some(desk) = self.desk.get() {
            Series::stop(desk);
        }
        for (node, series) in nodes.iter().filter_map(|n| Some((n, n.series.get()?))) {
            let rest = calls(&node.at);
            lock(series).history.push_calls(rest);
            Series::stop(series);
        }
    }

    // ---- the view ----------------------------------------------------------------------

    fn view(&self, node: &Node, range: u64) -> View {
        let at = &node.at;
        let now = utc_ms();
        let period = Period::of(range, now);
        let missed = last_beat(at).map_or(0, |(beat, _)| beat.missed);
        let connected = lanes::talk(&at.machine()).is_some() && missed < 2;
        let old = is_old(at);
        let (there, until) = node.fetch.told(&period, connected && !old);
        let link = node.series.get().map(|link| own(link, &period, now));
        let mut link = link.unwrap_or_else(|| Told {
            loading: true,
            ..Told::default()
        });
        // Only the calls of now are still counted.
        link.calls_now = calls_now(at);
        link.calls.extend(link.calls_now.iter().cloned());
        let mut desk = self.desk.get().map(|desk| own(desk, &period, now));
        if let Some(desk) = &mut desk {
            let way = *lock(&node.route);
            desk.route = way.is_some() && way == *lock(&self.route);
        }
        let brief = lock(&node.brief).clone();
        show::view(Input {
            now,
            period,
            connected,
            old,
            brief: brief.map(|(brief, came)| (brief, came.elapsed().as_millis() as u64)),
            detail_until: until,
            node: there,
            desk: desk.unwrap_or_default(),
            link,
            queues: queues(at),
            limits: self.limits.clone(),
        })
    }
}

/// The files of one link of so many. One alone needs no more than a third: it
/// has a row in 15 s, not in 5.
fn share(links: usize) -> u64 {
    LINKS_QUOTA / links.max(3) as u64
}

/// The next time after `now`, in even steps.
fn next(at: Instant, every: Duration, now: Instant) -> Instant {
    let next = at + every;
    if next > now {
        next
    } else {
        now + every
    }
}

/// The machine has one figure for its network: of the way to the servers, when
/// it is the same for all of them.
fn route_of(nodes: &[Arc<Node>]) -> Option<IpAddr> {
    let connected = nodes.iter().filter(|node| node.is_connected());
    let mut routes = connected.filter_map(|node| *lock(&node.route));
    let first = routes.next()?;
    routes.all(|other| other == first).then_some(first)
}

fn look(machine: &mut Machine, desk: &Shared, until: Option<u64>) {
    let detail = until.is_some();
    let look = machine.look(Vec::new, detail);
    let mut cells = look.taken.v;
    cells.extend(window_cells());
    let (caps, fixed) = (machine.collector.caps(), machine.collector.fixed());
    let mut series = lock(desk);
    let about = series.history.about();
    if about.caps != caps || about.fixed != fixed {
        series.history.set_about(caps, fixed);
    }
    series.history.set_pace(machine.every_ms(detail), until);
    let span = look.taken.span_ms;
    series.put(cells, span, Vec::new(), &[], look.top);
}

/// What one of Deck's own series has of the period.
fn own(series: &Shared, period: &Period, now: u64) -> Told {
    let series = lock(series);
    let history = &series.history;
    let every = history.every_ms();
    let about = history.about();
    let raw = period.is_raw();
    let first = match raw {
        true => period.from,
        false => now.saturating_sub(LATELY),
    };
    let rows = history.rows(first, u64::MAX);
    let newest = rows.last().map(|row| row.at);
    let mut aggs = Vec::new();
    let gaps = match raw {
        true => gaps_in_rows(&rows, period.from, now),
        false => {
            aggs = history.aggs(period.from, u64::MAX, period.step, &about.header);
            gaps_in_aggs(&aggs, period.step, period.from, now)
        }
    };
    // The row that is not due yet is no gap.
    let late = |gap: &[u64; 2]| gap[1] < now || gap[1] - gap[0] > stale_after(every);
    let calls: Vec<Calls> = history.calls(period.from, u64::MAX);
    Told {
        run: history.run().to_string(),
        header: about.header.clone(),
        gaps: gaps.into_iter().filter(late).collect(),
        rows: rows.into_iter().cloned().collect(),
        aggs,
        events: (history.events(period.from, u64::MAX).into_iter())
            .cloned()
            .collect(),
        top: history.top().cloned(),
        calls,
        calls_now: Vec::new(),
        caps: about.caps.clone(),
        fixed: about.fixed.clone(),
        age_ms: newest.map(|at| now.saturating_sub(at)),
        every_ms: Some(every),
        loading: false,
        shift_ms: 0,
        error_ms: 0,
        route: false,
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
