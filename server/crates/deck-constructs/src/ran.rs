//! What a run was there for and how it ended, as far as the engine did or saw
//! it itself: told to the node once, when the run is over (`Host::ran`), so
//! that what it cost can be set against it (ADR 0019). Claude's words prove
//! nothing here: they are `Said`, whatever they say.

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::engine::AskError;
use crate::runs::RunRef;
use crate::said::{End, Said};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Its schedule, or the time a task had asked to be woken at.
    Time,
    Event,
    /// It is told what the user answered.
    Answer,
    /// Nothing of the bot's own work: a trial, a postmortem.
    Service,
}

/// The worst first: of several events in one run that one counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Out {
    Failed,
    /// Paused, or cut with the server.
    Stopped,
    /// By a limit, before the model was asked.
    Refused,
    /// For the user or for something outside.
    Waits,
    /// `act` ended well, or `verify` found it written.
    Confirmed,
    Said,
    Nothing,
}

/// A run that is over.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    pub who: RunRef,
    pub at_ms: u64,
    pub end_ms: u64,
    /// `None`: an older server began it.
    pub why: Option<Why>,
    /// It repeats work that had failed or was cut.
    pub again: bool,
    pub out: Out,
    /// So often it asked the model.
    pub asked: u32,
    /// The events whose write is confirmed.
    pub done: Vec<String>,
    /// The event it says it did, when a program looks for that (`confirm`).
    pub want: Option<String>,
    /// It only looked at its source, and there was nothing.
    pub look: bool,
}

/// A run that goes on.
#[derive(Debug, Clone, PartialEq)]
pub struct Goes {
    pub run: String,
    pub since_ms: u64,
    pub why: Option<Why>,
    pub again: bool,
    pub asked: bool,
}

#[derive(Debug, Default)]
struct Known {
    why: Option<Why>,
    again: bool,
    out: Option<Out>,
    asked: u32,
    events: u32,
    done: Vec<String>,
    want: Option<String>,
}

/// What is known of a run while it goes on. Noted at once and beside the
/// bot's state: neither a panic nor a bot that is gone takes it away.
#[derive(Debug, Default)]
pub(crate) struct Fare(Mutex<Known>);

impl Fare {
    pub fn new(why: Option<Why>) -> Fare {
        Fare(Mutex::new(Known {
            why,
            ..Default::default()
        }))
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_for(&self, why: Option<Why>, again: bool) {
        let mut k = self.known();
        (k.why, k.again) = (why, again);
    }

    pub fn why(&self) -> (Option<Why>, bool) {
        let k = self.known();
        (k.why, k.again)
    }

    /// The model is asked now.
    pub fn asks(&self) {
        self.known().asked += 1;
    }

    /// It was refused before it did anything: that was no call.
    pub fn not_asked(&self) {
        let mut k = self.known();
        k.asked = k.asked.saturating_sub(1);
    }

    pub fn event(&self) {
        self.known().events += 1;
    }

    pub fn ends(&self, out: Out) {
        let mut k = self.known();
        k.out = Some(k.out.map_or(out, |o| o.min(out)));
    }

    /// The write for the event `key` is there.
    pub fn confirmed(&self, key: &str) {
        self.ends(Out::Confirmed);
        self.known().done.push(key.into());
    }

    /// What it says it did for the event `key` is looked for.
    pub fn wants(&self, key: &str) {
        self.known().want = Some(key.into());
    }

    pub fn goes(&self, who: &RunRef, since_ms: u64) -> Goes {
        let k = self.known();
        Goes {
            run: who.run.clone(),
            since_ms,
            why: k.why,
            again: k.again,
            asked: k.asked > 0,
        }
    }

    /// `None`: it did nothing worth a word. A look that only found events is
    /// one of these: they are the runs that follow.
    pub fn over(&self, who: &RunRef, at_ms: u64, end_ms: u64) -> Option<Ran> {
        let k = self.known();
        // (It asked and nobody knows more: then it did not come to its end.)
        let out = k.out.or((k.asked > 0).then_some(Out::Stopped))?;
        // One event was through before the limit came: the run did cost something.
        let out = match out {
            Out::Refused if k.asked > 0 => Out::Stopped,
            out => out,
        };
        Some(Ran {
            who: who.owner(),
            at_ms,
            end_ms,
            why: k.why,
            again: k.again,
            out,
            asked: k.asked,
            done: k.done.clone(),
            want: k.want.clone(),
            look: out == Out::Nothing && k.asked == 0 && k.events == 0,
        })
    }
}

/// How a session of a whole Claude Code ended. `worked`: it was asked and may
/// have done something; `stopped`: by the engine, and that is no failure.
pub(crate) fn out_of(said: &Result<Said, AskError>, worked: bool, stopped: bool) -> Out {
    match said {
        Ok(said) => match &said.end {
            End::Skip => Out::Nothing,
            End::Failed(_) => Out::Failed,
            End::Hold { .. } | End::Wait { .. } => Out::Waits,
            End::Done(_) | End::Result => Out::Said,
        },
        Err(AskError::Later { .. }) if !worked => Out::Refused,
        Err(AskError::Later { .. }) => Out::Stopped,
        Err(AskError::Failed(_)) if stopped => Out::Stopped,
        Err(AskError::Failed(_)) => Out::Failed,
    }
}
