//! `deck-server work ...`: an agent's means to open other sessions on its
//! own server and work with them (ADR 0007). It speaks to the server of the
//! pane it runs in (`HERDR_SOCKET_PATH`), over the same API Deck uses; the
//! caller is the pane in `HERDR_PANE_ID`. A worker is an ordinary chat tab:
//! the user sees, opens, answers and stops it like any other.
//!
//! * `work start [--key K] [--cwd DIR] [--title T] [--model M] TASK` (`-` =
//!   TASK from stdin): a new tab in the workspace of DIR (default: the
//!   caller's workspace and cwd), TASK as its first message; prints the new
//!   id. With `--key`, a live session started under that key gets TASK as
//!   its next message instead, and its id is printed (one session per
//!   piece of work, ADR 0009).
//! * `work task [ID]`: the task a session was started with, word for word
//!   (default: the caller's own), so it can be read again after the
//!   context was compacted. Kept in `work/<pane>.json` next to the server's
//!   socket.
//! * `work list [--all]`: the sessions the caller started (or all).
//! * `work wait ID... [--timeout S]`: until none is working; exit 0 idle,
//!   2 timeout, 3 one waits for the user.
//! * `work result ID`: its last reply.
//! * `work send ID TEXT`, `work stop ID`.
//! * `work close ID...`: stops each session and closes its tab, so finished
//!   workers do not hang around as idle tabs. Only the caller's own
//!   sessions (the ones it started); `--done` closes every one of them
//!   that is idle or exited, and leaves the working and the blocked ones.
//! * `work meter`: this server's accounts and their use, AUTO-SWITCH, and
//!   the caller's context.
//!
//! `--json` prints one JSON object instead of text.

use std::io::Read;
use std::time::{Duration, Instant};

use deck_agent::work::{
    list_text, meter_text, parse, same_dir, session_with_key, state_of, task_file_name,
    task_record, title_of, wait_code, Args,
};
use serde_json::{json, Value};

fn call(method: &str, params: Value) -> Result<Value, String> {
    let line = json!({ "id": "deck-work", "method": method, "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or_else(|| {
        format!(
            "this server is not reachable at {}",
            crate::api::socket_path().display()
        )
    })?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
    if let Some(err) = reply.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("refused");
        return Err(format!("{method}: {message}"));
    }
    Ok(reply.get("result").cloned().unwrap_or(Value::Null))
}

fn caller() -> Option<String> {
    std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR)
        .ok()
        .filter(|s| !s.is_empty())
}

fn now_ms() -> u64 {
    deck_accounts::now_ms()
}

/// Next to this server's socket: pane ids repeat between the servers of
/// one machine.
fn records_dir() -> std::path::PathBuf {
    crate::api::socket_path().with_file_name("work")
}

/// The server says there is no such pane (any other failure is not a no).
/// Asked by id, so a pane moved to another workspace is still found.
fn pane_gone(id: &str) -> bool {
    call("pane.get", json!({ "pane_id": id })).is_err_and(|e| e.contains("not found"))
}

/// Deletes the records of closed panes.
fn drop_stale_records() {
    for entry in std::fs::read_dir(records_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let gone = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|r| r["pane_id"].as_str().map(pane_gone));
        if gone == Some(true) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// What `work start` kept about the session in pane `id`, if that pane
/// still runs the same conversation (a pane id can come back later for
/// another session).
fn record(id: &str) -> Option<Value> {
    let text = std::fs::read_to_string(records_dir().join(task_file_name(id))).ok()?;
    let r: Value = serde_json::from_str(&text).ok()?;
    let kept = r.get("session_id").and_then(Value::as_str);
    let now = session_of(id);
    match (kept, now.as_deref()) {
        (Some(kept), Some(now)) if kept != now => None,
        _ => Some(r),
    }
}

/// The conversation the pane's agent runs now.
fn session_of(id: &str) -> Option<String> {
    agents()
        .ok()?
        .iter()
        .find(|a| a.get("pane_id").and_then(Value::as_str) == Some(id))?
        .get("session_id")?
        .as_str()
        .map(str::to_string)
}

fn key_of(id: &str) -> Option<String> {
    record(id)?.get("key")?.as_str().map(str::to_string)
}

fn keep_record(id: &str, v: &Value) -> Result<(), String> {
    let dir = records_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(task_file_name(id));
    std::fs::write(&path, v.to_string()).map_err(|e| format!("{}: {e}", path.display()))
}

/// `work task [ID]`: the task as given to `work start`.
fn task(a: &Args) -> Result<Value, String> {
    let id = match a.words.first() {
        Some(id) => id.clone(),
        None => {
            caller().ok_or("not run in a Deck session (HERDR_PANE_ID is not set): give an ID")?
        }
    };
    let r = record(&id).ok_or_else(|| {
        format!("no task kept for {id}: it was not opened by `deck-server work start`")
    })?;
    Ok(
        json!({ "id": id, "task": r["task"], "key": r["key"], "started_by": r["started_by"],
        "started_ms": r["started_ms"] }),
    )
}

fn agents() -> Result<Vec<Value>, String> {
    Ok(call("deck.agent.list", json!({}))?
        .get("agents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn find<'a>(list: &'a [Value], id: &str) -> Option<&'a Value> {
    list.iter()
        .find(|a| a.get("pane_id").and_then(Value::as_str) == Some(id))
}

fn panes() -> Vec<Value> {
    call("pane.list", json!({}))
        .ok()
        .and_then(|r| r.get("panes").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn absolute(dir: &str) -> String {
    let path = std::path::Path::new(dir);
    if path.is_absolute() {
        return dir.to_string();
    }
    std::env::current_dir()
        .map(|c| c.join(path).to_string_lossy().into_owned())
        .unwrap_or_else(|_| dir.to_string())
}

/// Turns the session finished so far.
fn turns_of(id: &str) -> u64 {
    agents()
        .ok()
        .and_then(|l| find(&l, id).and_then(|a| a.pointer("/meter/turns")?.as_u64()))
        .unwrap_or(0)
}

/// Waits until the session took a message (it works on it, or already
/// finished one more turn than `turns`), so a `wait` right after does not
/// see the old idle state.
fn await_pickup(id: &str, turns: u64) {
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if let Ok(list) = agents() {
            if let Some(a) = find(&list, id) {
                let done = a
                    .pointer("/meter/turns")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if done > turns || state_of(a) != "idle" {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn start(a: &Args) -> Result<Value, String> {
    let accounts = call("deck.accounts.list", json!({}))?;
    if accounts.get("signedIn").and_then(Value::as_bool) != Some(true) {
        return Err("this machine has no signed-in Claude subscription account".into());
    }
    let mut task = a.words.join(" ");
    if task == "-" {
        task.clear();
        std::io::stdin()
            .read_to_string(&mut task)
            .map_err(|e| format!("stdin: {e}"))?;
    }
    if task.trim().is_empty() {
        return Err("the task is empty".into());
    }
    let me = caller();
    drop_stale_records();
    // One session per piece of work: the live one of this key gets it.
    if let Some(key) = &a.key {
        let list = agents()?;
        if let Some(found) = session_with_key(&list, key, key_of) {
            let id = found["pane_id"].as_str().unwrap_or_default().to_string();
            let turns = turns_of(&id);
            call(
                "deck.agent.send",
                json!({ "pane_id": id, "text": task, "from": "agent" }),
            )?;
            await_pickup(&id, turns);
            return Ok(json!({ "id": id, "key": key, "existing": true }));
        }
    }
    let cwd = absolute(&match &a.cwd {
        Some(dir) => dir.clone(),
        None => std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .map_err(|e| format!("no current folder: {e}"))?,
    });
    let title = a.title.clone().unwrap_or_else(|| title_of(&task));
    let mut env = serde_json::Map::new();
    if let Some(me) = &me {
        env.insert(crate::agent_host::STARTED_BY_ENV.into(), json!(me));
    }
    // The workspace: the caller's (no --cwd), else one showing DIR.
    let list = panes();
    let pane_ws = |pred: &dyn Fn(&Value) -> bool| {
        list.iter()
            .find(|p| pred(p))
            .and_then(|p| p.get("workspace_id").and_then(Value::as_str))
            .map(str::to_string)
    };
    let workspace = match (&a.cwd, &me) {
        (None, Some(me)) => {
            pane_ws(&|p| p.get("pane_id").and_then(Value::as_str) == Some(me.as_str()))
        }
        _ => pane_ws(&|p| {
            p.get("cwd")
                .and_then(Value::as_str)
                .is_some_and(|c| same_dir(c, &cwd))
        }),
    };
    let created = match workspace {
        Some(ws) => call(
            "tab.create",
            json!({ "workspace_id": ws, "cwd": cwd, "label": title, "focus": false, "env": env }),
        )?,
        None => {
            let label = std::path::Path::new(&cwd)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| cwd.clone());
            let r = call(
                "workspace.create",
                json!({ "cwd": cwd, "label": label, "focus": false, "env": env }),
            )?;
            if let Some(tab) = r.pointer("/tab/tab_id").and_then(Value::as_str) {
                let _ = call("tab.rename", json!({ "tab_id": tab, "label": title }));
            }
            r
        }
    };
    let id = created
        .pointer("/root_pane/pane_id")
        .and_then(Value::as_str)
        .ok_or("the server did not say which pane it opened")?
        .to_string();
    // The pane's host connects within a moment of the pane starting.
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let up = agents()?.iter().any(|g| {
            g.get("pane_id").and_then(Value::as_str) == Some(id.as_str())
                && g.get("connected").and_then(Value::as_bool) == Some(true)
        });
        if up {
            break;
        }
        if Instant::now() > until {
            return Err(format!(
                "session {id} opened, but its agent did not start within 60 s"
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let mut kept = task_record(&task, a.key.as_deref(), me.as_deref(), now_ms());
    kept["pane_id"] = json!(id);
    kept["session_id"] = json!(session_of(&id));
    keep_record(&id, &kept)?;
    if let Some(model) = &a.model {
        call("deck.agent.set", json!({ "pane_id": id, "model": model }))?;
        std::thread::sleep(Duration::from_millis(300));
    }
    let turns = turns_of(&id);
    call(
        "deck.agent.send",
        json!({ "pane_id": id, "text": task, "from": "agent" }),
    )?;
    await_pickup(&id, turns);
    Ok(json!({ "id": id, "title": title, "cwd": cwd, "key": a.key }))
}

fn list(a: &Args) -> Result<Value, String> {
    let me = caller();
    if !a.all && me.is_none() {
        return Err("not run in a Deck session (HERDR_PANE_ID is not set): use --all".into());
    }
    let labels = panes();
    let tabs = call("tab.list", json!({}))
        .ok()
        .and_then(|r| r.get("tabs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    // The pane's own label, else its tab's (what `work start` named).
    let label = |id: &str| {
        let pane = labels
            .iter()
            .find(|p| p.get("pane_id").and_then(Value::as_str) == Some(id));
        let own = pane.and_then(|p| p.get("label").and_then(Value::as_str));
        let tab = pane
            .and_then(|p| p.get("tab_id").and_then(Value::as_str))
            .and_then(|t| {
                tabs.iter()
                    .find(|x| x.get("tab_id").and_then(Value::as_str) == Some(t))
            })
            .and_then(|t| t.get("label").and_then(Value::as_str));
        own.or(tab).unwrap_or("").to_string()
    };
    let sessions: Vec<Value> = agents()?
        .iter()
        .filter(|g| a.all || g.get("started_by").and_then(Value::as_str) == me.as_deref())
        .map(|g| {
            let id = g.get("pane_id").and_then(Value::as_str).unwrap_or("");
            json!({
                "id": id,
                "title": label(id),
                "state": state_of(g),
                "last_activity_ms": g.get("last_activity_ms"),
                "started_by": g.get("started_by"),
                "key": key_of(id),
            })
        })
        .collect();
    Ok(json!({ "sessions": sessions }))
}

/// `work close ID...` / `work close --done`.
fn close(a: &Args) -> Result<Value, String> {
    let me = caller();
    let list = agents()?;
    let mine = |g: &Value| match &me {
        Some(me) => g.get("started_by").and_then(Value::as_str) == Some(me.as_str()),
        // Run outside a session (the user's own shell): any session.
        None => true,
    };
    let ids: Vec<String> = if a.done {
        list.iter()
            .filter(|g| mine(g) && matches!(state_of(g), "idle" | "exited"))
            .filter_map(|g| g.get("pane_id").and_then(Value::as_str).map(str::to_string))
            .collect()
    } else {
        a.words.clone()
    };
    let panes = panes();
    let mut closed = Vec::new();
    let mut refused = serde_json::Map::new();
    for id in ids {
        if me.as_deref() == Some(id.as_str()) {
            refused.insert(id, json!("that is your own session"));
            continue;
        }
        match find(&list, &id) {
            Some(g) if !mine(g) => {
                refused.insert(id, json!("not started by you"));
                continue;
            }
            Some(g) if state_of(g) == "working" => {
                let _ = call("deck.agent.interrupt", json!({ "pane_id": id }));
                std::thread::sleep(Duration::from_millis(300));
            }
            Some(_) => {}
            None => {
                refused.insert(id, json!("no such session"));
                continue;
            }
        }
        let tab = panes
            .iter()
            .find(|p| p.get("pane_id").and_then(Value::as_str) == Some(id.as_str()))
            .and_then(|p| p.get("tab_id").and_then(Value::as_str));
        let done = match tab {
            Some(tab) => call("tab.close", json!({ "tab_id": tab }))
                .or_else(|_| call("pane.close", json!({ "pane_id": id }))),
            None => call("pane.close", json!({ "pane_id": id })),
        };
        match done {
            Ok(_) => {
                let _ = std::fs::remove_file(records_dir().join(task_file_name(&id)));
                closed.push(id);
            }
            Err(e) => {
                refused.insert(id, json!(e));
            }
        }
    }
    Ok(json!({ "closed": closed, "refused": refused }))
}

fn wait(a: &Args) -> Result<(Value, i32), String> {
    let until = a.timeout.map(|s| Instant::now() + Duration::from_secs(s));
    loop {
        let list = agents()?;
        let mut states = Vec::new();
        for id in &a.words {
            let g = find(&list, id).ok_or_else(|| format!("no session {id}"))?;
            states.push((id.clone(), state_of(g)));
        }
        let working = states.iter().any(|(_, s)| *s == "working");
        let timed_out = until.is_some_and(|u| Instant::now() >= u);
        if !working || timed_out {
            let only: Vec<&str> = states.iter().map(|(_, s)| *s).collect();
            let code = wait_code(&only, working && timed_out);
            let map: serde_json::Map<String, Value> =
                states.into_iter().map(|(id, s)| (id, json!(s))).collect();
            return Ok((
                json!({ "states": map, "timed_out": working && timed_out }),
                code,
            ));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn meter() -> Result<Value, String> {
    let accounts = call("deck.accounts.list", json!({}))?;
    let auto = call("deck.accounts.autoswitch.get", json!({})).unwrap_or(Value::Null);
    let excluded: Vec<String> = auto["excluded"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let list: Vec<Value> = accounts["accounts"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|a| {
            let email = a["email"].as_str().unwrap_or("").to_string();
            let u = match &a["usage"] {
                Value::Null => a["lastGoodUsage"].clone(),
                u => u.clone(),
            };
            json!({
                "number": a["number"],
                "email": email,
                "active": a["active"],
                "status": a["usageStatus"],
                "five_hour": u.get("fiveHour"),
                "seven_day": u.get("sevenDay"),
                "auto_switch": !excluded.contains(&email.to_lowercase()),
            })
        })
        .collect();
    let context = caller().and_then(|me| {
        agents()
            .ok()?
            .into_iter()
            .find(|g| g.get("pane_id").and_then(Value::as_str) == Some(me.as_str()))
            .map(|g| g["meter"].clone())
    });
    Ok(json!({
        "auto_switch": auto["enabled"].as_bool().unwrap_or(true),
        "accounts": list,
        "switched": accounts.get("switched"),
        "context": context,
    }))
}

/// `deck-server work ...`; returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    let id = || a.words[0].clone();
    let result: Result<(Value, String, i32), String> = (|| {
        Ok(match a.command.as_str() {
            "start" => {
                let v = start(&a)?;
                let mut text = v["id"].as_str().unwrap_or("").to_string();
                if v["existing"].as_bool() == Some(true) {
                    text.push_str("  (already working on this key: the task was sent to it)");
                }
                (v, text, 0)
            }
            "task" => {
                let v = task(&a)?;
                let text = v["task"].as_str().unwrap_or("").to_string();
                (v, text, 0)
            }
            "list" => {
                let v = list(&a)?;
                let text = list_text(&v, now_ms());
                (v, text, 0)
            }
            "wait" => {
                let (v, code) = wait(&a)?;
                let text = v["states"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(id, s)| format!("{id}  {}", s.as_str().unwrap_or("")))
                    .collect::<Vec<_>>()
                    .join("\n");
                (v, text, code)
            }
            "result" => {
                let v = call("deck.agent.result", json!({ "pane_id": id() }))?;
                let (text, code) = match v["text"].as_str() {
                    Some(t) => (t.to_string(), 0),
                    None => ("(no finished turn yet)".to_string(), 1),
                };
                (v, text, code)
            }
            "send" => {
                let text = a.words[1..].join(" ");
                let turns = turns_of(&id());
                let v = call(
                    "deck.agent.send",
                    json!({ "pane_id": id(), "text": text, "from": "agent" }),
                )?;
                await_pickup(&id(), turns);
                (v, "sent".into(), 0)
            }
            "stop" => {
                let v = call("deck.agent.interrupt", json!({ "pane_id": id() }))?;
                (v, "interrupted".into(), 0)
            }
            "close" => {
                let v = close(&a)?;
                let mut lines: Vec<String> = v["closed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|id| format!("{id}  closed"))
                    .collect();
                let refused = v["refused"].as_object().cloned().unwrap_or_default();
                for (id, why) in &refused {
                    lines.push(format!("{id}  not closed: {}", why.as_str().unwrap_or("")));
                }
                if lines.is_empty() {
                    lines.push("nothing to close".into());
                }
                let code = if refused.is_empty() { 0 } else { 1 };
                (v, lines.join("\n"), code)
            }
            "meter" => {
                let v = meter()?;
                let text = meter_text(&v);
                (v, text, 0)
            }
            _ => unreachable!("parse checks the command"),
        })
    })();
    match result {
        Ok((v, text, code)) => {
            if a.json {
                println!("{v}");
            } else {
                println!("{text}");
            }
            code
        }
        Err(err) => {
            eprintln!("deck-server work {}: {err}", a.command);
            1
        }
    }
}
