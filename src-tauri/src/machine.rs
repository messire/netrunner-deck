//! Work a server does on its own machine for Deck: clone a repository
//! (`deck.git.clone.*`), sign in to GitHub (`deck.github.*`) and the two
//! ends of COPY TO / MOVE TO (`deck.transfer.*`). Asked over the server's
//! one connection, like every other call; Deck never touches a machine's
//! disk or runs git itself.
//!
//! A transfer's bytes go from the source server to the target server
//! through Deck: [`relay_start`] reads the source's pack in chunks and
//! writes each to the target as it came (base64 in and out, never
//! decoded, never written to Deck's disk), on its own thread so the
//! dialog may close.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::archive::str_at;
use crate::runtime::{self, Runtime};

/// The methods the webview may call.
pub const METHODS: &[&str] = &[
    "deck.git.clone.start",
    "deck.git.clone.status",
    "deck.git.clone.cancel",
    "deck.server.info",
    "deck.server.restart",
    "deck.server.update.check",
    "deck.server.update.install",
    "deck.github.status",
    "deck.github.logout",
    "deck.github.login.start",
    "deck.github.login.status",
    "deck.transfer.export.start",
    "deck.transfer.import.start",
    "deck.transfer.import.commit",
    "deck.transfer.conflicts",
    "deck.transfer.remove.start",
    "deck.transfer.status",
    "deck.transfer.cancel",
    "deck.transfer.finish",
    "deck.secrets.read",
    "deck.secrets.replace",
    "deck.harness.sync.manifest",
    "deck.harness.sync.compare",
    "deck.harness.sync.get",
    "deck.harness.sync.put",
    "deck.harness.sync.record",
    "deck.harness.sync.render",
    "deck.harness.sync.skip",
    // ICE (ADR 0009): the server's checks of its agents' commands.
    "deck.guard.get",
    "deck.guard.set",
    "deck.guard.unlock",
    // CONSTRUCTS (ADR 0013): the node's bots, and what its agents want of other nodes.
    "deck.construct.node",
    "deck.construct.nodes",
    "deck.construct.list",
    "deck.construct.get",
    "deck.construct.history",
    "deck.construct.files",
    "deck.construct.diff",
    "deck.construct.check",
    "deck.construct.create",
    "deck.construct.update",
    "deck.construct.trial",
    "deck.construct.start",
    "deck.construct.pause",
    "deck.construct.stop",
    "deck.construct.retry",
    "deck.construct.resolve",
    "deck.construct.drop",
    "deck.construct.use",
    "deck.construct.approve",
    "deck.construct.event",
    "deck.construct.delete",
    "deck.construct.receive",
    "deck.construct.leave",
    "deck.construct.handover",
    "deck.construct.accept",
    "deck.construct.gone",
    "deck.construct.settle",
    "deck.construct.refuse",
    "deck.construct.stay",
    "deck.construct.relay.take",
    "deck.construct.relay.answer",
    // The life of a bot (ADR 0016): what Deck shows and answers, and what it carries for agents.
    "deck.construct.hold.list",
    "deck.construct.hold.answer",
    "deck.construct.task.list",
    "deck.construct.task.set",
    "deck.construct.ledger.search",
    "deck.construct.ledger.bots",
    "deck.construct.ledger.context",
    "deck.construct.ledger.verify",
    "deck.construct.backup.list",
    "deck.construct.archive.list",
    "deck.construct.archive.restore",
    "deck.construct.postmortem",
    "deck.construct.migration.get",
    "deck.construct.migration.undo",
    // Advice for a bot and its comparison (#229).
    "deck.construct.advise",
    "deck.construct.compare",
    // CYBERWARE: the server's plugins (Herdr's own plugin methods).
    "plugin.list",
    "plugin.link",
    "plugin.unlink",
    "plugin.enable",
    "plugin.disable",
    "plugin.log.list",
    // The persona of the bots its plugins send as (ADR 0015).
    "deck.persona.list",
    "deck.persona.set",
    "deck.persona.preview",
    // Tasks on any provider (ADR 0018): what the screens ask. A node without a part says `unknown_method`.
    "deck.providers.list",
    "deck.providers.set",
    "deck.providers.accounts",
    "deck.providers.signin.start",
    "deck.providers.signin.status",
    "deck.providers.signin.cancel",
    "deck.providers.signout",
    "deck.policy.get",
    "deck.task.list",
    "deck.task.show",
    "deck.task.route",
    "deck.task.kit",
    "deck.task.effect",
    "deck.task.cancel",
    "deck.task.handover",
    "deck.task.holds",
    "deck.task.hold.answer",
    "deck.role.list",
    "deck.role.show",
    "deck.role.create",
    "deck.role.edit",
    "deck.role.clone",
    "deck.role.diff",
    "deck.role.import",
    "deck.role.export",
    "deck.role.pin",
    "deck.role.archive",
    "deck.role.delete",
    "deck.role.rollback",
    "deck.learn.list",
    "deck.learn.show",
    "deck.learn.from",
    "deck.learn.edit",
    "deck.learn.approve",
    "deck.learn.delete",
    "deck.learn.curator.get",
    "deck.learn.curator.set",
    "deck.harness.find",
    "deck.harness.get",
];

/// `server` meaning this computer itself, with or without a server on it:
/// its `deck:machine` channel through Deck's own in-process bridge (the
/// same bridge local servers use). HARNESS > SYNC uses it.
pub const HERE: &str = "@here";

fn call_here(method: &str, params: Value) -> Result<Value, String> {
    if !deck_accounts::machine::is_machine_method(method) {
        return Err(format!("{method} needs a server"));
    }
    let ch =
        crate::endpoint::Endpoint::Local(std::path::PathBuf::from(deck_accounts::machine::CHANNEL));
    crate::herdr::call(&ch, method, params).map_err(|e| e.to_string())
}

/// One chunk of a relay (raw bytes; base64 on the wire).
pub const CHUNK: u64 = 512 * 1024;

pub fn allowed(method: &str) -> Result<(), String> {
    if METHODS.contains(&method) {
        Ok(())
    } else {
        Err(format!("unknown machine method {method}"))
    }
}

/// What leaves a machine names in `to` where it goes, and that machine's
/// policy (ADR 0018) knows a node by the id it gave itself. The window has
/// only Deck's id of the server; without the node's own there is no `to`, and
/// a project kept to some nodes stays.
fn name_target(method: &str, params: &mut Value, own: impl Fn(&str) -> Option<String>) {
    if !matches!(
        method,
        "deck.transfer.export.start" | "deck.harness.sync.get"
    ) {
        return;
    }
    let Some(params) = params.as_object_mut() else {
        return;
    };
    let to = params.remove("to");
    if let Some(id) = to.as_ref().and_then(Value::as_str).and_then(own) {
        params.insert("to".into(), json!(id));
    }
}

/// `method` on `server`.
pub fn call(
    app: &AppHandle,
    server: Option<&str>,
    method: &str,
    mut params: Value,
) -> Result<Value, String> {
    allowed(method)?;
    name_target(method, &mut params, |to| {
        app.state::<crate::node::Nodes>().get(to)?.node_id()
    });
    if server == Some(HERE) {
        return call_here(method, params);
    }
    let rt = crate::servers::runtime_for(app, server)?;
    let ask =
        |method: &str, params: Value| rt.machine_call(method, params).map_err(|e| e.to_string());
    if method == UPDATE {
        return update(ask, params);
    }
    ask(method, params)
}

const UPDATE: &str = "deck.server.update.install";

/// An update begins only when the server that runs loses nothing by it: an older
/// one cannot know that itself. `{postponed}` says why it did not begin (#160).
fn update(
    ask: impl Fn(&str, Value) -> Result<Value, String>,
    params: Value,
) -> Result<Value, String> {
    match deck_accounts::update_guard::look(&ask) {
        Ok(()) => ask(UPDATE, params),
        Err(postponed) => Ok(json!({ "postponed": postponed })),
    }
}

/// Bytes a base64 text stands for.
pub fn decoded_len(b64: &str) -> u64 {
    let pad = b64.bytes().rev().take_while(|b| *b == b'=').count() as u64;
    (b64.len() as u64 / 4 * 3).saturating_sub(pad)
}

#[derive(Debug, Clone, Default)]
struct Relay {
    sent: u64,
    size: u64,
    done: bool,
    error: Option<String>,
}

fn relays() -> &'static Mutex<HashMap<String, Relay>> {
    static R: OnceLock<Mutex<HashMap<String, Relay>>> = OnceLock::new();
    R.get_or_init(Mutex::default)
}

fn set_relay(id: &str, f: impl FnOnce(&mut Relay)) {
    let mut m = relays().lock().unwrap_or_else(PoisonError::into_inner);
    f(m.entry(id.to_string()).or_default());
}

/// Copies an export into an import chunk by chunk: `read(offset)` gives
/// `{data, eof, size}` from the source, `write(offset, data)` hands the
/// same base64 text to the target.
pub fn relay(
    read: &mut dyn FnMut(u64) -> Result<Value, String>,
    write: &mut dyn FnMut(u64, &str) -> Result<(), String>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, String> {
    let mut offset = 0u64;
    loop {
        let chunk = read(offset).map_err(|e| format!("reading from the source: {e}"))?;
        let data = chunk
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let size = chunk.get("size").and_then(Value::as_u64).unwrap_or(0);
        let n = decoded_len(data);
        if n > 0 {
            write(offset, data).map_err(|e| format!("writing to the target: {e}"))?;
        }
        offset += n;
        progress(offset, size);
        if chunk.get("eof").and_then(Value::as_bool).unwrap_or(n == 0) {
            return Ok(offset);
        }
        if n == 0 {
            return Err("the source sent an empty chunk before the end".into());
        }
    }
}

/// Starts the relay on its own thread; `{relay}`, asked with [`relay_status`].
pub fn relay_start(
    app: &AppHandle,
    from: Option<&str>,
    to: Option<&str>,
    export_job: String,
    import_job: String,
) -> Result<Value, String> {
    let src = crate::servers::runtime_for(app, from)?;
    let dst = crate::servers::runtime_for(app, to)?;
    let id = format!("relay-{export_job}");
    set_relay(&id, |r| *r = Relay::default());
    let rid = id.clone();
    std::thread::Builder::new()
        .name("deck-transfer-relay".into())
        .spawn(move || {
            let r = relay(
                &mut |offset| {
                    src.machine_call(
                        "deck.transfer.export.read",
                        json!({ "job": export_job, "offset": offset, "length": CHUNK }),
                    )
                    .map_err(|e| e.to_string())
                },
                &mut |offset, data| {
                    dst.machine_call(
                        "deck.transfer.import.write",
                        json!({ "job": import_job, "offset": offset, "data": data }),
                    )
                    .map(|_| ())
                    .map_err(|e| e.to_string())
                },
                &mut |sent, size| {
                    set_relay(&rid, |r| {
                        r.sent = sent;
                        r.size = size;
                    })
                },
            );
            set_relay(&rid, |s| match r {
                Ok(_) => s.done = true,
                Err(e) => {
                    s.done = true;
                    s.error = Some(e);
                }
            });
        })
        .map_err(|e| format!("cannot start the relay: {e}"))?;
    Ok(json!({ "relay": id }))
}

/// `{sent, size, done, error}` of a relay.
pub fn relay_status(id: &str) -> Result<Value, String> {
    let m = relays().lock().unwrap_or_else(PoisonError::into_inner);
    let r = m.get(id).ok_or_else(|| format!("no relay {id}"))?;
    Ok(json!({ "sent": r.sent, "size": r.size, "done": r.done, "error": r.error }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct Placed {
    pub path: String,
    #[serde(default)]
    pub root: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Arrived {
    pub id: String,
    pub cwd: String,
}

fn norm(p: &str) -> String {
    p.trim_start_matches(r"\\?\")
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The worktree a session belongs to: the longest one its cwd is inside,
/// else the main checkout.
pub fn home_of<'a>(worktrees: &'a [Placed], cwd: &str) -> Option<&'a Placed> {
    let c = norm(cwd);
    worktrees
        .iter()
        .filter(|w| {
            let w = norm(&w.path);
            c == w || c.starts_with(&format!("{w}/"))
        })
        .max_by_key(|w| w.path.len())
        .or_else(|| worktrees.iter().find(|w| w.root))
        .or_else(|| worktrees.first())
}

/// After an import: every worktree that arrived opens as a space on the
/// target (the main checkout first, so the others join its group), and
/// each session resumes in a tab of its worktree, under the name it had on
/// the source (`names`, by session id).
pub fn open_arrived(
    rt: &dyn Runtime,
    worktrees: &[Placed],
    sessions: &[Arrived],
    names: &BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, String> {
    let root = worktrees.iter().find(|w| w.root).map(|w| w.path.clone());
    let mut order: Vec<&Placed> = worktrees.iter().filter(|w| w.root).collect();
    order.extend(worktrees.iter().filter(|w| !w.root));
    let mut resume = Vec::new();
    for wt in order {
        let mine: Vec<&Arrived> = sessions
            .iter()
            .filter(|s| {
                home_of(worktrees, &s.cwd)
                    .map(|h| h.path == wt.path)
                    .unwrap_or(false)
            })
            .collect();
        let (_, first) =
            crate::quickhacks::open_session_dir(rt, &wt.path, root.as_deref(), None, false)?;
        let mut free = Some(first);
        for s in mine {
            let name = names.get(&s.id);
            let pane = match free.take() {
                Some(p) => {
                    if let Some(name) = name {
                        crate::archive::name_tab_of(rt, &p, name);
                    }
                    p
                }
                None => {
                    let ws = crate::quickhacks::open_workspace_for(rt, &wt.path)
                        .ok_or("the new space is gone")?;
                    let tab = rt
                        .tab_create(runtime::TabCreate {
                            workspace_id: ws,
                            cwd: Some(wt.path.clone()),
                            label: name.cloned(),
                            focus: false,
                        })
                        .map_err(|e| e.to_string())?;
                    match str_at(&tab, &["root_pane", "pane_id"]) {
                        Some(p) => p.to_string(),
                        None => continue,
                    }
                }
            };
            resume.push((pane, s.id.clone()));
        }
    }
    Ok(resume)
}

/// [`open_arrived`] on `server` (deck-server or Herdr); sessions resume in
/// the background.
pub fn open_on(
    app: &AppHandle,
    server: Option<&str>,
    worktrees: Vec<Placed>,
    sessions: Vec<Arrived>,
) -> Result<Value, String> {
    let rt = crate::servers::runtime_for(app, server)?;
    let names = app.state::<crate::archive::Store>().snapshot().names;
    let resume = open_arrived(&*rt, &worktrees, &sessions, &names)?;
    let n = resume.len();
    // deck-server: every pane is already a headless Claude, told which
    // conversation to open. Herdr: a pane is a shell; `claude --resume` is
    // typed into it, as ARCHIVE's restore does.
    let headless = rt.agent_call("list", json!({})).is_ok();
    std::thread::spawn(move || {
        if !headless {
            std::thread::sleep(Duration::from_millis(1500));
        }
        for (pane, sid) in resume {
            let r = if headless {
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
            if let Err(e) = r {
                tracing::warn!(%e, "transferred session not resumed");
            }
        }
    });
    Ok(json!({ "resumed": n }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_answers_without_a_server() {
        // An unknown sync method: the answer comes from the machine itself.
        let e = call_here("deck.harness.sync.nope", json!({})).unwrap_err();
        assert!(e.contains("unknown method deck.harness.sync.nope"), "{e}");
        let e = call_here("deck.server.info", json!({})).unwrap_err();
        assert!(e.contains("needs a server"), "{e}");
    }

    #[test]
    fn what_leaves_names_its_target_by_the_nodes_own_id() {
        let named = |method: &str, to: Value| {
            let mut p = json!({ "ids": [], "to": to });
            name_target(method, &mut p, |s| (s == "srv-1").then(|| "node-b".into()));
            p.get("to").cloned()
        };
        for m in ["deck.transfer.export.start", "deck.harness.sync.get"] {
            assert_eq!(named(m, json!("srv-1")), Some(json!("node-b")), "{m}");
            assert_eq!(named(m, json!("srv-2")), None, "{m}: not a guess");
            assert_eq!(named(m, Value::Null), None);
        }
        assert_eq!(
            named("deck.git.clone.start", json!("srv-1")),
            Some(json!("srv-1"))
        );
    }

    #[test]
    fn a_server_that_would_lose_something_is_not_asked_to_update() {
        let try_on = |live: bool| {
            let asked = std::cell::RefCell::new(Vec::new());
            let reply = update(
                |method, _| {
                    asked.borrow_mut().push(method.to_string());
                    match method {
                        "deck.agent.list" => Ok(json!({ "agents": [] })),
                        "ping" => Ok(json!({ "capabilities": { "live_handoff": live } })),
                        "deck.agent.left" => Err("unknown method deck.agent.left".into()),
                        _ => Ok(json!({ "started_ms": 1 })),
                    }
                },
                json!({}),
            );
            (
                reply.unwrap(),
                asked.into_inner().contains(&UPDATE.to_string()),
            )
        };
        assert_eq!(try_on(true), (json!({ "started_ms": 1 }), true));
        let (reply, begun) = try_on(false);
        assert_eq!(
            (&reply["postponed"]["why"], begun),
            (&json!("stops"), false)
        );
    }

    #[test]
    fn only_machine_methods_pass() {
        for m in METHODS {
            assert!(allowed(m).is_ok());
        }
        assert!(
            allowed("deck.transfer.export.read").is_err(),
            "the relay reads, never the webview"
        );
        assert!(allowed("pane.send_text").is_err());
        assert!(allowed("deck.accounts.list").is_err());
        // The .env is written over the version that was read, or not at all.
        assert!(allowed("deck.secrets.replace").is_ok());
        assert!(allowed("deck.secrets.write").is_err());
        // A policy is changed by hand on the node; an agent's methods are not Deck's.
        for m in ["deck.policy.set", "deck.task.done", "deck.harness.use"] {
            assert!(allowed(m).is_err(), "{m}");
        }
    }

    #[test]
    fn base64_lengths() {
        assert_eq!(decoded_len(""), 0);
        assert_eq!(decoded_len("YQ=="), 1);
        assert_eq!(decoded_len("YWI="), 2);
        assert_eq!(decoded_len("YWJj"), 3);
    }

    #[test]
    fn sessions_find_their_worktree() {
        let w = vec![
            Placed {
                path: "/home/me/atlas".into(),
                root: true,
            },
            Placed {
                path: "/home/me/.herdr/worktrees/atlas/feat".into(),
                root: false,
            },
        ];
        assert_eq!(
            home_of(&w, "/home/me/atlas/src").unwrap().path,
            "/home/me/atlas"
        );
        assert_eq!(
            home_of(&w, "/home/me/.herdr/worktrees/atlas/feat")
                .unwrap()
                .path,
            w[1].path
        );
        assert_eq!(
            home_of(&w, "/somewhere/else").unwrap().path,
            "/home/me/atlas"
        );
        assert_eq!(
            home_of(&w, "/home/me/atlas2").unwrap().path,
            "/home/me/atlas"
        );
    }

    #[test]
    fn arrived_sessions_keep_their_names() {
        use crate::runtime::{tests::Recorder, Request};
        let rt = Recorder(
            Default::default(),
            vec![
                (
                    "workspace.list",
                    json!({ "workspaces": [{ "workspace_id": "w", "cwd": "/a" }] }),
                ),
                ("tab.create", json!({ "root_pane": { "pane_id": "p" } })),
                ("pane.get", json!({ "pane": { "tab_id": "t" } })),
            ],
        );
        let worktrees = [Placed {
            path: "/a".into(),
            root: true,
        }];
        let sessions = ["s1", "s2", "s3"].map(|id| Arrived {
            id: id.into(),
            cwd: "/a".into(),
        });
        let names = [("s1", "first"), ("s2", "second")]
            .map(|(id, n)| (id.to_string(), n.to_string()))
            .into();
        assert_eq!(
            open_arrived(&rt, &worktrees, &sessions, &names)
                .unwrap()
                .len(),
            3
        );
        let mut seen = Vec::new();
        for r in rt.requests() {
            match r {
                Request::TabCreate(t) => seen.push(t.label),
                Request::TabRename { label, .. } => seen.push(Some(format!("renamed {label}"))),
                _ => {}
            }
        }
        let want = [None, Some("renamed first"), Some("second"), None];
        assert_eq!(seen, want.map(|l| l.map(str::to_string)));
    }

    /// base64 of `n` zero bytes.
    fn zeros(n: u64) -> String {
        let mut s = "A".repeat((n / 3 * 4) as usize);
        match n % 3 {
            1 => s.push_str("AA=="),
            2 => s.push_str("AAA="),
            _ => {}
        }
        s
    }

    #[test]
    fn a_relay_passes_every_chunk_in_order() {
        let size = CHUNK * 2 + 10;
        let mut writes: Vec<(u64, u64)> = Vec::new();
        let mut seen = Vec::new();
        let n = relay(
            &mut |off| {
                let end = (off + CHUNK).min(size);
                Ok(json!({ "data": zeros(end - off), "eof": end >= size, "size": size }))
            },
            &mut |off, data| {
                writes.push((off, decoded_len(data)));
                Ok(())
            },
            &mut |sent, total| seen.push((sent, total)),
        )
        .unwrap();
        assert_eq!(n, size);
        assert_eq!(writes, vec![(0, CHUNK), (CHUNK, CHUNK), (CHUNK * 2, 10)]);
        assert_eq!(seen.last(), Some(&(size, size)));
        // A failing target stops the relay with its words.
        let err = relay(
            &mut |_| Ok(json!({ "data": zeros(3), "eof": false, "size": 9 })),
            &mut |_, _| Err("disk full".into()),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(err.contains("disk full"));
    }
}
