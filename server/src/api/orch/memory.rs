//! `deck.orch.memory.*` (OR-06): the user's side of Deck's memory, and the
//! agent's two tools (`deck_memory_search`, `deck_memory_note`) run for a
//! task. The user's calls name a session: its account and folder say
//! which records are theirs; a task's calls use the task's own.

use std::sync::{Mutex, OnceLock, PoisonError};

use deck_runtime::memory::{Asker, Kind, Memory, MemoryError, Scope};
use deck_runtime::tools;
use serde_json::{json, Value};

use super::{orch_dir, pane_accounts, task_workspace, Reply};

type ApiError = (&'static str, String);

fn m_error(e: MemoryError) -> ApiError {
    let code = match &e {
        MemoryError::Invalid(_) | MemoryError::Secret(_) => "invalid_params",
        MemoryError::Full(_) => "memory_full",
        MemoryError::NotFound(_) => "not_found",
        MemoryError::Conflict { .. } => "conflict",
        MemoryError::Denied(_) => "denied",
        MemoryError::Store(_) => "store_failed",
    };
    (code, e.to_string())
}

fn with_memory<T>(f: impl FnOnce(&mut Memory) -> Result<T, MemoryError>) -> Result<T, ApiError> {
    static M: OnceLock<Mutex<Option<Memory>>> = OnceLock::new();
    let mut guard = M
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_none_or(|m| m.halted().is_some()) {
        *guard = None;
        *guard = Some(Memory::open(orch_dir().join("memory")).map_err(m_error)?);
    }
    f(guard.as_mut().expect("opened above")).map_err(m_error)
}

/// A memory tool call of a task's agent.
pub(super) fn run_for_task(plan: &tools::Plan, task: &deck_runtime::task::Task) -> tools::Outcome {
    let asker = Asker {
        identity: task.spec.identity.clone(),
        project: task.spec.workspace.clone(),
        task: Some(task.spec.id.clone()),
    };
    match with_memory(|m| Ok(tools::run_memory(plan, m, &asker))) {
        Ok(o) => o,
        Err((_, detail)) => tools::Outcome {
            result: json!({ "error": detail }),
            is_error: true,
            ended: tools::Ended::Failed { detail },
            duration_ms: 0,
            output_bytes: 0,
            omitted_bytes: 0,
        },
    }
}

fn kind(v: Option<&str>) -> Result<Kind, ApiError> {
    match v {
        Some("rule") => Ok(Kind::Rule),
        Some("fact") => Ok(Kind::Fact),
        Some("note") | None => Ok(Kind::Note),
        Some(o) => Err((
            "invalid_params",
            format!("kind is rule, fact or note, not {o}"),
        )),
    }
}

pub(super) fn call(method: &str, params: &Value) -> Reply {
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let need = |k: &str| text(k).ok_or(("invalid_params", format!("{k} is required")));
    let version = || {
        params
            .get("version")
            .and_then(Value::as_u64)
            .ok_or(("invalid_params", "version is required".to_string()))
    };
    let tags = || -> Result<Vec<String>, ApiError> {
        match params.get("tags") {
            None => Ok(Vec::new()),
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| ("invalid_params", format!("tags: {e}"))),
        }
    };
    let expires = params.get("expires_ms").and_then(Value::as_u64);
    // The user, through one of their sessions: its account, its folder.
    let pane = need("pane_id")?;
    let identity = pane_accounts().get(&pane).cloned().ok_or((
        "not_ready",
        "the session has not reported its account yet".to_string(),
    ))?;
    let project = task_workspace(&pane, text("project"));
    let asker = Asker {
        identity: identity.clone(),
        project: project.clone(),
        task: None,
    };
    match method {
        "add" => {
            let scope = match text("scope").as_deref() {
                Some("user") => Scope::User,
                Some("project") | None => Scope::Project {
                    path: project
                        .ok_or(("invalid_params", "the session has no folder".to_string()))?,
                },
                Some("task") => Scope::Task {
                    task: need("task_id")?,
                },
                Some(o) => {
                    return Err((
                        "invalid_params",
                        format!("scope is user, project or task, not {o}"),
                    ))
                }
            };
            let k = kind(text("kind").as_deref())?;
            let (body, tags) = (need("text")?, tags()?);
            let r = with_memory(|m| m.add_user(&identity, scope, k, &body, &tags, expires))?;
            Ok(json!({ "record": r }))
        }
        "revise" => {
            let (id, v, body, tags) = (need("id")?, version()?, need("text")?, tags()?);
            let r = with_memory(|m| m.revise(&identity, &id, v, &body, &tags, expires))?;
            Ok(json!({ "record": r }))
        }
        "confirm" => {
            let (id, v) = (need("id")?, version()?);
            let k = kind(text("kind").as_deref())?;
            let r = with_memory(|m| m.confirm(&identity, &id, v, k))?;
            Ok(json!({ "record": r }))
        }
        "delete" => {
            let (id, v) = (need("id")?, version()?);
            with_memory(|m| m.delete(&identity, &id, v))?;
            Ok(json!({ "deleted": id }))
        }
        "list" => {
            let (records, damaged, halted) =
                with_memory(|m| Ok((m.list(&asker), m.damaged(), m.halted().map(str::to_string))))?;
            Ok(
                json!({ "records": records, "damaged": damaged, "halted": halted, "project": project }),
            )
        }
        "search" => {
            let q = need("query")?;
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(deck_runtime::memory::DEFAULT_RESULTS as u64)
                as usize;
            let f = with_memory(|m| m.search(&asker, &q, limit, deck_runtime::store::now_ms()))?;
            Ok(json!({ "found": f }))
        }
        other => Err((
            "unknown_method",
            format!("unknown method deck.orch.memory.{other}"),
        )),
    }
}
