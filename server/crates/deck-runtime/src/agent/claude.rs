//! [`AgentSession`] over Claude Code's stream-json control protocol, the
//! protocol deck-server's pane host already speaks (`deck-agent`): the
//! same operations ([`deck_agent::Op`]) go down, the same numbered events
//! come up. This module only reads that stream: it correlates our turns,
//! drops events delivered twice, notices a process that went away, and
//! collects the billing facts.
//!
//! Turn correlation: the host runs the agent with `--replay-user-messages`,
//! so our message comes back once the agent takes it; the turn then lasts
//! until the agent's `result`. One turn of ours at a time, and none while
//! the session is busy with someone else's.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use deck_agent::{Op, Status, Tracker};
use serde_json::{json, Value};

use super::billing::SessionFacts;
use super::{
    AdapterError, AgentEvent, AgentSession, BillingState, Capabilities, Capability, Recv,
    SessionStatus, Support, Transport, TurnOutcome, TurnUsage,
};
use crate::telemetry::Measure;

#[derive(Debug, Clone)]
struct OurTurn {
    id: String,
    text: String,
    /// The agent echoed our message: the turn runs.
    started: bool,
    cancel_requested: bool,
    foreign_input: bool,
    /// The usage limit was reported while this turn ran (a limit seen
    /// in an earlier turn says nothing about this one).
    limit_hit: bool,
}

pub struct ClaudeSession<T: Transport> {
    transport: T,
    tracker: Tracker,
    facts: SessionFacts,
    caps: Capabilities,
    epoch: Option<String>,
    last_seq: HashMap<String, u64>,
    turn: Option<OurTurn>,
    /// A foreign turn is running.
    foreign: bool,
    exited: bool,
    pending: VecDeque<AgentEvent>,
    /// Text of the last assistant message of the running turn.
    last_text: String,
    /// The tool input of each open permission request: an allow answers
    /// with it unchanged.
    requests: HashMap<String, Value>,
}

/// The user message the agent adds when a turn is interrupted.
const INTERRUPTED_MARK: &str = "[Request interrupted by user";

impl<T: Transport> ClaudeSession<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            tracker: Tracker::default(),
            facts: SessionFacts::default(),
            caps: Capabilities::default(),
            epoch: None,
            last_seq: HashMap::new(),
            turn: None,
            foreign: false,
            exited: false,
            pending: VecDeque::new(),
            last_text: String::new(),
            requests: HashMap::new(),
        }
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// The running turn of ours, if any.
    pub fn current_turn(&self) -> Option<&str> {
        self.turn.as_ref().map(|t| t.id.as_str())
    }

    /// Folds one stream event in; queues what it means.
    fn ingest(&mut self, epoch: String, seq: u64, msg: Value) {
        if self.epoch.as_deref() != Some(epoch.as_str()) {
            if self.epoch.is_some() {
                // Another host process: what ran in the old one is lost.
                self.lose_turn("the agent host was replaced");
                self.tracker = Tracker::default();
                self.foreign = false;
            }
            self.epoch = Some(epoch.clone());
            self.pending.push_back(AgentEvent::HostChanged {
                epoch: epoch.clone(),
            });
        }
        let last = self.last_seq.entry(epoch).or_insert(0);
        if seq <= *last {
            return; // delivered again (replay after a reconnect)
        }
        *last = seq;

        let before_billing = self.facts.clone();
        self.facts.observe(&msg);
        let limit_signal = msg.get("type").and_then(Value::as_str) == Some("rate_limit_event")
            || msg.get("error").and_then(Value::as_str) == Some("rate_limit")
            || msg.get("api_error_status").and_then(Value::as_u64) == Some(429);
        if self.facts.limit_reached && (limit_signal || !before_billing.limit_reached) {
            if let Some(t) = self.turn.as_mut() {
                t.limit_hit = true;
            }
        }
        self.caps.observe(&msg);
        self.tracker.observe(&msg);
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = msg.get("subtype").and_then(Value::as_str).unwrap_or("");

        match (kind, subtype) {
            ("control_response", _)
                if msg.pointer("/response/request_id").and_then(Value::as_str)
                    == Some(deck_agent::INIT_REQUEST_ID) =>
            {
                self.exited = false;
                self.pending.push_back(AgentEvent::Negotiated {
                    agent_version: self.caps.agent_version.clone(),
                });
            }
            ("deck_host", _) => match msg.get("state").and_then(Value::as_str) {
                Some("exited") => {
                    let detail = msg
                        .get("detail")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    self.lose_turn(detail.as_deref().unwrap_or("the agent process ended"));
                    self.foreign = false;
                    self.exited = true;
                    self.pending.push_back(AgentEvent::ProcessExited { detail });
                }
                Some("running") => self.exited = false,
                _ => {}
            },
            ("user", _) => self.user_echo(&msg),
            ("assistant", _) => {
                let turn = self.turn.as_ref().map(|t| t.id.clone());
                if let Some(blocks) = msg.pointer("/message/content").and_then(Value::as_array) {
                    for b in blocks {
                        match b.get("type").and_then(Value::as_str) {
                            Some("text") => {
                                if let Some(t) = b.get("text").and_then(Value::as_str) {
                                    self.last_text = t.to_string();
                                }
                            }
                            Some("tool_use") => {
                                let name = b.get("name").and_then(Value::as_str).unwrap_or("?");
                                self.pending.push_back(AgentEvent::Progress {
                                    turn: turn.clone(),
                                    kind: "tool".into(),
                                    detail: name.to_string(),
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            ("control_request", _) => {
                if let Some(id) = deck_agent::permission_request_id(&msg) {
                    let tool = msg
                        .pointer("/request/tool_name")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_string();
                    let input = msg
                        .pointer("/request/input")
                        .cloned()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                    self.requests.insert(id.to_string(), input);
                    self.pending.push_back(AgentEvent::PermissionRequested {
                        turn: self.turn.as_ref().map(|t| t.id.clone()),
                        request_id: id.to_string(),
                        tool,
                    });
                }
            }
            ("result", _) => self.finish(&msg),
            _ => {}
        }
        if let Some(id) = deck_agent::closed_request_id(&msg) {
            self.requests.remove(id);
            self.pending.push_back(AgentEvent::PermissionClosed {
                request_id: id.to_string(),
            });
        }
        if self.facts != before_billing {
            let detail = billing_change(&before_billing, &self.facts);
            if let Some(detail) = detail {
                self.pending.push_back(AgentEvent::BillingSignal { detail });
            }
        }
    }

    fn user_echo(&mut self, msg: &Value) {
        let Some(text) = user_text(msg) else {
            return; // a tool result, not a message
        };
        // The agent's own note that a turn was interrupted, not anyone's
        // input.
        if text.starts_with(INTERRUPTED_MARK) {
            return;
        }
        match self.turn.as_mut() {
            Some(t) if !t.started && text == t.text => {
                t.started = true;
                self.last_text.clear();
                let id = t.id.clone();
                self.pending.push_back(AgentEvent::TurnStarted { turn: id });
            }
            Some(t) => t.foreign_input = true,
            None => {
                if !self.foreign {
                    self.foreign = true;
                    self.pending
                        .push_back(AgentEvent::ForeignTurn { finished: false });
                }
            }
        }
    }

    fn finish(&mut self, msg: &Value) {
        let started = self.turn.as_ref().is_some_and(|t| t.started);
        if !started {
            if self.foreign || self.turn.is_none() {
                self.foreign = false;
                self.pending
                    .push_back(AgentEvent::ForeignTurn { finished: true });
            }
            return;
        }
        let t = self.turn.take().expect("started turn");
        let subtype = msg
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let is_error = msg.get("is_error").and_then(Value::as_bool) == Some(true);
        let outcome = if t.limit_hit {
            TurnOutcome::LimitReached
        } else if t.cancel_requested && (is_error || subtype != "success") {
            TurnOutcome::Interrupted
        } else if subtype == "success" && !is_error {
            let text = msg
                .get("result")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| self.last_text.clone());
            TurnOutcome::Completed { text }
        } else if t.cancel_requested {
            TurnOutcome::Interrupted
        } else {
            let message = msg
                .get("errors")
                .and_then(Value::as_array)
                .map(|e| {
                    e.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .filter(|m| !m.is_empty())
                .or_else(|| {
                    msg.get("result")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            TurnOutcome::Failed {
                subtype: if subtype.is_empty() {
                    "error".into()
                } else {
                    subtype
                },
                message,
            }
        };
        self.pending.push_back(AgentEvent::TurnFinished {
            turn: t.id,
            outcome,
            usage: usage_of(msg),
            foreign_input: t.foreign_input,
        });
    }

    fn lose_turn(&mut self, detail: &str) {
        if let Some(t) = self.turn.take() {
            self.pending.push_back(AgentEvent::TurnFinished {
                turn: t.id,
                outcome: TurnOutcome::Lost {
                    detail: detail.to_string(),
                },
                usage: TurnUsage::default(),
                foreign_input: t.foreign_input,
            });
        }
    }

    fn need(&self, c: Capability) -> Result<(), AdapterError> {
        match self.caps.supports(c) {
            Support::Yes => Ok(()),
            _ => Err(AdapterError::Unsupported(c)),
        }
    }
}

/// Text of a user message echo; `None` for a tool result.
fn user_text(msg: &Value) -> Option<String> {
    match msg.pointer("/message/content")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            if blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            {
                return None;
            }
            Some(
                blocks
                    .iter()
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(""),
            )
        }
        _ => None,
    }
}

fn usage_of(msg: &Value) -> TurnUsage {
    let n = |p: &str| match msg.pointer(p).and_then(Value::as_u64) {
        Some(v) => Measure::Exact(v),
        None => Measure::Unknown,
    };
    TurnUsage {
        input_tokens: n("/usage/input_tokens"),
        output_tokens: n("/usage/output_tokens"),
        cache_read_tokens: n("/usage/cache_read_input_tokens"),
        cache_write_tokens: n("/usage/cache_creation_input_tokens"),
        duration_ms: n("/duration_ms"),
        agent_steps: n("/num_turns"),
    }
}

fn billing_change(before: &SessionFacts, after: &SessionFacts) -> Option<String> {
    let mut what = Vec::new();
    if before.limit_reached != after.limit_reached {
        what.push(if after.limit_reached {
            "usage limit reached"
        } else {
            "usage limit cleared"
        });
    }
    if before.overage_enabled != after.overage_enabled {
        what.push("usage credits status reported");
    }
    if before.paid_signal != after.paid_signal {
        what.push("paid usage reported");
    }
    if before.account_seen != after.account_seen
        || before.account_identity != after.account_identity
        || before.account_subscription_type != after.account_subscription_type
        || before.account_api_provider != after.account_api_provider
        || before.account_api_key_source != after.account_api_key_source
    {
        what.push("account reported");
    }
    if before.init_api_key_source != after.init_api_key_source
        || before.agent_version != after.agent_version
    {
        what.push("session source reported");
    }
    (!what.is_empty()).then(|| what.join(", "))
}

impl<T: Transport> AgentSession for ClaudeSession<T> {
    fn session_id(&self) -> Option<String> {
        self.tracker.session_id.clone()
    }

    fn status(&self) -> SessionStatus {
        if self.exited {
            return SessionStatus::Exited;
        }
        if !self.caps.negotiated {
            return SessionStatus::Starting;
        }
        match self.tracker.status() {
            Status::Blocked => SessionStatus::AwaitingPermission {
                request_ids: self.tracker.open_requests().to_vec(),
            },
            _ if self.turn.is_some() => SessionStatus::Busy {
                turn: self.turn.as_ref().map(|t| t.id.clone()),
            },
            Status::Working => SessionStatus::Busy { turn: None },
            Status::Idle if self.foreign => SessionStatus::Busy { turn: None },
            Status::Idle => SessionStatus::Idle,
        }
    }

    fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    fn facts(&self) -> &SessionFacts {
        &self.facts
    }

    fn start_turn(
        &mut self,
        turn: &str,
        text: &str,
        billing: &BillingState,
    ) -> Result<(), AdapterError> {
        if !billing.allows_automation() {
            return Err(AdapterError::BillingBlocked(billing.reasons.clone()));
        }
        self.need(Capability::StartTurn)?;
        if let Some(t) = &self.turn {
            return Err(AdapterError::Busy(format!("turn {} is running", t.id)));
        }
        match self.status() {
            SessionStatus::Idle => {}
            other => return Err(AdapterError::Busy(format!("session is {other:?}"))),
        }
        let op =
            Op::from_request("send", &json!({ "text": text })).map_err(AdapterError::Invalid)?;
        // Marked before sending: an echo cannot be missed, and a failed
        // send leaves nothing pending.
        self.turn = Some(OurTurn {
            id: turn.to_string(),
            text: text.to_string(),
            started: false,
            cancel_requested: false,
            foreign_input: false,
            limit_hit: false,
        });
        if let Err(e) = self.transport.send(&op) {
            self.turn = None;
            return Err(AdapterError::Transport(e));
        }
        Ok(())
    }

    fn our_turn(&self) -> Option<(String, bool)> {
        self.turn.as_ref().map(|t| (t.id.clone(), t.started))
    }

    fn adopt_turn(&mut self, turn: &str, text: &str) -> Result<(), AdapterError> {
        if let Some(t) = &self.turn {
            return Err(AdapterError::Busy(format!("turn {} is running", t.id)));
        }
        self.turn = Some(OurTurn {
            id: turn.to_string(),
            text: text.to_string(),
            started: false,
            cancel_requested: false,
            foreign_input: false,
            limit_hit: false,
        });
        Ok(())
    }

    fn cancel(&mut self) -> Result<(), AdapterError> {
        self.need(Capability::Interrupt)?;
        let Some(t) = self.turn.as_mut() else {
            return Err(AdapterError::Invalid("no turn of ours is running".into()));
        };
        t.cancel_requested = true;
        self.transport
            .send(&Op::Interrupt)
            .map_err(AdapterError::Transport)
    }

    fn respond(
        &mut self,
        request_id: &str,
        allow: bool,
        message: &str,
    ) -> Result<(), AdapterError> {
        self.need(Capability::PermissionPrompts)?;
        if !self.tracker.open_requests().iter().any(|r| r == request_id) {
            return Err(AdapterError::Invalid(format!(
                "permission request {request_id} is not open"
            )));
        }
        let response = if allow {
            // The tool runs with the input the agent asked for.
            let input = self
                .requests
                .get(request_id)
                .cloned()
                .unwrap_or_else(|| json!({}));
            json!({ "behavior": "allow", "updatedInput": input })
        } else {
            json!({ "behavior": "deny", "message": message })
        };
        let op = Op::from_request(
            "respond",
            &json!({ "request_id": request_id, "response": response }),
        )
        .map_err(AdapterError::Invalid)?;
        self.transport.send(&op).map_err(AdapterError::Transport)
    }

    fn resume(&mut self, session_id: &str) -> Result<(), AdapterError> {
        self.need(Capability::Resume)?;
        if self.turn.is_some() {
            return Err(AdapterError::Busy("a turn of ours is running".into()));
        }
        let op = Op::from_request("resume", &json!({ "session_id": session_id }))
            .map_err(AdapterError::Invalid)?;
        self.transport.send(&op).map_err(AdapterError::Transport)
    }

    fn next_event(&mut self, timeout: Duration) -> Option<AgentEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(e) = self.pending.pop_front() {
                return Some(e);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.transport.recv(left) {
                Recv::Event { epoch, seq, msg } => self.ingest(epoch, seq, msg),
                Recv::Timeout => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                }
                Recv::Closed => {
                    if !self.exited {
                        self.lose_turn("the link to the agent closed");
                        self.exited = true;
                        self.caps.negotiated = false;
                        self.pending.push_back(AgentEvent::ProcessExited {
                            detail: Some("link closed".into()),
                        });
                        continue;
                    }
                    return None;
                }
            }
        }
    }
}
