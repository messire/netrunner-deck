//! `deck.guard.*`: ICE, the check of an agent's tool call before it runs
//! (ADR 0009). The rules and the decision are `deck_agent::guard`; this
//! keeps the settings file and which sessions are locked.
//!
//! * `deck.guard.check {pane_id, tool_name, tool_input}` →
//!   `{decision: allow|deny|ask, rule, reason}`; asked by `deck-server
//!   guard`, the `PreToolUse` hook of every headless `claude`. A deny locks
//!   the pane: then only reading tools pass until the user writes in it
//!   (`deck.agent.send` from Deck, not from another agent) or Deck unlocks it.
//! * `deck.guard.get` → `{enabled, rules, problems, locked: [{pane_id,
//!   since_ms, reason}], file}`.
//! * `deck.guard.set {enabled?, off?: [rule ids]}` → as `get`.
//! * `deck.guard.unlock {pane_id}` → `{unlocked}`.
//!
//! A switched-on plugin can take the place of tools (`[[deck.replaces]]` in
//! its manifest): such a call is refused with what to do instead, whatever
//! ICE is set to, and locks nothing.
//!
//! Settings: `<config>/guards.json` (`deck_agent::guard::Config`). The lock
//! lives in memory: a restarted server starts with none.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use deck_agent::guard::{self, Action, Config, Replacement};
use serde_json::{json, Value};

const PREFIX: &str = "deck.guard.";

struct Lock {
    since_ms: u64,
    reason: String,
}

fn locks() -> std::sync::MutexGuard<'static, HashMap<String, Lock>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Lock>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn file() -> PathBuf {
    crate::config::config_dir().join("guards.json")
}

pub(crate) fn config() -> Config {
    Config::from_file(std::fs::read_to_string(file()).ok().as_deref())
}

/// The decision for one call of the agent in `pane_id`; a deny locks it.
pub(crate) fn check(pane_id: Option<&str>, tool: &str, input: &Value) -> Value {
    let locked = pane_id.is_some_and(|p| locks().contains_key(p));
    let verdict = guard::check(&config(), tool, input, locked);
    if let (Some(Action::Deny), Some(pane)) = (verdict.action, pane_id) {
        locks().entry(pane.to_string()).or_insert_with(|| Lock {
            since_ms: deck_accounts::now_ms(),
            reason: verdict.reason.clone(),
        });
    }
    // A refusal of ICE stands; a question to the user is not needed for a
    // call that is not made.
    if verdict.action != Some(Action::Deny) {
        if let Some(replaced) = guard::replaced(&replacements(), tool, input) {
            return replaced.to_json();
        }
    }
    verdict.to_json()
}

/// `[[deck.replaces]]` of the plugins that are on now: read for each call,
/// so a plugin's switch holds for open chats at once.
fn replacements() -> Vec<Replacement> {
    crate::persist::plugin_registry::load()
        .iter()
        .filter(|plugin| plugin.enabled)
        .flat_map(|plugin| {
            let manifest = std::fs::read_to_string(&plugin.manifest_path).unwrap_or_default();
            let mut replaces = replaces_in(
                &manifest,
                &plugin.plugin_id,
                &plugin.plugin_root,
                &crate::plugin_paths::plugin_config_dir(&plugin.plugin_id),
            );
            if !replaces.is_empty() {
                if let Some(more) = crate::api::persona::told_to_agents(&manifest) {
                    for r in &mut replaces {
                        r.instead = format!("{}\n{more}", r.instead.trim_end());
                    }
                }
            }
            replaces
        })
        .collect()
}

/// The `[[deck.replaces]]` tables of a manifest. `{root}` in `instead` is
/// the plugin's folder, with forward slashes: every shell takes them.
fn replaces_in(
    manifest: &str,
    plugin_id: &str,
    root: &str,
    config_dir: &std::path::Path,
) -> Vec<Replacement> {
    #[derive(Default, serde::Deserialize)]
    struct Manifest {
        #[serde(default)]
        deck: Deck,
    }
    #[derive(Default, serde::Deserialize)]
    struct Deck {
        #[serde(default)]
        replaces: Vec<Replaces>,
    }
    #[derive(serde::Deserialize)]
    struct Replaces {
        tools: String,
        instead: String,
        only: Option<Only>,
    }
    #[derive(serde::Deserialize)]
    struct Only {
        field: String,
        list: String,
    }
    // Without the list the rule holds for every call: a mistake in the file
    // must not hand the tools back in silence.
    let listed = |name: &str| -> Option<Vec<String>> {
        let text = std::fs::read_to_string(config_dir.join("config.json")).ok()?;
        let config: Value = serde_json::from_str(&text).ok()?;
        let values = config.get(name)?.as_array()?;
        Some(
            values
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        )
    };
    let root = root.replace('\\', "/");
    toml::from_str::<Manifest>(manifest)
        .unwrap_or_default()
        .deck
        .replaces
        .into_iter()
        .map(|r| Replacement {
            plugin: plugin_id.to_string(),
            tools: r.tools,
            instead: r.instead.replace("{root}", &root),
            only: r.only.and_then(|o| Some((o.field, listed(&o.list)?))),
        })
        .collect()
}

/// The user wrote in that chat (or Deck unlocked it): the lock lifts.
pub(crate) fn unlock(pane_id: &str) -> bool {
    locks().remove(pane_id).is_some()
}

fn state() -> Value {
    let mut v = config().to_json();
    let mut locked: Vec<Value> = locks()
        .iter()
        .map(|(pane, l)| json!({ "pane_id": pane, "since_ms": l.since_ms, "reason": l.reason }))
        .collect();
    locked.sort_by_key(|l| l["since_ms"].as_u64());
    v["locked"] = Value::Array(locked);
    v["file"] = json!(file().to_string_lossy());
    v
}

fn set(params: &Value) -> Result<Value, String> {
    let enabled = params.get("enabled").and_then(Value::as_bool);
    let off: Option<Vec<String>> = params.get("off").and_then(Value::as_array).map(|l| {
        l.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    });
    let path = file();
    let text = std::fs::read_to_string(&path).ok();
    let out = Config::updated_file(text.as_deref(), enabled, off.as_deref());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(state())
}

/// The reply line for a `deck.guard.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let pane = params
        .get("pane_id")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty());
    let result = match method {
        "check" => match params.get("tool_name").and_then(Value::as_str) {
            Some(tool) => Ok(check(
                pane,
                tool,
                params.get("tool_input").unwrap_or(&Value::Null),
            )),
            None => Err("tool_name is required".to_string()),
        },
        "get" => Ok(state()),
        "set" => set(&params),
        "unlock" => match pane {
            Some(pane) => Ok(json!({ "unlocked": unlock(pane) })),
            None => Err("pane_id is required".to_string()),
        },
        other => Err(format!("unknown method {PREFIX}{other}")),
    };
    Some(
        match result {
            Ok(r) => json!({ "id": id, "result": r }),
            Err(m) => json!({ "id": id, "error": { "code": "guard_error", "message": m } }),
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_narrows_its_rule_by_the_plugins_config() {
        let dir = std::env::temp_dir().join(format!("deck-replaces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = "[[deck.replaces]]\ntools = \"send\"\ninstead = \"run {root}/x\"\nonly = { field = \"room\", list = \"rooms\" }";
        let only = || replaces_in(manifest, "me.chat", "/p", &dir)[0].only.clone();
        assert_eq!(only(), None);
        std::fs::write(dir.join("config.json"), r#"{"rooms": ["R1"]}"#).unwrap();
        assert_eq!(only(), Some(("room".into(), vec!["R1".into()])));
        std::fs::write(dir.join("config.json"), r#"{"rooms": "#).unwrap();
        assert_eq!(only(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
