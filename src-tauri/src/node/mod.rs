//! What Deck knows of each deck-server (docs/adr/0017-node-sync.md): one
//! stream per connected server, whatever the number of its chats, folded into
//! a state that is kept on disk and shown by the webview.
//!
//! * `fold.rs`: what the lines of the stream make of the state;
//! * `copy.rs`, `told.rs`: what is kept on disk;
//! * `run.rs`: the connection; `older.rs`: a server without the stream;
//! * `view.rs`: what the webview is given; `count.rs`: how many answers came
//!   since the last one told;
//! * `chat.rs`: the one chat on screen; `ops.rs`: commands that must not run
//!   twice.
//!
//! The webview asks for everything at (re)load ([`Nodes::state`]) and then gets
//! [`EVENT`]s with what changed, at most one that it has not confirmed: while
//! it is busy, changes replace each other here and nothing queues up.
//!
//! Locks: `sent` → `state`, `sent` → `bell`, and `told_file` → `disk` →
//! `state`. Files are written under `told_file` and `disk` only, so neither the
//! webview nor a command waits for them; and the stream waits for its own log
//! (`disk`) but not for `told.json`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bridge::Cancel;
use crate::herdr::{HerdrError, How, Result};
use crate::runtime::SharedRuntime;

pub mod chat;
pub mod commands;
mod copy;
mod count;
mod fold;
mod older;
mod ops;
mod run;
#[cfg(test)]
mod tests;
mod told;
mod view;

use chat::Chats;
pub use copy::{folder, lock_file};
use copy::{Copy, Directories, Lock};
use count::Counts;
use fold::{Fold, Kind};
use told::{Item, Known, News, Told, What};
use view::{AgentShot, Shot, Stage, Status, View};

/// `{server, n, status, tree? | patch?, agents?, news?, opened?}`.
pub const EVENT: &str = "deck://node";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The part of a server that this module talks to.
pub trait Wire: Send + Sync {
    fn call(&self, method: &str, params: Value, how: How) -> Result<Value>;
    /// Every line to `on_line` until it returns `false` (`Ok`), `cancel` comes
    /// or the stream ends (`Err`).
    fn stream(
        &self,
        method: &str,
        params: Value,
        cancel: &Cancel,
        on_line: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()>;
}

impl Wire for SharedRuntime {
    fn call(&self, method: &str, params: Value, how: How) -> Result<Value> {
        self.call_with(method, params, how)
    }

    fn stream(
        &self,
        method: &str,
        params: Value,
        cancel: &Cancel,
        on_line: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()> {
        (**self).stream(method, params, cancel, on_line)
    }
}

/// Where what is known goes.
pub trait Out: Send + Sync {
    /// To the webview.
    fn emit(&self, event: &str, payload: Value);
    /// Tabs and panes of a server, for the names in ARCHIVES.
    fn names(&self, tabs: &[Value], panes: &[Value]);
}

/// How a server is spoken to, found out with every connection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Way {
    #[default]
    Unknown,
    Node,
    /// A deck-server from before the node stream.
    Older,
    /// No deck-server.
    None,
}

/// "Not here" (ADR, "The node stream"), told by the words: the code of an
/// error does not come this far.
fn not_here(err: &HerdrError) -> Option<Way> {
    match err {
        HerdrError::Api { message, .. } if message.contains("unknown variant") => Some(Way::None),
        HerdrError::Api { message, .. } if message.contains("unknown method") => Some(Way::Older),
        _ => None,
    }
}

/// The times of a node.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// Without a line for so long (the server's heartbeat comes every 15 s)
    /// the connection is broken.
    silence: Duration,
    /// An older server's list of agents.
    poll: Duration,
    /// Between two events to the webview.
    frame: Duration,
    /// How long it is asked what became of a command.
    confirm: Duration,
    /// An older server's chat has said all it had after this long without a line.
    read: Duration,
    /// It is not followed for longer, also while it goes on sending.
    longest: Duration,
    /// Between two writes of what was told.
    save: Duration,
    /// Until files that could not be had are tried again.
    retry: Duration,
}

const PACE: Pace = Pace {
    silence: Duration::from_secs(45),
    poll: Duration::from_secs(15),
    frame: Duration::from_millis(100),
    confirm: Duration::from_secs(60),
    read: Duration::from_secs(15),
    longest: Duration::from_secs(600),
    save: Duration::from_secs(1),
    retry: Duration::from_secs(30),
};

/// Ends whatever stream a thread has open now, and those it would open later.
#[derive(Default)]
struct Leash(Mutex<(bool, Option<Cancel>)>);

impl Leash {
    /// For the next stream; `None` once it is over.
    fn next(&self) -> Option<Cancel> {
        let mut state = lock(&self.0);
        if state.0 {
            return None;
        }
        let cancel = Cancel::default();
        state.1 = Some(cancel.clone());
        Some(cancel)
    }

    fn end(&self) {
        let open = {
            let mut state = lock(&self.0);
            state.0 = true;
            state.1.take()
        };
        if let Some(open) = open {
            open.cancel();
        }
    }

    fn ended(&self) -> bool {
        lock(&self.0).0
    }

    /// Ends only the stream that is open now.
    fn cut(&self) {
        let open = lock(&self.0).1.take();
        if let Some(open) = open {
            open.cancel();
        }
    }
}

/// A request in a pane.
type Request = (String, String);

/// A request that was answered here.
struct Answered {
    /// From this `rev` on the record says so itself.
    until: u64,
    at: Instant,
}

/// What is shown at all. When it is another, everything is looked at again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Mode {
    older: bool,
    tree: bool,
    current: bool,
    news: bool,
}

#[derive(Default)]
struct State {
    fold: Fold,
    way: Way,
    /// Why the last connection ended; gone with the next head.
    error: Option<String>,
    /// When the server said last that the state is the current one (unix ms).
    as_of: Option<u64>,
    /// The server process of the newest head, whether it notes commands, and
    /// how many it had seen when it last said so.
    epoch: Option<String>,
    notes_ops: bool,
    ops: u64,
    dirs: Directories,
    inputs: HashMap<Request, Arc<Value>>,
    answered: HashMap<Request, Answered>,
    /// The server's clock in its newest head (unix ms).
    server_now: Option<u64>,
    told: Known,
    /// `told.json` does not say all of `told`.
    unsaved: bool,
    /// Agents of an older server, by pane.
    older: BTreeMap<String, Arc<Value>>,

    // What the view has yet to look at, beside what `fold` says itself.
    mode: Mode,
    look_at_all: bool,
    look_at: BTreeSet<String>,
    /// Some of `news` were told of.
    look_at_news: bool,
    /// What is not told yet, by pane.
    news: BTreeMap<String, Vec<News>>,
    /// The answers since the last one told, for those news.
    counts: Counts,
    /// `news` is another one: there may be something to count.
    uncounted: bool,
}

impl State {
    fn status(&self) -> Status {
        let state = match self.way {
            Way::Older => Stage::Older,
            Way::None => Stage::None,
            _ if self.fold.live() => Stage::Live,
            _ if self.fold.link_epoch().is_some() => Stage::Syncing,
            _ if self.error.is_some() => Stage::Offline,
            _ => Stage::Stale,
        };
        let now = matches!(state, Stage::Live | Stage::Older | Stage::None);
        Status {
            state,
            error: self.error.clone(),
            as_of_ms: self.as_of.filter(|_| !now),
            epoch: self.epoch.clone().filter(|_| state == Stage::Live),
            missing: if state == Stage::Older {
                older::MISSING
            } else {
                &[]
            },
        }
    }

    fn mode(&self, stage: Stage) -> Mode {
        // (Also while that server is away: there is nothing newer.)
        let older = stage == Stage::Older || !self.older.is_empty();
        Mode {
            older,
            tree: !older && stage != Stage::None && !self.fold.is_empty(),
            current: matches!(stage, Stage::Live | Stage::Older),
            news: self.fold.live() && matches!(self.told, Known::Is(_)),
        }
    }

    /// What the view has to look at since the last time; with `all`, and
    /// after a change that touches every chat, everything.
    fn changes(&mut self, all: bool) -> Shot {
        let status = self.status();
        let mode = self.mode(status.state);
        let all = all | std::mem::take(&mut self.look_at_all) | (mode != self.mode);
        self.mode = mode;
        let mut panes = std::mem::take(&mut self.look_at);
        let mut keys = BTreeSet::new();
        for key in self.fold.take_changed() {
            if key.0 != Kind::Agent {
                keys.insert(key);
            } else if !mode.older {
                panes.insert(key.1);
            }
        }
        let tree = if !mode.tree {
            Vec::new()
        } else if all {
            let all = self.fold.tree().iter();
            all.map(|(k, set)| (k.clone(), Some(set.clone()))).collect()
        } else {
            let set = |key: &fold::Key| self.fold.tree().get(key).cloned();
            keys.into_iter().map(|k| (k.clone(), set(&k))).collect()
        };
        if all {
            panes = if mode.older {
                self.older.keys().cloned().collect()
            } else {
                self.fold.agents().map(|a| a.pane.to_string()).collect()
            };
        }
        let agents = panes.iter().map(|p| (p.clone(), self.agent(p))).collect();
        Shot {
            news: self.news_of(&panes, all),
            status,
            all,
            has_tree: mode.tree,
            tree,
            agents,
        }
    }

    fn agent(&self, pane: &str) -> Option<AgentShot> {
        let (away, set) = if self.mode.older {
            (false, self.older.get(pane)?)
        } else {
            let agent = self.fold.agent(pane)?;
            (agent.away, agent.set)
        };
        let mut shot = AgentShot {
            away,
            set: set.clone(),
            inputs: HashMap::new(),
            answered: HashSet::new(),
        };
        for ask in set["asks"].as_array().into_iter().flatten() {
            let Some(id) = fold::text(ask, "request_id") else {
                continue;
            };
            let key = (pane.to_string(), id.to_string());
            if let Some(input) = self.inputs.get(&key) {
                shot.inputs.insert(key.1.clone(), input.clone());
            }
            if self.answered.contains_key(&key) {
                shot.answered.insert(key.1);
            }
        }
        Some(shot)
    }

    /// What is not told yet, if that is something else than before: looked up
    /// for `panes`, and for those that had news when some were told of.
    fn news_of(&mut self, panes: &BTreeSet<String>, all: bool) -> Option<Vec<News>> {
        let told = std::mem::take(&mut self.look_at_news);
        let mut news = std::mem::take(&mut self.news);
        let mut differs = false;
        let mut look = panes.clone();
        if told || all {
            look.extend(news.keys().cloned());
        }
        for pane in look {
            let agent = self.fold.agent(&pane).filter(|_| self.mode.news);
            let mut now = match (&self.told, agent) {
                (Known::Is(told), Some(agent)) => told.news(std::iter::once(agent)),
                _ => Vec::new(),
            };
            if let Known::Is(told) = &self.told {
                for item in now.iter_mut().filter(|n| n.what == What::Reply) {
                    item.count = self.counts.of(item, told.reply(&item.session));
                }
            }
            let was = news.remove(&pane).unwrap_or_default();
            differs |= was != now;
            if !now.is_empty() {
                news.insert(pane, now);
            }
        }
        self.news = news;
        self.uncounted |= differs;
        differs.then(|| self.news.values().flatten().cloned().collect())
    }

    /// Hides a request that was answered until the record says so at `until`.
    fn hide(&mut self, key: Request, until: u64) {
        self.look_at.insert(key.0.clone());
        let at = Instant::now();
        self.answered.insert(key, Answered { until, at });
        self.sweep();
    }

    fn has_input(&mut self, key: Request, ask: Value) {
        if self.asks(&key) {
            self.look_at.insert(key.0.clone());
            self.inputs.insert(key, Arc::new(ask));
        }
    }

    /// Shows again what was answered here, where `over` says that it is over.
    fn unhide(&mut self, over: impl Fn(&Answered) -> bool) {
        let look_at = &mut self.look_at;
        self.answered.retain(|key, answered| {
            let over = over(answered);
            if over {
                look_at.insert(key.0.clone());
            }
            !over
        });
    }

    /// The node is known now: whether it is new, and what counts as told then.
    fn settle_told(&mut self) {
        if !self.fold.live() {
            return;
        }
        let node_id = self.fold.node_id().unwrap_or_default().to_string();
        match &self.told {
            Known::Unread => return,
            Known::Is(told) if told.is_of(&node_id) => return,
            _ => {}
        }
        let told = match &self.told {
            Known::Is(told) if told.is_lost() => Told::new(&node_id),
            _ => {
                let now = self.server_now.unwrap_or_else(copy::now_ms);
                Told::first(&node_id, self.fold.agents(), now)
            }
        };
        self.told = Known::Is(Arc::new(told));
        self.unsaved = true;
        self.look_at_all = true;
    }

    /// Whether this request is open by what is known now.
    fn asks(&self, (pane, request): &Request) -> bool {
        let agent = self.fold.agent(pane);
        let of_node = agent.is_some_and(|a| a.asks().any(|(id, _)| id == request));
        let of_older = |set: &Arc<Value>| {
            let asks = set["asks"].as_array().into_iter().flatten();
            asks.into_iter().any(|a| a["request_id"] == **request)
        };
        of_node || self.older.get(pane).is_some_and(of_older)
    }

    /// Drops what was kept for requests that are closed by now.
    fn sweep(&mut self) {
        let mut answered = std::mem::take(&mut self.answered);
        answered.retain(|key, answered| {
            let seen = self.fold.agent(&key.0).map_or(0, |a| a.rev);
            let hidden = self.asks(key) && seen < answered.until;
            if !hidden {
                self.look_at.insert(key.0.clone());
            }
            hidden
        });
        self.answered = answered;
        let mut inputs = std::mem::take(&mut self.inputs);
        inputs.retain(|key, _| self.asks(key));
        self.inputs = inputs;
    }

    /// A head: which server process this is.
    fn head(&mut self, head: &Value) {
        let epoch = fold::text(head, "epoch").map(str::to_string);
        if self.epoch != epoch {
            self.unhide(|_| true);
            self.ops = 0;
        }
        self.epoch = epoch;
        let features = head["features"].as_array().into_iter().flatten();
        self.notes_ops = features.into_iter().any(|f| f == "op");
        self.saw_ops(head);
        self.server_now = head["now"].as_u64().filter(|now| *now > 0);
        self.way = Way::Node;
        self.error = None;
        self.older.clear();
        self.counts.try_again();
    }

    fn saw_ops(&mut self, reply: &Value) {
        self.ops = self.ops.max(reply["ops"].as_u64().unwrap_or(0));
    }
}

/// The files of a node, while this Deck may write them.
#[derive(Default)]
struct Disk {
    copy: Option<Copy>,
    /// (Who writes `told.json` holds it too, without `disk`.)
    lock: Option<Arc<Lock>>,
    /// Failed so often in a row, the copy is not tried again before `next`.
    tries: u32,
    next: Option<Instant>,
}

impl Disk {
    /// Deck goes on without a copy for now. What is on disk stays: it is the
    /// node as it was before, and the next try replaces it.
    fn failed(&mut self, err: &std::io::Error, retry: Duration) {
        let pause = retry * (1 << self.tries.min(6));
        tracing::warn!(%err, ?pause, "a node is not kept on disk; it is tried again");
        self.copy = None;
        self.tries += 1;
        self.next = Some(Instant::now() + pause);
    }
}

/// What the webview was given last.
#[derive(Default)]
struct Sent {
    n: u64,
    view: View,
    /// Panes that were opened, in the event that is not confirmed.
    opened: Vec<String>,
}

#[derive(Default)]
struct Bell {
    /// Something changed since the last look.
    rang: bool,
    /// The webview has yet to confirm the last event.
    waits: bool,
    /// The server answered: a new connection is worth a try.
    kicked: bool,
    /// How this server process is spoken to; `None` while that is found out.
    settled: Option<Way>,
    /// There is something for `told.json`.
    save: bool,
    /// There may be answers to count.
    count: bool,
    over: bool,
}

/// One connected server.
pub struct Node {
    pub server: String,
    dir: PathBuf,
    address: String,
    wire: Arc<dyn Wire>,
    out: Arc<dyn Out>,
    pace: Pace,
    state: Mutex<State>,
    disk: Mutex<Disk>,
    /// Held while `told.json` is read or written.
    told_file: Mutex<()>,
    sent: Mutex<Sent>,
    bell: Mutex<Bell>,
    rung: Condvar,
    /// Messages on their way and interrupts that wait for them, oldest first.
    sending: Mutex<Vec<ops::OnItsWay>>,
    sent_one: Condvar,
    leash: Leash,
    /// For `deck.agent.replies`.
    counting: Leash,
}

impl Node {
    fn start(
        server: &str,
        address: &str,
        root: &std::path::Path,
        wire: Arc<dyn Wire>,
        out: Arc<dyn Out>,
        pace: Pace,
    ) -> Arc<Node> {
        let node = Arc::new(Node {
            server: server.into(),
            dir: copy::folder(root, address),
            address: address.into(),
            wire,
            out,
            pace,
            state: Mutex::default(),
            disk: Mutex::default(),
            told_file: Mutex::default(),
            sent: Mutex::default(),
            bell: Mutex::default(),
            rung: Condvar::new(),
            sending: Mutex::default(),
            sent_one: Condvar::new(),
            leash: Leash::default(),
            counting: Leash::default(),
        });
        let (runs, tells, keeps) = (node.clone(), node.clone(), node.clone());
        let counts = node.clone();
        let threads = [
            std::thread::Builder::new()
                .name("deck-node".into())
                .spawn(move || runs.run()),
            std::thread::Builder::new()
                .name("deck-node-view".into())
                .spawn(move || tells.tell_webview()),
            std::thread::Builder::new()
                .name("deck-node-told".into())
                .spawn(move || keeps.keep_told()),
            std::thread::Builder::new()
                .name("deck-node-count".into())
                .spawn(move || counts.count_answers()),
        ];
        for err in threads.into_iter().filter_map(std::result::Result::err) {
            tracing::error!(%err, "no thread for a node");
        }
        node
    }

    /// The server was disconnected. When this returns the files are free, and
    /// the webview hears nothing of it any more.
    fn stop(&self) {
        lock(&self.bell).over = true;
        self.rung.notify_all();
        // An event that is being made goes out before.
        drop(lock(&self.sent));
        // (While the state is still live: it says which requests are closed.)
        self.save_told();
        self.leash.end();
        self.counting.end();
        *lock(&self.disk) = Disk::default();
    }

    fn ring(&self) {
        lock(&self.bell).rang = true;
        self.rung.notify_all();
    }

    /// Waits for at most `timeout`; `true`: the server was reached meanwhile.
    fn pause(&self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        let mut bell = lock(&self.bell);
        loop {
            if bell.over {
                return true;
            }
            if std::mem::take(&mut bell.kicked) {
                bell.settled = None;
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            bell = self
                .rung
                .wait_timeout(bell, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Another connection to the server has just been answered.
    pub fn reachable(&self) {
        let mut bell = lock(&self.bell);
        // (An open stream finds out by itself.)
        bell.kicked |= bell.settled != Some(Way::Node);
        if bell.settled == Some(Way::Older) {
            // Reading its chats can wait: it may be a newer one by now. (Cut
            // before the bell is let go, or it is the new stream that is cut.)
            self.leash.cut();
        }
        drop(bell);
        self.rung.notify_all();
    }

    fn kicked(&self) -> bool {
        lock(&self.bell).kicked
    }

    fn settle(&self, way: Option<Way>) {
        let mut bell = lock(&self.bell);
        bell.settled = way;
        bell.kicked &= way.is_none();
        self.rung.notify_all();
    }

    /// How the server is spoken to, once that is known; else after `timeout`
    /// [`Way::Unknown`].
    pub fn wait_way(&self, timeout: Duration) -> Way {
        let open = |bell: &mut Bell| !bell.over && (bell.kicked || bell.settled.is_none());
        let (bell, _) = self
            .rung
            .wait_timeout_while(lock(&self.bell), timeout, open)
            .unwrap_or_else(PoisonError::into_inner);
        bell.settled.filter(|_| !bell.kicked).unwrap_or_default()
    }

    /// The same, without waiting.
    pub fn way(&self) -> Way {
        lock(&self.state).way
    }

    /// Its stream is up to date, or an older server's list comes.
    fn answers(&self) -> bool {
        let state = lock(&self.state);
        state.way == Way::Older || state.fold.live()
    }

    // ---- the webview ------------------------------------------------------------

    fn tell_webview(&self) {
        loop {
            let mut bell = lock(&self.bell);
            while !bell.over && (bell.waits || !bell.rang) {
                bell = self.rung.wait(bell).unwrap_or_else(PoisonError::into_inner);
            }
            if bell.over {
                return;
            }
            bell.rang = false;
            drop(bell);
            self.tell_changes();
            // What changes meanwhile is told together.
            std::thread::sleep(self.pace.frame);
        }
    }

    fn tell_changes(&self) {
        let mut sent = lock(&self.sent);
        if lock(&self.bell).over {
            return;
        }
        let (shot, opened) = {
            let mut state = lock(&self.state);
            (state.changes(false), state.fold.take_opened())
        };
        self.count_news();
        let (change, (tabs, panes)) = sent.view.change(shot);
        if let Some(mut change) = change {
            sent.n += 1;
            change["server"] = json!(self.server);
            change["n"] = json!(sent.n);
            if !opened.is_empty() {
                change["opened"] = json!(opened);
            }
            sent.opened.extend(opened);
            lock(&self.bell).waits = true;
            self.out.emit(EVENT, change);
        }
        drop(sent);
        if !panes.is_empty() {
            self.out.names(&tabs, &panes);
        }
    }

    /// What was looked up as news just now may need a count.
    fn count_news(&self) {
        if std::mem::take(&mut lock(&self.state).uncounted) {
            self.ring_count();
        }
    }

    /// The id the node gave itself, once it has told it.
    pub fn node_id(&self) -> Option<String> {
        lock(&self.state).fold.node_id().map(Into::into)
    }

    /// Everything, for a webview that has just been loaded or has lost an
    /// event: they go on from here.
    pub fn whole(&self) -> Value {
        let mut sent = lock(&self.sent);
        let (shot, opened) = {
            let mut state = lock(&self.state);
            (state.changes(false), state.fold.take_opened())
        };
        self.count_news();
        let (_, (tabs, panes)) = sent.view.change(shot);
        sent.opened.extend(opened);
        sent.n += 1;
        let mut whole = sent.view.whole();
        whole["server"] = json!(self.server);
        whole["n"] = json!(sent.n);
        // Also those of the event that was not confirmed.
        let opened = std::mem::take(&mut sent.opened);
        if !opened.is_empty() {
            whole["opened"] = json!(opened);
        }
        self.confirmed();
        drop(sent);
        if !panes.is_empty() {
            self.out.names(&tabs, &panes);
        }
        whole
    }

    fn confirmed(&self) {
        lock(&self.bell).waits = false;
        self.rung.notify_all();
    }

    /// The webview has drawn event `n`.
    pub fn ack(&self, n: u64) {
        let mut sent = lock(&self.sent);
        if sent.n == n {
            sent.opened.clear();
            self.confirmed();
        }
    }

    // ---- told -------------------------------------------------------------------

    /// The webview has told the user of these, or decided that they are not
    /// the user's business. Written soon after: a Deck that is killed before
    /// tells it again.
    pub fn told(&self, items: &[Item]) {
        {
            let mut state = lock(&self.state);
            let Known::Is(told) = &mut state.told else {
                return;
            };
            if !Arc::make_mut(told).tell(items) {
                return;
            }
            state.unsaved = true;
            state.look_at_news = true;
        }
        self.ring();
        self.ring_told();
    }

    fn ring_told(&self) {
        lock(&self.bell).save = true;
        self.rung.notify_all();
    }

    /// Writes `told.json`, all that came within a moment at once; and tries
    /// again for the files that could not be had.
    fn keep_told(&self) {
        let wait = |timeout, until: &dyn Fn(&Bell) -> bool| {
            let bell = lock(&self.bell);
            let waited = self.rung.wait_timeout_while(bell, timeout, |b| !until(b));
            let (mut bell, _) = waited.unwrap_or_else(PoisonError::into_inner);
            let over = bell.over;
            if !over {
                bell.save = false;
            }
            over
        };
        loop {
            if wait(self.pace.retry, &|b| b.over || b.save) {
                return;
            }
            self.take_folder();
            self.read_told();
            if !self.save_told() {
                continue;
            }
            let bell = lock(&self.bell);
            let _ = self
                .rung
                .wait_timeout_while(bell, self.pace.save, |b| !b.over);
        }
    }

    /// Only the Deck that owns the folder writes. Says whether it tried to.
    fn save_told(&self) -> bool {
        let _file = lock(&self.told_file);
        let Some(_own) = lock(&self.disk).lock.clone() else {
            return false;
        };
        let (told, records) = {
            let mut state = lock(&self.state);
            let Known::Is(told) = &state.told else {
                return false;
            };
            if !state.unsaved {
                return false;
            }
            let told = told.clone();
            let records = state.fold.agents().map(|a| a.set.clone());
            let records: Option<Vec<_>> = state.fold.live().then(|| records.collect());
            state.unsaved = false;
            (told, records)
        };
        let mut told = Told::clone(&told);
        if let Some(records) = records {
            told.prune(&records);
        }
        if let Err(err) = told.write(&self.dir) {
            tracing::warn!(%err, "told.json was not written; it is tried again");
            lock(&self.state).unsaved = true;
        }
        true
    }

    /// What was told, also for a Deck that does not own the folder.
    fn read_told(&self) {
        let _file = lock(&self.told_file);
        if !matches!(lock(&self.state).told, Known::Unread) {
            return;
        }
        match Told::read(&self.dir) {
            Ok(told) => {
                let mut state = lock(&self.state);
                state.told = told.map_or(Known::New, |told| Known::Is(Arc::new(told)));
                state.settle_told();
            }
            Err(err) => {
                tracing::warn!(%err, "told.json cannot be read; nothing is told until it can");
                return;
            }
        }
        self.ring();
    }

    /// Takes the folder when no other Deck has it, and opens the copy: at the
    /// start with what it says, later for what is known here. Also again after
    /// it could not be written.
    fn take_folder(&self) {
        let _file = lock(&self.told_file);
        let mut disk = lock(&self.disk);
        let too_soon = disk.next.is_some_and(|next| next > Instant::now());
        if self.leash.ended() || disk.copy.is_some() || too_soon {
            return;
        }
        let (fold, dirs) = {
            let state = lock(&self.state);
            (state.fold.clone(), state.dirs.clone())
        };
        let anew = fold.is_empty() && fold.link_epoch().is_none();
        if !anew && !fold.can_be_kept() {
            return;
        }
        let mut theirs = None;
        let first = disk.lock.is_none();
        if first {
            let Some(own) = Lock::take(&self.dir) else {
                tracing::debug!(server = %self.server, "the folder of this node is not ours");
                return;
            };
            theirs = match Told::read(&self.dir) {
                Ok(theirs) => theirs,
                Err(err) => {
                    tracing::warn!(%err, "told.json cannot be read; the folder is left alone");
                    disk.failed(&err, self.pace.retry);
                    return;
                }
            };
            disk.lock = Some(Arc::new(own));
        }
        let open = || {
            let (mut copy, kept) = Copy::open(&self.dir, &self.address)?;
            if !anew {
                copy.compact(&fold, &dirs)?;
            }
            Ok((copy, kept))
        };
        match open() {
            Ok((copy, kept)) => {
                if anew {
                    let mut state = lock(&self.state);
                    state.fold = kept.fold;
                    state.dirs.extend(kept.dirs);
                    state.as_of = kept.at_ms;
                    state.look_at_all = true;
                }
                disk.copy = Some(copy);
                (disk.tries, disk.next) = (0, None);
            }
            Err(err) => disk.failed(&err, self.pace.retry),
        }
        if !first {
            drop(disk);
            self.ring();
            return;
        }
        {
            let mut state = lock(&self.state);
            state.told = match (std::mem::take(&mut state.told), theirs) {
                (Known::Is(mut ours), theirs) => {
                    if let Some(theirs) = theirs.filter(|t| ours.is_same_node(t)) {
                        Arc::make_mut(&mut ours).merge(theirs);
                    }
                    state.unsaved = true;
                    state.look_at_news = true;
                    Known::Is(ours)
                }
                (_, Some(theirs)) => Known::Is(Arc::new(theirs)),
                (_, None) => Known::New,
            };
            state.settle_told();
        }
        drop(disk);
        self.ring();
        self.ring_told();
    }

    // ---- on demand ----------------------------------------------------------------

    /// Slash commands or models by their hash, from the copy when it has them.
    pub fn directory(&self, hash: &str) -> Result<Value> {
        if let Some(known) = lock(&self.state).dirs.get(hash) {
            return Ok(known.clone());
        }
        let dir = self
            .wire
            .call("deck.agent.dir", json!({ "hash": hash }), How::default())?;
        let mut disk = lock(&self.disk);
        lock(&self.state).dirs.insert(hash.into(), dir.clone());
        self.keep(&mut disk, |copy| copy.directory(&dir));
        Ok(dir)
    }

    /// An open request with its whole input; the agent's record has it from
    /// then on.
    pub fn ask(&self, pane: &str, request: &str) -> Result<Value> {
        let params = json!({ "pane_id": pane, "request_id": request });
        let ask = self.wire.call("deck.agent.ask", params, How::default())?;
        {
            let mut state = lock(&self.state);
            state.has_input((pane.into(), request.into()), ask.clone());
        }
        self.ring();
        Ok(ask)
    }

    fn keep(&self, disk: &mut Disk, write: impl FnOnce(&mut Copy) -> std::io::Result<()>) {
        let Some(copy) = &mut disk.copy else {
            return;
        };
        if let Err(err) = write(copy) {
            disk.failed(&err, self.pace.retry);
        }
    }
}

/// What [`Nodes::stop`] sets first: it also says which connection is meant,
/// when the same server was connected again meanwhile.
pub type Stop = Arc<AtomicBool>;

struct Open {
    node: Arc<Node>,
    stop: Stop,
}

/// The connected servers.
pub struct Nodes {
    root: PathBuf,
    out: Arc<dyn Out>,
    open: Mutex<HashMap<String, Open>>,
    pub chats: Chats,
}

impl Nodes {
    pub fn new(data_dir: &std::path::Path, out: Arc<dyn Out>) -> Nodes {
        Nodes {
            root: data_dir.join("nodes"),
            out,
            open: Mutex::default(),
            chats: Chats::default(),
        }
    }

    pub fn get(&self, server: &str) -> Option<Arc<Node>> {
        lock(&self.open).get(server).map(|o| o.node.clone())
    }

    /// `address` is the whole one: user, machine and socket. `stop`: the
    /// connection's; nothing starts when it is set already.
    pub fn start(&self, server: &str, address: &str, wire: Arc<dyn Wire>, stop: Stop) {
        loop {
            let before = {
                let mut open = lock(&self.open);
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let before = open.remove(server);
                if before.is_none() {
                    let out = self.out.clone();
                    let node = Node::start(server, address, &self.root, wire, out, PACE);
                    open.insert(server.into(), Open { node, stop });
                    return;
                }
                before
            };
            // It has to give the folder back first.
            before.into_iter().for_each(|open| self.end(open));
        }
    }

    /// Ends the connection of `server` that `stop` belongs to.
    pub fn stop(&self, server: &str, stop: &Stop) {
        stop.store(true, Ordering::SeqCst);
        let open = {
            let mut open = lock(&self.open);
            let this = open.get(server).is_some_and(|o| Arc::ptr_eq(&o.stop, stop));
            this.then(|| open.remove(server)).flatten()
        };
        open.into_iter().for_each(|open| self.end(open));
    }

    fn end(&self, open: Open) {
        self.chats.leave(&open.node);
        open.node.stop();
    }

    /// Deck ends.
    pub fn stop_all(&self) {
        let all = std::mem::take(&mut *lock(&self.open));
        all.into_values().for_each(|open| self.end(open));
    }

    /// The entry of the server at `address` is removed: nothing of it stays.
    pub fn forget(&self, address: &str) {
        let at_it: Vec<(String, Stop)> = lock(&self.open)
            .iter()
            .filter(|(_, o)| o.node.address == address)
            .map(|(server, o)| (server.clone(), o.stop.clone()))
            .collect();
        for (server, stop) in &at_it {
            self.stop(server, stop);
        }
        copy::forget(&self.root, address);
    }

    /// Removes old copies, in the background.
    pub fn tidy(&self) {
        let root = self.root.clone();
        let mine: BTreeSet<PathBuf> = lock(&self.open)
            .values()
            .map(|o| o.node.dir.clone())
            .collect();
        std::thread::spawn(move || copy::tidy(&root, &mine));
    }

    /// Everything about every server, without the network.
    pub fn state(&self) -> Vec<Value> {
        let nodes: Vec<Arc<Node>> = (lock(&self.open).values().map(|o| o.node.clone())).collect();
        nodes.iter().map(|n| n.whole()).collect()
    }
}
