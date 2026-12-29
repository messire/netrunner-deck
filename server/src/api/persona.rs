//! `deck.persona.*`: how a messenger's bot sounds (ADR 0015). A plugin that
//! sends as a bot names the bot in its manifest:
//!
//! ```toml
//! [deck.persona]
//! group = "my.bot"           # plugins of one bot share one persona
//! title = "My bot"
//! preview = ["node", "preview.mjs"]
//! agents = "Told to agents after `instead` while the persona is on."
//! ```
//!
//! The server keeps the switch and the text; the plugin applies them to what
//! it sends. No agent's prompt changes.
//!
//! * `deck.persona.list` → `{personas: [{group, title, plugins, enabled,
//!   text, preview, failure}]}`; `failure` is `{at_ms, why}` of the last
//!   message that went out plain, or in part, as its style failed, until one succeeds.
//! * `deck.persona.get {group}` → `{enabled, text, state_dir, config_dirs}`; a
//!   plugin asks before each message, so a change holds for the next one.
//!   `state_dir` is a folder that all programs of the bot share, `config_dirs`
//!   are the config folders of its plugins.
//! * `deck.persona.set {group, enabled?, text?}` → as `get`.
//! * `deck.persona.preview {group, text, message, scene?}` → what the
//!   plugin's `preview` program answers: `{text, message, scene}` as JSON on
//!   its standard input, one JSON object on its output. Nothing is saved or
//!   sent. The server does not know what the scenes mean.
//! * `deck.persona.report {group, error?}`: how the last styling went.
//!
//! Settings: `<config>/personas.json`, for every deck-server of the machine.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::thread_spawn::spawn_named;

const PREFIX: &str = "deck.persona.";
const PREVIEW_WITHIN: Duration = Duration::from_secs(40);

#[derive(Clone, Default, Serialize, Deserialize)]
struct Persona {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    text: String,
}

impl Persona {
    /// Switched on without a text it is as good as off.
    fn works(&self) -> bool {
        self.enabled && !self.text.trim().is_empty()
    }
}

#[derive(Clone, Default, Deserialize)]
struct Declared {
    group: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    preview: Vec<String>,
    #[serde(default)]
    agents: String,
}

fn declared_in(manifest: &str) -> Option<Declared> {
    #[derive(Default, Deserialize)]
    struct Manifest {
        #[serde(default)]
        deck: Deck,
    }
    #[derive(Default, Deserialize)]
    struct Deck {
        persona: Option<Declared>,
    }
    toml::from_str::<Manifest>(manifest)
        .unwrap_or_default()
        .deck
        .persona
        .filter(|d| !d.group.is_empty())
}

/// The plugins here that name a bot, on or off: id, folder, what they name.
fn declared() -> impl Iterator<Item = (String, String, Declared)> {
    crate::persist::plugin_registry::load()
        .into_iter()
        .filter_map(|plugin| {
            let manifest = std::fs::read_to_string(&plugin.manifest_path).ok()?;
            Some((
                plugin.plugin_id,
                plugin.plugin_root,
                declared_in(&manifest)?,
            ))
        })
}

fn file() -> PathBuf {
    crate::config::config_dir().join("personas.json")
}

fn read() -> Result<BTreeMap<String, Persona>, String> {
    let path = file();
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn get(group: &str) -> Result<Persona, String> {
    Ok(read()?.remove(group).unwrap_or_default())
}

fn set(group: &str, enabled: Option<bool>, text: Option<&str>) -> Result<Persona, String> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    // A file that cannot be read is an error here: writing would lose it.
    let mut all = read()?;
    let persona = all.entry(group.to_string()).or_default();
    if let Some(on) = enabled {
        persona.enabled = on;
    }
    if let Some(text) = text {
        persona.text = text.to_string();
    }
    let persona = persona.clone();
    let path = file();
    let whole = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    // Whole or not at all: a plugin may read it right now.
    let next = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&next, whole).map_err(failed)?;
    std::fs::rename(&next, &path).map_err(failed)?;
    Ok(persona)
}

/// What a plugin's agents are told besides, while its bot has a persona.
pub(crate) fn told_to_agents(manifest: &str) -> Option<String> {
    let declared = declared_in(manifest).filter(|d| !d.agents.is_empty())?;
    get(&declared.group)
        .is_ok_and(|p| p.works())
        .then_some(declared.agents)
}

struct Failure {
    at_ms: u64,
    why: String,
}

fn failures() -> std::sync::MutexGuard<'static, HashMap<String, Failure>> {
    static FAILURES: OnceLock<Mutex<HashMap<String, Failure>>> = OnceLock::new();
    FAILURES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn list() -> Result<Value, String> {
    let saved = read()?;
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    for (plugin_id, _, d) in declared() {
        let persona = saved.get(&d.group).cloned().unwrap_or_default();
        let entry = out.entry(d.group.clone()).or_insert_with(|| {
            json!({
                "group": d.group,
                "title": if d.title.is_empty() { &d.group } else { &d.title },
                "plugins": [],
                "enabled": persona.enabled,
                "text": persona.text,
                "preview": false,
                "failure": failures()
                    .get(&d.group)
                    .map(|f| json!({ "at_ms": f.at_ms, "why": f.why })),
            })
        });
        if let Some(plugins) = entry["plugins"].as_array_mut() {
            plugins.push(json!(plugin_id));
        }
        if !d.preview.is_empty() {
            entry["preview"] = json!(true);
        }
    }
    Ok(json!({ "personas": out.into_values().collect::<Vec<_>>() }))
}

fn preview(group: &str, params: &Value) -> Result<Value, String> {
    let (root, argv) = declared()
        .find(|(_, _, d)| d.group == group && !d.preview.is_empty())
        .map(|(_, root, d)| (root, d.preview))
        .ok_or("no plugin here can show this persona")?;
    let input =
        json!({ "text": params["text"], "message": params["message"], "scene": params["scene"] })
            .to_string();
    let failed = |e: std::io::Error| format!("{}: {e}", argv[0]);
    let mut command = crate::noninteractive_process::command(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(root)
        .env(
            crate::api::SOCKET_PATH_ENV_VAR,
            crate::api::socket_path().display().to_string(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::configure_status_command(&mut command);
    let mut child = command.spawn().map_err(failed)?;
    let mut tree = match crate::platform::StatusCommandGuard::for_child(&child) {
        Ok(tree) => tree,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed(e));
        }
    };
    let (mut stdin, stdout, stderr) = (
        child.stdin.take().expect("piped"),
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let writes = spawn_named("deck-persona-in", move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let (tx, rx) = std::sync::mpsc::channel();
    let reads = spawn_named("deck-persona-err", move || whole(stderr)).and_then(|errors| {
        spawn_named("deck-persona-out", move || {
            let out = whole(stdout);
            let _ = tx.send((out, errors.join().unwrap_or_default()));
        })
    });
    let threads = writes.and(reads);
    let said = match &threads {
        Ok(_) => rx.recv_timeout(PREVIEW_WITHIN),
        Err(_) => Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
    };
    tree.terminate();
    let _ = child.kill();
    let _ = child.wait();
    threads.map_err(failed)?;
    let (out, errors) = said.map_err(|_| "the preview did not end in time".to_string())?;
    serde_json::from_str(out.trim()).map_err(|_| {
        let last = errors.lines().rev().find(|l| !l.trim().is_empty());
        last.unwrap_or("the preview gave no result")
            .chars()
            .take(300)
            .collect()
    })
}

fn whole(mut from: impl Read) -> String {
    let mut bytes = Vec::new();
    let _ = from.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn answer(method: &str, params: &Value) -> Result<Value, String> {
    if method == "list" {
        return list();
    }
    let group = params
        .get("group")
        .and_then(Value::as_str)
        .filter(|g| !g.is_empty())
        .ok_or("group is required")?;
    let shown = |p: Persona| json!({ "enabled": p.enabled, "text": p.text });
    match method {
        "get" => get(group).map(|p| {
            let mut v = shown(p);
            let dirs: Vec<Value> = declared()
                .filter(|(_, _, d)| d.group == group)
                .map(|(id, _, _)| json!(crate::plugin_paths::plugin_config_dir(&id)))
                .collect();
            v["state_dir"] = json!(crate::plugin_paths::plugin_state_dir(group));
            v["config_dirs"] = json!(dirs);
            v
        }),
        "set" => set(
            group,
            params.get("enabled").and_then(Value::as_bool),
            params.get("text").and_then(Value::as_str),
        )
        .map(shown),
        "preview" => preview(group, params),
        "report" => {
            match params.get("error").and_then(Value::as_str) {
                Some(why) => failures().insert(
                    group.to_string(),
                    Failure {
                        at_ms: deck_accounts::now_ms(),
                        why: why.chars().take(300).collect(),
                    },
                ),
                None => failures().remove(group),
            };
            Ok(json!({}))
        }
        other => Err(format!("unknown method {PREFIX}{other}")),
    }
}

/// The reply line for a `deck.persona.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    Some(
        match answer(method, &params) {
            Ok(r) => json!({ "id": id, "result": r }),
            Err(m) => json!({ "id": id, "error": { "code": "persona_error", "message": m } }),
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_names_the_bot_it_sends_as() {
        let d = declared_in("id = \"x\"\n[deck.persona]\ngroup = \"my.bot\"\npreview = [\"node\"]")
            .expect("named");
        assert_eq!((d.group.as_str(), d.preview.len()), ("my.bot", 1));
        assert!(
            declared_in("id = \"x\"\n[[deck.replaces]]\ntools = \"a\"\ninstead = \"b\"").is_none()
        );
    }

    #[test]
    fn on_without_a_text_is_off() {
        let p = |enabled, text: &str| Persona {
            enabled,
            text: text.into(),
        };
        assert!(p(true, "calm").works());
        assert!(!p(true, " \n").works());
        assert!(!p(false, "calm").works());
    }
}
