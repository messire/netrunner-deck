//! `deck-server work ...`: an agent's means to open other sessions on its
//! own server and work with them (ADR 0007). It speaks to the server of the
//! pane it runs in (`HERDR_SOCKET_PATH`), over the same API Deck uses; the
//! caller is the pane in `HERDR_PANE_ID`, or the bot whose run it is
//! (`DECK_CONSTRUCT_RUN`, ADR 0016: its sessions are the bot's). A worker is an ordinary chat tab:
//! the user sees, opens, answers and stops it like any other.
//!
//! * `work start --title T [--key K] [--worktree] [--cwd DIR] [--provider P]
//!   [--model M] TASK` (`-` = TASK from stdin): a new tab in the workspace of DIR
//!   (default: the caller's workspace and cwd), TASK as its first message;
//!   prints the new id. T names the task for the user (1-3 words; an agent
//!   must give it, ADR 0012). With `--key`, a live session the caller started
//!   under that key gets TASK as its next message instead, and its id is
//!   printed (one session per piece of work, ADR 0009; keys are per
//!   caller, ADR 0011). With `--worktree` the session works in a branch
//!   and git worktree of its own, made from the current commit by the
//!   server's `worktree.create`; a key that lives in the other mode is an
//!   error. The server is asked first (`deck.agent.admit`): past its depth
//!   or worker limit nothing is opened.
//! * `work task [ID]`: the task a session was started with, word for word
//!   (default: the caller's own), so it can be read again after the
//!   context was compacted. Kept in `work/<pane>.json` next to the server's
//!   socket.
//! * `work list [--all]`: the sessions the caller started (or all).
//! * `work wait ID... [--any] [--timeout S]`: until none is working (`--any`:
//!   until one of them is not); exit 0 idle, 2 timeout, 3 one waits for the
//!   user.
//! * `work heavy [--what NAME] -- CMD ARGS...`: CMD when one of the
//!   machine's heavy slots is free (`deck_constructs::heavy`); needs no server.
//! * `work result ID [--turn N]`: its last reply, or its N-th turn's.
//! * `work send ID TEXT`, `work stop ID`. A send to a session of another
//!   chat is labelled with the sender; the caller's own rounds with one of
//!   its workers are counted by the server (ADR 0011).
//! * `work close ID...`: stops each session and closes its tab, so finished
//!   workers do not hang around as idle tabs. Only the caller's own
//!   sessions (the ones it started); `--done` closes every one of them
//!   that is idle or exited, and leaves the working and the blocked ones.
//!   A worktree stays.
//! * `work clean ID|BRANCH... | --done`: removes the worktree and branch of
//!   closed sessions the caller started; never one with uncommitted
//!   changes or commits no other branch has, never a worktree `work` did
//!   not make.
//! * `work limits [--cycles N] [--depth N] [--workers N]`.
//! * `work meter`: this server's accounts and their use, AUTO-SWITCH, and
//!   the caller's context.
//!
//! `--json` prints one JSON object instead of text.

use std::io::Read;
use std::time::{Duration, Instant};

use deck_agent::provider::{catalog::List, CLAUDE};
use deck_agent::work::{
    heavy_args, isolation_conflict, limits_text, list_text, loop_problem, meter_text, parse,
    same_dir, session_with_key, state_of, task_file_name, task_record, task_text, title_of,
    title_problem, wait_code, wait_over, worktree_branch, Args,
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

/// Who the sessions opened here belong to: this pane, or the bot whose run
/// this is, with that run's token.
fn me() -> (Option<String>, Option<String>) {
    match (caller(), deck_constructs::runs::here()) {
        (Some(pane), _) => (Some(pane), None),
        (None, Some((bot, token))) => (Some(deck_agent::orchestra::bot_owner(&bot)), Some(token)),
        (None, None) => (None, None),
    }
}

/// The owner of a session of `deck.agent.list`, written like [`me`].
fn owner_of(g: &Value) -> Option<String> {
    let bot = g.pointer("/started_by_bot/bot").and_then(Value::as_str);
    bot.map(deck_agent::orchestra::bot_owner)
        .or_else(|| Some(g.get("started_by")?.as_str()?.to_string()))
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
        "started_ms": r["started_ms"], "worktree": r["worktree"] }),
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

/// The provider that was asked for, if it is another than Claude: whether it
/// can take a session with that model now.
fn other_provider(a: &Args) -> Result<Option<String>, String> {
    let Some(id) = a.provider.as_deref().filter(|p| *p != CLAUDE) else {
        return Ok(None);
    };
    if a.worktree {
        return Err("--worktree works with Claude only so far. Nothing was started.".into());
    }
    // (The first look at its program takes a moment.)
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        let list = call("deck.providers.list", json!({}))?;
        let list: List = serde_json::from_value(list).map_err(|e| e.to_string())?;
        let shown = list.providers.iter().find(|p| p.id == id);
        let shown = shown.ok_or_else(|| format!("no provider {id} is known here"))?;
        if shown.enabled && shown.at_ms.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        let alone = caller().is_some() || me().1.is_some();
        return match shown.refuses(a.model.as_deref(), &[], alone) {
            Some(why) => Err(format!("{why}. Nothing was started.")),
            None => Ok(Some(id.to_string())),
        };
    }
}

fn start(a: &Args) -> Result<Value, String> {
    let provider = other_provider(a)?;
    if provider.is_none() {
        let accounts = call("deck.accounts.list", json!({}))?;
        if accounts.get("signedIn").and_then(Value::as_bool) != Some(true) {
            return Err("this machine has no signed-in Claude subscription account".into());
        }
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
    let (me, run) = me();
    if let Some(why) = caller().and_then(|_| loop_problem(&task, a.looped)) {
        return Err(why);
    }
    drop_stale_records();
    // One session per piece of work: the live one of this key gets it.
    // Only among the caller's own sessions: two orchestrators may use the
    // same key for different work.
    if let Some(key) = &a.key {
        let mine: Vec<Value> = agents()?
            .into_iter()
            .filter(|g| owner_of(g) == me)
            .collect();
        if let Some(found) = session_with_key(&mine, key, key_of) {
            let id = found["pane_id"].as_str().unwrap_or_default().to_string();
            let isolated = record(&id).is_some_and(|r| r["worktree"].is_object());
            if let Some(conflict) = isolation_conflict(key, &id, isolated, a.worktree) {
                return Err(conflict);
            }
            let turns = turns_of(&id);
            call(
                "deck.agent.send",
                json!({ "pane_id": id, "text": task, "from": "agent", "sender": me }),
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
    // The user tells the tasks apart by name: the agent that splits the
    // work names each part, once. (The user's own shell may leave it out.)
    if let Some(me) = caller() {
        let open: Vec<String> = call("deck.agent.titles", json!({ "owner": me }))?["titles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["title"].as_str().map(str::to_string))
            .collect();
        if let Some(why) = title_problem(a.title.as_deref(), &open, a.same_title) {
            return Err(why);
        }
    }
    let title = a.title.clone().unwrap_or_else(|| title_of(&task));
    // Before anything is opened: the server's depth and worker limits.
    call("deck.agent.admit", json!({ "parent": me, "run": run }))?;
    let opened = if a.worktree {
        open_isolated(a, &me, run.as_deref(), &cwd, &title)
    } else {
        open_shared(a, &me, run.as_deref(), &cwd, &title).map(|created| (created, None))
    };
    let (created, worktree) = match opened {
        Ok(opened) => opened,
        Err(err) => {
            let _ = call(
                "deck.agent.admit",
                json!({ "parent": me, "run": run, "release": true }),
            );
            return Err(err);
        }
    };
    let id = created
        .pointer("/root_pane/pane_id")
        .and_then(Value::as_str)
        .ok_or("the server did not say which pane it opened")?
        .to_string();
    // The pane's host connects within a moment of the pane starting, and says
    // its session's id a moment later: title and records need it.
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let up = agents()?.iter().any(|g| {
            g.get("pane_id").and_then(Value::as_str) == Some(id.as_str())
                && g.get("connected").and_then(Value::as_bool) == Some(true)
                && g.get("session_id").and_then(Value::as_str).is_some()
        });
        if up {
            break;
        }
        if Instant::now() > until {
            let mut why = format!("session {id} opened, but its agent did not start within 60 s");
            if let Some(w) = &worktree {
                // Nothing ran in it: the worktree it would have used goes again.
                let gone = remove_worktree(w);
                why.push_str(match gone {
                    Ok(()) => "; its worktree was removed again",
                    Err(_) => "; its worktree is left: see `deck-server work clean`",
                });
            }
            return Err(why);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let mut kept = task_record(&task, a.key.as_deref(), me.as_deref(), now_ms());
    kept["pane_id"] = json!(id);
    kept["session_id"] = json!(session_of(&id));
    if let Some(w) = &worktree {
        kept["worktree"] = json!({ "path": w["path"], "branch": w["branch"], "base": w["base"] });
        let mut w = w.clone();
        w["pane_id"] = json!(id);
        w["session_id"] = kept["session_id"].clone();
        keep_worktree(&w)?;
    }
    keep_record(&id, &kept)?;
    call("deck.agent.title", json!({ "pane_id": id, "title": title }))?;
    if let Some(model) = &a.model {
        call("deck.agent.set", json!({ "pane_id": id, "model": model }))?;
        std::thread::sleep(Duration::from_millis(300));
    }
    let turns = turns_of(&id);
    call(
        "deck.agent.send",
        json!({ "pane_id": id, "text": task, "from": "agent", "sender": me, "initial": true }),
    )?;
    await_pickup(&id, turns);
    Ok(
        json!({ "id": id, "title": title, "cwd": created.pointer("/root_pane/cwd").cloned().unwrap_or(json!(cwd)),
        "key": a.key, "worktree": worktree.map(|w| json!({ "path": w["path"], "branch": w["branch"], "base": w["base"] })) }),
    )
}

fn git(dir: &str, args: &[&str]) -> Result<String, String> {
    let output = crate::noninteractive_process::command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if err.is_empty() {
        format!("git {} failed ({})", args.join(" "), output.status)
    } else {
        err
    })
}

/// `--worktree`: a branch and worktree of its own for the new session,
/// made from the commit DIR is at, by the server's `worktree.create` (the
/// same that Deck's worktrees use; it opens the worktree as a workspace of
/// the repository). Any failure says why, and nothing runs in the shared
/// folder instead.
fn open_isolated(
    a: &Args,
    me: &Option<String>,
    run: Option<&str>,
    cwd: &str,
    title: &str,
) -> Result<(Value, Option<Value>), String> {
    let nothing = "Nothing was started (a session asked for with --worktree never runs in the shared folder).";
    let repo = git(cwd, &["rev-parse", "--show-toplevel"])
        .map_err(|e| format!("--worktree needs a git repository at {cwd}: {e}. {nothing}"))?;
    let base = git(cwd, &["rev-parse", "HEAD"]).map_err(|e| {
        format!("--worktree needs a commit to start from in {repo}: {e}. {nothing}")
    })?;
    let branch = worktree_branch(me.as_deref(), a.key.as_deref(), now_ms(), |b| {
        git(
            &repo,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{b}"),
            ],
        )
        .is_ok()
    });
    let created = call(
        "worktree.create",
        json!({ "cwd": repo, "branch": branch, "base": base, "label": title, "focus": false }),
    )
    .map_err(|e| format!("the worktree for branch {branch} was not created: {e}. {nothing}"))?;
    let path = created
        .pointer("/worktree/path")
        .and_then(Value::as_str)
        .ok_or("the server did not say where the worktree is")?
        .to_string();
    let worktree = json!({
        "path": path, "branch": branch, "base": base, "repo": repo,
        "workspace_id": created.pointer("/workspace/workspace_id"),
        "owner": me, "key": a.key, "created_ms": now_ms(),
    });
    // The pane came from `worktree.create`, not from a start with the
    // owner in its environment: tell the server whose worker it is.
    if let (Some(me), Some(id)) = (
        me,
        created
            .pointer("/root_pane/pane_id")
            .and_then(Value::as_str),
    ) {
        if let Err(err) = call(
            "deck.agent.adopt",
            json!({ "pane_id": id, "owner": me, "run": run }),
        ) {
            let _ = remove_worktree(&worktree);
            return Err(format!("{err}. {nothing}"));
        }
    }
    if let Some(tab) = created.pointer("/tab/tab_id").and_then(Value::as_str) {
        let _ = call("tab.rename", json!({ "tab_id": tab, "label": title }));
    }
    Ok((created, Some(worktree)))
}

fn worktrees_dir() -> std::path::PathBuf {
    records_dir().join("worktrees")
}

/// What `work start --worktree` made, kept until `work clean` removes it:
/// the only worktrees `work` ever deletes.
fn keep_worktree(w: &Value) -> Result<(), String> {
    let dir = worktrees_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(task_file_name(w["branch"].as_str().unwrap_or("worktree")));
    std::fs::write(&path, w.to_string()).map_err(|e| format!("{}: {e}", path.display()))
}

fn kept_worktrees() -> Vec<(std::path::PathBuf, Value)> {
    std::fs::read_dir(worktrees_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            Some((path, v))
        })
        .collect()
}

/// Why this worktree must stay, if it must: work in it that exists nowhere
/// else.
fn worktree_holds_work(w: &Value) -> Option<String> {
    let path = w["path"].as_str().unwrap_or_default();
    let repo = w["repo"].as_str().unwrap_or_default();
    let branch = w["branch"].as_str().unwrap_or_default();
    if std::path::Path::new(path).exists() {
        match git(path, &["status", "--porcelain", "--untracked-files=all"]) {
            Ok(out) if out.is_empty() => {}
            Ok(out) => {
                return Some(format!(
                    "{} uncommitted change(s) in {path}",
                    out.lines().count()
                ))
            }
            Err(e) => return Some(format!("its state could not be read: {e}")),
        }
    }
    // What must not be lost: the branch, and what the worktree has checked
    // out (a worker may have committed on a detached HEAD or another branch
    // of its own making).
    let own = format!("refs/heads/{branch}");
    let mut tips: Vec<String> = Vec::new();
    if git(repo, &["show-ref", "--verify", "--quiet", &own]).is_ok() {
        tips.push(own.clone());
    }
    if std::path::Path::new(path).exists() {
        match git(path, &["rev-parse", "HEAD"]) {
            Ok(head) if !head.is_empty() => tips.push(head),
            Ok(_) => {}
            Err(e) => return Some(format!("its checked-out commit could not be read: {e}")),
        }
    }
    if tips.is_empty() {
        return None;
    }
    let refs = match git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    ) {
        Ok(refs) => refs,
        Err(e) => return Some(format!("its branches could not be read: {e}")),
    };
    let mut args = vec!["rev-list", "--count"];
    args.extend(tips.iter().map(String::as_str));
    args.push("--not");
    args.extend(refs.lines().filter(|r| *r != own));
    match git(repo, &args).map(|n| n.parse::<u64>()) {
        Ok(Ok(0)) => None,
        Ok(Ok(n)) => Some(format!(
            "{n} commit(s) exist only in this worktree (branch {branch} or its checked-out commit): merge or push them first"
        )),
        _ => Some(format!(
            "the commits of branch {branch} could not be counted"
        )),
    }
}

/// Removes a worktree `work` made and its branch. The caller checked that
/// nothing in it would be lost; git itself still refuses a dirty one.
fn remove_worktree(w: &Value) -> Result<(), String> {
    let path = w["path"].as_str().unwrap_or_default();
    let repo = w["repo"].as_str().unwrap_or_default();
    let branch = w["branch"].as_str().unwrap_or_default();
    if std::path::Path::new(path).exists() {
        // Open as a workspace: the server closes that with it.
        let open = call("workspace.list", json!({}))
            .ok()
            .and_then(|r| r.get("workspaces").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .into_iter()
            .find(|ws| {
                ws.pointer("/worktree/is_linked_worktree")
                    .and_then(Value::as_bool)
                    == Some(true)
                    && ws
                        .pointer("/worktree/checkout_path")
                        .and_then(Value::as_str)
                        .is_some_and(|p| same_dir(p, path))
            })
            .and_then(|ws| ws["workspace_id"].as_str().map(str::to_string));
        match open {
            Some(ws) => {
                call("worktree.remove", json!({ "workspace_id": ws }))?;
            }
            None => {
                let command = crate::worktree::build_worktree_remove_command(
                    std::path::Path::new(repo),
                    std::path::Path::new(path),
                    false,
                    false,
                );
                crate::worktree::run_worktree_command(&command)?;
            }
        }
    } else {
        let _ = git(repo, &["worktree", "prune"]);
    }
    let _ = git(repo, &["branch", "-D", branch]);
    Ok(())
}

/// `work clean ID|BRANCH... | --done`.
fn clean(a: &Args) -> Result<Value, String> {
    let (me, _) = me();
    let live = agents()?;
    let mut removed = Vec::new();
    let mut refused = serde_json::Map::new();
    let mut matched = std::collections::HashSet::new();
    for (file, w) in kept_worktrees() {
        let branch = w["branch"].as_str().unwrap_or_default().to_string();
        let pane = w["pane_id"].as_str().unwrap_or_default().to_string();
        let named = a.words.iter().find(|x| {
            **x == branch || **x == pane || w["path"].as_str().is_some_and(|p| same_dir(p, x))
        });
        if !a.done && named.is_none() {
            continue;
        }
        if let Some(named) = named {
            matched.insert(named.clone());
        }
        if me.is_some() && w["owner"].as_str() != me.as_deref() {
            if !a.done {
                refused.insert(branch, json!("not started by you"));
            }
            continue;
        }
        // Still the session it was made for, and open?
        let open = find(&live, &pane).is_some_and(|g| {
            let same = match (g["session_id"].as_str(), w["session_id"].as_str()) {
                (Some(now), Some(kept)) => now == kept,
                _ => true,
            };
            same && g.get("connected").and_then(Value::as_bool) == Some(true)
        });
        if open {
            if !a.done {
                refused.insert(
                    branch,
                    json!(format!("session {pane} is still open: close it first")),
                );
            }
            continue;
        }
        if let Some(why) = worktree_holds_work(&w) {
            refused.insert(branch, json!(why));
            continue;
        }
        match remove_worktree(&w) {
            Ok(()) => {
                let _ = std::fs::remove_file(&file);
                removed.push(branch);
            }
            Err(e) => {
                refused.insert(branch, json!(e));
            }
        }
    }
    for word in &a.words {
        if !matched.contains(word) {
            refused.insert(
                word.clone(),
                json!("no worktree made by `deck-server work start --worktree` under that id, branch or path"),
            );
        }
    }
    Ok(json!({ "removed": removed, "refused": refused }))
}

/// A tab in the workspace of DIR (default: the caller's), in the shared
/// folder.
fn open_shared(
    a: &Args,
    me: &Option<String>,
    run: Option<&str>,
    cwd: &str,
    title: &str,
) -> Result<Value, String> {
    let cwd = cwd.to_string();
    let title = title.to_string();
    let mut env = serde_json::Map::new();
    // A pane says so itself when it is up; for a bot the token has to (below).
    if let (Some(me), None) = (me, run) {
        env.insert(crate::agent_host::STARTED_BY_ENV.into(), json!(me));
    }
    if let Some(provider) = a.provider.as_deref().filter(|p| *p != CLAUDE) {
        env.insert(crate::agent_host::PROVIDER_ENV.into(), json!(provider));
    }
    // The workspace: the caller's (no --cwd), else one showing DIR.
    let list = panes();
    let pane_ws = |pred: &dyn Fn(&Value) -> bool| {
        list.iter()
            .find(|p| pred(p))
            .and_then(|p| p.get("workspace_id").and_then(Value::as_str))
            .map(str::to_string)
    };
    let workspace = match (&a.cwd, me) {
        (None, Some(me)) if run.is_none() => {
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
    let pane = created
        .pointer("/root_pane/pane_id")
        .and_then(Value::as_str);
    if let (Some(run), Some(id)) = (run, pane) {
        // Nobody's session must not stay behind.
        if let Err(err) = call("deck.agent.adopt", json!({ "pane_id": id, "run": run })) {
            let _ = call("pane.close", json!({ "pane_id": id }));
            return Err(format!("{err}. Nothing was started."));
        }
    }
    Ok(created)
}

fn list(a: &Args) -> Result<Value, String> {
    let (me, _) = me();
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
        .filter(|g| a.all || owner_of(g) == me)
        .map(|g| {
            let id = g.get("pane_id").and_then(Value::as_str).unwrap_or("");
            json!({
                "id": id,
                "title": label(id),
                "state": state_of(g),
                "last_activity_ms": g.get("last_activity_ms"),
                "started_by": owner_of(g),
                "key": key_of(id),
            })
        })
        .collect();
    Ok(json!({ "sessions": sessions }))
}

/// `work close ID...` / `work close --done`.
fn close(a: &Args) -> Result<Value, String> {
    let (me, _) = me();
    let list = agents()?;
    let mine = |g: &Value| match &me {
        Some(_) => owner_of(g) == me,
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
        // Its owner closes it: no "was closed" signal comes back for that.
        if let Some(me) = &me {
            let _ = call(
                "deck.agent.seen",
                json!({ "owner": me, "workers": [id], "closing": true }),
            );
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
        let only: Vec<&str> = states.iter().map(|(_, s)| *s).collect();
        let over = wait_over(&only, a.any);
        let timed_out = !over && until.is_some_and(|u| Instant::now() >= u);
        if over || timed_out {
            // What the caller sees here needs no signal from the server.
            if let Some(me) = caller() {
                let stopped: Vec<&String> = states
                    .iter()
                    .filter(|(_, s)| *s != "working")
                    .map(|(id, _)| id)
                    .collect();
                let _ = call(
                    "deck.agent.seen",
                    json!({ "owner": me, "workers": stopped }),
                );
            }
            let code = wait_code(&only, timed_out);
            let map: serde_json::Map<String, Value> =
                states.into_iter().map(|(id, s)| (id, json!(s))).collect();
            return Ok((json!({ "states": map, "timed_out": timed_out }), code));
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

/// `work heavy`: the command as if it had been called itself, in its turn.
fn heavy(args: &[String]) -> Result<i32, String> {
    use deck_constructs::{heavy, settings::Settings};
    let (what, cmd) = heavy_args(args)?;
    let what = what.unwrap_or_else(|| cmd[0].clone());
    let slots = || {
        let set = Settings::load(Some(&crate::api::construct::settings_file()));
        heavy::slots(set.ok().and_then(|s| s.heavy))
    };
    // Inside another one it has that one's slot.
    let _slot = match std::env::var_os(heavy::INSIDE_ENV) {
        Some(_) => None,
        None => {
            // One for all the servers of this user on this machine.
            let dir = crate::config::state_dir().join("heavy");
            let slot = heavy::wait(&dir, &what, slots, |line| eprintln!("{line}"));
            Some(slot.map_err(|e| format!("{}: {e}", dir.display()))?)
        }
    };
    let start = |program: &str| {
        crate::noninteractive_process::command(program)
            .args(&cmd[1..])
            .env(heavy::INSIDE_ENV, "1")
            .status()
    };
    let mut ended = start(&cmd[0]);
    if cfg!(windows) {
        // `npm` and its like are scripts there, which only a shell finds by that name.
        for ext in [".cmd", ".bat"] {
            if matches!(&ended, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                ended = start(&format!("{}{ext}", cmd[0]));
            }
        }
    }
    let ended = match ended {
        Ok(s) => s,
        Err(e) => {
            eprintln!("deck-server work heavy: {}: {e}", cmd[0]);
            // As a shell has it.
            let missing = e.kind() == std::io::ErrorKind::NotFound;
            return Ok(if missing { 127 } else { 126 });
        }
    };
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&ended) {
        return Ok(128 + signal);
    }
    Ok(ended.code().unwrap_or(1))
}

/// `deck-server work ...`; returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("heavy") {
        return heavy(&args[1..]).unwrap_or_else(|err| {
            eprintln!("deck-server work heavy: {err}");
            2
        });
    }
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
                if let Some(w) = v.get("worktree").filter(|w| w.is_object()) {
                    text.push_str(&format!(
                        "  (worktree {}  branch {})",
                        w["path"].as_str().unwrap_or(""),
                        w["branch"].as_str().unwrap_or("")
                    ));
                }
                (v, text, 0)
            }
            "task" => {
                let v = task(&a)?;
                let text = task_text(&v);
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
                let v = call(
                    "deck.agent.result",
                    json!({ "pane_id": id(), "turn": a.turn, "caller": caller() }),
                )?;
                let (text, code) = match v["text"].as_str() {
                    Some(t) => (t.to_string(), 0),
                    None if a.turn.is_some() => {
                        ("(that turn ended without a reply)".to_string(), 1)
                    }
                    None => ("(no finished turn yet)".to_string(), 1),
                };
                (v, text, code)
            }
            "send" => {
                let text = a.words[1..].join(" ");
                if let Some(why) = caller().and_then(|_| loop_problem(&text, a.looped)) {
                    return Err(why);
                }
                let turns = turns_of(&id());
                let v = call(
                    "deck.agent.send",
                    json!({ "pane_id": id(), "text": text, "from": "agent", "sender": me().0 }),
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
            "clean" => {
                let v = clean(&a)?;
                let mut lines: Vec<String> = v["removed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|b| format!("{b}  removed"))
                    .collect();
                let refused = v["refused"].as_object().cloned().unwrap_or_default();
                for (b, why) in &refused {
                    lines.push(format!("{b}  kept: {}", why.as_str().unwrap_or("")));
                }
                if lines.is_empty() {
                    lines.push("nothing to clean".into());
                }
                let code = if refused.is_empty() { 0 } else { 1 };
                (v, lines.join("\n"), code)
            }
            "limits" => {
                let mut set = serde_json::Map::new();
                for (key, n) in [
                    ("cycles", a.cycles),
                    ("depth", a.depth),
                    ("workers", a.workers),
                ] {
                    if let Some(n) = n {
                        set.insert(key.into(), json!(n));
                    }
                }
                let v = call("deck.agent.limits", Value::Object(set))?;
                let text = limits_text(&v);
                (v, text, 0)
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
