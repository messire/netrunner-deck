//! What is known about each subscription account beyond one session's
//! buffered stream: the user's word that usage credits are off, and the
//! billing signals any session of the account reported (usage credits on,
//! paid usage, the limit reached and its reset). Durable, so a signal is
//! not forgotten when the stream that carried it is trimmed or the server
//! restarts, and per account, so a limit reached in one session holds the
//! account's other sessions too.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::billing::Signal;
use crate::store::{Entry, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LedgerEntry {
    /// The user confirmed (`off: true`) or withdrew that usage credits are
    /// off for the account.
    Ack { identity: String, off: bool },
    /// A session of the account reported this.
    Signal {
        identity: String,
        pane: String,
        signal: Signal,
    },
    /// The user says the reached limit is over (when the agent gave no
    /// reset time and no session said so since).
    LimitCleared { identity: String },
}

impl Entry for LedgerEntry {}

/// The account's standing, folded from the ledger.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    /// Confirmed off by the user, and no signal since said otherwise.
    pub credits_confirmed_off: bool,
    /// A session reported usage credits on since the last confirmation.
    pub credits_on: bool,
    /// Reasons that refuse automation until the user acts.
    pub refused: Vec<String>,
    /// The limit is reached: `Some(reset)`, reset unknown when `None`.
    pub limit: Option<Option<u64>>,
}

pub struct Ledger {
    store: Store<LedgerEntry>,
}

impl Ledger {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        Ok(Ledger {
            store: Store::open_or_create(dir, "ledger")?,
        })
    }

    pub fn is_poisoned(&self) -> bool {
        self.store.is_poisoned()
    }

    pub fn append(&mut self, entry: LedgerEntry) -> Result<(), StoreError> {
        self.store.append(entry).map(|_| ())
    }

    /// Records `signal` unless it changes nothing (a repeated `allowed`).
    pub fn signal(&mut self, identity: &str, pane: &str, signal: Signal) -> Result<(), StoreError> {
        let before = self.fold(identity);
        let mut after = before.clone();
        apply_signal(&mut after, &signal, crate::store::now_ms());
        if after == before {
            return Ok(());
        }
        self.append(LedgerEntry::Signal {
            identity: identity.into(),
            pane: pane.into(),
            signal,
        })
    }

    fn fold(&self, identity: &str) -> Fold {
        let mut f = Fold::default();
        for r in self.store.records() {
            match &r.entry {
                LedgerEntry::Ack { identity: i, off } if i == identity => {
                    f.confirmed_off = *off;
                    if *off {
                        // The user turned them off after what was seen.
                        f.credits_on = false;
                        f.paid = None;
                    }
                }
                LedgerEntry::Signal {
                    identity: i,
                    signal,
                    ..
                } if i == identity => apply_signal(&mut f, signal, r.at_ms),
                LedgerEntry::LimitCleared { identity: i } if i == identity => f.limit = None,
                _ => {}
            }
        }
        f
    }

    /// The account's standing at `now_ms`. A limit whose reset time passed
    /// no longer holds: the next turn is checked by the agent again.
    pub fn standing(&self, identity: &str, now_ms: u64) -> Standing {
        let f = self.fold(identity);
        let mut refused = Vec::new();
        if f.credits_on {
            refused.push("a session of this account reported usage credits on: turn them off in the account's usage settings, then confirm again".into());
        }
        if let Some(p) = f.paid {
            refused.push(format!("{p}; confirm again once usage credits are off"));
        }
        Standing {
            credits_confirmed_off: f.confirmed_off && !f.credits_on,
            credits_on: f.credits_on,
            refused,
            limit: f.limit.filter(|r| r.is_none_or(|t| now_ms < t)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Fold {
    confirmed_off: bool,
    credits_on: bool,
    paid: Option<String>,
    limit: Option<Option<u64>>,
}

fn apply_signal(f: &mut Fold, s: &Signal, at_ms: u64) {
    match s {
        Signal::CreditsOn => {
            f.credits_on = true;
            f.confirmed_off = false;
        }
        Signal::CreditsOff => f.credits_on = false,
        Signal::Paid { detail } => {
            f.paid = Some(detail.clone());
            f.confirmed_off = false;
        }
        // A signal without a reset time keeps the one already known for
        // the same episode (one not passed when this signal came).
        Signal::Limit { resets_at_ms } => {
            let known = f.limit.flatten().filter(|t| *t > at_ms);
            f.limit = Some(resets_at_ms.or(known));
        }
        Signal::Allowed => f.limit = None,
    }
}
