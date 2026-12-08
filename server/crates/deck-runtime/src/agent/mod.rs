//! The agent adapter: one session of the stock agent as the orchestrator
//! sees it (OR-01, ADR 0007).
//!
//! The contract is the *session*, not a model call: create or resume it,
//! start a turn, cancel, read its status, its structured events and its
//! permission requests, ask what it supports, and know whether it runs
//! within the user's subscription ([`billing`]). The model loop, the
//! agent's tools and its context stay inside the agent.
//!
//! [`ClaudeSession`] implements it over a [`Transport`]: in deck-server the
//! pane's existing host (`deck-server agent`), so an orchestrated session
//! is a normal chat the user can watch; in tests [`pipe::PipeTransport`]
//! with a deterministic fake agent process.

pub mod billing;
pub mod claude;
pub mod ledger;
pub mod pipe;
pub mod probe;
pub mod runner;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::telemetry::Measure;

pub use billing::{BillingFacts, BillingMode, BillingState, ExtraUsage, SessionFacts};
pub use claude::ClaudeSession;

/// A line of the session's event stream as the transport delivers it.
#[derive(Debug, Clone, PartialEq)]
pub enum Recv {
    /// One event; `epoch` names the host process that numbered it.
    Event {
        epoch: String,
        seq: u64,
        msg: Value,
    },
    Timeout,
    /// The transport is gone for good.
    Closed,
}

/// Carries operations to the agent and its events back.
pub trait Transport: Send {
    fn send(&mut self, op: &deck_agent::Op) -> Result<(), String>;
    fn recv(&mut self, timeout: Duration) -> Recv;
}

/// What the orchestrator may ask of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    StartTurn,
    Interrupt,
    Resume,
    PermissionPrompts,
    SetModel,
    SetPermissionMode,
    /// `rate_limit_event`s: limit reached, reset time, usage credits.
    RateLimitEvents,
    /// Token usage per turn in the turn's result.
    TurnUsage,
    /// How much of the plan's limit is left: only if the service reported it.
    RemainingLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Yes,
    No,
    /// Not negotiated yet, or the agent did not say. Never treated as yes.
    Unknown,
}

/// What the session said it is and supports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// The agent answered `initialize`.
    pub negotiated: bool,
    pub agent_version: Option<String>,
    /// The agent's own feature list, as reported.
    pub features: Vec<String>,
    /// A `rate_limit_event` with a utilization figure was seen.
    pub utilization_reported: bool,
}

impl Capabilities {
    /// Folds one stream event in: the `initialize` answer, `system/init`,
    /// a `rate_limit_event` with a utilization figure, a process exit.
    pub fn observe(&mut self, msg: &Value) {
        match msg.get("type").and_then(Value::as_str) {
            Some("control_response")
                if msg.pointer("/response/request_id").and_then(Value::as_str)
                    == Some(deck_agent::INIT_REQUEST_ID) =>
            {
                let r = msg
                    .pointer("/response/response")
                    .cloned()
                    .unwrap_or(Value::Null);
                self.negotiated =
                    msg.pointer("/response/subtype").and_then(Value::as_str) == Some("success");
                if let Some(v) = r.get("claude_code_version").and_then(Value::as_str) {
                    self.agent_version = Some(v.to_string());
                }
                if let Some(list) = r.get("capabilities").and_then(Value::as_array) {
                    self.features = list
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                }
            }
            Some("system") if msg.get("subtype").and_then(Value::as_str) == Some("init") => {
                if self.agent_version.is_none() {
                    if let Some(v) = msg.get("claude_code_version").and_then(Value::as_str) {
                        self.agent_version = Some(v.to_string());
                    }
                }
            }
            Some("rate_limit_event") => {
                if msg
                    .pointer("/rate_limit_info/utilization")
                    .is_some_and(|u| !u.is_null())
                {
                    self.utilization_reported = true;
                }
            }
            Some("deck_host") if msg.get("state").and_then(Value::as_str) == Some("exited") => {
                self.negotiated = false;
            }
            _ => {}
        }
    }

    pub fn supports(&self, c: Capability) -> Support {
        if !self.negotiated {
            return Support::Unknown;
        }
        let version_ok = self
            .agent_version
            .as_deref()
            .and_then(billing::parse_version)
            .map(|v| v >= billing::MIN_AGENT_VERSION);
        match c {
            Capability::RemainingLimit => {
                if self.utilization_reported {
                    Support::Yes
                } else {
                    Support::Unknown
                }
            }
            _ => match version_ok {
                Some(true) => Support::Yes,
                Some(false) => Support::No,
                None => Support::Unknown,
            },
        }
    }

    /// Every capability with its support, for the client.
    pub fn table(&self) -> Vec<(Capability, Support)> {
        [
            Capability::StartTurn,
            Capability::Interrupt,
            Capability::Resume,
            Capability::PermissionPrompts,
            Capability::SetModel,
            Capability::SetPermissionMode,
            Capability::RateLimitEvents,
            Capability::TurnUsage,
            Capability::RemainingLimit,
        ]
        .into_iter()
        .map(|c| (c, self.supports(c)))
        .collect()
    }
}

/// Where a session is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionStatus {
    /// No `initialize` answer yet.
    Starting,
    Idle,
    /// A turn runs: ours (`turn` set) or one someone else started.
    Busy {
        turn: Option<String>,
    },
    /// The agent waits for an answer to a permission request.
    AwaitingPermission {
        request_ids: Vec<String>,
    },
    /// The agent process ended and no new one reported yet.
    Exited,
}

/// Figures of one turn as the agent reported them; unknown is not zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnUsage {
    pub input_tokens: Measure,
    pub output_tokens: Measure,
    pub cache_read_tokens: Measure,
    pub cache_write_tokens: Measure,
    pub duration_ms: Measure,
    /// Model round trips inside the turn, as the agent counts them.
    pub agent_steps: Measure,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TurnOutcome {
    /// The agent finished the turn; `text` is its final answer. Says
    /// nothing about whether the goal is met.
    Completed { text: String },
    /// The agent ended the turn with an error.
    Failed { subtype: String, message: String },
    /// Cancelled on request.
    Interrupted,
    /// The plan's usage limit stopped it.
    LimitReached,
    /// The agent process ended or restarted mid-turn: what it did is
    /// unknown. Never sent again by itself.
    Lost { detail: String },
}

/// What the orchestrator learns from the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    /// The agent answered `initialize`: capabilities are known.
    Negotiated {
        agent_version: Option<String>,
    },
    /// Our message reached the agent and its turn began.
    TurnStarted {
        turn: String,
    },
    /// Something the agent did in a turn, in a few words.
    Progress {
        turn: Option<String>,
        kind: String,
        detail: String,
    },
    PermissionRequested {
        turn: Option<String>,
        request_id: String,
        tool: String,
    },
    PermissionClosed {
        request_id: String,
    },
    TurnFinished {
        turn: String,
        outcome: TurnOutcome,
        usage: TurnUsage,
        /// Someone else's message reached the agent during this turn.
        foreign_input: bool,
    },
    /// A turn the orchestrator did not start ran in the session.
    ForeignTurn {
        finished: bool,
    },
    /// A billing signal arrived (limit, usage credits, account, version):
    /// classify again before the next turn.
    BillingSignal {
        detail: String,
    },
    ProcessExited {
        detail: Option<String>,
    },
    /// A new host process took over the session's stream.
    HostChanged {
        epoch: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum AdapterError {
    /// A turn or another operation is already running in the session.
    Busy(String),
    /// Billing does not allow automation.
    BillingBlocked(Vec<String>),
    Unsupported(Capability),
    /// The operation does not apply in the session's current state.
    Invalid(String),
    Transport(String),
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdapterError::Busy(e) => write!(f, "session busy: {e}"),
            AdapterError::BillingBlocked(r) => {
                write!(f, "not confirmed as subscription-only: {}", r.join("; "))
            }
            AdapterError::Unsupported(c) => write!(f, "the agent does not support {c:?}"),
            AdapterError::Invalid(e) => write!(f, "{e}"),
            AdapterError::Transport(e) => write!(f, "agent link: {e}"),
        }
    }
}

impl std::error::Error for AdapterError {}

/// One agent session as the orchestrator drives it.
pub trait AgentSession: Send {
    /// The agent's own conversation id, once known.
    fn session_id(&self) -> Option<String>;
    fn status(&self) -> SessionStatus;
    fn capabilities(&self) -> &Capabilities;
    /// Billing facts the session's stream reported so far.
    fn facts(&self) -> &SessionFacts;
    /// Sends `text` as turn `turn`. Refused unless the session is idle, no
    /// turn of ours is pending, the agent supports it and `billing` allows
    /// automation.
    fn start_turn(
        &mut self,
        turn: &str,
        text: &str,
        billing: &BillingState,
    ) -> Result<(), AdapterError>;
    /// Interrupts the running turn.
    fn cancel(&mut self) -> Result<(), AdapterError>;
    /// Answers an open permission request.
    fn respond(&mut self, request_id: &str, allow: bool, message: &str)
        -> Result<(), AdapterError>;
    /// Opens this existing conversation in the session's process.
    fn resume(&mut self, session_id: &str) -> Result<(), AdapterError>;
    /// Takes a turn an earlier orchestrator sent (before a restart) as
    /// ours, so the stream's echo and result are matched to it. Sends
    /// nothing. Call it before reading any event of a fresh session.
    fn adopt_turn(&mut self, turn: &str, text: &str) -> Result<(), AdapterError>;
    /// The turn of ours the session follows, and whether the agent has
    /// taken it (its message came back).
    fn our_turn(&self) -> Option<(String, bool)>;
    /// The next event, or `None` when `timeout` passes first.
    fn next_event(&mut self, timeout: Duration) -> Option<AgentEvent>;
}
