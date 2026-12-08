//! Workflows over Deck tasks (OR-05): a minimal profile (one task), a
//! managed one (the task, then the user's checks), and an orchestrated one
//! (executor → checks → critic → judge, with a bounded loop of fixes).
//!
//! Each role is a separate Deck task in its own session (pane) on the
//! same workspace and the same subscription account: no role sees another
//! role's conversation, only what Deck writes into its goal (the goal, the
//! rules, file references with their hashes, check results, findings and
//! the verdict). Deck decides every transition; a role's text alone never
//! ends a workflow as approved:
//!
//! * the required checks pass on the files as they are now (Deck runs them);
//! * a critic's finding is proven only by a failing check or an exact
//!   quote found in the file at the judged revision;
//! * the judge's verdict names that revision, the files have not changed
//!   since, and every proven finding is fixed or dismissed with a reason.
//!
//! Anything missing (no structured answer, a stale revision, a role task
//! that failed or whose outcome is unknown) blocks the workflow with its
//! reason; nothing is approved by default and nothing uncertain is sent
//! again. The loop is bounded by rounds, by turns per role task and by
//! time, and stops when a round changes nothing.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{Entry, Mark, Store, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// One task; no checks, no other roles.
    Minimal,
    /// The task, then the required checks; a failure goes back for a fix.
    Managed,
    /// Executor, checks, critic and judge.
    Orchestrated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Executor,
    Critic,
    Judge,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Executor => "executor",
            Role::Critic => "critic",
            Role::Judge => "judge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budgets {
    /// Executor rounds, the first included.
    pub max_rounds: u32,
    /// Turns each role task may send (its own limit, OR-02).
    pub role_turns: u32,
    /// Wall time of the whole workflow.
    pub max_duration_ms: u64,
}

impl Default for Budgets {
    fn default() -> Self {
        Budgets {
            max_rounds: 3,
            role_turns: 2,
            max_duration_ms: 4 * 3600 * 1000,
        }
    }
}

pub const MAX_ROUNDS: u32 = 10;
pub const MAX_FILES: usize = 20;
pub const MAX_RULES: usize = 50;
pub const MAX_FINDINGS: usize = 30;
const TAIL_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowSpec {
    pub id: String,
    pub goal: String,
    /// The project's rules and the user's constraints: in every role's goal.
    pub rules: Vec<String>,
    pub profile: Profile,
    /// Sessions (panes) per role; the critic and judge only when
    /// orchestrated, each different from the others.
    pub panes: BTreeMap<Role, String>,
    pub workspace: String,
    /// The result's files, relative to the workspace.
    pub files: Vec<String>,
    /// The user's checks (OR-04 ids) that must pass.
    pub checks: Vec<String>,
    pub budgets: Budgets,
    /// The subscription account (hash) every role's session must use.
    pub identity: String,
    pub created_ms: u64,
}

/// A file as Deck saw it after the executor's turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSeen {
    pub path: String,
    /// `None`: the file is missing.
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

/// The digest of a set of files: what a verdict names.
pub fn revision_of(files: &[FileSeen]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for f in files {
        h.update(f.path.as_bytes());
        h.update([0]);
        h.update(f.sha256.as_deref().unwrap_or("missing").as_bytes());
        h.update([0]);
    }
    h.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    pub id: String,
    pub passed: bool,
    /// How it ended: `exit 0`, `exit 3`, `timed out`, ….
    pub ended: String,
    /// The end of its output, cut, left out if it looks like a secret.
    pub tail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Evidence {
    /// A required check that failed in this round.
    Check {
        check: String,
    },
    /// Exact text found in the file at this round's revision.
    File {
        path: String,
        quote: String,
    },
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub claim: String,
    pub evidence: Evidence,
    /// Deck checked the evidence; `why` says how.
    pub proven: bool,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub approve: bool,
    /// The revision the judge says it judged.
    pub revision: String,
    pub reasons: Vec<String>,
    /// Proven findings the judge does not hold against the result, and why.
    pub dismissed: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Round {
    pub n: u32,
    pub executor: Option<String>,
    pub files: Vec<FileSeen>,
    pub revision: Option<String>,
    pub checks: Vec<CheckRun>,
    pub critic: Option<String>,
    pub findings: Option<Vec<Finding>>,
    pub judge: Option<String>,
    pub verdict: Option<Verdict>,
    /// Why the round ended the way it did.
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Minimal profile: the executor answered (the user reviews it).
    Answered,
    /// Every required check passed and, when orchestrated, the judge
    /// approved the current revision.
    Approved,
    /// The budget ran out before an approval: the last round's result
    /// stands, not approved.
    Partial,
    /// Deck cannot go on without the user (see the reason).
    Blocked,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Stage {
    /// A role's task: to be created (`task` none) or running.
    Role {
        role: Role,
        task: Option<String>,
    },
    /// Deck runs the required checks.
    Checking,
    /// A role's task waits for the subscription (OR-01): nothing else runs.
    Waiting {
        role: Role,
        task: String,
        reasons: Vec<String>,
    },
    Finished {
        outcome: Outcome,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub spec: WorkflowSpec,
    pub stage: Stage,
    pub rounds: Vec<Round>,
    /// Bumped by every change; user commands name it.
    pub version: u64,
    /// Every transition with its reason, oldest first.
    pub log: Vec<(u64, String)>,
}

/// How a role's task ended, as the driver saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum TaskEnd {
    /// The answer stays in the task's own journal; only its size here.
    Done {
        bytes: usize,
    },
    Waiting {
        reasons: Vec<String>,
    },
    Failed {
        reason: String,
    },
    Cancelled,
    Uncertain {
        detail: String,
    },
}

/// What the driver should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Create (journaled intent first) and start the role's task.
    StartRole {
        role: Role,
        goal: String,
    },
    RunChecks,
    /// A role's task is running or waiting: nothing to do until it ends.
    Wait,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowEntry {
    Created {
        spec: WorkflowSpec,
    },
    /// About to create the role's task for `round`.
    RoleIntent {
        workflow: String,
        key: String,
        role: Role,
        /// The goal the task is created with (recovery finds it by this).
        #[serde(default)]
        goal: String,
    },
    /// Created; started next (a restart starts it if still queued).
    RoleTask {
        workflow: String,
        key: String,
        role: Role,
        task: String,
    },
    /// Creating it failed: nothing was started.
    RoleNotStarted {
        workflow: String,
        key: String,
        reason: String,
    },
    /// An intent a restart left open, closed without a task: the role's
    /// task is created again (none was started).
    RoleRetried {
        workflow: String,
        key: String,
    },
    TaskEnded {
        workflow: String,
        task: String,
        end: TaskEnd,
    },
    Checked {
        workflow: String,
        files: Vec<FileSeen>,
        checks: Vec<CheckRun>,
    },
    Critiqued {
        workflow: String,
        task: String,
        findings: Result<Vec<Finding>, String>,
    },
    Judged {
        workflow: String,
        task: String,
        verdict: Result<Verdict, String>,
        /// The files' revision when the verdict came.
        current: String,
    },
    /// The role's task left the subscription wait (the user started it again).
    Resumed {
        workflow: String,
    },
    Revised {
        workflow: String,
        goal: Option<String>,
        rules: Option<Vec<String>>,
    },
    Cancelled {
        workflow: String,
    },
    /// The wall-time budget ran out (the driver saw it).
    Expired {
        workflow: String,
    },
}

impl Entry for WorkflowEntry {
    fn mark(&self) -> Mark<'_> {
        match self {
            WorkflowEntry::RoleIntent { key, .. } => Mark::Intent(key),
            WorkflowEntry::RoleTask { key, .. }
            | WorkflowEntry::RoleNotStarted { key, .. }
            | WorkflowEntry::RoleRetried { key, .. } => Mark::Outcome(key),
            _ => Mark::Other,
        }
    }
}

impl WorkflowEntry {
    fn workflow(&self) -> &str {
        match self {
            WorkflowEntry::Created { spec } => &spec.id,
            WorkflowEntry::RoleIntent { workflow, .. }
            | WorkflowEntry::RoleTask { workflow, .. }
            | WorkflowEntry::RoleNotStarted { workflow, .. }
            | WorkflowEntry::RoleRetried { workflow, .. }
            | WorkflowEntry::TaskEnded { workflow, .. }
            | WorkflowEntry::Checked { workflow, .. }
            | WorkflowEntry::Critiqued { workflow, .. }
            | WorkflowEntry::Judged { workflow, .. }
            | WorkflowEntry::Resumed { workflow }
            | WorkflowEntry::Revised { workflow, .. }
            | WorkflowEntry::Cancelled { workflow }
            | WorkflowEntry::Expired { workflow } => workflow,
        }
    }
}

/// Checks a new workflow's spec.
pub fn validate(spec: &WorkflowSpec) -> Result<(), String> {
    crate::context::check_goal(&spec.goal).map_err(|e| e.to_string())?;
    if spec.rules.len() > MAX_RULES {
        return Err(format!("at most {MAX_RULES} rules"));
    }
    for r in &spec.rules {
        if r.trim().is_empty() || r.len() > 2048 {
            return Err("a rule is empty or longer than 2 KiB".into());
        }
        if let Some(what) = crate::artifact::find_secret(r) {
            return Err(format!("a rule looks like it holds a secret ({what})"));
        }
    }
    let b = spec.budgets;
    if b.max_rounds == 0 || b.max_rounds > MAX_ROUNDS || b.role_turns == 0 || b.max_duration_ms == 0
    {
        return Err(format!(
            "budgets: rounds 1..={MAX_ROUNDS}, turns and time above zero"
        ));
    }
    let executor = spec
        .panes
        .get(&Role::Executor)
        .ok_or("the executor's session is required")?;
    match spec.profile {
        Profile::Orchestrated => {
            let critic = spec
                .panes
                .get(&Role::Critic)
                .ok_or("the critic's session is required")?;
            let judge = spec
                .panes
                .get(&Role::Judge)
                .ok_or("the judge's session is required")?;
            if critic == executor || judge == executor || critic == judge {
                return Err("each role needs its own session".into());
            }
            if spec.files.is_empty() {
                return Err("the files to review are required".into());
            }
        }
        Profile::Managed => {
            if spec.panes.len() != 1 {
                return Err("a managed workflow has only the executor".into());
            }
            if spec.checks.is_empty() {
                return Err("a managed workflow needs at least one check".into());
            }
        }
        Profile::Minimal => {
            if spec.panes.len() != 1 || !spec.checks.is_empty() {
                return Err("a minimal workflow is one task, without checks".into());
            }
        }
    }
    if spec.files.len() > MAX_FILES {
        return Err(format!("at most {MAX_FILES} files"));
    }
    for f in &spec.files {
        if crate::artifact::written_outside(f) || f.trim().is_empty() {
            return Err(format!("{f}: a file is a relative path in the workspace"));
        }
    }
    Ok(())
}

fn round_key(wf: &Workflow, role: Role) -> String {
    format!("{}:{}:{}", wf.spec.id, wf.rounds.len(), role.name())
}

impl Workflow {
    fn new(spec: WorkflowSpec) -> Self {
        Workflow {
            spec,
            stage: Stage::Role {
                role: Role::Executor,
                task: None,
            },
            rounds: vec![Round {
                n: 1,
                ..Round::default()
            }],
            version: 1,
            log: Vec::new(),
        }
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.stage, Stage::Finished { .. })
    }

    fn round(&mut self) -> &mut Round {
        self.rounds.last_mut().expect("a workflow has a round")
    }

    fn current(&self) -> &Round {
        self.rounds.last().expect("a workflow has a round")
    }

    /// The task of the role that runs now, if any.
    pub fn active_task(&self) -> Option<&str> {
        match &self.stage {
            Stage::Role { task, .. } => task.as_deref(),
            Stage::Waiting { task, .. } => Some(task),
            _ => None,
        }
    }

    fn finish(&mut self, outcome: Outcome, reason: impl Into<String>) {
        let reason = reason.into();
        self.round().outcome.get_or_insert_with(|| reason.clone());
        self.stage = Stage::Finished { outcome, reason };
    }

    /// After a rejected round: the next one, or the end of the budget, or
    /// no progress.
    fn next_round(&mut self, why: String, now_ms: u64) {
        self.round().outcome = Some(why.clone());
        let n = self.rounds.len() as u32;
        if n >= self.spec.budgets.max_rounds {
            self.finish(
                Outcome::Partial,
                format!(
                    "{n} of {} rounds used; last: {why}",
                    self.spec.budgets.max_rounds
                ),
            );
            return;
        }
        if self.out_of_time(now_ms) {
            return;
        }
        self.rounds.push(Round {
            n: n + 1,
            ..Round::default()
        });
        self.stage = Stage::Role {
            role: Role::Executor,
            task: None,
        };
    }

    fn out_of_time(&mut self, now_ms: u64) -> bool {
        if now_ms.saturating_sub(self.spec.created_ms) > self.spec.budgets.max_duration_ms {
            self.finish(Outcome::Partial, "the workflow's time budget is used");
            return true;
        }
        false
    }

    /// What the driver should do now.
    pub fn next_action(&self) -> Action {
        match &self.stage {
            Stage::Finished { .. } => Action::Done,
            Stage::Checking => Action::RunChecks,
            Stage::Waiting { .. } | Stage::Role { task: Some(_), .. } => Action::Wait,
            Stage::Role { role, task: None } => Action::StartRole {
                role: *role,
                goal: self.role_goal(*role),
            },
        }
    }

    /// The goal Deck writes for a role: all it knows of the workflow.
    pub fn role_goal(&self, role: Role) -> String {
        let s = &self.spec;
        let r = self.current();
        let mut out = Vec::new();
        let rounds = s.budgets.max_rounds;
        out.push(format!(
            "You are the {} in a Deck workflow (round {} of at most {rounds}).",
            role.name(),
            r.n
        ));
        out.push(format!("Goal:\n{}", s.goal));
        if !s.rules.is_empty() {
            out.push(format!(
                "Rules (always apply):\n{}",
                s.rules
                    .iter()
                    .map(|r| format!("- {r}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        if !s.files.is_empty() {
            out.push(format!("Files of the result: {}", s.files.join(", ")));
        }
        if !s.checks.is_empty() {
            out.push(format!(
                "Deck runs these checks on them: {}",
                s.checks.join(", ")
            ));
        }
        match role {
            Role::Executor => {
                if let Some(prev) = self.rounds.iter().rev().nth(1) {
                    out.push(format!(
                        "The previous round was not accepted. Fix this:\n{}",
                        fix_list(prev)
                    ));
                }
                out.push(
                    "Do the work in the workspace, then reply with a short summary of what you changed."
                        .into(),
                );
            }
            Role::Critic => {
                out.push(format!(
                    "Revision {} of the files:\n{}\nCheck results:\n{}",
                    r.revision.as_deref().unwrap_or("?"),
                    files_list(&r.files),
                    checks_list(&r.checks)
                ));
                out.push(CRITIC_FORMAT.into());
            }
            Role::Judge => {
                out.push(format!(
                    "Revision {} of the files:\n{}\nCheck results:\n{}\nThe critic's findings (proven means Deck verified the evidence):\n{}",
                    r.revision.as_deref().unwrap_or("?"),
                    files_list(&r.files),
                    checks_list(&r.checks),
                    findings_list(r.findings.as_deref().unwrap_or(&[]))
                ));
                out.push(JUDGE_FORMAT.into());
            }
        }
        out.join("\n\n")
    }
}

const CRITIC_FORMAT: &str = "Review the files against the goal and the rules. \
Read them with your read-only file tools (Read, Grep, Glob); do not run commands and do not change any file. \
Reply with only a JSON object: {\"findings\": [{\"claim\": \"what is wrong\", \"evidence\": {\"check\": \"<check id that failed>\"} or {\"file\": \"<path>\", \"quote\": \"<exact text from the file>\"}}]}. \
An empty list means you found no violation. A finding without such evidence is marked unproven.";

const JUDGE_FORMAT: &str = "Decide whether the files at this revision meet the goal and the rules. \
Read them with your read-only file tools (Read, Grep, Glob); do not run commands and do not change any file. \
Reply with only a JSON object: {\"verdict\": \"approve\" or \"reject\", \"revision\": \"<the revision above>\", \"reasons\": [\"...\"], \"dismissed\": [{\"finding\": \"<id>\", \"reason\": \"...\"}]}. \
Approve only if the goal is met; a proven finding you do not hold against the result must be dismissed with a reason.";

fn files_list(files: &[FileSeen]) -> String {
    files
        .iter()
        .map(|f| match (&f.sha256, f.size) {
            (Some(h), Some(n)) => {
                format!("- {} ({n} bytes, sha256 {})", f.path, &h[..12.min(h.len())])
            }
            _ => format!("- {} (missing)", f.path),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn checks_list(checks: &[CheckRun]) -> String {
    if checks.is_empty() {
        return "- none".into();
    }
    checks
        .iter()
        .map(|c| {
            let tail = if c.passed || c.tail.is_empty() {
                String::new()
            } else {
                format!("\n  output end: {}", c.tail.replace('\n', "\n  "))
            };
            format!(
                "- {}: {} ({}){tail}",
                c.id,
                if c.passed { "passed" } else { "FAILED" },
                c.ended
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn findings_list(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "- none".into();
    }
    findings
        .iter()
        .map(|f| {
            format!(
                "- {} [{}]: {} ({})",
                f.id,
                if f.proven { "proven" } else { "unproven" },
                f.claim,
                f.why
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the executor must fix after `r`.
fn fix_list(r: &Round) -> String {
    let mut out = Vec::new();
    for f in &r.files {
        if f.sha256.is_none() {
            out.push(format!("- the file {} is missing", f.path));
        }
    }
    for c in r.checks.iter().filter(|c| !c.passed) {
        out.push(format!(
            "- the check {} failed ({}): {}",
            c.id, c.ended, c.tail
        ));
    }
    let dismissed = r
        .verdict
        .as_ref()
        .map(|v| v.dismissed.clone())
        .unwrap_or_default();
    for f in r.findings.iter().flatten() {
        if f.proven && !dismissed.contains_key(&f.id) {
            out.push(format!("- {}: {}", f.id, f.claim));
        }
    }
    if let Some(v) = &r.verdict {
        for reason in &v.reasons {
            out.push(format!("- judge: {reason}"));
        }
    }
    if out.is_empty() {
        out.push(format!(
            "- {}",
            r.outcome.as_deref().unwrap_or("the round was not accepted")
        ));
    }
    out.join("\n")
}

/// The JSON object in a role's answer: the whole answer, or the first
/// fenced or braced object in it.
fn json_in(answer: &str) -> Option<Value> {
    let t = answer.trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        return v.is_object().then_some(v);
    }
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str::<Value>(&t[start..=end])
        .ok()
        .filter(Value::is_object)
}

/// The critic's findings, each proven or not by Deck: a check id must be a
/// required check that failed in this round, a quote must be in the file
/// as it is (`read` gives a file's text at the round's revision).
pub fn parse_findings(
    answer: &str,
    round: &Round,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<Finding>, String> {
    let v = json_in(answer).ok_or("the critic's answer holds no JSON object")?;
    let list = v
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("the critic's answer has no \"findings\" list")?;
    if list.len() > MAX_FINDINGS {
        return Err(format!("more than {MAX_FINDINGS} findings"));
    }
    let mut out = Vec::new();
    for (i, f) in list.iter().enumerate() {
        let claim = f
            .get("claim")
            .and_then(Value::as_str)
            .map(|s| s.chars().take(2000).collect::<String>())
            .filter(|s| !s.trim().is_empty())
            .ok_or(format!("finding {} has no claim", i + 1))?;
        let ev = f.get("evidence");
        let check = ev.and_then(|e| e.get("check")).and_then(Value::as_str);
        let file = ev.and_then(|e| e.get("file")).and_then(Value::as_str);
        let quote = ev.and_then(|e| e.get("quote")).and_then(Value::as_str);
        let (evidence, proven, why) = if let Some(c) = check {
            match round.checks.iter().find(|r| r.id == c) {
                Some(r) if !r.passed => (
                    Evidence::Check { check: c.into() },
                    true,
                    format!("the check {c} failed"),
                ),
                Some(_) => (
                    Evidence::Check { check: c.into() },
                    false,
                    format!("the check {c} passed"),
                ),
                None => (
                    Evidence::Check { check: c.into() },
                    false,
                    format!("{c} is not a required check"),
                ),
            }
        } else if let (Some(path), Some(q)) = (file, quote) {
            let ev = Evidence::File {
                path: path.into(),
                quote: q.chars().take(500).collect(),
            };
            if !round.files.iter().any(|f| f.path == path) {
                (ev, false, format!("{path} is not a file of the result"))
            } else if q.trim().is_empty() {
                (ev, false, "the quote is empty".into())
            } else {
                match read(path) {
                    Some(text) if text.contains(q) => (ev, true, format!("the quote is in {path}")),
                    Some(_) => (ev, false, format!("the quote is not in {path}")),
                    None => (ev, false, format!("{path} could not be read")),
                }
            }
        } else {
            (Evidence::None, false, "no evidence".into())
        };
        out.push(Finding {
            id: format!("f{}", i + 1),
            claim,
            evidence,
            proven,
            why,
        });
    }
    Ok(out)
}

pub fn parse_verdict(answer: &str) -> Result<Verdict, String> {
    let v = json_in(answer).ok_or("the judge's answer holds no JSON object")?;
    let approve = match v.get("verdict").and_then(Value::as_str) {
        Some("approve") => true,
        Some("reject") => false,
        _ => return Err("the judge's verdict is neither \"approve\" nor \"reject\"".into()),
    };
    let revision = v
        .get("revision")
        .and_then(Value::as_str)
        .ok_or("the judge's verdict names no revision")?
        .to_string();
    let reasons = v
        .get("reasons")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .take(20)
                .map(|s| s.chars().take(1000).collect())
                .collect()
        })
        .unwrap_or_default();
    let mut dismissed = BTreeMap::new();
    for d in v
        .get("dismissed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(id), Some(why)) = (
            d.get("finding").and_then(Value::as_str),
            d.get("reason").and_then(Value::as_str),
        ) {
            if !why.trim().is_empty() {
                dismissed.insert(id.to_string(), why.chars().take(1000).collect());
            }
        }
    }
    Ok(Verdict {
        approve,
        revision,
        reasons,
        dismissed,
    })
}

/// A check's output end for a role's goal: cut, and left out if it looks
/// like a secret.
pub fn tail_of(stdout: &str, stderr: &str) -> String {
    let both = format!("{stdout}{stderr}");
    let mut start = both.len().saturating_sub(TAIL_BYTES);
    while !both.is_char_boundary(start) {
        start += 1;
    }
    let tail = both[start..].trim().to_string();
    if crate::artifact::find_secret(&tail).is_some() {
        return "(output left out: it looks like it holds a secret)".into();
    }
    tail
}

/// Applies one journal entry. Entries for a stage the workflow is not in
/// (a repeated or late event) change nothing.
fn fold(wfs: &mut BTreeMap<String, Workflow>, entry: &WorkflowEntry, at_ms: u64) {
    if let WorkflowEntry::Created { spec } = entry {
        wfs.insert(spec.id.clone(), Workflow::new(spec.clone()));
        return;
    }
    let Some(wf) = wfs.get_mut(entry.workflow()) else {
        return;
    };
    let before = (wf.stage.clone(), wf.rounds.len());
    let mut note = None;
    match entry {
        WorkflowEntry::Created { .. } => {}
        WorkflowEntry::RoleIntent { .. } | WorkflowEntry::RoleRetried { .. } => {}
        WorkflowEntry::RoleTask { role, task, .. } => {
            if wf.stage
                == (Stage::Role {
                    role: *role,
                    task: None,
                })
            {
                let r = wf.round();
                match role {
                    Role::Executor => r.executor = Some(task.clone()),
                    Role::Critic => r.critic = Some(task.clone()),
                    Role::Judge => r.judge = Some(task.clone()),
                }
                wf.stage = Stage::Role {
                    role: *role,
                    task: Some(task.clone()),
                };
                note = Some(format!("the {} task {task} started", role.name()));
            }
        }
        WorkflowEntry::RoleNotStarted { reason, .. } => {
            if let Stage::Role { role, task: None } = wf.stage {
                wf.finish(
                    Outcome::Blocked,
                    format!("the {} task could not start: {reason}", role.name()),
                );
            }
        }
        WorkflowEntry::TaskEnded { task, end, .. } => {
            if wf.active_task() != Some(task.as_str()) {
                return;
            }
            let role = match &wf.stage {
                Stage::Role { role, .. } | Stage::Waiting { role, .. } => *role,
                _ => return,
            };
            match end {
                TaskEnd::Waiting { reasons } => {
                    wf.stage = Stage::Waiting {
                        role,
                        task: task.clone(),
                        reasons: reasons.clone(),
                    };
                }
                TaskEnd::Done { .. } if role == Role::Executor => {
                    if wf.spec.profile == Profile::Minimal {
                        wf.finish(Outcome::Answered, "the task answered; your review decides");
                    } else {
                        wf.stage = Stage::Checking;
                    }
                }
                // The critic's and the judge's answers come as Critiqued
                // and Judged, parsed by the driver.
                TaskEnd::Done { .. } => return,
                TaskEnd::Failed { reason } => wf.finish(
                    Outcome::Failed,
                    format!("the {} task failed: {reason}", role.name()),
                ),
                TaskEnd::Cancelled => wf.finish(
                    Outcome::Cancelled,
                    format!("the {} task was cancelled", role.name()),
                ),
                TaskEnd::Uncertain { detail } => wf.finish(
                    Outcome::Blocked,
                    format!(
                        "the {} task's outcome is unknown ({detail}); nothing is sent again by itself",
                        role.name()
                    ),
                ),
            }
        }
        WorkflowEntry::Resumed { .. } => {
            if let Stage::Waiting { role, task, .. } = &wf.stage {
                wf.stage = Stage::Role {
                    role: *role,
                    task: Some(task.clone()),
                };
            }
        }
        WorkflowEntry::Checked { files, checks, .. } => {
            if wf.stage != Stage::Checking {
                return;
            }
            let revision = revision_of(files);
            // A round that changed none of the result files cannot fix what
            // the last one was rejected for (its findings would be judged
            // again without them). Without listed files Deck cannot tell.
            let n = wf.rounds.len();
            if n >= 2
                && !wf.spec.files.is_empty()
                && wf.rounds[n - 2].revision.as_deref() == Some(revision.as_str())
            {
                let r = wf.round();
                r.files = files.clone();
                r.revision = Some(revision);
                r.checks = checks.clone();
                wf.finish(
                    Outcome::Blocked,
                    "no progress: the files did not change in the last round",
                );
                return;
            }
            let r = wf.round();
            r.files = files.clone();
            r.revision = Some(revision);
            r.checks = checks.clone();
            let missing: Vec<&str> = files
                .iter()
                .filter(|f| f.sha256.is_none())
                .map(|f| f.path.as_str())
                .collect();
            let failed: Vec<&str> = checks
                .iter()
                .filter(|c| !c.passed)
                .map(|c| c.id.as_str())
                .collect();
            if !missing.is_empty() || !failed.is_empty() {
                // Deterministic checks decide without another turn.
                let mut why = Vec::new();
                if !missing.is_empty() {
                    why.push(format!("missing: {}", missing.join(", ")));
                }
                if !failed.is_empty() {
                    why.push(format!("failed checks: {}", failed.join(", ")));
                }
                wf.next_round(why.join("; "), at_ms);
            } else if wf.out_of_time(at_ms) {
            } else if wf.spec.profile == Profile::Managed {
                wf.finish(Outcome::Approved, "every required check passed");
            } else {
                wf.stage = Stage::Role {
                    role: Role::Critic,
                    task: None,
                };
            }
        }
        WorkflowEntry::Critiqued { task, findings, .. } => {
            if wf.stage
                != (Stage::Role {
                    role: Role::Critic,
                    task: Some(task.clone()),
                })
            {
                return;
            }
            match findings {
                Ok(f) => {
                    wf.round().findings = Some(f.clone());
                    wf.stage = Stage::Role {
                        role: Role::Judge,
                        task: None,
                    };
                }
                Err(e) => wf.finish(Outcome::Blocked, format!("the critic: {e}")),
            }
        }
        WorkflowEntry::Judged {
            task,
            verdict,
            current,
            ..
        } => {
            if wf.stage
                != (Stage::Role {
                    role: Role::Judge,
                    task: Some(task.clone()),
                })
            {
                return;
            }
            let v = match verdict {
                Ok(v) => v.clone(),
                Err(e) => {
                    wf.finish(Outcome::Blocked, format!("the judge: {e}"));
                    return;
                }
            };
            wf.round().verdict = Some(v.clone());
            let r = wf.current().clone();
            let judged = r.revision.clone().unwrap_or_default();
            if *current != judged {
                wf.finish(
                    Outcome::Blocked,
                    format!("the files changed after the checks (revision {judged} → {current}); the verdict is void"),
                );
            } else if v.revision != judged {
                wf.finish(
                    Outcome::Blocked,
                    format!(
                        "the verdict names revision {}, the files are at {judged}",
                        v.revision
                    ),
                );
            } else if !v.approve {
                let why = if v.reasons.is_empty() {
                    "the judge rejected it".to_string()
                } else {
                    format!("the judge rejected it: {}", v.reasons.join("; "))
                };
                wf.next_round(why, at_ms);
            } else {
                let open: Vec<&str> = r
                    .findings
                    .iter()
                    .flatten()
                    .filter(|f| f.proven && !v.dismissed.contains_key(&f.id))
                    .map(|f| f.id.as_str())
                    .collect();
                if !open.is_empty() {
                    wf.next_round(
                        format!(
                            "the approval leaves proven findings open: {}",
                            open.join(", ")
                        ),
                        at_ms,
                    );
                } else if r.checks.iter().any(|c| !c.passed) {
                    wf.next_round("a required check failed".into(), at_ms);
                } else if wf.out_of_time(at_ms) {
                } else {
                    wf.finish(
                        Outcome::Approved,
                        format!("checks passed and the judge approved revision {judged}"),
                    );
                }
            }
        }
        WorkflowEntry::Revised { goal, rules, .. } => {
            if wf.is_finished() {
                return;
            }
            if let Some(g) = goal {
                wf.spec.goal = g.clone();
            }
            if let Some(r) = rules {
                wf.spec.rules = r.clone();
            }
            note = Some(
                "the user revised the goal or rules; they apply from the next role task".into(),
            );
        }
        WorkflowEntry::Cancelled { .. } => {
            if !wf.is_finished() {
                wf.finish(Outcome::Cancelled, "cancelled by the user");
            }
        }
        WorkflowEntry::Expired { .. } => {
            if !wf.is_finished() {
                wf.finish(Outcome::Partial, "the workflow's time budget is used");
            }
        }
    }
    let changed = (wf.stage.clone(), wf.rounds.len()) != before;
    if changed || note.is_some() {
        wf.version += 1;
        let text = note.unwrap_or_else(|| describe(&wf.stage, wf.rounds.len()));
        wf.log.push((at_ms, text));
        if wf.log.len() > 200 {
            wf.log.remove(0);
        }
    }
}

fn describe(stage: &Stage, rounds: usize) -> String {
    match stage {
        Stage::Role { role, task: None } => format!("round {rounds}: the {} is next", role.name()),
        Stage::Role {
            role,
            task: Some(t),
        } => format!("round {rounds}: the {} task {t} runs", role.name()),
        Stage::Checking => format!("round {rounds}: Deck runs the checks"),
        Stage::Waiting { role, reasons, .. } => format!(
            "the {} task waits for the subscription: {}",
            role.name(),
            reasons.join("; ")
        ),
        Stage::Finished { outcome, reason } => format!("{outcome:?}: {reason}").to_lowercase(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowError {
    Invalid(String),
    NotFound(String),
    Conflict { version: u64 },
    Store(String),
}

impl std::fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkflowError::Invalid(e) => write!(f, "{e}"),
            WorkflowError::NotFound(id) => write!(f, "no workflow {id}"),
            WorkflowError::Conflict { version } => {
                write!(f, "the workflow changed (now version {version})")
            }
            WorkflowError::Store(e) => write!(f, "workflow store: {e}"),
        }
    }
}

impl From<StoreError> for WorkflowError {
    fn from(e: StoreError) -> Self {
        WorkflowError::Store(e.to_string())
    }
}

/// All workflows: a journal folded on open.
pub struct Workflows {
    store: Store<WorkflowEntry>,
    workflows: BTreeMap<String, Workflow>,
    halted: Option<String>,
}

impl Workflows {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, WorkflowError> {
        let store: Store<WorkflowEntry> = Store::open_or_create(dir, "workflows")?;
        let mut workflows = BTreeMap::new();
        for r in store.records() {
            fold(&mut workflows, &r.entry, r.at_ms);
        }
        Ok(Workflows {
            store,
            workflows,
            halted: None,
        })
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    pub fn get(&self, id: &str) -> Option<&Workflow> {
        self.workflows.get(id)
    }

    pub fn list(&self) -> impl Iterator<Item = &Workflow> {
        self.workflows.values()
    }

    /// Role tasks whose creation was journaled as an intent with no
    /// outcome: none of them was started.
    pub fn open_intents(&self) -> Vec<(String, String, String)> {
        self.store
            .open_intents()
            .iter()
            .filter_map(|r| match &r.entry {
                WorkflowEntry::RoleIntent {
                    workflow,
                    key,
                    goal,
                    ..
                } => Some((workflow.clone(), key.clone(), goal.clone())),
                _ => None,
            })
            .collect()
    }

    /// Writes and applies `entry`; a failed write halts the store.
    pub fn write(&mut self, entry: WorkflowEntry) -> Result<(), WorkflowError> {
        if let Some(h) = &self.halted {
            return Err(WorkflowError::Store(format!("halted: {h}")));
        }
        match self.store.append(entry) {
            Ok(r) => {
                let (entry, at) = (r.entry.clone(), r.at_ms);
                fold(&mut self.workflows, &entry, at);
                Ok(())
            }
            Err(e) => {
                self.halted = Some(e.to_string());
                Err(e.into())
            }
        }
    }

    pub fn create(&mut self, spec: WorkflowSpec) -> Result<Workflow, WorkflowError> {
        validate(&spec).map_err(WorkflowError::Invalid)?;
        if self.workflows.contains_key(&spec.id) {
            return Err(WorkflowError::Invalid(format!("{} exists", spec.id)));
        }
        let id = spec.id.clone();
        self.write(WorkflowEntry::Created { spec })?;
        Ok(self.workflows[&id].clone())
    }

    /// The intent key for the role task the workflow is about to start.
    /// Journals the intent to create the role's task and returns its key
    /// and the goal to create it with (built now, under this lock, so a
    /// concurrent revision is either in it or after it).
    pub fn intent(&mut self, id: &str, role: Role) -> Result<(String, String), WorkflowError> {
        let wf = self
            .get(id)
            .ok_or_else(|| WorkflowError::NotFound(id.into()))?;
        let key = round_key(wf, role);
        let goal = wf.role_goal(role);
        self.write(WorkflowEntry::RoleIntent {
            workflow: id.into(),
            key: key.clone(),
            role,
            goal: goal.clone(),
        })?;
        Ok((key, goal))
    }

    fn checked(&self, id: &str, version: u64) -> Result<&Workflow, WorkflowError> {
        let wf = self
            .get(id)
            .ok_or_else(|| WorkflowError::NotFound(id.into()))?;
        if wf.version != version {
            return Err(WorkflowError::Conflict {
                version: wf.version,
            });
        }
        Ok(wf)
    }

    /// The user's change of goal or rules: a new revision, used from the
    /// next role task on.
    pub fn revise(
        &mut self,
        id: &str,
        version: u64,
        goal: Option<String>,
        rules: Option<Vec<String>>,
    ) -> Result<Workflow, WorkflowError> {
        let wf = self.checked(id, version)?;
        if wf.is_finished() {
            return Err(WorkflowError::Invalid("the workflow has ended".into()));
        }
        let mut spec = wf.spec.clone();
        if let Some(g) = &goal {
            spec.goal = g.clone();
        }
        if let Some(r) = &rules {
            spec.rules = r.clone();
        }
        validate(&spec).map_err(WorkflowError::Invalid)?;
        self.write(WorkflowEntry::Revised {
            workflow: id.into(),
            goal,
            rules,
        })?;
        Ok(self.workflows[id].clone())
    }

    pub fn cancel(&mut self, id: &str, version: u64) -> Result<Workflow, WorkflowError> {
        let wf = self.checked(id, version)?;
        if wf.is_finished() {
            return Err(WorkflowError::Invalid("the workflow has ended".into()));
        }
        self.write(WorkflowEntry::Cancelled {
            workflow: id.into(),
        })?;
        Ok(self.workflows[id].clone())
    }

    pub fn inject(&mut self, fault: crate::store::Fault) {
        self.store.inject(fault);
    }
}
