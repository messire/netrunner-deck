//! `deck.guard.*`: ICE, the check of an agent's tool call before it runs
//! (ADR 0009). The rules and the decision are `deck_agent::guard`; this
//! keeps the settings file and which sessions are locked.
//!
//! * `deck.guard.check {pane_id, tool_name, tool_input, cwd?, session_id?,
//!   run?, bot?}` →
//!   `{decision: allow|deny|ask, rule, reason}`; asked by `deck-server
//!   guard`, the `PreToolUse` hook of every headless `claude`. A deny locks
//!   the pane: then only reading tools pass until the user writes in it
//!   (`deck.agent.send` from Deck, not from another agent) or Deck unlocks it.
//!   `run` is the token of a bot's run (`DECK_CONSTRUCT_RUN`): a deny locks
//!   that run until it ends; `bot` is whose it is. A bot of before contract 2
//!   (`deck_constructs::store::as_before`) is refused that one call only.
//!   Where ICE would ask, and the session works for a
//!   bot (its run, or one that run opened and the
//!   user has not written in), the engine of the bots holds the
//!   call for the user or lets through what the user allowed
//!   (`deck_constructs::hold`). `spool: true` in the answer: there is no
//!   engine yet, and the hook writes the call down for it.
//!   `mark` is that of a task's attempt (ADR 0018), `tool_use_id` the call's
//!   own: an attempt that does not work any more is refused every call, and an
//!   effect is on disk before its call runs.
//! * `deck.guard.ended {mark, tool_name, tool_input, tool_use_id?, ok?, left?,
//!   refused?, url?}` → `{known}`: how such a call ended.
//! * `deck.guard.get` → `{enabled, rules, problems, locked: [{pane_id,
//!   since_ms, reason}], runs: [{bot, task, run, since_ms, reason}], file}`.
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

use deck_agent::guard::{self, Action, Config, Replacement, Verdict, Who};
use deck_constructs::hold::{self, Call, Ice};
use deck_constructs::RunRef;
use deck_work::policy::Decision;
use serde_json::{json, Value};

use super::policy;

const PREFIX: &str = "deck.guard.";

struct Lock {
    since_ms: u64,
    reason: String,
    /// A bot's run, locked by its token; else a pane, by its id.
    run: Option<RunRef>,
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

/// The same for a call made in `cwd`: what the server keeps for the user in
/// its own folders is ICE's too.
pub(crate) fn config_in(cwd: Option<&str>) -> Config {
    let data = crate::api::socket_path().with_file_name("");
    let roots = [crate::config::config_dir(), data];
    Config {
        own: guard::paths::Own {
            roots: roots.map(|r| r.to_string_lossy().into_owned()).into(),
            cwd: cwd.unwrap_or_default().into(),
        },
        ..config()
    }
}

/// Who makes a call, as its hook says.
struct Caller<'a> {
    pane: Option<&'a str>,
    /// The token of a bot's run.
    run: Option<&'a str>,
    /// Whose run, as the hook has it.
    bot: Option<&'a str>,
    cwd: Option<&'a str>,
    session: Option<&'a str>,
    /// The mark of a task's attempt.
    mark: Option<&'a str>,
    /// The call's own id.
    call: Option<&'a str>,
    /// Until when its hook waits for the answer.
    until_ms: Option<u64>,
}

impl Caller<'_> {
    fn too_late(&self) -> Option<Verdict> {
        guard::too_late(self.until_ms, deck_accounts::now_ms())
    }
}

/// The decision for one call; a deny locks its caller.
fn check(by: &Caller, tool: &str, input: &Value) -> Value {
    // Known by its token alone: also when the engine is not up (an update).
    let who = match by.run {
        None => Who::Chat,
        Some(token) => match (run_of(token), by.bot) {
            (Some(r), _) => of_run(crate::api::construct::as_before(&r.bot, Some(r.version))),
            (None, Some(bot)) => of_run(crate::api::construct::as_before(bot, None)),
            (None, None) => Who::Run,
        },
    };
    let task = match by.mark.map(policy::task_of) {
        Some(Err(why)) => {
            return refused(Some("task".into()), format!("It did not run: {why}.")).to_json()
        }
        Some(Ok(task)) => Some(task),
        None => None,
    };
    let key = by.run.or(by.pane);
    if tool == guard::QUESTION && by.run.is_none() {
        if let Some(why) = by.pane.and_then(|pane| wonders(pane, input)) {
            return refused(None, why).to_json();
        }
    }
    let locked = key.is_some_and(|k| locks().contains_key(k));
    let mut verdict = guard::check_for(who, &config_in(by.cwd), tool, input, locked);
    if let (true, Some(key)) = (guard::locks(who, &verdict), key) {
        let run = by.run.map(|token| run_of(token).unwrap_or_default());
        locks().entry(key.to_string()).or_insert_with(|| Lock {
            since_ms: deck_accounts::now_ms(),
            reason: verdict.reason.clone(),
            run,
        });
    }
    // A refusal of ICE stands; a question to the user is not needed for a
    // call that is not made.
    if verdict.action != Some(Action::Deny) {
        if let Some(replaced) = guard::replaced(&replacements(), tool, input) {
            return replaced.to_json();
        }
    }
    if verdict.action != Some(Action::Deny) {
        let caller = policy::By {
            pane: by.pane,
            run: by.run,
            cwd: by.cwd,
            session: by.session,
        };
        let limits = policy::judge(&caller, task.as_ref(), tool, input);
        if let Some(late) = by.too_late() {
            return late.to_json();
        }
        if let Some(limits) = &limits {
            verdict = match limited(limits, verdict) {
                Ok(v) => v,
                Err(no) => return no.to_json(),
            };
        }
        // An attempt's effects are written down with or without a policy.
        if let Some(task) = &task {
            let call = match limits {
                Some(limits) => limits.call,
                None => policy::call_of(tool, input, by.cwd.unwrap_or("")),
            };
            match of_a_task(task, &caller, by, (tool, input), &call, verdict) {
                Ok(v) => verdict = v,
                Err(no) => return no.to_json(),
            }
        }
    }
    if verdict.action == Some(Action::Ask) {
        if let Some(late) = by.too_late() {
            return late.to_json();
        }
        return for_a_bot(by, tool, input, verdict);
    }
    verdict.to_json()
}

/// The call by the policy too, which ICE has not refused. `Err`: refused, and
/// nothing is locked: there may be another way that is allowed. A call goes on
/// only once what it shows the session is kept.
fn limited(limits: &policy::Limits, ice: Verdict) -> Result<Verdict, Verdict> {
    let verdict = match &limits.decision {
        Decision::Denied { why, instead } => {
            let instead = instead.as_ref().map(|i| format!(" Allowed: {i}."));
            let why = format!(
                "The policy of this machine: {why}. It did not run.{} Look for a way that is allowed, or ask the user.",
                instead.unwrap_or_default()
            );
            return Err(refused(Some("policy".into()), why));
        }
        // One question is enough: ICE's.
        Decision::Ask { rule, risk } if ice.action.is_none() => Verdict {
            action: Some(Action::Ask),
            rule: Some(rule.clone()),
            reason: format!("ICE rule {rule}: {risk}: the user decides"),
        },
        _ => ice,
    };
    limits.keep().map_err(|e| {
        let why = format!("This call reads a limited project, and that could not be kept ({e}), so it did not run. Try it again in a minute.");
        refused(Some("policy".into()), why)
    })?;
    Ok(verdict)
}

/// A call of a task's attempt: its question may be held for the user, and what
/// it does outside is on disk before it runs.
fn of_a_task(
    task: &deck_work::task::Task,
    by: &policy::By,
    from: &Caller,
    (tool, input): (&str, &Value),
    call: &deck_work::policy::Call,
    mut verdict: Verdict,
) -> Result<Verdict, Verdict> {
    let no = |why| refused(Some("effect".into()), format!("It did not run: {why}."));
    policy::may_begin(task, call).map_err(no)?;
    if verdict.action == Some(Action::Ask) {
        let rule = verdict.rule.clone().unwrap_or_default();
        match policy::held(task, by, (tool, input), (&rule, verdict.risk())) {
            Some(Err(why)) => return Err(refused(Some(rule), why)),
            Some(Ok(())) => verdict.action = None,
            None => {}
        }
    }
    if let Some(late) = from.too_late() {
        return Err(late);
    }
    policy::begin(task, tool, input, from.call, call).map_err(no)?;
    Ok(verdict)
}

pub(crate) fn of_run(old: bool) -> Who {
    if old {
        Who::OldRun
    } else {
        Who::Run
    }
}

fn run_of(token: &str) -> Option<RunRef> {
    crate::api::construct::run_of(token)
}

/// ICE would ask about a call that a bot makes, itself or through a session
/// it started: the engine may know the answer, or keeps the question.
fn for_a_bot(by: &Caller, tool: &str, input: &Value, asks: Verdict) -> Value {
    let behind = match by.run {
        Some(_) => None,
        None => by.pane.and_then(crate::api::construct::asks_for),
    };
    if by.run.is_none() && behind.is_none() {
        return asks.to_json();
    }
    let Some(engine) = crate::api::construct::engine() else {
        let mut v = away(&asks).to_json();
        v["spool"] = json!(true);
        return v;
    };
    let Some(run) = behind.or_else(|| run_of(by.run?)) else {
        return asks.to_json();
    };
    let call = Call {
        tool,
        input,
        cwd: by.cwd,
        session: by.session,
        rule: asks.rule.as_deref().unwrap_or_default(),
        reason: asks.risk(),
        pane: by.pane.filter(|_| by.run.is_none()),
    };
    match hold::ask(engine, &run, &call) {
        // Nothing said: Claude Code decides, and in BYPASS that is yes.
        hold::Verdict::Allow => Verdict {
            action: None,
            ..asks
        },
        hold::Verdict::Refuse(why) => refused(asks.rule, why),
    }
    .to_json()
}

/// Not a wrong thing to try: it locks nothing.
fn refused(rule: Option<String>, reason: String) -> Verdict {
    Verdict {
        action: Some(Action::Deny),
        rule,
        reason,
    }
}

/// A bot's call that waits for the user, and no engine there to hold it.
pub(crate) fn away(asks: &Verdict) -> Verdict {
    let rule = asks.rule.as_deref().unwrap_or_default();
    let why = format!(
        "ICE rule {rule} asks the user: {}. But {}",
        asks.risk(),
        hold::AWAY
    );
    refused(asks.rule.clone(), why)
}

/// A session that a bot opened asks its user: the question is the bot's.
/// `None`: it works for no bot, or the user writes there.
fn wonders(pane: &str, input: &Value) -> Option<String> {
    let run = crate::api::construct::asks_for(pane)?;
    Some(match crate::api::construct::engine() {
        Some(engine) => hold::wonders(engine, &run, pane, input),
        None => {
            "This machine's deck-server is being started. Ask the same again in a minute.".into()
        }
    })
}

/// What ICE says of a bot's call now.
pub(crate) fn of_a_bot(old: bool, tool: &str, input: &Value) -> Ice {
    let config = config();
    if !config.enabled {
        return Ice::Off;
    }
    let v = guard::check_for(of_run(old), &config, tool, input, false);
    match v.action {
        None => Ice::Passes,
        Some(Action::Deny) => Ice::Forbids,
        Some(Action::Ask) => Ice::Asks {
            reason: v.risk().into(),
            rule: v.rule.unwrap_or_default(),
        },
    }
}

/// A bot's run ended, and its lock with it.
pub(crate) fn round_over(token: &str) {
    locks().remove(token);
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
    let (mut panes, mut runs) = (Vec::new(), Vec::new());
    for (key, l) in locks().iter() {
        let mut lock = json!({ "since_ms": l.since_ms, "reason": l.reason });
        match &l.run {
            None => {
                lock["pane_id"] = json!(key);
                panes.push(lock);
            }
            Some(r) => {
                (lock["bot"], lock["task"], lock["run"]) =
                    (json!(r.bot), json!(r.task), json!(r.run));
                runs.push(lock);
            }
        }
    }
    for (name, mut list) in [("locked", panes), ("runs", runs)] {
        list.sort_by_key(|l| l["since_ms"].as_u64());
        v[name] = Value::Array(list);
    }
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
    let word = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
    };
    let pane = word("pane_id");
    let by = Caller {
        pane,
        run: word("run"),
        bot: word("bot"),
        cwd: word("cwd"),
        session: word("session_id"),
        mark: word("mark"),
        call: word("tool_use_id"),
        until_ms: params.get("until_ms").and_then(Value::as_u64),
    };
    let result = match method {
        "check" => match params.get("tool_name").and_then(Value::as_str) {
            Some(tool) => Ok(check(
                &by,
                tool,
                params.get("tool_input").unwrap_or(&Value::Null),
            )),
            None => Err("tool_name is required".to_string()),
        },
        "ended" => match (by.mark, params.get("tool_name").and_then(Value::as_str)) {
            (Some(mark), Some(tool)) => {
                let input = params.get("tool_input").unwrap_or(&Value::Null);
                policy::ended(mark, tool, input, by.call, &params)
                    .map(|known| json!({ "known": known }))
            }
            _ => Err("mark and tool_name are required".to_string()),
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
