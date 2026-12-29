//! Tasks start and end programs here (ADR 0018, `deck_work::wait::Hands`). An
//! attempt lives in its pane, whose host starts its program under the
//! attempt's mark: owner, workers and what waits for the chat stay when the
//! next one, maybe of another provider, takes its place.
//!
//! `deck.agent.attempt {pane_id}`, asked by a host each time before it starts
//! a program → `null` (no task works here), or `{task, n, token, session,
//! provider, account, model, kit, rests}`; `rests`: that attempt is over and the
//! next one has not begun, so nothing runs.

use deck_agent::provider::KitFiles;
use deck_constructs::turn::At;
use deck_work::kit;
use deck_work::task::{Attempt, Task};
use deck_work::tree::{Left, Tree};
use deck_work::wait::Hands;

use super::*;
use crate::api::policy::Program;
use deck_work::policy::Class;

/// So long a host has to come up with the attempt's program.
const UP: Duration = Duration::from_secs(60);
/// So long it has to end the one before, and then we do.
const DOWN: Duration = Duration::from_secs(5);

pub(super) struct Panes;

/// What the host is told of `pane`'s attempt.
pub(super) fn attempt(pane: &str) -> Reply {
    let Some((task, a)) = crate::api::task::of_pane(pane)? else {
        return Ok(Value::Null);
    };
    let kit = match std::fs::read(kit_file(&task.id, a.n)) {
        Ok(text) => serde_json::from_slice(&text).unwrap_or_default(),
        // [`Hands::start`] is about to write it.
        Err(_) if takes_kit(&a) && task.at == At::Starting => {
            return Err(("not_ready", "its kit is not there yet".into()))
        }
        Err(_) => Value::Null,
    };
    Ok(
        json!({ "task": task.id, "n": a.n, "token": a.token.0, "session": a.session,
        "provider": a.provider, "account": a.account, "model": a.model, "kit": kit, "rests": a.ended_ms.is_some() }),
    )
}

/// Whether Claude takes one instead of the whole harness is not measured yet.
fn takes_kit(a: &Attempt) -> bool {
    a.provider != deck_agent::provider::CLAUDE
}

/// How the attempt's program takes its kit, beside the kit itself.
fn kit_file(id: &str, n: u32) -> std::path::PathBuf {
    let attempt = deck_work::task::attempt_id(id, n);
    kit::folder(&crate::session::data_dir(), &attempt).join("start.json")
}

/// The kit of an attempt that is about to start. One that cannot be had is
/// said to the session, not left out in silence.
fn make_kit(task: &Task, a: &Attempt) -> Result<(), String> {
    let role = a.role.as_ref().map(|role| {
        let shown = crate::api::role::answer("show", &json!({ "id": role.id }));
        let shown = shown.map_err(|(_, why)| why)?;
        serde_json::from_value::<deck_catalog::store::RoleShow>(shown).map_err(|e| e.to_string())
    });
    let made = role.transpose().and_then(|role| {
        let role = role.as_ref().map(|r| &r.resolved);
        crate::api::harness::kit_for(task, a.n, &a.provider, a.model.as_deref(), role)
    });
    let files = made.map(|(_, files)| files).unwrap_or_else(|why| {
        tracing::warn!(task = %task.id, %why, "an attempt without its kit");
        KitFiles {
            instructions: Some(format!(
                "What this task was to be given is not there: {why}"
            )),
            ..KitFiles::default()
        }
    });
    let file = kit_file(&task.id, a.n);
    let write = || {
        std::fs::create_dir_all(file.with_file_name(""))?;
        let new = file.with_extension("new");
        std::fs::write(&new, json!(files).to_string())?;
        std::fs::rename(new, &file)
    };
    write().map_err(|e| format!("{}: {e}", file.display()))
}

/// An answer that no provider's own program gives, so for Claude it is none:
/// AUTO-SWITCH goes on with its turn.
pub(super) fn fault_of(msg: &Value) -> Option<&'static str> {
    use deck_agent::provider::Outcome;
    match Outcome::of(msg)? {
        Outcome::Limit => Some("limit"),
        Outcome::Auth => Some("auth"),
        _ => None,
    }
}

/// The attempt in `pane` that `session` is was refused: a host that comes back
/// repeats how the one before ended. On its own thread: it takes the tasks'
/// lock, and ends the program.
pub(super) fn refused(pane: &str, fault: &'static str, until: Option<u64>, session: Option<&str>) {
    let (pane, Some(session)) = (pane.to_string(), session.map(str::to_string)) else {
        return;
    };
    let tell = move || match crate::api::task::of_pane(&pane) {
        Ok(Some((task, a))) if is_its(&a, &session) => {
            let id = &task.id;
            let said = crate::api::task::stopped(id, a.n, fault, until);
            if let Err((_, why)) = said {
                tracing::warn!(task = %id, %why, "a refused attempt");
            }
            Panes.end_attempt(id, &a);
        }
        _ => {}
    };
    if let Err(err) = spawn_named("deck-refused", tell) {
        tracing::warn!(%err, "a refused attempt is not told");
    }
}

fn is_its(a: &Attempt, session: &str) -> bool {
    a.ended_ms.is_none() && a.session == session
}

fn tell_host(pane: &str, id: &str, n: u32, end: bool) -> Reply {
    super::operation("attempt", pane, &json!({ "task": id, "n": n, "end": end }))
}

/// The host of `pane` runs `session`.
fn is_up(pane: &str, session: &str) -> bool {
    registry().get(pane).is_some_and(|a| {
        a.host_connected
            // (A host says it when the program runs.)
            && a.tracker.session_id.as_deref() == Some(session)
    })
}

impl Panes {
    fn end_attempt(&self, id: &str, a: &Attempt) -> Left {
        let left = self.end_programs(id, a);
        if left == Left::Gone {
            let run = deck_work::task::attempt_id(id, a.n);
            if let Err(err) = kit::clear(&crate::session::data_dir(), &run) {
                tracing::warn!(%run, %err, "the kit of an attempt stays");
            }
        }
        left
    }

    fn end_programs(&self, id: &str, a: &Attempt) -> Left {
        // (Without a host its program went with it, or is ended below.)
        let _ = tell_host(&a.pane, id, a.n, true);
        let tree = Tree::of(&crate::session::data_dir(), id, a);
        let begun = Instant::now();
        while begun.elapsed() < DOWN {
            match tree.look() {
                Left::Runs(_) => std::thread::sleep(Duration::from_millis(50)),
                left => return left,
            }
        }
        tree.end(DOWN)
    }
}

impl Hands for Panes {
    fn pane(&self, task: &Task) -> Result<String, String> {
        let cwd = task.worktree.as_ref().unwrap_or(&task.cwd);
        let owner = crate::api::task::pane_above(task);
        let place = owner.as_deref().map(place_of).unwrap_or(Value::Null);
        // Its host starts nothing before it asked what.
        let env = json!({ crate::agent_host::TASK_ENV: "1" });
        let (pane, unnamed) = runs::open_tab(cwd, &task.title, &place, &env)?;
        if unnamed && !task.title.is_empty() {
            runs::name_tab(&pane, &task.title);
        }
        if let Some(owner) = owner {
            adopt(&pane, &json!({ "owner": owner })).map_err(|(_, why)| why)?;
        }
        Ok(pane)
    }

    fn start(&self, task: &Task) -> Result<(), String> {
        let a = task.attempt.as_ref().ok_or("it has no attempt")?;
        if takes_kit(a) {
            make_kit(task, a)?;
        }
        let begun = Instant::now();
        while !is_up(&a.pane, &a.session) {
            // A new pane's host asks by itself; the one that is there waits for this.
            let told = tell_host(&a.pane, &task.id, a.n, false);
            if begun.elapsed() >= UP || runs::pane_gone(&a.pane) {
                self.end_attempt(&task.id, a);
                let why = told.err().map(|(_, why)| why);
                return Err(why.unwrap_or_else(|| "its program did not start in time".into()));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let brief = crate::api::task::answer("brief", &json!({ "id": task.id }));
        let brief = brief.map_err(|(_, why)| why)?;
        // The same id if it is said again: it is taken once.
        let id = deck_agent::message_id(&format!("brief {}/a{}", task.id, a.n));
        let mut send = json!({ "text": brief["text"], "uuid": id, "from": "agent" });
        let owner = registry().get(&a.pane).and_then(|a| a.started_by.clone());
        if let Some(owner) = owner {
            send["sender"] = json!(owner);
            send["initial"] = json!(true);
        }
        super::operation("send", &a.pane, &send).map_err(|(_, why)| why)?;
        Ok(())
    }

    fn end(&self, task: &Task) -> Left {
        match &task.attempt {
            Some(a) => self.end_attempt(&task.id, a),
            None => Left::Gone,
        }
    }
}

/// What the program in `pane` runs on, for the policy.
pub(super) fn program(pane: &str) -> Program {
    let found = registry().get(pane).filter(|a| a.host_connected).map(|a| {
        let claude = Some(deck_agent::provider::CLAUDE.to_string());
        (
            a.provider.clone().or(claude),
            a.account.clone(),
            a.tracker.model.clone(),
        )
    });
    let Some((provider, account, model)) = found else {
        return Program::default();
    };
    let list = runs::call("workspace.list", json!({})).unwrap_or(Value::Null);
    let id = &place_of(pane)["workspace_id"];
    let mut all = list["workspaces"].as_array().into_iter().flatten();
    let its = all.find(|w| w["workspace_id"] == *id);
    Program {
        provider,
        account,
        model,
        workspace: its.and_then(|w| w["label"].as_str().map(Into::into)),
    }
}

/// The class of the chat in `pane` went up, on disk: its host reads it there
/// before each message, and every second. One that would not is not told.
pub(super) fn raise(pane: &str, _: Class) -> Result<(), String> {
    match registry().get(pane) {
        Some(a) if a.host_connected && a.host_current && a.account.is_some() => Ok(()),
        _ => Err("it is not known which account this chat runs on".into()),
    }
}

/// Where a pane is, as [`runs::open_tab`] takes it.
fn place_of(pane: &str) -> Value {
    let list = runs::call("pane.list", json!({})).unwrap_or(Value::Null);
    let mut all = list["panes"].as_array().into_iter().flatten();
    let its = all.find(|p| p["pane_id"] == pane);
    json!({ "workspace_id": its.map(|p| p["workspace_id"].clone()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_of_the_attempt_before_is_not_this_ones() {
        let mut now = Attempt {
            session: "s-2".into(),
            ..Attempt::default()
        };
        assert!(!is_its(&now, "s-1") && is_its(&now, "s-2"));
        now.ended_ms = Some(1);
        assert!(!is_its(&now, "s-2"));
    }

    #[test]
    fn only_another_providers_refusal_ends_an_attempt() {
        let end = |outcome: &str| json!({ "type": "result", "deck_outcome": outcome });
        assert_eq!(fault_of(&end("limit")), Some("limit"));
        assert_eq!(fault_of(&end("auth")), Some("auth"));
        assert_eq!(fault_of(&end("completed")), None);
        assert_eq!(fault_of(&end("lost")), None);
        assert_eq!(
            fault_of(&json!({ "type": "result", "is_error": true })),
            None
        );
    }
}
