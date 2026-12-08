//! Native agent runtime core (NR-01, see `docs/plan/native-agent-runtime.md`).
//!
//! Deck's own agent loop, independent of external engines, of the UI and of
//! any model API: a typed [`ModelProvider`] contract, the loop in
//! [`Session::run_turn`], one `shell` tool run by an [`Executor`], an
//! append-only event journal and a versioned [`WorkingContext`], both kept on
//! disk so a session can be reopened.
//!
//! Experimental and not wired into deck-server: nothing here runs in user
//! sessions. The working directory is not a sandbox.

pub mod anthropic;
pub mod context;
mod curl;
pub mod exec;
pub mod journal;
pub mod provider;
pub mod session;
pub mod telemetry;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub use anthropic::{AnthropicConfig, AnthropicProvider, ApiKey};
pub use context::{validate_history, ContextError, ContextSnapshot, WorkingContext};
pub use exec::{
    minimal_env, ExecError, Executor, ProcessExecutor, ShellOutput, ShellRequest, ShellStatus,
};
pub use journal::{
    AppendFault, Event, EventRecord, Fault, Limit, StoreError, ToolOutcome, TurnOutcome, SCHEMA,
};
pub use provider::{
    Message, ModelProvider, ModelRequest, ModelResponse, NoObserver, ProviderError,
    ProviderErrorKind, ProviderState, ScriptedProvider, Step, StopReason, StreamEvent,
    StreamObserver, ToolCall, ToolDefinition, Usage,
};
pub use session::{
    default_system_prompt, Limits, RuntimeError, Session, SessionConfig, TurnReport, SHELL_TOOL,
};
pub use telemetry::{IterationMetrics, Measure, Pricing, Tally, TelemetrySummary, ToolCallCounts};

/// Cancels a running turn: the provider call and the running command give
/// up, and no further tool call starts. Clones share the same flag.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
