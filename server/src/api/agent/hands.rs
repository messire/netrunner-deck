//! Tasks start and end programs here (ADR 0018, `deck_work::wait::Hands`). An
//! attempt lives in its pane, whose host starts its program under the
//! attempt's mark: owner, workers and what waits for the chat stay when the
//! next one, maybe of another provider, takes its place.
//!
//! `deck.agent.attempt {pane_id}`, asked by a host each time before it starts
//! a program → `null` (no task works here), or `{task, n, token, session,
//! provider, account, model, kit, rests}`; `rests`: that attempt is over and the
//! next one has not begun, so nothing runs.

pub(super) use deck_agent::refusal::fault_of;
use deck_agent::refusal::{was_cut, went_well};
use deck_constructs::book::Book;
use deck_constructs::turn::At;
use deck_work::task::{attempt_id, Attempt, Task};
use deck_work::tree::{Left, Tree};
use deck_work::wait::{Calls, Hands, Spent, Still};

use super::*;
use crate::api::policy::Program;
use deck_work::policy::Class;

/// So long a host has to come up with the attempt's program.
const UP: Duration = Duration::from_secs(60);
/// So long it has to end the one before, and then we do.
const DOWN: Duration = Duration::from_secs(5);

pub(super) struct Panes;

/// What the host is told of `pane`'s attempt. `chosen`: the conversation the
/// user took there since.
pub(super) fn attempt(pane: &str, chosen: &Value) -> Reply {
    let Some((task, a)) = crate::api::task::of_pane(pane, chosen)? else {
        return Ok(Value::Null);
    };
    let takes = takes_kit(&a) && a.ended_ms.is_none();
    // Its kit is written after its pane is there: a host that asks before waits.
    if takes && task.at == At::Starting && !begun().contains(&attempt_id(&task.id, a.n)) {
        return Err(("not_ready", "its kit is not there yet".into()));
    }
    let kit = takes.then(|| crate::api::task::kit_files(&task.id, a.n));
    Ok(
        json!({ "task": task.id, "n": a.n, "token": a.token.0, "session": a.session,
        "provider": a.provider, "account": a.account, "model": a.model, "kit": kit, "rests": a.ended_ms.is_some() }),
    )
}

/// The attempts that [`Hands::start`] was asked for: what they are
/// given is written.
fn begun() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<String>> {
    static BEGUN: Mutex<std::collections::BTreeSet<String>> =
        Mutex::new(std::collections::BTreeSet::new());
    BEGUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether Claude takes one instead of the whole harness is not measured yet.
fn takes_kit(a: &Attempt) -> bool {
    a.provider != deck_agent::provider::CLAUDE
}

/// The attempt in `pane` that `session` is was refused: a host that comes back
/// repeats how the one before ended. On its own thread: it takes the tasks'
/// lock, and ends the program.
pub(super) fn refused(pane: &str, fault: &'static str, until: Option<u64>, session: Option<&str>) {
    let (pane, Some(session)) = (pane.to_string(), session.map(str::to_string)) else {
        return;
    };
    let tell = move || match crate::api::task::of_pane(&pane, &Value::Null) {
        Ok(Some((task, a))) if is_its(&a, &session) => {
            let id = &task.id;
            let said = crate::api::task::stopped(id, a.n, fault, until);
            if let Err((_, why)) = said {
                tracing::warn!(task = %id, %why, "a refused attempt");
            }
            Panes.end_attempt(id, &a);
            // The task goes on, not that turn.
            if let Some(chat) = registry().get_mut(&pane) {
                chat.tracker.meter.limit_hit = false;
                chat.owed.continue_pending = false;
            }
        }
        _ => {}
    };
    if let Err(err) = spawn_named("deck-refused", tell) {
        tracing::warn!(%err, "a refused attempt is not told");
    }
}

/// As [`refused`], for all whose last turn the limit of Claude's login cut.
pub(super) fn no_account(until: Option<u64>) {
    if !crate::api::task::on() {
        return;
    }
    let cut: Vec<_> = registry()
        .iter()
        .filter(|(_, a)| a.is_claudes() && was_cut(&a.tracker, &a.owed))
        .map(|(pane, a)| {
            let own = a.tracker.meter.account_resets_at;
            let own = own.map(|s| s.saturating_mul(1000));
            (pane.clone(), a.tracker.session_id.clone(), own)
        })
        .collect();
    for (pane, session, own) in cut {
        refused(&pane, "limit", until.or(own), session.as_deref());
    }
}

/// The calls whose tokens are not told yet.
fn calls() -> std::sync::MutexGuard<'static, Calls> {
    static CALLS: Mutex<Calls> = Mutex::new(Calls::new());
    CALLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An event of the host in `pane`; `new`: neither one it
/// took over nor one a server heard before.
pub(super) fn heard(pane: &str, msg: &Value, new: bool) {
    let Some(session) = msg["session_id"].as_str() else {
        return;
    };
    calls().heard(session, msg);
    if new && went_well(msg) {
        worked(pane, session);
    }
}

/// On its own thread: it reads the tasks, and whoever calls holds the registry.
fn worked(pane: &str, session: &str) {
    let (pane, session) = (pane.to_string(), session.to_string());
    let tell = move || {
        if let Err((_, why)) = crate::api::task::worked(&pane, &session) {
            tracing::warn!(%why, "a provider that works again");
        }
    };
    if let Err(err) = spawn_named("deck-worked", tell) {
        tracing::warn!(%err, "a provider that works again is not told");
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
        begun().insert(attempt_id(&task.id, a.n));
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

    fn spent(&self, task: &Task) -> Spent {
        let sessions = task.all_sessions();
        Spent {
            calls: calls().of(sessions.iter().copied()),
            // (A chat may have been there before its task.)
            tokens: crate::api::usage::spent(sessions.iter().copied(), task.created_ms),
        }
    }

    fn quiet_ms(&self, task: &Task) -> Option<u64> {
        static STILL: Mutex<Option<Still>> = Mutex::new(None);
        let a = task.attempt.as_ref().filter(|a| a.ended_ms.is_none())?;
        let said = {
            let all = registry();
            let chat = all.get(&a.pane).filter(|c| is_known(c, &a.session))?;
            // Whoever waits for its workers is quiet.
            if still_owed(&all.agents, &all.workers, &a.pane) != (false, false) {
                return None;
            }
            chat.last_activity_ms
        };
        let holds = crate::api::policy::holds().ok()?;
        if !holds.open(Some(&task.id)).is_empty() {
            return None;
        }
        let tree = Tree::of(&crate::session::data_dir(), &task.id, a);
        let (busy, now) = (tree.busy_ms()?, now_ms());
        let mut still = STILL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let run = attempt_id(&task.id, a.n);
        let moved = still.get_or_insert_default().since(&run, busy, now);
        Some(now.saturating_sub(moved.max(said).max(a.since_ms)))
    }
}

/// Whether its silence means a thing: it is there, and waits neither for the
/// user nor for a limit or a retry.
fn is_known(chat: &Agent, session: &str) -> bool {
    chat.host_connected
        && chat.tracker.session_id.as_deref() == Some(session)
        && chat.tracker.open_requests().is_empty()
        && !chat.tracker.meter.limit_hit
        && !chat.owed.continue_pending
        && !chat.owed.retry_scheduled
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

/// Whether every chat here asks the policy: a host of the version before does not.
pub(super) fn limits() -> Result<(), String> {
    match registry().values().any(|a| a.host_connected && !a.host_current) {
        true => Err("a chat is still on the version before and would not keep to it: reopen its tab, then set it again".into()),
        false => Ok(()),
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
}
