//! AUTO-SWITCH of one machine (ADR 0007): when the active account reaches
//! its 5-hour or weekly limit, deck-server switches the machine's login to
//! the next account in the user's order that is not taken out and still has
//! room. The settings live next to the accounts store
//! (`<store>/auto-switch.json`); the decision is a pure function of them and
//! `Accounts::list`.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// At or above this use (percent) an account counts as at its limit.
pub const LIMIT_PCT: f64 = 99.5;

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

/// The account number to switch to: the active one is at its limit (or
/// `forced`, the stream said so) and another allowed one has room.
pub fn next_account(list: &Value, s: &Settings, forced: bool) -> Option<u32> {
    if !s.enabled {
        return None;
    }
    let accounts = list.get("accounts")?.as_array()?;
    let active = accounts
        .iter()
        .find(|a| a.get("active").and_then(Value::as_bool) == Some(true))?;
    if !forced && !exhausted(active) {
        return None;
    }
    ordered(accounts, &s.order)
        .into_iter()
        .find(|a| {
            a.get("active").and_then(Value::as_bool) != Some(true)
                && !s.excluded.contains(&email(a))
                && !exhausted(a)
                && usable(a)
        })
        .and_then(|a| a.get("number")?.as_u64())
        .map(|n| n as u32)
}

/// The active account is at its limit by the usage figures.
pub fn active_exhausted(list: &Value) -> bool {
    list.get("accounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|a| a.get("active").and_then(Value::as_bool) == Some(true) && exhausted(a))
}

/// The earliest time (RFC 3339, as the list has it) an exhausted, allowed
/// account gets room again: when sessions can go on if nothing is free.
pub fn earliest_reset(list: &Value, s: &Settings) -> Option<String> {
    let accounts = list.get("accounts")?.as_array()?;
    accounts
        .iter()
        .filter(|a| {
            a.get("active").and_then(Value::as_bool) == Some(true)
                || !s.excluded.contains(&email(a))
        })
        .filter_map(|a| {
            let u = usage(a);
            ["fiveHour", "sevenDay"]
                .iter()
                .filter(|w| {
                    u.pointer(&format!("/{w}/pct"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                        >= LIMIT_PCT
                })
                .filter_map(|w| u.pointer(&format!("/{w}/resetsAt")).and_then(Value::as_str))
                .filter_map(|at| crate::parse_rfc3339(at).map(|t| (t, at.to_string())))
                .max()
        })
        .min()
        .map(|(_, at)| at)
}

/// The email of account `number` in a list.
pub fn email_of(list: &Value, number: u32) -> Option<String> {
    list.get("accounts")?
        .as_array()?
        .iter()
        .find(|a| a.get("number").and_then(Value::as_u64) == Some(number as u64))
        .map(email)
}

/// The email of the active account in a list.
pub fn active_email(list: &Value) -> Option<String> {
    list.get("accounts")?
        .as_array()?
        .iter()
        .find(|a| a.get("active").and_then(Value::as_bool) == Some(true))
        .map(email)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn acc(number: u32, email: &str, active: bool, five: f64, week: f64) -> Value {
        json!({ "number": number, "email": email, "active": active, "usageStatus": "ok",
            "usage": { "fiveHour": { "pct": five, "resetsAt": format!("2099-01-01T0{number}:00:00+00:00") },
                       "sevenDay": { "pct": week } } })
    }
    fn list(accounts: Vec<Value>) -> Value {
        json!({ "accounts": accounts })
    }

    #[test]
    fn stays_while_the_active_account_has_room() {
        let l = list(vec![
            acc(1, "a@x", true, 80.0, 0.0),
            acc(2, "b@x", false, 0.0, 0.0),
        ]);
        assert_eq!(next_account(&l, &Settings::default(), false), None);
        assert_eq!(
            next_account(&l, &Settings::default(), true),
            Some(2),
            "the stream said limit"
        );
    }

    #[test]
    fn moves_to_the_next_account_with_room() {
        let l = list(vec![
            acc(1, "a@x", true, 100.0, 0.0),
            acc(2, "b@x", false, 100.0, 0.0),
            acc(3, "c@x", false, 10.0, 0.0),
        ]);
        assert_eq!(next_account(&l, &Settings::default(), false), Some(3));
        let weekly = list(vec![
            acc(1, "a@x", true, 10.0, 100.0),
            acc(2, "b@x", false, 0.0, 0.0),
        ]);
        assert_eq!(next_account(&weekly, &Settings::default(), false), Some(2));
    }

    #[test]
    fn follows_the_order_and_skips_excluded_and_broken_accounts() {
        let mut broken = acc(4, "d@x", false, 0.0, 0.0);
        broken["usageStatus"] = json!("relogin");
        let l = list(vec![
            acc(1, "a@x", true, 100.0, 0.0),
            acc(2, "b@x", false, 0.0, 0.0),
            acc(3, "c@x", false, 0.0, 0.0),
            broken,
        ]);
        let s = |order: &[&str], excluded: &[&str]| Settings {
            enabled: true,
            order: order.iter().map(|e| e.to_string()).collect(),
            excluded: excluded.iter().map(|e| e.to_string()).collect(),
        };
        assert_eq!(
            next_account(&l, &s(&["d@x", "c@x", "b@x"], &[]), false),
            Some(3)
        );
        assert_eq!(
            next_account(&l, &s(&["c@x", "b@x"], &["c@x"]), false),
            Some(2)
        );
        assert_eq!(next_account(&l, &s(&[], &["b@x", "c@x"]), false), None);
        let off = Settings {
            enabled: false,
            ..Settings::default()
        };
        assert_eq!(next_account(&l, &off, true), None);
    }

    #[test]
    fn earliest_reset_when_nothing_is_free() {
        let l = list(vec![
            acc(1, "a@x", true, 100.0, 0.0),
            acc(2, "b@x", false, 100.0, 0.0),
        ]);
        assert!(active_exhausted(&l));
        assert_eq!(next_account(&l, &Settings::default(), false), None);
        assert_eq!(
            earliest_reset(&l, &Settings::default()).as_deref(),
            Some("2099-01-01T01:00:00+00:00")
        );
    }

    #[test]
    fn the_active_account_is_checked_within_30_s() {
        assert_eq!(crate::usage_ttl(true), std::time::Duration::from_secs(30));
        assert!(crate::usage_ttl(false) >= crate::usage_ttl(true));
    }

    #[test]
    fn settings_round_trip_and_normalize() {
        let dir = std::env::temp_dir().join(format!(
            "deck-autoswitch-{}-{}",
            std::process::id(),
            crate::now_ms()
        ));
        let path = dir.join("auto-switch.json");
        assert_eq!(load(&path), (Settings::default(), false));
        let s = Settings {
            enabled: false,
            order: vec![" B@X ".into(), "b@x".into(), "a@x".into()],
            excluded: vec!["".into()],
        };
        save(&path, &s.normalized()).unwrap();
        let (back, exists) = load(&path);
        assert!(exists);
        assert_eq!(
            back,
            Settings {
                enabled: false,
                order: vec!["b@x".into(), "a@x".into()],
                excluded: vec![]
            }
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
