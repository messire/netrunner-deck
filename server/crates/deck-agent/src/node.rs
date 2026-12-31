//! The node stream (`deck.agent.node`, docs/adr/0017-node-sync.md) without
//! its sockets: the map of records that a node consists of, ordered by one
//! counter, and what a client that has some of them is sent.
//!
//! A subscriber is only a position in `rev`: it holds no queue, so a slow
//! one costs nothing and skips the states in between. Under the lock is only
//! the map. A record's text and hash are made by whoever sends it first.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::hold::Timed;
use crate::state::hash_hex;
use crate::tally::Tally;
use crate::{AgentState, Status};

pub const PROTOCOL: u64 = 1;
/// A batch is at most this long; one larger record goes alone.
pub const BATCH_BYTES: usize = 32 * 1024;
/// Removals that are remembered; older cursors reconcile.
pub const TOMBSTONES: usize = 4096;
const BUCKETS: usize = 256;
/// Records taken from the map at a time.
const TAKE: usize = 64;
/// The hash of a record outside the digest.
const NO_HASH: &str = "0000000000000000";
pub const FOCUS_ID: &str = "focus";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Workspace,
    Tab,
    Pane,
    Focus,
    Agent,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Workspace => "workspace",
            Kind::Tab => "tab",
            Kind::Pane => "pane",
            Kind::Focus => "focus",
            Kind::Agent => "agent",
        }
    }
}

#[derive(Debug, PartialEq)]
enum Body {
    Agent(Box<AgentState>),
    Tree(Value),
    Gone,
}

/// One change of the tree: the record's new content, or that it is gone.
#[derive(Debug, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub id: String,
    pub set: Option<Value>,
}

#[derive(Debug)]
struct Record {
    rev: u64,
    kind: Kind,
    id: String,
    body: Body,
    /// When it became so.
    since: Instant,
    /// `h`, and the item as it is sent.
    text: OnceLock<(String, String)>,
}

fn bucket_of(id: &str) -> String {
    hash_hex(&[id], 1)
}

impl Record {
    fn text(&self) -> &(String, String) {
        self.text.get_or_init(|| {
            let mut item = json!({ "rev": self.rev, "kind": self.kind.as_str(), "id": self.id });
            let (hashed, set) = match &self.body {
                Body::Gone => {
                    item["gone"] = json!(true);
                    return (NO_HASH.into(), item.to_string());
                }
                Body::Tree(set) => (set.to_string(), set.clone()),
                Body::Agent(state) => {
                    let set = state.to_json();
                    // The time of the last reply is not the same on every
                    // clock, and says nothing the id does not.
                    let mut hashed = set.clone();
                    if let Some(reply) = &state.last_reply {
                        hashed.insert("last_reply".into(), json!({ "id": reply.id }));
                    }
                    (Value::from(hashed).to_string(), Value::from(set))
                }
            };
            let h = if self.kind == Kind::Focus {
                NO_HASH.to_string()
            } else {
                bucket_of(&self.id) + &hash_hex(&[self.kind.as_str(), &self.id, &hashed], 7)
            };
            item["h"] = json!(h);
            item["set"] = set;
            (h, item.to_string())
        })
    }

    fn bucket(&self) -> usize {
        usize::from_str_radix(&self.text().0[..2], 16).unwrap_or(0)
    }

    /// Part of what the digest counts.
    fn counts(&self) -> bool {
        self.kind != Kind::Focus && self.body != Body::Gone
    }

    fn asks(&self) -> bool {
        matches!(&self.body, Body::Agent(state) if state.status == Status::Blocked)
    }
}

/// The hash of each bucket: the XOR of what follows the bucket's two digits
/// in its records' `h`.
fn sums<'a>(hashes: impl Iterator<Item = &'a str>) -> [u64; BUCKETS] {
    let mut sums = [0; BUCKETS];
    for h in hashes {
        let (Ok(bucket), Ok(rest)) = (
            usize::from_str_radix(&h[..2], 16),
            u64::from_str_radix(&h[2..], 16),
        ) else {
            continue;
        };
        sums[bucket] ^= rest;
    }
    sums
}

/// The digest a client that has records with these hashes sends.
pub fn digest<'a>(hashes: impl Iterator<Item = &'a str>) -> Vec<String> {
    sums(hashes).iter().map(|s| format!("{s:014x}")).collect()
}

#[derive(Default)]
struct Node {
    rev: u64,
    /// The `rev` of the newest removal that was forgotten.
    floor: u64,
    by_id: HashMap<(Kind, String), u64>,
    by_rev: BTreeMap<u64, Arc<Record>>,
    gone: BTreeSet<u64>,
    /// Agents that wait for an answer.
    asking: BTreeSet<u64>,
    /// The newest change of the tree.
    tree_rev: u64,
    /// Subscribers there are, and changes they were to be told of: each
    /// change counts for each of them.
    clients: u64,
    came: u64,
    /// Grows with every change and [`Hub::poke`]: what a stream waits on.
    wakes: u64,
}

impl Node {
    fn get(&self, kind: Kind, id: &str) -> Option<&Arc<Record>> {
        self.by_rev.get(self.by_id.get(&(kind, id.to_string()))?)
    }

    /// Returns the record it replaces, to be dropped without the lock.
    fn put(&mut self, kind: Kind, id: &str, body: Body) -> Option<Arc<Record>> {
        self.rev += 1;
        self.came += self.clients;
        self.wakes += 1;
        let rev = self.rev;
        let old = self.by_id.insert((kind, id.to_string()), rev);
        let old = old.and_then(|old| {
            self.gone.remove(&old);
            self.asking.remove(&old);
            self.by_rev.remove(&old)
        });
        let record = Record {
            rev,
            kind,
            id: id.to_string(),
            body,
            since: Instant::now(),
            text: OnceLock::new(),
        };
        if kind != Kind::Agent {
            self.tree_rev = rev;
        }
        if record.asks() {
            self.asking.insert(rev);
        }
        if record.body == Body::Gone {
            self.gone.insert(rev);
        }
        self.by_rev.insert(rev, Arc::new(record));
        while self.gone.len() > TOMBSTONES {
            let Some(oldest) = self.gone.pop_first() else {
                break;
            };
            self.floor = oldest;
            if let Some(record) = self.by_rev.remove(&oldest) {
                self.by_id.remove(&(record.kind, record.id.clone()));
            }
        }
        old
    }
}

/// The records of this node, for every subscriber.
pub struct Hub {
    pub node_id: String,
    pub epoch: String,
    node: Timed<Node>,
    changed: Condvar,
}

impl Hub {
    pub fn new(node_id: String, epoch: String) -> Hub {
        Hub {
            node_id,
            epoch,
            node: Timed::new(Node::default()),
            changed: Condvar::new(),
        }
    }

    /// An agent's record as it is now; returns the `rev` that has it. A
    /// record that says the same as before takes none.
    pub fn agent(&self, id: &str, state: AgentState) -> u64 {
        let body = Body::Agent(Box::new(state));
        let mut node = self.node.lock();
        if let Some(same) = node.get(Kind::Agent, id).filter(|r| r.body == body) {
            return same.rev;
        }
        let old = node.put(Kind::Agent, id, body);
        let rev = node.rev;
        drop(node);
        self.changed.notify_all();
        drop(old);
        rev
    }

    pub fn agent_gone(&self, id: &str) {
        let mut node = self.node.lock();
        if node.get(Kind::Agent, id).is_some_and(|r| r.counts()) {
            let _old = node.put(Kind::Agent, id, Body::Gone);
            drop(node);
            self.changed.notify_all();
        }
    }

    /// Whether this agent has a record.
    pub fn has_agent(&self, id: &str) -> bool {
        let node = self.node.lock();
        node.get(Kind::Agent, id).is_some_and(|r| r.counts())
    }

    /// What differs in the tree, in one step.
    pub fn tree(&self, changes: Vec<Change>) {
        if changes.is_empty() {
            return;
        }
        let mut old = Vec::with_capacity(changes.len());
        let mut node = self.node.lock();
        for change in changes {
            let body = change.set.map_or(Body::Gone, Body::Tree);
            old.push(node.put(change.kind, &change.id, body));
        }
        drop(node);
        self.changed.notify_all();
    }

    /// Something besides the records changed that a stream may wait for.
    pub fn poke(&self) {
        self.node.lock().wakes += 1;
        self.changed.notify_all();
    }

    /// For [`Hub::wait`]: read before looking at what may change.
    pub fn seen(&self) -> u64 {
        self.node.lock().wakes
    }

    /// Waits until something changed since `seen`.
    pub fn wait(&self, seen: u64, timeout: Duration) {
        let node = self.node.lock();
        if node.wakes == seen {
            drop(node.wait(&self.changed, timeout));
        }
    }

    /// The newest position.
    pub fn rev(&self) -> u64 {
        self.node.lock().rev
    }

    /// One more subscriber, for as long as the guard is there.
    pub fn joined(&self) -> Joined<'_> {
        self.node.lock().clients += 1;
        Joined(self)
    }

    /// Changes that subscribers were to be told of ([`Tally::came`]).
    pub fn came(&self) -> u64 {
        self.node.lock().came
    }

    /// How many records are newer than `pos`.
    pub fn newer(&self, pos: u64) -> usize {
        let node = self.node.lock();
        node.by_rev.range(pos.saturating_add(1)..).count()
    }

    pub fn stats(&self) -> Value {
        self.node.stats()
    }

    fn all(&self) -> (u64, Vec<Arc<Record>>) {
        let node = self.node.lock();
        (node.rev, node.by_rev.values().cloned().collect())
    }
}

/// A subscriber that is counted.
pub struct Joined<'a>(&'a Hub);

impl Drop for Joined<'_> {
    fn drop(&mut self) {
        self.0.node.lock().clients -= 1;
    }
}

/// How a client is brought up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    /// It has this node's records: what changed since.
    Delta,
    /// It has records of before: the buckets that differ (the hashes of its own).
    Reconcile(Vec<Option<u64>>),
    /// It has none that count.
    Snapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Asks,
    Tree,
    Agents,
    /// What changed after the parts above, and from then on.
    After,
}

#[derive(Debug, Clone)]
enum Part {
    Record(Kind, String),
    /// All ids of this kind in this bucket: what is not named is gone.
    Ids(Kind, usize),
}

impl Part {
    fn id(&self) -> Option<&str> {
        match self {
            Part::Record(_, id) => Some(id),
            Part::Ids(..) => None,
        }
    }
}

/// What a stream may count on.
#[derive(Debug, Clone, Copy)]
pub struct Ready {
    /// The tree was looked through after this client came.
    pub tree: bool,
    /// The hosts of before a restart had their time to come back.
    pub hosts: bool,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    /// One line to send.
    Line(String),
    /// Nothing until something changes ([`Hub::wait`]).
    Wait,
    /// It fell so far behind that removals were forgotten: it must connect
    /// again and reconcile.
    Lost,
}

/// One subscriber.
pub struct Stream {
    mode: Mode,
    stage: Stage,
    planned: bool,
    parts: VecDeque<Part>,
    /// Everything up to here was sent, or is to be sent in the parts.
    pos: u64,
    /// Changes of agents up to here are in the agents' part.
    agents: u64,
    /// Requests opened up to here were sent.
    asked: u64,
    sent: HashSet<u64>,
    /// Agents that were sent before their part was planned: it says how each
    /// of them is by then, whatever the digests say.
    early: HashSet<String>,
    live: Option<u64>,
    opened: Instant,
    /// Since when the oldest record of the last line waited.
    since: Instant,
    /// What became of the changes (`came` is the hub's).
    pub tally: Tally,
}

/// What a client had before the next line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Had {
    /// Of the records up to here, all but those `left`.
    pub pos: u64,
    pub left: usize,
}

impl Stream {
    /// From the params of `deck.agent.node`; with the head's `result`.
    pub fn open(hub: &Hub, params: &Value, ops: u64) -> (Stream, Value) {
        let cursor = params.get("cursor").and_then(Value::as_u64);
        let ours = params.get("epoch").and_then(Value::as_str) == Some(hub.epoch.as_str());
        let digest = params
            .get("digest")
            .and_then(Value::as_array)
            .filter(|d| d.len() == BUCKETS);
        let (floor, rev) = {
            let node = hub.node.lock();
            (node.floor, node.rev)
        };
        let known = cursor.filter(|c| ours && (floor..=rev).contains(c));
        let (mode, name) = match (known, digest) {
            (Some(_), _) => (Mode::Delta, "delta"),
            (None, Some(theirs)) => {
                let sum = |v: &Value| u64::from_str_radix(v.as_str()?, 16).ok();
                let theirs = theirs.iter().map(sum).collect();
                (Mode::Reconcile(theirs), "reconcile")
            }
            (None, None) => (Mode::Snapshot, "snapshot"),
        };
        let head = json!({
            "protocol": PROTOCOL, "node_id": hub.node_id, "epoch": hub.epoch, "ops": ops,
            "mode": name, "features": ["op"],
        });
        let stream = Stream {
            stage: if known.is_some() {
                Stage::After
            } else {
                Stage::Asks
            },
            mode,
            planned: false,
            parts: VecDeque::new(),
            pos: known.unwrap_or(0),
            agents: 0,
            asked: 0,
            sent: HashSet::new(),
            early: HashSet::new(),
            live: None,
            opened: Instant::now(),
            since: Instant::now(),
            tally: Tally::default(),
        };
        (stream, head)
    }

    /// How far it is: what it is behind when the line of the next step does
    /// not get through ([`Hub::newer`]).
    pub fn had(&self) -> Had {
        let records = self.parts.iter().filter(|p| p.id().is_some());
        Had {
            pos: self.pos,
            left: records.count(),
        }
    }

    /// Since when the client waited for what is in the last line: from its
    /// record's change on, but not from before it came.
    pub fn since(&self) -> Instant {
        self.since
    }

    fn waited_for(&mut self, record: &Record) {
        self.since = self.since.min(record.since.max(self.opened));
    }

    pub fn step(&mut self, hub: &Hub, ready: Ready) -> Step {
        self.since = Instant::now();
        loop {
            match self.stage {
                Stage::Asks => {
                    let (rev, all) = hub.all();
                    let differs = self.differing(&all);
                    let asks: Vec<Arc<Record>> = all
                        .into_iter()
                        .filter(|r| r.asks() && differs[r.bucket()])
                        .collect();
                    self.parts = asks.iter().map(part).collect();
                    self.asked = rev;
                    self.pos = rev;
                    self.stage = Stage::Tree;
                    // With nothing planned yet these go before the tree.
                }
                Stage::Tree if !self.planned && !self.parts.is_empty() => {
                    if let Some(line) = self.next_parts(hub, false) {
                        return Step::Line(line);
                    }
                }
                Stage::Tree | Stage::Agents => {
                    if let Some(line) = self.new_asks(hub) {
                        return Step::Line(line);
                    }
                    if !self.planned {
                        let tree = self.stage == Stage::Tree;
                        if !(if tree { ready.tree } else { ready.hosts }) {
                            return Step::Wait;
                        }
                        self.plan(hub, tree);
                        self.planned = true;
                    }
                    if !self.parts.is_empty() {
                        match self.next_parts(hub, self.stage == Stage::Tree) {
                            Some(line) => return Step::Line(line),
                            None => continue,
                        }
                    }
                    self.planned = false;
                    self.stage = match self.stage {
                        Stage::Tree => Stage::Agents,
                        _ => Stage::After,
                    };
                }
                Stage::After => return self.after(hub, ready),
            }
        }
    }

    /// The buckets in which this client has something else than `all`.
    fn differing(&self, all: &[Arc<Record>]) -> Vec<bool> {
        let Mode::Reconcile(theirs) = &self.mode else {
            return vec![true; BUCKETS];
        };
        let counted = all.iter().filter(|r| r.counts());
        let ours = sums(counted.map(|r| r.text().0.as_str()));
        theirs
            .iter()
            .zip(ours)
            .map(|(theirs, ours)| *theirs != Some(ours))
            .collect()
    }

    /// The parts of the tree, or of the agents.
    fn plan(&mut self, hub: &Hub, tree: bool) {
        let (rev, all) = hub.all();
        let differs = self.differing(&all);
        let kinds: &[Kind] = if tree {
            self.pos = rev;
            &[Kind::Workspace, Kind::Tab, Kind::Pane]
        } else {
            self.agents = rev;
            &[Kind::Agent]
        };
        let differs = &differs;
        for kind in kinds {
            let of_kind = all.iter().filter(|r| {
                r.kind == *kind && r.counts() && differs[r.bucket()] && !self.sent.contains(&r.rev)
            });
            self.parts.extend(of_kind.map(part));
            if matches!(self.mode, Mode::Reconcile(_)) {
                let ids = (0..BUCKETS).filter(|b| differs[*b]);
                self.parts.extend(ids.map(|b| Part::Ids(*kind, b)));
            }
        }
        if tree {
            let focus = all.iter().filter(|r| r.kind == Kind::Focus);
            self.parts.extend(focus.map(part));
        } else {
            let now = |id: &String| hub.node.lock().get(Kind::Agent, id).map(|r| r.rev);
            let changed = |id: &String| now(id).is_none_or(|rev| !self.sent.contains(&rev));
            let changed: Vec<String> = self.early.iter().filter(|i| changed(i)).cloned().collect();
            let planned: HashSet<&str> = self.parts.iter().filter_map(Part::id).collect();
            let more: Vec<Part> = changed
                .into_iter()
                .filter(|id| !planned.contains(id.as_str()))
                .map(|id| Part::Record(Kind::Agent, id))
                .collect();
            self.parts.extend(more);
        }
    }

    /// The next batch of the parts, each as it is by now; `None` when all
    /// that was left is closed.
    fn next_parts(&mut self, hub: &Hub, tree: bool) -> Option<String> {
        let mut batch = Batch::default();
        let mut lists: HashMap<Kind, Vec<Arc<Record>>> = HashMap::new();
        'full: while !self.parts.is_empty() {
            let next: Vec<Part> = self.parts.iter().take(TAKE).cloned().collect();
            let records: Vec<Option<Arc<Record>>> = {
                let node = hub.node.lock();
                for part in &next {
                    if let Part::Ids(kind, _) = part {
                        lists.entry(*kind).or_insert_with(|| {
                            let all = node.by_rev.values();
                            all.filter(|r| r.kind == *kind).cloned().collect()
                        });
                    }
                }
                next.iter()
                    .map(|part| match part {
                        Part::Record(kind, id) => node.get(*kind, id).cloned(),
                        Part::Ids(..) => None,
                    })
                    .collect()
            };
            for (part, record) in next.iter().zip(records) {
                let fits = match (part, record) {
                    (Part::Record(..), Some(r)) if r.body != Body::Gone => {
                        let fits = batch.add(&r.text().1);
                        if fits {
                            self.since = self.opened;
                            self.tally.went += 1;
                        }
                        if fits && self.stage == Stage::Tree && r.kind == Kind::Agent {
                            self.sent.insert(r.rev);
                            self.early.insert(r.id.clone());
                        }
                        fits
                    }
                    // Sent before, so the client has it: no list of ids has to
                    // name its bucket. (Its removal may be forgotten by now.)
                    (Part::Record(Kind::Agent, id), _) if self.early.contains(id) => {
                        let gone = json!({
                            "rev": self.agents, "kind": Kind::Agent.as_str(), "id": id, "gone": true,
                        });
                        batch.add(&gone.to_string())
                    }
                    // Closed meanwhile: the list of ids, or what comes after,
                    // says so.
                    (Part::Record(..), _) => true,
                    (Part::Ids(kind, bucket), _) => {
                        let ids: Vec<&str> = lists[kind]
                            .iter()
                            .filter(|r| r.counts() && r.bucket() == *bucket)
                            .map(|r| r.id.as_str())
                            .collect();
                        let list = json!({
                            "bucket": format!("{bucket:02x}"), "kind": kind.as_str(), "ids": ids,
                        });
                        batch.add(&list.to_string())
                    }
                };
                if !fits {
                    break 'full;
                }
                self.parts.pop_front();
            }
        }
        let to = if self.stage == Stage::Agents {
            self.agents
        } else {
            self.pos
        };
        (!batch.is_empty()).then(|| batch.line(to, tree && !self.parts.is_empty()))
    }

    /// The requests that opened since the last look: they wait for nothing.
    fn new_asks(&mut self, hub: &Hub) -> Option<String> {
        let new: Vec<Arc<Record>> = {
            let node = hub.node.lock();
            node.asking
                .range(self.asked + 1..)
                .take(TAKE)
                .filter_map(|rev| node.by_rev.get(rev).cloned())
                .collect()
        };
        let mut batch = Batch::default();
        for r in &new {
            if !batch.add(&r.text().1) {
                break;
            }
            self.waited_for(r);
            self.tally.went += 1;
            self.asked = r.rev;
            self.sent.insert(r.rev);
            if self.stage == Stage::Tree || !self.planned {
                self.early.insert(r.id.clone());
            }
        }
        // (Between two parts of the tree it is still not whole.)
        let more = self.stage == Stage::Tree && !self.parts.is_empty();
        (!new.is_empty()).then(|| batch.line(self.asked, more))
    }

    fn after(&mut self, hub: &Hub, ready: Ready) -> Step {
        loop {
            let (next, rev, tree_rev) = {
                let node = hub.node.lock();
                if self.pos < node.floor {
                    self.tally.lost += 1;
                    return Step::Lost;
                }
                let next: Vec<Arc<Record>> = node
                    .by_rev
                    .range(self.pos + 1..)
                    .take(TAKE)
                    .map(|(_, r)| r.clone())
                    .collect();
                (next, node.rev, node.tree_rev)
            };
            if next.is_empty() {
                if !ready.tree || self.live == Some(rev) {
                    return Step::Wait;
                }
                self.pos = rev;
                self.live = Some(rev);
                self.sent = HashSet::new();
                self.early = HashSet::new();
                let live = json!({ "event": "deck.node.live", "data": { "rev": rev } });
                return Step::Line(live.to_string());
            }
            let mut batch = Batch::default();
            for r in &next {
                // (Those are in the agents' part.)
                let had = r.kind == Kind::Agent && r.rev <= self.agents;
                if !had && !batch.add(&r.text().1) {
                    break;
                }
                if !had {
                    self.waited_for(r);
                    self.tally.went += 1;
                }
                // (What is not there any more was changed once more.)
                self.tally.merged += (r.rev - self.pos).saturating_sub(1);
                self.pos = r.rev;
            }
            if !batch.is_empty() {
                return Step::Line(batch.line(self.pos, self.pos < tree_rev));
            }
        }
    }
}

fn part(record: &Arc<Record>) -> Part {
    Part::Record(record.kind, record.id.clone())
}

#[derive(Default)]
struct Batch {
    items: String,
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Says whether it fits; the first one always does.
    fn add(&mut self, item: &str) -> bool {
        // (What stands around the items.)
        const AROUND: usize = 100;
        if !self.is_empty() {
            if self.items.len() + item.len() + AROUND > BATCH_BYTES {
                return false;
            }
            self.items.push(',');
        }
        self.items.push_str(item);
        true
    }

    fn line(&self, to: u64, more: bool) -> String {
        format!(
            r#"{{"event":"deck.node.batch","data":{{"to":{to},"items":[{}]{}}}}}"#,
            self.items,
            if more { r#","more":true"# } else { "" },
        )
    }
}

#[cfg(test)]
mod tests;
