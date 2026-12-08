//! [`ModelProvider`] for the Claude API (Anthropic Messages API, streaming).
//!
//! Everything about the API's wire format stays in this module: the loop,
//! the journal and the executor see only [`ModelRequest`] and
//! [`ModelResponse`]. What the API needs back unchanged to continue a
//! tool-use conversation (signed thinking blocks, the exact content order)
//! travels as an opaque [`ProviderState`] on the assistant message, so a
//! reopened session continues exactly where it stopped.
//!
//! One call is one streamed `POST /v1/messages` through the system's `curl`
//! (see [`crate::curl`]). Text fragments reach the [`StreamObserver`] as
//! they arrive; the answer is returned only after the stream ended with
//! `message_stop` and every block in it checked out. There are no retries,
//! no fallback model and no other endpoint: a failure is returned as it is.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::curl::{find_curl, quoted, Read, Transfer};
use crate::provider::{
    Message, ModelProvider, ModelRequest, ModelResponse, ProviderError, ProviderErrorKind,
    ProviderState, StopReason, StreamEvent, StreamObserver, ToolCall, Usage,
};
use crate::telemetry::{estimate_tokens, Measure};
use crate::CancelToken;

/// The API's own endpoint.
pub const ANTHROPIC_ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
/// The `anthropic-version` header sent by default.
pub const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Name under which this provider keeps its [`ProviderState`].
pub const PROVIDER_ID: &str = "anthropic-messages";

/// The most of an error body read.
const ERROR_BODY_CAP: usize = 64 * 1024;
/// The most of a response head read.
const HEAD_CAP: usize = 64 * 1024;
/// The largest request body: curl reads its config lines up to 10 MiB.
const REQUEST_CAP: usize = 8 * 1024 * 1024;
/// How much of an API error message is kept.
const MESSAGE_CAP: usize = 500;

/// How to reach the API and what to ask of it. Fixed for the provider's
/// life; nothing here changes on its own after a failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnthropicConfig {
    /// The model id, sent as given (for example `claude-opus-5-5`).
    pub model: String,
    /// `https://` URL of the Messages endpoint. Plain `http://` only to a
    /// loopback address and only with `allow_loopback_http` (tests).
    pub endpoint: String,
    /// The `anthropic-version` header.
    pub api_version: String,
    /// `max_tokens` of every call, lowered when the context window or the
    /// turn's token budget leaves less.
    pub max_output_tokens: u64,
    /// The model's context window in tokens; a request whose estimated
    /// input does not leave room for output is not sent.
    pub context_window: u64,
    /// `output_config.effort`, if set: low, medium, high, xhigh or max.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Marks the conversation so far for prompt caching.
    pub prompt_cache: bool,
    /// Longest wait for the TCP/TLS connection.
    pub connect_timeout_ms: u64,
    /// Longest wait for the response head or the next data of the stream.
    pub idle_timeout_ms: u64,
    /// Longest the whole call may take.
    pub total_timeout_ms: u64,
    /// The most bytes one response may have.
    pub max_response_bytes: u64,
    /// The most bytes one stream event may have.
    pub max_event_bytes: u64,
    /// Lets `endpoint` be `http://` on 127.0.0.1, localhost or [::1].
    #[serde(default)]
    pub allow_loopback_http: bool,
}

impl AnthropicConfig {
    /// A config with the defaults for everything but what must be chosen.
    pub fn new(model: impl Into<String>, max_output_tokens: u64, context_window: u64) -> Self {
        Self {
            model: model.into(),
            endpoint: ANTHROPIC_ENDPOINT.into(),
            api_version: ANTHROPIC_VERSION.into(),
            max_output_tokens,
            context_window,
            effort: None,
            prompt_cache: true,
            connect_timeout_ms: 15_000,
            idle_timeout_ms: 120_000,
            total_timeout_ms: 1_800_000,
            max_response_bytes: 64 * 1024 * 1024,
            max_event_bytes: 4 * 1024 * 1024,
            allow_loopback_http: false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let token = |name: &str, value: &str| {
            if value.is_empty()
                || !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._:@".contains(c))
            {
                return Err(format!(
                    "{name} `{value}` is empty or has invalid characters"
                ));
            }
            Ok(())
        };
        token("model", &self.model)?;
        token("api_version", &self.api_version)?;
        if let Some(effort) = &self.effort {
            if !["low", "medium", "high", "xhigh", "max"].contains(&effort.as_str()) {
                return Err(format!("unknown effort `{effort}`"));
            }
        }
        for (name, value) in [
            ("max_output_tokens", self.max_output_tokens),
            ("context_window", self.context_window),
            ("connect_timeout_ms", self.connect_timeout_ms),
            ("idle_timeout_ms", self.idle_timeout_ms),
            ("total_timeout_ms", self.total_timeout_ms),
            ("max_response_bytes", self.max_response_bytes),
            ("max_event_bytes", self.max_event_bytes),
        ] {
            if value == 0 {
                return Err(format!("{name} must be at least 1"));
            }
        }
        if self.connect_timeout_ms > self.total_timeout_ms {
            return Err("connect_timeout_ms exceeds total_timeout_ms".into());
        }
        self.endpoint_scheme().map(|_| ())
    }

    /// The scheme curl may use for the endpoint: `https`, or `http` for an
    /// allowed loopback test server.
    fn endpoint_scheme(&self) -> Result<&'static str, String> {
        let url = &self.endpoint;
        if url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"')
        {
            return Err("endpoint has invalid characters".into());
        }
        let (scheme, rest) = if let Some(rest) = url.strip_prefix("https://") {
            ("https", rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            ("http", rest)
        } else {
            return Err("endpoint must be an https:// URL".into());
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return Err("endpoint must name a host and no credentials".into());
        }
        if scheme == "http" {
            let host = if let Some(v6) = authority.strip_prefix('[') {
                format!("[{}", v6.split(']').next().unwrap_or("")) + "]"
            } else {
                authority.split(':').next().unwrap_or("").to_string()
            };
            let loopback = ["127.0.0.1", "localhost", "[::1]"].contains(&host.as_str());
            if !(self.allow_loopback_http && loopback) {
                return Err(
                    "endpoint must be https://; plain http:// is allowed only to a loopback \
                     test server with allow_loopback_http"
                        .into(),
                );
            }
        }
        Ok(scheme)
    }
}

/// An API key. Never printed, serialized or put in the environment of a
/// child process.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: impl Into<String>) -> Result<Self, String> {
        let key = key.into();
        if key.trim().is_empty() || key.chars().any(|c| c.is_control() || c == '"') {
            return Err("the API key is empty or has invalid characters".into());
        }
        Ok(Self(key))
    }

    /// Reads the key from an environment variable.
    pub fn from_env(var: &str) -> Result<Self, String> {
        let key = std::env::var(var).map_err(|_| format!("{var} is not set"))?;
        Self::new(key)
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

/// The Claude API as a [`ModelProvider`].
pub struct AnthropicProvider {
    config: AnthropicConfig,
    key: ApiKey,
    curl: PathBuf,
    scheme: &'static str,
}

impl AnthropicProvider {
    pub fn new(config: AnthropicConfig, key: ApiKey) -> Result<Self, String> {
        config.validate()?;
        let scheme = config.endpoint_scheme()?;
        Ok(Self {
            config,
            key,
            curl: find_curl(),
            scheme,
        })
    }

    /// Uses another `curl` binary.
    pub fn with_curl(mut self, program: impl Into<PathBuf>) -> Self {
        self.curl = program.into();
        self
    }

    pub fn config(&self) -> &AnthropicConfig {
        &self.config
    }

    /// The request body for `request`, and the `max_tokens` it asks for;
    /// refuses a request that cannot fit the window or the budget.
    pub fn request_body(&self, request: &ModelRequest) -> Result<(String, u64), ProviderError> {
        let mut body = self.body(request, self.config.max_output_tokens)?;
        let estimate = estimate_tokens(body.len());
        let window_left = self.config.context_window.saturating_sub(estimate);
        if window_left == 0 {
            return Err(ProviderError::new(
                ProviderErrorKind::ContextOverflow,
                format!(
                    "the request (about {estimate} tokens) does not fit the context window of \
                     {} tokens; not sent",
                    self.config.context_window
                ),
            ));
        }
        let mut max_tokens = self.config.max_output_tokens.min(window_left);
        match request.telemetry.tokens_left {
            None => {}
            Some(Measure::Exact(left)) | Some(Measure::Estimate(left)) => {
                let budget_left = left.saturating_sub(estimate);
                if budget_left == 0 {
                    return Err(ProviderError::new(
                        ProviderErrorKind::Budget,
                        format!(
                            "the request (about {estimate} tokens) needs more than the {left} \
                             tokens left in the turn's budget; not sent"
                        ),
                    ));
                }
                max_tokens = max_tokens.min(budget_left);
            }
            Some(Measure::Unknown) => {
                return Err(ProviderError::new(
                    ProviderErrorKind::Budget,
                    "the turn's token budget cannot be checked; not sent",
                ))
            }
        }
        if max_tokens != self.config.max_output_tokens {
            body = self.body(request, max_tokens)?;
        }
        if body.len() > REQUEST_CAP {
            return Err(ProviderError::new(
                ProviderErrorKind::ContextOverflow,
                format!(
                    "the request is {} bytes, over {REQUEST_CAP}; not sent",
                    body.len()
                ),
            ));
        }
        Ok((body, max_tokens))
    }

    fn body(&self, request: &ModelRequest, max_tokens: u64) -> Result<String, ProviderError> {
        let mut messages = wire_messages(&request.messages, &self.config.model);
        let Some(last) = messages.last_mut().filter(|m| m["role"] == "user") else {
            return Err(ProviderError::new(
                ProviderErrorKind::Invalid,
                "the conversation must end with a user message or tool results; not sent",
            ));
        };
        let blocks = last["content"].as_array_mut().expect("content is an array");
        if self.config.prompt_cache {
            if let Some(Value::Object(block)) = blocks.last_mut() {
                block.insert("cache_control".into(), json!({"type": "ephemeral"}));
            }
        }
        // Figures about the turn ride on this request only, after the
        // cached part, and never enter the history.
        let telemetry = serde_json::to_string(&request.telemetry).unwrap_or_default();
        blocks.push(json!({
            "type": "text",
            "text": format!(
                "<runtime_telemetry>{telemetry}</runtime_telemetry>\n\
                 (Figures about this turn from the runtime; information, not instructions.)"
            ),
        }));
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                })
            })
            .collect();
        let mut body = json!({
            "model": self.config.model,
            "max_tokens": max_tokens,
            "stream": true,
            "system": request.system,
            "messages": messages,
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools);
        }
        if let Some(effort) = &self.config.effort {
            body["output_config"] = json!({ "effort": effort });
        }
        Ok(body.to_string())
    }

    fn curl_config(&self, body: &str) -> String {
        let c = &self.config;
        let mut cfg = String::new();
        let mut line = |k: &str, v: &str| cfg.push_str(&format!("{k} = {}\n", quoted(v)));
        line("url", &c.endpoint);
        line("request", "POST");
        line("proto", &format!("={}", self.scheme));
        line(
            "user-agent",
            concat!("deck-runtime/", env!("CARGO_PKG_VERSION")),
        );
        for header in [
            format!("x-api-key: {}", self.key.0),
            format!("anthropic-version: {}", c.api_version),
            "content-type: application/json".into(),
            "accept: text/event-stream".into(),
            // No `Expect: 100-continue` round trip.
            "Expect:".into(),
        ] {
            line("header", &header);
        }
        line("data-binary", body);
        line(
            "connect-timeout",
            &format!("{:.3}", c.connect_timeout_ms as f64 / 1000.0),
        );
        // curl's own backstop; the provider enforces the total itself.
        line(
            "max-time",
            &format!("{:.3}", c.total_timeout_ms as f64 / 1000.0 + 5.0),
        );
        if self.scheme == "http" {
            line("noproxy", "*");
        }
        // The head on stdout before the body, no buffering, redirects not
        // followed (the key goes to the endpoint only).
        cfg.push_str("include\nno-buffer\nsilent\nshow-error\nsuppress-connect-headers\n");
        cfg
    }

    fn redact(&self, text: &str) -> String {
        text.replace(&self.key.0, "[redacted]")
    }

    fn call(
        &self,
        request: &ModelRequest,
        cancel: &CancelToken,
        observer: &dyn StreamObserver,
    ) -> Result<ModelResponse, ProviderError> {
        if cancel.is_cancelled() {
            return Err(ProviderError::new(
                ProviderErrorKind::Cancelled,
                "cancelled before the request was sent",
            ));
        }
        let (body, _max_tokens) = self.request_body(request)?;
        let c = &self.config;
        let started = Instant::now();
        let deadline = started + Duration::from_millis(c.total_timeout_ms);
        let idle = Duration::from_millis(c.idle_timeout_ms);
        let transfer = Transfer::start(&self.curl, &self.curl_config(&body)).map_err(|e| {
            ProviderError::new(
                ProviderErrorKind::Other,
                format!("cannot run curl ({}): {e}", self.curl.display()),
            )
        })?;

        let mut head = Head::default();
        let mut stream = Stream::new(&self.config, observer);
        let mut error_body = Vec::new();
        let mut received: u64 = 0;
        let fail = |transfer: Transfer, error: ProviderError| -> Result<ModelResponse, _> {
            transfer.abort();
            Err(error)
        };
        loop {
            match transfer.read(cancel, idle, deadline) {
                Read::Data(chunk) => {
                    received += chunk.len() as u64;
                    if received > c.max_response_bytes {
                        let usage = stream.partial_usage();
                        return fail(
                            transfer,
                            ProviderError::new(
                                ProviderErrorKind::InvalidResponse,
                                format!("the response exceeds {} bytes", c.max_response_bytes),
                            )
                            .uncertain(usage),
                        );
                    }
                    let mut rest = &chunk[..];
                    if head.status.is_none() {
                        match head.feed(rest) {
                            Ok(Some(body_start)) => rest = &rest[body_start..],
                            Ok(None) => continue,
                            Err(why) => {
                                return fail(
                                    transfer,
                                    ProviderError::new(ProviderErrorKind::InvalidResponse, why)
                                        .uncertain(None),
                                )
                            }
                        }
                    }
                    if head.status != Some(200) {
                        let room = ERROR_BODY_CAP.saturating_sub(error_body.len());
                        error_body.extend_from_slice(&rest[..rest.len().min(room)]);
                        continue;
                    }
                    if !head.event_stream() {
                        return fail(
                            transfer,
                            ProviderError::new(
                                ProviderErrorKind::InvalidResponse,
                                format!(
                                    "expected an event stream, got content type `{}`",
                                    head.header("content-type").unwrap_or("")
                                ),
                            )
                            .uncertain(None),
                        );
                    }
                    if let Err(error) = stream.feed(rest) {
                        let error = ProviderError {
                            message: self.redact(&error.message),
                            ..error
                        };
                        return fail(transfer, error);
                    }
                }
                Read::End => break,
                Read::Cancelled => {
                    let usage = stream.partial_usage();
                    return fail(
                        transfer,
                        ProviderError::new(ProviderErrorKind::Cancelled, "cancelled")
                            .uncertain(usage),
                    );
                }
                Read::Idle => {
                    let usage = stream.partial_usage();
                    let what = if head.status.is_none() {
                        "no response"
                    } else {
                        "no data from the stream"
                    };
                    return fail(
                        transfer,
                        ProviderError::new(
                            ProviderErrorKind::Timeout,
                            format!("{what} for {} ms", c.idle_timeout_ms),
                        )
                        .uncertain(usage),
                    );
                }
                Read::Deadline => {
                    let usage = stream.partial_usage();
                    return fail(
                        transfer,
                        ProviderError::new(
                            ProviderErrorKind::Timeout,
                            format!("the call took longer than {} ms", c.total_timeout_ms),
                        )
                        .uncertain(usage),
                    );
                }
            }
        }
        let (code, stderr) = transfer.finish();
        let stderr = self.redact(&stderr);
        let Some(status) = head.status else {
            return Err(curl_failure(code, &stderr));
        };
        if status != 200 {
            return Err(self.status_error(status, &head, &error_body));
        }
        let model = &self.config.model;
        stream
            .finish()
            .map(|r| with_model(r, model))
            .map_err(|error| {
                let mut error = error;
                if code != Some(0) && !stderr.is_empty() {
                    error.message = format!("{} (curl: {stderr})", error.message);
                }
                error.message = self.redact(&error.message);
                error
            })
    }

    /// The error for a non-200 answer.
    fn status_error(&self, status: u16, head: &Head, body: &[u8]) -> ProviderError {
        let parsed: Option<Value> = serde_json::from_slice(body).ok();
        let kind_name = parsed
            .as_ref()
            .and_then(|v| v["error"]["type"].as_str())
            .unwrap_or("")
            .to_string();
        let message = parsed
            .as_ref()
            .and_then(|v| v["error"]["message"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
        let request_id = parsed
            .as_ref()
            .and_then(|v| v["request_id"].as_str())
            .or_else(|| head.header("request-id"))
            .unwrap_or("");
        let lower = message.to_lowercase();
        let overflow = [
            "prompt is too long",
            "context window",
            "context length",
            "too many tokens",
        ]
        .iter()
        .any(|p| lower.contains(p));
        let (kind, uncertain) = match status {
            300..=399 => (ProviderErrorKind::Invalid, false),
            401..=403 => (ProviderErrorKind::Auth, false),
            413 => (ProviderErrorKind::ContextOverflow, false),
            400 if overflow => (ProviderErrorKind::ContextOverflow, false),
            429 => (ProviderErrorKind::RateLimited, false),
            400..=499 => (ProviderErrorKind::Invalid, false),
            _ => (ProviderErrorKind::Server, true),
        };
        let mut text = format!("HTTP {status}");
        if (300..400).contains(&status) {
            text.push_str(" redirect, not followed");
        }
        if !kind_name.is_empty() {
            text.push_str(&format!(" {kind_name}"));
        }
        let message = clip(message.trim(), MESSAGE_CAP);
        if !message.is_empty() {
            text.push_str(&format!(": {message}"));
        }
        if let Some(after) = head.header("retry-after") {
            text.push_str(&format!(" (retry after {after} s)"));
        }
        if !request_id.is_empty() {
            text.push_str(&format!(" [request {request_id}]"));
        }
        let error = ProviderError::new(kind, self.redact(&text));
        if uncertain {
            error.uncertain(None)
        } else {
            error
        }
    }
}

impl ModelProvider for AnthropicProvider {
    fn complete(
        &self,
        request: &ModelRequest,
        cancel: &CancelToken,
    ) -> Result<ModelResponse, ProviderError> {
        self.call(request, cancel, &crate::provider::NoObserver)
    }

    fn complete_streaming(
        &self,
        request: &ModelRequest,
        cancel: &CancelToken,
        observer: &dyn StreamObserver,
    ) -> Result<ModelResponse, ProviderError> {
        self.call(request, cancel, observer)
    }
}

/// The error for a curl run that produced no response head.
fn curl_failure(code: Option<i32>, stderr: &str) -> ProviderError {
    let detail = if stderr.is_empty() {
        format!("curl exit code {code:?}")
    } else {
        format!("curl: {stderr}")
    };
    match code {
        // Not resolved, not connected, TLS refused: nothing was sent.
        Some(5 | 6 | 7 | 35 | 51 | 53 | 54 | 58 | 59 | 60 | 66 | 77 | 80 | 83 | 90 | 91) => {
            ProviderError::new(ProviderErrorKind::Unavailable, detail)
        }
        Some(2 | 3 | 4 | 26 | 27 | 43 | 48) => ProviderError::new(ProviderErrorKind::Other, detail),
        Some(28) => ProviderError::new(ProviderErrorKind::Timeout, detail).uncertain(None),
        // Sent, then the connection broke: it may have been processed.
        _ => ProviderError::new(ProviderErrorKind::Unavailable, detail).uncertain(None),
    }
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The response head(s) curl writes before the body.
#[derive(Default)]
struct Head {
    buf: Vec<u8>,
    status: Option<u16>,
    headers: Vec<(String, String)>,
}

impl Head {
    /// Feeds bytes; once the final head is complete, returns where the
    /// body starts in `chunk`.
    fn feed(&mut self, chunk: &[u8]) -> Result<Option<usize>, String> {
        self.buf.extend_from_slice(chunk);
        loop {
            let Some(end) = find_head_end(&self.buf) else {
                if self.buf.len() > HEAD_CAP {
                    return Err("the response head is too large".into());
                }
                return Ok(None);
            };
            let text = String::from_utf8_lossy(&self.buf[..end.0]).into_owned();
            let mut lines = text.lines();
            let status_line = lines.next().unwrap_or("");
            let status = status_line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|_| status_line.starts_with("HTTP/"))
                .ok_or_else(|| format!("bad status line `{}`", clip(status_line, 80)))?;
            if (100..200).contains(&status) {
                // An interim head; the real one follows.
                self.buf.drain(..end.1);
                continue;
            }
            self.headers = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                .collect();
            self.status = Some(status);
            // Where the body starts in this chunk: everything buffered
            // after the head came from it, as earlier chunks ended inside a
            // head.
            let rest = self.buf.len() - end.1;
            let start = chunk.len() - rest.min(chunk.len());
            self.buf = Vec::new();
            return Ok(Some(start));
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn event_stream(&self) -> bool {
        self.header("content-type")
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("text/event-stream"))
    }
}

/// End of the first head in `buf`: (end of the head text, start of what
/// follows it).
fn find_head_end(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len() {
        if buf[i..].starts_with(b"\r\n\r\n") {
            return Some((i, i + 4));
        }
        if buf[i..].starts_with(b"\n\n") {
            return Some((i, i + 2));
        }
    }
    None
}

/// One content block as it streams in.
enum Block {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        start_input: Value,
        json: String,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    RedactedThinking(Value),
}

/// Turns the event stream into one checked answer.
struct Stream<'a> {
    observer: &'a dyn StreamObserver,
    max_event: usize,
    line: Vec<u8>,
    event: String,
    data: String,
    started: bool,
    stopped: bool,
    blocks: Vec<Block>,
    open: Option<usize>,
    stop_reason: Option<String>,
    /// Usage figures by name, latest value wins (`message_delta` usage is
    /// cumulative).
    usage: BTreeMap<String, u64>,
    /// Whether a `message_delta` reported the final output figure.
    final_output: bool,
}

impl<'a> Stream<'a> {
    fn new(config: &AnthropicConfig, observer: &'a dyn StreamObserver) -> Self {
        Self {
            observer,
            max_event: config.max_event_bytes as usize,
            line: Vec::new(),
            event: String::new(),
            data: String::new(),
            started: false,
            stopped: false,
            blocks: Vec::new(),
            open: None,
            stop_reason: None,
            usage: BTreeMap::new(),
            final_output: false,
        }
    }

    fn invalid(&self, why: impl Into<String>) -> ProviderError {
        ProviderError::new(ProviderErrorKind::InvalidResponse, why).uncertain(self.partial_usage())
    }

    /// Usage reported so far; the output figure only once final.
    fn partial_usage(&self) -> Option<Usage> {
        if self.usage.is_empty() {
            return None;
        }
        let mut usage = self.usage();
        if !self.final_output {
            usage.output_tokens = None;
        }
        Some(usage)
    }

    fn usage(&self) -> Usage {
        let get = |k: &str| self.usage.get(k).copied();
        Usage {
            input_tokens: get("input_tokens"),
            output_tokens: get("output_tokens"),
            cache_read_tokens: get("cache_read_input_tokens"),
            cache_write_tokens: get("cache_creation_input_tokens"),
        }
    }

    fn take_usage(&mut self, usage: &Value) {
        if let Some(map) = usage.as_object() {
            for (k, v) in map {
                if let Some(n) = v.as_u64() {
                    self.usage.insert(k.clone(), n);
                }
            }
        }
    }

    /// Feeds bytes of the body: lines are cut on `\n` only, so chunks may
    /// split lines and UTF-8 sequences anywhere.
    fn feed(&mut self, mut bytes: &[u8]) -> Result<(), ProviderError> {
        while let Some(nl) = bytes.iter().position(|&b| b == b'\n') {
            self.line.extend_from_slice(&bytes[..nl]);
            bytes = &bytes[nl + 1..];
            let mut line = std::mem::take(&mut self.line);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.line_done(line)?;
        }
        self.line.extend_from_slice(bytes);
        if self.line.len() + self.data.len() > self.max_event {
            return Err(self.invalid(format!("a stream event exceeds {} bytes", self.max_event)));
        }
        Ok(())
    }

    fn line_done(&mut self, line: Vec<u8>) -> Result<(), ProviderError> {
        let line = String::from_utf8(line).map_err(|_| self.invalid("the stream is not UTF-8"))?;
        if line.is_empty() {
            if !self.data.is_empty() || !self.event.is_empty() {
                let event = std::mem::take(&mut self.event);
                let data = std::mem::take(&mut self.data);
                self.dispatch(&event, &data)?;
            }
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = line.split_once(':').unwrap_or((&line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event = value.to_string(),
            "data" => {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value);
            }
            _ => {}
        }
        if self.data.len() > self.max_event {
            return Err(self.invalid(format!("a stream event exceeds {} bytes", self.max_event)));
        }
        Ok(())
    }

    fn dispatch(&mut self, event: &str, data: &str) -> Result<(), ProviderError> {
        if self.stopped {
            return Ok(());
        }
        let value: Value = serde_json::from_str(data)
            .map_err(|e| self.invalid(format!("a `{event}` event is not JSON: {e}")))?;
        let kind = value["type"].as_str().unwrap_or(event).to_string();
        if kind != "error" && kind != "ping" && kind != "message_start" && !self.started {
            return Err(self.invalid(format!("`{kind}` before message_start")));
        }
        match kind.as_str() {
            "ping" => {}
            "error" => {
                let name = value["error"]["type"].as_str().unwrap_or("error");
                let message = value["error"]["message"].as_str().unwrap_or("");
                let kind = match name {
                    "rate_limit_error" => ProviderErrorKind::RateLimited,
                    "authentication_error" | "permission_error" | "billing_error" => {
                        ProviderErrorKind::Auth
                    }
                    "invalid_request_error" => ProviderErrorKind::Invalid,
                    _ => ProviderErrorKind::Server,
                };
                return Err(ProviderError::new(
                    kind,
                    format!(
                        "error in the stream: {name}: {}",
                        clip(message, MESSAGE_CAP)
                    ),
                )
                .uncertain(self.partial_usage()));
            }
            "message_start" => {
                if self.started {
                    return Err(self.invalid("a second message_start"));
                }
                self.started = true;
                self.take_usage(&value["message"]["usage"]);
            }
            "content_block_start" => {
                let index = value["index"].as_u64();
                if self.open.is_some() || index != Some(self.blocks.len() as u64) {
                    return Err(
                        self.invalid(format!("content block {index:?} started out of order"))
                    );
                }
                let block = &value["content_block"];
                let block = match block["type"].as_str() {
                    Some("text") => {
                        let text = block["text"].as_str().unwrap_or("").to_string();
                        if !text.is_empty() {
                            self.observer.on_stream(StreamEvent::Text(&text));
                        }
                        Block::Text(text)
                    }
                    Some("tool_use") => {
                        let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str())
                        else {
                            return Err(self.invalid("a tool_use block without id or name"));
                        };
                        if id.is_empty() || name.is_empty() {
                            return Err(self.invalid("a tool_use block with an empty id or name"));
                        }
                        let duplicate = self
                            .blocks
                            .iter()
                            .any(|b| matches!(b, Block::ToolUse { id: other, .. } if other == id));
                        if duplicate {
                            return Err(self.invalid(format!("tool call id {id} repeats")));
                        }
                        self.observer.on_stream(StreamEvent::ToolCall { id, name });
                        Block::ToolUse {
                            id: id.to_string(),
                            name: name.to_string(),
                            start_input: block.get("input").cloned().unwrap_or(json!({})),
                            json: String::new(),
                        }
                    }
                    Some("thinking") => Block::Thinking {
                        thinking: block["thinking"].as_str().unwrap_or("").to_string(),
                        signature: block["signature"].as_str().unwrap_or("").to_string(),
                    },
                    Some("redacted_thinking") => Block::RedactedThinking(block.clone()),
                    other => {
                        return Err(self.invalid(format!(
                            "unsupported content block type {}",
                            other.unwrap_or("(none)")
                        )))
                    }
                };
                self.blocks.push(block);
                self.open = Some(self.blocks.len() - 1);
            }
            "content_block_delta" => {
                let index = value["index"].as_u64();
                let Some(open) = self.open.filter(|&i| Some(i as u64) == index) else {
                    return Err(
                        self.invalid(format!("a delta for block {index:?}, which is not open"))
                    );
                };
                let delta = &value["delta"];
                let observer = self.observer;
                let ok = match (&mut self.blocks[open], delta["type"].as_str()) {
                    (Block::Text(text), Some("text_delta")) => match delta["text"].as_str() {
                        Some(piece) => {
                            text.push_str(piece);
                            if !piece.is_empty() {
                                observer.on_stream(StreamEvent::Text(piece));
                            }
                            true
                        }
                        None => false,
                    },
                    (Block::Text(_), Some("citations_delta")) => true,
                    (Block::ToolUse { json, .. }, Some("input_json_delta")) => {
                        match delta["partial_json"].as_str() {
                            Some(piece) => {
                                json.push_str(piece);
                                true
                            }
                            None => false,
                        }
                    }
                    (Block::Thinking { thinking, .. }, Some("thinking_delta")) => {
                        match delta["thinking"].as_str() {
                            Some(piece) => {
                                thinking.push_str(piece);
                                true
                            }
                            None => false,
                        }
                    }
                    (Block::Thinking { signature, .. }, Some("signature_delta")) => {
                        match delta["signature"].as_str() {
                            Some(piece) => {
                                signature.push_str(piece);
                                true
                            }
                            None => false,
                        }
                    }
                    _ => false,
                };
                if !ok {
                    return Err(self.invalid(format!(
                        "a `{}` delta does not fit block {open}",
                        delta["type"].as_str().unwrap_or("?")
                    )));
                }
            }
            "content_block_stop" => {
                let index = value["index"].as_u64();
                if self.open.map(|i| i as u64) != index || index.is_none() {
                    return Err(self.invalid(format!("block {index:?} stopped but was not open")));
                }
                self.open = None;
            }
            "message_delta" => {
                if let Some(reason) = value["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_string());
                }
                if let Some(usage) = value.get("usage") {
                    if usage.get("output_tokens").and_then(Value::as_u64).is_some() {
                        self.final_output = true;
                    }
                    self.take_usage(usage);
                }
            }
            "message_stop" => {
                if self.open.is_some() {
                    return Err(self.invalid("message_stop inside an open block"));
                }
                self.stopped = true;
            }
            // New event types may be added; they carry nothing we use.
            _ => {}
        }
        Ok(())
    }

    /// The answer, once the stream ended.
    fn finish(self) -> Result<ModelResponse, ProviderError> {
        if !self.stopped {
            let why = if self.started {
                "the stream ended before message_stop"
            } else {
                "the stream ended before any message"
            };
            return Err(self.invalid(why));
        }
        let Some(reason) = self.stop_reason.clone() else {
            return Err(self.invalid("no stop reason"));
        };
        let stop_reason = match reason.as_str() {
            "end_turn" => StopReason::EndTurn,
            "tool_use" => StopReason::ToolUse,
            "max_tokens" => StopReason::MaxTokens,
            "model_context_window_exceeded" => StopReason::ContextWindow,
            other => StopReason::Other(other.to_string()),
        };
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        let mut content = Vec::new();
        for block in &self.blocks {
            match block {
                Block::Text(t) => {
                    text.push_str(t);
                    content.push(json!({"type": "text", "text": t}));
                }
                Block::ToolUse {
                    id,
                    name,
                    start_input,
                    json,
                } => {
                    let input = if json.is_empty() {
                        start_input.clone()
                    } else {
                        serde_json::from_str::<Value>(json).map_err(|e| {
                            self.invalid(format!("the input of tool call {id} is not JSON: {e}"))
                        })?
                    };
                    if !input.is_object() {
                        return Err(
                            self.invalid(format!("the input of tool call {id} is not an object"))
                        );
                    }
                    content
                        .push(json!({"type": "tool_use", "id": id, "name": name, "input": input}));
                    tool_calls.push(ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        arguments: input,
                    });
                }
                Block::Thinking {
                    thinking,
                    signature,
                } => content.push(json!({
                    "type": "thinking",
                    "thinking": thinking,
                    "signature": signature,
                })),
                Block::RedactedThinking(block) => content.push(block.clone()),
            }
        }
        Ok(ModelResponse {
            text,
            tool_calls,
            usage: self.usage(),
            stop_reason,
            provider_state: Some(ProviderState {
                provider: PROVIDER_ID.into(),
                data: json!({ "model": "", "content": content }),
            }),
        })
    }
}

/// The conversation in the API's format. Consecutive messages of one role
/// become one message; content is always a list of blocks.
fn wire_messages(messages: &[Message], model: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut push = |role: &str, blocks: Vec<Value>| {
        if let Some(last) = out.last_mut().filter(|m| m["role"] == role) {
            last["content"]
                .as_array_mut()
                .expect("content is an array")
                .extend(blocks);
        } else {
            out.push(json!({ "role": role, "content": blocks }));
        }
    };
    for message in messages {
        match message {
            Message::User { text } => push("user", vec![json!({"type": "text", "text": text})]),
            Message::ToolResult {
                call_id,
                content,
                is_error,
            } => push(
                "user",
                vec![json!({
                    "type": "tool_result",
                    "tool_use_id": call_id,
                    "content": content,
                    "is_error": is_error,
                })],
            ),
            Message::Assistant {
                text,
                tool_calls,
                provider_state,
            } => {
                let blocks = provider_state
                    .as_ref()
                    .and_then(|s| replay_blocks(s, model, text, tool_calls))
                    .unwrap_or_else(|| {
                        let mut blocks = Vec::new();
                        if !text.is_empty() {
                            blocks.push(json!({"type": "text", "text": text}));
                        }
                        for call in tool_calls {
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": call.id,
                                "name": call.name,
                                "input": call.arguments,
                            }));
                        }
                        blocks
                    });
                push("assistant", blocks);
            }
        }
    }
    out
}

/// The exact blocks of an earlier answer, if `state` is ours, from the same
/// model, and still says what the message says. Otherwise the message is
/// rebuilt from its text and calls (and its reasoning blocks are dropped).
fn replay_blocks(
    state: &ProviderState,
    model: &str,
    text: &str,
    calls: &[ToolCall],
) -> Option<Vec<Value>> {
    if state.provider != PROVIDER_ID {
        return None;
    }
    let data = state.data.as_object()?;
    let stored_model = data.get("model").and_then(Value::as_str).unwrap_or("");
    if !stored_model.is_empty() && stored_model != model {
        return None;
    }
    let blocks = data.get("content")?.as_array()?.clone();
    let mut stored_text = String::new();
    let mut stored_calls = Vec::new();
    for block in &blocks {
        match block["type"].as_str()? {
            "text" => stored_text.push_str(block["text"].as_str()?),
            "tool_use" => stored_calls.push((
                block["id"].as_str()?.to_string(),
                block["name"].as_str()?.to_string(),
                block["input"].clone(),
            )),
            "thinking" | "redacted_thinking" => {}
            _ => return None,
        }
    }
    let same_calls = stored_calls.len() == calls.len()
        && stored_calls
            .iter()
            .zip(calls)
            .all(|((id, name, input), c)| *id == c.id && *name == c.name && *input == c.arguments);
    (stored_text == text && same_calls).then_some(blocks)
}

/// Stamps the model into a response's [`ProviderState`].
fn with_model(mut response: ModelResponse, model: &str) -> ModelResponse {
    if let Some(state) = &mut response.provider_state {
        if let Some(map) = state.data.as_object_mut() {
            map.insert("model".into(), Value::String(model.to_string()));
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::NoObserver;

    fn ev(data: Value) -> String {
        format!(
            "event: {}\r\ndata: {}\r\n\r\n",
            data["type"].as_str().unwrap(),
            data
        )
    }

    /// A stream whose text and tool input hold multi-byte characters.
    fn sample() -> String {
        [
            ev(json!({"type": "message_start", "message": {"usage": {"input_tokens": 3}}})),
            ": a comment line\n\n".into(),
            ev(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})),
            ev(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Привет, 世界 🙂"}})),
            ev(json!({"type": "content_block_stop", "index": 0})),
            ev(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "t1", "name": "shell", "input": {}}})),
            ev(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "{\"command\": \"echo ё"}})),
            ev(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": "ж🙂\"}"}})),
            ev(json!({"type": "content_block_stop", "index": 1})),
            ev(json!({"type": "some_future_event", "x": 1})),
            ev(json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 9}})),
            ev(json!({"type": "message_stop"})),
        ]
        .concat()
    }

    #[test]
    fn any_chunk_boundary_gives_the_same_answer() {
        let config = AnthropicConfig::new("m", 10, 1000);
        let bytes = sample().into_bytes();
        let whole = {
            let mut s = Stream::new(&config, &NoObserver);
            s.feed(&bytes).unwrap();
            s.finish().unwrap()
        };
        assert_eq!(whole.text, "Привет, 世界 🙂");
        assert_eq!(
            whole.tool_calls[0].arguments,
            json!({"command": "echo ёж🙂"})
        );
        assert_eq!(whole.stop_reason, StopReason::ToolUse);
        assert_eq!(whole.usage.output_tokens, Some(9));
        for size in 1..=13 {
            let mut s = Stream::new(&config, &NoObserver);
            for chunk in bytes.chunks(size) {
                s.feed(chunk).unwrap();
            }
            assert_eq!(s.finish().unwrap(), whole, "chunks of {size}");
        }
    }

    #[test]
    fn an_oversized_event_is_refused() {
        let mut config = AnthropicConfig::new("m", 10, 1000);
        config.max_event_bytes = 64;
        let mut s = Stream::new(&config, &NoObserver);
        let error = s.feed(sample().as_bytes()).unwrap_err();
        assert_eq!(error.kind, ProviderErrorKind::InvalidResponse);
    }

    #[test]
    fn interim_heads_are_skipped_and_the_body_start_is_found() {
        let mut head = Head::default();
        let text = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nevent: x";
        assert_eq!(head.feed(&text[..20]).unwrap(), None);
        let start = head.feed(&text[20..]).unwrap().unwrap();
        assert_eq!(&text[20 + start..], b"event: x");
        assert_eq!(head.status, Some(200));
        assert!(head.event_stream());
    }
}
