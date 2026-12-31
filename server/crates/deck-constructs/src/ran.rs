//! What a run was there for and how it ended, as far as the engine did or saw
//! it itself: told to the node once, when the run is over (`Host::ran`), so
//! that what it cost can be set against it (ADR 0019). Claude's words prove
//! nothing here: they are `Said`, whatever they say.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// It is at an event of which nobody knows yet how it ends.
    at_one: bool,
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
        let mut k = self.known();
        k.events += 1;
        k.at_one = true;
    }

    pub fn ends(&self, out: Out) {
        let mut k = self.known();
        k.out = Some(k.out.map_or(out, |o| o.min(out)));
        k.at_one = false;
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
    /// one of these: they are the runs that follow. Asked before its end: how
    /// it would have ended, should the server go down now.
    pub fn over(&self, who: &RunRef, at_ms: u64, end_ms: u64) -> Option<Ran> {
        let k = self.known();
        // (It asked and nobody knows more: then it did not come to its end.)
        let out = k.out.or((k.asked > 0).then_some(Out::Stopped))?;
        // One event was through before the limit came: the run did cost something.
        let out = match out {
            Out::Refused if k.asked > 0 => Out::Stopped,
            out if k.at_one => out.min(Out::Stopped),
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

pub(crate) const FILE: &str = "told.json";
/// So many are told again at the next start, and for so long: whatever wrote
/// them down has done so by then.
const KEPT: usize = 20;
const KEPT_MS: u64 = 2 * 86_400_000;

/// What the node is told once and writes down later than its bot knows it.
pub(crate) trait Word {
    /// Told twice, it is one by this.
    fn id(&self) -> &str;
    fn said_ms(&self) -> u64;
}

impl Word for Ran {
    fn id(&self) -> &str {
        &self.who.run
    }
    fn said_ms(&self) -> u64 {
        self.end_ms
    }
}

/// The last words of a kind, for a server that went down before they were
/// written down: the next one tells them again.
#[derive(Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Last<T>(Vec<T>);

impl<T> Default for Last<T> {
    fn default() -> Self {
        Last(Vec::new())
    }
}

impl<T: Word> Last<T> {
    /// Said again, the newer one counts.
    pub fn keep(&mut self, word: T) {
        let now = word.said_ms();
        self.0.retain(|w| w.id() != word.id());
        self.0.push(word);
        self.0.retain(|w| w.said_ms() + KEPT_MS > now);
        let over = self.0.len().saturating_sub(KEPT);
        self.0.drain(..over);
    }
    pub fn get(&self, id: &str) -> Option<&T> {
        self.0.iter().find(|w| w.id() == id)
    }
    /// What is told again at a start.
    pub fn since(&self, now: u64) -> impl Iterator<Item = &T> {
        let young = move |w: &&T| w.said_ms() + KEPT_MS > now;
        self.0.iter().filter(young)
    }
}

/// In a file of its own beside the bot's state, and written before it. Of this
/// node only: it goes into no copy and does not move along.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Told {
    pub runs: Last<Ran>,
}

/// Runs that are none of the bot's own work, while they go on: a trial, a
/// postmortem.
#[derive(Debug, Default)]
pub(crate) struct Beside(Mutex<Vec<(RunRef, u64, Arc<Fare>)>>);

impl Beside {
    fn all(&self) -> MutexGuard<'_, Vec<(RunRef, u64, Arc<Fare>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// It is there until what is returned is gone.
    #[must_use]
    pub fn begins(&self, who: &RunRef, since_ms: u64, fare: &Arc<Fare>) -> impl Drop + '_ {
        struct There<'a>(&'a Beside, String);
        impl Drop for There<'_> {
            fn drop(&mut self) {
                self.0.all().retain(|(who, ..)| who.run != self.1);
            }
        }
        self.all().push((who.clone(), since_ms, fare.clone()));
        There(self, who.run.clone())
    }

    /// Those of `bot` that asked: the others are never told as runs.
    pub fn goes(&self, bot: &str) -> Vec<Goes> {
        let all = self.all();
        let of = all.iter().filter(|(who, ..)| who.bot == bot);
        let goes = of.map(|(who, since, fare)| fare.goes(who, *since));
        goes.filter(|g| g.asked).collect()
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
