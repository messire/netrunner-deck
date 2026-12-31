//! What a construct (a bot) is: the versioned contract an agent, Deck and
//! the node agree on (#68). The trigger says when, the work says what; the
//! same engine runs every combination.

use serde::{Deserialize, Serialize};

use crate::profile;
use crate::store::Files;

/// The contract every node speaks: what `node` and `list` have always said.
pub const CONTRACT: u32 = 1;
/// The newest one this build speaks (ADR 0016). A spec of a later one is
/// refused, never guessed at. What of it does something here: `FEATURES`.
pub const NEWEST: u32 = 2;
/// The parts of contract 2 this build does, and all that clients go by. A
/// part is named here once its module works, not before: until then a bot
/// that needs it does not start (`Engine::problems`).
pub const FEATURES: &[&str] = &[
    "life",
    "ledger",
    "holds",
    "queue",
    "migration",
    "postmortem",
    "backup",
    "diff",
    "confirm",
    "advice",
    "first",
    "harness",
];
/// What a contract 1 spec must not have.
const SECOND: [&str; 6] = ["goal", "accept", "effects", "life", "queue", "authors"];

pub const MAX_NAME: usize = 60;
const MAX_TEXT: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub contract: u32,
    pub name: String,
    /// One line for the user: what it watches and what it does.
    #[serde(default)]
    pub about: String,
    pub trigger: Trigger,
    pub work: Work,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub secrets: Vec<SecretRef>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub retry: Retry,
    /// Handed to every program of the bot as is (a repository, a channel).
    #[serde(default)]
    pub config: serde_json::Value,
    /// Work through what the source already holds on the first check too.
    /// Off: the first check only notes where the bot starts.
    #[serde(default)]
    pub backfill: bool,
    /// Authors whose events are dropped: the account the bot writes with.
    #[serde(default)]
    pub ignore_authors: Vec<String>,
    /// The format of what the bot keeps (cursor, data folder). A version with
    /// another number cannot go on from this one's state.
    #[serde(default = "one")]
    pub state_format: u32,
    /// Contract 2 from here on. Left out when empty: an older server refuses
    /// a contract 1 spec that has them. What is true when it did its work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// How one sees that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
    /// What a whole Claude Code does outside, in words: nothing checks it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<Life>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<Queue>,
    /// Only events of these authors are taken; none named: of everyone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
}

/// How long it lives, whatever starts its runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Life {
    pub kind: LifeKind,
    /// `until`: where the thing is, its id there and what must be true of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// RFC 3339. On `until` too: then time ends it without success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(default)]
    pub end: Ending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifeKind {
    /// Until one round did its work.
    Once,
    /// Until the source says so, twice.
    Until,
    Deadline,
    /// Until the user ends it: also what a bot without `life` is.
    Persistent,
}

/// Where a bot goes when its life is over. None of them deletes anything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    #[default]
    Stop,
    Archive,
    Dispose,
}

impl Life {
    pub fn deadline_ms(&self) -> Option<u64> {
        let at: jiff::Timestamp = self.deadline.as_deref()?.parse().ok()?;
        u64::try_from(at.as_millisecond()).ok()
    }

    fn check(&self, work: &Work) -> Result<(), String> {
        let until = self.kind == LifeKind::Until;
        for (name, v) in [
            ("source", &self.source),
            ("id", &self.id),
            ("condition", &self.condition),
        ] {
            match v {
                Some(_) if !until => return Err(format!("life.{name} belongs to until")),
                Some(t) if t.len() > 2000 => return Err(format!("life.{name} is too long")),
                v if until && v.as_ref().is_none_or(|t| t.trim().is_empty()) => {
                    return Err(format!("life.{name} is required for until"));
                }
                _ => {}
            }
        }
        let whole = work.agent.as_ref().is_some_and(|a| a.workspace.is_some());
        if until && work.done.is_none() && !whole {
            return Err(
                "life.until needs work.done: the program that asks the source whether it is over"
                    .into(),
            );
        }
        match (self.kind, &self.deadline) {
            (LifeKind::Deadline, None) => Err("life.deadline is required for deadline".into()),
            (LifeKind::Once | LifeKind::Persistent, Some(_)) => {
                Err("life.deadline belongs to deadline and until".into())
            }
            (_, Some(t)) if self.deadline_ms().is_none() => Err(format!(
                "life.deadline: {t} is not a time like 2027-01-31T18:00:00Z"
            )),
            _ => Ok(()),
        }
    }
}

/// Its events are tasks, each in a session of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Queue {
    pub active: u32,
    /// So long without progress starts a look at what is wrong.
    pub stall_s: u64,
    /// After this the user is asked; nothing is killed.
    pub task_max_s: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Queue {
            active: 3,
            stall_s: 900,
            task_max_s: 86400,
        }
    }
}

fn one() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Trigger {
    Interval {
        every_s: u64,
    },
    /// Five fields. Without `tz`: the node's own time zone.
    Cron {
        cron: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tz: Option<String>,
    },
    /// `check` runs all the time and prints events as they come.
    Live,
    /// Nothing runs until someone hands the node an event.
    Event,
}

/// The steps of the bot, each optional: look, think, write.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    /// Reads the source; prints one JSON object a line (docs/constructs.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Vec<String>>,
    /// Claude, once per event that got this far, without tools; with
    /// `workspace` a whole Claude Code, once per time that is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentStep>,
    /// The only step that writes outside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<Vec<String>>,
    /// Asks the source whether `act` got through, when that is not known. In
    /// a queue: whether what a session says it did is there (`confirm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<Vec<String>>,
    /// Contract 2: asks the source whether the bot's life is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<Vec<String>>,
}

impl Work {
    /// Its programs, by the name of their step.
    pub fn programs(&self) -> impl Iterator<Item = (&'static str, &Vec<String>)> {
        [
            ("check", &self.check),
            ("act", &self.act),
            ("verify", &self.verify),
            ("done", &self.done),
        ]
        .into_iter()
        .filter_map(|(name, argv)| Some((name, argv.as_ref()?)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStep {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Claude Code as in a chat in this folder: every tool, the user's skills
    /// and connectors, nobody asked. It looks, thinks and writes by itself,
    /// and what it has done is its own to remember.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// MCP servers and connectors a run cannot do without, by their name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connectors: Vec<String>,
    /// All it gets of the harness (feature `harness`); left out: everything
    /// the user has, as in a chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<Harness>,
    /// A call without tools before this step (feature `first`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<First>,
}

/// What a whole Claude Code has at hand and in its context, and nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Harness {
    /// Claude Code's own tools; left out: all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// `skill/NAME`, `agent/NAME`, `command/NAME`, `mcp/NAME` of the node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Files of the package or the workspace it is given in full.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instructions: Vec<String>,
}

/// The stage before the main one: it settles an event, or hands it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct First {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub unsure: Unsure,
}

/// What happens when the first stage cannot tell, or answers nonsense.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unsure {
    #[default]
    Next,
    /// The event waits for the user.
    Stop,
}

impl AgentStep {
    /// The command the prompt starts with (`/pr-review` → `pr-review`).
    pub fn command(&self) -> Option<&str> {
        let word = self.prompt.trim_start().strip_prefix('/')?;
        let word = word.split_whitespace().next()?;
        // `/home/me/x` is a path, not a command.
        (!word.contains('/')).then_some(word)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    #[serde(default)]
    pub network: bool,
    /// Folders or files it may read besides its own package.
    #[serde(default)]
    pub read: Vec<String>,
    /// Where it may write outside: each a kind and one exact target.
    #[serde(default)]
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub kind: String,
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Check,
    Act,
    Verify,
    Done,
}

/// A secret by reference: the value is read on the node when a step starts
/// and is given to the named steps only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRef {
    /// The variable the program finds it in.
    pub env: String,
    /// `vault:NAME` (the node's KEY VAULT) or `github` (its GitHub sign-in).
    pub from: String,
    #[serde(rename = "for")]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// One step may take this long; a live `check` this long to get ready.
    pub timeout_s: u64,
    pub processes: u32,
    pub memory_mb: u64,
    pub output_kb: u64,
    pub ai_per_day: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            timeout_s: 120,
            processes: 32,
            memory_mb: 1024,
            output_kb: 512,
            ai_per_day: 50,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Retry {
    /// Failures in a row until the bot stops trying and is FAILED.
    pub attempts: u32,
    /// The first pause; it doubles each time, up to an hour.
    pub backoff_s: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            attempts: 5,
            backoff_s: 30,
        }
    }
}

impl Retry {
    /// The pause after `failures` in a row.
    pub fn pause_ms(&self, failures: u32) -> u64 {
        let factor = 1u64 << failures.saturating_sub(1).min(16);
        self.backoff_s.saturating_mul(factor).min(3600) * 1000
    }
}

fn command_ok(name: &str, argv: &[String]) -> Result<(), String> {
    if argv.first().is_none_or(|x| x.trim().is_empty()) {
        return Err(format!("work.{name}: the command is empty"));
    }
    if argv.iter().any(|x| x.contains('\0')) {
        return Err(format!("work.{name}: the command has a NUL byte"));
    }
    Ok(())
}

fn words_ok(name: &str, list: &[String]) -> Result<(), String> {
    if list.len() > 50 || list.iter().any(|x| x.trim().is_empty() || x.len() > 2000) {
        return Err(format!("{name}: at most 50 lines of 1 to 2000 bytes"));
    }
    Ok(())
}

fn between(name: &str, value: u64, low: u64, high: u64) -> Result<(), String> {
    if (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(format!("{name} must be {low} to {high}, not {value}"))
    }
}

impl Spec {
    pub fn parse(mut value: serde_json::Value) -> Result<Spec, String> {
        // The version first: a newer contract has fields this one would only call unknown.
        match value.get("contract").and_then(serde_json::Value::as_u64) {
            Some(1) => {
                let had = SECOND.iter().find(|f| value.get(**f).is_some());
                let deep = [
                    ("/work/done", &"work.done"),
                    ("/work/agent/harness", &"work.agent.harness"),
                    ("/work/agent/first", &"work.agent.first"),
                ];
                let mut deep = deep.iter().filter(|(at, _)| value.pointer(at).is_some());
                if let Some(f) = had.or(deep.next().map(|(_, f)| *f)) {
                    return Err(format!("{f} needs contract 2"));
                }
            }
            Some(v) if v == u64::from(NEWEST) => {
                // A queue is told of its tasks; the look at the source only makes sure.
                if value.get("queue").is_some_and(|q| !q.is_null()) {
                    let trigger = &mut value["trigger"];
                    if trigger.is_null() {
                        *trigger = serde_json::json!({ "kind": "interval" });
                    }
                    if trigger["kind"] == "interval" && trigger["every_s"].is_null() {
                        trigger["every_s"] = 60.into();
                    }
                }
            }
            Some(v) => {
                return Err(format!(
                "contract {v} is not known here: this node speaks contract {CONTRACT} and {NEWEST}"
            ))
            }
            None => return Err(format!("contract is required ({CONTRACT} or {NEWEST})")),
        }
        let spec: Spec = serde_json::from_value(value).map_err(|e| format!("not a bot: {e}"))?;
        spec.check()?;
        Ok(spec)
    }

    pub fn check(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return Err(format!("name must be 1 to {MAX_NAME} characters"));
        }
        if self.about.len() > MAX_TEXT {
            return Err("about is too long".into());
        }
        let w = &self.work;
        for (name, argv) in w.programs() {
            command_ok(name, argv)?;
        }
        if w.check.is_none() && w.agent.is_none() && w.act.is_none() {
            return Err("work is empty: give check, agent or act".into());
        }
        if w.verify.is_some() && w.act.is_none() {
            // Without a queue there is no key that says what is looked for.
            if self.whole().is_none() {
                return Err("work.verify without work.act has nothing to verify".into());
            }
            if self.queue.is_none() {
                return Err("work.verify beside work.agent.workspace confirms the tasks of a queue: it needs queue (contract 2)".into());
            }
        }
        if let Some(a) = &w.agent {
            if a.prompt.trim().is_empty() || a.prompt.len() > MAX_TEXT {
                return Err("work.agent.prompt must be 1 to 16384 bytes".into());
            }
            profile::check(a)?;
            match &a.workspace {
                Some(dir) if !std::path::Path::new(dir).is_absolute() => {
                    return Err(format!(
                        "work.agent.workspace: {dir} is not an absolute path"
                    ));
                }
                // What a source says must not reach a Claude that may do anything.
                Some(_) if w.act.is_some() || (w.check.is_some() && self.queue.is_none()) => {
                    return Err("work.agent.workspace does the whole work itself: no act beside it, check and verify only with queue (contract 2)".into());
                }
                Some(_)
                    if self.queue.is_none()
                        && !matches!(
                            self.trigger,
                            Trigger::Interval { .. } | Trigger::Cron { .. }
                        ) =>
                {
                    return Err("work.agent.workspace runs by interval or cron only".into());
                }
                None if a.harness.is_some() => {
                    return Err("work.agent.harness needs work.agent.workspace: without it there is no harness at all".into());
                }
                None if !a.connectors.is_empty() => {
                    return Err("work.agent.connectors need work.agent.workspace".into());
                }
                _ => {}
            }
        }
        if let Some(f) = w.agent.as_ref().and_then(|a| a.first.as_ref()) {
            if f.prompt.trim().is_empty() || f.prompt.len() > MAX_TEXT {
                return Err("work.agent.first.prompt must be 1 to 16384 bytes".into());
            }
            let by_time =
                w.check.is_none() && self.queue.is_none() && self.trigger != Trigger::Event;
            if by_time {
                return Err("work.agent.first looks at an event: a bot by its time alone has none (it needs check, queue or the trigger event)".into());
            }
        }
        match &self.trigger {
            Trigger::Interval { every_s } => {
                between("trigger.every_s", *every_s, 10, 366 * 86400)?;
            }
            Trigger::Cron { cron, tz } => {
                crate::schedule::Cron::parse(cron)?;
                crate::schedule::zone(tz.as_deref())?;
            }
            Trigger::Live if w.check.is_none() => {
                return Err("a live bot needs work.check: the program that listens".into());
            }
            Trigger::Event if w.check.is_some() => {
                return Err(
                    "a bot started by events is handed them: work.check would never run".into(),
                );
            }
            Trigger::Live | Trigger::Event => {}
        }
        if w.act.is_some() && self.permissions.actions.is_empty() {
            return Err("work.act writes outside: name where in permissions.actions".into());
        }
        for a in &self.permissions.actions {
            if a.kind.trim().is_empty() || a.target.trim().is_empty() || a.target.contains('*') {
                return Err("permissions.actions: each needs a kind and one exact target".into());
            }
        }
        for r in &self.permissions.read {
            if !std::path::Path::new(r).is_absolute() {
                return Err(format!("permissions.read: {r} is not an absolute path"));
            }
        }
        if let Some(goal) = &self.goal {
            words_ok("goal", std::slice::from_ref(goal))?;
        }
        words_ok("accept", &self.accept)?;
        words_ok("effects", &self.effects)?;
        words_ok("authors", &self.authors)?;
        if let Some(life) = &self.life {
            life.check(w)?;
            if life.kind == LifeKind::Once && w.check.is_some() && !self.backfill {
                return Err("life once with work.check needs backfill: the first check would only note where it starts".into());
            }
        }
        if w.done.is_some() && self.life().kind != LifeKind::Until {
            return Err(
                "work.done looks whether life until is reached: without it, nothing asks".into(),
            );
        }
        if let Some(q) = &self.queue {
            if self.whole().is_none() {
                return Err(
                    "queue gives each task a session of its own: it needs work.agent.workspace"
                        .into(),
                );
            }
            if !matches!(
                self.trigger,
                Trigger::Interval { .. } | Trigger::Cron { .. }
            ) {
                return Err("queue is looked after by interval or cron; events can be handed to it all the same".into());
            }
            between("queue.active", q.active.into(), 1, 64)?;
            between("queue.stall_s", q.stall_s, 60, 86400)?;
            between("queue.task_max_s", q.task_max_s, 60, 30 * 86400)?;
        }
        for s in &self.secrets {
            let env_ok = !s.env.is_empty()
                && !s.env.starts_with(|c: char| c.is_ascii_digit())
                && s.env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !env_ok || crate::run::RESERVED_ENV.contains(&s.env.as_str()) {
                return Err(format!("secrets: {} cannot be a variable's name", s.env));
            }
            if s.from != "github" && s.from.strip_prefix("vault:").is_none_or(str::is_empty) {
                return Err(format!(
                    "secrets: {} must come from vault:NAME or github; a value never goes here",
                    s.env
                ));
            }
            if s.steps.is_empty() {
                return Err(format!("secrets: {} is for no step", s.env));
            }
        }
        let l = &self.limits;
        between("limits.timeout_s", l.timeout_s, 1, 3600)?;
        between("limits.processes", l.processes.into(), 1, 512)?;
        between("limits.memory_mb", l.memory_mb, 32, 65536)?;
        between("limits.output_kb", l.output_kb, 1, 16384)?;
        between("limits.ai_per_day", l.ai_per_day.into(), 0, 5000)?;
        between("retry.attempts", self.retry.attempts.into(), 1, 100)?;
        between("retry.backoff_s", self.retry.backoff_s, 1, 3600)?;
        Ok(())
    }

    /// The agent step when it is a whole Claude Code.
    pub fn whole(&self) -> Option<(&AgentStep, &str)> {
        let a = self.work.agent.as_ref()?;
        Some((a, a.workspace.as_deref()?))
    }

    /// Its life; without one it lives until the user ends it.
    pub fn life(&self) -> std::borrow::Cow<'_, Life> {
        use std::borrow::Cow;
        self.life.as_ref().map_or_else(
            || {
                Cow::Owned(Life {
                    kind: LifeKind::Persistent,
                    source: None,
                    id: None,
                    condition: None,
                    deadline: None,
                    end: Ending::Stop,
                })
            },
            Cow::Borrowed,
        )
    }

    /// The same for two bots that do the same thing, whatever they are called,
    /// whenever they run and whoever made them. The one notion of "the same
    /// bot": request keys, `similar` and the migration all go by it.
    pub fn identity(&self) -> String {
        let life = self.life();
        // In which order they were written says nothing.
        let mut actions: Vec<[&str; 2]> = (self.permissions.actions.iter())
            .map(|a| [a.kind.trim(), a.target.trim()])
            .collect();
        actions.sort_unstable();
        let mut effects: Vec<&str> = self.effects.iter().map(|e| e.trim()).collect();
        effects.sort_unstable();
        let agent = self.work.agent.as_ref();
        // serde_json keeps an object's keys sorted: the text is canonical.
        let all = serde_json::json!({
            "source": life.source, "id": life.id, "actions": actions, "effects": effects,
            "config": self.config, "workspace": agent.and_then(|a| a.workspace.as_deref()),
            "prompt": agent.map(|a| a.prompt.trim()),
        });
        crate::digest(all.to_string().as_bytes())
    }

    /// The rights no agent gives, not even on its own node: in words.
    pub fn whole_rights(&self, files: &Files) -> Vec<String> {
        let mut out: Vec<String> = self.whole_right().into_iter().collect();
        out.extend(self.fed_right(files));
        out.extend(self.whole().map_or(Vec::new(), |(a, _)| profile::rights(a)));
        out
    }

    fn whole_right(&self) -> Option<String> {
        self.whole()
            .map(|(_, dir)| format!("Claude Code with every tool and connector in {dir}"))
    }

    /// A Claude that may do anything reads what others wrote. Everything that
    /// decides what gets there is part of the right: another command, config,
    /// file or list of authors is another right.
    fn fed_right(&self, files: &Files) -> Option<String> {
        let (_, dir) = self.whole()?;
        let check = self.work.check.as_ref()?;
        let all = serde_json::json!([check, self.config, files, self.authors]);
        let who = if self.authors.is_empty() {
            "anyone who can write there".to_string()
        } else {
            self.authors.join(", ")
        };
        Some(format!(
            "that Claude Code in {dir} works on what `{}` finds, written by {who} (package {})",
            check.join(" "),
            &crate::digest(all.to_string().as_bytes())[..12]
        ))
    }

    /// Runs programs of its own, which need the node's isolation. Claude
    /// without tools reaches nothing.
    pub fn runs_programs(&self) -> bool {
        self.work.programs().next().is_some()
    }

    /// Is an event of `author` one of this bot's?
    pub fn hears(&self, author: Option<&str>) -> bool {
        self.authors.is_empty() || author.is_some_and(|a| self.authors.iter().any(|x| x == a))
    }

    /// May the bot write to `target`?
    pub fn may_write(&self, target: &str) -> bool {
        self.permissions.actions.iter().any(|a| a.target == target)
    }

    /// Everything it may do with these files, in words for the user.
    pub fn rights(&self, files: &Files) -> Vec<String> {
        let mut out = self.wants();
        // Beside the other right of a whole Claude Code: they are read together.
        let at = usize::from(self.whole_right().is_some());
        out.splice(at..at, self.fed_right(files));
        out
    }

    /// What `next` may do that this one, with the files it `had`, may not.
    /// Empty: the change needs no consent.
    pub fn gains(&self, had: &Files, next: &Spec, files: &Files) -> Vec<String> {
        let mut out = self.grows(next);
        let fed = next.fed_right(files);
        if fed != self.fed_right(had) {
            out.extend(fed);
        }
        out
    }

    fn wants(&self) -> Vec<String> {
        let mut nothing = self.clone();
        nothing.permissions = Permissions::default();
        nothing.secrets.clear();
        if let Some(a) = &mut nothing.work.agent {
            a.workspace = None;
        }
        nothing.grows(self)
    }

    fn grows(&self, next: &Spec) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(right) = next.whole_right() {
            if self.whole_right().as_ref() != Some(&right) {
                out.push(right);
            }
        }
        if let Some((agent, _)) = next.whole() {
            out.extend(profile::gains(self.whole().map(|(a, _)| a), agent));
        }
        if next.permissions.network && !self.permissions.network {
            out.push("network".to_string());
        }
        for r in &next.permissions.read {
            if !self.permissions.read.contains(r) {
                out.push(format!("read {r}"));
            }
        }
        for a in &next.permissions.actions {
            if !self.permissions.actions.contains(a) {
                out.push(format!("{} in {}", a.kind, a.target));
            }
        }
        for s in &next.secrets {
            let had: Vec<Step> = self
                .secrets
                .iter()
                .filter(|h| h.from == s.from)
                .flat_map(|h| h.steps.iter().copied())
                .collect();
            // `done` only reads, as `check` does.
            let may =
                |x: &Step| had.contains(x) || (*x == Step::Done && had.contains(&Step::Check));
            if !s.steps.iter().all(may) {
                out.push(format!("secret {}", s.from));
            }
        }
        if next.work.agent.is_some() && next.limits.ai_per_day > self.limits.ai_per_day {
            out.push(format!("{} AI calls a day", next.limits.ai_per_day));
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn reviewer() -> serde_json::Value {
        json!({
            "contract": 1, "name": "PR Reviewer",
            "trigger": { "kind": "interval", "every_s": 60 },
            "work": { "check": ["python3", "check.py"], "agent": { "prompt": "Review it." }, "act": ["python3", "act.py"], "verify": ["python3", "verify.py"] },
            "permissions": { "network": true, "actions": [{ "kind": "github.review", "target": "acme/app" }] },
            "secrets": [{ "env": "GH_TOKEN", "from": "github", "for": ["act"] }],
        })
    }

    /// tools/bots-acceptance/accept.py makes its bots of these.
    #[test]
    fn the_bots_of_the_acceptance_are_valid() {
        let text = include_str!("../../../../tools/bots-acceptance/bots.json");
        let text = text.replace(
            "@FOLDER",
            if cfg!(windows) {
                "C:/work"
            } else {
                "/home/me/work"
            },
        );
        let all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
        for (name, spec) in all {
            let old = name.starts_with("old-");
            let spec = Spec::parse(spec).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(spec.contract == 1, old, "{name}");
        }
    }

    fn refused(change: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut v = reviewer();
        change(&mut v);
        Spec::parse(v).unwrap_err()
    }

    #[test]
    fn a_whole_bot_reads_and_writes_the_same() {
        let s = Spec::parse(reviewer()).unwrap();
        assert_eq!(s.limits, Limits::default());
        let again = Spec::parse(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(s, again);
    }

    #[test]
    fn another_contract_is_refused_by_its_number() {
        assert!(refused(|v| v["contract"] = json!(3)).contains("contract 3 is not known"));
        assert!(refused(|v| {
            v.as_object_mut().unwrap().remove("contract");
        })
        .contains("required"));
    }

    #[test]
    fn what_cannot_work_is_refused_before_it_is_kept() {
        assert!(refused(|v| v["trigger"]["every_s"] = json!(1)).contains("every_s"));
        assert!(
            refused(|v| v["trigger"] = json!({"kind":"cron","cron":"61 * * * *"}))
                .contains("minute")
        );
        assert!(refused(
            |v| v["trigger"] = json!({"kind":"cron","cron":"* * * * *","tz":"Mars/Base"})
        )
        .contains("Mars/Base"));
        assert!(refused(|v| v["work"] = json!({})).contains("empty"));
        assert!(
            refused(|v| v["permissions"]["actions"] = json!([])).contains("permissions.actions")
        );
        assert!(
            refused(|v| v["permissions"]["actions"][0]["target"] = json!("acme/*"))
                .contains("exact")
        );
        assert!(
            refused(|v| v["secrets"][0]["from"] = json!("ghp_value")).contains("never goes here")
        );
        assert!(refused(|v| v["secrets"][0]["env"] = json!("PATH")).contains("PATH"));
        assert!(refused(|v| v["extra"] = json!(1)).contains("extra"));
    }

    #[test]
    fn only_a_wider_permission_needs_consent() {
        let old = Spec::parse(reviewer()).unwrap();
        let mut v = reviewer();
        v["trigger"]["every_s"] = json!(300);
        assert!(old.grows(&Spec::parse(v.clone()).unwrap()).is_empty());
        v["permissions"]["actions"][0]["target"] = json!("acme/other");
        v["secrets"][0]["for"] = json!(["check", "act"]);
        assert_eq!(
            old.grows(&Spec::parse(v).unwrap()),
            ["github.review in acme/other", "secret github"]
        );
    }

    #[test]
    fn a_whole_claude_stands_alone_and_is_a_right_of_its_own() {
        // Absolute on the system the test runs on.
        let dir = if cfg!(windows) {
            r"C:\srv\app"
        } else {
            "/srv/app"
        };
        let v = json!({
            "contract": 1, "name": "Reviewer", "trigger": { "kind": "interval", "every_s": 60 },
            "work": { "agent": { "prompt": "/pr-review now", "workspace": dir, "connectors": ["claude.ai Slack"] } },
            "limits": { "ai_per_day": 1440, "timeout_s": 1800 },
        });
        let s = Spec::parse(v.clone()).unwrap();
        assert_eq!(s.work.agent.as_ref().unwrap().command(), Some("pr-review"));
        let right = format!("Claude Code with every tool and connector in {dir}");
        assert_eq!(s.wants(), std::slice::from_ref(&right));
        let mut plain = s.clone();
        plain.work.agent.as_mut().unwrap().workspace = None;
        assert_eq!(plain.grows(&s), [right]);
        assert!(s.grows(&s).is_empty());

        let bad = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut v = v.clone();
            change(&mut v);
            Spec::parse(v).unwrap_err()
        };
        assert!(bad(&|v| v["work"]["agent"]["workspace"] = json!("app")).contains("absolute"));
        assert!(bad(&|v| v["work"]["check"] = json!(["x"])).contains("whole work"));
        assert!(bad(&|v| v["trigger"] = json!({ "kind": "event" })).contains("interval or cron"));
        assert!(bad(&|v| {
            v["work"]["agent"]
                .as_object_mut()
                .unwrap()
                .remove("workspace");
        })
        .contains("connectors"));
        let mut path = s.work.agent.unwrap();
        path.prompt = "/srv/app is the folder".into();
        assert_eq!(path.command(), None);
    }

    fn second(change: impl FnOnce(&mut serde_json::Value)) -> Result<Spec, String> {
        let mut v = reviewer();
        v["contract"] = json!(2);
        change(&mut v);
        Spec::parse(v)
    }

    #[test]
    fn contract_1_takes_none_of_contract_2_and_is_written_without_it() {
        for f in SECOND {
            assert_eq!(
                refused(|v| v[f] = json!("x")),
                format!("{f} needs contract 2")
            );
        }
        assert!(refused(|v| v["work"]["done"] = json!(["x"])).contains("work.done needs"));
        // An older server refuses fields it does not know.
        let text = serde_json::to_string(&Spec::parse(reviewer()).unwrap()).unwrap();
        assert!(
            !SECOND.iter().any(|f| text.contains(&format!("\"{f}\""))),
            "{text}"
        );
        assert!(!text.contains("done"), "{text}");
        assert!(second(|_| ()).is_ok(), "all of it is optional");
    }

    #[test]
    fn a_life_that_could_never_end_or_ends_unseen_is_refused() {
        let until = json!({ "kind": "until", "source": "github", "id": "acme/app#12", "condition": "merged",
            "deadline": "2027-01-31T18:00:00Z", "end": "archive" });
        let s = second(|v| {
            v["life"] = until.clone();
            v["work"]["done"] = json!(["python3", "done.py"]);
            v["secrets"][0]["for"] = json!(["act", "done"]);
        })
        .unwrap();
        assert_eq!(s.life().deadline_ms(), Some(1_801_418_400_000));
        assert_eq!(Spec::parse(serde_json::to_value(&s).unwrap()).unwrap(), s);
        let bad = |life: serde_json::Value| second(|v| v["life"] = life).unwrap_err();
        assert!(bad(until).contains("work.done"));
        assert!(
            bad(json!({ "kind": "until", "source": "x", "id": "y" })).contains("life.condition")
        );
        assert!(bad(json!({ "kind": "deadline" })).contains("required"));
        assert!(bad(json!({ "kind": "deadline", "deadline": "tomorrow" })).contains("tomorrow"));
        assert!(
            bad(json!({ "kind": "persistent", "deadline": "2027-01-31T18:00:00Z" }))
                .contains("belongs")
        );
        assert!(bad(json!({ "kind": "once", "id": "x" })).contains("belongs to until"));
        assert!(bad(json!({ "kind": "once" })).contains("backfill"));
        assert!(
            second(|v| (v["life"], v["backfill"]) = (json!({ "kind": "once" }), json!(true)))
                .is_ok()
        );
        assert!(second(|v| v["work"]["done"] = json!(["x"]))
            .unwrap_err()
            .contains("until"));
    }

    #[test]
    fn a_queue_looks_every_minute_and_has_its_limits() {
        let dir = std::env::temp_dir();
        let queue = |v: &mut serde_json::Value| {
            (v["queue"], v["trigger"]) = (json!({}), serde_json::Value::Null);
            v["work"] = json!({ "agent": { "prompt": "x", "workspace": dir } });
        };
        let s = second(queue).unwrap();
        assert_eq!(s.queue, Some(Queue::default()));
        assert_eq!(s.trigger, Trigger::Interval { every_s: 60 });
        assert!(second(|v| v["queue"] = json!({}))
            .unwrap_err()
            .contains("workspace"));
        assert!(second(|v| {
            queue(v);
            v["queue"] = json!({ "active": 0 });
        })
        .unwrap_err()
        .contains("queue.active"));
        assert!(second(|v| v["trigger"] = json!({ "kind": "interval" })).is_err());
    }

    #[test]
    fn a_check_that_feeds_a_whole_claude_is_a_right_that_any_change_asks_again() {
        let dir = if cfg!(windows) {
            r"C:\srv\app"
        } else {
            "/srv/app"
        };
        let v = json!({
            "contract": 2, "name": "Threads", "queue": {}, "config": { "room": "R1" },
            "work": { "check": ["python3", "check.py"], "agent": { "prompt": "/answer", "workspace": dir } },
        });
        let made = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut v = v.clone();
            change(&mut v);
            Spec::parse(v)
        };
        let s = made(&|_| ()).unwrap();
        let files: Files = [("check.py".to_string(), "pass".to_string())].into();
        let rights = s.rights(&files);
        assert!(
            rights[0].starts_with("Claude Code with every tool"),
            "{rights:?}"
        );
        assert!(
            rights[1].contains("python3 check.py") && rights[1].contains("anyone"),
            "{rights:?}"
        );
        assert_eq!(s.whole_rights(&files), rights);
        let asks = |next: &Spec, f: &Files| s.gains(&files, next, f).len();
        assert_eq!(asks(&s, &files), 0);
        assert_eq!(
            asks(&made(&|v| v["name"] = json!("Other")).unwrap(), &files),
            0
        );
        let changes: [&dyn Fn(&mut serde_json::Value); 3] = [
            &|v| v["config"]["room"] = json!("R2"),
            &|v| v["work"]["check"][1] = json!("other.py"),
            &|v| v["authors"] = json!(["dev"]),
        ];
        for c in changes {
            assert_eq!(asks(&made(c).unwrap(), &files), 1);
        }
        assert_eq!(
            asks(&s, &[("check.py".to_string(), "other".to_string())].into()),
            1
        );
        let without = made(&|v| {
            v.as_object_mut().unwrap().remove("queue");
            v["trigger"] = json!({ "kind": "interval", "every_s": 60 });
        });
        assert!(without.unwrap_err().contains("only with queue"));
        assert!(made(&|v| v["work"]["act"] = json!(["x"])).is_err());
    }

    #[test]
    fn the_same_bot_is_the_same_whatever_it_is_called() {
        let made = |change: &dyn Fn(&mut serde_json::Value)| {
            second(|v| {
                v["config"] = json!({ "repo": "acme/app", "room": "R1" });
                v["effects"] = json!(["posts", "merges"]);
                change(v);
            })
            .unwrap()
            .identity()
        };
        let it = made(&|_| ());
        assert_eq!(it.len(), 64);
        let same: [&dyn Fn(&mut serde_json::Value); 4] = [
            &|v| v["name"] = json!("Another"),
            &|v| v["trigger"]["every_s"] = json!(600),
            // As a text, so that the keys come in this order.
            &|v| v["config"] = serde_json::from_str(r#"{"room":"R1","repo":"acme/app"}"#).unwrap(),
            &|v| v["effects"] = json!(["merges", "posts "]),
        ];
        for c in same {
            assert_eq!(made(c), it);
        }
        let others: [&dyn Fn(&mut serde_json::Value); 4] = [
            &|v| v["config"]["room"] = json!("R2"),
            &|v| v["work"]["agent"]["prompt"] = json!("Merge it."),
            &|v| v["permissions"]["actions"][0]["target"] = json!("acme/other"),
            &|v| v["effects"] = json!(["posts"]),
        ];
        for c in others {
            assert_ne!(made(c), it);
        }
    }

    #[test]
    fn a_secret_of_the_check_may_go_to_done_without_asking() {
        let made = |steps: serde_json::Value| {
            second(|v| {
                v["life"] = json!({ "kind": "until", "source": "s", "id": "1", "condition": "c" });
                v["work"]["done"] = json!(["x"]);
                v["secrets"][0]["for"] = steps;
            })
            .unwrap()
        };
        let had = made(json!(["check"]));
        assert!(had.grows(&made(json!(["check", "done"]))).is_empty());
        assert_eq!(had.grows(&made(json!(["check", "act"]))), ["secret github"]);
        assert_eq!(
            made(json!(["act"])).grows(&made(json!(["act", "done"]))),
            ["secret github"]
        );
    }

    #[test]
    fn pauses_double_up_to_an_hour() {
        let r = Retry {
            attempts: 5,
            backoff_s: 30,
        };
        assert_eq!(
            [1, 2, 3, 20].map(|n| r.pause_ms(n)),
            [30_000, 60_000, 120_000, 3_600_000]
        );
    }
}
