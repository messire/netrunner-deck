//! `deck.orch.queue.*` (OR-06): the driver of `deck_runtime::queue` over
//! this server's task engine. A poller follows the queue: it reads every
//! task's state from the engine (the truth about sessions), journals what
//! ended, and starts what the planner allows, intent first. A restart
//! settles open intents from the engine's own record of each task.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_runtime::agent::BillingMode;
use deck_runtime::queue::{
    self, Busy, JobEnd, JobSpec, JobState, Queue, QueueEntry, QueueError, QueueLimits,
};
use deck_runtime::task::{Host, TaskState};
use serde_json::{json, Value};

use super::{orch_dir, with_engine, Reply, ServerHost};

type ApiError = (&'static str, String);

fn q_error(e: QueueError) -> ApiError {
    let code = match &e {
        QueueError::Invalid(_) => "invalid_params",
        QueueError::Full(_) => "queue_full",
        QueueError::NotFound(_) => "not_found",
        QueueError::Conflict { .. } => "conflict",
        QueueError::Store(_) => "store_failed",
    };
    (code, e.to_string())
}

fn with_queue<T>(f: impl FnOnce(&mut Queue) -> Result<T, QueueError>) -> Result<T, ApiError> {
    static Q: OnceLock<Mutex<Option<Queue>>> = OnceLock::new();
    let mut guard = Q
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_none_or(|q| q.halted().is_some()) {
        *guard = None;
        *guard = Some(Queue::open(orch_dir().join("queue")).map_err(q_error)?);
    }
    f(guard.as_mut().expect("opened above")).map_err(q_error)
}

/// A session whose billing held its jobs: what held them, and until when
/// it is not probed again.
struct Held {
    key: String,
    why: String,
    until: u64,
    rest: u64,
}

fn held() -> std::sync::MutexGuard<'static, HashMap<String, Held>> {
    static H: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
    H.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Jobs whose last start was refused, and until when they rest.
fn backoff() -> std::sync::MutexGuard<'static, HashMap<String, u64>> {
    static B: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    B.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Held while a start is decided and made, by the queue's tick and by a
/// workflow's role: the workspace and account limits see every start.
pub(super) fn start_gate() -> std::sync::MutexGuard<'static, ()> {
    static G: Mutex<()> = Mutex::new(());
    G.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One tick at a time: a start is decided on what the last one did.
fn ticking() -> std::sync::MutexGuard<'static, ()> {
    static T: Mutex<()> = Mutex::new(());
    T.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn ensure_poller() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| {
            settle_intents();
            loop {
                tick();
                std::thread::sleep(Duration::from_millis(700));
            }
        });
    });
}

/// Starts a restart left open: the engine says whether the task was sent.
fn settle_intents() {
    let _t = ticking();
    let Ok(open) = with_queue(|q| Ok(q.open_intents())) else {
        return;
    };
    for (job, key) in open {
        let Ok(Some(j)) = with_queue(|q| Ok(q.get(&job).cloned())) else {
            continue;
        };
        let started = with_engine(|e| e.get(&j.spec.task).ok())
            .ok()
            .flatten()
            // Back in `queued` (a send that never left, or never tried): not
            // started, whatever turns it had before.
            .is_some_and(|t| t.state != TaskState::Queued);
        let entry = if started {
            QueueEntry::Started { job, key }
        } else {
            QueueEntry::NotStarted {
                job,
                key,
                reason: "the server restarted before the start; nothing was sent".into(),
            }
        };
        let _ = with_queue(|q| q.write(entry));
    }
}

/// How a job's task stands: `None` while it holds its place.
fn ended(state: &TaskState) -> Option<(JobEnd, String)> {
    match state {
        TaskState::Done { .. } => Some((JobEnd::Done, "the task answered".into())),
        TaskState::Failed { reason } => Some((JobEnd::Failed, reason.clone())),
        TaskState::Cancelled { .. } => Some((JobEnd::Cancelled, "the task was cancelled".into())),
        _ => None,
    }
}

pub(super) fn tick() {
    let _t = ticking();
    // Starts by the queue and by workflows are decided one at a time, on
    // what the other last started.
    let _g = start_gate();
    let Ok((jobs, limits)) = with_queue(|q| Ok((q.jobs().clone(), q.limits()))) else {
        return;
    };
    if jobs.values().all(|j| j.is_ended()) {
        return;
    }
    let Ok(tasks) = with_engine(|e| e.list()) else {
        return;
    };
    let tasks: HashMap<String, _> = tasks.into_iter().map(|t| (t.spec.id.clone(), t)).collect();
    // 1. What the engine says of each unfinished job's task.
    for j in jobs.values().filter(|j| !j.is_ended()) {
        let Some(t) = tasks.get(&j.spec.task) else {
            let _ = with_queue(|q| {
                q.write(QueueEntry::Ended {
                    job: j.spec.id.clone(),
                    how: JobEnd::Failed,
                    reason: "the task no longer exists".into(),
                })
            });
            continue;
        };
        let entry = if let Some((how, reason)) = ended(&t.state) {
            Some(QueueEntry::Ended {
                job: j.spec.id.clone(),
                how,
                reason,
            })
        } else {
            match (&j.state, &t.state) {
                // Back to the queue until the subscription allows a turn.
                (JobState::Started { .. }, TaskState::WaitingSubscription { reasons, .. }) => {
                    Some(QueueEntry::Requeued {
                        job: j.spec.id.clone(),
                        reason: format!("waits for the subscription: {}", reasons.join("; ")),
                    })
                }
                // The send never left (the session was busy or unreachable):
                // the engine put the task back; so does the queue.
                (JobState::Started { .. }, TaskState::Queued) => {
                    let now = deck_runtime::store::now_ms();
                    backoff().insert(j.spec.id.clone(), now + 15_000);
                    Some(QueueEntry::Requeued {
                        job: j.spec.id.clone(),
                        reason: "the start did not reach the session; it is tried again".into(),
                    })
                }
                _ => None,
            }
        };
        if let Some(e) = entry {
            let _ = with_queue(|q| q.write(e));
        }
    }
    let Ok(jobs) = with_queue(|q| Ok(q.jobs().clone())) else {
        return;
    };
    // 2. Every task with a turn in flight holds its slot, queued or not; an
    // uncertain one holds its session (the agent may still be at work).
    let busy: Vec<Busy> = tasks
        .values()
        .filter(|t| {
            t.state.turn_in_flight().is_some() || matches!(t.state, TaskState::Uncertain { .. })
        })
        .map(|t| Busy {
            pane: t.spec.pane.clone(),
            workspace: t.spec.workspace.clone(),
            identity: t.spec.identity.clone(),
        })
        .chain(
            super::active()
                .iter()
                .filter(|(_, (owner, _))| !owner.starts_with(super::TASK_OWNER))
                .map(|(pane, _)| Busy {
                    // A turn the user started outside a task: its session only.
                    pane: pane.clone(),
                    workspace: None,
                    identity: String::new(),
                }),
        )
        .collect();
    let now = deck_runtime::store::now_ms();
    let resting: HashMap<String, u64> = backoff()
        .iter()
        .filter(|(_, until)| **until > now)
        .map(|(j, u)| (j.clone(), *u))
        .collect();
    let jobs: std::collections::BTreeMap<_, _> = jobs
        .into_iter()
        .filter(|(id, _)| !resting.contains_key(id))
        .collect();
    // 3. Billing, read only for the sessions of jobs that could start now
    // (each probe runs the agent's `auth status`), once per session. An
    // account whose limit is reached holds all its jobs; any other reason
    // holds the session it was seen on. Planned again until every planned
    // start was checked.
    let mut blocked: HashMap<String, String> = HashMap::new();
    let mut probed: std::collections::HashSet<String> = std::collections::HashSet::new();
    let plan = loop {
        let plan = queue::plan(&jobs, &busy, &blocked, &limits, now);
        let unprobed: Vec<&JobSpec> = plan
            .start
            .iter()
            .filter_map(|id| jobs.get(id))
            .map(|j| &j.spec)
            .filter(|s| !probed.contains(&s.pane))
            .collect();
        if unprobed.is_empty() {
            break plan;
        }
        for s in unprobed {
            probed.insert(s.pane.clone());
            // A session seen blocked is not probed again until its rest ends
            // (each probe runs the agent's `auth status`).
            if let Some((key, why)) = held()
                .get(&s.pane)
                .filter(|h| h.until > now)
                .map(|h| (h.key.clone(), h.why.clone()))
            {
                blocked.insert(key, why);
                continue;
            }
            let before = blocked.len();
            match ServerHost.billing(&s.pane, None) {
                Ok(b) if b.mode == BillingMode::Subscription => {
                    if b.identity.as_deref() != Some(s.identity.as_str()) {
                        blocked.insert(
                            s.pane.clone(),
                            "the session now uses another account".into(),
                        );
                    }
                }
                Ok(b) if b.mode == BillingMode::LimitReached => {
                    let when = b
                        .resets_at_ms
                        .map(|t| format!(" · resets at {t}"))
                        .unwrap_or_default();
                    blocked.insert(
                        s.identity.clone(),
                        format!("the subscription's limit is reached{when}"),
                    );
                }
                Ok(b) => {
                    blocked.insert(s.pane.clone(), b.reasons.join("; "));
                }
                Err(e) => {
                    blocked.insert(s.pane.clone(), format!("the session: {e}"));
                }
            }
            let mut h = held();
            if blocked.len() > before {
                let key = if blocked.contains_key(&s.identity) && !blocked.contains_key(&s.pane) {
                    s.identity.clone()
                } else {
                    s.pane.clone()
                };
                let why = blocked[&key].clone();
                let rest = h
                    .get(&s.pane)
                    .map(|x| x.rest * 2)
                    .unwrap_or(0)
                    .clamp(15_000, 300_000);
                h.insert(
                    s.pane.clone(),
                    Held {
                        key,
                        why,
                        until: now + rest,
                        rest,
                    },
                );
            } else {
                h.remove(&s.pane);
            }
        }
    };
    for (job, why) in &plan.skip {
        let _ = with_queue(|q| {
            q.write(QueueEntry::Ended {
                job: job.clone(),
                how: JobEnd::Skipped,
                reason: why.clone(),
            })
        });
    }
    let _ = with_queue(|q| {
        q.note_why(&plan.why);
        Ok(())
    });
    // 4. Starts, each journaled as an intent first.
    for job in plan.start {
        let Some(j) = jobs.get(&job) else { continue };
        let Ok(key) = with_queue(|q| {
            let key = q.new_id("start");
            q.write(QueueEntry::StartIntent {
                job: job.clone(),
                key: key.clone(),
            })?;
            Ok(key)
        }) else {
            return;
        };
        let started = with_engine(|e| {
            let t = e.get(&j.spec.task)?;
            e.start(&j.spec.task, t.version)
        });
        let entry = match started {
            Ok(Ok(t)) if t.state != TaskState::Queued => {
                backoff().remove(&job);
                QueueEntry::Started { job, key }
            }
            refused => {
                let reason = match refused {
                    Ok(Ok(_)) => {
                        "the start did not reach the session (busy or unreachable)".to_string()
                    }
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.1,
                };
                // Not tried again at once: 15 s, doubling up to 5 minutes.
                let mut b = backoff();
                let prev = b.get(&job).map(|u| u.saturating_sub(now)).unwrap_or(0);
                let wait = (prev * 2).clamp(15_000, 300_000);
                b.insert(job.clone(), now + wait);
                QueueEntry::NotStarted { job, key, reason }
            }
        };
        let _ = with_queue(|q| q.write(entry));
    }
}

/// Whether the engine may start a task in `pane` now without passing the
/// queue's limits (a workflow's role asks this before it starts).
pub(super) fn room_for(pane: &str, workspace: Option<&str>, identity: &str) -> Result<(), String> {
    let limits = with_queue(|q| Ok(q.limits())).map_err(|e| e.1)?;
    let tasks = with_engine(|e| e.list()).map_err(|e| e.1)?;
    let busy: Vec<_> = tasks
        .iter()
        .filter(|t| {
            t.state.turn_in_flight().is_some() || matches!(t.state, TaskState::Uncertain { .. })
        })
        .collect();
    if busy.iter().any(|t| t.spec.pane == pane) {
        return Err("its session is busy".into());
    }
    if let Some(w) = workspace {
        if busy
            .iter()
            .filter(|t| t.spec.workspace.as_deref() == Some(w))
            .count() as u32
            >= limits.per_workspace
        {
            return Err("the workspace is busy".into());
        }
    }
    if busy.iter().filter(|t| t.spec.identity == identity).count() as u32 >= limits.per_identity {
        return Err("the account runs its limit of tasks".into());
    }
    if busy.len() as u32 >= limits.per_server {
        return Err("the server runs its limit of tasks".into());
    }
    Ok(())
}

/// A task the queue holds is started by the queue only.
pub(super) fn holds(task: &str) -> bool {
    with_queue(|q| Ok(q.of_task(task).is_some())).unwrap_or(false)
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
    let priority = || -> Result<u8, ApiError> {
        match params.get("priority") {
            None | Some(Value::Null) => Ok(5),
            Some(p) => p
                .as_u64()
                .filter(|p| *p <= queue::MAX_PRIORITY as u64)
                .map(|p| p as u8)
                .ok_or(("invalid_params", "priority is 0 to 9".to_string())),
        }
    };
    match method {
        "enqueue" => {
            let task_id = need("task_id")?;
            let after: Vec<String> = match params.get("after") {
                None | Some(Value::Null) => Vec::new(),
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|e| ("invalid_params", format!("after: {e}")))?,
            };
            let t = with_engine(|e| e.get(&task_id))?.map_err(super::task_error)?;
            if t.state != TaskState::Queued || t.turns_used() > 0 {
                return Err((
                    "invalid_state",
                    "only a task that was never started joins the queue".into(),
                ));
            }
            let priority = priority()?;
            let job = with_queue(|q| {
                let id = q.new_id("job");
                q.enqueue(JobSpec {
                    id,
                    task: t.spec.id.clone(),
                    pane: t.spec.pane.clone(),
                    workspace: t.spec.workspace.clone(),
                    identity: t.spec.identity.clone(),
                    priority,
                    after,
                    created_ms: deck_runtime::store::now_ms(),
                })
            })?;
            tick();
            Ok(json!({ "job": with_queue(|q| Ok(q.get(&job.spec.id).cloned()))?.unwrap_or(job) }))
        }
        "list" => with_queue(|q| {
            // Unfinished jobs and the last 50 that ended, newest first.
            let mut ended: Vec<_> = q.jobs().values().filter(|j| j.is_ended()).collect();
            ended.sort_by_key(|j| std::cmp::Reverse(j.updated_ms));
            let jobs: Vec<_> = q
                .jobs()
                .values()
                .filter(|j| !j.is_ended())
                .chain(ended.into_iter().take(50))
                .cloned()
                .collect();
            Ok(json!({ "jobs": jobs, "limits": q.limits(), "halted": q.halted() }))
        }),
        "cancel" => {
            let (id, v) = (need("job_id")?, version()?);
            let j = with_queue(|q| q.cancel(&id, v))?;
            // Its task is cancelled with it, whatever its state.
            let _ = with_engine(|e| {
                let t = e.get(&j.spec.task)?;
                if t.state.is_final() {
                    Ok(t)
                } else {
                    e.cancel(&j.spec.task, t.version)
                }
            });
            super::cancel_tool_runs(&j.spec.task);
            Ok(json!({ "job": j }))
        }
        "priority" => {
            let (id, v) = (need("job_id")?, version()?);
            let p = priority()?;
            with_queue(|q| q.prioritize(&id, v, p)).map(|j| json!({ "job": j }))
        }
        "limits" => {
            if let Some(l) = params.get("limits").filter(|l| !l.is_null()) {
                let cur = with_queue(|q| Ok(q.limits()))?;
                let mut merged = serde_json::to_value(cur).unwrap_or_default();
                if let (Some(m), Some(n)) = (merged.as_object_mut(), l.as_object()) {
                    for (k, v) in n {
                        m.insert(k.clone(), v.clone());
                    }
                }
                let limits: QueueLimits = serde_json::from_value(merged)
                    .map_err(|e| ("invalid_params", format!("limits: {e}")))?;
                with_queue(|q| q.set_limits(limits))?;
            }
            with_queue(|q| Ok(json!({ "limits": q.limits() })))
        }
        other => Err((
            "unknown_method",
            format!("unknown method {}queue.{other}", super::PREFIX),
        )),
    }
}
