//! One orchestrated turn, journaled: the gate before it, what happened to
//! it, and recovery when the orchestrator stopped while it ran (OR-01).
//!
//! The journal keeps who asked what and how it ended, never the text sent
//! (its length only) and never a secret. An open `started` with no
//! `finished` after a restart is closed as lost: the agent may or may not
//! have done the work, so it is never sent again by itself.

use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{AdapterError, AgentEvent, AgentSession, BillingState, TurnOutcome, TurnUsage};
use crate::store::{Entry, Mark, Record, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEntry {
    /// The gate refused the turn: nothing was sent.
    Refused {
        turn: String,
        pane: String,
        reasons: Vec<String>,
    },
    /// About to send (intent).
    Started {
        turn: String,
        pane: String,
        identity: Option<String>,
        text_chars: usize,
    },
    Finished {
        turn: String,
        outcome: TurnOutcome,
        usage: Option<TurnUsage>,
        foreign_input: bool,
    },
}

impl Entry for TurnEntry {
    fn mark(&self) -> Mark<'_> {
        match self {
            TurnEntry::Started { turn, .. } => Mark::Intent(turn),
            TurnEntry::Finished { turn, .. } => Mark::Outcome(turn),
            TurnEntry::Refused { .. } => Mark::Other,
        }
    }
}

/// The journal of orchestrated turns.
pub struct TurnJournal {
    store: Store<TurnEntry>,
}

pub const LOST_ON_RESTART: &str = "the orchestrator stopped while the turn ran";

impl TurnJournal {
    /// Opens (or creates) the journal and closes turns a previous run left
    /// open as lost.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let mut store = Store::open_or_create(dir, "turns")?;
        let open: Vec<String> = store
            .open_intents()
            .iter()
            .filter_map(|r| match &r.entry {
                TurnEntry::Started { turn, .. } => Some(turn.clone()),
                _ => None,
            })
            .collect();
        for turn in open {
            store.append(TurnEntry::Finished {
                turn,
                outcome: TurnOutcome::Lost {
                    detail: LOST_ON_RESTART.into(),
                },
                usage: None,
                foreign_input: false,
            })?;
        }
        Ok(TurnJournal { store })
    }

    pub fn append(&mut self, entry: TurnEntry) -> Result<(), StoreError> {
        self.store.append(entry).map(|_| ())
    }

    pub fn records(&self) -> &[Record<TurnEntry>] {
        self.store.records()
    }

    /// The turn id was used before (journaled as refused or started).
    pub fn used(&self, turn: &str) -> bool {
        self.store.records().iter().any(|r| {
            matches!(&r.entry, TurnEntry::Started { turn: t, .. } | TurnEntry::Refused { turn: t, .. } if t == turn)
        })
    }

    /// The account of `pane`'s latest started turn.
    pub fn last_identity(&self, pane: &str) -> Option<String> {
        self.store
            .records()
            .iter()
            .rev()
            .find_map(|r| match &r.entry {
                TurnEntry::Started {
                    pane: p, identity, ..
                } if p == pane => identity.clone(),
                _ => None,
            })
    }

    pub fn is_open(&self, turn: &str) -> bool {
        self.store
            .open_intents()
            .iter()
            .any(|r| r.entry.mark() == Mark::Intent(turn))
    }
}

fn journal(j: &Mutex<TurnJournal>, entry: TurnEntry) -> Result<(), StoreError> {
    j.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .append(entry)
}

/// Why a turn did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    Refused(AdapterError),
    /// The journal could not record the intent: nothing was sent.
    Journal(StoreError),
    /// The turn id was used before.
    Duplicate,
}

/// The gate and the send: refuses (journaled) unless `billing` allows
/// automation and the session can take the turn; else journals the intent
/// and sends. A failed send closes the intent at once.
pub fn start<S: AgentSession>(
    session: &mut S,
    journal_: &Mutex<TurnJournal>,
    pane: &str,
    turn: &str,
    text: &str,
    billing: &BillingState,
) -> Result<(), StartError> {
    // The id check and the entry are one step under the journal's lock.
    let mut j = journal_.lock().unwrap_or_else(PoisonError::into_inner);
    if j.used(turn) {
        return Err(StartError::Duplicate);
    }
    if !billing.allows_automation() {
        let reasons = billing.reasons.clone();
        j.append(TurnEntry::Refused {
            turn: turn.into(),
            pane: pane.into(),
            reasons: reasons.clone(),
        })
        .map_err(StartError::Journal)?;
        return Err(StartError::Refused(AdapterError::BillingBlocked(reasons)));
    }
    j.append(TurnEntry::Started {
        turn: turn.into(),
        pane: pane.into(),
        identity: billing.identity.clone(),
        text_chars: text.chars().count(),
    })
    .map_err(StartError::Journal)?;
    if let Err(e) = session.start_turn(turn, text, billing) {
        let _ = j.append(TurnEntry::Finished {
            turn: turn.into(),
            outcome: TurnOutcome::Failed {
                subtype: "not_sent".into(),
                message: e.to_string(),
            },
            usage: None,
            foreign_input: false,
        });
        return Err(StartError::Refused(e));
    }
    Ok(())
}

/// The session reported paid usage, a purchase request, or usage credits on.
fn paid<S: AgentSession>(session: &S) -> bool {
    let f = session.facts();
    f.paid_signal.is_some() || f.overage_enabled == Some(true)
}

/// Asks of a running turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Cancel,
}

/// Follows the turn until it ends, journals the end and returns it. (A
/// process exit or a new host mid-turn ends it as lost in the session.)
///
/// `Cancel` on `commands` interrupts it; so does `deadline` passing, and a
/// paid-usage signal from the agent mid-turn (the turn is stopped at once,
/// never continued on paid usage: usage credits
/// reported on count too). If the agent does not end an
/// interrupted turn within `grace`, it is recorded lost.
pub fn follow<S: AgentSession>(
    session: &mut S,
    journal_: &Mutex<TurnJournal>,
    turn: &str,
    deadline: Instant,
    grace: Duration,
    commands: &Receiver<Command>,
) -> TurnOutcome {
    let mut cancelled_at: Option<Instant> = None;
    let cancel = |session: &mut S, at: &mut Option<Instant>| {
        if at.is_none() {
            *at = Some(Instant::now());
            let _ = session.cancel();
        }
    };
    let (outcome, usage, foreign) = loop {
        match commands.try_recv() {
            Ok(Command::Cancel) => cancel(session, &mut cancelled_at),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
        }
        if Instant::now() >= deadline {
            cancel(session, &mut cancelled_at);
        }
        if let Some(at) = cancelled_at {
            if at.elapsed() >= grace {
                break (
                    TurnOutcome::Lost {
                        detail: "the agent did not stop the turn after an interrupt".into(),
                    },
                    None,
                    false,
                );
            }
        }
        match session.next_event(Duration::from_millis(200)) {
            Some(AgentEvent::TurnFinished {
                turn: t,
                outcome,
                usage,
                foreign_input,
            }) if t == turn => break (outcome, Some(usage), foreign_input),
            Some(AgentEvent::BillingSignal { .. }) if paid(session) => {
                cancel(session, &mut cancelled_at)
            }
            _ => {}
        }
    };
    let _ = journal(
        journal_,
        TurnEntry::Finished {
            turn: turn.into(),
            outcome: outcome.clone(),
            usage,
            foreign_input: foreign,
        },
    );
    outcome
}
