//! Accounts of the providers beside Claude: slots, sign-in, billing, limits
//! (ADR 0018). Claude's stay in [`crate::Accounts`]; here they are only shown,
//! as `claude:<uuid>`.
//!
//! The words of [`Billing`] and [`Limit`] are those of
//! `deck_agent::provider`, which this crate does not know; the samples in
//! `server/fixtures/orch` hold both to the same ones.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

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
    use serde_json::Value;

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
