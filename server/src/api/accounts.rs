//! `deck.accounts.*`: the Claude Code accounts of this server's machine
//! (`server/crates/deck-accounts`), for Deck's ACCOUNTS panel, its account
//! badge and the sign-in card of a chat.
//!
//! Answered on the API thread before the typed request is parsed, like
//! `deck.agent.*`, so Herdr's method set and schema stay as they are.
//!
//! * `deck.accounts.list` → `{schemaVersion, managed, signedIn,
//!   activeAccountNumber, accounts: [{number, email, organizationName,
//!   active, usageStatus, usage, usageAt, lastGoodUsage}]}` (the shape
//!   of `cswap list --json`, and when the figures were read);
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
//! AUTO-SWITCH runs here, not in Deck, and once per machine, constructs
//! included (`deck_accounts::autoswitch` decides and switches): every 30 s,
//! at an account's reset, when a list Deck asked for calls for it, and at
//! once when a session's stream reports the plan's limit
//! ([`limit_reached`]). At the limit it goes to the next allowed account
//! with room; while the active account has room, only back to one higher in
//! the order that is shown to have room again. After every change of the
//! login, the user's too, nothing is switched for 2 minutes. The last
//! decision is the list's `switched` (`{at_ms, from, to, reason, returned,
//! continued, wait_until}`; `returned` = back up the order, no limit was
//! reached; `to: null` = no account had room, sessions wait until
//! `wait_until`): the `deck.accounts.switched` event connected Decks pick up
//! with the list.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_accounts::autoswitch::{self, AutoSwitch, Decision, Reason};
use deck_accounts::{now_ms, Accounts, Curl};
use serde_json::{json, Value};

const PREFIX: &str = "deck.accounts.";

fn accounts() -> &'static Accounts<Curl> {
    static ACCOUNTS: OnceLock<Accounts<Curl>> = OnceLock::new();
    ACCOUNTS.get_or_init(|| {
        let store = crate::config::config_dir().join("accounts");
        Accounts::new(deck_accounts::Paths::from_env(store), Curl::default())
    })
}

fn auto() -> &'static AutoSwitch {
    static AUTO: OnceLock<AutoSwitch> = OnceLock::new();
    AUTO.get_or_init(|| AutoSwitch::new(&accounts().paths().store))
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
        "list" => accounts()
            .list()
            .inspect(|list| {
                // Fresh figures: no need to wait for the next check.
                if auto().due(list, now_ms()) {
                    wake();
                }
            })
            .map(with_switched)
            .map_err(failed),
        "switch" => number().and_then(|n| {
            accounts()
                .switch(n)
                .map(chosen_by_user)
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
                .map(chosen_by_user)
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

fn settings_reply() -> Value {
    let (s, configured) = autoswitch::load(&auto().settings_path());
    json!({ "enabled": s.enabled, "order": s.order, "excluded": s.excluded, "configured": configured })
}

fn set_settings(params: &Value) -> Result<Value, String> {
    let (mut s, _) = autoswitch::load(&auto().settings_path());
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
    autoswitch::save(&auto().settings_path(), &s.normalized())?;
    Ok(settings_reply())
}

/// The last auto-switch decision.
fn last() -> std::sync::MutexGuard<'static, Value> {
    static LAST: Mutex<Value> = Mutex::new(Value::Null);
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_switched(mut list: Value) -> Value {
    let event = last().clone();
    if !event.is_null() {
        list["switched"] = event;
    }
    list
}

static TRIGGER: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();

/// Asks for a check now.
fn wake() {
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(());
    }
}

/// A session's stream reported the plan's limit (`until_ms`: its reset, if
/// said): check now (or after the pause), even if the usage figures do not
/// show it yet.
pub(crate) fn limit_reached(until_ms: Option<u64>) {
    auto().limit(now_ms(), until_ms);
    wake();
}

/// The account new calls of Claude run on.
pub(crate) fn active() -> Option<String> {
    auto().active()
}

/// A construct's call that started on account `on` was refused at the plan's
/// limit: the same switch as for a session, awaited, since the bot must know
/// when to try again. `None`: soon, on another account.
pub(crate) fn call_refused(on: Option<String>, until_ms: Option<u64>) -> Option<u64> {
    if active() == on {
        auto().limit(now_ms(), until_ms);
        check();
    }
    if active() != on {
        return None;
    }
    // In the pause the switch may still come right after it.
    auto().paused_until(now_ms()).or(until_ms)
}

/// Starts this server's AUTO-SWITCH check (deck-server only).
pub(crate) fn start_auto_switch() {
    let (tx, rx) = mpsc::channel();
    if TRIGGER.set(Mutex::new(tx)).is_err() {
        return;
    }
    std::thread::spawn(move || loop {
        // At once after a start: a reset may have passed meanwhile.
        check();
        let wait = Duration::from_millis(auto().next_check_in(now_ms()));
        if rx.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        while rx.try_recv().is_ok() {}
    });
}

/// One AUTO-SWITCH decision.
fn check() {
    let (decision, changed) = match auto().check(accounts(), now_ms()) {
        Ok(done) => done,
        Err(err) => {
            tracing::warn!(%err, "auto-switch failed");
            return;
        }
    };
    let mut continued = 0;
    if let Some(changed) = changed {
        // Back up the order no limit was reached: no turn was cut.
        let returned = matches!(&decision, Decision::Move(m) if m.reason == Reason::Return);
        if !returned {
            continued = crate::api::agent::continue_cut_turns();
        }
        if changed.live_changed {
            crate::api::agent::login_changed(true);
        }
    }
    let Some(event) = decision.event(now_ms(), continued) else {
        return;
    };
    let mut last = last();
    // Still nothing free, as before: the same decision, not a new one.
    let same = |k: &str| last.get(k) == event.get(k);
    if event["to"].is_null() && same("to") && same("from") && same("wait_until") {
        return;
    }
    tracing::info!(%event, "auto-switch");
    *last = event;
}

/// The user changed the login: agents start again under it, and AUTO-SWITCH
/// takes note at once, so its pause counts from now.
fn chosen_by_user(changed: deck_accounts::Changed) -> Value {
    if changed.live_changed {
        crate::api::agent::login_changed(false);
        wake();
    }
    changed.result
}
