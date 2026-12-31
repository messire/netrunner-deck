use std::collections::BTreeMap;

use super::*;
use crate::{proto, Backlog, Facts, Tracker};

const CONTRACT: &str = include_str!("../../fixtures/node-sync.json");
const READY: Ready = Ready {
    tree: true,
    hosts: true,
};

fn hub(epoch: &str) -> Hub {
    Hub::new("node-a".into(), epoch.into())
}

/// A client as ADR 0017 describes it: records by kind and id, `rev`
/// compared within an epoch, the position committed with each batch of a
/// delta and otherwise at `live`, the tree applied when it is whole.
#[derive(Default, Clone)]
struct Client {
    epoch: Option<String>,
    cursor: u64,
    records: BTreeMap<(String, String), (u64, String, Value)>,
    mode: String,
    next_epoch: String,
    live: bool,
    /// What came by `rev` since the last head.
    came: HashSet<(String, String)>,
    /// The panes of the tree as it was whole last.
    shown: Vec<String>,
    lines: Vec<Value>,
}

impl Client {
    fn params(&self) -> Value {
        let hashes = self.records.values().map(|(_, h, _)| h.as_str());
        match &self.epoch {
            None => json!({ "protocol": 1 }),
            Some(e) => {
                json!({ "protocol": 1, "epoch": e, "cursor": self.cursor, "digest": digest(hashes) })
            }
        }
    }

    fn show(&mut self) {
        let panes = self.records.keys().filter(|(kind, _)| kind == "pane");
        self.shown = panes.map(|(_, id)| id.clone()).collect();
    }

    fn apply(&mut self, line: Value) {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        self.lines.push(line.clone());
        if let Some(head) = line.get("result") {
            self.mode = text(&head["mode"]);
            self.next_epoch = text(&head["epoch"]);
            self.live = false;
            self.came.clear();
            return;
        }
        let data = &line["data"];
        match line["event"].as_str().unwrap() {
            "deck.node.batch" => {
                let same = self.epoch.as_deref() == Some(&self.next_epoch) || self.live;
                for item in data["items"].as_array().unwrap() {
                    let kind = text(&item["kind"]);
                    if let Some(ids) = item.get("ids") {
                        let ids = ids.as_array().unwrap();
                        let panes: HashSet<String> = self
                            .records
                            .keys()
                            .filter(|(k, _)| k == "pane")
                            .map(|(_, id)| id.clone())
                            .collect();
                        let bucket = text(&item["bucket"]);
                        self.records.retain(|(k, id), (_, h, _)| {
                            // (An agent whose pane is there is only away.)
                            *k != kind
                                || h[..2] != bucket
                                || ids.iter().any(|i| i == id)
                                || (kind == "agent" && panes.contains(id))
                        });
                        continue;
                    }
                    let key = (kind, text(&item["id"]));
                    let rev = item["rev"].as_u64().unwrap();
                    let newer = self.records.get(&key).is_some_and(|(r, ..)| *r > rev);
                    if newer && (same || self.came.contains(&key)) {
                        continue;
                    }
                    self.came.insert(key.clone());
                    if item.get("gone").is_some() {
                        self.records.remove(&key);
                    } else {
                        self.records
                            .insert(key, (rev, text(&item["h"]), item["set"].clone()));
                    }
                }
                let items = data["items"].as_array().unwrap();
                if items.iter().any(|i| i["kind"] != "agent") && data["more"] != true {
                    self.show();
                }
                if self.mode == "delta" || self.live {
                    self.cursor = data["to"].as_u64().unwrap();
                }
            }
            "deck.node.live" => {
                if !self.live && self.mode == "snapshot" {
                    let came = std::mem::take(&mut self.came);
                    self.records.retain(|key, _| came.contains(key));
                }
                self.show();
                self.epoch = Some(self.next_epoch.clone());
                self.cursor = data["rev"].as_u64().unwrap();
                self.live = true;
            }
            _ => {}
        }
    }

    fn connect(&mut self, hub: &Hub) -> Stream {
        let (stream, head) = Stream::open(hub, &self.params(), 0);
        self.lines.clear();
        self.apply(json!({ "id": "n", "result": head }));
        stream
    }

    /// Takes everything there is; says how many lines.
    fn drain(&mut self, hub: &Hub, stream: &mut Stream, ready: Ready) -> usize {
        let mut n = 0;
        while let Step::Line(line) = stream.step(hub, ready) {
            assert!(line.len() <= BATCH_BYTES || line.matches("\"rev\"").count() == 1);
            self.apply(serde_json::from_str(&line).unwrap());
            n += 1;
        }
        n
    }

    fn sync(&mut self, hub: &Hub) -> Stream {
        let mut stream = self.connect(hub);
        self.drain(hub, &mut stream, READY);
        assert!(self.live);
        stream
    }

    fn agent(&self, id: &str) -> &Value {
        &self.records[&("agent".to_string(), id.to_string())].2
    }

    fn has(&self, kind: &str, id: &str) -> bool {
        self.records.contains_key(&(kind.into(), id.into()))
    }

    /// Kind and id of the records in the lines since the head.
    fn items(&self) -> Vec<(String, String)> {
        let items = self.lines.iter().filter_map(|l| l["data"].get("items"));
        items
            .flat_map(|i| i.as_array().unwrap())
            .filter(|i| i.get("rev").is_some())
            .map(|i| {
                (
                    i["kind"].as_str().unwrap().into(),
                    i["id"].as_str().unwrap().into(),
                )
            })
            .collect()
    }
}

/// A host with its server's view of it: events go through both as they do
/// between a host and the server.
struct Host {
    epoch: String,
    seq: u64,
    backlog: Backlog,
    own: Tracker,
    server: Tracker,
}

impl Host {
    fn new(session: &str) -> Host {
        let mut host = Host {
            epoch: "100-1000".into(),
            seq: 0,
            backlog: Backlog::default(),
            own: Tracker::default(),
            server: Tracker::default(),
        };
        host.emit(proto::running(session, None));
        host.emit(
            json!({ "type": "control_response", "response": { "subtype": "success",
            "request_id": crate::INIT_REQUEST_ID, "response": {
                "commands": [{ "name": "review", "description": "Reviews", "argumentHint": "" }],
                "models": [{ "value": "m-1", "displayName": "M 1", "description": "" }],
                "account": { "email": "a@example.com" } } } }),
        );
        host
    }

    fn emit(&mut self, mut msg: Value) {
        self.seq += 1;
        self.own.observe(&msg);
        crate::stamp_reply(&mut msg, &self.own);
        self.backlog.push(self.seq, &msg);
        self.server.observe_at(self.seq, &msg, Facts::of(&msg));
    }

    fn state(&self) -> AgentState {
        let mut state = self.server.state(&HashSet::new());
        state.auth = self
            .server
            .login_refused
            .map(|seq| format!("{}/{seq}", self.epoch));
        state
    }

    /// The server went away and came back: it is sent what the host kept.
    fn restart_server(&mut self) {
        self.server = Tracker::default();
        for e in self.backlog.since(None) {
            let msg = serde_json::from_str(&e.msg).unwrap();
            self.server.observe_at(e.seq, &msg, Facts::of(&msg));
        }
    }

    fn turn(&mut self, reply: &str) {
        self.emit(json!({ "type": "user", "message": { "content": "go" } }));
        self.emit(says(reply, "words"));
        self.emit(
            json!({ "type": "result", "subtype": "success", "uuid": format!("r-{reply}"),
            "result": "words" }),
        );
    }
}

fn says(id: &str, text: &str) -> Value {
    json!({ "type": "assistant", "message": { "id": id, "content": [{ "type": "text", "text": text }] } })
}

fn calls(id: &str) -> Value {
    json!({ "type": "assistant", "message": { "id": id,
        "content": [{ "type": "tool_use", "id": "t", "name": "Bash", "input": {} }] } })
}

fn request(id: &str, input: Value) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "input": input } })
}

fn pane(id: &str) -> Change {
    Change {
        kind: Kind::Pane,
        id: id.into(),
        set: Some(
            json!({ "workspace_id": "w1", "tab_id": "w1:t1", "pos": 0, "agent": "deck-claude" }),
        ),
    }
}

/// Workspace `w1` with a tab and these panes, `panes[0]` focused.
fn plant(hub: &Hub, panes: &[&str]) {
    let mut changes = vec![
        Change {
            kind: Kind::Workspace,
            id: "w1".into(),
            set: Some(json!({ "label": "one", "number": 1 })),
        },
        Change {
            kind: Kind::Tab,
            id: "w1:t1".into(),
            set: Some(json!({ "workspace_id": "w1", "label": "t", "number": 1, "pos": 0 })),
        },
    ];
    changes.extend(panes.iter().map(|p| pane(p)));
    changes.push(Change {
        kind: Kind::Focus,
        id: FOCUS_ID.into(),
        set: Some(json!({ "workspace": "w1", "tab": "w1:t1", "panes": { "w1:t1": panes[0] } })),
    });
    hub.tree(changes);
}

fn close(hub: &Hub, id: &str) {
    hub.agent_gone(id);
    hub.tree(vec![Change {
        kind: Kind::Pane,
        id: id.into(),
        set: None,
    }]);
}

#[test]
fn the_digest_is_the_one_of_the_contract() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let d = &contract["digest"];
    let hashes = d["h"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_str().unwrap());
    let digest = digest(hashes);
    assert_eq!(digest.len() as u64, d["length"].as_u64().unwrap());
    let mut expected = vec!["0".repeat(14); 256];
    for (bucket, sum) in d["buckets"].as_object().unwrap() {
        expected[usize::from_str_radix(bucket, 16).unwrap()] = sum.as_str().unwrap().into();
    }
    assert_eq!(digest, expected);
}

/// The client of these tests is the one of the contract, so what it makes of
/// the server's own lines counts.
#[test]
fn the_client_here_follows_the_contract() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    for case in contract["client"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut client = Client::default();
        if let Some(copy) = case["copy"].as_object() {
            client.epoch = Some(copy["epoch"].as_str().unwrap().into());
            client.cursor = copy["cursor"].as_u64().unwrap();
            for r in copy["items"].as_array().unwrap() {
                let text = |k: &str| r[k].as_str().unwrap().to_string();
                let record = (r["rev"].as_u64().unwrap(), text("h"), r["set"].clone());
                client.records.insert((text("kind"), text("id")), record);
            }
            client.show();
        }
        for line in case["lines"].as_array().unwrap() {
            client.apply(line.clone());
        }
        let expect = &case["expect"];
        assert_eq!(expect["epoch"], json!(client.epoch), "{name}");
        assert_eq!(expect["cursor"], client.cursor, "{name}");
        assert_eq!(expect["live"], client.live, "{name}");
        let mut agents = 0;
        for (id, agent) in expect["agents"].as_object().unwrap() {
            let ours = client.agent(id);
            assert_eq!(agent["status"], ours["status"], "{name}");
            let asks: Vec<&Value> = ours["asks"].as_array().unwrap().iter().collect();
            let asks: Vec<&Value> = asks.iter().map(|a| &a["request_id"]).collect();
            assert_eq!(agent["asks"], json!(asks), "{name}");
            agents += 1;
        }
        let count = |k: &str| client.records.keys().filter(|(kind, _)| kind == k).count();
        assert_eq!(count("agent"), agents, "{name}");
        assert_eq!(expect["panes"], json!(client.shown), "{name}");
    }
}

/// What a line consists of: its event, its fields and those of its items.
fn shapes(line: &Value) -> Vec<String> {
    let keys = |v: &Value| -> String {
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.join(",")
    };
    if let Some(head) = line.get("result") {
        return vec![format!("head {} {}", head["mode"], keys(head))];
    }
    let data = &line["data"];
    let event = line["event"].as_str().unwrap();
    let mut out = vec![format!("{event} {}", keys(data).replace(",more", ""))];
    for item in data["items"].as_array().into_iter().flatten() {
        out.push(format!("{} {}", item["kind"], keys(item)));
        if item["kind"] == "agent" && item.get("set").is_some() {
            let set = &item["set"];
            let mut fields = set.as_object().unwrap().clone();
            fields.remove("last_reply");
            out.push(format!("agent set {}", keys(&fields.into())));
            for ask in set["asks"].as_array().unwrap() {
                out.push(format!("ask {}", keys(ask)));
            }
        }
    }
    out
}

/// Every line of the contract has the shape of one this server sends for the
/// like of it.
#[test]
fn the_server_sends_the_lines_of_the_contract() {
    let mut ours: HashSet<String> = HashSet::new();
    let note =
        |c: &Client, ours: &mut HashSet<String>| ours.extend(c.lines.iter().flat_map(shapes));
    let (a, mut asking, mut idle) = (hub("e1"), Host::new("s-1"), Host::new("s-2"));
    plant(&a, &["w1:p1", "w1:p2"]);
    asking.emit(request("req-1", json!({ "command": "echo hi" })));
    a.agent("w1:p1", asking.state());
    a.agent("w1:p2", idle.state());
    let mut client = Client::default();
    client.sync(&a);
    note(&client, &mut ours);
    // The order of a snapshot: requests, the tree, the other agents.
    let kinds: Vec<String> = client
        .items()
        .into_iter()
        .map(|(k, id)| k + " " + &id)
        .collect();
    assert_eq!(
        kinds,
        [
            "agent w1:p1",
            "workspace w1",
            "tab w1:t1",
            "pane w1:p1",
            "pane w1:p2",
            "focus focus",
            "agent w1:p2"
        ]
    );
    let first = client.clone();
    client.sync(&a);
    assert_eq!(client.lines.len(), 2, "nothing changed: a head and live");
    note(&client, &mut ours);
    idle.turn("msg-1");
    a.agent("w1:p2", idle.state());
    close(&a, "w1:p2");
    client.sync(&a);
    note(&client, &mut ours);
    let b = hub("e2");
    plant(&b, &["w1:p1"]);
    client = first;
    client.sync(&b);
    note(&client, &mut ours);
    assert!(!client.has("pane", "w1:p2") && !client.has("agent", "w1:p2"));

    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    for case in contract["client"].as_array().unwrap() {
        for line in case["lines"].as_array().unwrap() {
            for shape in shapes(line) {
                // (What a server newer than this one may send.)
                if ["weather", "new_thing", ",later,"]
                    .iter()
                    .any(|n| shape.contains(n))
                {
                    continue;
                }
                assert!(
                    ours.contains(&shape),
                    "{}: {shape}\n{ours:#?}",
                    case["name"]
                );
            }
        }
    }
}

/// After a restart of the server and a replay by the host every record says
/// the same, so nothing is sent again.
#[test]
fn an_equal_chat_has_an_equal_hash_after_a_server_restart() {
    let login = json!({ "type": "assistant", "error": "authentication_failed",
        "message": { "id": "x", "content": [{ "type": "text", "text": "Not signed in" }] } });
    let failed = json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
        "uuid": "u-1", "result": "Not signed in" });
    let init = |model: &str| {
        json!({ "type": "system", "subtype": "init", "session_id": "s",
        "model": model, "permissionMode": "default", "slash_commands": ["review", "new"] })
    };
    let commands = |n: usize| {
        let list: Vec<Value> = (0..n).map(|i| json!({ "name": format!("c{i}") })).collect();
        json!({ "type": "system", "subtype": "commands_changed", "commands": list })
    };
    let turn = json!({ "type": "user", "message": { "content": "go" } });
    let stories: Vec<(&str, Vec<Value>)> = vec![
        ("fresh", vec![]),
        (
            "set while idle",
            vec![init("m-1"), proto::settings(None, Some("plan"))],
        ),
        (
            "set in a turn",
            vec![
                turn.clone(),
                init("m-1"),
                proto::settings(Some(Some("m-2")), None),
                proto::settings(None, Some("plan")),
                says("a", "done"),
                json!({ "type": "result", "subtype": "success" }),
            ],
        ),
        (
            "a refused login",
            vec![turn.clone(), init("m-1"), login.clone(), failed.clone()],
        ),
        (
            "a failed turn, and the next runs",
            vec![turn.clone(), failed.clone(), turn.clone()],
        ),
        (
            "signed in again",
            vec![turn.clone(), login, failed, proto::running("s", None)],
        ),
        (
            "commands change",
            vec![
                init("m-1"),
                commands(3),
                commands(5),
                says("a", "x"),
                json!({ "type": "result", "subtype": "success" }),
                commands(4),
            ],
        ),
        (
            "a request open, one closed",
            vec![
                turn.clone(),
                request("q1", json!({ "a": 1 })),
                proto::resolved("q1"),
                request("q2", json!({ "a": 2 })),
            ],
        ),
        (
            "a call after the words",
            vec![
                turn.clone(),
                says("a", "yes"),
                json!({ "type": "result", "subtype": "success" }),
                turn,
                says("b", "Let me look"),
                calls("b"),
            ],
        ),
        (
            "it exited",
            vec![proto::host_state("exited", Some("code 1"))],
        ),
    ];
    let (a, b) = (hub("e1"), hub("e2"));
    let mut hosts = Vec::new();
    for (name, story) in stories {
        let mut host = Host::new("s");
        for msg in story {
            host.emit(msg);
        }
        a.agent(name, host.state());
        let before = host.state();
        host.restart_server();
        assert_eq!(host.state(), before, "{name}");
        b.agent(name, host.state());
        hosts.push(host);
    }
    plant(&a, &["fresh"]);
    plant(&b, &["fresh"]);
    let mut client = Client::default();
    client.sync(&a);
    client.sync(&b);
    assert_eq!(client.mode, "reconcile");
    // (What is focused is outside the digest.)
    assert_eq!(client.items(), [("focus".to_string(), "focus".to_string())]);
}

#[test]
fn directories_come_from_the_fullest_newest_list() {
    let mut host = Host::new("s");
    let commands = |h: &Host| {
        h.state().to_json()["dirs"]["commands"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = commands(&host);
    // `init` has only the names, with every turn.
    host.emit(json!({ "type": "system", "subtype": "init", "slash_commands": ["review"] }));
    assert_eq!(commands(&host), first);
    host.emit(json!({ "type": "system", "subtype": "commands_changed",
        "commands": [{ "name": "ship", "description": "Ships" }] }));
    let changed = commands(&host);
    assert_ne!(changed, first);
    let dir = crate::Directory::find(&changed).unwrap().to_json();
    assert_eq!(
        dir["items"],
        json!([{ "name": "ship", "description": "Ships", "argumentHint": "" }])
    );
}

#[test]
fn the_newest_reply_is_the_same_from_the_stream_and_from_the_transcript() {
    let aside = |id: &str| {
        let mut m = says(id, "a helper's words");
        m["parent_tool_use_id"] = json!("t");
        m["isSidechain"] = json!(true);
        m
    };
    let end = json!({ "type": "result", "subtype": "success" });
    let story = [
        says("m1", "Done."),
        aside("s1"),
        end.clone(),
        says("m2", "Let me look."),
        calls("m2"),
        aside("s2"),
        end.clone(),
    ];
    let mut host = Host::new("s");
    for msg in &story {
        host.emit(msg.clone());
    }
    let id = |h: &Host| h.state().last_reply.map(|r| r.id);
    // The turn without a reply leaves it as it was.
    assert_eq!(id(&host).as_deref(), Some("m1"));
    let last = host.backlog.since(None).pop().unwrap();
    assert!(last.msg.contains(r#""deck_reply":{"at":"#), "{}", last.msg);
    let lines: Vec<String> = story.iter().map(Value::to_string).collect();
    let newest = |lines: &[String]| -> Option<String> {
        let mut calls = HashSet::new();
        lines.iter().rev().find_map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            let said = crate::said(&v)?;
            if said.calls {
                calls.insert(said.id.to_string());
            }
            (said.text && !calls.contains(said.id)).then(|| said.id.to_string())
        })
    };
    assert_eq!(newest(&lines), id(&host));
    assert_eq!(
        crate::meter::last_reply(&lines.join("\n")).as_deref(),
        Some("Done.")
    );
    // Another conversation in the same host: not known until it is read.
    host.emit(proto::running("other", None));
    assert_eq!(id(&host), None);
}

#[test]
fn a_failed_turn_is_no_reply() {
    let words = |id: &str, field: &str, value: Value| {
        let mut m = says(id, "API Error: overloaded");
        m[field] = value;
        m
    };
    let mut synthetic = says("e3", "API Error: overloaded");
    synthetic["message"]["model"] = json!("<synthetic>");
    let mut host = Host::new("s");
    host.turn("m1");
    // As the stream says it, as the transcript does, and by its model.
    for msg in [
        words("e1", "error", json!("server_error")),
        words("e2", "isApiErrorMessage", json!(true)),
        synthetic,
    ] {
        assert_eq!(crate::said(&msg), None);
        host.emit(msg);
    }
    host.emit(
        json!({ "type": "result", "subtype": "success", "is_error": true,
        "uuid": "u-1", "result": "API Error: overloaded" }),
    );
    let record = host.state().to_json();
    assert_eq!(record["last_reply"]["id"], "m1");
    assert_eq!(record["failed_turn"]["id"], "u-1");
    assert_eq!(
        record["notes"],
        json!([{ "kind": "error", "text": "API Error: overloaded" }])
    );
    // Gone with the next turn.
    host.emit(json!({ "type": "user", "message": { "content": "again" } }));
    assert!(host.state().failed_turn.is_none() && host.state().error.is_none());
}

#[test]
fn a_long_request_is_named_and_asked_for() {
    let long = "x".repeat(crate::state::ASK_MAX_BYTES);
    let msg = request("q", json!({ "content": long }));
    let mut host = Host::new("s");
    host.emit(msg.clone());
    let record = &host.state().to_json()["asks"][0].clone();
    assert_eq!(record["more"], true);
    assert!(record.get("input").is_none());
    let whole: Value = serde_json::from_str(&host.backlog.request("q").unwrap()).unwrap();
    assert_eq!(crate::Ask::whole(&whole).unwrap()["input"]["content"], long);
}

#[test]
fn an_event_that_changes_nothing_takes_no_rev() {
    let hub = hub("e1");
    let mut host = Host::new("s");
    let rev = hub.agent("p", host.state());
    host.emit(json!({ "type": "system", "subtype": "status" }));
    assert_eq!(hub.agent("p", host.state()), rev);
    host.emit(says("m", "words"));
    assert_eq!(hub.agent("p", host.state()), rev + 1);
}

#[test]
fn a_request_that_opens_does_not_wait_for_the_end() {
    let hub = hub("e1");
    let mut host = Host::new("s");
    plant(&hub, &["p1", "p2"]);
    hub.agent("p1", host.state());
    let mut client = Client::default();
    let mut stream = client.connect(&hub);
    let hosts = Ready {
        tree: true,
        hosts: false,
    };
    client.drain(&hub, &mut stream, hosts);
    assert!(client.has("pane", "p2") && !client.has("agent", "p1") && !client.live);
    host.emit(request("q", json!({})));
    let with = hub.agent("p1", host.state());
    assert_eq!(client.drain(&hub, &mut stream, hosts), 1);
    assert_eq!(client.agent("p1")["asks"][0]["request_id"], "q");
    // Answered before the end: it does not come back.
    host.emit(proto::resolved("q"));
    assert!(hub.agent("p1", host.state()) > with);
    client.drain(&hub, &mut stream, READY);
    assert!(client.live);
    assert_eq!(client.agent("p1")["asks"], json!([]));
    let mut again = client.clone();
    again.sync(&hub);
    assert_eq!(again.agent("p1")["asks"], json!([]));
}

/// It was sent before the rest, and is what the client had by the time the
/// rest is made up: no bucket differs, and still the client has to be told.
#[test]
fn a_request_sent_early_and_closed_does_not_stay() {
    let (a, b) = (hub("e1"), hub("e2"));
    let mut host = Host::new("s");
    host.turn("m");
    for hub in [&a, &b] {
        plant(hub, &["p1"]);
        hub.agent("p1", host.state());
    }
    let mut client = Client::default();
    client.sync(&a);
    let before = client.records[&("agent".to_string(), "p1".to_string())].clone();
    host.emit(request("q", json!({})));
    b.agent("p1", host.state());
    let mut stream = client.connect(&b);
    let Step::Line(line) = stream.step(&b, READY) else {
        panic!("the request comes first");
    };
    client.apply(serde_json::from_str(&line).unwrap());
    assert_eq!(client.agent("p1")["asks"][0]["request_id"], "q");
    host.emit(proto::resolved("q"));
    host.emit(json!({ "type": "result", "subtype": "success" }));
    b.agent("p1", host.state());
    client.drain(&b, &mut stream, READY);
    assert_eq!(client.agent("p1")["asks"], json!([]));
    let after = &client.records[&("agent".to_string(), "p1".to_string())];
    assert_eq!(after.1, before.1, "as before: its bucket is equal");
}

#[test]
fn an_agent_sent_early_and_closed_is_gone() {
    // Its request was open when the client came, or opened before the tree.
    for opens_late in [false, true] {
        let hub = hub("e1");
        let mut host = Host::new("s");
        plant(&hub, &["p1", "p2"]);
        if !opens_late {
            host.emit(request("q", json!({})));
        }
        hub.agent("p2", host.state());
        let mut client = Client::default();
        let mut stream = client.connect(&hub);
        let looking = Ready {
            tree: false,
            hosts: false,
        };
        client.drain(&hub, &mut stream, looking);
        if opens_late {
            host.emit(request("q", json!({})));
            hub.agent("p2", host.state());
            client.drain(&hub, &mut stream, looking);
        }
        assert!(client.has("agent", "p2"));
        close(&hub, "p2");
        client.drain(&hub, &mut stream, READY);
        assert!(client.live);
        assert!(!client.has("agent", "p2") && !client.has("pane", "p2"));
        let mut fresh = Client::default();
        fresh.sync(&hub);
        assert_eq!(client.records, fresh.records);
    }
}

#[test]
fn a_request_between_two_parts_of_the_tree_does_not_end_it() {
    let hub = hub("e1");
    let mut host = Host::new("s");
    let ids: Vec<String> = (0..1000).map(|i| format!("p{i:03}")).collect();
    plant(&hub, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    hub.agent("p000", host.state());
    let mut client = Client::default();
    let mut stream = client.connect(&hub);
    let mut next = |client: &mut Client| {
        let Step::Line(line) = stream.step(&hub, READY) else {
            panic!("there is more");
        };
        client.apply(serde_json::from_str(&line).unwrap());
    };
    next(&mut client);
    assert!(client.has("pane", "p000") && client.shown.is_empty());
    host.emit(request("q", json!({})));
    hub.agent("p000", host.state());
    next(&mut client);
    assert_eq!(client.agent("p000")["asks"][0]["request_id"], "q");
    assert_eq!(client.lines.last().unwrap()["data"]["more"], true);
    assert!(client.shown.is_empty(), "half a tree is not shown");
    while client.shown.is_empty() {
        next(&mut client);
    }
    assert_eq!(client.shown, ids);
}

#[test]
fn a_change_on_the_border_of_the_snapshot_is_not_lost() {
    let hub = hub("e1");
    let mut hosts: Vec<Host> = (0..300).map(|i| Host::new(&format!("s{i}"))).collect();
    let ids: Vec<String> = (0..300).map(|i| format!("p{i}")).collect();
    plant(&hub, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    for (id, host) in ids.iter().zip(&hosts) {
        hub.agent(id, host.state());
    }
    let mut client = Client::default();
    let mut stream = client.connect(&hub);
    // One change between any two lines: before, in and after each part.
    let mut n = 0;
    while let Step::Line(line) = stream.step(&hub, READY) {
        client.apply(serde_json::from_str(&line).unwrap());
        if n < hosts.len() {
            hosts[n].turn(&format!("m{n}"));
            hub.agent(&ids[n], hosts[n].state());
            if n % 7 == 0 {
                close(&hub, &ids[299 - n]);
            }
        }
        n += 1;
        if client.live && n > 40 {
            break;
        }
    }
    client.drain(&hub, &mut stream, READY);
    let mut fresh = Client::default();
    fresh.sync(&hub);
    let known = |c: &Client| -> Vec<_> {
        let all = c.records.iter();
        all.map(|(k, (rev, h, _))| (k.clone(), *rev, h.clone()))
            .collect()
    };
    assert_eq!(known(&client), known(&fresh));
}

#[test]
fn a_slow_client_skips_states_and_holds_up_nobody() {
    let hub = hub("e1");
    let mut host = Host::new("s");
    plant(&hub, &["p1"]);
    hub.agent("p1", host.state());
    let (mut slow, mut fast) = (Client::default(), Client::default());
    let mut slow_stream = slow.sync(&hub);
    let mut fast_stream = fast.sync(&hub);
    for i in 0..500 {
        host.turn(&format!("m{i}"));
        hub.agent("p1", host.state());
        assert_eq!(fast.drain(&hub, &mut fast_stream, READY), 2);
    }
    // Five hundred states later there is one record to send.
    assert_eq!(hub.node.lock().by_rev.len(), 5);
    assert_eq!(slow.drain(&hub, &mut slow_stream, READY), 2);
    assert_eq!(slow.agent("p1")["last_reply"]["id"], "m499");
    assert_eq!(slow.records, fast.records);
}

#[test]
fn a_pane_id_used_again_has_a_whole_new_record() {
    let hub = hub("e1");
    let mut host = Host::new("s-1");
    plant(&hub, &["p1"]);
    host.turn("m1");
    host.emit(request("q", json!({})));
    hub.agent("p1", host.state());
    let mut client = Client::default();
    client.sync(&hub);
    // A new process in the pane, on another conversation.
    let next = Host::new("s-2");
    hub.agent("p1", next.state());
    client.sync(&hub);
    let agent = client.agent("p1");
    assert_eq!(agent["session"], "s-2");
    assert_eq!(agent["asks"], json!([]));
    assert!(agent.get("last_reply").is_none());
    // And the pane closed and opened while the client was away.
    close(&hub, "p1");
    hub.tree(vec![pane("p1")]);
    hub.agent("p1", host.state());
    client.sync(&hub);
    assert_eq!(client.agent("p1")["session"], "s-1");
}

#[test]
fn old_removals_are_forgotten_and_the_client_reconciles() {
    let hub = hub("e1");
    plant(&hub, &["p0", "closes"]);
    let host = Host::new("s");
    hub.agent("closes", host.state());
    let mut away = Client::default();
    let mut behind = away.sync(&hub);
    let mut near = away.clone();
    close(&hub, "closes");
    near.sync(&hub);
    assert_eq!(near.mode, "delta");
    for i in 0..TOMBSTONES {
        hub.tree(vec![pane(&format!("x{i}"))]);
        close(&hub, &format!("x{i}"));
    }
    assert_eq!(hub.node.lock().gone.len(), TOMBSTONES);
    assert_eq!(behind.step(&hub, READY), Step::Lost);
    away.sync(&hub);
    assert_eq!(away.mode, "reconcile");
    assert!(!away.has("pane", "closes") && !away.has("agent", "closes"));
    assert!(away.has("pane", "p0"));
}

#[test]
fn a_tree_is_whole_when_a_batch_does_not_say_more() {
    let hub = hub("e1");
    let ids: Vec<String> = (0..1000).map(|i| format!("p{i}")).collect();
    plant(&hub, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    let mut client = Client::default();
    client.sync(&hub);
    let more = |c: &Client| -> Vec<bool> {
        let batches = c.lines.iter().filter(|l| l["event"] == "deck.node.batch");
        batches.map(|l| l["data"].get("more").is_some()).collect()
    };
    let flags = more(&client);
    assert!(flags.len() > 2, "{flags:?}");
    assert!(flags[..flags.len() - 1].iter().all(|m| *m) && !flags[flags.len() - 1]);
    // The same in a delta.
    let mut late = client.clone();
    hub.tree(
        ids.iter()
            .map(|id| Change {
                kind: Kind::Pane,
                id: id.clone(),
                set: Some(json!({ "pos": 1, "label": "moved" })),
            })
            .collect(),
    );
    late.sync(&hub);
    let flags = more(&late);
    assert!(
        flags.len() > 1 && flags[0] && !flags[flags.len() - 1],
        "{flags:?}"
    );
}

#[test]
fn nothing_is_live_before_the_tree_was_looked_through() {
    let hub = hub("e1");
    plant(&hub, &["p1", "p2"]);
    let mut client = Client::default();
    client.sync(&hub);
    let mut stream = client.connect(&hub);
    let looking = Ready {
        tree: false,
        hosts: true,
    };
    assert_eq!(client.drain(&hub, &mut stream, looking), 0);
    assert!(!client.live);
    // The look finds that a pane closed while nobody was subscribed.
    close(&hub, "p2");
    client.drain(&hub, &mut stream, READY);
    assert!(client.live && !client.has("pane", "p2"));
}

fn changed(id: &str, n: u64) -> Vec<Change> {
    vec![Change {
        kind: Kind::Pane,
        id: id.into(),
        set: Some(json!({ "n": n })),
    }]
}

#[test]
fn a_client_that_takes_nothing_is_behind_by_what_there_is_not_by_each_change() {
    let hub = hub("e");
    hub.tree(changed("old", 0));
    let before = Instant::now();
    let _joined = hub.joined();
    let mut client = Client::default();
    let mut stream = client.connect(&hub);
    assert_eq!((stream.had(), hub.newer(0)), (Had { pos: 0, left: 0 }, 1));
    client.drain(&hub, &mut stream, READY);
    let had = stream.had();
    assert_eq!((had.left, hub.newer(had.pos)), (0, 0));

    // One pane changes ten times, another one once, while nothing is sent.
    let changing = Instant::now();
    hub.tree(changed("other", 1));
    let after_first = Instant::now();
    for n in 0..10 {
        hub.tree(changed("old", n));
    }
    assert_eq!(hub.newer(stream.had().pos), 2);
    stream.tally = Tally::default();
    client.drain(&hub, &mut stream, READY);
    assert_eq!((stream.tally.went, stream.tally.merged), (2, 9));
    assert_eq!((hub.came(), hub.newer(stream.had().pos)), (11, 0));

    // It waited since the first of them, and never since before it came.
    hub.tree(changed("other", 2));
    assert!(matches!(stream.step(&hub, READY), Step::Line(_)));
    assert!(stream.since() >= after_first && stream.since() >= changing);
    let (mut late, _) = Stream::open(&hub, &json!({}), 0);
    while !matches!(late.step(&hub, READY), Step::Wait) {
        assert!(late.since() >= before);
    }
}

#[test]
fn changes_count_for_those_who_are_there() {
    let hub = hub("e");
    hub.tree(changed("a", 1));
    let first = hub.joined();
    let second = hub.joined();
    hub.tree(changed("a", 2));
    drop(first);
    hub.tree(changed("a", 3));
    drop(second);
    hub.tree(changed("a", 4));
    assert_eq!(hub.came(), 3);
}
