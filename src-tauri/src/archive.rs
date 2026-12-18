//! Session archive ("cold storage") on Deck's side. Each server's machine
//! scans its own disk (`deck_accounts::archive`, asked as `deck.archive.*`
//! through that machine's bridge): every Claude session there that is not
//! open on the server right now. Deck adds what only it knows:
//!
//! * `<app_data>/archive.json`: descriptions written by the shadow
//!   `claude -p` (here, from an excerpt the machine sends), restore status,
//!   tombstones for deleted sessions, and the workspaces Deck closed itself
//!   (each tagged with its server);
//! * which sessions are open right now (the server's `pane.list`).
//!
//! Entries are keyed by their Claude session ids (sorted, joined with `+`)
//! and carry the server they belong to.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::runtime::{self, Runtime, SharedRuntime};

pub use deck_accounts::archive::{
    looks_like_session_id, now_ms, str_at, take_chars, workspaces_in, Entry, ScanInput,
    WorkspaceRecord,
};

pub const EVENT: &str = "deck://archive";
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(150);
const SUMMARY_MODEL: &str = "haiku";
const SUMMARY_PROMPT: &str = "Ниже — фрагменты транскрипта сессии Claude Code (сначала первое сообщение пользователя, затем последние реплики). \
Опиши по-русски в 1–2 предложениях (до 220 символов), что делалось в этой сессии и чем она закончилась. \
Без вступлений, без markdown, без кавычек — только сам текст описания.";
/// Shell start-up (profile, Herdr banner) before the resume command is typed.
const RESUME_SETTLE: Duration = Duration::from_millis(1800);
/// Descriptions are written automatically only for recent sessions, a few per scan.
const AUTO_SUMMARY_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 3600);
const AUTO_SUMMARY_PER_SCAN: usize = 4;
/// … and at most this many per app run; WRITE in the table is unbounded.
const AUTO_SUMMARY_PER_RUN: usize = 30;

// ---- Deck's own file ---------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Record {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub summary_state: Option<String>,
    #[serde(default)]
    pub summary_error: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub restored_at_ms: Option<u64>,
    #[serde(default)]
    pub restored_workspace_id: Option<String>,
    #[serde(default)]
    pub archived_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    #[serde(default)]
    pub records: BTreeMap<String, Record>,
    /// Session ids the user deleted: never listed again even if a Herdr snapshot still names them.
    #[serde(default)]
    pub deleted: BTreeSet<String>,
    /// Workspaces Deck itself closed, so a short-lived space missing from every Herdr snapshot is still known.
    #[serde(default)]
    pub closed: Vec<WorkspaceRecord>,
    /// The last name each session had while open, by session id. The server's
    /// snapshots are minutes apart and miss a tab closed soon after its rename.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// User-made repository groups for the ARCHIVE tree (repos not listed are in the main group).
    #[serde(default)]
    pub groups: Vec<RepoGroup>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RepoGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub repos: Vec<String>,
    #[serde(default)]
    pub hidden: bool,
}

pub struct Store {
    path: PathBuf,
    saved: Mutex<Saved>,
    /// Description queue: ids waiting for the single worker thread.
    queue: Mutex<SummaryQueue>,
}

#[derive(Default)]
struct SummaryQueue {
    waiting: std::collections::VecDeque<(String, String)>,
    queued: HashSet<String>,
    worker_running: bool,
    auto_started: usize,
}

impl Store {
    pub fn open(dir: &Path) -> Store {
        let path = dir.join("archive.json");
        let mut saved = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
            .unwrap_or_default();
        // A `pending` left over from a previous run is not being written by
        // anyone; a failure caused by the machine (memory, process spawn) rather
        // than by the transcript is worth another try.
        for r in saved.records.values_mut() {
            let reset = match r.summary_state.as_deref() {
                Some("pending") => true,
                Some("failed") => r
                    .summary_error
                    .as_deref()
                    .map(environmental_failure)
                    .unwrap_or(false),
                _ => false,
            };
            if reset {
                r.summary_state = None;
                r.summary_error = None;
            }
        }
        Store {
            path,
            saved: Mutex::new(saved),
            queue: Mutex::new(SummaryQueue::default()),
        }
    }

    pub fn snapshot(&self) -> Saved {
        self.saved.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn update<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
        let mut guard = self
            .saved
            .lock()
            .map_err(|_| "archive store poisoned".to_string())?;
        let out = f(&mut guard);
        save(&self.path, &guard)?;
        Ok(out)
    }

    /// Remember the names of the sessions open right now (`tabs` and `panes` of the server's tree).
    pub fn learn_names(&self, tabs: &[Value], panes: &[Value]) {
        let known = self.snapshot().names;
        let fresh: Vec<(String, String)> = session_names(tabs, panes)
            .into_iter()
            .filter(|(id, name)| known.get(id) != Some(name))
            .collect();
        if fresh.is_empty() {
            return;
        }
        if let Err(e) = self.update(|s| s.names.extend(fresh)) {
            tracing::warn!(%e, "session names not saved");
        }
    }

    fn record(&self, id: &str, f: impl FnOnce(&mut Record)) -> Result<(), String> {
        self.update(|s| f(s.records.entry(id.to_string()).or_default()))
    }
}

fn save(path: &Path, saved: &Saved) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(saved).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("replace {}: {e}", path.display()))
}

/// Errors that say nothing about the session: out of memory, paging file,
/// process spawn limits, a crashed `claude.exe`.
pub fn environmental_failure(err: &str) -> bool {
    let e = err.to_lowercase();
    [
        "memory",
        "paging file",
        "insufficient system resources",
        "os error 1455",
        "os error 1450",
        "os error 8)",
        "0xc0",
        "exceeded",
    ]
    .iter()
    .any(|m| e.contains(m))
}

/// Tab names by tab id. An unnamed tab is labelled with its position in its
/// workspace, and that is not a name.
fn tab_names(tabs: &[Value]) -> BTreeMap<String, String> {
    let mut position: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for tab in tabs {
        let at = position
            .entry(str_at(tab, &["workspace_id"]).unwrap_or(""))
            .or_default();
        *at += 1;
        let label = str_at(tab, &["label"]).unwrap_or("").trim();
        if let (Some(id), false) = (
            str_at(tab, &["tab_id"]),
            label.is_empty() || label == at.to_string(),
        ) {
            out.insert(id.to_string(), label.to_string());
        }
    }
    out
}

/// `(session id, name)` of every named open session: its pane's name, else its tab's.
fn session_names(tabs: &[Value], panes: &[Value]) -> Vec<(String, String)> {
    let tabs = tab_names(tabs);
    panes
        .iter()
        .filter_map(|p| {
            let id = str_at(p, &["agent_session", "value"])?;
            let name = str_at(p, &["label"])
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .or_else(|| tabs.get(str_at(p, &["tab_id"])?).map(String::as_str))?;
            Some((id.to_string(), name.to_string()))
        })
        .collect()
}

// ---- the scan (on the server's machine) ----------------------------------------

/// A server id, `None` meaning the primary one.
fn server_id(app: &AppHandle, server: Option<&str>) -> Result<String, String> {
    server
        .map(str::to_string)
        .or_else(|| app.state::<crate::servers::Registry>().primary_id())
        .ok_or_else(|| "no server is connected".to_string())
}

/// Ids open on the server right now; `None` when it does not answer.
fn live_ids(rt: &dyn Runtime) -> Option<HashSet<String>> {
    rt.pane_list().ok().map(|v| {
        v.get("panes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| str_at(p, &["agent_session", "value"]).map(str::to_string))
            .collect()
    })
}

/// Everything restorable for `server` (Deck's records not yet overlaid).
fn scan(app: &AppHandle, server: &str) -> Result<(Vec<Entry>, SharedRuntime), String> {
    let reg = app.state::<crate::servers::Registry>();
    let rt = reg.runtime(Some(server))?;
    let local = !reg.is_remote(server);
    let saved = app.state::<Store>().snapshot();
    let input = ScanInput {
        config_dir: reg.session_dir(server),
        // Closed before closes carried their server: only this computer's servers had any.
        closed: saved
            .closed
            .iter()
            .filter(|c| c.server.as_deref() == Some(server) || (c.server.is_none() && local))
            .cloned()
            .collect(),
        deleted: saved.deleted.clone(),
        live: live_ids(&*rt),
        skip_cwd: local
            .then(|| shadow_workdir(app).map(|p| p.to_string_lossy().to_string()))
            .flatten(),
    };
    let reply = rt
        .machine_call("deck.archive.scan", json!(input))
        .map_err(|e| e.to_string())?;
    let entries: Vec<Entry> =
        serde_json::from_value(reply.get("entries").cloned().unwrap_or_default())
            .map_err(|e| format!("archive of {server}: {e}"))?;
    let entries = entries
        .into_iter()
        .map(|mut e| {
            e.server = Some(server.to_string());
            finish(e, &saved)
        })
        .collect();
    Ok((entries, rt))
}

/// Overlay Deck's record (names, description, status, label) on a scanned entry.
fn finish(mut e: Entry, saved: &Saved) -> Entry {
    for s in e.sessions.iter_mut() {
        if let Some(name) = s.session_id.as_ref().and_then(|id| saved.names.get(id)) {
            s.tab_label = name.clone();
        }
    }
    if let Some(r) = saved.records.get(&e.id) {
        if let Some(l) = &r.label {
            e.label = l.clone();
        }
        e.summary = r.summary.clone();
        e.summary_state = r.summary_state.clone().unwrap_or_else(|| "none".into());
        e.summary_error = r.summary_error.clone();
        if r.status.as_deref() == Some("restored") {
            e.status = "restored".into();
            e.restored_at_ms = r.restored_at_ms;
            e.restored_workspace_id = r.restored_workspace_id.clone();
        }
    }
    e
}

/// Scan, then queue descriptions for the newest sessions that have none.
pub fn list(app: &AppHandle, server: Option<&str>) -> Result<Vec<Entry>, String> {
    let server = server_id(app, server)?;
    let (entries, _) = scan(app, &server)?;
    let cutoff = now_ms().saturating_sub(AUTO_SUMMARY_MAX_AGE.as_millis() as u64);
    let mut queued = 0;
    for e in entries.iter() {
        if queued >= AUTO_SUMMARY_PER_SCAN {
            break;
        }
        if e.summary_state != "none" || e.last_active_ms < cutoff || e.status != "closed" {
            continue;
        }
        let allowed = {
            let store = app.state::<Store>();
            let Ok(mut q) = store.queue.lock() else { break };
            if q.auto_started >= AUTO_SUMMARY_PER_RUN {
                false
            } else {
                q.auto_started += 1;
                true
            }
        };
        if !allowed {
            break;
        }
        if spawn_summary(app.clone(), e.id.clone(), server.clone()) {
            queued += 1;
        }
    }
    Ok(entries)
}

// ---- repository groups ---------------------------------------------------------

pub fn groups(app: &AppHandle) -> Vec<RepoGroup> {
    app.state::<Store>().snapshot().groups
}

/// Replace the groups; a repo may sit in one group only, empty names are dropped.
pub fn set_groups(app: &AppHandle, groups: Vec<RepoGroup>) -> Result<Vec<RepoGroup>, String> {
    let mut seen: HashSet<String> = HashSet::new();
    let cleaned: Vec<RepoGroup> = groups
        .into_iter()
        .filter(|g| !g.id.trim().is_empty() && !g.name.trim().is_empty())
        .map(|mut g| {
            g.repos.retain(|r| seen.insert(r.to_lowercase()));
            g
        })
        .collect();
    app.state::<Store>()
        .update(|s| s.groups = cleaned.clone())?;
    Ok(cleaned)
}

// ---- close to archive -----------------------------------------------------------

/// Close a live workspace and remember it even if no Herdr snapshot ever caught it.
pub fn archive_and_close(
    app: &AppHandle,
    server: Option<&str>,
    workspace_id: &str,
    close_group: bool,
) -> Result<Value, String> {
    let server = server_id(app, server)?;
    let rt = crate::servers::runtime_for(app, Some(&server))?;
    let ws = rt.workspace_get(workspace_id).map_err(|e| e.to_string())?;
    let ws = ws.get("workspace").cloned().unwrap_or(ws);
    let tabs = rt.tab_list(workspace_id).map_err(|e| e.to_string())?;
    let panes = rt.pane_list().map_err(|e| e.to_string())?;
    let tabs = tabs
        .get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let names = tab_names(&tabs);
    // Reuse the session.json shape so one parser serves both.
    let mut tab_objs: BTreeMap<String, Value> = BTreeMap::new();
    for tab in &tabs {
        let tid = str_at(tab, &["tab_id"]).unwrap_or("").to_string();
        let name = names.get(&tid).cloned().unwrap_or_default();
        tab_objs.insert(tid, json!({ "custom_name": name, "panes": {} }));
    }
    for pane in panes
        .get("panes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if str_at(pane, &["workspace_id"]) != Some(workspace_id) {
            continue;
        }
        let tid = str_at(pane, &["tab_id"]).unwrap_or("").to_string();
        let slot = tab_objs
            .entry(tid)
            .or_insert_with(|| json!({ "custom_name": "", "panes": {} }));
        let pid = str_at(pane, &["pane_id"]).unwrap_or("p").to_string();
        slot["panes"][pid] = json!({ "cwd": pane.get("cwd").cloned().unwrap_or(Value::Null), "agent_session": pane.get("agent_session").cloned().unwrap_or(Value::Null) });
    }
    let wt = ws.get("worktree").filter(|v| v.is_object()).map(|w| {
        json!({ "label": w.get("branch").cloned().unwrap_or(Value::Null), "repo_root": w.get("repo_root").cloned().unwrap_or(Value::Null),
                "checkout_path": w.get("checkout_path").cloned().unwrap_or(Value::Null), "is_linked_worktree": w.get("is_linked_worktree").cloned().unwrap_or(Value::Bool(false)) })
    });
    let fake = json!({ "workspaces": [{ "custom_name": str_at(&ws, &["label"]), "identity_cwd": Value::Null, "worktree_space": wt, "tabs": tab_objs.values().collect::<Vec<_>>() }] });
    let record = workspaces_in(&fake, now_ms())
        .into_iter()
        .next()
        .map(|mut r| {
            r.server = Some(server.clone());
            r
        });

    rt.workspace_close(workspace_id, close_group)
        .map_err(|e| e.to_string())?;

    let store = app.state::<Store>();
    let key = record.as_ref().map(|r| r.key.clone());
    store.update(|s| {
        if let Some(r) = record {
            s.closed.retain(|c| c.key != r.key);
            s.closed.insert(0, r);
            s.closed.truncate(200);
        }
    })?;
    if let Some(key) = &key {
        store.record(key, |r| {
            r.archived_at_ms = Some(now_ms());
            r.status = Some("closed".into());
            r.restored_at_ms = None;
            r.restored_workspace_id = None;
        })?;
    }
    let _ = app.emit(EVENT, "changed");
    if let Some(key) = key.clone() {
        spawn_summary(app.clone(), key, server);
    }
    Ok(json!({ "id": key }))
}

// ---- restore --------------------------------------------------------------------

fn find_entry(app: &AppHandle, server: &str, id: &str) -> Result<(Entry, SharedRuntime), String> {
    let (entries, rt) = scan(app, server)?;
    let entry = entries
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("session {id} is not in the archive any more"))?;
    Ok((entry, rt))
}

fn is_dir(rt: &dyn Runtime, path: &str) -> bool {
    rt.machine_call("deck.archive.dir", json!({ "path": path }))
        .ok()
        .and_then(|v| v.get("exists").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// Name the tab `pane` is in.
pub(crate) fn name_tab_of(rt: &dyn Runtime, pane: &str, name: &str) {
    let tab_id = rt.pane_get(pane).ok().and_then(|v| {
        str_at(&v, &["pane", "tab_id"])
            .or_else(|| str_at(&v, &["tab_id"]))
            .map(str::to_string)
    });
    if let Some(tab_id) = tab_id {
        if let Err(e) = rt.tab_rename(&tab_id, name) {
            tracing::warn!(%e, "reopened tab not renamed");
        }
    }
}

/// A named tab for every resumable session of `entry`: `(workspace id, [(pane id, session id)])`.
fn reopen_tabs(rt: &dyn Runtime, entry: &Entry) -> Result<(String, Vec<(String, String)>), String> {
    // A root session goes back into the repository's ROOT space (a new tab
    // when it is open, `worktree.open` on the main checkout otherwise), a
    // worktree session into its worktree's space — never a detached folder.
    // The label is the space's: a new tab in an open space gets the session's
    // own name below, or none.
    let open = crate::quickhacks::open_workspace_for(rt, &entry.cwd).is_some();
    let (workspace_id, root_pane) = crate::quickhacks::open_session_dir(
        rt,
        &entry.cwd,
        entry.repo_root.as_deref(),
        (!open).then_some(entry.label.as_str()),
        true,
    )
    .map_err(|e| format!("restore: {e}"))?;
    let mut root_free = Some(root_pane);

    let mut targets: Vec<(String, String)> = Vec::new();
    for s in entry.sessions.iter().filter(|s| s.resumable) {
        let Some(sid) = s.session_id.as_deref() else {
            continue;
        };
        // The name ARCHIVES shows: the tab's, else Claude's own title.
        let name = Some(s.tab_label.as_str())
            .filter(|n| !n.trim().is_empty())
            .or(s.title.as_deref());
        let pane = match root_free.take() {
            Some(p) => {
                // The first session lands in the fresh tab: give it the saved tab name too.
                if let Some(name) = name {
                    name_tab_of(rt, &p, name);
                }
                p
            }
            None => {
                let cwd = if is_dir(rt, &s.cwd) {
                    s.cwd.as_str()
                } else {
                    entry.cwd.as_str()
                };
                let tab = rt
                    .tab_create(runtime::TabCreate {
                        workspace_id: workspace_id.clone(),
                        cwd: Some(cwd.to_string()),
                        label: name.map(str::to_string),
                        focus: false,
                    })
                    .map_err(|e| e.to_string())?;
                match str_at(&tab, &["root_pane", "pane_id"]) {
                    Some(p) => p.to_string(),
                    None => continue,
                }
            }
        };
        targets.push((pane, sid.to_string()));
    }
    Ok((workspace_id, targets))
}

/// Reopen `id` of `server`'s archive on that server (`None` = the primary server).
pub fn restore(app: &AppHandle, server: Option<&str>, id: &str) -> Result<Value, String> {
    let server = server_id(app, server)?;
    let (entry, rt) = find_entry(app, &server, id)?;
    if !is_dir(&*rt, &entry.cwd) {
        return Err(format!("directory is gone: {}", entry.cwd));
    }
    let (workspace_id, targets) = reopen_tabs(&*rt, &entry)?;
    let resumed = targets.len();
    // deck-server: every pane already runs Claude headless (only ever a
    // chat, docs/adr/0003-headless-claude.md); it is told which
    // conversation to open. A stock Herdr pane is a shell: type the resume.
    let headless = rt.agent_call("list", json!({})).is_ok();
    std::thread::spawn(move || {
        if !headless {
            std::thread::sleep(RESUME_SETTLE);
        }
        for (pane, sid) in targets {
            let delivered = if headless {
                crate::quickhacks::agent_call_when_ready(
                    &*rt,
                    &pane,
                    "resume",
                    json!({ "pane_id": pane, "session_id": sid }),
                    Duration::from_secs(30),
                )
            } else {
                rt.pane_send_text(&pane, &format!("claude --resume {sid}"))
                    .and_then(|_| rt.pane_send_keys(&pane, &["enter"]))
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            };
            if let Err(e) = delivered {
                tracing::warn!(%e, pane, "resume not delivered");
            }
            if !headless {
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    });
    app.state::<Store>().record(id, |r| {
        r.status = Some("restored".into());
        r.restored_at_ms = Some(now_ms());
        r.restored_workspace_id = Some(workspace_id.clone());
    })?;
    let _ = app.emit(EVENT, "changed");
    Ok(json!({ "workspace_id": workspace_id, "resumed": resumed }))
}

// ---- delete ---------------------------------------------------------------------

/// Forget the session(s): tombstone the ids; the server's machine deletes
/// their transcripts and, with `remove_worktree`, the linked checkout.
pub fn delete(
    app: &AppHandle,
    server: Option<&str>,
    id: &str,
    remove_worktree: bool,
) -> Result<Value, String> {
    let server = server_id(app, server)?;
    let (entry, rt) = find_entry(app, &server, id)?;
    let result = rt
        .machine_call(
            "deck.archive.delete",
            json!({ "entry": entry, "remove_worktree": remove_worktree }),
        )
        .map_err(|e| e.to_string())?;
    let ids: Vec<String> = entry
        .sessions
        .iter()
        .filter_map(|s| s.session_id.clone())
        .collect();
    app.state::<Store>().update(|s| {
        for id in &ids {
            s.names.remove(id);
        }
        s.deleted.extend(ids);
        s.records.remove(id);
        s.closed.retain(|c| c.key != id);
    })?;
    let _ = app.emit(EVENT, "changed");
    Ok(result)
}

/// One entry of a batch delete.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteStep {
    pub id: String,
    #[serde(default)]
    pub remove_worktree: bool,
}

/// Entries sent to the server per call: small enough to report progress and
/// keep each request short, large enough that the listing is rare.
const DELETE_CHUNK: usize = 100;

/// Progress of a batch delete, for the row that started it.
pub const DELETE_PROGRESS: &str = "deck://archive-delete";

/// Delete many archive entries of one server: the archive is scanned once
/// (not once per entry), the server lists its transcripts once per chunk
/// (`deck.archive.delete_many`; a server without it gets one
/// `deck.archive.delete` per entry), Deck's store is saved once per chunk and
/// the table is told to refresh once at the end. Every entry is tried; ids no
/// longer in the archive count as done. `{deleted, failed: [error]}`.
pub fn delete_many(
    app: &AppHandle,
    server: Option<&str>,
    steps: &[DeleteStep],
    job: &str,
) -> Result<Value, String> {
    let server = server_id(app, server)?;
    let (entries, rt) = scan(app, &server)?;
    let mut by_id: std::collections::HashMap<String, Entry> =
        entries.into_iter().map(|e| (e.id.clone(), e)).collect();
    let items: Vec<(Entry, bool)> = steps
        .iter()
        .filter_map(|st| by_id.remove(&st.id).map(|e| (e, st.remove_worktree)))
        .collect();
    let total = steps.len();
    let mut done = total - items.len();
    let mut deleted = 0usize;
    let mut failed: Vec<String> = Vec::new();
    let mut batch_supported = true;
    let progress = |done: usize| {
        let _ = app.emit(
            DELETE_PROGRESS,
            json!({ "job": job, "done": done, "total": total }),
        );
    };
    progress(done);
    for chunk in items.chunks(DELETE_CHUNK) {
        let mut ok: Vec<&Entry> = Vec::new();
        let batch = batch_supported
            .then(|| {
                rt.machine_call(
                    "deck.archive.delete_many",
                    json!({ "items": chunk.iter().map(|(e, r)| json!({ "entry": e, "remove_worktree": r })).collect::<Vec<_>>() }),
                )
            });
        match batch {
            Some(Ok(reply)) => {
                let results = reply
                    .get("results")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for (i, (entry, _)) in chunk.iter().enumerate() {
                    match results
                        .get(i)
                        .and_then(|r| r.get("error"))
                        .and_then(Value::as_str)
                    {
                        Some(err) => failed.push(format!("{}: {err}", entry.id)),
                        None => ok.push(entry),
                    }
                }
            }
            Some(Err(e)) if !e.to_string().contains("unknown method") => {
                failed.push(e.to_string());
            }
            _ => {
                // An older server: one call per entry, still without rescans.
                batch_supported = false;
                for (i, (entry, remove)) in chunk.iter().enumerate() {
                    match rt.machine_call(
                        "deck.archive.delete",
                        json!({ "entry": entry, "remove_worktree": remove }),
                    ) {
                        Ok(_) => ok.push(entry),
                        Err(e) => failed.push(format!("{}: {e}", entry.id)),
                    }
                    // One call per entry is slow: show each one.
                    progress(done + i + 1);
                }
            }
        }
        deleted += ok.len();
        app.state::<Store>().update(|s| {
            for entry in &ok {
                for sid in entry.sessions.iter().filter_map(|x| x.session_id.clone()) {
                    s.names.remove(&sid);
                    s.deleted.insert(sid);
                }
                s.records.remove(&entry.id);
                s.closed.retain(|c| c.key != entry.id);
            }
        })?;
        done += chunk.len();
        progress(done);
    }
    let _ = app.emit(EVENT, "changed");
    Ok(json!({ "deleted": deleted, "failed": failed }))
}

/// A child process that never opens a console window (Deck is a GUI app;
/// without this flag Windows pops a terminal for every `git`/`claude -p`).
pub(crate) fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)] // mutated only on Windows
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

// ---- description (shadow claude -p) ---------------------------------------------

fn resolve_claude() -> Option<PathBuf> {
    #[cfg(windows)]
    let names = ["claude.exe", "claude.cmd", "claude"];
    #[cfg(not(windows))]
    let names = ["claude"];
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = deck_accounts::home_dir() {
        dirs.push(home.join(".local").join("bin"));
    }
    dirs.into_iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|c| c.is_file())
}

/// The shadow query runs here, so its own transcript is recognisable (and skipped) by cwd.
pub(crate) fn shadow_workdir(app: &AppHandle) -> Option<PathBuf> {
    crate::data_dir(app).map(|d| d.join("shadow"))
}

/// `claude -p` over the excerpt, with a hard deadline, outside any project.
fn summarize_text(workdir: &Path, excerpt: &str) -> Result<String, String> {
    shadow_prompt(workdir, SUMMARY_PROMPT, excerpt, 400)
}

/// One shadow `claude -p PROMPT` (haiku, text output) over `input` on stdin,
/// run in `workdir` (outside any project) with a hard deadline; the reply is
/// cut at `max_chars`. Shared by the archive descriptions and the harness tags.
pub(crate) fn shadow_prompt(
    workdir: &Path,
    prompt: &str,
    input: &str,
    max_chars: usize,
) -> Result<String, String> {
    let claude = resolve_claude().ok_or("claude CLI not found (PATH, ~/.local/bin)")?;
    std::fs::create_dir_all(workdir).map_err(|e| e.to_string())?;
    let mut child = quiet_command(&claude)
        .args([
            "-p",
            prompt,
            "--model",
            SUMMARY_MODEL,
            "--output-format",
            "text",
        ])
        .current_dir(workdir)
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", claude.display()))?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let _ = stdin.write_all(input.as_bytes());
    }
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > SUMMARY_TIMEOUT => {
                let _ = child.kill();
                return Err(format!("claude -p exceeded {}s", SUMMARY_TIMEOUT.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(format!("wait: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || text.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("claude exited {}", out.status)
        } else {
            take_chars(&err, 300)
        });
    }
    Ok(take_chars(&text, max_chars))
}

/// Queue the description for `id`; one worker thread writes them in order.
/// Returns false when it is already queued or being written.
pub fn spawn_summary(app: AppHandle, id: String, server: String) -> bool {
    let store = app.state::<Store>();
    let start_worker = {
        let Ok(mut q) = store.queue.lock() else {
            return false;
        };
        if !q.queued.insert(id.clone()) {
            return false;
        }
        q.waiting.push_back((id.clone(), server));
        let start = !q.worker_running;
        q.worker_running = true;
        start
    };
    let _ = store.record(&id, |r| {
        r.summary_state = Some("pending".into());
        r.summary_error = None;
    });
    if start_worker {
        std::thread::spawn(move || summary_worker(app));
    }
    true
}

fn summary_worker(app: AppHandle) {
    loop {
        let next = {
            let store = app.state::<Store>();
            let Ok(mut q) = store.queue.lock() else {
                return;
            };
            match q.waiting.pop_front() {
                Some(next) => next,
                None => {
                    q.worker_running = false;
                    return;
                }
            }
        };
        let (next, server) = next;
        let result = write_description(&app, &server, &next);
        let store = app.state::<Store>();
        let _ = store.record(&next, |r| match &result {
            Ok(text) => {
                r.summary = Some(text.clone());
                r.summary_state = Some("ready".into());
                r.summary_error = None;
            }
            Err(err) => {
                r.summary_state = Some("failed".into());
                r.summary_error = Some(err.clone());
            }
        });
        if let Ok(mut q) = store.queue.lock() {
            q.queued.remove(&next);
        }
        if let Err(err) = &result {
            tracing::warn!(%err, id = next, "archive description failed");
        }
        let _ = app.emit(EVENT, "changed");
    }
}

fn write_description(app: &AppHandle, server: &str, id: &str) -> Result<String, String> {
    let rt = crate::servers::runtime_for(app, Some(server))?;
    let reply = rt
        .machine_call("deck.archive.excerpt", json!({ "id": id }))
        .map_err(|e| e.to_string())?;
    let excerpt = reply
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let workdir = shadow_workdir(app).ok_or("no app data dir")?;
    summarize_text(&workdir, excerpt)
}

pub fn resummarize(app: &AppHandle, server: Option<&str>, id: &str) -> Result<(), String> {
    let server = server_id(app, server)?;
    if spawn_summary(app.clone(), id.to_string(), server) {
        let _ = app.emit(EVENT, "changed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(linked: bool, root: Option<&str>, cwd: &str) -> Entry {
        Entry {
            id: "x".into(),
            source: "herdr".into(),
            label: "L".into(),
            repo_name: None,
            branch: None,
            cwd: cwd.into(),
            repo_root: root.map(str::to_string),
            linked_worktree: linked,
            sessions: vec![],
            last_active_ms: 0,
            prompt: None,
            prompts: 0,
            summary: None,
            summary_state: "none".into(),
            summary_error: None,
            status: "closed".into(),
            restored_at_ms: None,
            restored_workspace_id: None,
            server: None,
        }
    }

    #[test]
    fn groups_keep_a_repo_in_one_group_only() {
        let dir = std::env::temp_dir().join(format!("deck-groups-{}", now_ms()));
        let store = Store::open(&dir);
        let g = vec![
            RepoGroup {
                id: "a".into(),
                name: "Personal".into(),
                repos: vec!["X".into(), "y".into()],
                hidden: true,
            },
            RepoGroup {
                id: "b".into(),
                name: "Work".into(),
                repos: vec!["x".into(), "z".into()],
                hidden: false,
            },
            RepoGroup {
                id: "".into(),
                name: "bad".into(),
                repos: vec![],
                hidden: false,
            },
        ];
        let mut seen: HashSet<String> = HashSet::new();
        let cleaned: Vec<RepoGroup> = g
            .into_iter()
            .filter(|g| !g.id.trim().is_empty() && !g.name.trim().is_empty())
            .map(|mut g| {
                g.repos.retain(|r| seen.insert(r.to_lowercase()));
                g
            })
            .collect();
        assert_eq!(cleaned.len(), 2);
        assert_eq!(cleaned[1].repos, vec!["z".to_string()]);
        store.update(|s| s.groups = cleaned.clone()).unwrap();
        assert_eq!(Store::open(&dir).snapshot().groups, cleaned);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn environmental_failures_are_retried() {
        assert!(environmental_failure(
            "spawn x: The paging file is too small for this operation to complete. (os error 1455)"
        ));
        assert!(environmental_failure("claude exited exit code: 0xc0000409"));
        assert!(environmental_failure("C:\\x.jsonl: out of memory"));
        assert!(!environmental_failure(
            "transcript not found under ~/.claude/projects"
        ));
    }

    #[test]
    fn names_come_from_the_pane_then_the_tab_but_never_its_position() {
        let tab = |ws: &str, id: &str, label: &str| json!({ "workspace_id": ws, "tab_id": id, "label": label });
        let pane = |tab: &str, sid: &str, label: Value| json!({ "tab_id": tab, "label": label, "agent_session": { "value": sid } });
        let tabs = [
            tab("w1", "t1", "last_report_123"),
            tab("w1", "t7", "2"),
            tab("w2", "t1b", "7"),
        ];
        let panes = [
            pane("t1", "a", Value::Null),
            pane("t1", "b", json!("mine")),
            pane("t7", "c", Value::Null),
            pane("t1b", "d", Value::Null),
            json!({ "tab_id": "t1" }),
        ];
        let got = session_names(&tabs, &panes);
        let want = [("a", "last_report_123"), ("b", "mine"), ("d", "7")];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }

    #[test]
    fn a_learned_name_outlives_the_tab_and_lands_on_the_archived_session() {
        let dir = std::env::temp_dir().join(format!("deck-archive-names-{}", now_ms()));
        let tabs = [json!({ "workspace_id": "w", "tab_id": "t", "label": "last_report_123" })];
        let panes = [json!({ "tab_id": "t", "agent_session": { "value": "s1" } })];
        let store = Store::open(&dir);
        store.learn_names(&tabs, &panes);
        store.learn_names(&[], &[]); // the tab was closed
        let saved = Store::open(&dir).snapshot();
        let mut e = entry(false, None, "/a");
        e.sessions = serde_json::from_value(
            json!([{ "tab_label": "", "session_id": "s1", "cwd": "/a", "resumable": true }]),
        )
        .unwrap();
        assert_eq!(finish(e, &saved).sessions[0].tab_label, "last_report_123");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn restore_names_the_tab_after_the_session_never_after_the_repository() {
        use crate::runtime::{tests::Recorder, Request};
        let restored = |label: &str, title: Value| {
            let rt = Recorder(
                Default::default(),
                vec![
                    (
                        "workspace.list",
                        json!({ "workspaces": [{ "workspace_id": "w2", "cwd": "/a" }] }),
                    ),
                    ("tab.create", json!({ "root_pane": { "pane_id": "p1" } })),
                    ("pane.get", json!({ "pane": { "tab_id": "t1" } })),
                ],
            );
            let mut e = entry(false, None, "/a");
            e.label = "Repo".into();
            e.sessions = serde_json::from_value(
                json!([{ "tab_label": label, "title": title, "session_id": "s1", "cwd": "/a", "resumable": true }]),
            )
            .unwrap();
            let opened = reopen_tabs(&rt, &e).unwrap();
            assert_eq!(opened, ("w2".into(), vec![("p1".into(), "s1".into())]));
            let mut names = Vec::new();
            for r in rt.requests() {
                match r {
                    Request::TabCreate(t) => assert_eq!(t.label, None),
                    Request::TabRename { label, .. } => names.push(label),
                    _ => {}
                }
            }
            names
        };
        assert_eq!(
            restored("last_report_123", json!("AI title")),
            ["last_report_123"]
        );
        assert_eq!(restored("", json!("AI title")), ["AI title"]);
        assert!(
            restored("", Value::Null).is_empty(),
            "an unnamed session stays unnamed"
        );
    }

    #[test]
    fn finish_overlays_deck_record() {
        let mut saved = Saved::default();
        saved.records.insert(
            "x".into(),
            Record {
                summary: Some("S".into()),
                summary_state: Some("ready".into()),
                status: Some("restored".into()),
                restored_workspace_id: Some("w5".into()),
                ..Default::default()
            },
        );
        let e = finish(entry(false, None, "/a"), &saved);
        assert_eq!(e.summary.as_deref(), Some("S"));
        assert_eq!(e.status, "restored");
        assert_eq!(e.restored_workspace_id.as_deref(), Some("w5"));
        let plain = finish(entry(false, None, "/a"), &Saved::default());
        assert_eq!(plain.summary_state, "none");
    }

    #[test]
    fn store_roundtrip_with_tombstones() {
        let dir = std::env::temp_dir().join(format!("deck-archive-test-{}", now_ms()));
        let store = Store::open(&dir);
        store
            .update(|s| {
                s.deleted.insert("gone".into());
            })
            .unwrap();
        store.record("k", |r| r.summary = Some("S".into())).unwrap();
        let again = Store::open(&dir).snapshot();
        assert!(again.deleted.contains("gone"));
        assert_eq!(again.records["k"].summary.as_deref(), Some("S"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
