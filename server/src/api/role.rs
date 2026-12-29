//! `deck.role.*`: the roles of the catalogue (ADR 0018), for the user in Deck
//! and for agents; what they do is in `deck_catalog::ops`. Off until
//! `orchestra.json` says `"tasks": true`.
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.

use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use deck_catalog::item::Resolved;
use deck_catalog::ops::{Agent, By, Clean};
use deck_catalog::{builtin, Disk};
use deck_constructs::secrets;
use deck_work::task::{read_mark, Task};
use serde_json::Value;

use super::machine::now_ms;
use super::opt_in::{unknown, Refused};

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !switched_on() {
        return Err(unknown("deck.role.", method));
    }
    let used_by = |role: &str| {
        let tasks = open_tasks().into_iter();
        let tasks = tasks.filter(|t| {
            let attempt = t.attempt.as_ref();
            attempt.is_some_and(|a| a.role.as_ref().is_some_and(|r| r.id == role))
        });
        tasks.map(|t| t.id).collect()
    };
    let by = by(params);
    // Of the vault only what its name calls a secret counts in a name: a
    // provider or a project may be called as another value is.
    let (mut known, mut sure) = (Vec::new(), Vec::new());
    if matches!(method, "create" | "edit" | "clone" | "import") {
        // One that cannot be read is no empty one.
        known = deck_accounts::secrets::known().map_err(|e| ("not_ready", e))?;
        sure = known.clone();
        sure.retain(|(name, _)| deck_accounts::secrets::says_secret(name));
        let used = super::construct::engine().map_or(Vec::new(), |e| e.known_secrets());
        known.extend(used.iter().cloned());
        sure.extend(used);
    }
    let clean = Clean {
        text: &|text| secrets::clean(text, &known),
        secret: &|text| secrets::clean(text, &sure) != text,
    };
    let all = catalogue();
    let reply = deck_catalog::ops::call(all, method, params, &by, &used_by, clean, now_ms());
    match reply {
        None => Err(unknown("deck.role.", method)),
        Some(r) => {
            let r = r.map_err(|e| (e.code(), e.to_string()))?;
            if !matches!(method, "list" | "show" | "diff" | "export") {
                // Who waits for a role that was not there is looked at again.
                super::task::AGAIN.store(true, Ordering::Relaxed);
            }
            Ok(r)
        }
    }
}

/// The role `id` for this task or its steps, and the task it is taken from: one that an agent made counts
/// in the task it was made in, and in the steps of that.
pub(crate) fn assigned<'a>(id: &str, task: &'a Task) -> Result<(Resolved, &'a str), String> {
    let project = super::harness::key_of(&task.cwd);
    let mut of = task.id.as_str();
    loop {
        let found = deck_catalog::resolve::assign(catalogue(), id, Some(of), project.as_deref());
        match (found, of.rsplit_once('/')) {
            (Err(_), Some((up, _))) => of = up,
            (found, _) => return found.map(|r| (r, of)).map_err(|e| e.to_string()),
        }
    }
}

/// Are tasks, and with them roles and the index, switched on?
pub(crate) fn switched_on() -> bool {
    let path = crate::config::config_dir().join("orchestra.json");
    deck_work::tasks_on(std::fs::read_to_string(path).ok().as_deref())
}

/// The catalogue of this user, with the roles this build brings along.
pub(crate) fn catalogue() -> &'static Disk {
    static ALL: OnceLock<Disk> = OnceLock::new();
    ALL.get_or_init(|| {
        let all = Disk::new(crate::config::config_dir().join("catalog"));
        if let Err(err) = builtin::install(&all, now_ms()) {
            tracing::warn!(%err, "the roles of this build are not in the catalogue");
        }
        all
    })
}

/// The caller's pane and mark come with every request of an agent; without
/// them it is the user, in Deck.
pub(crate) fn by(params: &Value) -> By {
    let agent = ["pane", "mark"].iter().any(|k| params[k].is_string());
    match agent {
        false => By::User,
        true => {
            let task = task_of(params);
            let cwd = task.as_ref().map(|t| t.cwd.as_str());
            By::Agent(Agent {
                project: cwd
                    .or_else(|| params["cwd"].as_str())
                    .and_then(super::harness::key_of),
                hidden: !super::harness::sees(params, task.as_ref()),
                task: task.map(|t| t.id),
            })
        }
    }
}

/// The open task whose attempt the caller is.
pub(crate) fn task_of(params: &Value) -> Option<Task> {
    let mark = params["mark"].as_str().and_then(read_mark);
    let pane = params["pane"].as_str().filter(|p| !p.is_empty());
    open_tasks()
        .into_iter()
        .find(|t| match (&mark, &t.attempt) {
            (Some((_, _, token)), _) => t.current(token),
            (None, Some(a)) => a.ended_ms.is_none() && pane == Some(a.pane.as_str()),
            _ => false,
        })
}

/// The tasks that are not over, from their files.
pub(crate) fn open_tasks() -> Vec<Task> {
    let mut tasks = changed_tasks(0);
    tasks.retain(|t| !t.at.over());
    tasks
}

/// Those whose files were written since then, whatever their state.
pub(crate) fn changed_tasks(since_ms: u64) -> Vec<Task> {
    let since = std::time::UNIX_EPOCH + std::time::Duration::from_millis(since_ms);
    let dir = std::fs::read_dir(crate::session::data_dir().join("tasks"));
    let files = dir.into_iter().flatten().flatten().map(|e| e.path());
    let files = files.filter(|p| p.extension().is_some_and(|x| x == "json"));
    let fresh = |p: &std::path::PathBuf| {
        let changed = p.metadata().and_then(|m| m.modified());
        since_ms == 0 || changed.is_ok_and(|t| t >= since)
    };
    let tasks = files.filter(fresh);
    let tasks = tasks.filter_map(|p| serde_json::from_slice(&std::fs::read(p).ok()?).ok());
    tasks.collect()
}
