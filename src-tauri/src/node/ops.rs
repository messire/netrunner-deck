//! Commands for a chat (docs/adr/0017-node-sync.md, "Commands that must not
//! run twice"). Deck sends each once. When the answer does not come it asks
//! the server what became of the command, and says so when nobody knows.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use super::fold::text;
use super::{lock, Node, State, Way};
use crate::herdr::{HerdrError, How};

const METHODS: &[&str] = &[
    "send",
    "respond",
    "interrupt",
    "set",
    "resume",
    "rewind",
    "restart",
];

/// What the user has to know of a command.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    Ok {
        result: Value,
    },
    /// Certainly nothing happened.
    Refused {
        error: String,
    },
    /// It may have been done: only the chat shows it.
    NotConfirmed {
        error: String,
    },
}

fn refused(error: impl ToString) -> Outcome {
    let error = error.to_string();
    Outcome::Refused { error }
}

fn not_confirmed(error: impl ToString) -> Outcome {
    let error = error.to_string();
    Outcome::NotConfirmed { error }
}

fn new_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let random = || RandomState::new().build_hasher().finish();
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("deck-{:016x}{:016x}-{n}", random(), random())
}

/// Whether the command never left: there was no server to give it to.
fn never_sent(err: &HerdrError) -> bool {
    matches!(err, HerdrError::Connect { source, .. }
        if source.kind() != std::io::ErrorKind::ConnectionAborted)
}

/// A message that is on its way to a pane, until this is dropped.
struct Sending<'a> {
    node: &'a Node,
    pane: &'a str,
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        let mut sending = lock(&self.node.sending);
        if let Some(at) = sending.iter().position(|p| p == self.pane) {
            sending.swap_remove(at);
        }
        self.node.sent_one.notify_all();
    }
}

/// A command as the server notes it.
struct Op {
    id: String,
    epoch: String,
    ops: u64,
}

impl Op {
    fn params(&self) -> Value {
        json!({ "id": self.id, "epoch": self.epoch, "ops": self.ops })
    }
}

impl State {
    /// Only a request that is certainly open now, and that was seen whole.
    fn may_answer(&self, key: &super::Request) -> Result<(), &'static str> {
        if self.way == Way::Older {
            return Ok(());
        }
        if !self.fold.live() {
            return Err("what is shown is not up to date yet");
        }
        let agent = self.fold.agent(&key.0).ok_or("this chat is closed")?;
        if agent.away {
            return Err("this chat has not come back yet");
        }
        let ask = agent.asks().find(|(id, _)| *id == key.1);
        let (_, ask) = ask
            .filter(|_| !self.answered.contains_key(key))
            .ok_or("this request is answered already")?;
        let whole = ask.get("input").is_some() || self.inputs.contains_key(key);
        whole.then_some(()).ok_or("this request is not read yet")
    }
}

impl Node {
    fn sends<'a>(&'a self, pane: &'a str) -> Sending<'a> {
        lock(&self.sending).push(pane.into());
        Sending { node: self, pane }
    }

    /// An interrupt is more urgent than a message and would overtake it. While
    /// the chat is at rest it can only be for the message on its way, so it goes
    /// after that; else it would stop nothing, and the message would run.
    fn waits_for_the_message(&self, pane: &str) {
        let idle = || {
            let state = lock(&self.state);
            let agent = state.fold.agent(pane);
            agent.is_some_and(|a| text(a.set, "status") == Some("idle"))
        };
        let mut sending = lock(&self.sending);
        // (A turn that begins meanwhile is not to wait for: looked at twice a second.)
        while sending.iter().any(|p| p == pane) && !self.leash.ended() {
            drop(sending);
            if !idle() {
                return;
            }
            sending = lock(&self.sending);
            if sending.iter().any(|p| p == pane) {
                let half = Duration::from_millis(500);
                let woken = self.sent_one.wait_timeout(sending, half);
                sending = woken.unwrap_or_else(PoisonError::into_inner).0;
            }
        }
    }

    /// `deck.agent.<method>` for a pane, once. Blocks until its outcome is
    /// known, or that it will not be.
    pub fn command(&self, pane: &str, method: &str, params: Value) -> Outcome {
        if !METHODS.contains(&method) {
            return refused(format!("unknown agent method {method}"));
        }
        let mut params = match params {
            Value::Null => json!({}),
            Value::Object(_) => params,
            _ => return refused("the params are not an object"),
        };
        params["pane_id"] = json!(pane);
        let _sending = matches!(method, "send" | "rewind").then(|| self.sends(pane));
        if method == "interrupt" {
            self.waits_for_the_message(pane);
        }
        let answers = text(&params, "request_id")
            .filter(|_| method == "respond")
            .map(|id| (pane.to_string(), id.to_string()));
        let op = {
            let state = lock(&self.state);
            if let Some(Err(why)) = answers.as_ref().map(|key| state.may_answer(key)) {
                return refused(why);
            }
            let epoch = state.epoch.clone().filter(|_| state.notes_ops);
            epoch.map(|epoch| Op {
                id: new_id(),
                epoch,
                ops: state.ops,
            })
        };
        if let Some(op) = &op {
            params["op"] = op.params();
        }
        let name = format!("deck.agent.{method}");
        let outcome = match (self.wire.call(&name, params, How::default()), op) {
            (Ok(result), _) => Outcome::Ok { result },
            (Err(err @ HerdrError::Api { .. }), _) => refused(err),
            (Err(err), _) if never_sent(&err) => refused(err),
            (Err(err), None) => not_confirmed(err),
            (Err(err), Some(op)) => self.became_of(&op, &err),
        };
        if let Outcome::Ok { result } = &outcome {
            let mut state = lock(&self.state);
            state.saw_ops(result);
            let older = (state.way == Way::Older).then_some(u64::MAX);
            let until = result["rev"].as_u64().or(older);
            if let Some((key, until)) = answers.zip(until) {
                // Hidden until the record says it itself.
                state.hide(key, until);
            }
            drop(state);
            self.ring();
        }
        outcome
    }

    /// What became of a message the server took, by its uuid: `{state,
    /// written}`. `None`: the server or the agent's host is of an older build
    /// and cannot say.
    pub fn fate(&self, pane: &str, uuid: &str) -> Result<Option<Value>, HerdrError> {
        let params = json!({ "pane_id": pane, "uuid": uuid });
        match self.wire.call("deck.agent.op", params, How::default()) {
            Ok(reply) => Ok(reply.get("written").is_some().then_some(reply)),
            Err(HerdrError::Api { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// The link broke before the answer: asks until the server is back.
    fn became_of(&self, op: &Op, broke: &HerdrError) -> Outcome {
        let until = Instant::now() + self.pace.confirm;
        let mut pause = Duration::from_millis(500).min(self.pace.confirm / 8);
        while !self.leash.ended() {
            match self.wire.call("deck.agent.op", op.params(), How::default()) {
                Ok(reply) => {
                    lock(&self.state).saw_ops(&reply);
                    match text(&reply, "state") {
                        Some("done") => {
                            return match reply.get("error") {
                                Some(error) => refused(text(error, "message").unwrap_or("refused")),
                                None => Outcome::Ok {
                                    result: reply["result"].clone(),
                                },
                            }
                        }
                        Some("refused") => return refused("the command did not reach the server"),
                        Some("running") => {}
                        _ => return not_confirmed(broke),
                    }
                }
                // Started again since: it does not know what the old one did.
                Err(HerdrError::Api { .. }) => return not_confirmed(broke),
                Err(_) => {}
            }
            if Instant::now() + pause > until {
                break;
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(8));
        }
        not_confirmed(broke)
    }
}
