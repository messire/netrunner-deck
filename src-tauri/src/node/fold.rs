//! What the lines of `deck.agent.node` make of what Deck has
//! (docs/adr/0017-node-sync.md, "The node stream"). Pure: the same lines read
//! again from the copy on disk give the same state. The contract, for both
//! sides, is `server/crates/deck-agent/fixtures/node-sync.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{json, Map, Value};

const BUCKETS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Workspace,
    Tab,
    Pane,
    Focus,
    Agent,
}

impl Kind {
    /// `None`: a newer server's kind, which this Deck does not show.
    fn of(item: &Value) -> Option<Kind> {
        Some(match item.get("kind")?.as_str()? {
            "workspace" => Kind::Workspace,
            "tab" => Kind::Tab,
            "pane" => Kind::Pane,
            "focus" => Kind::Focus,
            "agent" => Kind::Agent,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Kind::Workspace => "workspace",
            Kind::Tab => "tab",
            Kind::Pane => "pane",
            Kind::Focus => "focus",
            Kind::Agent => "agent",
        }
    }
}

pub type Key = (Kind, String);

#[derive(Debug, Clone)]
struct Record {
    /// Within the epoch of the connection it came through; 0 for one of before.
    rev: u64,
    h: String,
    set: Arc<Value>,
    /// Its host has not come back after a restart of the server.
    away: bool,
}

/// The tree as it was whole last, by kind and id.
pub type Tree = BTreeMap<Key, Arc<Value>>;

/// What a connection has said so far.
#[derive(Debug, Clone)]
struct Link {
    epoch: String,
    /// Each batch moves the cursor; else only `live` does.
    commits: bool,
    /// A snapshot names everything there is: these came.
    named: Option<BTreeSet<Key>>,
}

/// Why a line cannot be applied to what Deck has: that has to go.
#[derive(Debug, PartialEq, Eq)]
pub struct Unfit(pub &'static str);

#[derive(Debug, Clone, Default)]
pub struct Fold {
    node_id: Option<String>,
    epoch: Option<String>,
    cursor: u64,
    records: BTreeMap<Key, Record>,
    link: Option<Link>,
    live: bool,
    tree: Tree,
    /// The tree's last batch waits for the rest: also over a break.
    half: bool,
    /// Records of the tree that are not in `tree` as they are now.
    unshown: BTreeSet<Key>,
    /// Panes of the agents that are away.
    away: BTreeSet<String>,
    /// What says something else since [`Fold::take_changed`].
    changed: BTreeSet<Key>,
    /// Panes that came while Deck was live, until [`Fold::take_opened`].
    opened: Vec<String>,
}

pub fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// The conversation a pane's record names.
fn session_of(pane: &Value) -> Option<&str> {
    pane.pointer("/agent_session/value").and_then(Value::as_str)
}

fn bucket_of(h: &str) -> Option<usize> {
    usize::from_str_radix(h.get(..2)?, 16).ok()
}

impl Fold {
    /// What `state.json` keeps ([`Fold::save`]).
    pub fn load(saved: &Value) -> Option<Fold> {
        let mut fold = Fold {
            node_id: Some(text(saved, "node_id")?.into()),
            epoch: Some(text(saved, "epoch")?.into()),
            cursor: saved.get("cursor")?.as_u64()?,
            ..Fold::default()
        };
        for item in saved.get("records")?.as_array()? {
            let key = (Kind::of(item)?, text(item, "id")?.to_string());
            let record = Record {
                rev: item.get("rev")?.as_u64()?,
                h: text(item, "h")?.into(),
                set: Arc::new(item.get("set").filter(|s| s.is_object())?.clone()),
                away: item.get("away").and_then(Value::as_bool) == Some(true),
            };
            if record.away {
                fold.away.insert(key.1.clone());
            }
            fold.mark(&key);
            fold.records.insert(key, record);
        }
        fold.show_tree();
        Some(fold)
    }

    /// For `state.json`; only of a state that [`Fold::settled`].
    pub fn save(&self) -> Map<String, Value> {
        let records: Vec<Value> = self
            .records
            .iter()
            .map(|((kind, id), r)| {
                let mut item = json!({
                    "rev": r.rev, "kind": kind.as_str(), "id": id, "h": r.h, "set": *r.set,
                });
                if r.away {
                    item["away"] = json!(true);
                }
                item
            })
            .collect();
        let mut saved = Map::new();
        saved.insert("node_id".into(), json!(self.node_id));
        saved.insert("epoch".into(), json!(self.epoch));
        saved.insert("cursor".into(), json!(self.cursor));
        saved.insert("records".into(), records.into());
        saved
    }

    /// Nothing is half done: the state can be kept without the lines that led to it.
    pub fn settled(&self) -> bool {
        self.live && !self.half
    }

    /// It says enough to go on from: there is a position and a whole tree, and
    /// no connection that has yet to say what is gone.
    pub fn can_be_kept(&self) -> bool {
        self.epoch.is_some() && !self.half && (self.live || self.link.is_none())
    }

    /// The head a connection would have that goes on from here.
    pub fn head(&self) -> Value {
        json!({ "result": { "node_id": self.node_id, "epoch": self.epoch, "mode": "delta" } })
    }

    /// The params of `deck.agent.node`.
    pub fn params(&self) -> Value {
        let mut params = json!({ "protocol": 1 });
        if let Some(epoch) = &self.epoch {
            params["epoch"] = json!(epoch);
            params["cursor"] = json!(self.cursor);
        }
        if !self.records.is_empty() {
            params["digest"] = json!(self.digest());
        }
        params
    }

    /// The hash of each bucket: the XOR of what follows the bucket's digits in
    /// its records' `h`. An agent that is away is not counted: the server has
    /// no such record, and sends it when it has.
    fn digest(&self) -> Vec<String> {
        let mut sums = [0u64; BUCKETS];
        for ((kind, _), record) in &self.records {
            if *kind == Kind::Focus || record.away {
                continue;
            }
            let rest = record.h.get(2..).map(|r| u64::from_str_radix(r, 16));
            if let (Some(bucket), Some(Ok(rest))) = (bucket_of(&record.h), rest) {
                sums[bucket] ^= rest;
            }
        }
        sums.iter().map(|s| format!("{s:014x}")).collect()
    }

    /// The connection is over: nothing is live until the next one says so.
    pub fn unlink(&mut self) {
        self.link = None;
        self.live = false;
    }

    /// One line of the stream. What is not known is passed over.
    pub fn line(&mut self, line: &Value) -> Result<(), Unfit> {
        if let Some(head) = line.get("result") {
            return self.start(head);
        }
        let data = &line["data"];
        match text(line, "event") {
            Some("deck.node.batch") => self.batch(data),
            Some("deck.node.live") => self.arrived(data),
            _ => {}
        }
        Ok(())
    }

    fn start(&mut self, head: &Value) -> Result<(), Unfit> {
        let (Some(node_id), Some(epoch)) = (text(head, "node_id"), text(head, "epoch")) else {
            return Err(Unfit("the head names no node"));
        };
        if self.node_id.as_deref().is_some_and(|id| id != node_id) {
            return Err(Unfit("another node answers at this address"));
        }
        let mode = text(head, "mode");
        let delta = mode == Some("delta");
        if delta && self.epoch.as_deref() != Some(epoch) {
            return Err(Unfit("a delta of an epoch that is not known"));
        }
        if !delta {
            // Their revs are of another count, or too old to compare.
            self.records.values_mut().for_each(|r| r.rev = 0);
        }
        self.node_id = Some(node_id.into());
        self.live = false;
        self.link = Some(Link {
            epoch: epoch.into(),
            commits: delta,
            named: (!delta && mode != Some("reconcile")).then(BTreeSet::new),
        });
        Ok(())
    }

    fn batch(&mut self, data: &Value) {
        if self.link.is_none() {
            return;
        }
        let mut of_tree = false;
        for item in data["items"].as_array().into_iter().flatten() {
            let Some(kind) = Kind::of(item) else {
                continue;
            };
            of_tree |= kind != Kind::Agent;
            if let Some(ids) = item.get("ids").and_then(Value::as_array) {
                self.only(kind, item, ids);
            } else {
                self.item(kind, item);
            }
        }
        self.forget_away();
        // Other batches come between its parts, and first after a break: they
        // do not end it.
        if of_tree {
            self.half = data.get("more").and_then(Value::as_bool) == Some(true);
            if !self.half {
                self.show_tree();
            }
        }
        let to = data.get("to").and_then(Value::as_u64);
        if self.link.as_ref().is_some_and(|l| l.commits) {
            self.cursor = self.cursor.max(to.unwrap_or(0));
        }
    }

    fn item(&mut self, kind: Kind, item: &Value) {
        let (Some(id), Some(rev)) = (text(item, "id"), item.get("rev").and_then(Value::as_u64))
        else {
            return;
        };
        let key = (kind, id.to_string());
        if self.records.get(&key).is_some_and(|r| rev <= r.rev) {
            return;
        }
        if item.get("gone").and_then(Value::as_bool) == Some(true) {
            self.remove(&key);
            return;
        }
        let (Some(h), Some(set)) = (text(item, "h"), item.get("set").filter(|s| s.is_object()))
        else {
            return;
        };
        if let Some(named) = self.link.as_mut().and_then(|l| l.named.as_mut()) {
            named.insert(key.clone());
        }
        let record = Record {
            rev,
            h: h.into(),
            set: Arc::new(set.clone()),
            away: false,
        };
        if kind == Kind::Agent {
            self.away.remove(&key.1);
        }
        self.mark(&key);
        self.records.insert(key, record);
    }

    fn mark(&mut self, key: &Key) {
        if key.0 == Kind::Agent {
            self.changed.insert(key.clone());
        } else {
            self.unshown.insert(key.clone());
        }
    }

    fn remove(&mut self, key: &Key) {
        if key.0 == Kind::Agent {
            self.away.remove(&key.1);
        }
        if self.records.remove(key).is_some() {
            self.mark(key);
        }
    }

    /// The full list of a bucket's ids: what it does not name is gone.
    fn only(&mut self, kind: Kind, item: &Value, ids: &[Value]) {
        let Some(bucket) = text(item, "bucket").and_then(bucket_of) else {
            return;
        };
        let named: BTreeSet<&str> = ids.iter().filter_map(Value::as_str).collect();
        let missing: Vec<Key> = self
            .records
            .iter()
            .filter(|((k, id), r)| {
                *k == kind && bucket_of(&r.h) == Some(bucket) && !named.contains(id.as_str())
            })
            .map(|(key, _)| key.clone())
            .collect();
        self.missing(missing);
    }

    /// The server has no such records. An agent whose pane is there only
    /// waits for its host: [`Fold::forget_away`] says when it does not.
    fn missing(&mut self, keys: Vec<Key>) {
        for key in keys {
            if key.0 != Kind::Agent {
                self.remove(&key);
            } else if let Some(record) = self.records.get_mut(&key) {
                record.away = true;
                self.away.insert(key.1.clone());
                self.mark(&key);
            }
        }
    }

    /// Nobody will come back into a pane that is closed or has another session.
    fn forget_away(&mut self) {
        let over = self.away.iter().filter(|id| {
            let of = |kind| self.records.get(&(kind, id.to_string()));
            let (Some(agent), Some(pane)) = (of(Kind::Agent), of(Kind::Pane)) else {
                return true;
            };
            session_of(&pane.set).is_some_and(|now| text(&agent.set, "session") != Some(now))
        });
        let over: Vec<Key> = over.map(|id| (Kind::Agent, id.clone())).collect();
        for key in over {
            self.remove(&key);
        }
    }

    fn arrived(&mut self, data: &Value) {
        let (Some(rev), Some(link)) = (data.get("rev").and_then(Value::as_u64), &mut self.link)
        else {
            return;
        };
        let named = link.named.take();
        let first = !std::mem::replace(&mut link.commits, true);
        self.cursor = if first { rev } else { self.cursor.max(rev) };
        self.epoch = Some(link.epoch.clone());
        if let Some(named) = named {
            let of_before = self.records.keys().filter(|k| !named.contains(k));
            let of_before = of_before.cloned().collect();
            self.missing(of_before);
            self.forget_away();
        }
        self.half = false;
        self.show_tree();
        self.live = true;
    }

    fn show_tree(&mut self) {
        for key in std::mem::take(&mut self.unshown) {
            let set = self.records.get(&key).map(|r| r.set.clone());
            let was = match set {
                Some(set) => self.tree.insert(key.clone(), set),
                None => self.tree.remove(&key),
            };
            if self.live && key.0 == Kind::Pane && was.is_none() && self.tree.contains_key(&key) {
                self.opened.push(key.1.clone());
            }
            self.changed.insert(key);
        }
    }

    // ---- what it says ---------------------------------------------------------

    pub fn live(&self) -> bool {
        self.live
    }

    pub fn node_id(&self) -> Option<&str> {
        self.node_id.as_deref()
    }

    /// The server process this connection talks to.
    pub fn link_epoch(&self) -> Option<&str> {
        self.link.as_ref().map(|l| l.epoch.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// Records that say something else than at the last call, are new or gone.
    /// Those of the tree once it is whole.
    pub fn take_changed(&mut self) -> BTreeSet<Key> {
        std::mem::take(&mut self.changed)
    }

    /// Panes that were opened while Deck looked on, once.
    pub fn take_opened(&mut self) -> Vec<String> {
        std::mem::take(&mut self.opened)
    }

    pub fn agents(&self) -> impl Iterator<Item = Agent<'_>> + Clone {
        self.records
            .iter()
            .filter(|((kind, _), _)| *kind == Kind::Agent)
            .map(|((_, id), r)| Agent::new(id, r))
    }

    pub fn agent<'a>(&'a self, pane: &'a str) -> Option<Agent<'a>> {
        let record = self.records.get(&(Kind::Agent, pane.to_string()))?;
        Some(Agent::new(pane, record))
    }

    /// The directories some record names.
    pub fn directories(&self) -> BTreeSet<String> {
        self.agents()
            .flat_map(|a| {
                let hash = |k: &str| a.set.pointer(&format!("/dirs/{k}"))?.as_str();
                [hash("commands"), hash("models")]
            })
            .flatten()
            .map(str::to_string)
            .collect()
    }
}

/// An agent's record.
#[derive(Clone, Copy)]
pub struct Agent<'a> {
    pub pane: &'a str,
    pub rev: u64,
    pub away: bool,
    pub set: &'a Arc<Value>,
}

impl<'a> Agent<'a> {
    fn new(pane: &'a str, record: &'a Record) -> Self {
        Agent {
            pane,
            rev: record.rev,
            away: record.away,
            set: &record.set,
        }
    }

    pub fn session(&self) -> Option<&'a str> {
        text(self.set, "session")
    }

    pub fn asks(&self) -> impl Iterator<Item = (&'a str, &'a Value)> {
        let asks = self.set.get("asks").and_then(Value::as_array);
        asks.into_iter()
            .flatten()
            .filter_map(|ask| Some((text(ask, "request_id")?, ask)))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::copy::Copy;
    use super::*;

    pub fn contract() -> Value {
        serde_json::from_str(include_str!(
            "../../../server/crates/deck-agent/fixtures/node-sync.json"
        ))
        .unwrap()
    }

    pub fn copy_of(case: &Value) -> Fold {
        match &case["copy"] {
            Value::Null => Fold::default(),
            copy => Fold::load(&json!({
                "node_id": "node-a", "epoch": copy["epoch"], "cursor": copy["cursor"],
                "records": copy["items"],
            }))
            .unwrap(),
        }
    }

    pub fn case(name: &str) -> Value {
        let cases = contract()["client"].as_array().unwrap().clone();
        cases
            .into_iter()
            .find(|c| c["name"].as_str().unwrap().contains(name))
            .unwrap()
    }

    pub fn lines(case: &Value) -> Vec<Value> {
        case["lines"].as_array().unwrap().clone()
    }

    fn asks_of(agent: &Agent) -> Vec<String> {
        agent.asks().map(|(id, _)| id.to_string()).collect()
    }

    fn answerable(fold: &Fold) -> Vec<String> {
        fold.agents()
            .filter(|a| fold.live() && !a.away)
            .flat_map(|a| a.asks().collect::<Vec<_>>())
            .filter(|(_, ask)| ask.get("input").is_some())
            .map(|(id, _)| id.to_string())
            .collect()
    }

    fn panes(fold: &Fold) -> Vec<String> {
        let panes = fold.tree().keys().filter(|k| k.0 == Kind::Pane);
        panes.map(|(_, id)| id.clone()).collect()
    }

    pub fn check(name: &str, fold: &Fold, expect: &Value) {
        assert_eq!(json!(fold.epoch), expect["epoch"], "{name}");
        assert_eq!(json!(fold.cursor), expect["cursor"], "{name}");
        assert_eq!(json!(fold.live()), expect["live"], "{name}");
        assert_eq!(json!(panes(fold)), expect["panes"], "{name}");
        assert_eq!(json!(answerable(fold)), expect["answerable"], "{name}");
        let away: Vec<&str> = fold.agents().filter(|a| a.away).map(|a| a.pane).collect();
        assert_eq!(json!(away), expect["away"], "{name}");
        let wanted = expect["agents"].as_object().unwrap();
        assert_eq!(fold.agents().count(), wanted.len(), "{name}");
        for (pane, want) in wanted {
            let agent = fold.agent(pane).expect(name);
            for (field, want) in want.as_object().unwrap() {
                let has = match field.as_str() {
                    "asks" => json!(asks_of(&agent)),
                    "last_reply" => agent.set["last_reply"]["id"].clone(),
                    _ => agent.set[field].clone(),
                };
                assert_eq!(&has, want, "{name}: {pane} {field}");
            }
        }
    }

    #[test]
    fn the_contract() {
        for case in contract()["client"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let mut fold = copy_of(case);
            for line in lines(case) {
                fold.line(&line).unwrap();
            }
            check(name, &fold, &case["expect"]);
        }
    }

    #[test]
    fn the_digest_is_the_xor_of_the_servers_hashes() {
        let digest = &contract()["digest"];
        let records: Vec<Value> = digest["h"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(
                |(n, h)| json!({ "rev": 1, "kind": "tab", "id": n.to_string(), "h": h, "set": {} }),
            )
            .collect();
        let fold = Fold::load(&json!({
            "node_id": "n", "epoch": "e", "cursor": 1, "records": records,
        }))
        .unwrap();
        let sums = fold.digest();
        assert_eq!(json!(sums.len()), digest["length"]);
        for (n, sum) in sums.iter().enumerate() {
            let want = &digest["buckets"][format!("{n:02x}")];
            assert_eq!(sum, want.as_str().unwrap_or("00000000000000"));
        }
    }

    #[test]
    fn what_is_away_is_not_in_the_digest_and_goes_with_its_pane() {
        let case = case("whose host has not come back");
        let mut fold = copy_of(&case);
        let with_it = fold.digest();
        for line in lines(&case) {
            fold.line(&line).unwrap();
        }
        let zero = "0".repeat(14);
        assert_ne!(with_it[0x11], zero);
        assert_eq!(fold.digest()[0x11], zero);

        let mut other = fold.clone();
        let batch = |item: Value| json!({ "event": "deck.node.batch", "data": { "to": 9, "items": [item] } });
        fold.line(&batch(
            json!({ "rev": 9, "kind": "pane", "id": "w1:p1", "gone": true }),
        ))
        .unwrap();
        assert!(fold.agent("w1:p1").is_none());
        let set =
            json!({ "tab_id": "w1:t1", "agent_session": { "kind": "id", "value": "another" } });
        other
            .line(&batch(
                json!({ "rev": 9, "kind": "pane", "id": "w1:p1", "h": "1000000000000005", "set": set }),
            ))
            .unwrap();
        assert!(other.agent("w1:p1").is_none());
    }

    /// The change of the tree is seen at once, with a request between its parts.
    #[test]
    fn half_a_tree_is_not_shown() {
        let case = case("nothing changed since");
        let mut fold = copy_of(&case);
        fold.line(&lines(&case)[0]).unwrap();
        let pane = |rev: u64, id: &str| {
            json!({ "rev": rev, "kind": "pane", "id": id, "h": "3000000000000001",
                    "set": { "tab_id": "w1:t1", "workspace_id": "w1", "pos": 2 } })
        };
        let batch = |to: u64, items: Value, more: bool| json!({ "event": "deck.node.batch", "data": { "to": to, "items": items, "more": more } });
        fold.line(&batch(8, json!([pane(8, "w1:p3")]), true))
            .unwrap();
        assert_eq!(panes(&fold).len(), 2);
        let agent = json!({ "rev": 9, "kind": "agent", "id": "w1:p2", "h": "2200000000000007", "set": { "session": "s" } });
        fold.line(&batch(9, json!([agent]), true)).unwrap();
        assert_eq!(panes(&fold).len(), 2);
        assert!(!fold.settled());
        fold.line(&batch(10, json!([pane(10, "w1:p4")]), false))
            .unwrap();
        assert_eq!(panes(&fold).len(), 4);
        assert_eq!(fold.take_opened(), Vec::<String>::new(), "not live yet");
        fold.line(&json!({ "event": "deck.node.live", "data": { "rev": 10 } }))
            .unwrap();
        fold.line(&batch(11, json!([pane(11, "w1:p5")]), false))
            .unwrap();
        assert_eq!(fold.take_opened(), ["w1:p5"]);
    }

    /// The rest of the tree is still to come, whatever the next connection
    /// says first; and so it is after a restart, from the log.
    #[test]
    fn a_break_in_the_middle_of_the_tree_does_not_make_it_whole() {
        let temp = super::super::copy::tests::Temp::new("mid-tree");
        let at = "dev@box.example.com:/run/a.sock";
        let case = case("nothing changed since");
        let (mut copy, kept) = Copy::open(&temp.0, at).unwrap();
        copy.compact(&copy_of(&case), &kept.dirs).unwrap();
        let pane = |rev: u64, id: &str| {
            json!({ "rev": rev, "kind": "pane", "id": id, "h": "3000000000000001",
                    "set": { "tab_id": "w1:t1", "workspace_id": "w1", "pos": rev } })
        };
        let ask = json!({ "rev": 9, "kind": "agent", "id": "w1:p2", "h": "2200000000000007",
                          "set": { "session": "s", "asks": [{ "request_id": "r" }] } });
        let batch = |to: u64, item: Value, more: bool| json!({ "event": "deck.node.batch", "data": { "to": to, "items": [item], "more": more } });
        let mut fold = copy_of(&case);
        for line in [lines(&case)[0].clone(), batch(8, pane(8, "w1:p3"), true)] {
            copy.line(&line).unwrap();
            fold.line(&line).unwrap();
        }
        drop(copy);
        let restarted = Copy::open(&temp.0, at).unwrap().1.fold;
        fold.unlink();
        for mut fold in [fold, restarted] {
            assert_eq!(fold.params()["cursor"], 8);
            assert_eq!(panes(&fold).len(), 2);
            assert!(!fold.can_be_kept());
            fold.line(&lines(&case)[0]).unwrap();
            fold.line(&batch(9, ask.clone(), false)).unwrap();
            assert_eq!(panes(&fold).len(), 2);
            assert!(fold.agent("w1:p2").unwrap().asks().next().is_some());
            let mut ends = fold.clone();
            fold.line(&batch(10, pane(10, "w1:p4"), false)).unwrap();
            assert_eq!(panes(&fold).len(), 4);
            ends.line(&json!({ "event": "deck.node.live", "data": { "rev": 9 } }))
                .unwrap();
            assert_eq!(panes(&ends).len(), 3);
        }
    }

    #[test]
    fn a_snapshot_replaces_everything() {
        let first = case("a first snapshot");
        let mut fold = copy_of(&case("a closed pane is gone"));
        let mut lines = lines(&first);
        // Only the first pane and its agent are left.
        lines.remove(3);
        lines[2]["data"]["items"].as_array_mut().unwrap().remove(3);
        for line in &lines {
            fold.line(line).unwrap();
        }
        assert_eq!(panes(&fold), ["w1:p1"]);
        assert!(fold.agent("w1:p2").is_none());
    }

    #[test]
    fn another_node_does_not_fit() {
        let mut fold = copy_of(&case("nothing changed since"));
        let head = |node: &str, epoch: &str| json!({ "result": { "node_id": node, "epoch": epoch, "mode": "delta" } });
        assert!(fold.line(&head("node-b", "e1")).is_err());
        assert!(fold.line(&head("node-a", "e9")).is_err());
        assert!(fold.line(&head("node-a", "e1")).is_ok());
    }
}
