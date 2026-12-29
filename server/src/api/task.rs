//! `deck.task.*`: tasks, their attempts, effects, plan, reviews and holds (ADR 0018).
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`. What may be done is `deck_work::desk`'s to say.
//!
//! A call of an agent names its `pane`, and the `mark` of its environment; one
//! without either is the user's. All of it is off until `<config>/orchestra.json`
//! says `"tasks": true`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use deck_work::brief::{self, Of};
use deck_work::desk::{By, Desk};
use deck_work::files::FileTasks;
use deck_work::policy::{Policy, What, Who};
use deck_work::task::{Attempt, EffectSaid, List, Note, Open, Task, Tasks};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};

fn on() -> bool {
    let path = crate::config::config_dir().join("orchestra.json");
    deck_work::tasks_on(std::fs::read_to_string(path).ok().as_deref())
}

/// The tasks of this server. An error is said each time and tried again.
fn files() -> Result<&'static FileTasks, Refused> {
    static FILES: OnceLock<FileTasks> = OnceLock::new();
    if let Some(files) = FILES.get() {
        return Ok(files);
    }
    let files =
        FileTasks::open(crate::session::data_dir().join("tasks")).map_err(|e| ("disk", e))?;
    for (path, why) in files.broken() {
        tracing::warn!(path = %path.display(), %why, "a task that cannot be read");
    }
    Ok(FILES.get_or_init(|| files))
}

/// One change at a time: what is read stays true until it is written.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The desk, for the time [`alone`] is held.
fn desk() -> Result<Desk<'static>, Refused> {
    static LOADED: AtomicBool = AtomicBool::new(false);
    let engine = super::construct::engine();
    let desk = Desk {
        tasks: files()?,
        ledger: engine.map(|e| e.ledger()),
        secrets: engine.map(|e| e.known_secrets()).unwrap_or_default(),
        now: deck_accounts::now_ms(),
    };
    // Not before there is a ledger to tell.
    if engine.is_some() && !LOADED.swap(true, Ordering::Relaxed) {
        if let Err(e) = desk.loaded(|_| None) {
            LOADED.store(false, Ordering::Relaxed);
            return Err(e);
        }
    }
    Ok(desk)
}

/// The tasks that are not over, for the ledger's size; `None`: not known.
pub(crate) fn open_ids() -> Option<std::collections::HashSet<String>> {
    let files = on().then(files)?.ok()?;
    if !files.broken().is_empty() {
        return None;
    }
    let open = |t: &Task| !t.at.over();
    let all = files.all().ok()?.into_iter().filter(open);
    Some(all.map(|t| t.id).collect())
}

/// Until `api/policy.rs` reads the file: there is none, and nothing is limited.
fn policy() -> &'static dyn Policy {
    &deck_work::fake::Allows
}

fn read<T: DeserializeOwned>(params: &Value) -> Result<T, Refused> {
    serde_json::from_value(params.clone()).map_err(|e| ("invalid_params", e.to_string()))
}

fn word<'a>(params: &'a Value, name: &str) -> Option<&'a str> {
    let word = params.get(name).and_then(Value::as_str);
    word.filter(|w| !w.is_empty())
}

fn id(params: &Value) -> Result<&str, Refused> {
    word(params, "id").ok_or(("invalid_params", "id is required".into()))
}

fn by(params: &Value) -> By {
    let own = |name| word(params, name).map(str::to_string);
    By {
        pane: own("pane"),
        mark: own("mark"),
    }
}

/// What the policy knows of the caller; `None`: the user, who sees all.
fn who(desk: &Desk, by: &By, params: &Value) -> Result<Option<Who>, Refused> {
    if *by == By::default() {
        return Ok(None);
    }
    let task = desk.of_caller(by)?;
    let attempt = task.as_ref().and_then(|t| t.attempt.clone());
    let attempt = attempt.unwrap_or_default();
    let some = |s: String| Some(s).filter(|s| !s.is_empty());
    Ok(Some(Who {
        cwd: match &task {
            Some(t) => Some(t.cwd.clone()),
            None => word(params, "from_cwd").map(Into::into),
        },
        class: task.as_ref().and_then(|t| t.class),
        task: task.map(|t| t.id),
        session: some(attempt.session),
        provider: some(attempt.provider),
        account: attempt.account,
        model: attempt.model,
        ..Default::default()
    }))
}

fn sees(who: &Option<Who>, task: &Task) -> bool {
    let project = task.cwd.clone();
    who.as_ref()
        .is_none_or(|w| policy().decide(w, &What::See { project }).allowed())
}

/// The session of the caller's pane, as the first attempt of a task.
fn here(pane: Option<&str>) -> Result<Attempt, Refused> {
    let none = || {
        (
            "invalid_params",
            "here: only a chat of Deck can be one".to_string(),
        )
    };
    let pane = pane.ok_or_else(none)?;
    let all =
        super::construct::ask_self("deck.agent.list", json!({})).map_err(|e| ("not_ready", e))?;
    let mut all = all["agents"].as_array().into_iter().flatten();
    let chat = all.find(|a| a["pane_id"] == pane).ok_or_else(none)?;
    let own = |name: &str| chat[name].as_str().map(str::to_string);
    Ok(Attempt {
        pane: pane.into(),
        session: own("session_id").unwrap_or_default(),
        provider: own("provider").unwrap_or("claude".into()),
        model: own("model"),
        ..Default::default()
    })
}

fn open(params: &Value, by: &By) -> Result<Task, Refused> {
    let mut o: Open = read(params)?;
    if let Some(cwd) = &o.cwd {
        let real = std::fs::canonicalize(cwd).ok().filter(|p| p.is_dir());
        let real = real.ok_or_else(|| ("invalid_params", format!("{cwd} is no folder")))?;
        let real = real.to_string_lossy();
        // Not in the form with `\\?\`, which programs do not take.
        o.cwd = Some(real.strip_prefix(r"\\?\").unwrap_or(&real).into());
    }
    // It asks the registry: before anything is locked.
    let first = o.here.then(|| here(by.pane.as_deref())).transpose()?;
    let class = o.cwd.as_deref().and_then(|c| policy().class_of(c));
    let _alone = alone();
    desk()?.open(&o, by, first, class, None)
}

fn told(desk: &Desk, id: &str) -> Result<String, Refused> {
    let task = desk.get(id)?;
    let kept = |id: &String| desk.tasks.get(id).ok();
    let children: Vec<Task> = task.children.iter().filter_map(kept).collect();
    let mut above = Vec::new();
    let mut up = task.parent.as_ref().and_then(kept);
    while let Some(t) = up {
        up = t.parent.as_ref().and_then(kept);
        above.push(t);
    }
    let folder = task.worktree.as_ref().unwrap_or(&task.cwd);
    let of = Of {
        above: &above,
        children: &children,
        holds: Vec::new(),
        now: Some(brief::look(std::path::Path::new(folder))),
    };
    Ok(brief::brief(desk.ledger, &task, of))
}

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !on() {
        return Err(unknown("deck.task.", method));
    }
    let by = by(params);
    let shown = |desk: &Desk, id: &str| desk.show(id).map(|s| json!(s));
    let task = match method {
        "open" => open(params, &by)?,
        "list" => {
            let _alone = alone();
            let desk = desk()?;
            let who = who(&desk, &by, params)?;
            let all = desk.tasks.all().map_err(deck_work::desk::refused)?;
            let mut tasks: Vec<_> = all.iter().filter(|t| sees(&who, t)).collect();
            tasks.sort_by_key(|t| (std::cmp::Reverse(t.created_ms), t.id.clone()));
            return Ok(json!(List {
                tasks: tasks.into_iter().map(Task::short).collect(),
                now_ms: desk.now,
            }));
        }
        "show" | "brief" => {
            let desk = {
                let _alone = alone();
                desk()?
            };
            let own = if params["mine"] == true {
                let none = || ("not_found", "this session works on no task".to_string());
                Some(desk.of_caller(&by)?.ok_or_else(none)?.id)
            } else {
                None
            };
            let id = own.as_deref().map_or_else(|| id(params), Ok)?;
            let who = who(&desk, &by, params)?;
            if !sees(&who, &desk.get(id)?) {
                // Not even that it is there.
                return Err(("not_found", "there is no such task".into()));
            }
            if method == "brief" {
                return Ok(json!({ "text": told(&desk, id)? }));
            }
            return shown(&desk, id);
        }
        "note" => {
            let _alone = alone();
            desk()?.note(&read::<Note>(params)?, params, &by)?
        }
        "effect" => {
            let _alone = alone();
            desk()?.effect(&read::<EffectSaid>(params)?, &by)?
        }
        "done" | "cancel" => {
            let _alone = alone();
            let desk = desk()?;
            let (id, rev) = (id(params)?, params.get("rev").and_then(Value::as_u64));
            if method == "done" {
                desk.done(id, rev, word(params, "result").unwrap_or(""), &by)?
            } else {
                // The task itself is the first.
                desk.cancel(id, rev, &by)?.swap_remove(0)
            }
        }
        _ => return Err(unknown("deck.task.", method)),
    };
    let _alone = alone();
    shown(&desk()?, &task.id)
}
