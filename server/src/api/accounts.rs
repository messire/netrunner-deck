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

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_accounts::autoswitch::{self, AutoSwitch};
use deck_accounts::provider_accounts::{self, Account, ProviderAccounts};
use deck_accounts::slots::{self, Slots};
use deck_accounts::{now_ms, Accounts, Curl};
use deck_agent::provider::{self, catalog, codex, gemini, Ask, Probe, ProbeEnv, Ran};
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};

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

/// Codex' accounts, each in a folder of its own.
pub(crate) fn codex_slots() -> &'static Slots {
    static SLOTS: OnceLock<Slots> = OnceLock::new();
    SLOTS.get_or_init(|| {
        let program = slots::Codex {
            program: Box::new(|| program(provider::CODEX, "codex")),
        };
        Slots::codex(&accounts().paths().store, Box::new(program))
    })
}

/// The program of a provider: the one the user named, else `name` on the PATH.
pub(crate) fn program(provider: &str, name: &str) -> PathBuf {
    let file = crate::config::config_dir().join("providers.json");
    let file: Option<catalog::File> = std::fs::read(file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok());
    let named = file.and_then(|f| f.providers.get(provider)?.program.clone());
    named.unwrap_or_else(|| {
        // What npm installs on Windows is a `.cmd`, which is not found by its bare name.
        let names = match cfg!(windows) {
            true => vec![format!("{name}.exe"), format!("{name}.cmd")],
            false => vec![name.to_string()],
        };
        let path = std::env::var_os("PATH").unwrap_or_default();
        let all = std::env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n)));
        let found = all.into_iter().find(|p| p.is_file());
        found.unwrap_or_else(|| name.into())
    })
}

/// Antigravity keeps one login for the user of the machine and does not name
/// it, so Google has one account here, whoever it is: never two, and no work
/// under a data class.
const GOOGLE: &str = "gemini:machine";
const GOOGLE_LOGIN: &str =
    "Google's login is the one of this machine's user: run `agy login` or `agy logout` there";

/// That account as the last look showed it; `None`: no look, or no program.
fn google() -> std::sync::MutexGuard<'static, Option<Account>> {
    static GOOGLE: Mutex<Option<Account>> = Mutex::new(None);
    GOOGLE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The accounts of every provider here, Claude's among them.
pub(crate) fn provider_accounts() -> Result<Vec<Account>, String> {
    let mut all = provider_accounts::claude(accounts(), auto(), now_ms())?;
    all.extend(codex_slots().list()?);
    all.extend(google().clone());
    Ok(all)
}

/// The account a program names by its e-mail, by the id that stands in
/// policies; `None`: not known, or two have it.
pub(crate) fn account_id(provider: &str, email: &str) -> Option<String> {
    match provider {
        provider::CLAUDE => accounts().id_of(email),
        provider::CODEX => codex_slots().id_of(email),
        provider::GEMINI => Some(GOOGLE.into()),
        _ => None,
    }
}

/// Runs a provider's program for a look, with the login in that folder.
pub(crate) type Run<'a> = &'a dyn Fn(&Ask, Option<&Path>) -> Result<Ran, String>;

/// A look at the program of a provider whose accounts are kept here; what it
/// shows of each account is kept. The answer is that of the account new
/// sessions take.
pub(crate) fn look(provider: &str, program: &Path, run: Run) -> Option<Probe> {
    let probe = |home: Option<PathBuf>| {
        let run = |ask: &Ask| run(ask, home.as_deref());
        codex::look(&ProbeEnv {
            program: program.into(),
            home: home.clone(),
            now_ms: now_ms(),
            run: &run,
        })
    };
    match provider {
        provider::CODEX => {}
        provider::GEMINI => return Some(look_at_google(program, run)),
        _ => return None,
    }
    Some(look_at_slots(codex_slots(), probe))
}

/// `probe`: a look at the program with the login in that folder.
fn look_at_slots(
    slots: &Slots,
    probe: impl Fn(Option<PathBuf>) -> (Probe, Option<codex::Limits>),
) -> Probe {
    let active = slots.active();
    let mut shown = None;
    for account in slots.list().unwrap_or_default() {
        let is_active = active.as_ref() == Some(&account.id);
        if !account.signed_in {
            continue;
        }
        let (mut probe, limits) = probe(slots.home(&account.id));
        let own = |login: &String| login.eq_ignore_ascii_case(&account.title);
        if probe.signed_in == provider::Able::Yes && !probe.login.as_ref().is_some_and(own) {
            probe.signed_in = provider::Able::No {
                why: "another account is signed in there: sign in again".into(),
            };
        }
        let noted = match (&probe.signed_in, &limits) {
            // Not found out: what was seen before stands.
            (provider::Able::Unknown, _) => Ok(()),
            (provider::Able::Yes, Some(limits)) => slots.seen(&account.id, seen_of(&probe, limits)),
            // Its limits were not told: what is known of them stands.
            (able, _) => {
                let signed_in = *able == provider::Able::Yes;
                // The words are the same on both sides.
                probe.billing = serde_json::from_value(json!(account.billing)).unwrap_or_default();
                probe.limit = serde_json::from_value(json!(account.limit)).unwrap_or_default();
                probe.billing_why = account.billing_why.clone();
                slots.seen_login(&account.id, signed_in, probe.at_ms)
            }
        };
        if let Err(err) = noted {
            tracing::warn!(%err, "a provider's account cannot be noted");
        }
        if is_active {
            shown = Some(probe);
        }
    }
    shown.unwrap_or_else(|| {
        let mut none = probe(None).0;
        if none.installed {
            none.signed_in = provider::Able::No {
                why: "no account of it is signed in here".into(),
            };
        }
        none
    })
}

fn look_at_google(program: &Path, run: Run) -> Probe {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let settings = home.map(|h| Path::new(&h).join(gemini::SETTINGS));
    // One that is there and cannot be read is not the same as none.
    let settings = settings.and_then(|f| match std::fs::read_to_string(f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        read => Some(read.unwrap_or_default()),
    });
    let env = ProbeEnv {
        program: program.into(),
        home: None,
        now_ms: now_ms(),
        run: &|ask: &Ask| run(ask, None),
    };
    let probe = gemini::look(&env, settings.as_deref());
    *google() = probe.installed.then(|| google_of(&probe));
    probe
}

fn google_of(probe: &Probe) -> Account {
    let seen = seen_of(probe, &codex::Limits::default());
    Account {
        id: GOOGLE.into(),
        provider: provider::GEMINI.into(),
        title: "Google".into(),
        plan: None,
        active: true,
        signed_in: seen.signed_in,
        billing: seen.billing,
        billing_why: seen.billing_why,
        limit: seen.limit,
        windows: seen.windows,
        at_ms: seen.at_ms,
    }
}

fn seen_of(probe: &Probe, limits: &codex::Limits) -> slots::Seen {
    use provider_accounts::{Billing, Limit, Window};
    slots::Seen {
        signed_in: probe.signed_in == provider::Able::Yes,
        plan: limits.plan().map(str::to_string),
        billing: match probe.billing {
            provider::Billing::Confirmed => Billing::Confirmed,
            provider::Billing::Local => Billing::Local,
            provider::Billing::Unknown => Billing::Unknown,
            provider::Billing::Refused => Billing::Refused,
        },
        billing_why: probe.billing_why.clone(),
        limit: match probe.limit {
            provider::Limit::HasRoom => Limit::HasRoom,
            provider::Limit::UsedUp { until_ms } => Limit::UsedUp { until_ms },
            provider::Limit::NotKnown => Limit::NotKnown,
        },
        windows: limits
            .windows()
            .iter()
            .map(|w| Window {
                name: w.name(),
                used: Some(w.used),
                until_ms: w.until_ms,
            })
            .collect(),
        at_ms: Some(probe.at_ms),
    }
}

/// A session on this account of another provider than Claude was refused at its
/// limit; Claude's go to [`limit_reached`].
pub(crate) fn provider_limit(account: &str, until_ms: Option<u64>) {
    if account == GOOGLE {
        // (Until the next look: when it is over it does not say.)
        if let Some(google) = google().as_mut() {
            google.limit = provider_accounts::Limit::UsedUp { until_ms };
        }
        return;
    }
    if let Err(err) = codex_slots().used_up(account, until_ms) {
        tracing::warn!(%err, "a provider's limit cannot be noted");
    }
}

/// `f` ends the programs that may not work under the account it is given,
/// before the machine's login becomes that account; if it fails, the login
/// stays. It must not ask for the accounts: they are locked meanwhile.
pub(crate) fn before_login_changes(f: fn(&str) -> Result<(), String>) {
    accounts().before_login_changes(Box::new(f));
}

static NEWS: OnceLock<fn()> = OnceLock::new();

/// `f` is called once when another account became the login or one can be used
/// again (a reset, a sign-in), whoever did it: what waits for an account looks
/// again. Without it nothing is asked beyond AUTO-SWITCH's own needs.
#[allow(dead_code)] // The tasks' track sets it.
pub(crate) fn on_news(f: fn()) {
    let _ = NEWS.set(f);
    wake();
}

fn tell_news() {
    static LAST: Mutex<Vec<Account>> = Mutex::new(Vec::new());
    let Some(tell) = NEWS.get() else { return };
    let Ok(now) = provider_accounts() else { return };
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let news = provider_accounts::news(&last, &now);
    *last = now;
    drop(last);
    if news {
        tell();
    }
}

/// `deck.providers.accounts`, `.signin.*` and `.signout`.
pub(crate) fn provider_method(method: &str, params: &Value) -> Result<Value, Refused> {
    let text = |key: &str| {
        let value = params.get(key).and_then(Value::as_str);
        value.ok_or_else(|| ("invalid_params", format!("{key} is required")))
    };
    let failed = |e: String| ("accounts_error", e);
    let list = || {
        let accounts = provider_accounts().map_err(failed)?;
        Ok(json!(provider_accounts::List { accounts }))
    };
    match method {
        "accounts" => list(),
        "signin.start" => match text("provider")? {
            provider::CODEX => {
                let account = params.get("account").and_then(Value::as_str);
                codex_slots()
                    .sign_in(account)
                    .map(|at| json!(at))
                    .map_err(failed)
            }
            // Its code is pasted into the program, and the login is the whole user's.
            provider::GEMINI => Err(("unsupported", GOOGLE_LOGIN.into())),
            other => Err(("invalid_params", format!("{other} is not signed in here"))),
        },
        "signin.status" => {
            let at = codex_slots().signing_in(text("job")?).map_err(failed)?;
            // A new account is news for what waits for one.
            if at.state == provider_accounts::At::Done {
                wake();
            }
            Ok(json!(at))
        }
        "signin.cancel" => {
            codex_slots().cancel(text("job")?).map_err(failed)?;
            Ok(json!({ "ok": true }))
        }
        "signout" => {
            let account = text("account")?;
            if account == GOOGLE {
                return Err(("unsupported", GOOGLE_LOGIN.into()));
            }
            codex_slots().sign_out(account).map_err(failed)?;
            list()
        }
        other => Err(unknown("deck.providers.", other)),
    }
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
    // Nobody goes on for those that the limit cut: their tasks may, elsewhere.
    let nowhere = match &decision {
        autoswitch::Decision::Stuck { until_ms, .. } => Some(*until_ms),
        autoswitch::Decision::Stay if !autoswitch::load(&auto().settings_path()).0.enabled => {
            Some(None)
        }
        _ => None,
    };
    if let Some(until_ms) = nowhere {
        crate::api::agent::no_account(until_ms);
    }
    tell_news();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_is_one_account_that_is_not_signed_in_or_out_here() {
        let ran = |code, out: &str| Ran {
            code: Some(code),
            out: out.into(),
            err: String::new(),
        };
        let run = |ask: &Ask, home: Option<&Path>| {
            assert!(home.is_none());
            Ok(match ask.args[0].as_str() {
                "--version" => ran(0, "agy 1.6.5"),
                "login" => ran(1, ""),
                _ => ran(0, ""),
            })
        };
        let of = |all: Vec<Account>| all.into_iter().filter(|a| a.id == GOOGLE).count();
        for _ in 0..2 {
            assert!(
                look(provider::GEMINI, Path::new("agy"), &run)
                    .unwrap()
                    .installed
            );
            assert_eq!(of(google().clone().into_iter().collect()), 1);
        }
        assert!(!google().as_ref().unwrap().signed_in);
        provider_limit(GOOGLE, None);
        let limit = google().as_ref().unwrap().limit.clone();
        assert_eq!(limit, provider_accounts::Limit::UsedUp { until_ms: None });
        let no = |method, params| provider_method(method, &params).unwrap_err().0;
        assert_eq!(
            no("signin.start", json!({ "provider": "gemini" })),
            "unsupported"
        );
        assert_eq!(no("signout", json!({ "account": GOOGLE })), "unsupported");
        let gone = |_: &Ask, _: Option<&Path>| Err("not found".to_string());
        look(provider::GEMINI, Path::new("agy"), &gone).unwrap();
        assert!(google().is_none());
    }

    /// Signs in as whom it was told, at once.
    struct Program(&'static str);
    struct Talk(&'static str, PathBuf, Vec<String>);

    impl slots::Program for Program {
        fn open(&self, home: &Path) -> Result<Box<dyn slots::Talk>, String> {
            Ok(Box::new(Talk(self.0, home.into(), Vec::new())))
        }
    }

    impl slots::Talk for Talk {
        fn send(&mut self, line: &str) -> Result<(), String> {
            let v: Value = serde_json::from_str(line).unwrap();
            if v["id"].is_null() {
                return Ok(());
            }
            let account = json!({ "type": "chatgpt", "email": self.0 });
            let result = json!({ "loginId": "l", "account": account });
            if v["method"] == "account/login/start" {
                std::fs::write(self.1.join("auth.json"), "{}").unwrap();
                let params = json!({ "loginId": "l", "success": true });
                let done = json!({ "method": "account/login/completed", "params": params });
                self.2.push(done.to_string());
            }
            self.2
                .push(json!({ "id": v["id"], "result": result }).to_string());
            Ok(())
        }
        fn next(&mut self, _: Duration) -> Result<Option<String>, String> {
            Ok(self.2.pop())
        }
    }

    #[test]
    fn a_look_keeps_what_it_was_not_told_and_knows_its_own_account() {
        use provider_accounts::{At, Billing, Limit};
        let root = std::env::temp_dir().join(format!("deck-look-{}", std::process::id()));
        let slots = Slots::codex(&root, Box::new(Program("one@example.com")));
        let job = slots.sign_in(None).unwrap().job;
        let state = || slots.signing_in(&job).unwrap().state;
        while matches!(state(), At::Starting | At::Open) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(state(), At::Done);
        let id = slots.active().unwrap();
        let until_ms = Some(now_ms() + 3_600_000);
        let full = slots::Seen {
            signed_in: true,
            billing: Billing::Confirmed,
            limit: Limit::UsedUp { until_ms },
            ..Default::default()
        };
        slots.seen(&id, full).unwrap();
        let of = |login: &'static str, limits: Option<codex::Limits>| {
            move |_: Option<PathBuf>| {
                let probe = Probe {
                    installed: true,
                    signed_in: provider::Able::Yes,
                    login: Some(login.into()),
                    limit: limits.as_ref().map(|l| l.limit()).unwrap_or_default(),
                    ..Probe::default()
                };
                (probe, limits.clone())
            }
        };
        let account = || slots.list().unwrap().remove(0);

        // It said who, and nothing of the limits.
        let shown = look_at_slots(&slots, of("One@example.com", None));
        assert_eq!(shown.limit, provider::Limit::UsedUp { until_ms });
        assert_eq!(shown.billing, provider::Billing::Confirmed);
        assert_eq!(account().limit, Limit::UsedUp { until_ms });
        assert_eq!(account().billing, Billing::Confirmed);

        // It said so: there is room.
        let mut limits = codex::Limits::default();
        limits.take(&json!({ "primary": { "usedPercent": 5.0 } }));
        look_at_slots(&slots, of("one@example.com", Some(limits.clone())));
        assert_eq!(account().limit, Limit::HasRoom);

        // Somebody else's login in the folder is none.
        let shown = look_at_slots(&slots, of("two@example.com", Some(limits)));
        assert!(matches!(shown.signed_in, provider::Able::No { .. }));
        assert!(!account().signed_in && slots.active().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
