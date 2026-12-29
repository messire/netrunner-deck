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
//! runs under the new account; one made outside this server (another server
//! of this user, `claude` itself) is seen by the next check.
//!
//! AUTO-SWITCH runs here, not in Deck, for the whole machine, constructs
//! included (`deck_accounts::autoswitch` decides and switches; several
//! servers of one user share its state): every 30 s, at an account's reset,
//! and at once when a session's stream reports the plan's limit
//! ([`limit_reached`]). At the limit it goes to the next allowed account
//! with room; while the active account has room, only back to one higher in
//! the order the user set that is shown to have room again. After every
//! change of the login, the user's too, nothing is switched for 2 minutes.
//! The last decision is the list's `switched` (`{at_ms, from, to, reason,
//! returned, continued, wait_until}`; `returned` = back up the order, no
//! limit was reached; `to: null` = no account had room, sessions wait until
//! `wait_until`, in ms): the `deck.accounts.switched` event connected Decks
//! pick up with the list.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_accounts::autoswitch::{self, AutoSwitch};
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
        "list" => accounts().list().map(with_switched).map_err(failed),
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

/// A limit a session's stream reported: the account, and until when.
type Limit = (String, Option<u64>);

static TRIGGER: OnceLock<Mutex<mpsc::Sender<Option<Limit>>>> = OnceLock::new();

/// Asks for a check now.
fn wake() {
    if let Some(tx) = TRIGGER.get() {
        let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(None);
    }
}

/// As [`limit_reached`], for whoever cannot wait for the file it is noted in.
pub(crate) fn note_limit(account: String, until_ms: Option<u64>) {
    match TRIGGER.get() {
        Some(tx) => {
            let tx = tx.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = tx.send(Some((account, until_ms)));
        }
        None => limit_reached(&account, until_ms),
    }
}

/// The email of the account a `claude` that starts now runs on.
pub(crate) fn login_email() -> Option<String> {
    accounts().login_email()
}

/// The accounts of this machine: the id of each and its email.
pub(crate) fn identities() -> Vec<(String, String)> {
    accounts().identities()
}

/// A session whose `claude` started on `account` was refused at the plan's
/// limit (`until_ms`: the reset of that account's 5-hour or weekly window, if
/// said): check now (or after the pause), even if the usage figures do not
/// show it yet.
pub(crate) fn limit_reached(account: &str, until_ms: Option<u64>) {
    set_limit(account, until_ms);
    wake();
}

fn set_limit(account: &str, until_ms: Option<u64>) {
    if let Err(err) = auto().limit(accounts(), account, now_ms(), until_ms) {
        tracing::warn!(%err, "auto-switch cannot note a limit");
    }
}

/// A construct's call that started on `account` was refused at the plan's
/// limit: the same switch as for a session, awaited, since the bot must know
/// when to try again: `None` = soon, on another account; else after the pause
/// or at `until_ms`, that limit's reset (`account_reset`: the same, if it is
/// the whole account's).
pub(crate) fn call_refused(
    account: Option<String>,
    account_reset: Option<u64>,
    until_ms: Option<u64>,
) -> Option<u64> {
    if let Some(account) = &account {
        limit_reached(account, account_reset);
        check();
    }
    if login_email() != account {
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
    let note = |limit: Option<Limit>| {
        if let Some((account, until_ms)) = limit {
            set_limit(&account, until_ms);
        }
    };
    let spawned = crate::thread_spawn::spawn_named("deck-auto-switch", move || loop {
        // At once after a start: a reset may have passed meanwhile.
        check();
        let wait = Duration::from_millis(auto().next_check_in(now_ms()));
        match rx.recv_timeout(wait) {
            Ok(limit) => note(limit),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        rx.try_iter().for_each(note);
    });
    if let Err(err) = spawned {
        tracing::error!(%err, "AUTO-SWITCH does not run");
    }
}

/// One AUTO-SWITCH decision.
fn check() {
    let (decision, _) = match auto().check(accounts(), now_ms) {
        Ok(done) => done,
        Err(err) => {
            tracing::warn!(%err, "auto-switch failed");
            return;
        }
    };
    let continued = tell_agents();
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

/// The login this server's agents were last told of.
static TOLD: Mutex<Option<String>> = Mutex::new(None);

/// Tells the agents of a login that is new since the last time: AUTO-SWITCH
/// changed it here or in another server of this user, or somebody did with
/// `claude`. Returns how many cut turns go on.
fn tell_agents() -> usize {
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((login, by_auto_switch)) = auto().login() else {
        return 0;
    };
    let before = told.replace(login.clone());
    if before.is_none_or(|before| before == login) {
        return 0;
    }
    crate::api::agent::login_changed(by_auto_switch)
}

/// The user changed the login: agents start again under it, and AUTO-SWITCH
/// takes note at once, so its pause counts from now.
fn chosen_by_user(changed: deck_accounts::Changed) -> Value {
    if changed.live_changed {
        // Told here, not by the next check: a new sign-in to the same account
        // counts too.
        let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
        *told = autoswitch::active_email(&changed.result);
        if let Err(err) = auto().changed_by_user(accounts(), now_ms()) {
            tracing::warn!(%err, "auto-switch cannot note the new login");
        }
        crate::api::agent::login_changed(false);
        drop(told);
        wake();
    }
    changed.result
}
