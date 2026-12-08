//! Per-iteration metrics and the compact summary the model gets with every
//! request.
//!
//! Token accounting follows one contract for every provider: `input_tokens`
//! is uncached input only; `cache_read_tokens` and `cache_write_tokens` are
//! counted apart, never inside `input_tokens` (an API that folds them in must
//! subtract them in its adapter). A provider with no cache reports `Some(0)`,
//! not `None`: `None` means unknown. A turn's tokens are the sum of all four
//! figures; the context size of a call is input plus both cache figures.
//!
//! Unknown figures are never counted as zero: a [`Tally`] keeps the sum of
//! what was reported (a lower bound) and whether anything was missing. Cost
//! is an estimate from a configured tariff, never a charge.

use serde::{Deserialize, Serialize};

use crate::provider::Usage;

/// A figure that is exact, estimated, or unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Measure {
    Exact(u64),
    Estimate(u64),
    #[default]
    Unknown,
}

/// A running sum of reported figures: `known` is what was reported, so a
/// lower bound when `complete` is false (some figure was unknown).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tally<T> {
    pub known: T,
    pub complete: bool,
}

impl<T: Default> Default for Tally<T> {
    fn default() -> Self {
        Self {
            known: T::default(),
            complete: true,
        }
    }
}

impl Tally<u64> {
    pub(crate) fn add(&mut self, value: Option<u64>) {
        match value {
            Some(n) => self.known += n,
            None => self.complete = false,
        }
    }
}

/// Prices in US dollars per million tokens, used to estimate cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_per_mtok: f64,
}

impl Pricing {
    /// Estimated cost of one call: the known part, and whether every figure
    /// was known.
    pub fn estimate(&self, usage: &Usage) -> Tally<f64> {
        let mut cost = Tally::default();
        for (tokens, price) in [
            (usage.input_tokens, self.input_per_mtok),
            (usage.output_tokens, self.output_per_mtok),
            (usage.cache_read_tokens, self.cache_read_per_mtok),
            (usage.cache_write_tokens, self.cache_write_per_mtok),
        ] {
            match tokens {
                Some(n) => cost.known += n as f64 / 1_000_000.0 * price,
                None => cost.complete = false,
            }
        }
        cost
    }
}

impl Usage {
    /// Input of the call including cached input, if every part is known.
    pub fn context_tokens(&self) -> Option<u64> {
        Some(self.input_tokens? + self.cache_read_tokens? + self.cache_write_tokens?)
    }
}

/// What one model call cost and what became of the tool calls it asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IterationMetrics {
    pub turn: u64,
    pub iteration: u32,
    /// Size of the request's input: exact from the reported usage, otherwise
    /// the estimate made before sending it.
    pub context_tokens: Measure,
    pub usage: Usage,
    pub model_ms: u64,
    pub tools_ms: u64,
    pub tool_calls: ToolCallCounts,
    /// `None` without pricing.
    pub cost_usd: Option<Tally<f64>>,
}

/// Tool calls by what became of them. `requested` is the sum of the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallCounts {
    pub requested: u32,
    /// Commands started (the limit `max_tool_calls` counts these).
    pub run: u32,
    /// Unknown tool or invalid arguments; nothing ran.
    pub rejected: u32,
    /// Not started: cancel or a limit.
    pub skipped: u32,
}

impl ToolCallCounts {
    pub(crate) fn add(&mut self, other: &ToolCallCounts) {
        self.requested += other.requested;
        self.run += other.run;
        self.rejected += other.rejected;
        self.skipped += other.skipped;
    }
}

/// The compact figures sent with each request. Rebuilt every call, so it
/// never grows the conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySummary {
    /// Estimated size of this request's input (system layer, messages, tool
    /// definitions), made right before sending it.
    pub context_tokens: Measure,
    /// Input of the previous call as reported (including cached input);
    /// `Unknown` for the first call of a session (or of a reopened one).
    pub previous_input_tokens: Measure,
    /// Tokens of this turn so far (input, output, both cache figures).
    pub turn_tokens: Tally<u64>,
    /// `None` without pricing.
    pub turn_cost_usd: Option<Tally<f64>>,
    pub turn_elapsed_ms: u64,
    pub model_calls: u32,
    pub tool_calls: ToolCallCounts,
    pub model_calls_left: u32,
    pub tool_calls_left: u32,
    /// `None` without a token budget; `Unknown` once usage went unreported.
    pub tokens_left: Option<Measure>,
}

/// Rough token count of a text, for when the API reports none.
pub(crate) fn estimate_tokens(chars: usize) -> u64 {
    chars.div_ceil(4) as u64
}
