//! AUTO-SWITCH of one machine (ADR 0007): the machine works under the first
//! account of the user's order that has room.
//!
//! * The active account is at its 5-hour or weekly limit, or a session said
//!   so: the login moves to the next account in the order that is not taken
//!   out and is not known to be full.
//! * The active account still has room: the login moves only up the order,
//!   and only to an account that is shown to have room again ([`has_room`]).
//!   That its reset time has passed shows nothing by itself, nor do old
//!   figures or an error.
//!
//! An account a session was refused on is left alone until figures taken
//! after that show its limit is over ([`Refused`]). After every change of
//! the login, the user's too, nothing is switched for [`PAUSE_MS`]; then the
//! order counts again, also against an account the user chose by hand.
//!
//! The settings live next to the accounts store (`<store>/auto-switch.json`),
//! and so does what a restarted server must still know
//! (`auto-switch-state.json`: [`Auto`]). [`decide`] is a pure function of
//! them, `Accounts::list` and the time; [`AutoSwitch`] carries it out, one
//! decision at a time. All times are the wall clock's, so they hold over a
//! sleep and a restart.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{format_rfc3339, resets, usage_ttl, Accounts, Changed, Http};

/// At or above this use (percent) an account counts as at its limit.
pub const LIMIT_PCT: f64 = 99.5;
/// After a change of the login nothing is switched for this long.
pub const PAUSE_MS: u64 = 120_000;
/// How often the accounts are looked at when nothing else calls for it.
pub const CHECK_EVERY_MS: u64 = 30_000;
/// How long a refusal counts when neither the session nor the figures name a
/// reset: the length of the plan's session window.
const REFUSED_MS: u64 = 5 * 3_600_000;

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
/// never configured takes Deck's local settings once).
pub fn load(path: &Path) -> (Settings, bool) {
    match std::fs::read_to_string(path) {
        Ok(text) => (
            serde_json::from_str::<Settings>(&text)
                .unwrap_or_default()
                .normalized(),
            true,
        ),
        Err(_) => (Settings::default(), false),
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

fn usage(a: &Value) -> &Value {
    match a.get("usage") {
        Some(u) if u.is_object() => u,
        _ => a.get("lastGoodUsage").unwrap_or(&Value::Null),
    }
}

fn pct(a: &Value, window: &str) -> f64 {
    usage(a)
        .pointer(&format!("/{window}/pct"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

/// The account (an entry of `Accounts::list`) used up its 5-hour or weekly limit.
pub fn exhausted(a: &Value) -> bool {
    pct(a, "fiveHour").max(pct(a, "sevenDay")) >= LIMIT_PCT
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
    (ok && at <= now && now - at <= oldest).then_some(at)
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

/// The accounts of a list in the user's order (unlisted ones after, as listed).
pub fn ordered<'a>(accounts: &'a [Value], order: &[String]) -> Vec<&'a Value> {
    let at = |a: &Value| {
        order
            .iter()
            .position(|e| *e == email(a))
            .unwrap_or(order.len())
    };
    let mut list: Vec<(usize, &Value)> = accounts.iter().enumerate().collect();
    list.sort_by_key(|(i, a)| (at(a), *i));
    list.into_iter().map(|(_, a)| a).collect()
}

/// A session was refused on this account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Refused {
    at_ms: u64,
    /// When that limit is over: as the session said, else the soonest reset
    /// the figures name (they may lag behind, or not show the limit at all).
    until_ms: Option<u64>,
    /// Figures taken since then showed the account at its limit: the next
    /// ones with room mean that it was reset, whatever the time.
    #[serde(default)]
    seen_full: bool,
}

/// What AUTO-SWITCH remembers between its checks.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Auto {
    /// The account last known to be the login.
    active: Option<String>,
    /// When the login last changed.
    changed_ms: Option<u64>,
    /// Emails of the accounts sessions were refused on.
    refused: BTreeMap<String, Refused>,
    /// The next reset an account is waiting for.
    #[serde(skip)]
    reset_ms: Option<u64>,
}

impl Auto {
    /// A session on the active account was refused; `until_ms`: its reset,
    /// if said.
    pub fn limit(&mut self, now: u64, until_ms: Option<u64>) {
        // Before the first look at the accounts there is none to blame; that
        // look comes at the server's start.
        let Some(email) = self.active.clone() else {
            return;
        };
        let before = self.refused.get(&email).and_then(|r| r.until_ms);
        let refused = Refused {
            at_ms: now,
            until_ms: until_ms.or(before).filter(|at| *at > now),
            seen_full: false,
        };
        self.refused.insert(email, refused);
    }

    /// Takes in a new list: a login somebody else changed (the user, in Deck
    /// or with `claude`), refusals that are over, resets to come.
    pub fn observe(&mut self, list: &Value, now: u64) {
        if let Some(email) = active_email(list) {
            if self.active.as_ref().is_some_and(|a| *a != email) {
                self.changed(&email, now);
            }
            self.active = Some(email);
        }
        let accounts = accounts_of(list);
        self.refused.retain(|email, r| {
            let Some(a) = accounts.iter().find(|a| self::email(a) == *email) else {
                return false;
            };
            if r.at_ms > now {
                // The clock was set back.
                (r.at_ms, r.until_ms) = (now, None);
            }
            let until = *r.until_ms.get_or_insert_with(|| {
                let named = resets(usage(a)).into_iter().filter(|at| *at > now).min();
                named.unwrap_or(now + REFUSED_MS)
            });
            if read_at(a, now).is_none_or(|at| at <= r.at_ms) {
                return true;
            }
            if exhausted(a) {
                r.seen_full = true;
                return true;
            }
            !r.seen_full && now < until
        });
        self.reset_ms = accounts
            .iter()
            .flat_map(|a| resets(usage(a)))
            .filter(|at| *at > now)
            .min();
    }

    /// The login is `email` now. Whoever chose it: an old refusal of that
    /// account no longer counts.
    fn changed(&mut self, email: &str, now: u64) {
        self.active = Some(email.to_string());
        self.changed_ms = Some(now);
        self.refused.remove(email);
    }

    /// When the pause after the last change ends, while it lasts.
    pub fn paused_until(&self, now: u64) -> Option<u64> {
        // A change "in the future": the clock was set back, no pause.
        let at = self.changed_ms.filter(|at| *at <= now)?;
        Some(at + PAUSE_MS).filter(|end| *end > now)
    }

    /// How long until the next check: at an account's reset and at the end of
    /// the pause, and never longer than [`CHECK_EVERY_MS`]. A machine that
    /// slept checks at most that long after it woke.
    pub fn next_check_in(&self, now: u64) -> u64 {
        [self.reset_ms, self.paused_until(now)]
            .into_iter()
            .flatten()
            .filter(|at| *at > now)
            .map(|at| at - now)
            .fold(CHECK_EVERY_MS, u64::min)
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

/// Which account the machine should work under. The order is the one Deck
/// shows: accounts not listed in the settings come after, as in the list.
pub fn decide(list: &Value, s: &Settings, auto: &Auto, now: u64) -> Decision {
    let signed_out = list.get("signedIn").and_then(Value::as_bool) == Some(false);
    let accounts = accounts_of(list);
    let Some(active) = accounts.iter().find(|a| is_active(a)) else {
        return Decision::Stay;
    };
    if !s.enabled || signed_out || auto.paused_until(now).is_some() {
        return Decision::Stay;
    }
    let refused = |a: &Value| auto.refused.contains_key(&email(a));
    let allowed = |a: &Value| !is_active(a) && !s.excluded.contains(&email(a)) && !refused(a);
    let order = ordered(accounts, &s.order);
    let (reason, to) = if refused(active) || exhausted(active) {
        let reason = if refused(active) {
            Reason::Reported
        } else {
            Reason::Exhausted
        };
        // Figures that are not there do not speak against an account here:
        // the active one cannot go on, and trying is better than waiting.
        let next = order
            .into_iter()
            .find(|a| allowed(a) && !exhausted(a) && usable(a));
        (reason, next)
    } else {
        let higher = order.into_iter().take_while(|a| !is_active(a));
        let back = { higher }.find(|a| allowed(a) && has_room(a, now));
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
            let full = ["fiveHour", "sevenDay"]
                .iter()
                .filter(|w| pct(a, w) >= LIMIT_PCT)
                .filter_map(|w| resets(&json!({ *w: usage(a).get(w) })).pop());
            let refused = auto.refused.get(&email(a)).and_then(|r| r.until_ms);
            full.chain(refused).max()
        })
        .min()
}

impl Decision {
    /// The list's `switched`; `None` when there is nothing to tell. `returned`
    /// marks a move back up the order, where no limit was reached.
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
                "wait_until": until_ms.map(|at| format_rfc3339((at / 1000) as i64)),
            })),
        }
    }
}

/// The one AUTO-SWITCH of a machine.
pub struct AutoSwitch {
    /// The accounts store.
    store: PathBuf,
    state: Mutex<Auto>,
    /// Held for a whole check: they run one after the other.
    checking: Mutex<()>,
}

impl AutoSwitch {
    /// With what the last run left in `store`.
    pub fn new(store: &Path) -> AutoSwitch {
        let auto = AutoSwitch {
            store: store.to_path_buf(),
            state: Mutex::default(),
            checking: Mutex::default(),
        };
        let saved = crate::read_json(&auto.state_path()).ok().flatten();
        *auto.state() = saved
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        auto
    }

    pub fn settings_path(&self) -> PathBuf {
        self.store.join("auto-switch.json")
    }

    fn state_path(&self) -> PathBuf {
        self.store.join("auto-switch-state.json")
    }

    fn state(&self) -> MutexGuard<'_, Auto> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state and keeps it for the next run.
    fn change(&self, f: impl FnOnce(&mut Auto)) -> Auto {
        let mut state = self.state();
        let before = state.clone();
        f(&mut state);
        let mut saved = state.clone();
        saved.reset_ms = before.reset_ms;
        if saved != before {
            // A state that cannot be saved is only forgotten by a restart.
            if let Ok(value) = serde_json::to_value(&*state) {
                let _ = crate::write_json(&self.state_path(), &value, false);
            }
        }
        state.clone()
    }

    /// The account last known to be the login.
    pub fn active(&self) -> Option<String> {
        self.state().active.clone()
    }

    pub fn paused_until(&self, now: u64) -> Option<u64> {
        self.state().paused_until(now)
    }

    pub fn next_check_in(&self, now: u64) -> u64 {
        self.state().next_check_in(now)
    }

    /// See [`Auto::limit`]; the next check acts on it.
    pub fn limit(&self, now: u64, until_ms: Option<u64>) {
        self.change(|a| a.limit(now, until_ms));
    }

    /// A list somebody else asked for gives a reason to switch: worth a check
    /// now. Changes nothing: that list may be older than the last switch.
    pub fn due(&self, list: &Value, now: u64) -> bool {
        let mut auto = self.state().clone();
        auto.observe(list, now);
        let (s, _) = load(&self.settings_path());
        matches!(decide(list, &s, &auto, now), Decision::Move(_))
    }

    /// One decision, carried out; with a move also what it changed. The facts
    /// are asked again under the lock of the login right before it changes:
    /// is the account it was made for still the active one, do the settings
    /// still say the same, was nothing reported meanwhile that speaks
    /// against it.
    pub fn check<H: Http>(
        &self,
        accounts: &Accounts<H>,
        now: u64,
    ) -> Result<(Decision, Option<Changed>), String> {
        let _one = self.checking.lock().unwrap_or_else(PoisonError::into_inner);
        if !load(&self.settings_path()).0.enabled {
            return Ok((Decision::Stay, None));
        }
        let list = accounts.list_at(now)?;
        let auto = self.change(|a| a.observe(&list, now));
        let decide = |auto: &Auto| decide(&list, &load(&self.settings_path()).0, auto, now);
        let decision = decide(&auto);
        let Decision::Move(m) = &decision else {
            return Ok((decision, None));
        };
        let still = |active| active == Some(m.from) && decide(&self.state()) == decision;
        let Some(changed) = accounts.switch_if(m.to, now, still)? else {
            return Ok((Decision::Stay, None));
        };
        self.change(|a| a.changed(&m.to_email, now));
        Ok((decision, Some(changed)))
    }
}

/// The email of the active account in a list.
pub fn active_email(list: &Value) -> Option<String> {
    accounts_of(list).iter().find(|a| is_active(a)).map(email)
}

#[cfg(test)]
mod tests;
