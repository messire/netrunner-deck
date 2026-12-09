//! Orchestration core for subscription agents (see
//! `docs/plan/native-agent-runtime.md`).
//!
//! Deck orchestrates sessions of a stock agent (Claude Code) that the user
//! runs under their own subscription; the model is only ever called by that
//! agent. This crate holds the parts that need no server:
//!
//! - [`agent`]: the agent session contract, the subscription check and the
//!   stream-json adapter (OR-01);
//! - [`context`], [`artifact`]: a task's own revisioned context, its
//!   compact handoff and its artifact references (OR-03);
//! - [`store`]: durable journal, exclusive ownership, atomic snapshots and
//!   the intent-before-action recovery rule (tasks, queue, memory);
//! - [`exec`]: our own process executor for local deterministic checks;
//! - [`task`]: one managed task over a session: state machine, durable
//!   journal and recovery (OR-02);
//! - [`telemetry`]: neutral figures where unknown is never zero;
//! - [`CancelToken`].

pub mod agent;
pub mod artifact;
pub mod context;
pub mod exec;
pub mod memory;
pub mod queue;
pub mod store;
pub mod task;
pub mod telemetry;
pub mod tools;
pub mod workflow;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub use exec::{
    minimal_env, ExecError, Executor, ProcessExecutor, ShellOutput, ShellRequest, ShellStatus,
};
pub use store::{Entry, Mark, Record, Store, StoreError, SCHEMA};
pub use telemetry::{Measure, Tally};

/// Cancels running work: a running command is killed and nothing new
/// starts. Clones share the same flag.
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

    /// Whether `other` is this token (a clone of it), not just as cancelled.
    pub fn same(&self, other: &CancelToken) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
