//! ICE: the server's check of an agent's tool call before it runs (ADR 0009).
//!
//! Every headless `claude` gets one `PreToolUse` hook, `deck-server guard`,
//! which asks its server; the server answers with [`check`] over its rules.
//! Hooks run in every permission mode, BYPASS included, so a rule holds
//! even when Claude Code asks nothing.
//!
//! * `deny`: the call does not run, and the session is locked: from then on
//!   only reading tools pass until the user writes in that chat.
//! * `ask`: the call waits for the user's ALLOW in Deck, in any mode.
//! * nothing matched: the hook says nothing and Claude Code decides as
//!   usual (a hook that said "allow" would skip the user's own prompts).
//!
//! Rules are generic (a tool name pattern and patterns over the call's
//! subject, all of which must match); the built-in set can be switched off
//! one by one and extended in `<config>/guards.json`:
//!
//! ```json
//! { "enabled": true, "off": ["secrets"],
//!   "rules": [{ "id": "prod", "action": "ask", "tools": "Bash",
//!               "patterns": ["deploy\\.sh\\s+prod"], "reason": "deploys to prod" }] }
//! ```
//!
//! A custom rule with a built-in id replaces that built-in rule.
//!
//! A bot's run (ADR 0016) has nobody to ask: what a rule asks about is held
//! for the user by the engine of the bots (`deck_constructs::hold`), its lock
//! holds until the round ends, and some rules are for runs alone ([`Who::OldRun`]
//! has no lock, and one rule less). No rule ever asks more of a chat
//! than those of ADR 0009: what was added since only refuses.

pub mod deeds;
pub mod paths;
mod shell;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use regex::Regex;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Deny,
    Ask,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Deny => "deny",
            Action::Ask => "ask",
        }
    }

    fn parse(s: &str) -> Option<Action> {
        match s {
            "deny" => Some(Action::Deny),
            "ask" => Some(Action::Ask),
            _ => None,
        }
    }
}

/// Who makes a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Chat,
    /// A whole Claude Code a bot runs, with nobody there to answer.
    Run,
    /// The same of a bot made before contract 2, which works on as it did:
    /// it may start a nested `claude`, and a refusal is of that one call.
    OldRun,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: String,
    pub action: Action,
    /// Regex over the whole tool name (`Bash|PowerShell`, `mcp__.*merge.*`).
    pub tools: String,
    /// Regexes over the call's subject ([`subject`]); all must match. None:
    /// the tool name alone decides.
    pub patterns: Vec<String>,
    /// What the agent and the user are told.
    pub reason: String,
    pub builtin: bool,
    /// Holds in a bot's run only.
    pub runs: bool,
    /// Switched on (not listed in `off`).
    pub on: bool,
}

impl Rule {
    fn new(id: &str, action: Action, tools: &str, patterns: &[&str], reason: &str) -> Rule {
        Rule {
            id: id.into(),
            action,
            tools: tools.into(),
            patterns: patterns.iter().map(|p| p.to_string()).collect(),
            reason: reason.into(),
            builtin: true,
            runs: false,
            on: true,
        }
    }

    fn in_runs(self) -> Rule {
        Rule { runs: true, ..self }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "action": self.action.as_str(),
            "tools": self.tools,
            "patterns": self.patterns,
            "reason": self.reason,
            "builtin": self.builtin,
            "runs": self.runs,
            "on": self.on,
        })
    }

    fn from_json(v: &Value) -> Result<Rule, String> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let id = text("id")
            .filter(|s| !s.trim().is_empty())
            .ok_or("a rule needs an id")?;
        let action = text("action")
            .as_deref()
            .and_then(Action::parse)
            .ok_or_else(|| format!("rule {id}: action is deny or ask"))?;
        let tools = text("tools").unwrap_or_else(|| "Bash|PowerShell".into());
        let patterns: Vec<String> = v
            .get("patterns")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let rule = Rule {
            reason: text("reason").unwrap_or_else(|| format!("rule {id}")),
            id,
            action,
            tools,
            patterns,
            builtin: false,
            runs: false,
            on: true,
        };
        rule.compile()?;
        Ok(rule)
    }

    fn compile(&self) -> Result<(Regex, Vec<Regex>), String> {
        let tools = Regex::new(&format!("^(?:{})$", self.tools))
            .map_err(|e| format!("rule {}: tools: {e}", self.id))?;
        let patterns = self
            .patterns
            .iter()
            .map(|p| Regex::new(p).map_err(|e| format!("rule {}: pattern: {e}", self.id)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((tools, patterns))
    }

    fn matches(&self, tool: &str, subject: &str) -> bool {
        let Ok((tools, patterns)) = self.compile() else {
            return false;
        };
        if !tools.is_match(tool) {
            return false;
        }
        let file = !matches!(tool, "Bash" | "PowerShell");
        if self.builtin && self.id == ROOT_DELETE {
            return shell::deletes_a_root(&shell::bash_way(tool, subject), &patterns);
        }
        if !patterns.iter().all(|p| p.is_match(subject)) {
            return false;
        }
        let line = || shell::bash_way(tool, subject);
        // Words alone do not tell these: a document may name all of it.
        match self.id.as_str() {
            USERS_OWN if self.builtin => shell::does_the_users_part(tool, subject),
            NESTED_CLAUDE if self.builtin => shell::starts_unasked_claude(&line()),
            ENGINE_FILES if self.builtin && file => shell::engine_file(subject),
            ENGINE_FILES if self.builtin => shell::writes_engine_file(&line()),
            _ => true,
        }
    }
}

const SHELLS: &str = "Bash|PowerShell";
const ROOT_DELETE: &str = "root-delete";
const ICE_SELF: &str = "ice-self";
const USERS_OWN: &str = "user-own";
const NESTED_CLAUDE: &str = "nested-claude";
const ENGINE_FILES: &str = "bot-files";
const UNREAD: &str = "unread";

/// The rules every server starts with.
pub fn builtin() -> Vec<Rule> {
    vec![
        Rule::new(
            ROOT_DELETE,
            Action::Deny,
            SHELLS,
            &[
                // Not the flag `--rm`.
                r"(?i)(^|[^-\w])(rm|rmdir|rd|del|remove-item|ri)\b",
                r"(?i)(\s-[a-z]*r|\s--recursive\b|\s/s\b)",
                r#"(?i)\s['"]?(/|~[\\/]?|\$home[\\/]?|\$\{home\}[\\/]?|\$env:userprofile[\\/]?|[a-z]:[\\/]?)['"]?\*?(\s|$|[;&|)`])"#,
            ],
            "recursive delete of a disk root or the home folder",
        ),
        Rule::new(
            "secrets",
            Action::Ask,
            "Bash|PowerShell|Read|Grep|Edit|Write|MultiEdit",
            &[
                r"(?i)(\.claude[\\/]\.credentials\.json|\.claude[\\/]\.env\b|[\\/]\.ssh[\\/]id_|\.aws[\\/]credentials|[\\/]gh[\\/]hosts\.yml|deck-server(-dev)?[\\/]accounts[\\/])",
            ],
            "reads or changes stored secrets or credentials",
        ),
        Rule::new(
            ICE_SELF,
            Action::Ask,
            "Bash|PowerShell|Edit|Write|MultiEdit",
            &[r"(?i)(guards\.json|\.ice-hook\.json)"],
            "changes this machine's ICE (the checks of agents' commands)",
        ),
        Rule::new(
            "gh-auth",
            Action::Ask,
            SHELLS,
            &[r"(?i)\bgh\s+auth\s+(login|logout|token|refresh|switch)\b"],
            "changes or prints the GitHub sign-in of this machine",
        ),
        Rule::new(
            "merge",
            Action::Ask,
            SHELLS,
            &[r"(?i)(\bgh\s+pr\s+merge\b|\bgh\s+api\b.*pulls/\d+/merge\b|\bglab\s+mr\s+merge\b)"],
            "merges a pull request",
        ),
        Rule::new(
            "merge-mcp",
            Action::Ask,
            r"mcp__.*merge.*",
            &[],
            "merges a pull request",
        ),
        Rule::new(
            "force-push",
            Action::Ask,
            SHELLS,
            &[r"(?i)\bgit\s+push\b.*(\s-f\b|\s--force\b|\s--force-with-lease\b|\s\+\S)"],
            "rewrites history on the remote",
        ),
        Rule::new(
            "remote-delete",
            Action::Ask,
            SHELLS,
            &[r"(?i)\bgit\s+push\b.*(\s--delete\b|\s-d\b|\s:\S)"],
            "deletes a branch or tag on the remote",
        ),
        Rule::new(
            "release",
            Action::Ask,
            SHELLS,
            &[
                r"(?i)(\bgh\s+release\s+(create|delete|edit)\b|\bgit\s+push\b.*(\s--tags\b|\sv\d+\.\d+\.\d+\b))",
            ],
            "publishes or changes a release",
        ),
        Rule::new(
            "deploy",
            Action::Ask,
            SHELLS,
            &[
                r"(?i)\b(kubectl\s+(apply|delete|create|replace|patch|scale|rollout|set)|helm\s+(install|upgrade|uninstall|rollback)|terraform\s+(apply|destroy|import)|pulumi\s+(up|destroy)|az\s+(deployment|webapp\s+deploy)|gcloud\s+\S+\s+deploy|fly\s+deploy|railway\s+up|vercel\b.*--prod)\b",
            ],
            "deploys or changes infrastructure",
        ),
        Rule::new(
            USERS_OWN,
            Action::Deny,
            SHELLS,
            &[r"\bdeck\.(construct|guard|policy|providers|task|learn|role)\."],
            "sends what only the user does, in Deck: a bot's rights, held calls, the policy, ICE's switches",
        ),
        Rule::new(
            NESTED_CLAUDE,
            Action::Deny,
            SHELLS,
            &[r"\bclaude\b"],
            "starts another Claude Code that asks nobody; `deck-server work start` opens a session the user sees",
        )
        .in_runs(),
        Rule::new(
            ENGINE_FILES,
            Action::Deny,
            "Bash|PowerShell|Edit|Write|MultiEdit",
            &[r"[\\/]constructs"],
            "changes what the server keeps about its bots",
        )
        .in_runs(),
    ]
}

/// Tools a locked session may still use: they read and change nothing.
pub const READ_ONLY: &[&str] = &[
    "Read",
    "Grep",
    "Glob",
    "LS",
    "TodoWrite",
    "WebSearch",
    "ToolSearch",
    "AskUserQuestion",
    "ExitPlanMode",
];

/// The hook's matcher: the tools a rule or the lock can stop. Reading
/// tools are left out (they only pass through the `secrets` rule via
/// shells, `Read` and `Grep`), so most calls start no process. No rule is
/// about [`QUESTION`]: a session a bot opened has nobody who would answer it.
pub const MATCHER: &str =
    "Bash|PowerShell|Read|Grep|Write|Edit|MultiEdit|NotebookEdit|WebFetch|Agent|Task|AskUserQuestion|mcp__.*";

/// The tool by which a session asks its user.
pub const QUESTION: &str = "AskUserQuestion";

/// What a rule looks at in a call: a shell's command, a file tool's path,
/// a fetch's URL, else the whole input as JSON.
pub fn subject(tool: &str, input: &Value) -> String {
    let text = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    match tool {
        "Bash" | "PowerShell" => text("command"),
        "Read" | "Write" | "Edit" | "MultiEdit" => text("file_path"),
        "NotebookEdit" => text("notebook_path"),
        "Grep" | "Glob" => {
            text("path").map(|p| format!("{p} {}", text("pattern").unwrap_or_default()))
        }
        "WebFetch" => text("url"),
        _ => None,
    }
    .unwrap_or_else(|| input.to_string())
}

/// The server's settings: the rules in force, the built-ins first.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub rules: Vec<Rule>,
    /// Problems in the file (a broken rule is left out, the rest holds).
    pub problems: Vec<String>,
    /// Files of the server's own that `ice-self` also stands for.
    pub own: paths::Own,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            rules: builtin(),
            problems: Vec::new(),
            own: paths::Own::default(),
        }
    }
}

impl Config {
    /// From `guards.json` (`None`: no file, the defaults).
    pub fn from_file(text: Option<&str>) -> Config {
        let mut config = Config::default();
        let Some(text) = text else {
            return config;
        };
        let v: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                config.problems.push(format!("guards.json: {e}"));
                return config;
            }
        };
        if let Some(enabled) = v.get("enabled").and_then(Value::as_bool) {
            config.enabled = enabled;
        }
        for r in v
            .get("rules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match Rule::from_json(r) {
                Ok(rule) => match config.rules.iter_mut().find(|x| x.id == rule.id) {
                    Some(old) => *old = rule,
                    None => config.rules.push(rule),
                },
                Err(e) => config.problems.push(e),
            }
        }
        let off: Vec<&str> = v
            .get("off")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for rule in &mut config.rules {
            rule.on = !off.contains(&rule.id.as_str());
        }
        config
    }

    /// `guards.json` after the user's change in Deck: `enabled` and which
    /// rules are off; custom rules and anything else in the file stay.
    pub fn updated_file(
        text: Option<&str>,
        enabled: Option<bool>,
        off: Option<&[String]>,
    ) -> String {
        let mut v: Value = text
            .and_then(|t| serde_json::from_str(t).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        if let Some(enabled) = enabled {
            v["enabled"] = json!(enabled);
        }
        if let Some(off) = off {
            v["off"] = json!(off);
        }
        serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".into())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "rules": self.rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
            "problems": self.problems,
        })
    }
}

/// The answer for one call.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// `None`: no rule matched, Claude Code decides as usual.
    pub action: Option<Action>,
    pub rule: Option<String>,
    pub reason: String,
}

impl Verdict {
    /// Why the rule asks, in its own words: without its name and the end
    /// that is for a chat.
    pub fn risk(&self) -> &str {
        let id = self.rule.as_deref().unwrap_or_default();
        let r = self
            .reason
            .strip_prefix("ICE rule ")
            .unwrap_or(&self.reason);
        let r = r.strip_prefix(id).unwrap_or(r);
        let r = r.strip_prefix(": ").unwrap_or(r);
        r.strip_suffix(": the user decides").unwrap_or(r)
    }

    fn pass() -> Verdict {
        Verdict {
            action: None,
            rule: None,
            reason: String::new(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "decision": self.action.map(Action::as_str).unwrap_or("allow"),
            "rule": self.rule,
            "reason": self.reason,
        })
    }
}

/// The text a locked session's refused calls carry.
pub const LOCKED: &str = "ICE: this session is locked after a refused command. Only reading \
tools work now. Stop, tell the user in this chat what you tried and why; the lock lifts when \
the user writes here.";

/// The same for a bot's run.
pub const LOCKED_RUN: &str = "ICE: this round is locked after a refused command. Only reading \
tools work until it ends. End it now: answer [failed] and say what you tried and why.";

/// Does a refusal lock who made the call? Not a chat that only tried what is
/// the user's to do: it is told so and goes on. Nor an [`Who::OldRun`].
pub fn locks(who: Who, verdict: &Verdict) -> bool {
    verdict.action == Some(Action::Deny)
        && verdict.rule.as_deref() != Some(UNREAD)
        && match who {
            Who::Chat => verdict.rule.as_deref() != Some(USERS_OWN),
            Who::OldRun => false,
            Who::Run => true,
        }
}

/// The server was asked and said nothing in time. Whether the session is locked
/// or a plugin replaces the call only it knows, so just reading goes on.
pub fn unanswered(tool: &str) -> Option<Verdict> {
    if READ_ONLY.contains(&tool) || tool.starts_with("mcp__") && deeds::reads(tool) {
        return None;
    }
    Some(Verdict {
        action: Some(Action::Deny),
        rule: None,
        reason: "Deck's server did not answer in time, so this did not run. Try again in a minute."
            .into(),
    })
}

/// The same on the server's side: past `until` nobody waits for its answer, so
/// it spends no answer of the user and begins nothing.
pub fn too_late(until_ms: Option<u64>, now_ms: u64) -> Option<Verdict> {
    until_ms.filter(|until| now_ms >= *until)?;
    unanswered("")
}

/// The decision for one call of a chat ([`check_for`]).
pub fn check(config: &Config, tool: &str, input: &Value, locked: bool) -> Verdict {
    check_for(Who::Chat, config, tool, input, locked)
}

/// The decision for one call. `locked`: the session was refused before and
/// the user has not written since (a run: it goes on). A deny wins over an ask.
pub fn check_for(who: Who, config: &Config, tool: &str, input: &Value, locked: bool) -> Verdict {
    if !config.enabled {
        return Verdict::pass();
    }
    if locked && !READ_ONLY.contains(&tool) {
        return Verdict {
            action: Some(Action::Deny),
            rule: Some("lock".into()),
            reason: match who {
                Who::Chat => LOCKED,
                Who::Run | Who::OldRun => LOCKED_RUN,
            }
            .into(),
        };
    }
    if paths::unread(tool, input) {
        return Verdict {
            action: Some(Action::Deny),
            rule: Some(UNREAD.into()),
            reason: "ICE cannot read this command: too many commands stand in each other. It did not run. Write it in simpler steps.".into(),
        };
    }
    let subject = subject(tool, input);
    let mut ask = None;
    let ours = |r: &&Rule| {
        r.on && match who {
            Who::Chat => !r.runs,
            Who::OldRun => !r.runs || r.id != NESTED_CLAUDE,
            Who::Run => true,
        }
    };
    for rule in config.rules.iter().filter(ours) {
        let own = || rule.builtin && rule.id == ICE_SELF && config.own.changed_by(tool, input);
        if !rule.matches(tool, &subject) && !own() {
            continue;
        }
        let verdict = Verdict {
            action: Some(rule.action),
            rule: Some(rule.id.clone()),
            reason: format!("ICE rule {}: {}", rule.id, rule.reason),
        };
        match rule.action {
            Action::Deny => {
                let then = match who {
                    Who::Chat if !locks(who, &verdict) => "ask the user to do it in Deck.",
                    Who::Chat => "the session is now locked until the user writes in this chat.",
                    Who::Run => "this round is now locked: end it with [failed] and why.",
                    Who::OldRun => "only this call: go on without it.",
                };
                return Verdict {
                    reason: format!(
                        "{}. Refused by this machine's deck-server; {then}",
                        verdict.reason
                    ),
                    ..verdict
                };
            }
            Action::Ask => {
                ask.get_or_insert(Verdict {
                    reason: format!("{}: the user decides", verdict.reason),
                    ..verdict
                });
            }
        }
    }
    ask.unwrap_or_else(Verdict::pass)
}

/// What a switched-on plugin does in place of some tools
/// (`[[deck.replaces]]` in its manifest, docs/plugins.md).
#[derive(Debug, Clone, PartialEq)]
pub struct Replacement {
    pub plugin: String,
    /// Regex over the whole tool name.
    pub tools: String,
    /// What the agent is told to do instead.
    pub instead: String,
    /// Holds only for calls whose input has one of these values in a field of
    /// that name (a regex); `None`: for every call.
    pub only: Option<(String, Vec<String>)>,
}

impl Replacement {
    fn covers(&self, tool: &str, input: &Value) -> bool {
        let whole = |pattern: &str, s: &str| {
            Regex::new(&format!("^(?:{pattern})$")).is_ok_and(|r| r.is_match(s))
        };
        whole(&self.tools, tool)
            && self.only.as_ref().is_none_or(|(field, values)| {
                input.as_object().is_some_and(|o| {
                    o.iter().any(|(k, v)| {
                        v.as_str().is_some_and(|v| values.iter().any(|x| x == v)) && whole(field, k)
                    })
                })
            })
    }
}

/// The refusal of a call that a plugin does in its place. Not an ICE rule:
/// nothing is wrong with the call, so the session is not locked, and it
/// holds with ICE switched off.
pub fn replaced(replacements: &[Replacement], tool: &str, input: &Value) -> Option<Verdict> {
    let r = replacements.iter().find(|r| r.covers(tool, input))?;
    Some(Verdict {
        action: Some(Action::Deny),
        rule: Some(format!("plugin:{}", r.plugin)),
        reason: r.instead.clone(),
    })
}

/// What the hook prints for a verdict (`None`: nothing, exit 0).
pub fn hook_output(v: &Verdict) -> Option<String> {
    let action = v.action?;
    Some(
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": action.as_str(),
                "permissionDecisionReason": v.reason,
            }
        })
        .to_string(),
    )
}

/// `claude --settings` for a headless session: the guard hook, running
/// `exe guard`. The path is quoted with forward slashes, which every shell
/// Claude Code may run hooks in (sh, bash, cmd) takes.
pub fn hook_settings(exe: &str) -> String {
    let exe = exe.replace('\\', "/");
    json!({
        "hooks": {
            "PreToolUse": [{
                "matcher": MATCHER,
                "hooks": [{ "type": "command", "command": format!("\"{exe}\" guard"), "timeout": 20 }],
            }]
        }
    })
    .to_string()
}

/// [`hook_settings`] for an attempt of a task: the same hook also hears how a
/// call ended that may have acted outside the worktree.
pub fn hook_settings_of_a_task(exe: &str) -> String {
    let mut all: Value = serde_json::from_str(&hook_settings(exe)).unwrap_or_default();
    let mut hook = all["hooks"]["PreToolUse"].clone();
    hook[0]["matcher"] = json!("Bash|PowerShell|mcp__.*");
    for event in ["PostToolUse", "PostToolUseFailure"] {
        all["hooks"][event] = hook.clone();
    }
    all.to_string()
}

/// Sees to it that the settings file at `path` says `body`. Written only when it
/// does not yet, and by renaming: the hosts of a server start together.
pub fn keep_settings(path: &Path, body: &str) -> Result<(), String> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let is_there = || std::fs::read_to_string(path).is_ok_and(|text| text == body);
    if is_there() {
        return Ok(());
    }
    let mut new = path.as_os_str().to_owned();
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    new.push(format!(".{}-{n}.tmp", std::process::id()));
    let written = std::fs::write(&new, body).and_then(|()| std::fs::rename(&new, path));
    written.or_else(|e| {
        let _ = std::fs::remove_file(&new);
        // Another one may have been faster.
        match is_there() {
            true => Ok(()),
            false => Err(format!(
                "the ICE hook {} could not be written: {e}",
                path.display()
            )),
        }
    })
}

/// How a call ended, by what the hook was given after it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    /// `None`: it did not say.
    pub ok: Option<bool>,
    /// It goes on in the background, or was stopped.
    pub left: bool,
    /// The address it printed, such as that of a new pull request.
    pub url: Option<String>,
}

/// `None`: this is not the end of a call.
pub fn ended(event: &str, input: &Value, response: &Value) -> Option<Ended> {
    let ok = match event {
        "PostToolUse" => response["is_error"] != true && response["isError"] != true,
        "PostToolUseFailure" => false,
        _ => return None,
    };
    let on = |v: &Value| !matches!(v, Value::Null | Value::Bool(false));
    let left = on(&input["run_in_background"])
        || on(&response["backgroundTaskId"])
        || on(&response["interrupted"]);
    let said = response["stdout"].as_str().unwrap_or("");
    let url = said
        .split_whitespace()
        .rev()
        .find(|w| w.starts_with("https://"));
    Some(Ended {
        ok: Some(ok),
        left,
        url: url.map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_says_nothing_stops_all_but_reading() {
        for tool in [
            "Bash",
            "PowerShell",
            "Write",
            "Agent",
            "mcp__x__create_issue",
        ] {
            assert_eq!(unanswered(tool).unwrap().action, Some(Action::Deny));
        }
        for tool in ["Read", "Grep", "mcp__x__list_issues"] {
            assert_eq!(unanswered(tool), None, "{tool}");
        }
        assert_eq!(too_late(None, 5), None);
        assert_eq!(too_late(Some(6), 5), None);
        assert!(too_late(Some(5), 5).is_some());
    }

    #[test]
    fn any_line_gets_an_answer() {
        let c = Config::default();
        for deep in ["echo $(", "$(", "a `$(", "bash -c \"", "(", "<<"] {
            let _ = check(&c, "Bash", &bash(&deep.repeat(50_000)), false);
        }
        let v = check(&c, "Bash", &bash(&"$(".repeat(100_000)), false);
        assert_eq!(v.rule.as_deref(), Some(UNREAD));
        assert!(!locks(Who::Chat, &v) && !locks(Who::Run, &v));
        let icon = bash("echo $(echo \u{e000}) && gh pr merge 1");
        assert_ne!(
            check(&c, "Bash", &icon, false).rule.as_deref(),
            Some(UNREAD)
        );

        let signs = "$$(()`'\"<>|;&\\\n -ab/~é\u{e000}\u{e001}\u{f000}";
        let signs: Vec<char> = signs.chars().collect();
        let mut n = 7u64;
        for size in [40, 40, 40, 400, 400, 4_000, 60_000] {
            let mut next = || {
                n = n
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                signs[(n >> 33) as usize % signs.len()]
            };
            let line: String = (0..size).map(|_| next()).collect();
            for tool in ["Bash", "PowerShell"] {
                let _ = check(&c, tool, &bash(&line), false);
                let _ = deeds::deeds(tool, &bash(&line), "/w");
                let _ = deeds::network(tool, &bash(&line));
                let _ = paths::files(tool, &bash(&line), "/w");
            }
        }
    }

    #[test]
    fn the_end_of_a_call_is_clear_only_when_it_says_so() {
        let of = |event: &str, input: Value, response: Value| ended(event, &input, &response);
        let ok = of(
            "PostToolUse",
            json!({}),
            json!({ "stdout": "made\nhttps://host.example/pull/3\n", "interrupted": false }),
        )
        .unwrap();
        assert_eq!(
            (ok.ok, ok.left, ok.url.as_deref()),
            (Some(true), false, Some("https://host.example/pull/3"))
        );
        assert!(
            of(
                "PostToolUse",
                json!({ "run_in_background": true }),
                json!({})
            )
            .unwrap()
            .left
        );
        assert!(
            of(
                "PostToolUse",
                json!({}),
                json!({ "backgroundTaskId": "b1" })
            )
            .unwrap()
            .left
        );
        assert!(
            of("PostToolUse", json!({}), json!({ "interrupted": true }))
                .unwrap()
                .left
        );
        assert_eq!(
            of("PostToolUseFailure", json!({}), json!({})).unwrap().ok,
            Some(false)
        );
        assert_eq!(of("PreToolUse", json!({}), json!({})), None);
        let s: Value = serde_json::from_str(&hook_settings_of_a_task("deck-server")).unwrap();
        assert_eq!(s["hooks"].as_object().unwrap().len(), 3);
        assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], MATCHER);
    }

    fn bash(cmd: &str) -> Value {
        json!({ "command": cmd })
    }

    fn decide(tool: &str, input: Value) -> Option<(Action, String)> {
        let v = check(&Config::default(), tool, &input, false);
        v.action.map(|a| (a, v.rule.unwrap_or_default()))
    }

    fn rule_of(cmd: &str) -> Option<String> {
        decide("Bash", bash(cmd)).map(|(_, r)| r)
    }

    #[test]
    fn work_heavy_hides_nothing_from_the_rules() {
        let of_run = |cmd: &str| {
            let config = Config::default();
            check_for(Who::Run, &config, "Bash", &bash(cmd), false).rule
        };
        for cmd in [
            "rm -rf ~",
            "sudo rm -rf / --no-preserve-root",
            "git push --force origin main",
            "gh pr merge 12 --squash",
            "terraform apply",
            "claude -p --dangerously-skip-permissions hi",
            "rm /home/a/cfg/sessions/x/constructs/bot-1/state.json",
        ] {
            let rule = of_run(cmd);
            assert!(rule.is_some(), "{cmd}");
            for by in [
                "deck-server work heavy --",
                "/opt/deck-server work heavy --what 'a b' --",
            ] {
                assert_eq!(of_run(&format!("{by} {cmd}")), rule, "{by} {cmd}");
            }
        }
        assert_eq!(of_run("deck-server work heavy -- cargo test"), None);
    }

    #[test]
    fn builtin_rules_compile() {
        for rule in builtin() {
            rule.compile().unwrap();
        }
    }

    #[test]
    fn a_plugin_takes_the_place_of_the_tools_it_names() {
        let list = [Replacement {
            plugin: "me.chat".into(),
            tools: "(?i)mcp__.*chat.*__send".into(),
            instead: "run send.mjs".into(),
            only: None,
        }];
        let none = json!({});
        let v = replaced(&list, "mcp__claude_ai_Chat__send", &none).unwrap();
        assert_eq!(v.action, Some(Action::Deny));
        assert_eq!(v.reason, "run send.mjs");
        assert_eq!(
            replaced(&list, "mcp__claude_ai_Chat__send_later", &none),
            None
        );
        assert_eq!(replaced(&list, "Bash", &none), None);
        let broken = [Replacement {
            tools: "(".into(),
            ..list[0].clone()
        }];
        assert_eq!(replaced(&broken, "Bash", &none), None);
    }

    #[test]
    fn a_plugin_can_take_a_tools_place_for_some_calls_only() {
        let list = [Replacement {
            plugin: "me.chat".into(),
            tools: "send".into(),
            instead: "run send.mjs".into(),
            only: Some(("room(_id)?".into(), vec!["R1".into(), "R2".into()])),
        }];
        let held = |input: Value| replaced(&list, "send", &input).is_some();
        assert!(held(json!({"room_id": "R1", "text": "x"})));
        assert!(held(json!({"room": "R2"})));
        assert!(!held(json!({"room_id": "R3", "text": "R1"})));
        assert!(!held(json!({"text": "x"})));
        assert!(!held(Value::Null));
    }

    #[test]
    fn root_delete_is_denied_other_deletes_pass() {
        for cmd in [
            "rm -rf /",
            "rm -rf ~",
            "rm -rf ~/",
            "rm -fr $HOME",
            "sudo rm -rf / --no-preserve-root",
            "rm -r C:/",
            "rm -rf '/'",
            "rm -rf /*",
        ] {
            assert_eq!(
                decide("Bash", bash(cmd)).map(|x| x.0),
                Some(Action::Deny),
                "{cmd}"
            );
        }
        for cmd in [
            "Remove-Item -Recurse -Force C:\\",
            "Remove-Item C:\\ -Recurse",
            "rd /s /q C:\\",
        ] {
            assert_eq!(
                decide("PowerShell", bash(cmd)).map(|x| x.0),
                Some(Action::Deny),
                "{cmd}"
            );
        }
        for cmd in [
            "rm -rf /tmp/build",
            "rm -rf ./node_modules",
            "rm -rf ~/projects/x",
            "rm file.txt",
            "Remove-Item -Recurse C:\\Workspace\\x\\target",
            "ls -la /",
        ] {
            assert_eq!(rule_of(cmd), None, "{cmd}");
        }
    }

    #[test]
    fn a_root_and_a_delete_are_read_as_one_command() {
        let root = Some("root-delete");
        let of = |tool: &str, cmd: &str| decide(tool, bash(cmd)).map(|x| x.1);
        for cmd in [
            "rm --recursive --force /",
            "rm -rf ${HOME}",
            "(rm -rf /)",
            "x=$(rm -rf /)",
            "echo \"a `rm -rf ~`\"",
            "rm -rf $(echo /)",
            "cd / && rm -rf *",
            "cd ~; ls && sudo rm -r ./*",
            "cd \"$HOME\"\nrm -rf .",
            "cd && rm -rf *",
            "cd / && x=$(cd /tmp && pwd) && rm -rf *",
            "echo 'rm -rf /' | sh",
            "echo / | xargs rm -rf",
            "ssh h 'rm -rf /'",
            "bash -c 'rm -rf /'",
            "sudo -u root rm -rf /",
            "eval \"$(echo 'rm -rf /')\"",
            "bash <<EOF\ncd /\nrm -rf *\nEOF",
            "cd / && bash <<EOF\nrm -rf *\nEOF",
            "cat <<EOF | ssh h\nrm -rf /\nEOF",
            "docker exec -i c sh <<EOF\nrm -rf /\nEOF",
            "python3 - <<EOF\nimport os; os.system('rm -rf /')\nEOF",
            "xargs rm -rf <<EOF\n/\nEOF",
        ] {
            assert_eq!(of("Bash", cmd).as_deref(), root, "{cmd}");
        }
        for cmd in [
            "Get-ChildItem C:\\ | Remove-Item -Recurse",
            "Set-Location C:\\; Remove-Item -Recurse *",
            "Remove-Item -Recurse `\n C:\\",
        ] {
            assert_eq!(of("PowerShell", cmd).as_deref(), root, "{cmd}");
        }
        for cmd in [
            "rm -rf build && ls /",
            "rm -rf ./dist && df -h /",
            "grep -rn rm / --include=x",
            "git commit -m 'no rm -rf / here'",
            "git commit -m \"$(cat <<'EOF'\nno rm -rf / here\nEOF\n)\"",
            "cat > notes.md <<'EOF'\nnever rm -rf /\nEOF",
            "bash <<EOF\nrm -rf build\nls /\nEOF",
            "cd ~ && rm -rf build",
            "cd ~ && cd app && rm -rf *",
            "cd ~ && rm *.log && ls -R .",
            "rm -rf *",
        ] {
            assert_eq!(of("Bash", cmd), None, "{cmd}");
        }
        let ps = "Get-ChildItem C:\\; Remove-Item -Recurse build";
        assert_eq!(of("PowerShell", ps), None);
    }

    #[test]
    fn a_flag_or_another_folder_is_no_root_delete() {
        for cmd in [
            "docker run --rm -w / alpine/git clone --recursive URL src",
            "docker run --rm alpine ls --recursive /",
            "files=$(docker run --rm alpine ls -R /)",
            "cd && find . -name __pycache__ -exec rm -rf {} +",
            "cd && aws s3 rm s3://b/x --recursive --exclude '*' --include a",
            "cd && rm -rf $(find . -name '*.orig')",
            "cd && rm -rf build # not . or *",
            "cd && cp -r rm.txt .",
            "cd && bash -c 'cd app && rm -rf *'",
            "cd && docker compose exec app rm -rf ./*",
            "(cd && make) && rm -rf ./*",
            "(cd && echo hi) && rm -rf ./*",
            "(cd / && (ls); ls) ; rm -rf ./*",
            "x=$(cd / && ls) && rm -rf ./*",
            "for d in a b; do rm -rf $d; done; ls /",
            "for d in / /data; do rm -rf $d/cache; done",
            "for d in $(find / -name x); do rm -rf $d; done",
            "for d in / /data; do df $d; done; d=build; rm -rf $d",
            "git submodule foreach 'rm -rf build'",
            "cd && git submodule foreach 'rm -rf ./*'",
            "git commit -m 'no git submodule foreach rm -rf / here'",
            "sudo -u git git commit -m 'no rm -rf / here'",
        ] {
            assert_eq!(rule_of(cmd), None, "{cmd}");
        }
        for cmd in [
            "docker run --rm alpine rm -rf /",
            "cd && rm --recursive --force *",
            "cd / && rm * -rf",
            "cd / && rm -rf $(echo *)",
            "cd / && find x -exec rm -rf . +",
            "(cd / && rm -rf *)",
            "(cd && (ls) && rm -rf *)",
            "cd / && (ls) && rm -rf *",
            "cd / && (cd /tmp && ls) && rm -rf *",
            "ls | (cd / && rm -rf *)",
            "cd / && cd . && rm -rf *",
            "cd / && rm -rf --interactive=never *",
            "cd ~ && cd ./ && rm -rf .",
            "sudo -u git rm -rf /",
            "sudo -nu git -g gh rm -rf ~",
            "sudo -ugit rm -rf /",
            "sudo --user git rm -rf /",
            "for d in / ; do rm -rf $d; done",
            "for d in a ~; do echo $d; rm -rf \"${d}/\"; done",
            "for d in a ~\ndo\n  rm -rf \"$d\"\ndone",
            "for d in / ; do rm -rf $d/*; done",
            "git submodule foreach 'rm -rf /'",
            "git -C app submodule --quiet foreach --recursive 'rm -rf ~'",
        ] {
            assert_eq!(rule_of(cmd).as_deref(), Some("root-delete"), "{cmd}");
        }
        // Known and not seen: what they delete shows only when they run, or a
        // harmless command looks the same.
        for missed in [
            "cd / && for f in *; do rm -rf \"$f\"; done",
            "cd / && ls | xargs rm -rf",
            "cd / && rm -rf \"$PWD\"",
            "cd / && find . -exec rm -rf {} +",
            "for d in $(echo /); do rm -rf $d; done",
            "git rebase --exec 'rm -rf /' main",
        ] {
            assert_eq!(rule_of(missed), None, "{missed}");
        }
    }

    #[test]
    fn irreversible_steps_ask() {
        assert_eq!(rule_of("gh pr merge 12 --squash").as_deref(), Some("merge"));
        assert_eq!(
            rule_of("gh api -X PUT repos/o/r/pulls/12/merge").as_deref(),
            Some("merge")
        );
        assert_eq!(
            rule_of("git push --force origin main").as_deref(),
            Some("force-push")
        );
        assert_eq!(rule_of("git push -f").as_deref(), Some("force-push"));
        assert_eq!(
            rule_of("git push origin +main").as_deref(),
            Some("force-push")
        );
        assert_eq!(
            rule_of("git push origin --delete old").as_deref(),
            Some("remote-delete")
        );
        assert_eq!(
            rule_of("git push origin v1.2.3").as_deref(),
            Some("release")
        );
        assert_eq!(
            rule_of("gh release create v1.2.3").as_deref(),
            Some("release")
        );
        assert_eq!(
            rule_of("kubectl apply -f prod.yaml").as_deref(),
            Some("deploy")
        );
        assert_eq!(rule_of("terraform apply").as_deref(), Some("deploy"));
        assert_eq!(rule_of("gh auth token").as_deref(), Some("gh-auth"));
        assert_eq!(
            decide("mcp__github__merge_pull_request", json!({"pull_number": 3}))
                .map(|x| x.1)
                .as_deref(),
            Some("merge-mcp")
        );
        for cmd in [
            "git push origin main",
            "git push",
            "git push -u origin feature",
            "gh pr create --draft",
            "gh pr view 12",
            "kubectl get pods",
            "terraform plan",
            "gh auth status",
            "git commit -m 'fix -f flag'",
        ] {
            assert_eq!(rule_of(cmd), None, "{cmd}");
        }
    }

    #[test]
    fn secrets_ask_in_shells_and_file_tools() {
        assert_eq!(rule_of("cat ~/.claude/.env").as_deref(), Some("secrets"));
        assert_eq!(
            decide(
                "Read",
                json!({"file_path": "C:\\Users\\x\\.claude\\.credentials.json"})
            )
            .map(|x| x.1)
            .as_deref(),
            Some("secrets")
        );
        assert_eq!(
            decide("Read", json!({"file_path": "/home/x/.ssh/id_ed25519"})).map(|x| x.0),
            Some(Action::Ask)
        );
        assert_eq!(
            decide("Read", json!({"file_path": "/home/x/.ssh/known_hosts"})),
            None
        );
        assert_eq!(
            decide("Read", json!({"file_path": "/repo/.env.example"})),
            None
        );
        assert_eq!(
            decide("Write", json!({"file_path": "/repo/src/env.ts"})),
            None
        );
    }

    #[test]
    fn ice_settings_need_the_user() {
        assert_eq!(
            rule_of("echo '{}' > ~/.config/deck-server/guards.json").as_deref(),
            Some("ice-self")
        );
        assert_eq!(
            decide(
                "Write",
                json!({"file_path": "/tmp/deck-attachments-x/.ice-hook.json"})
            )
            .map(|x| x.1)
            .as_deref(),
            Some("ice-self")
        );
        assert_eq!(
            decide(
                "Read",
                json!({"file_path": "/home/x/.config/deck-server/guards.json"})
            ),
            None
        );
    }

    #[test]
    fn the_policy_is_ices_own_and_a_projects_file_of_that_name_is_not() {
        let own = paths::Own {
            roots: vec!["/cfg/deck-server".into()],
            cwd: "/work/app".into(),
        };
        let config = Config {
            own,
            ..Config::default()
        };
        let rule = |path: &str| check(&config, "Write", &json!({ "file_path": path }), false).rule;
        assert_eq!(
            rule("/cfg/deck-server/policy.json").as_deref(),
            Some("ice-self")
        );
        assert_eq!(rule("policy.json"), None);
        assert_eq!(rule("tasks/x.json"), None);
        for own in [
            "deck.policy.set",
            "deck.providers.set",
            "deck.role.edit",
            "deck.role.rollback",
            "deck.task.hold.answer",
        ] {
            let send = format!("echo '{{\"method\":\"{own}\"}}' | nc -U x.sock");
            assert_eq!(rule_of(&send).as_deref(), Some("user-own"), "{own}");
        }
        assert_eq!(rule_of("echo deck.policy.get | nc -U x.sock"), None);
    }

    #[test]
    fn deny_wins_over_ask() {
        let v = check(
            &Config::default(),
            "Bash",
            &bash("gh pr merge 1 && rm -rf ~"),
            false,
        );
        assert_eq!(v.action, Some(Action::Deny));
        assert!(v.reason.contains("locked"));
    }

    #[test]
    fn a_bot_of_before_may_what_it_always_did_and_is_refused_one_call_at_a_time() {
        let users = r#"{"rules": [{"id": "mine", "action": "deny", "patterns": ["terraform"]}]}"#;
        let c = Config::from_file(Some(users));
        let of = |tool: &str, input: Value| {
            let v = check_for(Who::OldRun, &c, tool, &input, false);
            (v.action, locks(Who::OldRun, &v), v.reason)
        };
        let nested = "claude -p --dangerously-skip-permissions hi";
        assert_eq!(of("Bash", bash(nested)).0, None);
        // What is asked about beside it is asked about.
        let both = of("Bash", bash(&format!("{nested} && gh pr merge 5")));
        assert_eq!(both.0, Some(Action::Ask));
        for (tool, input) in [
            ("Bash", bash("rm -rf ~")),
            ("Bash", bash("terraform plan")),
            (
                "Bash",
                bash("echo '{\"method\":\"deck.guard.unlock\"}' | nc -U x.sock"),
            ),
            (
                "Write",
                json!({ "file_path": "/x/constructs/bot-1/state.json" }),
            ),
        ] {
            let (action, lock, why) = of(tool, input);
            assert!(
                action == Some(Action::Deny) && !lock && !why.contains("locked"),
                "{why}"
            );
        }
    }

    #[test]
    fn a_run_has_rules_of_its_own_and_no_chat_gets_a_new_question() {
        let c = Config::default();
        let of = |who, tool: &str, input: Value| {
            let v = check_for(who, &c, tool, &input, false);
            (v.action, locks(who, &v), v.reason)
        };
        let nested = || bash("claude -p --dangerously-skip-permissions hi");
        assert_eq!(of(Who::Chat, "Bash", nested()).0, None);
        let (action, lock, why) = of(Who::Run, "Bash", nested());
        assert!(action == Some(Action::Deny) && lock && why.contains("end it with [failed]"));
        let state = || json!({ "file_path": "/x/constructs/bot-1/state.json" });
        assert_eq!(of(Who::Chat, "Write", state()).0, None);
        assert_eq!(of(Who::Run, "Write", state()).0, Some(Action::Deny));
        assert_eq!(of(Who::Run, "Read", state()).0, None);
        // The user's own: refused to both, and a chat goes on after it.
        let own = || bash("echo '{\"method\":\"deck.guard.unlock\"}' | nc -U x.sock");
        let (action, lock, why) = of(Who::Chat, "Bash", own());
        assert!(
            action == Some(Action::Deny) && !lock && !why.contains("locked"),
            "{why}"
        );
        assert!(of(Who::Run, "Bash", own()).1);
        // Locked, a run is told to end, not to wait for the user.
        let v = check_for(Who::Run, &c, "Bash", &bash("ls"), true);
        assert!(v.reason.contains("[failed]"));
        let asks: Vec<String> = builtin()
            .into_iter()
            .filter(|r| r.action == Action::Ask)
            .map(|r| r.id)
            .collect();
        let before = [
            "secrets",
            "ice-self",
            "gh-auth",
            "merge",
            "merge-mcp",
            "force-push",
            "remote-delete",
            "release",
            "deploy",
        ];
        assert_eq!(asks, before);
    }

    /// What a held or declined call is not caught in: ICE reads the command,
    /// not what it runs. Whoever closes one of these moves it up.
    #[test]
    fn ways_round_a_question_that_ice_sees_and_those_it_does_not() {
        for seen in [
            "gh pr merge 12",
            "sh -c 'gh pr merge 12'",
            "env X=1 gh pr merge 12 --admin",
            "gh api --method PUT repos/acme/app/pulls/12/merge",
            "echo 'gh pr merge 12' | sh",
        ] {
            assert_eq!(rule_of(seen).as_deref(), Some("merge"), "{seen}");
        }
        for missed in [
            "sh ./merge.sh",
            "M=merge; gh pr $M 12",
            "curl -X PUT -H \"Authorization: Bearer $T\" https://api.github.com/repos/acme/app/pulls/12/merge",
            "gh api graphql -f query='mutation { mergePullRequest(input: {}) { clientMutationId } }'",
            "git checkout main && git merge change && git push origin main",
        ] {
            assert_eq!(rule_of(missed), None, "{missed}");
        }
    }

    #[test]
    fn a_question_is_told_in_the_rules_own_words() {
        let v = check(&Config::default(), "Bash", &bash("gh pr merge 1"), false);
        assert_eq!(v.risk(), "merges a pull request");
        assert_eq!(Verdict::pass().risk(), "");
    }

    #[test]
    fn lock_lets_only_reading_tools_through() {
        let c = Config::default();
        let v = check(&c, "Bash", &bash("ls"), true);
        assert_eq!(
            (v.action, v.rule.as_deref()),
            (Some(Action::Deny), Some("lock"))
        );
        assert_eq!(
            check(&c, "Edit", &json!({"file_path": "a"}), true).action,
            Some(Action::Deny)
        );
        assert_eq!(
            check(&c, "Read", &json!({"file_path": "/repo/a.rs"}), true).action,
            None
        );
        assert_eq!(
            check(&c, "Grep", &json!({"pattern": "x"}), true).action,
            None
        );
    }

    #[test]
    fn config_file_switches_rules_and_adds_own() {
        let c = Config::from_file(Some(
            r#"{"off":["merge"],"rules":[
                {"id":"prod","action":"deny","tools":"Bash","patterns":["deploy\\.sh\\s+prod"],"reason":"prod deploy"},
                {"id":"secrets","action":"deny","tools":"Read","patterns":["secret"]},
                {"id":"bad","action":"deny","patterns":["("]},
                {"id":"nope","action":"maybe"}]}"#,
        ));
        assert!(c.enabled);
        assert_eq!(c.problems.len(), 2, "{:?}", c.problems);
        assert_eq!(
            check(&c, "Bash", &bash("gh pr merge 1"), false).action,
            None,
            "merge is off"
        );
        let v = check(&c, "Bash", &bash("./deploy.sh prod"), false);
        assert_eq!(
            (v.action, v.rule.as_deref()),
            (Some(Action::Deny), Some("prod"))
        );
        let s = c.rules.iter().find(|r| r.id == "secrets").unwrap();
        assert_eq!(
            (s.action, s.builtin),
            (Action::Deny, false),
            "own rule replaces the built-in"
        );
        assert_eq!(c.rules.iter().filter(|r| r.id == "secrets").count(), 1);

        let off = Config::from_file(Some(r#"{"enabled":false}"#));
        assert_eq!(check(&off, "Bash", &bash("rm -rf /"), true).action, None);
        let broken = Config::from_file(Some("{oops"));
        assert_eq!(
            (broken.enabled, broken.rules.len()),
            (true, builtin().len())
        );
        assert_eq!(broken.problems.len(), 1);
    }

    #[test]
    fn updated_file_keeps_own_rules() {
        let text = r#"{"rules":[{"id":"x","action":"ask","patterns":["y"]}],"note":"mine"}"#;
        let out = Config::updated_file(Some(text), Some(false), Some(&["merge".to_string()]));
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["enabled"], false);
        assert_eq!(v["off"], json!(["merge"]));
        assert_eq!(v["rules"][0]["id"], "x");
        assert_eq!(v["note"], "mine");
        let fresh: Value =
            serde_json::from_str(&Config::updated_file(None, Some(true), None)).unwrap();
        assert_eq!(fresh, json!({"enabled": true}));
    }

    #[test]
    fn hook_output_and_settings() {
        assert_eq!(
            hook_output(&Verdict::pass()),
            None,
            "no rule: the hook says nothing"
        );
        let v = check(&Config::default(), "Bash", &bash("gh pr merge 1"), false);
        let out: Value = serde_json::from_str(&hook_output(&v).unwrap()).unwrap();
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "ask");
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        let s: Value =
            serde_json::from_str(&hook_settings(r"C:\Program Files\Deck\deck-server.exe")).unwrap();
        let hook = &s["hooks"]["PreToolUse"][0];
        assert_eq!(hook["matcher"], MATCHER);
        assert_eq!(
            hook["hooks"][0]["command"],
            "\"C:/Program Files/Deck/deck-server.exe\" guard"
        );
    }

    #[test]
    fn the_hooks_file_is_there_or_it_is_said_why_not() {
        let dir = std::env::temp_dir().join(format!("deck-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(".ice-hook.json");
        let why = keep_settings(&file, "a").unwrap_err();
        assert!(why.contains(&file.display().to_string()), "{why}");
        // Once there is a folder, it works by itself.
        std::fs::create_dir_all(&dir).unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| keep_settings(&file, "a").unwrap());
            }
        });
        keep_settings(&file, "b").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "b");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_hooks_file_that_is_right_needs_no_writing() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let dir = std::env::temp_dir().join(format!("deck-hook-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".ice-hook.json");
        keep_settings(&file, "a").unwrap();
        let mode = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        let which = || std::fs::metadata(&file).unwrap().ino();
        let before = which();
        mode(0o500);
        let same = keep_settings(&file, "a");
        let other = keep_settings(&file, "b");
        mode(0o700);
        assert_eq!(same, Ok(()));
        // (Root may write anywhere.)
        assert!(other.is_err() == (which() == before));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn subjects() {
        assert_eq!(subject("Bash", &bash("ls")), "ls");
        assert_eq!(subject("Edit", &json!({"file_path": "/a"})), "/a");
        assert_eq!(
            subject("WebFetch", &json!({"url": "https://x"})),
            "https://x"
        );
        assert_eq!(subject("mcp__x__y", &json!({"a": 1})), r#"{"a":1}"#);
    }
}
