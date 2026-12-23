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

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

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

/// The program's name as it can be started here.
fn claude() -> Option<&'static str> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    names
        .iter()
        .copied()
        .find(|n| deck_constructs::run::has_program(n, Path::new("")))
}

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
        if claude().is_none() {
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
        let failed = |e: String| AskError::Failed(e);
        let _slot = Counted::new();
        // An empty folder: no project's CLAUDE.md, settings or files.
        let dir = crate::api::socket_path().with_file_name("construct-ask");
        std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
        let program = claude().ok_or_else(|| failed("Claude Code is not on this node".into()))?;
        let mut command = crate::noninteractive_process::command(program);
        command
            .args(["-p", "--tools", "", "--strict-mcp-config"])
            .args(["--disable-slash-commands", "--no-session-persistence"])
            .args(["--setting-sources", "", "--output-format", "stream-json"])
            .args(["--verbose", "--system-prompt", system])
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_remove(crate::HERDR_ENV_VAR)
            .env_remove(crate::api::SOCKET_PATH_ENV_VAR);
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            command.args(["--model", m]);
        }
        // Subscription only: no API key or other provider to fall back to.
        for var in deck_agent::meter::PROVIDER_ENV {
            command.env_remove(var);
        }
        let mut child = command
            .spawn()
            .map_err(|e| failed(format!("claude: {e}")))?;
        let (mut stdin, stdout, mut stderr) = (
            child.stdin.take().expect("piped"),
            child.stdout.take().expect("piped"),
            child.stderr.take().expect("piped"),
        );
        let text = prompt.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if tx.send(v).is_err() {
                        return;
                    }
                }
            }
        });
        let until = Instant::now() + ANSWER_WITHIN;
        let mut limited = None;
        let mut result = None;
        let cut = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(v) => {
                    if let Some(at) = deck_agent::meter::limit_reached(&v) {
                        limited = Some(at.or(limited.flatten()));
                    }
                    if v["type"] == "result" {
                        result = Some(v);
                        break None;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
                Err(_) if stop.load(Ordering::Relaxed) => break Some("stopped"),
                Err(_) if Instant::now() > until => break Some("no answer within 10 minutes"),
                Err(_) => {}
            }
        };
        if result.is_none() || cut.is_some() {
            let _ = child.kill();
        }
        let _ = child.wait();
        if let Some(why) = cut {
            return Err(failed(why.into()));
        }
        if let Some(at) = limited {
            return Err(AskError::Later {
                reason: "the account's usage limit is reached".into(),
                until_ms: at.map(|s| s.saturating_mul(1000)),
            });
        }
        let Some(r) = result else {
            let said = errors.join().unwrap_or_default();
            let last = said.lines().last().unwrap_or("it ended without an answer");
            return Err(failed(last.chars().take(300).collect()));
        };
        let text = r["result"].as_str().unwrap_or("").to_string();
        if r["is_error"].as_bool() == Some(true) {
            let why: String = text.chars().take(300).collect();
            return Err(failed(if why.is_empty() {
                "it ended on an error".into()
            } else {
                why
            }));
        }
        Ok(text)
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
