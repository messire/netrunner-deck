//! A deck-server from before the node stream: its agents are listed every
//! 15 s, and only chats that wait for the user are read, one at a time, until
//! their request is known. Never all chats: the replay of all of them is what
//! the node stream is there to end.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde_json::{json, Value};

use super::copy::now_ms;
use super::fold::text;
use super::run::{backoff, Watchdog};
use super::{lock, Node, Request, State};
use crate::herdr::{HerdrError, How};

/// What such a server does not say of a chat that is not on screen: why a
/// login is refused, notes, models and commands, ids of answers.
pub const MISSING: &[&str] = &["auth", "notes", "models", "commands", "news"];

/// An agent of `deck.agent.list` as a record of the node stream.
fn record(agent: &Value) -> Option<(String, Value)> {
    let asks = agent["open_requests"].as_array().into_iter().flatten();
    let asks: Vec<Value> = asks
        .filter_map(Value::as_str)
        .map(|id| json!({ "request_id": id, "more": true }))
        .collect();
    let record = json!({
        "session": agent["session_id"],
        "connected": agent["connected"],
        "status": agent["status"],
        "model": agent["model"],
        "mode": agent["permission_mode"],
        "host": Value::Null,
        "main": agent["main"] == true,
        "started_by": agent["started_by"],
        "started_by_bot": agent["started_by_bot"],
        "failed": agent["failed"] == true,
        "asks": asks,
        "notes": [],
        "dirs": Value::Null,
    });
    Some((text(agent, "pane_id")?.to_string(), record))
}

/// A `can_use_tool` request as a record's ask.
fn ask(msg: &Value) -> Option<(&str, Value)> {
    let id = text(msg, "request_id").filter(|_| msg["type"] == "control_request")?;
    let request = &msg["request"];
    let mut ask = json!({
        "request_id": id,
        "tool": request["tool_name"],
        "title": request["title"],
        "input": request.get("input").cloned().unwrap_or_else(|| json!({})),
    });
    for (to, from) in [
        ("description", "description"),
        ("suggestions", "permission_suggestions"),
        ("tool_use_id", "tool_use_id"),
    ] {
        if let Some(value) = request.get(from).filter(|v| !v.is_null()) {
            ask[to] = value.clone();
        }
    }
    Some((id, ask))
}

impl State {
    pub(super) fn has_older(&mut self, agents: BTreeMap<String, Arc<Value>>) {
        let before = std::mem::replace(&mut self.older, agents);
        for (pane, agent) in &self.older {
            if before.get(pane) != Some(agent) {
                self.look_at.insert(pane.clone());
            }
        }
        let gone = before.into_keys().filter(|p| !self.older.contains_key(p));
        self.look_at.extend(gone);
    }
}

/// What reading a chat came to.
enum Read {
    /// All requests are known, or closed by now.
    Done,
    /// It spoke, and then nothing came any more: the replay is over, or the
    /// link stands still. These were not in it.
    Silent(HashSet<String>),
    /// It broke, or was still sending after [`super::Pace::longest`].
    Failed,
}

/// A chat to be read again.
#[derive(Clone, Copy, Default)]
struct Again {
    tries: u32,
    silent: u32,
    next: Option<Instant>,
}

/// Lists between two tries to read a chat, at most.
const MOST_LISTS: u32 = 16;
/// So often silent, a chat does not have the request.
const MOST_SILENT: u32 = 3;

impl Node {
    /// Until the server may be another one.
    pub(super) fn follow_older(&self) {
        // Not in what their chat says: not looked for again.
        let mut tried: HashSet<Request> = HashSet::new();
        let mut again: HashMap<String, Again> = HashMap::new();
        loop {
            if let Err(err) = self.list_older() {
                tracing::info!(server = %self.server, %err, "an older server is gone");
                self.pause(backoff(0));
                return;
            }
            {
                let state = lock(&self.state);
                tried.retain(|key| state.asks(key));
                again.retain(|pane, _| state.older.contains_key(pane));
            }
            for (pane, wanted) in self.unread(&tried) {
                if self.kicked() {
                    break;
                }
                let mut chat = again.get(&pane).copied().unwrap_or_default();
                if chat.next.is_some_and(|next| next > Instant::now()) {
                    continue;
                }
                match self.read_requests(&pane, wanted) {
                    Read::Done => {
                        again.remove(&pane);
                        continue;
                    }
                    Read::Silent(requests) => {
                        chat.silent += 1;
                        if chat.silent >= MOST_SILENT {
                            again.remove(&pane);
                            tried.extend(requests.into_iter().map(|r| (pane.clone(), r)));
                            continue;
                        }
                    }
                    Read::Failed => {}
                }
                let lists = (1 << chat.tries.min(10)).min(MOST_LISTS);
                chat.next = Some(Instant::now() + self.pace.poll * lists);
                chat.tries += 1;
                again.insert(pane, chat);
            }
            if self.pause(self.pace.poll) {
                return;
            }
        }
    }

    /// What the server says of all its chats now.
    fn list_older(&self) -> Result<(), HerdrError> {
        let asked = Instant::now();
        let list = match self.wire.call("deck.agent.list", json!({}), How::default()) {
            // Older than its headless chats.
            Err(HerdrError::Api { .. }) => Value::Null,
            list => list?,
        };
        let agents = list["agents"].as_array().into_iter().flatten();
        let agents: BTreeMap<String, Arc<Value>> = agents
            .filter_map(record)
            .map(|(pane, record)| (pane, Arc::new(record)))
            .collect();
        {
            let mut state = lock(&self.state);
            state.has_older(agents);
            // What was answered later may not be in this list yet.
            state.unhide(|answered| answered.at < asked);
            state.as_of = Some(now_ms());
            state.sweep();
        }
        self.ring();
        Ok(())
    }

    /// Open requests nobody has read, by pane.
    fn unread(&self, tried: &HashSet<Request>) -> BTreeMap<String, HashSet<String>> {
        let state = lock(&self.state);
        let mut unread: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        for (pane, agent) in &state.older {
            for ask in agent["asks"].as_array().into_iter().flatten() {
                let Some(id) = text(ask, "request_id") else {
                    continue;
                };
                let key = (pane.clone(), id.to_string());
                if !tried.contains(&key) && !state.inputs.contains_key(&key) {
                    unread.entry(key.0).or_default().insert(key.1);
                }
            }
        }
        unread
    }

    /// Follows one chat until all `wanted` have come. A long replay on a slow
    /// link takes its time: the other chats are listed meanwhile, from another
    /// thread. (While a line waits here the server sends no more of the lane,
    /// so the list would not come.)
    fn read_requests(&self, pane: &str, wanted: HashSet<String>) -> Read {
        let Some(cancel) = self.leash.next() else {
            return Read::Failed;
        };
        let dog = Watchdog::new(cancel.clone(), self.pace.read);
        let started = Instant::now();
        let wanted = Mutex::new(wanted);
        let params = json!({ "pane_id": pane });
        let take = |line: Value| {
            let found = line.pointer("/data/msg").and_then(ask);
            let mut wanted = lock(&wanted);
            if let Some((id, ask)) = found.filter(|(id, _)| wanted.contains(*id)) {
                wanted.remove(id);
                lock(&self.state).has_input((pane.into(), id.into()), ask);
                self.ring();
            }
            !wanted.is_empty() && started.elapsed() < self.pace.longest
        };
        let list = || {
            if let Err(err) = self.list_older() {
                // (When the server is gone the stream ends too.)
                tracing::debug!(server = %self.server, %err, "no list while a chat is read");
                return;
            }
            let mut wanted = lock(&wanted);
            let state = lock(&self.state);
            wanted.retain(|id| state.asks(&(pane.into(), id.clone())));
            if wanted.is_empty() {
                cancel.cancel();
            }
        };
        let result = std::thread::scope(|scope| {
            let (reading, over) = channel::<()>();
            scope.spawn(move || {
                while over.recv_timeout(self.pace.poll) == Err(RecvTimeoutError::Timeout) {
                    list();
                }
            });
            let result = self
                .wire
                .stream("deck.agent.subscribe", params, &cancel, &mut |line| {
                    dog.line(|| take(line))
                });
            drop(reading);
            result
        });
        let wanted = wanted.into_inner().unwrap_or_else(PoisonError::into_inner);
        if wanted.is_empty() {
            return Read::Done;
        }
        if dog.fired() && dog.heard() {
            return Read::Silent(wanted);
        }
        let err = result.err().map(|err| err.to_string());
        tracing::debug!(server = %self.server, ?err, "a chat of an older server was not read to its end");
        Read::Failed
    }
}
