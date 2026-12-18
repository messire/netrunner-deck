//! `deck.accounts.*`: the Claude Code accounts of this server's machine
//! (`server/crates/deck-accounts`), for Deck's ACCOUNTS panel, its account
//! badge and the sign-in card of a chat.
//!
//! Answered on the API thread before the typed request is parsed, like
//! `deck.agent.*`, so Herdr's method set and schema stay as they are.
//!
//! * `deck.accounts.list` → `{schemaVersion, managed, signedIn,
//!   activeAccountNumber, accounts: [{number, email, organizationName,
//!   active, usageStatus, usage, lastGoodUsage}]}` (the shape of
//!   `cswap list --json`);
//! * `deck.accounts.switch {number}` → the list;
//! * `deck.accounts.remove {number}` → the list;
//! * `deck.accounts.login.start` → `{login_id, url}`;
//! * `deck.accounts.login.finish {login_id, code, activate?}` → the list
//!   with `added` (the account's number);
//! * `deck.repos.list` → `{folders: [{name, root, git}]}`: the folders
//!   Claude Code knows on this machine, for Deck's OPEN REPOSITORY;
//! * `deck.fs.stat {path}` → `{path, exists, dir}` and `deck.fs.mkdir {path}`
//!   (creates it with its parents): OPEN REPOSITORY checks a typed path on
//!   the server's machine and offers to create it.
//!
//! * `deck.accounts.autoswitch.get` → `{enabled, order, excluded,
//!   configured}` and `deck.accounts.autoswitch.set {enabled?, order?,
//!   excluded?}` → the same: AUTO-SWITCH of this machine (ADR 0007), kept in
//!   `<config>/accounts/auto-switch.json`; `configured: false` = never set
//!   (Deck then sends its older local settings once).
//!
//! A switch or a sign-in that changed the machine's login asks every
//! headless agent to start `claude` again at its next idle moment, so it
//! runs under the new account.
//!
//! AUTO-SWITCH runs here, not in Deck: a background check every 30 s (the
//! active account's usage is cached at most 30 s), and at once when a
//! session's stream reports the plan's limit ([`limit_reached`]), switches
//! to the next allowed account with room. After a switch that happened the
//! next one waits 2 minutes; checks without a switch never wait. The last decision is the list's `switched`
//! (`{at_ms, from, to, reason, continued, wait_until}`; `to: null` = no
//! account had room, sessions wait until `wait_until`): the
//! `deck.accounts.switched` event connected Decks pick up with the list.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_accounts::autoswitch::{self, Settings};
use deck_accounts::{Accounts, Curl};
use serde_json::{json, Value};

const PREFIX: &str = "deck.accounts.";

fn accounts() -> &'static Accounts<Curl> {
    static ACCOUNTS: OnceLock<Accounts<Curl>> = OnceLock::new();
    ACCOUNTS.get_or_init(|| {
        let store = crate::config::config_dir().join("accounts");
        Accounts::new(deck_accounts::Paths::from_env(store), Curl::default())
    })
}

/// The reply line for a `deck.accounts.*` or `deck.repos.list` request;
/// `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if line.contains("deck.repos.list") {
        let request: Value = serde_json::from_str(line).ok()?;
        if request.get("method")?.as_str()? == "deck.repos.list" {
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            let folders = deck_accounts::known_folders(accounts().paths());
            return Some(json!({ "id": id, "result": { "folders": folders } }).to_string());
        }
    }
    if line.contains("deck.fs.") {
        let request: Value = serde_json::from_str(line).ok()?;
        let method = request.get("method")?.as_str()?.strip_prefix("deck.fs.")?;
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let path = request
            .pointer("/params/path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let result = match method {
            "stat" => deck_accounts::folder_state(path),
            "mkdir" => deck_accounts::make_folder(path),
            other => Err(format!("unknown method deck.fs.{other}")),
        };
        return Some(
            match result {
                Ok(r) => json!({ "id": id, "result": r }),
                Err(m) => json!({ "id": id, "error": { "code": "fs_error", "message": m } }),
            }
            .to_string(),
        );
    }
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let number = || {
        params
            .get("number")
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .ok_or_else(|| ("invalid_params", "number is required".to_string()))
    };
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ("invalid_params", format!("{key} is required")))
    };
    let failed = |e: String| ("accounts_error", e);
    let result: Result<Value, (&str, String)> = match method {
        "list" => accounts().list().map(with_switched).map_err(failed),
        "switch" => number().and_then(|n| {
            accounts()
                .switch(n)
                .inspect(|changed| {
                    // The user's choice holds: AUTO-SWITCH waits its pause
                    // before it may switch again (a limit reported by a
                    // session still on the old login must not undo it).
                    if changed.live_changed {
                        last().at = Some(Instant::now());
                    }
                })
                .map(restart_agents_if_changed)
                .map(with_switched)
                .map_err(failed)
        }),
        "autoswitch.get" => Ok(settings_reply()),
        "autoswitch.set" => set_settings(&params).map_err(failed),
        "remove" => number().and_then(|n| accounts().remove(n).map_err(failed)),
        "login.start" => accounts().login_start().map_err(failed),
        "login.finish" => text("login_id").and_then(|login| {
            let code = text("code")?;
            let activate = params
                .get("activate")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            accounts()
                .login_finish(&login, &code, activate)
                .map(restart_agents_if_changed)
                .map_err(failed)
        }),
        other => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    };
    Some(
        match result {
            Ok(result) => json!({ "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}

fn settings_path() -> std::path::PathBuf {
    accounts().paths().store.join("auto-switch.json")
}

fn settings_reply() -> Value {
    let (s, configured) = autoswitch::load(&settings_path());
    json!({ "enabled": s.enabled, "order": s.order, "excluded": s.excluded, "configured": configured })
}

fn set_settings(params: &Value) -> Result<Value, String> {
    let (mut s, _) = autoswitch::load(&settings_path());
    if let Some(on) = params.get("enabled").and_then(Value::as_bool) {
        s.enabled = on;
    }
    let emails = |key: &str| -> Option<Vec<String>> {
        Some(
            params
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        )
    };
    if let Some(order) = emails("order") {
        s.order = order;
    }
    if let Some(excluded) = emails("excluded") {
        s.excluded = excluded;
    }
    autoswitch::save(&settings_path(), &s.normalized())?;
    Ok(settings_reply())
}

/// The last auto-switch decision, and when its 2-minute pause ends.
struct Last {
    at: Option<Instant>,
    event: Value,
}

fn last() -> std::sync::MutexGuard<'static, Last> {
    static LAST: Mutex<Last> = Mutex::new(Last {
        at: None,
        event: Value::Null,
    });
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_switched(mut list: Value) -> Value {
    let event = last().event.clone();
    if !event.is_null() {
        list["switched"] = event;
    }
    list
}

const CHECK_EVERY: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_secs(120);

static TRIGGER: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();

/// A session's stream reported the plan's limit: check now (or after the
/// pause), even if the usage figures do not show it yet.
pub(crate) fn limit_reached() {
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(());
    }
}

/// Starts this server's AUTO-SWITCH check (deck-server only).
pub(crate) fn start_auto_switch() {
    let (tx, rx) = mpsc::channel();
    if TRIGGER.set(Mutex::new(tx)).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let mut forced = false;
        loop {
            let pause_left = last()
                .at
                .map(|at| PAUSE.saturating_sub(at.elapsed()))
                .filter(|d| !d.is_zero());
            let wait = match (forced, pause_left) {
                (true, Some(left)) => left,
                _ => CHECK_EVERY,
            };
            match rx.recv_timeout(wait) {
                Ok(()) => forced = true,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while rx.try_recv().is_ok() {
                forced = true;
            }
            let paused = last().at.is_some_and(|at| at.elapsed() < PAUSE);
            if paused {
                continue;
            }
            check(forced);
            forced = false;
        }
    });
}

fn now_ms() -> u64 {
    deck_accounts::now_ms()
}

/// One AUTO-SWITCH decision.
fn check(forced: bool) {
    let (s, _) = autoswitch::load(&settings_path());
    if !s.enabled {
        return;
    }
    let Ok(list) = accounts().list() else {
        return;
    };
    if list.get("signedIn").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if !forced && !autoswitch::active_exhausted(&list) {
        return;
    }
    let from = autoswitch::active_email(&list);
    let reason = if forced {
        "a session reported the limit"
    } else {
        "usage at the limit"
    };
    let event = match autoswitch::next_account(&list, &s, forced) {
        Some(n) => {
            let continued = crate::api::agent::continue_cut_turns();
            match accounts().switch(n) {
                Ok(changed) => {
                    // The pause after a switch: only a switch that happened starts it.
                    last().at = Some(Instant::now());
                    restart_agents_if_changed(changed);
                    json!({ "at_ms": now_ms(), "from": from, "to": autoswitch::email_of(&list, n),
                        "reason": reason, "continued": continued, "wait_until": null })
                }
                Err(err) => {
                    crate::api::agent::forget_continues();
                    tracing::warn!(%err, "auto-switch failed");
                    return;
                }
            }
        }
        None => json!({ "at_ms": now_ms(), "from": from, "to": null, "reason": reason,
            "continued": 0, "wait_until": autoswitch::earliest_reset(&list, &s) }),
    };
    let mut l = last();
    // Still nothing free, as before: the same decision, not a new one.
    let same = |k: &str| l.event.get(k) == event.get(k);
    if event["to"].is_null() && same("to") && same("from") && same("wait_until") {
        return;
    }
    tracing::info!(%event, "auto-switch");
    l.event = event;
}

fn restart_agents_if_changed(changed: deck_accounts::Changed) -> Value {
    if changed.live_changed {
        crate::api::agent::restart_all();
    }
    changed.result
}
