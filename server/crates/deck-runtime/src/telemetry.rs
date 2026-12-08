//! Neutral figures for orchestration telemetry (OR-03 compact telemetry,
//! OR-04 tool telemetry, OR-06 benchmarks).
//!
//! A figure the agent or the service did not report is unknown, never zero:
//! a [`Tally`] keeps the sum of what was reported (a lower bound) and
//! whether anything was missing. Nothing here prices usage: the
//! orchestrator works only within a subscription and has no tariff.

use serde::{Deserialize, Serialize};

/// A figure that is exact, estimated, or unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Measure {
    Exact(u64),
    Estimate(u64),
    #[default]
    Unknown,
}

impl Measure {
    pub fn known(self) -> Option<u64> {
        match self {
            Measure::Exact(n) | Measure::Estimate(n) => Some(n),
            Measure::Unknown => None,
        }
    }
}

/// A running sum of reported figures: `known` is what was reported, so a
/// lower bound when `complete` is false (some figure was unknown).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub known: u64,
    pub complete: bool,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            known: 0,
            complete: true,
        }
    }
}

impl Tally {
    pub fn add(&mut self, value: Option<u64>) {
        match value {
            Some(n) => self.known = self.known.saturating_add(n),
            None => self.complete = false,
        }
    }

    pub fn merge(&mut self, other: &Tally) {
        self.known = self.known.saturating_add(other.known);
        self.complete &= other.complete;
    }

    /// The exact sum, if nothing was missing.
    pub fn exact(&self) -> Option<u64> {
        self.complete.then_some(self.known)
    }
}

/// Rough token count of a text: about four characters a token. Always an
/// estimate, never presented as a reported figure.
pub fn estimate_tokens(text: &str) -> Measure {
    Measure::Estimate(text.chars().count().div_ceil(4) as u64)
}
