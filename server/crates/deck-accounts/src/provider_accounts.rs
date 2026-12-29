//! Accounts of the providers beside Claude: slots, sign-in, billing, limits
//! (ADR 0018). Claude's stay in [`crate::Accounts`]; here they are only shown,
//! as `claude:<uuid>`.
//!
//! The words of [`Billing`] and [`Limit`] are those of
//! `deck_agent::provider`, which this crate does not know; the samples in
//! `server/fixtures/orch` hold both to the same ones.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::autoswitch::AutoSwitch;
use crate::{Accounts, Http};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    Confirmed,
    Local,
    #[default]
    Unknown,
    Refused,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Limit {
    HasRoom,
    UsedUp {
        until_ms: Option<u64>,
    },
    #[default]
    NotKnown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// `<provider>:<uuid>`: the only name of it in ledger, tasks and usage.
    pub id: String,
    pub provider: String,
    /// Its e-mail or name, for the user's screen alone.
    pub title: String,
    pub plan: Option<String>,
    /// The one its provider's new sessions take.
    pub active: bool,
    pub signed_in: bool,
    pub billing: Billing,
    pub billing_why: Option<String>,
    pub limit: Limit,
    pub windows: Vec<Window>,
    /// When the figures were read.
    pub at_ms: Option<u64>,
}

/// One window of a plan's limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub name: String,
    /// 0 to 100.
    pub used: Option<f64>,
    pub until_ms: Option<u64>,
}

/// The reply of `deck.providers.accounts` and `.signout`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub accounts: Vec<Account>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    #[default]
    Starting,
    /// The user opens `url`, and types `code` where one is shown.
    Open,
    Done,
    Failed,
    Expired,
}

/// A sign-in that goes on: the reply of `deck.providers.signin.*`. The program
/// itself does it, in the slot's own folder; no token comes past here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignIn {
    pub job: String,
    pub provider: String,
    pub state: At,
    pub url: Option<String>,
    pub code: Option<String>,
    pub until_ms: Option<u64>,
    /// When it is done.
    pub account: Option<String>,
    pub why: Option<String>,
}

/// Claude's accounts as those of a provider: each is `confirmed`, as ever, and
/// what is not known of its limit is said to be not known.
pub fn claude<H: Http>(
    accounts: &Accounts<H>,
    auto: &AutoSwitch,
    now: u64,
) -> Result<Vec<Account>, String> {
    let list = accounts.list_at(now)?;
    let plans: HashMap<u32, (String, Option<String>)> = accounts.identities()?;
    let limits = auto.limits(&list, now);
    let shown = list["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(limits);
    Ok(shown
        .filter_map(|(a, limit)| {
            let (uuid, plan) = plans.get(&(a["number"].as_u64()? as u32))?;
            let status = a["usageStatus"].as_str().unwrap_or_default();
            let active = a["active"] == true;
            Some(Account {
                id: format!("claude:{uuid}"),
                provider: "claude".into(),
                title: a["email"].as_str().unwrap_or_default().into(),
                plan: plan.clone(),
                active,
                // The login in use is refreshed by Claude Code itself.
                signed_in: !(status.contains("relogin") || (status.contains("expired") && !active)),
                billing: Billing::Confirmed,
                billing_why: Some("extra usage: not known".into()),
                limit,
                windows: windows(a),
                at_ms: a["usageAt"].as_u64(),
            })
        })
        .collect())
}

fn windows(a: &Value) -> Vec<Window> {
    let usage = crate::autoswitch::usage(a);
    let window = |name: &str, w: &Value| Window {
        name: name.into(),
        used: w["pct"].as_f64(),
        until_ms: w["resetsAt"].as_str().and_then(crate::reset_due_ms),
    };
    let own = [("fiveHour", "5 h"), ("sevenDay", "7 d")];
    let own = own
        .iter()
        .filter_map(|(key, name)| Some(window(name, usage.get(key)?)));
    let scoped = usage["scoped"].as_array().into_iter().flatten();
    own.chain(scoped.map(|w| window(w["name"].as_str().unwrap_or_default(), w)))
        .collect()
}

/// Is there something new for work that waits for an account: another login in
/// use, or an account that has just become of use (signed in, or its limit is
/// over)? Said once: the same accounts again are no news.
pub fn news(before: &[Account], now: &[Account]) -> bool {
    let of_use = |a: &Account| a.signed_in && !matches!(a.limit, Limit::UsedUp { .. });
    now.iter().any(|a| {
        let old = before.iter().find(|b| b.id == a.id);
        (of_use(a) && !old.is_some_and(of_use)) || (a.active && !old.is_some_and(|b| b.active))
    })
}

/// The boundary to the accounts of one provider.
pub trait ProviderAccounts: Send + Sync {
    fn list(&self) -> Result<Vec<Account>, String>;
    /// `account`: sign in to that slot again; `None`: a new one.
    fn sign_in(&self, account: Option<&str>) -> Result<SignIn, String>;
    fn signing_in(&self, job: &str) -> Result<SignIn, String>;
    fn cancel(&self, job: &str) -> Result<(), String>;
    fn sign_out(&self, account: &str) -> Result<(), String>;
}

/// Accounts in memory; a sign-in is done the second time it is asked about.
#[derive(Default)]
pub struct FakeAccounts {
    pub accounts: Mutex<Vec<Account>>,
    jobs: Mutex<Vec<SignIn>>,
}

impl ProviderAccounts for FakeAccounts {
    fn list(&self) -> Result<Vec<Account>, String> {
        Ok(self.accounts.lock().map_err(|e| e.to_string())?.clone())
    }
    fn sign_in(&self, account: Option<&str>) -> Result<SignIn, String> {
        let mut jobs = self.jobs.lock().map_err(|e| e.to_string())?;
        let new = format!("demo:{}", jobs.len() + 1);
        let job = SignIn {
            job: format!("job-{}", jobs.len() + 1),
            provider: "demo".into(),
            state: At::Open,
            url: Some("https://example.com/device".into()),
            code: Some("ABCD-1234".into()),
            account: Some(account.unwrap_or(&new).into()),
            ..Default::default()
        };
        jobs.push(job.clone());
        Ok(SignIn {
            account: None,
            ..job
        })
    }
    fn signing_in(&self, job: &str) -> Result<SignIn, String> {
        let mut jobs = self.jobs.lock().map_err(|e| e.to_string())?;
        let job = jobs.iter_mut().find(|j| j.job == job);
        let job = job.ok_or("no such sign-in")?;
        if job.state == At::Open {
            job.state = At::Done;
            let mut all = self.accounts.lock().map_err(|e| e.to_string())?;
            let id = job.account.clone().unwrap_or_default();
            all.retain(|a| a.id != id);
            all.push(Account {
                id,
                provider: "demo".into(),
                title: "demo@example.com".into(),
                signed_in: true,
                billing: Billing::Local,
                limit: Limit::HasRoom,
                ..Default::default()
            });
        }
        Ok(job.clone())
    }
    fn cancel(&self, job: &str) -> Result<(), String> {
        let mut jobs = self.jobs.lock().map_err(|e| e.to_string())?;
        jobs.retain(|j| j.job != job);
        Ok(())
    }
    fn sign_out(&self, account: &str) -> Result<(), String> {
        let mut all = self.accounts.lock().map_err(|e| e.to_string())?;
        for a in all.iter_mut().filter(|a| a.id == account) {
            a.signed_in = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;

    fn same<T: Serialize + DeserializeOwned>(sample: &str) {
        let v: Value = serde_json::from_str(sample).unwrap();
        let read: T = serde_json::from_value(v["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), v["result"]);
    }

    #[test]
    fn the_samples_are_what_the_types_say() {
        same::<List>(include_str!(
            "../../../fixtures/orch/deck.providers.accounts.json"
        ));
        same::<SignIn>(include_str!(
            "../../../fixtures/orch/deck.providers.signin.start.json"
        ));
        same::<SignIn>(include_str!(
            "../../../fixtures/orch/deck.providers.signin.status.json"
        ));
        same::<List>(include_str!(
            "../../../fixtures/orch/deck.providers.signout.json"
        ));
    }

    #[test]
    fn a_reset_and_a_new_login_are_news_once() {
        let account = |id: &str, active, limit| Account {
            id: id.into(),
            active,
            signed_in: true,
            limit,
            ..Account::default()
        };
        let full = || Limit::UsedUp { until_ms: Some(9) };
        let before = [
            account("claude:a", true, full()),
            account("codex:b", false, full()),
        ];
        assert!(!news(&before, &before));
        // Over, though nobody has looked yet; the look that follows is no news.
        let reset = [
            before[0].clone(),
            account("codex:b", false, Limit::NotKnown),
        ];
        let looked = [before[0].clone(), account("codex:b", false, Limit::HasRoom)];
        assert!(news(&before, &reset) && !news(&reset, &looked));
        assert!(!news(&looked, &before), "used up again");
        let mut moved = before.clone();
        (moved[0].active, moved[1].active) = (false, true);
        assert!(news(&before, &moved));
        // After a restart what is of use is told once.
        assert!(news(&[], &looked) && !news(&[], &[account("x", false, full())]));
    }

    #[test]
    fn the_fake_signs_in_and_out() {
        let fake = FakeAccounts::default();
        let job = fake.sign_in(None).unwrap();
        assert_eq!(job.state, At::Open);
        let id = fake.signing_in(&job.job).unwrap().account.unwrap();
        assert!(fake.list().unwrap()[0].signed_in);
        fake.sign_out(&id).unwrap();
        assert!(!fake.list().unwrap()[0].signed_in);
    }
}
