//! What a construct (a bot) is: the versioned contract an agent, Deck and
//! the node agree on (#68). The trigger says when, the work says what; the
//! same engine runs every combination.

use serde::{Deserialize, Serialize};

/// The contract this build speaks. A spec of another one is refused, never
/// guessed at.
pub const CONTRACT: u32 = 1;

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
    /// Claude, once per event that got this far. It has no tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentStep>,
    /// The only step that writes outside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<Vec<String>>,
    /// Asks the source whether `act` got through, when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStep {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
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

fn command_ok(name: &str, argv: &Option<Vec<String>>) -> Result<(), String> {
    match argv {
        Some(a) if a.is_empty() || a[0].trim().is_empty() => {
            Err(format!("work.{name}: the command is empty"))
        }
        Some(a) if a.iter().any(|x| x.contains('\0')) => {
            Err(format!("work.{name}: the command has a NUL byte"))
        }
        _ => Ok(()),
    }
}

fn between(name: &str, value: u64, low: u64, high: u64) -> Result<(), String> {
    if (low..=high).contains(&value) {
        Ok(())
    } else {
        Err(format!("{name} must be {low} to {high}, not {value}"))
    }
}

impl Spec {
    pub fn parse(value: serde_json::Value) -> Result<Spec, String> {
        // The version first: a newer contract has fields this one would only call unknown.
        match value.get("contract").and_then(serde_json::Value::as_u64) {
            Some(v) if v == u64::from(CONTRACT) => {}
            Some(v) => {
                return Err(format!(
                    "contract {v} is not known here: this node speaks contract {CONTRACT}"
                ))
            }
            None => return Err(format!("contract is required ({CONTRACT})")),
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
        command_ok("check", &w.check)?;
        command_ok("act", &w.act)?;
        command_ok("verify", &w.verify)?;
        if w.check.is_none() && w.agent.is_none() && w.act.is_none() {
            return Err("work is empty: give check, agent or act".into());
        }
        if w.verify.is_some() && w.act.is_none() {
            return Err("work.verify without work.act has nothing to verify".into());
        }
        if let Some(a) = &w.agent {
            if a.prompt.trim().is_empty() || a.prompt.len() > MAX_TEXT {
                return Err("work.agent.prompt must be 1 to 16384 bytes".into());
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
        between("limits.ai_per_day", l.ai_per_day.into(), 0, 1000)?;
        between("retry.attempts", self.retry.attempts.into(), 1, 100)?;
        between("retry.backoff_s", self.retry.backoff_s, 1, 3600)?;
        Ok(())
    }

    /// Runs programs of its own, which need the node's isolation. Claude
    /// without tools reaches nothing.
    pub fn runs_programs(&self) -> bool {
        self.work.check.is_some() || self.work.act.is_some()
    }

    /// May the bot write to `target`?
    pub fn may_write(&self, target: &str) -> bool {
        self.permissions.actions.iter().any(|a| a.target == target)
    }

    /// Everything it may do, in words for the user.
    pub fn wants(&self) -> Vec<String> {
        let mut nothing = self.clone();
        nothing.permissions = Permissions::default();
        nothing.secrets.clear();
        nothing.grows(self)
    }

    /// What `next` may do that this one may not, in words for the user.
    /// Empty: the change needs no consent.
    pub fn grows(&self, next: &Spec) -> Vec<String> {
        let mut out = Vec::new();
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
            if s.steps.iter().any(|x| !had.contains(x)) {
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
        assert!(refused(|v| v["contract"] = json!(2)).contains("contract 2 is not known"));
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
