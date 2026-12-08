//! The contract between the agent loop and a model API.
//!
//! A provider turns one [`ModelRequest`] into one [`ModelResponse`]: final
//! text, tool calls with stable ids, and the usage the API reported. It knows
//! the wire format of its API; the loop never does. [`ScriptedProvider`] is
//! the deterministic provider the tests drive the loop with.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::telemetry::TelemetrySummary;
use crate::CancelToken;

/// One message of the conversation the model sees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        text: String,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
    },
    /// The result of one tool call, answered by `call_id`.
    ToolResult {
        call_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

/// A tool call the model asked for. `id` is the provider's id, unique within
/// the session; its result is answered under the same id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// A tool the model may call: name, what it does, JSON schema of its input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Everything one model call is made of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRequest {
    /// The protected system layer.
    pub system: String,
    /// The working context, oldest first.
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    /// Compact figures about this turn so far; replaced on every call,
    /// never appended to the conversation.
    pub telemetry: TelemetrySummary,
}

/// Why the model stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Other(String),
}

/// Tokens one call used, as the API reported them. `None` means the API did
/// not say: it is unknown, never zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
}

/// One model answer: text, tool calls (run in this order), usage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelResponse {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
    pub stop_reason: StopReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderErrorKind {
    /// The call saw the cancel token and gave up.
    Cancelled,
    /// Authentication or permission refused.
    Auth,
    /// Rate limit, overload, network: the API could not answer now.
    Unavailable,
    /// The request was refused or the answer could not be understood.
    Invalid,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub message: String,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

/// A model API. One call, blocking; it should give up with
/// [`ProviderErrorKind::Cancelled`] soon after `cancel` fires.
pub trait ModelProvider: Send + Sync {
    fn complete(
        &self,
        request: &ModelRequest,
        cancel: &CancelToken,
    ) -> Result<ModelResponse, ProviderError>;
}

/// One step of a [`ScriptedProvider`].
pub enum Step {
    Respond(ModelResponse),
    Fail(ProviderError),
    /// Block until the cancel token fires, then report `Cancelled`.
    WaitForCancel,
    /// Block until the receiver gets a message (or its sender is dropped),
    /// then respond.
    WaitThenRespond(Receiver<()>, ModelResponse),
}

/// A deterministic provider: answers each call with the next step of its
/// script and records every request it was given.
pub struct ScriptedProvider {
    steps: Mutex<VecDeque<Step>>,
    requests: Mutex<Vec<ModelRequest>>,
}

impl ScriptedProvider {
    pub fn new(steps: impl IntoIterator<Item = Step>) -> Self {
        Self {
            steps: Mutex::new(steps.into_iter().collect()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Adds steps at the end of the script.
    pub fn push(&self, step: Step) {
        self.steps.lock().unwrap().push_back(step);
    }

    /// Every request received so far, in order.
    pub fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl ModelProvider for ScriptedProvider {
    fn complete(
        &self,
        request: &ModelRequest,
        cancel: &CancelToken,
    ) -> Result<ModelResponse, ProviderError> {
        self.requests.lock().unwrap().push(request.clone());
        let step = self.steps.lock().unwrap().pop_front();
        match step {
            Some(Step::Respond(response)) => Ok(response),
            Some(Step::Fail(error)) => Err(error),
            Some(Step::WaitForCancel) => {
                while !cancel.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(ProviderError::new(
                    ProviderErrorKind::Cancelled,
                    "cancelled",
                ))
            }
            Some(Step::WaitThenRespond(gate, response)) => {
                let _ = gate.recv();
                Ok(response)
            }
            None => Err(ProviderError::new(
                ProviderErrorKind::Invalid,
                "scripted provider has no more steps",
            )),
        }
    }
}
