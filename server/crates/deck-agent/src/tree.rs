//! The tree (workspaces, tabs, panes, what is focused) as records of the
//! node (docs/adr/0017-node-sync.md): what differs from the last look.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use crate::node::{Change, Kind, FOCUS_ID};

/// Fields that change by themselves, or with a server's restart, and say
/// nothing about the tree; and `focused`, which is one record of its own.
const LEFT_OUT: &[&str] = &[
    "focused",
    "revision",
    "scroll",
    "state_change_seq",
    "completion_seq",
    "terminal_id",
];

/// The records as they were given to the node last.
#[derive(Default)]
pub struct Tree {
    records: BTreeMap<(Kind, String), Value>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// `info` without its id and what is left out.
fn record(info: &Value, id_key: &str) -> Value {
    let mut set = info.clone();
    if let Some(fields) = set.as_object_mut() {
        fields.remove(id_key);
        for key in LEFT_OUT {
            fields.remove(*key);
        }
    }
    set
}

impl Tree {
    fn get(&self, kind: Kind, id: &str) -> Option<&Value> {
        self.records.get(&(kind, id.to_string()))
    }

    fn put(&mut self, kind: Kind, id: &str, set: Value) -> Vec<Change> {
        if self.get(kind, id) == Some(&set) {
            return Vec::new();
        }
        self.records.insert((kind, id.to_string()), set.clone());
        vec![Change {
            kind,
            id: id.to_string(),
            set: Some(set),
        }]
    }

    /// The whole tree, from the `snapshot` of a `session.snapshot` reply.
    pub fn full(&mut self, snapshot: &Value) -> Vec<Change> {
        let names: HashMap<&str, &Value> = list(snapshot, "agents")
            .filter_map(|a| Some((a.get("pane_id")?.as_str()?, a.get("name")?)))
            .collect();
        let mut now: Vec<(Kind, String, Value)> = Vec::new();
        for ws in list(snapshot, "workspaces") {
            let id = text(ws, "workspace_id");
            now.push((Kind::Workspace, id.into(), record(ws, "workspace_id")));
        }
        // The place among the others of the same parent: one in the whole
        // list would change for all that follow when one is closed.
        let mut places: HashMap<&str, usize> = HashMap::new();
        for (kind, key, parent, id_key) in [
            (Kind::Tab, "tabs", "workspace_id", "tab_id"),
            (Kind::Pane, "panes", "tab_id", "pane_id"),
        ] {
            for info in list(snapshot, key) {
                let id = text(info, id_key);
                let mut set = record(info, id_key);
                let place = places.entry(text(info, parent)).or_default();
                set["pos"] = json!(*place);
                *place += 1;
                if let Some(name) = names.get(id).filter(|_| kind == Kind::Pane) {
                    set["name"] = (*name).clone();
                }
                now.push((kind, id.into(), set));
            }
        }
        let panes: serde_json::Map<String, Value> = list(snapshot, "layouts")
            .map(|l| (text(l, "tab_id").into(), json!(text(l, "focused_pane_id"))))
            .collect();
        let focus = json!({
            "workspace": snapshot.get("focused_workspace_id"),
            "tab": snapshot.get("focused_tab_id"),
            "panes": panes,
        });
        now.push((Kind::Focus, FOCUS_ID.into(), focus));

        let mut old = std::mem::take(&mut self.records);
        let mut changes = Vec::new();
        for (kind, id, set) in now {
            let key = (kind, id);
            if old.remove(&key).as_ref() != Some(&set) {
                changes.push(Change {
                    kind,
                    id: key.1.clone(),
                    set: Some(set.clone()),
                });
            }
            self.records.insert(key, set);
        }
        // What had contents goes after its contents.
        changes.extend(old.into_keys().rev().map(|(kind, id)| Change {
            kind,
            id,
            set: None,
        }));
        changes
    }

    /// One pane, from its `PaneInfo`, and its agent's name if that was looked
    /// up. `None`: it is not where it was, so the whole has to be looked at.
    pub fn pane(&mut self, info: &Value, name: Option<&Value>) -> Option<Vec<Change>> {
        let id = text(info, "pane_id");
        let old = self.get(Kind::Pane, id)?;
        if text(old, "tab_id") != text(info, "tab_id") {
            return None;
        }
        let mut set = record(info, "pane_id");
        set["pos"] = old["pos"].clone();
        if let Some(name) = name.or(old.get("name")).filter(|n| !n.is_null()) {
            set["name"] = name.clone();
        }
        Some(self.put(Kind::Pane, id, set))
    }

    /// One workspace, from its `WorkspaceInfo`.
    pub fn workspace(&mut self, info: &Value) -> Option<Vec<Change>> {
        let id = text(info, "workspace_id");
        self.get(Kind::Workspace, id)?;
        Some(self.put(Kind::Workspace, id, record(info, "workspace_id")))
    }

    fn focus(&mut self, change: impl FnOnce(&mut Value)) -> Option<Vec<Change>> {
        let mut focus = self.get(Kind::Focus, FOCUS_ID)?.clone();
        change(&mut focus);
        Some(self.put(Kind::Focus, FOCUS_ID, focus))
    }

    pub fn workspace_focused(&mut self, id: &str) -> Option<Vec<Change>> {
        let tab = self.get(Kind::Workspace, id)?["active_tab_id"].clone();
        self.focus(|f| {
            f["workspace"] = json!(id);
            f["tab"] = tab;
        })
    }

    pub fn tab_focused(&mut self, workspace: &str, id: &str) -> Option<Vec<Change>> {
        self.get(Kind::Tab, id)?;
        let mut ws = self.get(Kind::Workspace, workspace)?.clone();
        ws["active_tab_id"] = json!(id);
        let mut changes = self.put(Kind::Workspace, workspace, ws);
        changes.extend(self.focus(|f| {
            if f["workspace"] == workspace {
                f["tab"] = json!(id);
            }
        })?);
        Some(changes)
    }

    pub fn pane_focused(&mut self, id: &str) -> Option<Vec<Change>> {
        let tab = text(self.get(Kind::Pane, id)?, "tab_id").to_string();
        self.focus(|f| f["panes"][tab] = json!(id))
    }

    /// The panes for which `is` says yes.
    pub fn panes(&self, is: impl Fn(&Value) -> bool) -> Vec<String> {
        self.records
            .iter()
            .filter(|((kind, _), set)| *kind == Kind::Pane && is(set))
            .map(|((_, id), _)| id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tabs with their panes, all in workspace `w1`; the first is focused.
    fn snapshot(tabs: &[(&str, &[&str])]) -> Value {
        let mut tree = json!({
            "focused_workspace_id": "w1", "focused_tab_id": tabs[0].0,
            "workspaces": [{ "workspace_id": "w1", "label": "one", "focused": true,
                "active_tab_id": tabs[0].0 }],
            "tabs": [], "panes": [], "layouts": [],
            "agents": [{ "pane_id": "p1", "name": "nora" }],
        });
        let mut add = |key: &str, v: Value| tree[key].as_array_mut().unwrap().push(v);
        for (tab, panes) in tabs {
            add(
                "tabs",
                json!({ "tab_id": tab, "workspace_id": "w1", "label": tab }),
            );
            add(
                "layouts",
                json!({ "tab_id": tab, "focused_pane_id": panes[0] }),
            );
            for pane in *panes {
                add(
                    "panes",
                    json!({ "pane_id": pane, "tab_id": tab, "workspace_id": "w1",
                        "terminal_id": format!("t-{pane}"), "revision": 7, "agent_status": "idle" }),
                );
            }
        }
        tree
    }

    fn said(changes: &[Change]) -> Vec<(&'static str, &str, bool)> {
        changes
            .iter()
            .map(|c| (c.kind.as_str(), c.id.as_str(), c.set.is_some()))
            .collect()
    }

    fn set<'a>(changes: &'a [Change], id: &str) -> &'a Value {
        let found = changes.iter().find(|c| c.id == id);
        found.unwrap().set.as_ref().unwrap()
    }

    #[test]
    fn only_what_differs_is_a_change() {
        let mut tree = Tree::default();
        let first = tree.full(&snapshot(&[("t1", &["p1", "p2"]), ("t2", &["p3"])]));
        assert_eq!(first.len(), 7);
        assert_eq!(
            *set(&first, "p2"),
            json!({ "tab_id": "t1", "workspace_id": "w1", "agent_status": "idle", "pos": 1 })
        );
        assert_eq!(set(&first, "p1")["name"], "nora");
        let mut again = snapshot(&[("t1", &["p1", "p2"]), ("t2", &["p3"])]);
        again["panes"][0]["revision"] = json!(8);
        again["panes"][0]["terminal_id"] = json!("another server's");
        assert_eq!(tree.full(&again), []);
    }

    #[test]
    fn a_moved_tab_and_a_split_change_the_places_and_the_focus() {
        let mut tree = Tree::default();
        tree.full(&snapshot(&[("t1", &["p1"]), ("t2", &["p2"])]));
        let moved = tree.full(&snapshot(&[("t2", &["p2"]), ("t1", &["p1"])]));
        assert_eq!(set(&moved, "t2")["pos"], 0);
        assert_eq!(set(&moved, "t1")["pos"], 1);
        assert_eq!(set(&moved, "focus")["tab"], "t2");
        let split = tree.full(&snapshot(&[("t2", &["p3", "p2"]), ("t1", &["p1"])]));
        assert_eq!(set(&split, "p3")["pos"], 0);
        assert_eq!(set(&split, "p2")["pos"], 1);
        assert_eq!(
            set(&split, "focus")["panes"],
            json!({ "t2": "p3", "t1": "p1" })
        );
        assert_eq!(split.len(), 3, "{split:?}");
    }

    #[test]
    fn what_was_closed_is_gone() {
        let mut tree = Tree::default();
        tree.full(&snapshot(&[("t1", &["p1"]), ("t2", &["p2"])]));
        let closed = tree.full(&snapshot(&[("t1", &["p1"])]));
        assert_eq!(
            said(&closed),
            [
                ("focus", "focus", true),
                ("pane", "p2", false),
                ("tab", "t2", false)
            ]
        );
    }

    #[test]
    fn an_event_about_one_pane_changes_its_record_alone() {
        let mut tree = Tree::default();
        tree.full(&snapshot(&[("t1", &["p1", "p2"])]));
        let mut info = json!({ "pane_id": "p2", "tab_id": "t1", "workspace_id": "w1",
            "terminal_id": "x", "revision": 9, "agent_status": "working" });
        let changes = tree.pane(&info, None).unwrap();
        assert_eq!(said(&changes), [("pane", "p2", true)]);
        assert_eq!(set(&changes, "p2")["pos"], 1);
        assert_eq!(tree.pane(&info, None).unwrap(), []);
        info["tab_id"] = json!("t9");
        assert_eq!(tree.pane(&info, None), None);
        assert_eq!(
            tree.pane(&json!({ "pane_id": "new", "tab_id": "t1" }), None),
            None
        );
    }

    #[test]
    fn focus_moves_without_a_full_look() {
        let mut tree = Tree::default();
        tree.full(&snapshot(&[("t1", &["p1", "p2"]), ("t2", &["p3"])]));
        let tab = tree.tab_focused("w1", "t2").unwrap();
        assert_eq!(set(&tab, "w1")["active_tab_id"], "t2");
        assert_eq!(set(&tab, "focus")["tab"], "t2");
        let pane = tree.pane_focused("p2").unwrap();
        assert_eq!(set(&pane, "focus")["panes"]["t1"], "p2");
        assert_eq!(tree.workspace_focused("w1").unwrap(), []);
        assert_eq!(tree.tab_focused("w1", "unknown"), None);
    }
}
