//! AUTO-SWITCH of one machine (ADR 0007): the machine works under the first
//! account of the user's order that has room.
//!
//! * The active account is at its 5-hour or weekly limit, or a session said
//!   so: the login moves to the next account in the order that is not taken
//!   out and is not known to be full.
//! * The active account still has room: the login moves only up the order the
//!   user set, and only to an account that is shown to have room again
//!   ([`has_room`]). That its reset time has passed shows nothing by itself,
//!   nor do old figures or an error. Accounts not in that order are equal
//!   among each other: no reason to move between them.
//!
//! An account a session was refused on is left alone for a while
//! ([`Refused`]). After every change of the login, the user's too, nothing is
//! switched for [`PAUSE_MS`]; then the order counts again, also against an
//! account the user chose by hand.
//!
//! The settings live next to the accounts store (`<store>/auto-switch.json`),
//! and so does all that must be known later (`auto-switch-state.json`:
//! [`Auto`]). Several servers of one user share that store, so nothing of it
//! is kept in memory: it is read again under a file lock each time.
//! [`decide`] is a pure function of them, `Accounts::list` and the time;
//! [`AutoSwitch`] carries it out, one decision at a time on the machine. All
//! times are the wall clock's, so they hold over a sleep and a restart.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::provider_accounts::Limit;
use crate::{lock_file, reset_due_ms, resets, usage_ttl, Accounts, Changed, Http};

/// At or above this use (percent) an account counts as at its limit.
pub const LIMIT_PCT: f64 = 99.5;
/// After a change of the login nothing is switched for this long.
pub const PAUSE_MS: u64 = 120_000;
/// How often the accounts are looked at when nothing else calls for it.
pub const CHECK_EVERY_MS: u64 = 30_000;
/// How long a refusal counts at first when no reset of the 5-hour or weekly
/// window came with it (a burst, one model's limit); see [`Refused::wait`].
const SHORT_MS: u64 = 10 * 60_000;
/// The longest such wait.
const LONGEST_MS: u64 = 2 * 3_600_000;
/// Refusals further apart than this have nothing to do with each other.
const FORGET_MS: u64 = 5 * 3_600_000;
/// A time this far ahead is another thread's or server's, a moment newer
/// than ours, or a clock put right; further ahead the clock was set back.
const AHEAD_MS: u64 = 5 * 60_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Emails in the order to switch to; accounts not listed come after.
    #[serde(default)]
    pub order: Vec<String>,
    /// Emails auto-switch never switches to.
    #[serde(default)]
    pub excluded: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            order: Vec::new(),
            excluded: Vec::new(),
        }
    }
}

impl Settings {
    /// Emails lower-cased, blanks and repeats dropped.
    pub fn normalized(mut self) -> Settings {
        let clean = |list: Vec<String>| {
            let mut out: Vec<String> = Vec::new();
            for e in list {
                let e = e.trim().to_lowercase();
                if !e.is_empty() && !out.contains(&e) {
                    out.push(e);
                }
            }
            out
        };
        self.order = clean(self.order);
        self.excluded = clean(self.excluded);
        self
    }
}

/// The settings in `path`, and whether the file exists (a server that was
/// never configured takes Deck's local settings once). One that is there and
/// cannot be read is an error: the default would switch on what the user may
/// have switched off, to accounts he may have taken out.
pub fn load(path: &Path) -> Result<(Settings, bool), String> {
    let err = |e: String| format!("{}: {e}", path.display());
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Settings>(&text)
            .map(|s| (s.normalized(), true))
            .map_err(|e| err(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Settings::default(), false)),
        Err(e) => Err(err(e.to_string())),
    }
}

pub fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn email(a: &Value) -> String {
    a.get("email")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase()
}

pub(crate) fn usage(a: &Value) -> &Value {
    match a.get("usage") {
        Some(u) if u.is_object() => u,
        _ => a.get("lastGoodUsage").unwrap_or(&Value::Null),
    }
}

/// The windows of these figures that are used up.
fn full_windows(usage: &Value) -> impl Iterator<Item = &Value> {
    let windows = ["fiveHour", "sevenDay"].into_iter();
    windows.filter_map(|w| usage.get(w)).filter(|w| {
        let pct = w.get("pct").and_then(Value::as_f64);
        pct.is_some_and(|pct| pct >= LIMIT_PCT)
    })
}

/// These figures show the 5-hour or the weekly window used up.
pub(crate) fn full(usage: &Value) -> bool {
    full_windows(usage).next().is_some()
}

/// The account (an entry of `Accounts::list`) used up its 5-hour or weekly limit.
pub fn exhausted(a: &Value) -> bool {
    full(usage(a))
}

fn is_active(a: &Value) -> bool {
    a.get("active").and_then(Value::as_bool) == Some(true)
}

fn accounts_of(list: &Value) -> &[Value] {
    let accounts = list.get("accounts").and_then(Value::as_array);
    accounts.map(Vec::as_slice).unwrap_or_default()
}

fn number(a: &Value) -> Option<u32> {
    a.get("number")?.as_u64()?.try_into().ok()
}

/// When the figures shown were read, if the endpoint gave them just now: not
/// an error, and not older than an inactive account's figures get, with one
/// check to spare.
fn read_at(a: &Value, now: u64) -> Option<u64> {
    let oldest = usage_ttl(false).as_millis() as u64 + CHECK_EVERY_MS;
    let at = a.get("usageAt").and_then(Value::as_u64)?;
    let ok = a.get("usageStatus").and_then(Value::as_str) == Some("ok")
        && a.get("usage").is_some_and(Value::is_object);
    (ok && at <= now + AHEAD_MS && now.saturating_sub(at) <= oldest).then_some(at)
}

/// Fresh figures show room in both windows. A window that is not there is
/// not known to have any.
fn has_room(a: &Value, now: u64) -> bool {
    let known = |w: &str| {
        usage(a)
            .pointer(&format!("/{w}/pct"))
            .is_some_and(Value::is_number)
    };
    read_at(a, now).is_some() && known("fiveHour") && known("sevenDay") && !exhausted(a)
}

fn usable(a: &Value) -> bool {
    let status = a.get("usageStatus").and_then(Value::as_str).unwrap_or("");
    !(status.contains("relogin") || status.contains("expired"))
}

/// In three words how much room the account (an entry of a list) has. Old
/// figures show no room, and a full window whose reset has passed shows
/// nothing any more.
fn limit_of(a: &Value, auto: &Auto, now: u64) -> Limit {
    let due = |w: &Value| w.get("resetsAt")?.as_str().and_then(reset_due_ms);
    let full: Vec<Option<u64>> = full_windows(usage(a)).map(due).collect();
    let full = full.into_iter().filter(|at| at.is_none_or(|at| at > now));
    let barred = auto.barred(a).map(|r| r.until_ms);
    let over = barred.flatten().is_some_and(|at| at <= now);
    let until: Vec<Option<u64>> = full.chain(barred.filter(|_| !over)).collect();
    if !until.is_empty() {
        let until: Option<Vec<u64>> = until.into_iter().collect();
        return Limit::UsedUp {
            until_ms: until.and_then(|all| all.into_iter().max()),
        };
    }
    match has_room(a, now) && !over {
        true => Limit::HasRoom,
        false => Limit::NotKnown,
    }
}

/// The account's place in the order the user set; those not in it share the
/// last one.
fn rank(a: &Value, order: &[String]) -> usize {
    let at = order.iter().position(|e| *e == email(a));
    at.unwrap_or(order.len())
}

/// The accounts of a list in the user's order (unlisted ones after, as listed).
pub fn ordered<'a>(accounts: &'a [Value], order: &[String]) -> Vec<&'a Value> {
    let mut list: Vec<&Value> = accounts.iter().collect();
    list.sort_by_key(|a| rank(a, order));
    list
}

/// A session was refused on this account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Refused {
    at_ms: u64,
    /// The reset of the account's 5-hour or weekly window, as the session
    /// said. It is over then, once figures read after it show room.
    until_ms: Option<u64>,
    /// Figures read since then showed the account at its limit: the next ones
    /// with room mean that it was reset, whatever the time.
    #[serde(default)]
    seen_full: bool,
    /// How many times it refused again after it had been tried again.
    #[serde(default)]
    again: u32,
    /// It may be used: the wait is over, or it became the login once more.
    /// Kept to know the next refusal for a repeated one.
    #[serde(default)]
    lifted: bool,
}

impl Refused {
    /// How long it is left alone at least: twice as long each time, so
    /// accounts that keep refusing are not gone round.
    fn wait(&self) -> u64 {
        (SHORT_MS << self.again.min(8)).min(LONGEST_MS)
    }

    fn until(&self) -> u64 {
        self.until_ms.unwrap_or(self.at_ms + self.wait())
    }
}

/// What AUTO-SWITCH remembers between its checks.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Auto {
    /// The account last known to be the login.
    active: Option<String>,
    /// When the login last changed.
    changed_ms: Option<u64>,
    /// AUTO-SWITCH changed it, not the user.
    by_auto: bool,
    /// Emails of the accounts sessions were refused on.
    refused: BTreeMap<String, Refused>,
}

impl Auto {
    /// A session that runs on the account `email` was refused; `until_ms`:
    /// the reset of its 5-hour or weekly window, if said.
    fn limit(&mut self, email: &str, now: u64, until_ms: Option<u64>) {
        let before = self.refused.get(email);
        let named = before.filter(|r| !r.lifted).and_then(|r| r.until_ms);
        let refused = Refused {
            at_ms: now,
            until_ms: until_ms.or(named).filter(|at| *at > now),
            seen_full: false,
            again: before.map_or(0, |r| r.again + u32::from(r.lifted)),
            lifted: false,
        };
        self.refused.insert(email.to_string(), refused);
    }

    /// The login is `email`; if that is new, somebody else changed it (the
    /// user, in Deck or with `claude`).
    fn login(&mut self, email: Option<String>, now: u64) {
        let Some(email) = email else { return };
        if self.active.as_ref().is_some_and(|a| *a != email) {
            self.changed(&email, now, false);
        }
        self.active = Some(email);
    }

    /// Takes in a new list: refusals that are over.
    fn observe(&mut self, list: &Value, now: u64) {
        self.refused.retain(|email, r| {
            let accounts = accounts_of(list);
            let Some(a) = accounts.iter().find(|a| self::email(a) == *email) else {
                return false;
            };
            if r.at_ms > now + AHEAD_MS {
                // The clock was set back.
                (r.at_ms, r.until_ms) = (now, None);
            }
            if r.lifted {
                return now.saturating_sub(r.at_ms) < FORGET_MS;
            }
            if let Some(at) = read_at(a, now).filter(|at| *at > r.at_ms) {
                if exhausted(a) {
                    r.seen_full = true;
                } else if r.seen_full || r.until_ms.is_some_and(|until| at >= until) {
                    return false;
                }
            }
            // Nothing says when it ends: try again after the wait.
            r.lifted = r.until_ms.is_none() && !r.seen_full && now >= r.until();
            true
        });
    }

    /// The login is `email` now. An old refusal of that account no longer
    /// counts, whoever chose it.
    fn changed(&mut self, email: &str, now: u64, by_auto: bool) {
        self.active = Some(email.to_string());
        self.changed_ms = Some(now);
        self.by_auto = by_auto;
        if let Some(r) = self.refused.get_mut(email) {
            r.lifted = true;
        }
    }

    /// When the pause after the last change ends, while it lasts.
    fn paused_until(&self, now: u64) -> Option<u64> {
        let at = self.changed_ms.filter(|at| *at <= now + AHEAD_MS)?;
        Some(at + PAUSE_MS).filter(|end| *end > now)
    }

    /// The refusal that keeps this account out, if there is one.
    fn barred(&self, a: &Value) -> Option<&Refused> {
        self.refused.get(&email(a)).filter(|r| !r.lifted)
    }

    /// Barred, but figures read after [`Refused::wait`] show room: better than
    /// to wait when nothing else is left.
    fn worth_a_try(&self, a: &Value, now: u64) -> bool {
        self.barred(a).is_some_and(|r| {
            has_room(a, now) && read_at(a, now).is_some_and(|at| at >= r.at_ms + r.wait())
        })
    }
}

/// Why the login moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reason {
    /// A session was refused on the active account.
    Reported,
    /// The active account's figures are at the limit.
    Exhausted,
    /// An account higher in the order has room again.
    Return,
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Reason::Reported => "a session reported the limit",
            Reason::Exhausted => "usage at the limit",
            Reason::Return => "an account higher in the order has room again",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub from: u32,
    pub from_email: String,
    pub to: u32,
    pub to_email: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// The login is where it belongs, or nothing may be switched now.
    Stay,
    Move(Move),
    /// The active account has no room and no other one is left; `until_ms`:
    /// when the first of them is reset, if known.
    Stuck {
        from_email: String,
        reason: Reason,
        until_ms: Option<u64>,
    },
}

/// Which account the machine should work under.
pub fn decide(list: &Value, s: &Settings, auto: &Auto, now: u64) -> Decision {
    let signed_out = list.get("signedIn").and_then(Value::as_bool) == Some(false);
    let accounts = accounts_of(list);
    let Some(active) = accounts.iter().find(|a| is_active(a)) else {
        return Decision::Stay;
    };
    if !s.enabled || signed_out || auto.paused_until(now).is_some() {
        return Decision::Stay;
    }
    let barred = |a: &Value| auto.barred(a).is_some();
    let order = ordered(accounts, &s.order);
    let others = || {
        let others = order.iter().copied().filter(|a| !is_active(a));
        others.filter(|a| !s.excluded.contains(&email(a)))
    };
    let (reason, to) = if barred(active) || exhausted(active) {
        let reason = if barred(active) {
            Reason::Reported
        } else {
            Reason::Exhausted
        };
        // Figures that are not there do not speak against an account here:
        // the active one cannot go on, and trying is better than waiting.
        let next = others().find(|a| !barred(a) && !exhausted(a) && usable(a));
        let last_resort = || others().find(|a| auto.worth_a_try(a, now));
        (reason, next.or_else(last_resort))
    } else {
        let mine = rank(active, &s.order);
        let mut higher = others().filter(|a| rank(a, &s.order) < mine);
        let back = higher.find(|a| !barred(a) && has_room(a, now));
        if back.is_none() {
            return Decision::Stay;
        }
        (Reason::Return, back)
    };
    match (
        number(active),
        to.and_then(|a| Some((number(a)?, email(a)))),
    ) {
        (Some(from), Some((to, to_email))) => Decision::Move(Move {
            from,
            from_email: email(active),
            to,
            to_email,
            reason,
        }),
        _ => Decision::Stuck {
            from_email: email(active),
            reason,
            until_ms: earliest_reset(list, s, auto),
        },
    }
}

/// The earliest time an allowed account without room gets some again: when
/// sessions can go on if nothing is free.
fn earliest_reset(list: &Value, s: &Settings, auto: &Auto) -> Option<u64> {
    accounts_of(list)
        .iter()
        .filter(|a| is_active(a) || !s.excluded.contains(&email(a)))
        .filter_map(|a| {
            let full = full_windows(usage(a))
                .filter_map(|w| w.get("resetsAt")?.as_str().and_then(reset_due_ms));
            full.chain(auto.barred(a).map(Refused::until)).max()
        })
        .min()
}

impl Decision {
    /// The list's `switched`; `None` when there is nothing to tell. `returned`
    /// marks a move back up the order, where no limit was reached;
    /// `wait_until` is in ms.
    pub fn event(&self, now: u64, continued: usize) -> Option<Value> {
        match self {
            Decision::Stay => None,
            Decision::Move(m) => Some(json!({
                "at_ms": now, "from": m.from_email, "to": m.to_email, "reason": m.reason.text(),
                "returned": m.reason == Reason::Return, "continued": continued, "wait_until": null,
            })),
            Decision::Stuck {
                from_email,
                reason,
                until_ms,
            } => Some(json!({
                "at_ms": now, "from": from_email, "to": null, "reason": reason.text(),
                "returned": false, "continued": 0,
                "wait_until": until_ms,
            })),
        }
    }
}

/// AUTO-SWITCH of a machine. Each server of a user has one, over the same
/// store.
pub struct AutoSwitch {
    /// The accounts store.
    store: PathBuf,
    /// The next reset an account waits for, as of the last check (ms; 0: none).
    reset_ms: AtomicU64,
}

impl AutoSwitch {
    /// With what the last run, or another server, left in `store`.
    pub fn new(store: &Path) -> AutoSwitch {
        AutoSwitch {
            store: store.to_path_buf(),
            reset_ms: AtomicU64::new(0),
        }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.store.join("auto-switch.json")
    }

    /// Is it on? An error, when its settings cannot be read: then nothing is
    /// switched either.
    pub fn is_on(&self) -> Result<bool, String> {
        Ok(load(&self.settings_path())?.0.enabled)
    }

    /// `deck.accounts.autoswitch.get`.
    pub fn settings_reply(&self) -> Result<Value, String> {
        let (s, configured) = load(&self.settings_path())?;
        Ok(
            json!({ "enabled": s.enabled, "order": s.order, "excluded": s.excluded, "configured": configured }),
        )
    }

    /// `deck.accounts.autoswitch.set`: what `params` does not name stays.
    pub fn set_settings(&self, params: &Value) -> Result<Value, String> {
        let (mut s, _) = load(&self.settings_path())?;
        if let Some(on) = params.get("enabled").and_then(Value::as_bool) {
            s.enabled = on;
        }
        let emails = |key: &str| -> Option<Vec<String>> {
            let all = params.get(key)?.as_array()?.iter();
            Some(all.filter_map(Value::as_str).map(str::to_string).collect())
        };
        if let Some(order) = emails("order") {
            s.order = order;
        }
        if let Some(excluded) = emails("excluded") {
            s.excluded = excluded;
        }
        save(&self.settings_path(), &s.normalized())?;
        self.settings_reply()
    }

    fn state_path(&self) -> PathBuf {
        self.store.join("auto-switch-state.json")
    }

    /// The state as it is now; one that cannot be read is a new one.
    fn state(&self) -> Auto {
        let saved = crate::read_json(&self.state_path()).ok().flatten();
        saved
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    /// Changes the state, for every server of this store.
    fn change(&self, f: impl FnOnce(&mut Auto)) -> Result<Auto, String> {
        let _lock = lock_file(&self.store.join("auto-switch-state.lock"))?;
        let mut state = self.state();
        let before = state.clone();
        f(&mut state);
        if state != before {
            let value = serde_json::to_value(&state).map_err(|e| e.to_string())?;
            crate::write_json(&self.state_path(), &value, false)?;
        }
        Ok(state)
    }

    /// The account last known to be the login, and whether AUTO-SWITCH made
    /// it so.
    pub fn login(&self) -> Option<(String, bool)> {
        let state = self.state();
        Some((state.active?, state.by_auto))
    }

    pub fn paused_until(&self, now: u64) -> Option<u64> {
        self.state().paused_until(now)
    }

    /// How much room each account of `list` has, refusals of sessions
    /// counted in.
    pub(crate) fn limits(&self, list: &Value, now: u64) -> Vec<Limit> {
        let state = self.state();
        let accounts = accounts_of(list).iter();
        accounts.map(|a| limit_of(a, &state, now)).collect()
    }

    /// How long until the next check: at an account's reset and at the end of
    /// the pause, and never longer than [`CHECK_EVERY_MS`]. A machine that
    /// slept checks at most that long after it woke.
    pub fn next_check_in(&self, now: u64) -> u64 {
        [
            Some(self.reset_ms.load(Ordering::Relaxed)),
            self.paused_until(now),
        ]
        .into_iter()
        .flatten()
        .filter(|at| *at > now)
        .map(|at| at - now)
        .fold(CHECK_EVERY_MS, u64::min)
    }

    /// The login may have been changed by the user: takes note.
    pub fn changed_by_user<H: Http>(&self, accounts: &Accounts<H>, now: u64) -> Result<(), String> {
        self.change(|a| a.login(accounts.login_email(), now))?;
        Ok(())
    }

    /// A session was refused: `email` is the account its `claude` started on,
    /// `until_ms` the reset of that account's 5-hour or weekly window, if
    /// said. The next check acts on it.
    pub fn limit<H: Http>(
        &self,
        accounts: &Accounts<H>,
        email: &str,
        now: u64,
        until_ms: Option<u64>,
    ) -> Result<(), String> {
        self.change(|a| {
            // A new login no check has seen yet came before this refusal.
            a.login(accounts.login_email(), now);
            a.limit(&email.to_lowercase(), now, until_ms);
        })?;
        Ok(())
    }

    /// One decision, carried out; with a move also what it changed. The facts
    /// are asked again under the lock of the login right before it changes:
    /// is the account it was made for still the active one, do the settings
    /// still say the same, was nothing reported meanwhile that speaks
    /// against it. `clock` is read when it is needed: this waits for other
    /// checks and for the network.
    pub fn check<H: Http>(
        &self,
        accounts: &Accounts<H>,
        clock: impl Fn() -> u64,
    ) -> Result<(Decision, Option<Changed>), String> {
        let _one = lock_file(&self.store.join("auto-switch.lock"))?;
        if !self.is_on().unwrap_or(false) {
            // Nothing is asked, but a refusal still counts for whom it hit.
            self.changed_by_user(accounts, clock())?;
            return Ok((Decision::Stay, None));
        }
        let list = accounts.list_at(clock())?;
        let now = clock();
        let auto = self.change(|a| {
            // Read anew: if the login changed while the figures came, that is
            // a change with its pause, and the list's word on it is old.
            a.login(accounts.login_email(), now);
            a.observe(&list, now);
        })?;
        let reset = accounts_of(&list).iter().flat_map(|a| resets(usage(a)));
        let next = reset.filter(|at| *at > now).min();
        self.reset_ms.store(next.unwrap_or(0), Ordering::Relaxed);
        let decide = |auto: &Auto| match load(&self.settings_path()) {
            Ok((settings, _)) => decide(&list, &settings, auto, now),
            Err(_) => Decision::Stay,
        };
        let decision = decide(&auto);
        let Decision::Move(m) = &decision else {
            return Ok((decision, None));
        };
        let still = |active| active == Some(m.from) && decide(&self.state()) == decision;
        let Some(changed) = accounts.switch_if(m.to, now, still)? else {
            return Ok((Decision::Stay, None));
        };
        // Not said to have failed: the login did change. The next check would
        // take it for the user's choice, with the same pause.
        let _ = self.change(|a| a.changed(&m.to_email, clock(), true));
        Ok((decision, Some(changed)))
    }
}

/// The email of the active account in a list.
pub fn active_email(list: &Value) -> Option<String> {
    accounts_of(list).iter().find(|a| is_active(a)).map(email)
}

#[cfg(test)]
mod tests;
