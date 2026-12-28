//! What the user was told of (docs/adr/0017-node-sync.md, "Notifications"),
//! and what is still to be told. State against state: nothing depends on
//! Deck having been there when it happened.
//!
//! `told.json` stays when the copy of the node is dropped. A node that has no
//! such file is new: what it says at first is known already.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::copy::{now_ms, replace};
use super::fold::{text, Agent};

pub const FILE: &str = "told.json";
const VERSION: u64 = 1;
/// Conversations that are remembered beside those that are open: of the rest,
/// the ones told of longest ago go.
const MOST: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Reply {
    id: String,
    at: u64,
}

/// What was told of one conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply: Option<Reply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    asks: Vec<String>,
    /// When (unix ms).
    #[serde(default)]
    told: u64,
}

/// What a node's file says.
#[derive(Default)]
pub enum Known {
    /// It could not be read yet: nothing is told, and nothing written over it.
    #[default]
    Unread,
    /// There is none.
    New,
    Is(Arc<Told>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Told {
    version: u64,
    node_id: String,
    sessions: BTreeMap<String, Session>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// A turn ended with an answer.
    Reply,
    /// A turn failed.
    Failed,
    /// It waits for the user.
    Ask,
}

/// Something the user was not told of. Whose business it is the webview
/// decides, from who started the chat.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct News {
    pub pane_id: String,
    pub session: String,
    pub what: What,
    pub id: String,
    /// When the answer came, by the server's clock (unix ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    pub main: bool,
    pub started_by: Option<String>,
    pub started_by_bot: Option<Value>,
    /// Answers since the last one told, this one included; not there: one, or
    /// not known (yet).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// One of [`News`], as the webview gives it back.
#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub session: String,
    pub what: What,
    pub id: String,
    #[serde(default)]
    pub at: Option<u64>,
}

impl Told {
    pub fn new(node_id: &str) -> Told {
        Told {
            version: VERSION,
            node_id: node_id.into(),
            sessions: BTreeMap::new(),
        }
    }

    /// `None`: there is none. One that this Deck cannot make sense of is of a
    /// node that is known, only not what it was told ([`Told::is_lost`]):
    /// everything is told again, rather than something never.
    pub fn read(dir: &Path) -> io::Result<Option<Told>> {
        let bytes = match std::fs::read(dir.join(FILE)) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        let told: Option<Told> = serde_json::from_slice(&bytes).ok();
        let told = told.filter(|t| t.version == VERSION);
        Ok(Some(told.unwrap_or_else(|| {
            tracing::warn!("told.json does not fit; what the node says now is told again");
            Told::new("")
        })))
    }

    /// Which node it is of, and what was told, is not known any more.
    pub fn is_lost(&self) -> bool {
        self.node_id.is_empty()
    }

    pub fn write(&self, dir: &Path) -> io::Result<()> {
        replace(&dir.join(FILE), json!(self).to_string().as_bytes())
    }

    /// Of this node, and not of another one at the same address.
    pub fn is_of(&self, node_id: &str) -> bool {
        self.node_id == node_id
    }

    pub fn is_same_node(&self, other: &Told) -> bool {
        self.node_id == other.node_id
    }

    /// The last answer that was told of a session, if its id is known.
    pub fn reply(&self, session: &str) -> Option<&str> {
        let reply = self.sessions.get(session)?.reply.as_ref()?;
        Some(reply.id.as_str()).filter(|id| !id.is_empty())
    }

    /// What is new in these records, which have to be live.
    pub fn news<'a>(&self, agents: impl Iterator<Item = Agent<'a>>) -> Vec<News> {
        self.untold(agents.filter(|a| !a.away))
    }

    fn untold<'a>(&self, agents: impl Iterator<Item = Agent<'a>>) -> Vec<News> {
        let nothing = Session::default();
        let mut news = Vec::new();
        for agent in agents {
            let Some(session) = agent.session() else {
                continue;
            };
            let told = self.sessions.get(session).unwrap_or(&nothing);
            let mut add = |what, id: &str, at| {
                news.push(News {
                    pane_id: agent.pane.into(),
                    session: session.into(),
                    what,
                    id: id.into(),
                    at,
                    main: agent.set["main"] == true,
                    started_by: text(agent.set, "started_by").map(str::to_string),
                    started_by_bot: agent
                        .set
                        .get("started_by_bot")
                        .cloned()
                        .filter(|b| !b.is_null()),
                    count: None,
                });
            };
            if let Some(reply) = reply_of(agent.set) {
                let old = told
                    .reply
                    .as_ref()
                    .is_some_and(|t| t.id == reply.id || t.at >= reply.at);
                if !old {
                    add(What::Reply, &reply.id, Some(reply.at));
                }
            }
            if let Some(id) = failed_of(agent.set).filter(|id| told.failed.as_deref() != Some(id)) {
                add(What::Failed, id, None);
            }
            for (id, _) in agent
                .asks()
                .filter(|(id, _)| !told.asks.iter().any(|a| a == id))
            {
                add(What::Ask, id, None);
            }
        }
        news
    }

    /// The node is new: what it says now is known. So is an answer from before
    /// that the server has yet to look up: before `now`, by the server's clock.
    pub fn first<'a>(
        node_id: &str,
        agents: impl Iterator<Item = Agent<'a>> + Clone,
        now: u64,
    ) -> Told {
        let mut told = Told::new(node_id);
        for agent in agents.clone().filter(|a| reply_of(a.set).is_none()) {
            if let Some(session) = agent.session() {
                let id = String::new();
                told.sessions.entry(session.into()).or_default().reply =
                    Some(Reply { id, at: now });
            }
        }
        // (Also of those that are away: their hosts bring it back as it was.)
        let known: Vec<Item> = told.untold(agents).into_iter().map(Item::from).collect();
        told.tell(&known);
        told
    }

    /// The user was told of these. Says whether that is new.
    pub fn tell(&mut self, items: &[Item]) -> bool {
        let now = now_ms();
        let mut new = false;
        for item in items {
            let told = self.sessions.entry(item.session.clone()).or_default();
            let before = (told.reply.clone(), told.failed.clone(), told.asks.len());
            match item.what {
                What::Reply => {
                    let at = item.at.unwrap_or(0);
                    // (Two answers may be told of in either order.)
                    if told.reply.as_ref().is_none_or(|t| at > t.at) {
                        let id = item.id.clone();
                        told.reply = Some(Reply { id, at });
                    }
                }
                What::Failed => told.failed = Some(item.id.clone()),
                What::Ask if !told.asks.contains(&item.id) => told.asks.push(item.id.clone()),
                What::Ask => {}
            }
            if before != (told.reply.clone(), told.failed.clone(), told.asks.len()) {
                told.told = now;
                new = true;
            }
        }
        new
    }

    /// Also what `other` was told of.
    pub fn merge(&mut self, other: Told) {
        for (id, theirs) in other.sessions {
            let ours = self.sessions.entry(id).or_default();
            if theirs.reply.as_ref().map(|r| r.at) > ours.reply.as_ref().map(|r| r.at) {
                ours.reply = theirs.reply;
            }
            // Its ids have no order: the side that told last knows the newer one.
            ours.failed = if theirs.told > ours.told {
                theirs.failed.or(ours.failed.take())
            } else {
                ours.failed.take().or(theirs.failed)
            };
            for ask in theirs.asks {
                if !ours.asks.contains(&ask) {
                    ours.asks.push(ask);
                }
            }
            ours.told = ours.told.max(theirs.told);
        }
    }

    /// Forgets requests that are closed (they cannot come back), and beyond
    /// [`MOST`] the oldest conversations that none of the `records` names. An
    /// open one is never forgotten: its last answer would be news again.
    pub fn prune(&mut self, records: &[Arc<Value>]) {
        // (Two panes may have one conversation.)
        let mut open: HashMap<&str, HashSet<&str>> = HashMap::new();
        for set in records {
            if let Some(session) = text(set, "session") {
                let asks = set["asks"].as_array().into_iter().flatten();
                let asks = asks.filter_map(|ask| text(ask, "request_id"));
                open.entry(session).or_default().extend(asks);
            }
        }
        for (session, asks) in &open {
            if let Some(told) = self.sessions.get_mut(*session) {
                told.asks.retain(|id| asks.contains(id.as_str()));
            }
        }
        let too_many = self.sessions.len().saturating_sub(MOST);
        if too_many == 0 {
            return;
        }
        let closed = self
            .sessions
            .iter()
            .filter(|(id, _)| !open.contains_key(id.as_str()));
        let mut closed: Vec<(u64, String)> = closed.map(|(id, s)| (s.told, id.clone())).collect();
        closed.sort();
        for (_, id) in closed.into_iter().take(too_many) {
            self.sessions.remove(&id);
        }
    }
}

fn reply_of(set: &Value) -> Option<Reply> {
    let reply = set.get("last_reply")?;
    Some(Reply {
        id: text(reply, "id")?.into(),
        at: reply.get("at").and_then(Value::as_u64).unwrap_or(0),
    })
}

fn failed_of(set: &Value) -> Option<&str> {
    text(set.get("failed_turn")?, "id")
}

impl From<News> for Item {
    fn from(news: News) -> Item {
        Item {
            session: news.session,
            what: news.what,
            id: news.id,
            at: news.at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::copy::tests::Temp;
    use super::super::fold::Fold;
    use super::*;

    fn fold(agents: &[(&str, Value)]) -> Fold {
        let records: Vec<Value> = agents
            .iter()
            .map(|(pane, set)| json!({ "rev": 1, "kind": "agent", "id": pane, "h": "0000000000000001", "set": set }))
            .collect();
        Fold::load(&json!({ "node_id": "n", "epoch": "e", "cursor": 1, "records": records }))
            .unwrap()
    }

    fn chat(session: &str, more: Value) -> Value {
        let mut set = json!({ "session": session, "asks": [] });
        for (k, v) in more.as_object().unwrap() {
            set[k] = v.clone();
        }
        set
    }

    fn ids(told: &Told, fold: &Fold) -> Vec<String> {
        told.news(fold.agents()).into_iter().map(|n| n.id).collect()
    }

    fn items(told: &Told, fold: &Fold) -> Vec<Item> {
        told.news(fold.agents())
            .into_iter()
            .map(Item::from)
            .collect()
    }

    #[test]
    fn an_answer_is_told_once_and_only_when_it_is_later() {
        let mut told = Told::new("n");
        let reply = |id: &str, at: u64| {
            fold(&[(
                "p",
                chat("s", json!({ "last_reply": { "id": id, "at": at } })),
            )])
        };
        let first = reply("m1", 1000);
        assert_eq!(
            ids(&told, &first),
            ["m1"],
            "a session the file does not name"
        );
        assert!(told.tell(&items(&told, &first)));
        assert!(ids(&told, &first).is_empty());
        assert_eq!(ids(&told, &reply("m2", 2000)), ["m2"]);
        // Rewound: an older answer is the newest again.
        assert!(ids(&told, &reply("m0", 500)).is_empty());
        assert!(ids(&told, &reply("m0", 1000)).is_empty());
        // The same answer read by another clock.
        assert!(ids(&told, &reply("m1", 9000)).is_empty());
    }

    #[test]
    fn a_failed_turn_and_a_request_are_told_once() {
        let mut told = Told::new("n");
        let both = fold(&[(
            "p",
            chat(
                "s",
                json!({ "failed_turn": { "id": "f1" }, "asks": [{ "request_id": "r1" }] }),
            ),
        )]);
        assert_eq!(ids(&told, &both), ["f1", "r1"]);
        told.tell(&items(&told, &both));
        assert!(ids(&told, &both).is_empty());
        let more = fold(&[(
            "p",
            chat(
                "s",
                json!({ "asks": [{ "request_id": "r1" }, { "request_id": "r2" }] }),
            ),
        )]);
        assert_eq!(ids(&told, &more), ["r2"]);
        told.prune(&records(&fold(&[("p", chat("s", json!({})))])));
        assert!(told.sessions["s"].asks.is_empty());
    }

    fn records(fold: &Fold) -> Vec<Arc<Value>> {
        fold.agents().map(|a| a.set.clone()).collect()
    }

    #[test]
    fn a_request_stays_told_while_one_of_two_panes_has_it() {
        let ask = json!({ "asks": [{ "request_id": "r1" }] });
        for (first, second) in [(ask.clone(), json!({})), (json!({}), ask)] {
            let both = fold(&[("p", chat("s", first)), ("q", chat("s", second))]);
            let mut told = Told::new("n");
            told.tell(&items(&told, &both));
            told.prune(&records(&both));
            assert!(ids(&told, &both).is_empty());
        }
    }

    #[test]
    fn open_conversations_are_never_forgotten_however_many() {
        let answer = |n: usize| json!({ "last_reply": { "id": format!("m{n}"), "at": 5 } });
        let chats: Vec<(String, Value)> = (0..MOST + 100)
            .map(|n| (format!("p{n}"), chat(&format!("s{n}"), answer(n))))
            .collect();
        let many: Vec<(&str, Value)> = chats.iter().map(|(p, v)| (p.as_str(), v.clone())).collect();
        let all = fold(&many);
        let mut told = Told::new("n");
        told.tell(&items(&told, &all));
        told.prune(&records(&all));
        assert!(ids(&told, &all).is_empty());

        // Closed ones go, and only as many as are too many, the oldest first.
        for (n, session) in told.sessions.values_mut().enumerate() {
            session.told = n as u64;
        }
        let some = fold(&many[..10]);
        told.prune(&records(&some));
        assert_eq!(told.sessions.len(), MOST);
        assert!(ids(&told, &some).is_empty());
        let newest = told.sessions.values().map(|s| s.told).max();
        assert_eq!(newest, Some(MOST as u64 + 99));
    }

    #[test]
    fn what_two_decks_told_is_put_together() {
        let item = |what, id: &str, at| Item {
            session: "s".into(),
            what,
            id: id.into(),
            at,
        };
        let (mut ours, mut theirs) = (Told::new("n"), Told::new("n"));
        ours.tell(&[
            item(What::Reply, "m1", Some(5)),
            item(What::Ask, "r1", None),
        ]);
        theirs.tell(&[
            item(What::Reply, "m2", Some(9)),
            item(What::Ask, "r2", None),
        ]);
        ours.merge(theirs);
        let set = json!({ "last_reply": { "id": "m2", "at": 9 },
                          "asks": [{ "request_id": "r1" }, { "request_id": "r2" }] });
        assert!(ids(&ours, &fold(&[("p", chat("s", set))])).is_empty());
    }

    #[test]
    fn a_new_node_tells_nothing_old() {
        let old =
            json!({ "last_reply": { "id": "m1", "at": 5 }, "asks": [{ "request_id": "r1" }] });
        let start = fold(&[
            ("p", chat("s", old)),
            ("q", chat("not-looked-up", json!({}))),
        ]);
        let told = Told::first("n", start.agents(), 1000);
        assert!(ids(&told, &start).is_empty());
        let reply = |at: u64| json!({ "last_reply": { "id": "m9", "at": at } });
        assert!(ids(&told, &fold(&[("q", chat("not-looked-up", reply(5)))])).is_empty());
        let later = 1001;
        assert_eq!(
            ids(&told, &fold(&[("q", chat("not-looked-up", reply(later)))])),
            ["m9"]
        );
        assert_eq!(
            ids(&told, &fold(&[("q", chat("came-later", reply(5)))])),
            ["m9"]
        );
    }

    #[test]
    fn news_says_whose_chat_it_is() {
        let worker = chat(
            "s",
            json!({ "started_by": "w1:p1", "asks": [{ "request_id": "r" }] }),
        );
        let news = Told::new("n").news(fold(&[("w1:p2", worker)]).agents());
        assert_eq!(news[0].started_by.as_deref(), Some("w1:p1"));
        assert_eq!((news[0].what, news[0].main), (What::Ask, false));
        let v = json!(news[0]);
        assert_eq!(v["what"], "ask");
    }

    #[test]
    fn what_is_away_is_not_told() {
        let mut away = fold(&[("p", chat("s", json!({ "asks": [{ "request_id": "r" }] })))]);
        let pane = json!({ "tab_id": "t", "agent_session": { "value": "s" } });
        for line in [
            json!({ "result": { "node_id": "n", "epoch": "e2", "mode": "reconcile" } }),
            json!({ "event": "deck.node.batch", "data": { "to": 1, "items": [
                { "rev": 1, "kind": "pane", "id": "p", "h": "1100000000000001", "set": pane },
                { "bucket": "00", "kind": "agent", "ids": [] }] } }),
        ] {
            away.line(&line).unwrap();
        }
        assert!(away.agents().next().unwrap().away);
        assert!(ids(&Told::new("n"), &away).is_empty());
    }

    #[test]
    fn the_newer_failure_wins_when_two_decks_are_put_together() {
        let failed = |id: &str, at: u64| {
            let session = Session {
                failed: Some(id.into()),
                told: at,
                ..Session::default()
            };
            let mut told = Told::new("n");
            told.sessions.insert("s".into(), session);
            told
        };
        for (ours, theirs) in [(1, 2), (2, 1)] {
            let mut both = failed(&format!("f{ours}"), ours);
            both.merge(failed(&format!("f{theirs}"), theirs));
            let session = &both.sessions["s"];
            assert_eq!((session.failed.as_deref(), session.told), (Some("f2"), 2));
        }
    }

    #[test]
    fn on_a_new_node_what_is_away_is_known_too() {
        let set = chat(
            "s",
            json!({ "last_reply": { "id": "m1", "at": 5 }, "failed_turn": { "id": "f1" },
                    "asks": [{ "request_id": "r1" }] }),
        );
        let record = |away: bool| json!({ "rev": 1, "kind": "agent", "id": "p", "h": "0000000000000001", "set": set, "away": away });
        let of = |away: bool| {
            let records = [record(away)];
            Fold::load(&json!({ "node_id": "n", "epoch": "e", "cursor": 1, "records": records }))
                .unwrap()
        };
        assert!(of(true).agents().next().unwrap().away);
        let told = Told::first("n", of(true).agents(), 1000);
        // Its host is back.
        assert!(ids(&told, &of(false)).is_empty());
    }

    #[test]
    fn the_file_is_read_back_and_one_that_does_not_fit_is_not_none() {
        let temp = Temp::new("told");
        assert!(Told::read(&temp.0).unwrap().is_none());
        let mut told = Told::new("n");
        let reply = fold(&[(
            "p",
            chat("s", json!({ "last_reply": { "id": "m", "at": 5 } })),
        )]);
        told.tell(&items(&told, &reply));
        told.write(&temp.0).unwrap();
        let again = Told::read(&temp.0).unwrap().unwrap();
        assert!(again.is_of("n") && !again.is_of("other"));
        assert!(ids(&again, &reply).is_empty());
        told.version = 2;
        told.write(&temp.0).unwrap();
        assert!(Told::read(&temp.0).unwrap().unwrap().is_lost());
        std::fs::write(temp.0.join(FILE), "{").unwrap();
        assert!(Told::read(&temp.0).unwrap().unwrap().is_lost());
        // There, but it cannot be read: that is not "none".
        std::fs::remove_file(temp.0.join(FILE)).unwrap();
        std::fs::create_dir(temp.0.join(FILE)).unwrap();
        assert!(Told::read(&temp.0).is_err());
    }
}
