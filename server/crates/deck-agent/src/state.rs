//! What the node stream says of one agent (docs/adr/0017-node-sync.md):
//! its open requests, its directories, its newest reply and the record
//! made of them. Everything here is the same again after a server restart
//! and a replay by the host, so an equal chat gives an equal hash.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

use crate::{msg_type, permission_request_id, subtype, Status, INIT_REQUEST_ID};

/// An open request carries its input up to this size; a longer one is asked
/// for (`deck.agent.ask`).
pub const ASK_MAX_BYTES: usize = 16 * 1024;
/// A note shows why a turn failed, not a whole reply.
const NOTE_MAX_CHARS: usize = 2000;

/// The first `n` bytes of the hash of `parts`, as hex.
pub(crate) fn hash_hex(parts: &[&str], n: usize) -> String {
    let mut sha = Sha256::new();
    for part in parts {
        sha.update(part.as_bytes());
        sha.update([0]);
    }
    let hash = sha.finalize();
    hash[..n].iter().map(|b| format!("{b:02x}")).collect()
}

/// What one assistant message (or one block of it) says.
#[derive(Debug, PartialEq, Eq)]
pub struct Said<'a> {
    /// The message's id: each of its blocks comes as an event, and stands in
    /// the transcript, by itself.
    pub id: &'a str,
    pub text: bool,
    /// It calls a tool, so none of its blocks is a reply.
    pub calls: bool,
}

/// The one rule for "a reply": words of the assistant in the main
/// conversation, in a message that calls no tool. For the lines of a
/// transcript and for live events alike; `None` for anything else, also for
/// what Claude Code writes itself in the assistant's place when the API
/// failed: that is told by the turn that failed.
pub fn said(msg: &Value) -> Option<Said<'_>> {
    let model = msg.pointer("/message/model").and_then(Value::as_str);
    let failure = msg.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
        || msg.get("error").is_some_and(|e| !e.is_null())
        || model == Some("<synthetic>");
    spoken(msg).filter(|_| !failure)
}

/// [`said`], the words about a failure of the API too: an owner that asks
/// for a worker's last words is to read them.
pub(crate) fn spoken(msg: &Value) -> Option<Said<'_>> {
    if msg_type(msg) != "assistant"
        || msg.get("isSidechain").and_then(Value::as_bool) == Some(true)
        || msg.get("parent_tool_use_id").is_some_and(Value::is_string)
    {
        return None;
    }
    let message = msg.get("message")?;
    let blocks = message.get("content").and_then(Value::as_array)?;
    Some(Said {
        id: message.get("id").and_then(Value::as_str).unwrap_or(""),
        text: blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .any(|t| !t.trim().is_empty()),
        calls: message.get("stop_reason").and_then(Value::as_str) == Some("tool_use")
            || blocks
                .iter()
                .any(|b| b["type"].as_str() == Some("tool_use")),
    })
}

/// The newest reply of a conversation: its `message.id`, and when its last
/// words came (unix ms).
#[derive(Debug, Clone, Eq)]
pub struct Reply {
    pub id: String,
    pub at: u64,
}

/// The id says which reply it is. The time depends on whose clock was read.
impl PartialEq for Reply {
    fn eq(&self, other: &Reply) -> bool {
        self.id == other.id
    }
}

impl Reply {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "at": self.at })
    }

    pub fn from_json(v: &Value) -> Option<Reply> {
        Some(Reply {
            id: v.get("id")?.as_str()?.to_string(),
            at: v.get("at").and_then(Value::as_u64).unwrap_or(0),
        })
    }
}

/// Finds the newest reply in the live events of a conversation. A message is
/// known to call no tool only when a later one, or the turn's end, came.
#[derive(Debug, Default, Clone)]
pub(crate) struct Replies {
    /// The message that may still turn out to call a tool, and the reply
    /// before it.
    last: Option<Reply>,
    before: Option<Reply>,
    /// The message that called one.
    calls: String,
}

impl Replies {
    pub(crate) fn observe(&mut self, msg: &Value, now_ms: u64) {
        let Some(said) = said(msg).filter(|s| !s.id.is_empty()) else {
            return;
        };
        if said.calls {
            self.calls = said.id.to_string();
            if self.last.as_ref().is_some_and(|r| r.id == said.id) {
                self.last = self.before.take();
            }
        } else if said.text && self.calls != said.id {
            let reply = Reply {
                id: said.id.to_string(),
                at: now_ms,
            };
            if self.last.as_ref() != Some(&reply) {
                self.before = self.last.take();
            }
            self.last = Some(reply);
        }
    }

    /// The turn is over: its reply, if it had one.
    pub(crate) fn take(&mut self) -> Option<Reply> {
        std::mem::take(self).last
    }
}

/// An open request as the record carries it.
#[derive(Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: String,
    record: Value,
}

impl Ask {
    /// From a `can_use_tool` request.
    pub fn of(msg: &Value) -> Option<Ask> {
        let mut record = Ask::whole(msg)?;
        let size = ["input", "suggestions"]
            .iter()
            .filter_map(|k| record.get(*k))
            .map(|v| v.to_string().len())
            .sum::<usize>();
        if size > ASK_MAX_BYTES {
            let fields = record.as_object_mut()?;
            fields.remove("input");
            fields.remove("suggestions");
            fields.insert("more".into(), json!(true));
        }
        Some(Ask {
            id: permission_request_id(msg)?.to_string(),
            record,
        })
    }

    pub fn tool(&self) -> &str {
        self.record["tool"].as_str().unwrap_or("a tool")
    }

    /// The same whatever its size (`deck.agent.ask`).
    pub fn whole(msg: &Value) -> Option<Value> {
        let id = permission_request_id(msg)?;
        let request = msg.get("request")?;
        let mut ask = json!({
            "request_id": id,
            "tool": request.get("tool_name"),
            "title": request.get("title"),
            "input": request.get("input").cloned().unwrap_or_else(|| json!({})),
        });
        for (key, from) in [
            ("description", "description"),
            ("suggestions", "permission_suggestions"),
            ("tool_use_id", "tool_use_id"),
        ] {
            let said = request.get(from).filter(|v| match v {
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                _ => false,
            });
            if let Some(v) = said {
                ask[key] = v.clone();
            }
        }
        Some(ask)
    }
}

/// A list the chat offers (slash commands, models), known by its content:
/// most sessions of a node have the same ones.
#[derive(Debug, PartialEq, Eq)]
pub struct Directory {
    pub hash: String,
    kind: &'static str,
    items: Value,
}

static DIRECTORIES: Mutex<Option<HashMap<String, Weak<Directory>>>> = Mutex::new(None);

impl Directory {
    fn new(kind: &'static str, list: &[Value], keys: [&str; 3]) -> Arc<Directory> {
        let items: Value = list
            .iter()
            .filter_map(|item| {
                let text = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("");
                // (`init` lists the bare names.)
                let name = item.as_str().unwrap_or_else(|| text(keys[0]));
                (!name.is_empty()).then(
                    || json!({ keys[0]: name, keys[1]: text(keys[1]), keys[2]: text(keys[2]) }),
                )
            })
            .collect();
        let hash = hash_hex(&[kind, &items.to_string()], 8);
        let mut known = DIRECTORIES.lock().unwrap_or_else(PoisonError::into_inner);
        let known = known.get_or_insert_with(HashMap::new);
        if let Some(same) = known.get(&hash).and_then(Weak::upgrade) {
            return same;
        }
        known.retain(|_, d| d.strong_count() > 0);
        let new = Arc::new(Directory {
            hash: hash.clone(),
            kind,
            items,
        });
        known.insert(hash, Arc::downgrade(&new));
        new
    }

    /// The one with this hash, while an agent has it.
    pub fn find(hash: &str) -> Option<Arc<Directory>> {
        let known = DIRECTORIES.lock().unwrap_or_else(PoisonError::into_inner);
        known.as_ref()?.get(hash)?.upgrade()
    }

    pub fn to_json(&self) -> Value {
        json!({ "hash": self.hash, "kind": self.kind, "items": self.items })
    }
}

/// What costs time to read out of an event (copies, hashes): made before the
/// lock under which the event is applied.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    pub(crate) ask: Option<Arc<Ask>>,
    pub(crate) commands: Option<Arc<Directory>>,
    /// Only `init`'s names: they say less than a list that is known.
    pub(crate) names_only: bool,
    pub(crate) models: Option<Arc<Directory>>,
}

impl Facts {
    pub fn of(msg: &Value) -> Facts {
        const COMMAND: [&str; 3] = ["name", "description", "argumentHint"];
        const MODEL: [&str; 3] = ["value", "displayName", "description"];
        let commands = |v: Option<&Value>| {
            v.and_then(Value::as_array)
                .map(|l| Directory::new("commands", l, COMMAND))
        };
        let mut facts = Facts::default();
        match (msg_type(msg), subtype(msg)) {
            ("control_request", _) => facts.ask = Ask::of(msg).map(Arc::new),
            ("system", "commands_changed") => facts.commands = commands(msg.get("commands")),
            ("system", "init") => {
                facts.names_only = true;
                facts.commands = commands(msg.get("slash_commands"));
            }
            ("control_response", _) if answers_initialize(msg) => {
                facts.commands = commands(msg.pointer("/response/response/commands"));
                facts.models = msg
                    .pointer("/response/response/models")
                    .and_then(Value::as_array)
                    .map(|l| Directory::new("models", l, MODEL));
            }
            _ => {}
        }
        facts
    }
}

pub(crate) fn answers_initialize(msg: &Value) -> bool {
    msg_type(msg) == "control_response"
        && msg.pointer("/response/request_id").and_then(Value::as_str) == Some(INIT_REQUEST_ID)
}

/// Whether an event says that `claude` has no usable login (`Some(true)`) or
/// that it has one again.
pub fn login_refused(msg: &Value) -> Option<bool> {
    match msg_type(msg) {
        "assistant" => (msg.get("error").and_then(Value::as_str) == Some("authentication_failed"))
            .then_some(true),
        "control_response" if answers_initialize(msg) => {
            let account = msg.pointer("/response/response/account")?.as_object()?;
            let text = |k: &str| account.get(k).and_then(Value::as_str).unwrap_or("");
            Some(
                text("tokenSource") == "none"
                    && text("email").is_empty()
                    && text("apiKeySource").is_empty(),
            )
        }
        "result" => turn_error(msg).is_none().then_some(false),
        "deck_host" => {
            (msg.get("state").and_then(Value::as_str) == Some("running")).then_some(false)
        }
        _ => None,
    }
}

/// Why the turn of this `result` failed; `None` when it did not.
pub fn turn_error(msg: &Value) -> Option<String> {
    let kind = subtype(msg);
    let failed = msg.get("is_error").and_then(Value::as_bool) == Some(true)
        || !(kind.is_empty() || kind == "success");
    if msg_type(msg) != "result" || !failed {
        return None;
    }
    let text = msg
        .get("result")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or(kind);
    Some(text.chars().take(NOTE_MAX_CHARS).collect())
}

/// One agent's record, without its text: made under the registry's lock,
/// written out by whoever sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentState {
    pub session: Option<String>,
    pub connected: bool,
    pub status: Status,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub host: (&'static str, Option<String>),
    pub auth: Option<String>,
    pub main: bool,
    pub started_by: Option<String>,
    pub started_by_bot: Option<Value>,
    pub failed: bool,
    pub asks: Vec<Arc<Ask>>,
    pub error: Option<String>,
    pub commands: Option<Arc<Directory>>,
    pub models: Option<Arc<Directory>>,
    pub last_reply: Option<Reply>,
    pub failed_turn: Option<String>,
}

impl AgentState {
    pub fn to_json(&self) -> Map<String, Value> {
        let hash = |d: &Option<Arc<Directory>>| d.as_ref().map(|d| d.hash.clone());
        let notes: Vec<Value> = self
            .error
            .iter()
            .map(|text| json!({ "kind": "error", "text": text }))
            .collect();
        let mut v = json!({
            "session": self.session,
            "connected": self.connected,
            "status": self.status.as_str(),
            "model": self.model,
            "mode": self.mode,
            "host": { "state": self.host.0, "detail": self.host.1 },
            "main": self.main,
            "started_by": self.started_by,
            "started_by_bot": self.started_by_bot,
            "failed": self.failed,
            "asks": self.asks.iter().map(|a| &a.record).collect::<Vec<_>>(),
            "notes": notes,
            "dirs": { "commands": hash(&self.commands), "models": hash(&self.models) },
        });
        if let Some(id) = &self.auth {
            v["auth"] = json!({ "id": id });
        }
        if let Some(reply) = &self.last_reply {
            v["last_reply"] = reply.to_json();
        }
        if let Some(id) = &self.failed_turn {
            v["failed_turn"] = json!({ "id": id });
        }
        match v {
            Value::Object(fields) => fields,
            _ => unreachable!("built as an object"),
        }
    }
}
