//! `deck.construct.*`: the bots of this node (ADR 0013, docs/constructs.md).
//! The engine is `deck_constructs`; this gives it what only the server has:
//! Claude on the machine's subscription, the workers' limit, KEY VAULT and
//! the GitHub sign-in. The bots live next to the server's socket in
//! `constructs/`, outside every pane and chat.
//!
//! Beside the engine's methods, the way to other nodes (`relay`):
//! * `deck.construct.list {relay: true}` from Deck also gives `relays`: what
//!   agents here want of other nodes;
//! * `deck.construct.relay.take {relay_id, deck}`, `.relay.answer {relay_id,
//!   result | error}`: Deck did it;
//! * `deck.construct.relay.ask {node, method, params, wait_s}`: an agent asks;
//! * `deck.construct.nodes {nodes?}`: Deck tells, an agent reads, which nodes
//!   there are and what each can run.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_constructs::{AskError, Engine, Host, Relay};
use serde_json::{json, Value};

const PREFIX: &str = "deck.construct.";
/// Claude has this long for one event.
const ANSWER_WITHIN: Duration = Duration::from_secs(600);

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
/// Why there is no engine (yet).
static WHY_NOT: Mutex<String> = Mutex::new(String::new());
static ASKING: AtomicUsize = AtomicUsize::new(0);
static STOPPING: AtomicBool = AtomicBool::new(false);

fn relay() -> &'static Relay {
    static RELAY: OnceLock<Relay> = OnceLock::new();
    RELAY.get_or_init(Relay::default)
}

/// Bots' calls of Claude that run now.
pub(crate) fn asking() -> usize {
    ASKING.load(Ordering::Relaxed)
}

struct Server;

struct Counted;
impl Counted {
    fn new() -> Counted {
        ASKING.fetch_add(1, Ordering::Relaxed);
        Counted
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        ASKING.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Host for Server {
    fn now_ms(&self) -> u64 {
        deck_accounts::now_ms()
    }

    fn secret(&self, from: &str) -> Result<String, String> {
        match from.strip_prefix("vault:") {
            Some(name) => deck_accounts::secrets::value(name),
            None => deck_accounts::machine::github().token(),
        }
    }

    fn may_ask(&self) -> Result<(), AskError> {
        if crate::api::ask::claude().is_none() {
            return Err(AskError::Failed("Claude Code is not on this node".into()));
        }
        crate::api::agent::worker_slot().map_err(|_| AskError::Later {
            reason: "every worker slot of this server is taken".into(),
            until_ms: None,
        })
    }

    fn ask(
        &self,
        system: &str,
        prompt: &str,
        model: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<String, AskError> {
        let _slot = Counted::new();
        crate::api::ask::claude_answers(system, prompt, model, ANSWER_WITHIN, stop)
    }
}

fn owner() -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| {
            deck_accounts::home_dir()
                .and_then(|h| Some(h.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "user".into())
        })
}

/// Called once when deck-server starts: the bots go on where they were.
pub(crate) fn start() {
    let root = crate::api::socket_path().with_file_name("constructs");
    let spawned = std::thread::Builder::new()
        .name("deck-constructs".into())
        .spawn(move || {
            // A live update starts the new server before the old one is gone:
            // the folder's lock says when it is.
            let engine = loop {
                match Engine::open(&root, &owner(), Arc::new(Server)) {
                    Ok(e) => break e,
                    Err(why) => {
                        tracing::warn!(%why, "constructs");
                        *WHY_NOT.lock().unwrap_or_else(PoisonError::into_inner) = why;
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
            };
            let engine = ENGINE.get_or_init(|| engine);
            while !STOPPING.load(Ordering::Relaxed) {
                engine.tick(deck_accounts::now_ms());
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "constructs do not run");
    }
}

/// The server ends: no program of a bot stays behind.
pub(crate) fn stop() {
    STOPPING.store(true, Ordering::Relaxed);
    if let Some(engine) = ENGINE.get() {
        engine.shutdown();
    }
}

type Answer = Result<Value, (String, String)>;

fn answer(method: &str, params: &Value) -> Answer {
    let own = |(code, why): deck_constructs::Refusal| (code.to_string(), why);
    let id = params.get("relay_id").and_then(Value::as_u64).unwrap_or(0);
    let word = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or("");
    match method {
        "relay.ask" => {
            let wait = params.get("wait_s").and_then(Value::as_u64).unwrap_or(60);
            return relay().ask(
                word("node"),
                word("method"),
                params.get("params").cloned().unwrap_or(json!({})),
                Duration::from_secs(wait.min(600)),
            );
        }
        "relay.take" => return Ok(json!({ "taken": relay().take(id, word("deck")) })),
        "relay.answer" => {
            let result = match params.get("error").filter(|e| e.is_object()) {
                Some(e) => Err((
                    e["code"].as_str().unwrap_or("failed").to_string(),
                    e["message"]
                        .as_str()
                        .unwrap_or("it failed there")
                        .to_string(),
                )),
                None => Ok(params.get("result").cloned().unwrap_or(Value::Null)),
            };
            return Ok(json!({ "known": relay().answer(id, result) }));
        }
        "nodes" => {
            if let Some(nodes) = params.get("nodes").filter(|n| n.is_array()) {
                relay().set_nodes(nodes.clone());
                return Ok(json!({}));
            }
            return relay().nodes().map(|n| json!({ "nodes": n })).map_err(own);
        }
        _ => {}
    }
    let engine = ENGINE.get().ok_or_else(|| {
        let why = WHY_NOT.lock().unwrap_or_else(PoisonError::into_inner);
        let why = if why.is_empty() {
            "the bots of this server are starting"
        } else {
            &why
        };
        ("not_ready".to_string(), why.to_string())
    })?;
    let mut result = engine.call(method, params).map_err(own)?;
    if method == "list" && params.get("relay").and_then(Value::as_bool) == Some(true) {
        result["relays"] = json!(relay().waiting());
    }
    Ok(result)
}

/// The reply line for a `deck.construct.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let params = request.get("params").cloned().unwrap_or(json!({}));
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    Some(
        match answer(method, &params) {
            Ok(r) => json!({ "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}
