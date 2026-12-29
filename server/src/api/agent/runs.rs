//! Worker reports (ADR 0012): the user answers, closes and brings back the
//! one conversation behind an event its owner was told of. The link is the
//! server's own record (`deck_agent::reports`): event id → Claude session
//! id → the pane that session has now. Nothing goes by a name or by what
//! is on screen.
//!
//! Closing and restoring ask this server for tabs like any client does
//! (`crate::send_line`), so neither the registry nor the store may be held
//! over such a call.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::reports::{event_words, reply_text, said_in, OldEvent, Run, Seen};
use deck_agent::work::{same_dir, task_file_name};
use deck_agent::Status;
use serde_json::{json, Value};

use super::{kept, now_ms, operate, registry, Agent, Registry, Reply};
use crate::api::orchestra::{flush, store};
use crate::thread_spawn::{spawn_named, spawn_named_with};

/// How long a request for reports waits for the search for old ones.
const OLD_ANSWER: Duration = Duration::from_secs(8);
/// How long a restored session may take to come up, all in all ...
const RESTORE_LIMIT: Duration = Duration::from_secs(60);
/// ... and how much of that the request waits for (Deck gives a call 15 s).
const RESTORE_ANSWER: Duration = Duration::from_secs(10);

fn text<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub(super) fn call(method: &str, params: Value) -> Result<Value, String> {
    let line = json!({ "id": "deck-runs", "method": method, "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or("the server did not answer itself")?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
    match reply.get("error") {
        Some(err) => Err(err["message"].as_str().unwrap_or("refused").to_string()),
        None => Ok(reply.get("result").cloned().unwrap_or(Value::Null)),
    }
}

/// The conversation behind the request's event.
fn run_of(params: &Value) -> Result<(String, String, Run), (&'static str, String)> {
    let event = text(params, "event").ok_or(("invalid_params", "event is required".into()))?;
    let store = store();
    let session = store.reports.session_of(event).map(str::to_string);
    let run = session
        .as_deref()
        .and_then(|s| store.reports.run(s))
        .cloned();
    match (session, run) {
        (Some(session), Some(run)) => Ok((event.to_string(), session, run)),
        _ => Err((
            "run_unknown",
            "this server does not know which session that message came from".into(),
        )),
    }
}

/// The pane that runs this conversation now (`first`: the one it had last).
fn live_pane(reg: &HashMap<String, Agent>, session: &str, first: &str) -> Option<String> {
    let has = |a: &Agent| !a.epoch.is_empty() && a.tracker.session_id.as_deref() == Some(session);
    if reg.get(first).is_some_and(has) {
        return Some(first.to_string());
    }
    reg.iter().find(|(_, a)| has(a)).map(|(p, _)| p.clone())
}

pub(super) fn pane_gone(pane: &str) -> bool {
    call("pane.get", json!({ "pane_id": pane })).is_err_and(|e| e.contains("not found"))
}

/// `deck.agent.reports`.
pub(super) fn reports(params: &Value) -> Reply {
    let mut ids: Vec<String> = params
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str().map(str::to_string))
        .collect();
    link_old(&ids);
    // What the chat's own conversation handed on: Deck cannot name those.
    if let Some(by) = text(params, "owner_session") {
        let handed = store().reports.handed_by(by);
        ids.extend(handed.into_iter().map(|h| h.event));
    }
    let kept = store().reports.events(&ids);
    let sessions: HashSet<&String> = kept.iter().map(|(_, s, _)| s).collect();
    let mut states: HashMap<String, Value> = HashMap::new();
    for session in sessions {
        let Some(mut run) = store().reports.run(session).cloned() else {
            continue;
        };
        let live = {
            let reg = registry();
            live_pane(&reg, session, &run.pane).map(|pane| {
                let a = &reg[&pane];
                (pane, a.tracker.status(), a.host_connected)
            })
        };
        // Named by its key or task text by the server itself: the user knows
        // it by its tab.
        if let Some((pane, _, _)) = &live {
            let auto = store().label_of(pane);
            if auto.as_deref() == Some(run.title.as_str()) {
                if let Some(label) = tab_name(pane).filter(|l| *l != run.title) {
                    store().reports.renamed(pane, &label);
                    run.title = label;
                }
            }
        }
        // Not here and not said to be closed: its host is on its way after a
        // restart, or its pane went while the server was down.
        if live.is_none() && run.closed_ms.is_none() && pane_gone(&run.pane) {
            store().reports.closed(session, now_ms());
            run.closed_ms = Some(now_ms());
        }
        let state = match (&live, run.closed_ms) {
            (Some((_, _, true)), _) => "open",
            (None, Some(_)) => "closed",
            _ => "offline",
        };
        let restorable = state != "closed" || crate::api::transcript::cwd_of(session).is_some();
        states.insert(
            session.clone(),
            json!({
                "run": session, "title": run.title, "state": state, "restorable": restorable,
                "pane_id": live.as_ref().map(|(p, _, _)| p),
                "status": live.as_ref().map(|(_, s, _)| s.as_str()),
            }),
        );
    }
    let mut out = serde_json::Map::new();
    for (event, session, mut report) in kept {
        let Some(state) = states.get(&session).and_then(Value::as_object) else {
            continue;
        };
        for (k, v) in state {
            report[k] = v.clone();
        }
        out.insert(event, report);
    }
    Ok(json!({ "reports": out }))
}

/// What the user sees a pane called: its own label, else its tab's, when it
/// is alone there and the tab has a name (not just its number).
fn tab_name(pane: &str) -> Option<String> {
    let list = call("pane.list", json!({})).ok()?;
    let panes = list["panes"].as_array()?;
    let info = panes.iter().find(|p| p["pane_id"].as_str() == Some(pane))?;
    if let Some(own) = text(info, "label") {
        return Some(own.to_string());
    }
    if panes
        .iter()
        .filter(|p| p["tab_id"] == info["tab_id"])
        .count()
        != 1
    {
        return None;
    }
    let tabs = call("tab.list", json!({})).ok()?;
    let tab = tabs["tabs"]
        .as_array()?
        .iter()
        .find(|t| t["tab_id"] == info["tab_id"])?;
    text(tab, "label")
        .filter(|l| tab["number"].as_u64().map(|n| n.to_string()).as_deref() != Some(*l))
        .map(str::to_string)
}

/// Events looked for once already, found or not.
static LOOKED_FOR: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Reports made by a server from before ADR 0012 have no run noted. Which
/// conversation said them is in the transcripts: the one that has exactly
/// those words at that time. More than one, or none: the report stays plain.
fn link_old(ids: &[String]) {
    // A stop in the middle of a turn has no words of its own: it goes with
    // the turn's end, now or once that is there.
    let (old, stops): (Vec<OldEvent>, Vec<OldEvent>) = store()
        .unlinked(ids)
        .into_iter()
        .partition(|e| e.text.is_some());
    search_old(old);
    for e in stops {
        let host = e.id.rsplit_once('/').map_or("", |(host, _)| host);
        let mut store = store();
        if let Some(session) = store.reports.session_of_turn(host, e.turn) {
            store.reports.note_old(&session, &e);
        }
    }
}

fn search_old(mut old: Vec<OldEvent>) {
    let looked = |f: &mut dyn FnMut(&mut HashSet<String>)| {
        let mut done = LOOKED_FOR.lock().unwrap_or_else(PoisonError::into_inner);
        f(done.get_or_insert_with(HashSet::new))
    };
    looked(&mut |done| old.retain(|e| !done.contains(&e.id)));
    // A worker whose host is not back yet (a restart) is looked for later.
    let workers: HashSet<String> = old.iter().map(|e| e.worker.clone()).collect();
    let starting: HashSet<String> = workers
        .into_iter()
        .filter(|w| session_in(w).is_none() && !pane_gone(w))
        .collect();
    old.retain(|e| !starting.contains(&e.worker));
    // (Another request may have taken them meanwhile.)
    looked(&mut |done| old.retain(|e| done.insert(e.id.clone())));
    if old.is_empty() {
        return;
    }
    let (tell, told) = std::sync::mpsc::channel();
    // (Without a thread for it the answer waits until it is done.)
    let search = move || {
        find_old(&old);
        let _ = tell.send(());
    };
    if let Err((search, _)) = spawn_named_with("deck-reports", search, |search| search()) {
        search();
    }
    let _ = told.recv_timeout(OLD_ANSWER);
}

/// The conversation a pane runs now.
fn session_in(pane: &str) -> Option<String> {
    registry()
        .get(pane)
        .filter(|a| !a.epoch.is_empty())
        .and_then(|a| a.tracker.session_id.clone())
}

fn find_old(old: &[OldEvent]) {
    let since = old.iter().map(|e| e.at_ms).min().unwrap_or(0);
    let time_ms = |t: &str| deck_accounts::parse_rfc3339(t).map(|s| s * 1000);
    let mut said_by: Vec<Vec<String>> = vec![Vec::new(); old.len()];
    // (A little earlier: the last words may be older than the turn's end.)
    for (session, path) in crate::api::transcript::written_since(since.saturating_sub(120_000)) {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        for i in said_in(String::from_utf8_lossy(&bytes).lines(), old, time_ms) {
            said_by[i].push(session.clone());
        }
    }
    for (e, sessions) in old.iter().zip(&said_by) {
        // A resumed conversation may exist in a copy: the one in the pane.
        let session = match sessions.as_slice() {
            [one] => Some(one.clone()),
            more => session_in(&e.worker).filter(|s| more.contains(s)),
        };
        let Some(session) = session.as_deref() else {
            continue;
        };
        if store().reports.run(session).is_none() {
            let live = live_pane(&registry(), session, &e.worker);
            let pane = live.as_deref().unwrap_or(&e.worker);
            let title = live
                .as_deref()
                .and_then(tab_name)
                .or_else(|| label_kept(pane, session, live.is_some()))
                .or_else(|| crate::api::transcript::task_of(session))
                .unwrap_or_default();
            let seen = Seen {
                session,
                pane,
                owner: e.owner.as_deref(),
            };
            let mut store = store();
            store.run_open(&seen, Some(&title));
            if live.is_none() {
                store.reports.closed(session, now_ms());
            }
        }
        store().reports.note_old(session, e);
    }
}

/// The key or task `work start` kept for this pane, when it was for this
/// conversation.
fn label_kept(pane: &str, session: &str, live: bool) -> Option<String> {
    let record = read_json(&records_dir().join(task_file_name(pane)))?;
    (live || record["session_id"].as_str() == Some(session))
        .then(|| store().label_of(pane))
        .flatten()
}

/// `deck.agent.reply`: the user's answer to one report, to the session it
/// came from and no other. Looked up and handed over with the registry
/// held, so the session cannot change in between.
pub(super) fn reply(params: &Value) -> Reply {
    let (event, session, run) = run_of(params)?;
    let words = text(params, "text").unwrap_or_default();
    let reply_id = text(params, "reply_id").map(str::to_string);
    kept(|reg| answer_run(reg, params, (event, session, run), words, reply_id))
}

fn answer_run(
    reg: &mut Registry,
    params: &Value,
    (event, session, run): (String, String, Run),
    words: &str,
    reply_id: Option<String>,
) -> Reply {
    let Some(pane) = live_pane(reg, &session, &run.pane) else {
        return Err(if run.closed_ms.is_some() {
            (
                "run_closed",
                format!("not sent: \"{}\" is closed", run.title),
            )
        } else {
            (
                "run_unavailable",
                format!(
                    "not sent: \"{}\" is not here any more (another conversation runs in its tab, or it is still starting)",
                    run.title
                ),
            )
        });
    };
    // The same answer sent again after a lost reply was delivered before.
    if let Some(id) = &reply_id {
        if !store().reports.is_new_reply(&event, id) {
            return Ok(json!({ "pane_id": pane, "queued": false, "repeated": true }));
        }
    }
    let agent = &reg[&pane];
    if !agent.host_connected || !agent.inbox.is_linked() {
        return Err((
            "run_unavailable",
            format!("not sent: \"{}\" is not connected right now", run.title),
        ));
    }
    let report = store().reports.event(&event).unwrap_or(Value::Null);
    let turn = report["turn"].as_u64().unwrap_or(0);
    let quote = text(params, "quote")
        .or_else(|| report["text"].as_str().filter(|t| !t.trim().is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| event_words(report["type"].as_str().unwrap_or(""), turn));
    // (An empty answer is refused as an empty message is.)
    if words.trim().is_empty()
        && params
            .get("images")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    {
        return Err(("invalid_params", "the answer is empty".into()));
    }
    let sent = operate(
        reg,
        "send",
        &pane,
        &json!({ "text": reply_text(&event, turn, &quote, words), "images": params.get("images").cloned().unwrap_or(json!([])), "for_owner": true, "origin": params.get("origin") }),
    )?;
    let id = reply_id.unwrap_or_else(|| format!("{event}#{}", now_ms()));
    store()
        .reports
        .replied(&event, &id, words, &quote, now_ms());
    Ok(json!({ "pane_id": pane, "queued": sent["queued"] }))
}

/// One close or restore of a run at a time: a second click waits for none
/// and changes nothing.
struct Busy(String);

static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

impl Busy {
    fn take(session: &str) -> Result<Busy, (&'static str, String)> {
        let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        if busy
            .get_or_insert_with(HashSet::new)
            .insert(session.to_string())
        {
            Ok(Busy(session.to_string()))
        } else {
            Err((
                "run_busy",
                "that session is being closed or restored already".into(),
            ))
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(busy) = busy.as_mut() {
            busy.remove(&self.0);
        }
    }
}

fn records_dir() -> PathBuf {
    crate::api::socket_path().with_file_name("work")
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// `deck.agent.run_close`: that session's tab (or its pane, when the tab
/// has more), never its space's other sessions; the worktree stays.
pub(super) fn close(params: &Value) -> Reply {
    let (_, session, run) = run_of(params)?;
    let stop = params.get("stop").and_then(Value::as_bool) == Some(true);
    let _busy = Busy::take(&session)?;
    let (pane, working, owner, model, mode) = {
        let reg = registry();
        let Some(pane) = live_pane(&reg, &session, &run.pane) else {
            if run.closed_ms.is_some() {
                return Ok(json!({ "state": "closed" }));
            }
            return Err((
                "run_unavailable",
                format!("\"{}\" is not here right now", run.title),
            ));
        };
        let below = reg
            .values()
            .filter(|a| !a.epoch.is_empty() && a.started_by.as_deref() == Some(pane.as_str()))
            .count();
        if below > 0 {
            return Err((
                "run_has_workers",
                format!(
                    "not closed: \"{}\" started {below} session(s) that are still open. Close them first.",
                    run.title
                ),
            ));
        }
        let a = &reg[&pane];
        (
            pane.clone(),
            a.tracker.status() != Status::Idle,
            a.started_by.clone(),
            a.tracker.model.clone(),
            a.tracker.permission_mode.clone(),
        )
    };
    if working && !stop {
        return Ok(json!({ "state": "working", "title": run.title }));
    }
    let failed = |e: String| ("close_failed", format!("\"{}\" not closed: {e}", run.title));
    let list = call("pane.list", json!({})).map_err(failed)?;
    let panes = list["panes"].as_array().cloned().unwrap_or_default();
    let info = panes
        .iter()
        .find(|p| p["pane_id"].as_str() == Some(pane.as_str()))
        .ok_or_else(|| failed("its pane is gone".into()))?;
    let alone = panes
        .iter()
        .filter(|p| p["tab_id"] == info["tab_id"])
        .count()
        == 1;
    let record = records_dir().join(task_file_name(&pane));
    store().reports.set_place(
        &session,
        json!({
            "workspace_id": info["workspace_id"], "model": model, "permission_mode": mode,
            "record": read_json(&record),
        }),
    );
    // Where it stood is known before it goes.
    flush();
    if working {
        let _ = super::operation("interrupt", &pane, &json!({}));
        std::thread::sleep(Duration::from_millis(300));
    } else if let Some(owner) = owner.as_deref() {
        // It was done: its owner need not wake up for that. One stopped in
        // the middle of its work is news for the owner.
        store().seen(owner, std::slice::from_ref(&pane), true);
    }
    let done = if alone {
        call("tab.close", json!({ "tab_id": info["tab_id"] }))
    } else {
        call("pane.close", json!({ "pane_id": pane }))
    };
    if let Err(e) = done {
        store().not_closing(&pane);
        return Err(failed(e));
    }
    let _ = std::fs::remove_file(record);
    store().reports.closed(&session, now_ms());
    flush();
    Ok(json!({ "state": "closed" }))
}

/// A tab in `cwd` for a session that comes back: in the space that shows
/// this folder, else the space it was in, else the folder's own space.
/// Says the new pane and whether its tab still needs its name.
pub(super) fn open_tab(
    cwd: &str,
    title: &str,
    place: &Value,
    env: &Value,
) -> Result<(String, bool), String> {
    let list = call("workspace.list", json!({}))?;
    let spaces = list["workspaces"].as_array().cloned().unwrap_or_default();
    let id = |w: &Value| w["workspace_id"].as_str().map(str::to_string);
    let space = spaces
        .iter()
        .find(|w| {
            w.pointer("/worktree/checkout_path")
                .and_then(Value::as_str)
                .is_some_and(|p| same_dir(p, cwd))
        })
        .or_else(|| {
            // (A linked worktree's own space only ever shows that worktree.)
            spaces.iter().find(|w| {
                w["workspace_id"] == place["workspace_id"]
                    && w.pointer("/worktree/is_linked_worktree") != Some(&json!(true))
            })
        })
        .and_then(id);
    let new_tab = |space: &str| {
        call(
            "tab.create",
            json!({ "workspace_id": space, "cwd": cwd, "label": title, "focus": false, "env": env }),
        )
    };
    let (opened, unnamed) = match space {
        Some(space) => (new_tab(&space)?, false),
        None => {
            let (opened, has_env) = call(
                "worktree.open",
                json!({ "cwd": cwd, "path": cwd, "focus": false }),
            )
            .map(|open| (open, env.as_object().is_none_or(|e| e.is_empty())))
            .or_else(|_| {
                call(
                    "workspace.create",
                    json!({ "cwd": cwd, "label": title, "focus": false, "env": env }),
                )
                .map(|made| (made, true))
            })?;
            // `worktree.open` answers with a space that was open already, and
            // with the pane someone works in there: never that pane.
            let at = opened.pointer("/workspace/workspace_id").cloned();
            let was_open = opened["already_open"] == json!(true)
                || spaces
                    .iter()
                    .any(|w| Some(&w["workspace_id"]) == at.as_ref());
            match at.as_ref().and_then(Value::as_str).filter(|_| was_open) {
                Some(space) => (new_tab(space)?, false),
                None if has_env => (opened, true),
                // (That call takes none: a tab that has it is there instead.)
                None => {
                    let space = at.as_ref().and_then(Value::as_str).unwrap_or_default();
                    let tab = new_tab(space)?;
                    let bare = opened.pointer("/root_pane/pane_id");
                    let _ = call("pane.close", json!({ "pane_id": bare }));
                    (tab, false)
                }
            }
        }
    };
    let pane = opened
        .pointer("/root_pane/pane_id")
        .and_then(Value::as_str)
        .ok_or("the server did not say which pane it opened")?;
    Ok((pane.to_string(), unnamed))
}

/// Names the tab of a pane, unless the tab holds other panes too.
pub(super) fn name_tab(pane: &str, title: &str) {
    let list = call("pane.list", json!({})).unwrap_or(Value::Null);
    let panes = list["panes"].as_array().cloned().unwrap_or_default();
    let Some(tab) = panes
        .iter()
        .find(|p| p["pane_id"].as_str() == Some(pane))
        .map(|p| p["tab_id"].clone())
    else {
        return;
    };
    if panes.iter().filter(|p| p["tab_id"] == tab).count() == 1 {
        let _ = call("tab.rename", json!({ "tab_id": tab, "label": title }));
    }
}

/// The files `deck-server work` keeps by pane id follow the session.
fn move_records(session: &str, old: &str, new: &str, place: &Value) {
    let dir = records_dir();
    if let Some(record) = place.get("record").filter(|r| r.is_object()) {
        let mut record = record.clone();
        record["pane_id"] = json!(new);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(task_file_name(new)), record.to_string());
    }
    for entry in std::fs::read_dir(dir.join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let Some(mut w) = read_json(&path) else {
            continue;
        };
        if w["pane_id"].as_str() == Some(old) && w["session_id"].as_str() == Some(session) {
            w["pane_id"] = json!(new);
            let _ = std::fs::write(&path, w.to_string());
        }
    }
}

/// `deck.agent.run_restore`: that conversation in a tab of its own again,
/// as a worker of `owner` (the chat its report stands in).
pub(super) fn restore(params: &Value) -> Reply {
    let (_, session, run) = run_of(params)?;
    let busy = Busy::take(&session)?;
    if let Some(pane) = live_pane(&registry(), &session, &run.pane) {
        return Ok(json!({ "pane_id": pane, "existing": true }));
    }
    if run.closed_ms.is_none() && !pane_gone(&run.pane) {
        return Err((
            "run_unavailable",
            format!("\"{}\" is still starting", run.title),
        ));
    }
    let failed = |e: String| {
        (
            "restore_failed",
            format!("\"{}\" not restored: {e}", run.title),
        )
    };
    let cwd = crate::api::transcript::cwd_of(&session)
        .ok_or_else(|| failed("its conversation is not on this machine any more".into()))?;
    if !Path::new(&cwd).is_dir() {
        return Err(failed(format!("its folder is gone: {cwd}")));
    }
    let (pane, unnamed) = open_tab(&cwd, &run.title, &run.place, &json!({})).map_err(failed)?;
    if unnamed && !run.title.is_empty() {
        name_tab(&pane, &run.title);
    }
    let owner = text(params, "owner")
        .filter(|o| *o != pane && registry().get(*o).is_some_and(|a| !a.epoch.is_empty()));
    if let Some(owner) = owner {
        let _ = super::adopt(&pane, &json!({ "owner": owner, "restored": true }));
        // It comes back with nothing to do for its owner.
        store().settle(&pane);
        flush();
    }
    move_records(&session, &run.pane, &pane, &run.place);
    let begun = Instant::now();
    let new = pane.clone();
    let sid = session.clone();
    let follow = move || {
        let _busy = busy;
        let up = wait_for(begun, RESTORE_LIMIT, || {
            super::operation("resume", &new, &json!({ "session_id": sid })).is_ok()
        }) && wait_for(begun, RESTORE_LIMIT, || {
            live_pane(&registry(), &sid, &new).is_some_and(|p| p == new)
        });
        if !up {
            tracing::warn!(session = %sid, pane = %new, "a restored session did not come up");
            let _ = call("pane.close", json!({ "pane_id": new }));
            return;
        }
        let mut set = serde_json::Map::new();
        for key in ["model", "permission_mode"] {
            if let Some(v) = run.place.get(key).filter(|v| v.is_string()) {
                set.insert(key.into(), v.clone());
            }
        }
        if !set.is_empty() {
            let _ = super::operation("set", &new, &Value::Object(set));
        }
    };
    // (Without a thread for it the answer waits until it is done.)
    if let Err((follow, _)) = spawn_named_with("deck-restore", follow, |follow| follow()) {
        follow();
    }
    let up = wait_for(begun, RESTORE_ANSWER, || {
        live_pane(&registry(), &session, &pane).is_some()
    });
    Ok(json!({ "pane_id": pane, "existing": false, "starting": !up }))
}

fn wait_for(begun: Instant, limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    while begun.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// `deck.agent.title`: `work start` names the task of a session it opened.
pub(super) fn title(pane: &str, params: &Value) -> Reply {
    let title = text(params, "title").ok_or(("invalid_params", "title is required".to_string()))?;
    kept(|reg| {
        let agent = reg.get(pane).filter(|a| !a.epoch.is_empty()).ok_or((
            "agent_not_found",
            format!("no headless agent in pane {pane}"),
        ))?;
        let session = agent
            .tracker
            .session_id
            .as_deref()
            .ok_or(("agent_not_found", "the session has no id yet".to_string()))?;
        let seen = Seen {
            session,
            pane,
            owner: agent.started_by.as_deref(),
        };
        store().run_open(&seen, Some(title));
        Ok(json!({ "pane_id": pane, "title": title }))
    })
}

/// `deck.agent.titles`: what the owner's open workers are called.
pub(super) fn titles(params: &Value) -> Reply {
    let owner = text(params, "owner").ok_or(("invalid_params", "owner is required".to_string()))?;
    let titles: Vec<Value> = store()
        .reports
        .open_titles(owner)
        .into_iter()
        .map(|(pane, title)| json!({ "pane_id": pane, "title": title }))
        .collect();
    Ok(json!({ "titles": titles }))
}

/// The user renamed a tab or pane: a worker's task is called that now.
pub(crate) fn renamed(pane: &str, title: &str) {
    store().reports.renamed(pane, title);
}

/// `claude` runs a conversation in a pane. A run that comes up in another
/// pane than before (restored from the archive) keeps its name there.
/// Called with the registry held.
pub(super) fn came_up(pane: &str, session: Option<&str>) {
    let Some(session) = session else {
        return;
    };
    let named = store().reports.came_up(session, pane, now_ms());
    if let Some(title) = named {
        let pane = pane.to_string();
        let named = spawn_named("deck-name-tab", move || name_tab(&pane, &title));
        if let Err(err) = named {
            tracing::warn!(%err, "a restored run's tab keeps its name");
        }
    }
}
