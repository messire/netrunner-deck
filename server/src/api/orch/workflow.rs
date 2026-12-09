//! `deck.orch.workflow.*` (OR-05): the driver of `deck_runtime::workflow`
//! over this server's task engine. It creates and starts each role's task,
//! runs the required checks itself, reads each role's end from the task
//! engine and journals what Deck decided. A poller follows the running
//! workflows, so a restart, a repeated event or a missed one leaves them
//! where their journal says.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_runtime::artifact;
use deck_runtime::task::{self, Host, Limits};
use deck_runtime::tools;
use deck_runtime::workflow::{
    self, Action, Budgets, CheckRun, FileSeen, Profile, Role, Stage, TaskEnd, Workflow,
    WorkflowEntry, WorkflowError, WorkflowSpec, Workflows,
};
use serde_json::{json, Value};

use super::{
    orch_dir, task_context, task_workspace, with_contexts, with_engine, Reply, ServerHost,
};

type ApiError = (&'static str, String);

fn wf_error(e: WorkflowError) -> ApiError {
    let code = match &e {
        WorkflowError::Invalid(_) => "invalid_params",
        WorkflowError::NotFound(_) => "not_found",
        WorkflowError::Conflict { .. } => "conflict",
        WorkflowError::Store(_) => "store_failed",
    };
    (code, e.to_string())
}

/// The workflows, reopened after a halt. Driving holds this lock only to
/// read and to journal, never while a check or a role's turn runs.
fn with_workflows<T>(
    f: impl FnOnce(&mut Workflows) -> Result<T, WorkflowError>,
) -> Result<T, ApiError> {
    static WFS: OnceLock<Mutex<Option<Workflows>>> = OnceLock::new();
    let mut guard = WFS
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_none_or(|w| w.halted().is_some()) {
        *guard = None;
        *guard = Some(Workflows::open(orch_dir().join("workflows")).map_err(wf_error)?);
    }
    f(guard.as_mut().expect("opened above")).map_err(wf_error)
}

/// One driver at a time: transitions are decided in order.
fn driving() -> std::sync::MutexGuard<'static, ()> {
    static D: Mutex<()> = Mutex::new(());
    D.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts the poller once; it follows every unfinished workflow.
pub(super) fn ensure_poller() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| {
            recover_intents();
            loop {
                poll_all();
                std::thread::sleep(Duration::from_millis(700));
            }
        });
    });
}

fn poll_all() {
    let Ok(ids) = with_workflows(|w| {
        Ok(w.list()
            .filter(|wf| !wf.is_finished())
            .map(|wf| wf.spec.id.clone())
            .collect::<Vec<_>>())
    }) else {
        return;
    };
    for id in ids {
        expire(&id);
        drive(&id);
    }
}

/// The wall-time budget is checked while a role works or waits too.
fn expire(id: &str) {
    let Some(wf) = get(id) else { return };
    let age = deck_runtime::store::now_ms().saturating_sub(wf.spec.created_ms);
    if wf.is_finished() || age <= wf.spec.budgets.max_duration_ms {
        return;
    }
    let _d = driving();
    if write(WorkflowEntry::Expired {
        workflow: id.to_string(),
    })
    .is_ok()
    {
        cancel_active(&wf);
    }
}

/// Cancels the role task that works now, if any.
fn cancel_active(wf: &Workflow) {
    if let Some(task) = wf.rounds.last().and_then(|r| {
        [&r.judge, &r.critic, &r.executor]
            .into_iter()
            .flatten()
            .next()
            .cloned()
    }) {
        let _ = with_engine(|e| {
            let t = e.get(&task)?;
            if t.state.is_final() {
                Ok(t)
            } else {
                e.cancel(&task, t.version)
            }
        });
    }
}

/// A role task whose creation was journaled but not its id: the task, if
/// the engine has it, is adopted; otherwise the workflow creates it again
/// (it was never started: the start comes after the id is journaled).
fn recover_intents() {
    let _d = driving();
    let Ok(open) = with_workflows(|w| Ok(w.open_intents())) else {
        return;
    };
    for (id, key, goal) in open {
        let Ok(Some(wf)) = with_workflows(|w| Ok(w.get(&id).cloned())) else {
            continue;
        };
        let Stage::Role { role, task: None } = wf.stage else {
            let _ = with_workflows(|w| {
                w.write(WorkflowEntry::RoleRetried {
                    workflow: id.clone(),
                    key: key.clone(),
                })
            });
            continue;
        };
        let pane = wf.spec.panes[&role].clone();
        let found = with_engine(|e| {
            e.list()
                .into_iter()
                .find(|t| {
                    t.spec.pane == pane
                        && t.spec.goal == goal
                        && t.spec.created_ms >= wf.spec.created_ms
                })
                .map(|t| t.spec.id)
        })
        .ok()
        .flatten();
        let _ = with_workflows(|w| match found {
            Some(task) => w.write(WorkflowEntry::RoleTask {
                workflow: id.clone(),
                key: key.clone(),
                role,
                task,
            }),
            // Not created: a fresh intent is written when it is.
            None => w.write(WorkflowEntry::RoleRetried {
                workflow: id.clone(),
                key: key.clone(),
            }),
        });
    }
}

fn get(id: &str) -> Option<Workflow> {
    with_workflows(|w| Ok(w.get(id).cloned())).ok().flatten()
}

fn write(entry: WorkflowEntry) -> Result<(), ApiError> {
    with_workflows(|w| w.write(entry))
}

/// Moves `id` on as far as it can go now.
fn drive(id: &str) {
    let _d = driving();
    for _ in 0..20 {
        let Some(wf) = get(id) else { return };
        if !follow(&wf) {
            return;
        }
        // A step that changed nothing is not repeated now.
        if get(id).is_none_or(|w| w.version == wf.version) {
            return;
        }
    }
}

/// One step; `true` if something changed and another may follow.
fn follow(wf: &Workflow) -> bool {
    let id = wf.spec.id.clone();
    match &wf.stage {
        Stage::Finished { .. } => false,
        Stage::Role {
            role,
            task: Some(task),
        }
        | Stage::Waiting { role, task, .. } => observe(wf, *role, task),
        Stage::Role { role, task: None } => {
            start_role(wf, *role);
            true
        }
        Stage::Checking => {
            let (files, checks) = run_checks(wf);
            write(WorkflowEntry::Checked {
                workflow: id,
                files,
                checks,
            })
            .is_ok()
        }
    }
}

fn start_role(wf: &Workflow, role: Role) {
    let id = wf.spec.id.clone();
    let Ok((key, goal)) = with_workflows(|w| w.intent(&id, role)) else {
        return;
    };
    let pane = wf.spec.panes[&role].clone();
    let limits = Limits {
        max_turns: wf.spec.budgets.role_turns,
        ..Limits::default()
    };
    let created = with_engine(|e| e.create(&pane, Some(wf.spec.workspace.clone()), &goal, limits));
    let task = match created {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => {
            let _ = write(WorkflowEntry::RoleNotStarted {
                workflow: id,
                key,
                reason: e.to_string(),
            });
            return;
        }
        Err(e) => {
            let _ = write(WorkflowEntry::RoleNotStarted {
                workflow: id,
                key,
                reason: e.1.clone(),
            });
            return;
        }
    };
    if task.spec.identity != wf.spec.identity {
        // Never another subscription for a role.
        let _ = with_engine(|e| e.cancel(&task.spec.id, task.version));
        let _ = write(WorkflowEntry::RoleNotStarted {
            workflow: id.clone(),
            key,
            reason: "the role's session uses another account".into(),
        });
        return;
    }
    if write(WorkflowEntry::RoleTask {
        workflow: id,
        key,
        role,
        task: task.spec.id.clone(),
    })
    .is_err()
    {
        // Not journaled: not started either.
        let _ = with_engine(|e| e.cancel(&task.spec.id, task.version));
        return;
    }
    // Cancelled meanwhile: the task is not started.
    let ours = get(&id_of(wf)).is_some_and(|w| w.active_task() == Some(task.spec.id.as_str()));
    if ours {
        // Within the queue's limits; otherwise it stays queued and the
        // poller starts it when there is room.
        let _g = super::queue::start_gate();
        if room(&task.spec) {
            let _ = with_engine(|e| e.start(&task.spec.id, task.version));
        }
    } else {
        let _ = with_engine(|e| e.cancel(&task.spec.id, task.version));
    }
}

fn room(t: &task::TaskSpec) -> bool {
    super::queue::room_for(&t.pane, t.workspace.as_deref(), &t.identity).is_ok()
}

fn id_of(wf: &Workflow) -> String {
    wf.spec.id.clone()
}

/// Reads the role's task from the engine and journals its end.
fn observe(wf: &Workflow, role: Role, task_id: &str) -> bool {
    let id = wf.spec.id.clone();
    let Ok(Ok(t)) = with_engine(|e| e.get(task_id)) else {
        return false;
    };
    let waiting = matches!(wf.stage, Stage::Waiting { .. });
    if waiting && !matches!(t.state, task::TaskState::WaitingSubscription { .. }) {
        // Started again (from the workflow or the task's own card): the
        // role is back at work, and its end is read on the next step.
        return write(WorkflowEntry::Resumed { workflow: id }).is_ok();
    }
    let end = match &t.state {
        task::TaskState::Queued => {
            // Journaled but not started (a restart came between, or no
            // room in the queue's limits yet).
            let _g = super::queue::start_gate();
            if room(&t.spec) {
                let _ = with_engine(|e| e.start(task_id, t.version));
            }
            return false;
        }
        task::TaskState::WaitingSubscription { reasons, .. } => {
            if waiting {
                return false;
            }
            TaskEnd::Waiting {
                reasons: reasons.clone(),
            }
        }
        task::TaskState::Done { answer, .. } => TaskEnd::Done {
            bytes: answer.len(),
        },
        task::TaskState::Failed { reason } => TaskEnd::Failed {
            reason: reason.clone(),
        },
        task::TaskState::Cancelled { .. } => TaskEnd::Cancelled,
        task::TaskState::Uncertain { detail } => TaskEnd::Uncertain {
            detail: detail.clone(),
        },
        // Running, waiting for a permission, cancelling, recovering.
        _ => return false,
    };
    let answer = match &t.state {
        task::TaskState::Done { answer, .. } => Some(answer.as_str()),
        _ => None,
    };
    if let Some(answer) = answer {
        match role {
            Role::Executor => {}
            Role::Critic => {
                let round = wf.rounds.last().cloned().unwrap_or_default();
                let root = Path::new(&wf.spec.workspace).to_path_buf();
                let read = |path: &str| read_at(&root, &round.files, path);
                let findings = workflow::parse_findings(answer, &round, &read);
                return write(WorkflowEntry::Critiqued {
                    workflow: id,
                    task: task_id.to_string(),
                    findings,
                })
                .is_ok();
            }
            Role::Judge => {
                let verdict = workflow::parse_verdict(answer);
                let current = workflow::revision_of(&files_now(wf));
                return write(WorkflowEntry::Judged {
                    workflow: id,
                    task: task_id.to_string(),
                    verdict,
                    current,
                })
                .is_ok();
            }
        }
    }
    write(WorkflowEntry::TaskEnded {
        workflow: id,
        task: task_id.to_string(),
        end,
    })
    .is_ok()
}

/// A file's text if it is still the one this round saw.
fn read_at(root: &Path, files: &[FileSeen], path: &str) -> Option<String> {
    let seen = files.iter().find(|f| f.path == path)?;
    let real = artifact::resolve(root, path).ok()?;
    let bytes = std::fs::read(&real).ok()?;
    let sha = sha256_hex(&bytes);
    (seen.sha256.as_deref() == Some(sha.as_str()))
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The result's files as they are now.
fn files_now(wf: &Workflow) -> Vec<FileSeen> {
    let root = Path::new(&wf.spec.workspace);
    wf.spec
        .files
        .iter()
        .map(|p| {
            let got = artifact::resolve(root, p)
                .ok()
                .filter(|r| r.is_file())
                .and_then(|r| std::fs::read(r).ok());
            FileSeen {
                path: p.clone(),
                sha256: got.as_ref().map(|b| sha256_hex(b)),
                size: got.as_ref().map(|b| b.len() as u64),
            }
        })
        .collect()
}

/// Runs every required check on the files as they are, in the workspace,
/// as OR-04 runs a granted check (no shell, minimal environment, limits).
fn run_checks(wf: &Workflow) -> (Vec<FileSeen>, Vec<CheckRun>) {
    let files = files_now(wf);
    let policy = super::with_tools(|t| Ok(t.policy.policy().clone()));
    let executor = wf.rounds.last().and_then(|r| r.executor.clone());
    let ctx = executor.and_then(|task_id| {
        let t = with_engine(|e| e.get(&task_id)).ok()?.ok()?;
        with_contexts(|cs| task_context(cs, &t)).ok()
    });
    let mut runs = Vec::new();
    for id in &wf.spec.checks {
        let check = policy.as_ref().ok().and_then(|p| p.checks.get(id).cloned());
        let run = match (check, &ctx) {
            (None, _) => CheckRun {
                id: id.clone(),
                passed: false,
                ended: "the check no longer exists".into(),
                tail: String::new(),
            },
            (_, None) => CheckRun {
                id: id.clone(),
                passed: false,
                ended: "the workspace is not known".into(),
                tail: String::new(),
            },
            (Some(c), Some(ctx)) if c.isolation == tools::Isolation::Required => {
                let _ = ctx;
                CheckRun {
                    id: id.clone(),
                    passed: false,
                    ended: tools::Refusal::IsolationUnavailable(c.id).to_string(),
                    tail: String::new(),
                }
            }
            (Some(c), Some(ctx)) => {
                let out = tools::execute(
                    &tools::Plan::RunCheck(c),
                    ctx,
                    &deck_runtime::CancelToken::new(),
                );
                let text = |k: &str| {
                    out.result
                        .get(k)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                CheckRun {
                    id: id.clone(),
                    passed: !out.is_error,
                    ended: match &out.ended {
                        tools::Ended::Done { code: Some(c) } => format!("exit {c}"),
                        tools::Ended::Done { code: None } => "ended".into(),
                        tools::Ended::TimedOut => "timed out".into(),
                        tools::Ended::Cancelled => "cancelled".into(),
                        tools::Ended::Failed { detail } => format!("failed: {detail}"),
                        tools::Ended::Lost => "lost".into(),
                    },
                    tail: workflow::tail_of(&text("stdout"), &text("stderr")),
                }
            }
        };
        runs.push(run);
    }
    // A check that rewrote a result file: the checks did not pass on the
    // files the revision names.
    if !wf.spec.checks.is_empty() && files_now(wf) != files {
        runs.push(CheckRun {
            id: "deck:files-unchanged".into(),
            passed: false,
            ended: "a result file changed while the checks ran".into(),
            tail: String::new(),
        });
    }
    (files, runs)
}

/// Every role's session: same workspace, same account.
fn spec_from(params: &Value) -> Result<WorkflowSpec, ApiError> {
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let list = |k: &str| -> Result<Vec<String>, ApiError> {
        match params.get(k) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| ("invalid_params", format!("{k}: {e}"))),
        }
    };
    let goal = text("goal").ok_or(("invalid_params", "goal is required".to_string()))?;
    let profile: Profile =
        serde_json::from_value(params.get("profile").cloned().unwrap_or(json!("minimal")))
            .map_err(|e| ("invalid_params", format!("profile: {e}")))?;
    let panes_in: BTreeMap<Role, String> =
        serde_json::from_value(params.get("panes").cloned().unwrap_or(Value::Null))
            .map_err(|e| ("invalid_params", format!("panes: {e}")))?;
    let mut budgets = Budgets::default();
    if let Some(b) = params.get("budgets") {
        budgets = serde_json::from_value(json!({
            "max_rounds": b.get("max_rounds").cloned().unwrap_or(json!(budgets.max_rounds)),
            "role_turns": b.get("role_turns").cloned().unwrap_or(json!(budgets.role_turns)),
            "max_duration_ms": b.get("max_duration_ms").cloned().unwrap_or(json!(budgets.max_duration_ms)),
        }))
        .map_err(|e| ("invalid_params", format!("budgets: {e}")))?;
    }
    let checks = list("checks")?;
    let policy = super::with_tools(|t| Ok(t.policy.policy().clone()))?;
    if let Some(c) = checks.iter().find(|c| !policy.checks.contains_key(*c)) {
        return Err(("invalid_params", format!("no check {c}")));
    }
    // Every role's session: the same folder and the same account.
    let mut workspace = None;
    let mut identity = None;
    let mut seen = HashSet::new();
    for (role, pane) in &panes_in {
        if !seen.insert(pane.clone()) {
            return Err(("invalid_params", "each role needs its own session".into()));
        }
        let ws = task_workspace(pane, None).ok_or((
            "agent_not_found",
            format!("the {} session's folder is not known", role.name()),
        ))?;
        match &workspace {
            None => workspace = Some(ws),
            Some(w) if *w != ws => {
                return Err((
                    "invalid_params",
                    "every role's session must work in the same folder".into(),
                ))
            }
            _ => {}
        }
        let b = ServerHost
            .billing(pane, None)
            .map_err(|e| ("agent_not_found", e))?;
        let who = b.identity.ok_or((
            "invalid_params",
            "a session's account is not known yet: try again".to_string(),
        ))?;
        match &identity {
            None => identity = Some(who),
            Some(i) if *i != who => {
                return Err((
                    "invalid_params",
                    "every role's session must use the same subscription account".into(),
                ))
            }
            _ => {}
        }
    }
    Ok(WorkflowSpec {
        id: format!(
            "wf-{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            std::process::id()
        ),
        goal,
        rules: list("rules")?,
        profile,
        panes: panes_in,
        workspace: workspace.ok_or((
            "invalid_params",
            "the executor's session is required".to_string(),
        ))?,
        files: list("files")?,
        checks,
        budgets,
        identity: identity.unwrap_or_default(),
        created_ms: deck_runtime::store::now_ms(),
    })
}

/// A workflow as the panel shows it, with the turns each role used.
fn view(wf: &Workflow) -> Value {
    let mut turns: BTreeMap<&str, u64> = BTreeMap::new();
    for r in &wf.rounds {
        for (role, task) in [
            (Role::Executor, &r.executor),
            (Role::Critic, &r.critic),
            (Role::Judge, &r.judge),
        ] {
            if let Some(t) = task {
                let used = with_engine(|e| e.get(t).map(|t| t.turns.len() as u64))
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(0);
                *turns.entry(role.name()).or_default() += used;
            }
        }
    }
    // The working role's task as the engine sees it: a permission it waits
    // for is answered in that role's own chat.
    json!({ "workflow": wf, "turns": turns, "active": active_of(wf) })
}

fn active_of(wf: &Workflow) -> Option<Value> {
    let t = wf.active_task()?;
    with_engine(|e| e.get(t).ok())
        .ok()
        .flatten()
        .map(|t| json!({ "id": t.spec.id, "pane": t.spec.pane, "state": t.state.name() }))
}

pub(super) fn call(method: &str, params: &Value) -> Reply {
    ensure_poller();
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let need = |k: &str| text(k).ok_or(("invalid_params", format!("{k} is required")));
    let version = || {
        params
            .get("version")
            .and_then(Value::as_u64)
            .ok_or(("invalid_params", "version is required".to_string()))
    };
    match method {
        "create" => {
            let spec = spec_from(params)?;
            let wf = with_workflows(|w| w.create(spec))?;
            // The poller drives it (a check may run long; this call does
            // not wait for it).
            ensure_poller();
            Ok(view(&wf))
        }
        "get" => {
            let id = need("workflow_id")?;
            get(&id)
                .map(|wf| view(&wf))
                .ok_or(("not_found", format!("no workflow {id}")))
        }
        "list" => {
            let (all, halted) = with_workflows(|w| {
                Ok((
                    w.list().cloned().collect::<Vec<_>>(),
                    w.halted().map(str::to_string),
                ))
            })?;
            let active: BTreeMap<String, Value> = all
                .iter()
                .filter(|wf| !wf.is_finished())
                .filter_map(|wf| Some((wf.spec.id.clone(), active_of(wf)?)))
                .collect();
            Ok(json!({ "workflows": all, "active": active, "halted": halted }))
        }
        "cancel" => {
            // Not behind the driver: a check may be running. Whatever it
            // journals after this is ignored (the workflow has ended).
            let (id, v) = (need("workflow_id")?, version()?);
            let wf = with_workflows(|w| w.cancel(&id, v))?;
            // The role's task that runs now is cancelled with it.
            cancel_active(&wf);
            Ok(view(&wf))
        }
        "revise" => {
            let (id, v) = (need("workflow_id")?, version()?);
            let goal = text("goal");
            let rules = match params.get("rules") {
                None | Some(Value::Null) => None,
                Some(r) => Some(
                    serde_json::from_value(r.clone())
                        .map_err(|e| ("invalid_params", format!("rules: {e}")))?,
                ),
            };
            with_workflows(|w| w.revise(&id, v, goal, rules)).map(|wf| view(&wf))
        }
        "resume" => {
            // A role's task waiting for the subscription is started again;
            // the billing gate (OR-01) decides whether it may run.
            let id = need("workflow_id")?;
            let wf = get(&id).ok_or(("not_found", format!("no workflow {id}")))?;
            let Stage::Waiting { task, .. } = &wf.stage else {
                return Err(("invalid_state", "the workflow is not waiting".into()));
            };
            let t = with_engine(|e| e.get(task))?.map_err(super::task_error)?;
            {
                let _g = super::queue::start_gate();
                super::queue::room_for(&t.spec.pane, t.spec.workspace.as_deref(), &t.spec.identity)
                    .map_err(|why| ("busy", why))?;
                with_engine(|e| e.start(task, t.version))?.map_err(super::task_error)?;
            }
            ensure_poller();
            Ok(view(&get(&id).unwrap_or(wf)))
        }
        other => Err((
            "unknown_method",
            format!("unknown method {}workflow.{other}", super::PREFIX),
        )),
    }
}
