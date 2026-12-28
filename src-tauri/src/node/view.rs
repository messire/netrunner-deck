//! A node as the webview has it: made of the records, one by one as they
//! change, and told as what differs from the last time. A change costs what
//! it changes and not the number of agents. Pure.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Map, Value};

use super::fold::{text, Key, Kind};
use super::told::News;

/// How far what Deck shows of a node can be trusted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// From Deck's copy; the server was not reached yet.
    #[default]
    Stale,
    /// Connected, not yet up to date.
    Syncing,
    Live,
    /// A deck-server without the node stream (`older.rs`).
    Older,
    /// Not a deck-server: nothing is known here, its tree is polled.
    None,
    Offline,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    pub state: Stage,
    /// Why it is offline.
    pub error: Option<String>,
    /// When what is shown was true (unix ms); `None` while live.
    pub as_of_ms: Option<u64>,
    /// The server process. Panes are only new within one.
    pub epoch: Option<String>,
    /// What an older server does not tell.
    pub missing: &'static [&'static str],
}

/// One agent's record with what Deck knows about its requests.
#[derive(Clone)]
pub struct AgentShot {
    pub away: bool,
    pub set: Arc<Value>,
    /// Inputs that were asked for.
    pub inputs: HashMap<String, Arc<Value>>,
    /// Answered here; the record does not say so yet.
    pub answered: HashSet<String>,
}

/// What a view changes by: taken under the node's lock, looked at without it.
#[derive(Default)]
pub struct Shot {
    pub status: Status,
    /// `tree` and `agents` name all there is, and not only what changed.
    pub all: bool,
    /// There is a tree to show.
    pub has_tree: bool,
    /// `None`: gone.
    pub tree: Vec<(Key, Option<Arc<Value>>)>,
    pub agents: Vec<(String, Option<AgentShot>)>,
    /// All of them, when some are new or told.
    pub news: Option<Vec<News>>,
}

type Items = BTreeMap<String, Value>;

#[derive(Default)]
struct Shown {
    workspaces: Items,
    tabs: Items,
    panes: Items,
    focus: Arc<Value>,
}

#[derive(Default)]
pub struct View {
    status: Status,
    tree: Option<Shown>,
    agents: Items,
    roles: Items,
    news: Vec<News>,
}

/// Tabs and panes with another name for a conversation (`archive.rs`).
pub type Names = (Vec<Value>, Vec<Value>);

/// `set` as `workspace.list` and the others say it: with its id, and whether
/// it is the focused one.
fn listed(set: &Value, id_key: &str, id: &str, focused: bool) -> Value {
    let mut item = set.clone();
    if let Some(fields) = item.as_object_mut() {
        fields.insert(id_key.into(), json!(id));
        fields.insert("focused".into(), json!(focused));
    }
    item
}

/// What `agent.list` has, of a pane that runs one.
fn agent_of(pane: &Value) -> Option<Value> {
    if pane["agent"].is_null() && pane["name"].is_null() {
        return None;
    }
    let keys = [
        "name",
        "agent",
        "title",
        "display_agent",
        "agent_status",
        "tokens",
        "agent_session",
        "workspace_id",
        "tab_id",
        "pane_id",
        "focused",
        "cwd",
    ];
    let picked = keys
        .iter()
        .filter_map(|k| Some((k.to_string(), pane.get(*k)?.clone())));
    Some(Value::Object(picked.collect()))
}

const TREE: [(Kind, &str, &str); 3] = [
    (Kind::Workspace, "workspaces", "workspace_id"),
    (Kind::Tab, "tabs", "tab_id"),
    (Kind::Pane, "panes", "pane_id"),
];

/// By what an item is sorted: a workspace's number, a tab's or a pane's
/// parent and place in it.
fn place(kind: Kind, item: &Value) -> (Option<&str>, u64) {
    let number = |key: &str| item.get(key).and_then(Value::as_u64).unwrap_or(0);
    match kind {
        Kind::Tab => (text(item, "workspace_id"), number("pos")),
        Kind::Pane => (text(item, "tab_id"), number("pos")),
        _ => (None, number("number")),
    }
}

impl Shown {
    fn items(&mut self, kind: Kind) -> &mut Items {
        match kind {
            Kind::Workspace => &mut self.workspaces,
            Kind::Tab => &mut self.tabs,
            _ => &mut self.panes,
        }
    }

    /// The one of `kind` that is focused.
    fn focused(focus: &Value, kind: Kind) -> &str {
        let tab = text(focus, "tab").unwrap_or("");
        match kind {
            Kind::Workspace => text(focus, "workspace").unwrap_or(""),
            Kind::Tab => tab,
            _ => focus["panes"][tab].as_str().unwrap_or(""),
        }
    }

    /// Applies what changed; returns the patch for the webview, if there is one.
    fn change(&mut self, shot: &Shot) -> (Map<String, Value>, Names) {
        let old_focus = self.focus.clone();
        for (_, set) in shot.tree.iter().filter(|(k, _)| k.0 == Kind::Focus) {
            self.focus = set.clone().unwrap_or_default();
        }
        let focus = self.focus.clone();
        let mut patch = Map::new();
        let mut removed = Map::new();
        let mut placed = false;
        let mut named_tabs: BTreeSet<String> = BTreeSet::new();
        let mut named_panes: BTreeSet<String> = BTreeSet::new();
        for (kind, list, id_key) in TREE {
            let now = Self::focused(&focus, kind);
            let items = self.items(kind);
            // What was there before, of all that is touched.
            let mut before: BTreeMap<String, Option<Value>> = BTreeMap::new();
            if shot.all {
                let there: HashSet<&str> = shot.tree.iter().map(|(k, _)| k.1.as_str()).collect();
                let gone = items.keys().filter(|id| !there.contains(id.as_str()));
                for id in gone.cloned().collect::<Vec<_>>() {
                    let item = items.remove(&id);
                    before.insert(id, item);
                }
            }
            for (key, set) in shot.tree.iter().filter(|(k, _)| k.0 == kind) {
                let id = &key.1;
                let was = match set {
                    Some(set) => items.insert(id.clone(), listed(set, id_key, id, id == now)),
                    None => items.remove(id),
                };
                before.insert(id.clone(), was);
            }
            for id in [Self::focused(&old_focus, kind), now] {
                if let Some(item) = items.get_mut(id) {
                    before
                        .entry(id.into())
                        .or_insert_with(|| Some(item.clone()));
                    item["focused"] = json!(id == now);
                }
            }
            before.retain(|id, was| was.as_ref() != items.get(id));

            let items = &*items;
            let ids = |there: bool| {
                let ids = before
                    .keys()
                    .filter(move |id| items.contains_key(*id) == there);
                ids.collect::<Vec<_>>()
            };
            let changed: Vec<&Value> = ids(true).into_iter().map(|id| &items[id]).collect();
            if !changed.is_empty() {
                patch.insert(list.into(), json!(changed));
            }
            // (One that came and went between two looks was never shown.)
            let gone = ids(false);
            if !gone.is_empty() {
                removed.insert(list.into(), json!(gone));
            }
            for (id, was) in &before {
                let Some(item) = items.get(id) else {
                    continue;
                };
                let differs = |key: &str| was.as_ref().is_none_or(|w| w[key] != item[key]);
                placed |= was
                    .as_ref()
                    .is_none_or(|w| place(kind, w) != place(kind, item));
                if kind == Kind::Tab && was.is_some() && differs("label") {
                    named_tabs.insert(id.clone());
                }
                if kind == Kind::Pane
                    && ["agent_session", "tab_id", "label"]
                        .into_iter()
                        .any(differs)
                {
                    named_panes.insert(id.clone());
                }
            }
            if kind == Kind::Pane {
                let (mut agents, mut without) = (Vec::new(), Vec::new());
                for (id, was) in &before {
                    let was = was.as_ref().and_then(agent_of);
                    match items.get(id).and_then(agent_of) {
                        now if now == was => {}
                        Some(now) => agents.push(now),
                        None => without.push(id),
                    }
                }
                if !agents.is_empty() {
                    patch.insert("agents".into(), agents.into());
                }
                if !without.is_empty() {
                    removed.insert("agents".into(), json!(without));
                }
            }
        }
        if !removed.is_empty() {
            patch.insert("removed".into(), removed.into());
        }
        if placed {
            patch.insert("placed".into(), json!(true));
        }
        (patch, self.names(&named_tabs, named_panes))
    }

    fn names(&self, tabs: &BTreeSet<String>, mut panes: BTreeSet<String>) -> Names {
        if !tabs.is_empty() {
            let in_them = self.panes.iter().filter(|(_, pane)| {
                let tab = text(pane, "tab_id");
                tab.is_some_and(|tab| tabs.contains(tab))
            });
            panes.extend(in_them.map(|(id, _)| id.clone()));
        }
        let panes: Vec<Value> = panes.iter().map(|id| self.panes[id].clone()).collect();
        let tabs: BTreeSet<&str> = panes.iter().filter_map(|p| text(p, "tab_id")).collect();
        let tabs = tabs.iter().filter_map(|id| self.tabs.get(*id).cloned());
        (tabs.collect(), panes)
    }

    /// In the order of the server's own lists.
    fn whole(&self, roles: &Items) -> Value {
        let sorted = |kind, items: &'_ Items, parents: &HashMap<&str, usize>| {
            let mut ids: Vec<(usize, u64, &str)> = Vec::new();
            for (id, item) in items {
                let (parent, at) = place(kind, item);
                let parent = parent.and_then(|p| parents.get(p)).copied();
                let parent = parent.unwrap_or(if kind == Kind::Workspace {
                    0
                } else {
                    usize::MAX
                });
                ids.push((parent, at, id));
            }
            ids.sort();
            ids.into_iter()
                .map(|(_, _, id)| id.to_string())
                .collect::<Vec<_>>()
        };
        fn places(ids: &[String]) -> HashMap<&str, usize> {
            ids.iter()
                .enumerate()
                .map(|(n, id)| (id.as_str(), n))
                .collect()
        }
        let workspaces = sorted(Kind::Workspace, &self.workspaces, &HashMap::new());
        let tabs = sorted(Kind::Tab, &self.tabs, &places(&workspaces));
        let panes = sorted(Kind::Pane, &self.panes, &places(&tabs));
        let all = |ids: &[String], items: &Items| -> Vec<Value> {
            ids.iter().map(|id| items[id].clone()).collect()
        };
        let panes = all(&panes, &self.panes);
        json!({
            "workspaces": all(&workspaces, &self.workspaces),
            "tabs": all(&tabs, &self.tabs),
            "agents": panes.iter().filter_map(agent_of).collect::<Vec<_>>(),
            "panes": panes,
            "roles": roles.values().collect::<Vec<_>>(),
            "orchestra": true,
        })
    }
}

fn role_of(pane: &str, set: &Value) -> Value {
    json!({
        "pane_id": pane,
        "main": set["main"] == true,
        "started_by": set["started_by"],
        "failed": set["failed"] == true,
    })
}

/// The record, with its requests as they can be answered now.
fn agent(pane: &str, shot: &AgentShot, current: bool) -> Value {
    let mut set = (*shot.set).clone();
    let live = current && !shot.away;
    let mut asks: Vec<Value> = Vec::new();
    for ask in shot.set["asks"].as_array().into_iter().flatten() {
        let Some(id) = text(ask, "request_id").filter(|id| !shot.answered.contains(*id)) else {
            continue;
        };
        let whole = shot.inputs.get(id).filter(|_| ask.get("input").is_none());
        let mut ask = whole.map_or_else(|| ask.clone(), |whole| (**whole).clone());
        ask["answerable"] = json!(live && ask.get("input").is_some());
        asks.push(ask);
    }
    if asks.is_empty() && set["status"] == "blocked" {
        // The answer is on its way: it goes on.
        set["status"] = json!("working");
    }
    set["asks"] = asks.into();
    set["pane_id"] = json!(pane);
    set["away"] = json!(shot.away);
    set
}

/// Puts `now` in the place of what `items` has; says whether it is another.
fn put(items: &mut Items, id: &str, now: Option<Value>) -> bool {
    if items.get(id) == now.as_ref() {
        return false;
    }
    match now {
        Some(now) => items.insert(id.into(), now),
        None => items.remove(id),
    };
    true
}

impl View {
    /// Applies what changed. Returns what the webview has to change (`None`:
    /// nothing), and the names that are new.
    pub fn change(&mut self, mut shot: Shot) -> (Option<Value>, Names) {
        let current = matches!(shot.status.state, Stage::Live | Stage::Older);
        let mut differs = self.status != shot.status;
        self.status = shot.status.clone();
        let mut change = json!({ "status": self.status });

        if shot.all {
            let there: HashSet<&str> = shot.agents.iter().map(|(p, _)| p.as_str()).collect();
            let gone = self.agents.keys().filter(|p| !there.contains(p.as_str()));
            let gone: Vec<_> = gone.map(|p| (p.clone(), None)).collect();
            shot.agents.extend(gone);
        }
        let (mut agents, mut roles, mut no_role) = (Map::new(), Vec::new(), Vec::new());
        for (pane, now) in &shot.agents {
            let role = now.as_ref().map(|a| role_of(pane, &a.set));
            if put(&mut self.roles, pane, role) {
                match self.roles.get(pane) {
                    Some(role) => roles.push(role.clone()),
                    None => no_role.push(pane),
                }
            }
            let now = now.as_ref().map(|a| agent(pane, a, current));
            if put(&mut self.agents, pane, now) {
                let now = self.agents.get(pane).cloned();
                agents.insert(pane.clone(), now.unwrap_or_default());
            }
        }
        if !agents.is_empty() {
            change["agents"] = agents.into();
            differs = true;
        }

        let mut names = Names::default();
        if !shot.has_tree {
            if self.tree.take().is_some() {
                change["tree"] = Value::Null;
                differs = true;
            }
        } else if let Some(tree) = &mut self.tree {
            let (mut patch, new) = tree.change(&shot);
            names = new;
            if !roles.is_empty() {
                patch.insert("roles".into(), roles.into());
            }
            if !no_role.is_empty() {
                let removed = patch.entry("removed").or_insert_with(|| json!({}));
                removed["roles"] = json!(no_role);
            }
            if !patch.is_empty() {
                change["patch"] = patch.into();
                differs = true;
            }
        } else {
            let mut tree = Shown::default();
            names = tree.change(&shot).1;
            change["tree"] = tree.whole(&self.roles);
            self.tree = Some(tree);
            differs = true;
        }

        if let Some(news) = shot.news.filter(|news| *news != self.news) {
            change["news"] = json!(news);
            self.news = news;
            differs = true;
        }
        (differs.then_some(change), names)
    }

    pub fn whole(&self) -> Value {
        json!({
            "status": self.status,
            "tree": self.tree.as_ref().map(|t| t.whole(&self.roles)),
            "agents": self.agents,
            "news": self.news,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::fold::tests::{case, copy_of, lines};
    use super::super::fold::Fold;
    use super::super::told::Known;
    use super::super::State;
    use super::*;

    /// The state after a case of the contract, as the connection leaves it.
    fn after(name: &str) -> State {
        let case = case(name);
        let mut state = State {
            fold: copy_of(&case),
            ..State::default()
        };
        for line in lines(&case) {
            state.fold.line(&line).unwrap();
        }
        state
    }

    fn whole(state: &mut State) -> Value {
        let mut view = View::default();
        view.change(state.changes(true));
        view.whole()
    }

    fn batch(fold: &mut Fold, to: u64, items: Value) {
        let data = json!({ "to": to, "items": items });
        fold.line(&json!({ "event": "deck.node.batch", "data": data }))
            .unwrap();
    }

    fn pane(rev: u64, id: &str, pos: u64) -> Value {
        json!({ "rev": rev, "kind": "pane", "id": id, "h": "3000000000000001",
                "set": { "workspace_id": "w1", "tab_id": "w1:t1", "pos": pos } })
    }

    #[test]
    fn the_tree_is_the_one_the_lists_gave() {
        let whole = whole(&mut after("a first snapshot"));
        let tree = &whole["tree"];
        assert_eq!(tree["workspaces"][0]["workspace_id"], "w1");
        assert_eq!(tree["workspaces"][0]["focused"], true);
        assert_eq!(tree["tabs"][0]["focused"], true);
        let panes = tree["panes"].as_array().unwrap();
        assert_eq!(panes[0]["pane_id"], "w1:p1");
        assert_eq!(
            (&panes[0]["focused"], &panes[1]["focused"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(tree["agents"][1]["pane_id"], "w1:p2");
        let role =
            json!({ "pane_id": "w1:p1", "main": false, "started_by": null, "failed": false });
        assert_eq!(tree["roles"][0], role);
        assert_eq!(whole["agents"]["w1:p1"]["asks"][0]["answerable"], true);
    }

    #[test]
    fn places_come_from_pos_and_not_from_the_ids() {
        let mut state = after("nothing changed since");
        let items = json!([
            pane(8, "w1:p10", 0),
            pane(9, "w1:p1", 1),
            pane(10, "w1:p2", 2)
        ]);
        batch(&mut state.fold, 10, items);
        let whole = whole(&mut state);
        let panes = whole["tree"]["panes"].as_array().unwrap();
        let ids: Vec<&Value> = panes.iter().map(|p| &p["pane_id"]).collect();
        assert_eq!(ids, ["w1:p10", "w1:p1", "w1:p2"]);
    }

    #[test]
    fn only_what_differs_is_told() {
        let mut state = after("nothing changed since");
        let mut view = View::default();
        let mut change = |state: &mut State| view.change(state.changes(false)).0;
        assert!(change(&mut state).unwrap()["tree"].is_object());
        assert!(change(&mut state).is_none());

        let set = json!({ "workspace_id": "w1", "tab_id": "w1:t1", "pos": 1, "agent": "claude", "agent_status": "working" });
        let busy =
            json!({ "rev": 8, "kind": "pane", "id": "w1:p2", "h": "2000000000000009", "set": set });
        batch(&mut state.fold, 8, json!([busy]));
        let told = change(&mut state).unwrap();
        assert!(told.get("tree").is_none() && told.get("agents").is_none());
        let patch = told["patch"].as_object().unwrap();
        assert_eq!(patch.keys().collect::<Vec<_>>(), ["agents", "panes"]);
        assert_eq!(patch["panes"].as_array().unwrap().len(), 1);
        assert_eq!(patch["agents"][0]["agent_status"], "working");

        let gone =
            |rev: u64, kind: &str| json!({ "rev": rev, "kind": kind, "id": "w1:p2", "gone": true });
        batch(
            &mut state.fold,
            10,
            json!([gone(9, "agent"), gone(10, "pane")]),
        );
        let told = change(&mut state).unwrap();
        assert_eq!(told["agents"], json!({ "w1:p2": null }));
        let ids = json!(["w1:p2"]);
        assert_eq!(
            told["patch"],
            json!({ "removed": { "panes": ids, "agents": ids, "roles": ids } })
        );

        // One that is new, before the other.
        batch(
            &mut state.fold,
            12,
            json!([pane(11, "w1:p3", 0), pane(12, "w1:p1", 1)]),
        );
        let told = change(&mut state).unwrap();
        assert_eq!(told["patch"]["placed"], true);
        assert_eq!(told["patch"]["panes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn the_focus_touches_the_old_and_the_new() {
        let mut state = after("nothing changed since");
        let mut view = View::default();
        view.change(state.changes(false));
        let set = json!({ "workspace": "w1", "tab": "w1:t1", "panes": { "w1:t1": "w1:p2" } });
        let focus = json!({ "rev": 8, "kind": "focus", "id": "focus", "h": "0000000000000000", "set": set });
        batch(&mut state.fold, 8, json!([focus]));
        let told = view.change(state.changes(false)).0.unwrap();
        let panes = told["patch"]["panes"].as_array().unwrap();
        let focused: Vec<&Value> = panes.iter().map(|p| &p["focused"]).collect();
        assert_eq!(focused, [false, true]);
        assert!(told["patch"].get("tabs").is_none() && told["patch"].get("placed").is_none());
    }

    #[test]
    fn a_name_is_learnt_once() {
        let mut state = after("nothing changed since");
        let mut view = View::default();
        let (_, (tabs, panes)) = view.change(state.changes(false));
        assert_eq!((tabs.len(), panes.len()), (1, 2));
        let tab = json!({ "rev": 8, "kind": "tab", "id": "w1:t1", "h": "a200000000000009",
                          "set": { "workspace_id": "w1", "label": "new", "number": 1, "pos": 0 } });
        batch(&mut state.fold, 8, json!([tab]));
        let (_, (tabs, panes)) = view.change(state.changes(false));
        assert_eq!((tabs[0]["label"].as_str(), panes.len()), (Some("new"), 2));
        let agent = json!({ "rev": 9, "kind": "agent", "id": "w1:p2", "h": "2200000000000009", "set": { "session": "s" } });
        batch(&mut state.fold, 9, json!([agent]));
        assert_eq!(view.change(state.changes(false)).1, Names::default());
    }

    #[test]
    fn an_answered_request_is_hidden_and_an_old_one_cannot_be_answered() {
        let mut state = after("a first snapshot");
        state.hide(("w1:p1".into(), "req-1".into()), 99);
        let now = whole(&mut state);
        assert_eq!(now["agents"]["w1:p1"]["asks"], json!([]));
        assert_eq!(now["agents"]["w1:p1"]["status"], "working");

        let mut state = after("a first snapshot");
        state.fold.unlink();
        let now = whole(&mut state);
        assert_eq!(now["agents"]["w1:p1"]["asks"][0]["answerable"], false);
    }

    #[test]
    fn a_long_request_is_whole_once_it_was_asked_for() {
        let mut state = after("a first snapshot");
        let set = json!({ "session": "s", "status": "blocked", "asks": [{ "request_id": "r", "tool": "Write", "more": true }] });
        let item = json!({ "rev": 9, "kind": "agent", "id": "w1:p2", "h": "2200000000000009", "set": set });
        batch(&mut state.fold, 9, json!([item]));
        let mut view = View::default();
        view.change(state.changes(false));
        let ask = |view: &View| view.whole()["agents"]["w1:p2"]["asks"][0].clone();
        assert_eq!(ask(&view)["answerable"], false);
        let input = json!({ "request_id": "r", "tool": "Write", "input": { "a": 1 } });
        state.has_input(("w1:p2".into(), "r".into()), input);
        view.change(state.changes(false));
        let ask = ask(&view);
        assert_eq!(
            (&ask["answerable"], &ask["input"]["a"]),
            (&json!(true), &json!(1))
        );
        assert!(ask.get("more").is_none());
    }

    /// Counts what is looked at and what is sent, for one change among many.
    #[test]
    fn one_change_among_thousands_costs_one() {
        const MANY: u64 = 5000;
        let mut records = vec![
            json!({ "rev": 1, "kind": "workspace", "id": "w1", "h": "0100000000000001", "set": { "number": 1 } }),
            json!({ "rev": 1, "kind": "tab", "id": "w1:t1", "h": "0200000000000001", "set": { "workspace_id": "w1", "pos": 0 } }),
        ];
        let agent = |rev: u64, n: u64| {
            json!({ "rev": rev, "kind": "agent", "id": format!("p{n}"), "h": "0300000000000001",
            "set": { "session": format!("s{n}"), "status": "idle", "asks": [], "last_reply": { "id": format!("m{rev}"), "at": rev } } })
        };
        for n in 0..MANY {
            records.push(pane(1, &format!("p{n}"), n));
            records.push(agent(1, n));
        }
        let saved = json!({ "node_id": "n", "epoch": "e", "cursor": 1, "records": records });
        let mut state = State {
            fold: Fold::load(&saved).unwrap(),
            ..State::default()
        };
        state.fold.line(&state.fold.head()).unwrap();
        let live = json!({ "event": "deck.node.live", "data": { "rev": 1 } });
        state.fold.line(&live).unwrap();
        state.told = Known::New;
        state.settle_told();
        let mut view = View::default();
        view.change(state.changes(false));

        // Items looked at, and bytes sent.
        let mut cost = |state: &mut State, items: Value| {
            let rev = state.fold.params()["cursor"].as_u64().unwrap() + 10;
            batch(&mut state.fold, rev, items);
            let shot = state.changes(false);
            assert!(!shot.all);
            let looked_at = shot.tree.len() + shot.agents.len();
            let change = view.change(shot).0.unwrap();
            assert!(change.get("tree").is_none());
            (looked_at, change.to_string().len())
        };
        let later = copy_now() + 1000;
        for (what, items, most) in [
            ("a record", json!([agent(later, 7)]), 1),
            ("a pane more", json!([pane(6, "new", MANY)]), 1),
            (
                "a pane less",
                json!([
                    { "rev": 7, "kind": "pane", "id": "p8", "gone": true },
                    { "rev": 7, "kind": "agent", "id": "p8", "gone": true },
                ]),
                2,
            ),
        ] {
            let (looked_at, bytes) = cost(&mut state, items);
            assert_eq!(looked_at, most, "{what}");
            assert!(bytes < 2000, "{what}: {bytes} bytes");
        }
    }

    fn copy_now() -> u64 {
        super::super::copy::now_ms()
    }
}
