//! Per-iteration metrics and the compact summary the model gets with every
//! request. Unknown figures stay unknown (`None` / [`Measure::Unknown`]),
//! cost is an estimate from a configured tariff, never a charge.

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

/// Prices in US dollars per million tokens, used to estimate cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_read_per_mtok: f64,
    pub cache_write_per_mtok: f64,
}

impl Pricing {
    /// Estimated cost of one call; `None` when input or output tokens are
    /// unknown. Unreported cache figures count as no cache use.
    pub fn estimate(&self, usage: &Usage) -> Option<f64> {
        let mtok = |n: u64| n as f64 / 1_000_000.0;
        Some(
            mtok(usage.input_tokens?) * self.input_per_mtok
                + mtok(usage.output_tokens?) * self.output_per_mtok
                + mtok(usage.cache_read_tokens.unwrap_or(0)) * self.cache_read_per_mtok
                + mtok(usage.cache_write_tokens.unwrap_or(0)) * self.cache_write_per_mtok,
        )
    }
}

/// What one model call cost and how long the iteration took.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IterationMetrics {
    pub turn: u64,
    pub iteration: u32,
    /// Size of the request's context: the reported input tokens, or an
    /// estimate from its length.
    pub context_tokens: Measure,
    pub usage: Usage,
    pub model_ms: u64,
    pub tools_ms: u64,
    pub tool_calls: u32,
    pub cost_usd: Option<f64>,
}

/// The compact figures sent with each request. Rebuilt every call, so it
/// never grows the conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySummary {
    /// Context size of the previous request in this session.
    pub context_tokens: Measure,
    /// Sums over this turn; `None` once any call left the figure unknown.
    pub turn_input_tokens: Option<u64>,
    pub turn_output_tokens: Option<u64>,
    pub turn_cache_read_tokens: Option<u64>,
    pub turn_cost_usd: Option<f64>,
    pub turn_elapsed_ms: u64,
    pub model_calls: u32,
    pub tool_calls: u32,
    pub model_calls_left: u32,
    pub tool_calls_left: u32,
    /// `None` when there is no token budget.
    pub tokens_left: Option<u64>,
}

/// Adds a figure to a running sum; unknown makes the sum unknown.
pub(crate) fn add_known(sum: Option<u64>, value: Option<u64>) -> Option<u64> {
    Some(sum? + value?)
}

/// Rough token count of a text, for when the API reports none.
pub(crate) fn estimate_tokens(chars: usize) -> u64 {
    chars.div_ceil(4) as u64
}
