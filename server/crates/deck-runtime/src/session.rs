//! A session and its agent loop.
//!
//! One turn: the user's input is added to the working context; the model is
//! called with it; each tool call it asks for is checked and run in order,
//! its result added; the model is called again — until it answers without
//! a tool call, the turn is cancelled, a limit is reached, or something
//! fails. Every step is journaled before it takes effect, and the working
//! context is changed only by applying journaled events, so a reopened
//! session rebuilds exactly the same context.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::context::{ContextError, ContextSnapshot, WorkingContext};
use crate::exec::{ExecError, Executor, ShellOutput, ShellRequest, ShellStatus};
use crate::journal::{
    read_versioned, write_versioned, Event, EventRecord, Journal, Limit, StoreError, StoredContext,
    ToolOutcome, TurnOutcome, CONTEXT_FILE, SESSION_FILE,
};
use crate::provider::{
    Message, ModelProvider, ModelRequest, ModelResponse, ProviderErrorKind, ToolCall,
    ToolDefinition,
};
use crate::telemetry::{
    add_known, estimate_tokens, IterationMetrics, Measure, Pricing, TelemetrySummary,
};
use crate::CancelToken;

/// Name of the one tool.
pub const SHELL_TOOL: &str = "shell";

/// Limits of one turn, enforced by the runtime, not by the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub max_model_calls: u32,
    pub max_tool_calls: u32,
    /// Input plus output tokens per turn, as reported; not enforced while
    /// the provider leaves them unknown.
    pub max_turn_tokens: Option<u64>,
    /// Timeout of a command that names none.
    pub default_timeout_ms: u64,
    /// The most a command may ask for.
    pub max_timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_model_calls: 50,
            max_tool_calls: 100,
            max_turn_tokens: None,
            default_timeout_ms: 120_000,
            max_timeout_ms: 600_000,
        }
    }
}

/// Fixed for the life of a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionConfig {
    /// The protected system layer.
    pub system: String,
    pub limits: Limits,
    pub pricing: Option<Pricing>,
}

/// The default system layer: where the model is, what it has, when it is
/// done. No plan, checklist or method is imposed.
pub fn default_system_prompt(workdir: &Path) -> String {
    let (os, shell) = if cfg!(windows) {
        ("Windows", "cmd.exe")
    } else if cfg!(target_os = "macos") {
        ("macOS", "/bin/sh")
    } else {
        ("Linux", "/bin/sh")
    };
    format!(
        "You work on a {os} machine in the directory {dir}.\n\
         You have one tool, `{SHELL_TOOL}`: it runs a command with {shell} in that \
         directory and returns its exit code and output; long output is cut in the \
         middle. Choose your own approach. You may combine steps into one script, \
         filter large output before reading it, and keep big results in files.\n\
         Each request carries figures about this turn (tokens, time, calls left).\n\
         When the task is done, or cannot be done, answer without calling a tool; \
         that answer ends the turn.",
        dir = workdir.display()
    )
}

fn shell_tool(limits: &Limits) -> ToolDefinition {
    ToolDefinition {
        name: SHELL_TOOL.into(),
        description: format!(
            "Run a command in the working directory. Returns exit code, stdout and \
             stderr. timeout_ms defaults to {} and is capped at {}; on timeout the \
             command and everything it started are killed.",
            limits.default_timeout_ms, limits.max_timeout_ms
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string"},
                "timeout_ms": {"type": "integer", "minimum": 1}
            },
            "required": ["command"]
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    /// Another turn of this session is running.
    TurnInProgress,
    Context(ContextError),
    Storage(StoreError),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeError::TurnInProgress => write!(f, "a turn is already running"),
            RuntimeError::Context(e) => e.fmt(f),
            RuntimeError::Storage(e) => e.fmt(f),
        }
    }
}

impl From<StoreError> for RuntimeError {
    fn from(e: StoreError) -> Self {
        RuntimeError::Storage(e)
    }
}

/// What a finished turn reports.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnReport {
    pub turn: u64,
    pub outcome: TurnOutcome,
    pub iterations: Vec<IterationMetrics>,
}

struct State {
    journal: Journal,
    context: WorkingContext,
    turn: u64,
    last_context_tokens: Measure,
}

impl State {
    /// Journals an event, then applies it to the context.
    fn record(&mut self, event: Event) -> Result<(), StoreError> {
        let record = self.journal.append(event)?;
        apply(&mut self.context, &record.event);
        Ok(())
    }

    fn save_context(&self, dir: &Path) -> Result<(), StoreError> {
        write_versioned(
            dir,
            CONTEXT_FILE,
            &StoredContext {
                journal_seq: self.journal.last_seq(),
                snapshot: self.context.snapshot(),
            },
        )
    }
}

/// The only way the working context changes.
fn apply(context: &mut WorkingContext, event: &Event) {
    match event {
        Event::TurnStarted { input, .. } => context.push(Message::User {
            text: input.clone(),
        }),
        Event::ModelResponded { response, .. } => context.push(Message::Assistant {
            text: response.text.clone(),
            tool_calls: response.tool_calls.clone(),
        }),
        Event::ToolResult {
            call_id,
            content,
            is_error,
            ..
        } => context.push(Message::ToolResult {
            call_id: call_id.clone(),
            content: content.clone(),
            is_error: *is_error,
        }),
        Event::ContextReplaced { messages, .. } => context.replace(messages.clone()),
        _ => {}
    }
}

/// Releases the session's turn slot when dropped.
struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct Session {
    dir: PathBuf,
    config: SessionConfig,
    provider: Arc<dyn ModelProvider>,
    executor: Arc<dyn Executor>,
    busy: AtomicBool,
    state: Mutex<State>,
}

impl Session {
    /// Starts a new session in `dir`, which is created and must be empty.
    pub fn create(
        dir: impl Into<PathBuf>,
        config: SessionConfig,
        provider: Arc<dyn ModelProvider>,
        executor: Arc<dyn Executor>,
    ) -> Result<Self, RuntimeError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(StoreError::from)?;
        if std::fs::read_dir(&dir)
            .map_err(StoreError::from)?
            .next()
            .is_some()
        {
            return Err(StoreError::Io(format!("{} is not empty", dir.display())).into());
        }
        write_versioned(&dir, SESSION_FILE, &config)?;
        let journal = Journal::create(&dir)?;
        let state = State {
            journal,
            context: WorkingContext::new(config.system.clone()),
            turn: 0,
            last_context_tokens: Measure::Unknown,
        };
        state.save_context(&dir)?;
        Ok(Self::with_state(dir, config, provider, executor, state))
    }

    /// Reopens a session. A turn the process did not finish is closed as
    /// [`TurnOutcome::Interrupted`]; a call that had started gets an
    /// "outcome unknown" result and is not run again.
    pub fn open(
        dir: impl Into<PathBuf>,
        provider: Arc<dyn ModelProvider>,
        executor: Arc<dyn Executor>,
    ) -> Result<Self, RuntimeError> {
        let dir = dir.into();
        let config: SessionConfig = read_versioned(&dir, SESSION_FILE)?;
        let journal = Journal::load(&dir)?;

        let stored = match read_versioned::<StoredContext>(&dir, CONTEXT_FILE) {
            Ok(stored) if stored.journal_seq <= journal.last_seq() => Some(stored),
            Ok(_) | Err(StoreError::Io(_)) | Err(StoreError::Corrupt(_)) => None,
            Err(e) => return Err(e.into()),
        };
        let (mut context, from) = match stored {
            Some(s) => (WorkingContext::from_snapshot(s.snapshot), s.journal_seq),
            None => (WorkingContext::new(config.system.clone()), 0),
        };
        for record in &journal.records()[from as usize..] {
            apply(&mut context, &record.event);
        }

        let mut turn = 0;
        let mut open_turn = None;
        let mut started = Vec::new();
        for record in journal.records() {
            match &record.event {
                Event::TurnStarted { turn: t, .. } => {
                    turn = *t;
                    open_turn = Some(*t);
                    started.clear();
                }
                Event::TurnFinished { .. } => open_turn = None,
                Event::ToolStarted { call_id, .. } => started.push(call_id.clone()),
                _ => {}
            }
        }

        let mut state = State {
            journal,
            context,
            turn,
            last_context_tokens: Measure::Unknown,
        };
        if let Some(turn) = open_turn {
            for call in state.context.open_calls() {
                let (outcome, content) = if started.contains(&call.id) {
                    (
                        ToolOutcome::Unknown,
                        "interrupted while running: its effect is unknown and it was not run again"
                            .to_string(),
                    )
                } else {
                    (
                        ToolOutcome::Skipped,
                        "not run: the session was interrupted".to_string(),
                    )
                };
                state.record(Event::ToolResult {
                    turn,
                    call_id: call.id,
                    outcome,
                    content,
                    is_error: true,
                })?;
            }
            state.record(Event::TurnFinished {
                turn,
                outcome: TurnOutcome::Interrupted,
            })?;
        }
        state.save_context(&dir)?;
        Ok(Self::with_state(dir, config, provider, executor, state))
    }

    fn with_state(
        dir: PathBuf,
        config: SessionConfig,
        provider: Arc<dyn ModelProvider>,
        executor: Arc<dyn Executor>,
        state: State,
    ) -> Self {
        Self {
            dir,
            config,
            provider,
            executor,
            busy: AtomicBool::new(false),
            state: Mutex::new(state),
        }
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    pub fn snapshot(&self) -> ContextSnapshot {
        self.lock().context.snapshot()
    }

    /// The full journal; context edits never remove anything from it.
    pub fn history(&self) -> Vec<EventRecord> {
        self.lock().journal.records().to_vec()
    }

    /// Replaces the history of the working context, between turns only.
    /// Returns the new revision; on any error nothing changes.
    pub fn replace_history(
        &self,
        expected_revision: u64,
        messages: Vec<Message>,
    ) -> Result<u64, RuntimeError> {
        let _busy = self
            .claim()
            .map_err(|_| RuntimeError::Context(ContextError::TurnInProgress))?;
        let mut state = self.lock();
        state
            .context
            .check_replacement(expected_revision, &messages)
            .map_err(RuntimeError::Context)?;
        state.record(Event::ContextReplaced {
            from_revision: expected_revision,
            messages,
        })?;
        state.save_context(&self.dir)?;
        Ok(state.context.revision())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn claim(&self) -> Result<Busy<'_>, RuntimeError> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(RuntimeError::TurnInProgress);
        }
        Ok(Busy(&self.busy))
    }

    fn record(&self, event: Event) -> Result<(), RuntimeError> {
        Ok(self.lock().record(event)?)
    }

    /// Runs one user turn to its end. `Err` only for a competing turn or a
    /// storage failure; every other end is a [`TurnOutcome`].
    pub fn run_turn(&self, input: &str, cancel: &CancelToken) -> Result<TurnReport, RuntimeError> {
        let _busy = self.claim()?;
        let turn = {
            let mut state = self.lock();
            let turn = state.turn + 1;
            state.record(Event::TurnStarted {
                turn,
                input: input.to_string(),
            })?;
            state.turn = turn;
            turn
        };
        let mut run = Turn {
            session: self,
            turn,
            cancel,
            started: Instant::now(),
            model_calls: 0,
            tool_calls: 0,
            input_tokens: Some(0),
            output_tokens: Some(0),
            cache_read_tokens: Some(0),
            cost: Some(0.0),
            iterations: Vec::new(),
        };
        let outcome = run.run()?;
        let iterations = run.iterations;
        let mut state = self.lock();
        state.record(Event::TurnFinished {
            turn,
            outcome: outcome.clone(),
        })?;
        state.save_context(&self.dir)?;
        Ok(TurnReport {
            turn,
            outcome,
            iterations,
        })
    }
}

/// The running state of one turn.
struct Turn<'a> {
    session: &'a Session,
    turn: u64,
    cancel: &'a CancelToken,
    started: Instant,
    model_calls: u32,
    tool_calls: u32,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cost: Option<f64>,
    iterations: Vec<IterationMetrics>,
}

impl Turn<'_> {
    fn limits(&self) -> &Limits {
        &self.session.config.limits
    }

    fn tokens_left(&self) -> Option<u64> {
        let budget = self.limits().max_turn_tokens?;
        let used = add_known(self.input_tokens, self.output_tokens).unwrap_or(0);
        Some(budget.saturating_sub(used))
    }

    /// Why no more work may start, if any.
    fn stop_before_tool(&self) -> Option<TurnOutcome> {
        if self.cancel.is_cancelled() {
            Some(TurnOutcome::Cancelled)
        } else if self.tool_calls >= self.limits().max_tool_calls {
            Some(budget(Limit::ToolCalls))
        } else if self.tokens_left() == Some(0) {
            Some(budget(Limit::Tokens))
        } else {
            None
        }
    }

    fn stop_before_model(&self) -> Option<TurnOutcome> {
        if self.cancel.is_cancelled() {
            Some(TurnOutcome::Cancelled)
        } else if self.model_calls >= self.limits().max_model_calls {
            Some(budget(Limit::ModelCalls))
        } else if self.tokens_left() == Some(0) {
            Some(budget(Limit::Tokens))
        } else {
            None
        }
    }

    fn summary(&self, context_tokens: Measure) -> TelemetrySummary {
        let limits = self.limits();
        TelemetrySummary {
            context_tokens,
            turn_input_tokens: self.input_tokens,
            turn_output_tokens: self.output_tokens,
            turn_cache_read_tokens: self.cache_read_tokens,
            turn_cost_usd: self.cost.filter(|_| self.session.config.pricing.is_some()),
            turn_elapsed_ms: self.started.elapsed().as_millis() as u64,
            model_calls: self.model_calls,
            tool_calls: self.tool_calls,
            model_calls_left: limits.max_model_calls.saturating_sub(self.model_calls),
            tool_calls_left: limits.max_tool_calls.saturating_sub(self.tool_calls),
            tokens_left: self.tokens_left(),
        }
    }

    fn run(&mut self) -> Result<TurnOutcome, RuntimeError> {
        loop {
            if let Some(outcome) = self.stop_before_model() {
                return Ok(outcome);
            }
            let request = {
                let state = self.session.lock();
                ModelRequest {
                    system: state.context.system().to_string(),
                    messages: state.context.messages().to_vec(),
                    tools: vec![shell_tool(self.limits())],
                    telemetry: self.summary(state.last_context_tokens),
                }
            };
            self.model_calls += 1;
            let iteration = self.model_calls;
            let model_started = Instant::now();
            let response = self.session.provider.complete(&request, self.cancel);
            let model_ms = model_started.elapsed().as_millis() as u64;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let outcome = if error.kind == ProviderErrorKind::Cancelled {
                        TurnOutcome::Cancelled
                    } else {
                        TurnOutcome::Failed {
                            error: format!("model provider: {error}"),
                        }
                    };
                    self.session.record(Event::ProviderFailed {
                        turn: self.turn,
                        iteration,
                        error,
                    })?;
                    return Ok(outcome);
                }
            };
            if let Err(reason) = self.check_response(&response) {
                self.session.record(Event::ResponseRejected {
                    turn: self.turn,
                    iteration,
                    reason: reason.clone(),
                    response,
                })?;
                return Ok(TurnOutcome::Failed {
                    error: format!("invalid model response: {reason}"),
                });
            }
            self.session.record(Event::ModelResponded {
                turn: self.turn,
                iteration,
                response: response.clone(),
            })?;

            let usage = response.usage;
            self.input_tokens = add_known(self.input_tokens, usage.input_tokens);
            self.output_tokens = add_known(self.output_tokens, usage.output_tokens);
            self.cache_read_tokens = add_known(self.cache_read_tokens, usage.cache_read_tokens);
            let cost = self.session.config.pricing.and_then(|p| p.estimate(&usage));
            self.cost = self.cost.zip(cost).map(|(a, b)| a + b);
            let context_tokens = match usage.input_tokens {
                Some(n) => Measure::Exact(
                    n + usage.cache_read_tokens.unwrap_or(0)
                        + usage.cache_write_tokens.unwrap_or(0),
                ),
                None => Measure::Estimate(estimate_tokens(
                    request.system.len()
                        + serde_json::to_string(&request.messages)
                            .map(|s| s.len())
                            .unwrap_or(0),
                )),
            };

            let tools_started = Instant::now();
            let mut stopped = None;
            for call in &response.tool_calls {
                if stopped.is_none() {
                    stopped = self.stop_before_tool();
                }
                match &stopped {
                    Some(why) => self.session.record(Event::ToolResult {
                        turn: self.turn,
                        call_id: call.id.clone(),
                        outcome: ToolOutcome::Skipped,
                        content: format!("not run: {}", describe(why)),
                        is_error: true,
                    })?,
                    None => {
                        self.tool_calls += 1;
                        self.run_tool(call)?;
                    }
                }
            }
            if stopped.is_none() && self.cancel.is_cancelled() {
                stopped = Some(TurnOutcome::Cancelled);
            }

            let metrics = IterationMetrics {
                turn: self.turn,
                iteration,
                context_tokens,
                usage,
                model_ms,
                tools_ms: tools_started.elapsed().as_millis() as u64,
                tool_calls: response.tool_calls.len() as u32,
                cost_usd: cost,
            };
            {
                let mut state = self.session.lock();
                state.last_context_tokens = context_tokens;
                state.record(Event::Metrics {
                    metrics: metrics.clone(),
                })?;
            }
            self.iterations.push(metrics);

            if let Some(outcome) = stopped {
                return Ok(outcome);
            }
            if response.tool_calls.is_empty() {
                return Ok(TurnOutcome::Completed {
                    text: response.text,
                    stop_reason: response.stop_reason,
                });
            }
        }
    }

    /// Tool call ids must be non-empty and new to the session.
    fn check_response(&self, response: &ModelResponse) -> Result<(), String> {
        let state = self.session.lock();
        for (i, call) in response.tool_calls.iter().enumerate() {
            if call.id.is_empty() {
                return Err("a tool call has an empty id".into());
            }
            if response.tool_calls[..i].iter().any(|c| c.id == call.id)
                || state.context.has_call_id(&call.id)
            {
                return Err(format!("tool call id {} is not unique", call.id));
            }
        }
        Ok(())
    }

    fn run_tool(&self, call: &ToolCall) -> Result<(), RuntimeError> {
        let result = |outcome, content: String, is_error| Event::ToolResult {
            turn: self.turn,
            call_id: call.id.clone(),
            outcome,
            content,
            is_error,
        };
        let request = match self.shell_request(call) {
            Ok(request) => request,
            Err(why) => {
                return self
                    .session
                    .record(result(ToolOutcome::Rejected, why, true))
            }
        };
        self.session.record(Event::ToolStarted {
            turn: self.turn,
            call_id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
        })?;
        let timeout_ms = request.timeout.as_millis() as u64;
        let event = match self.session.executor.run(&request, self.cancel) {
            Ok(output) => {
                let is_error = !matches!(output.status, ShellStatus::Exited { .. });
                let content = render_output(&output, timeout_ms);
                result(
                    ToolOutcome::Ran {
                        status: output.status,
                        timeout_ms,
                        duration_ms: output.duration.as_millis() as u64,
                        stdout_omitted: output.stdout_omitted,
                        stderr_omitted: output.stderr_omitted,
                    },
                    content,
                    is_error,
                )
            }
            Err(e @ ExecError::Spawn(_)) => result(ToolOutcome::Failed, e.to_string(), true),
            Err(e @ ExecError::Wait(_)) => result(ToolOutcome::Unknown, e.to_string(), true),
        };
        self.session.record(event)
    }

    fn shell_request(&self, call: &ToolCall) -> Result<ShellRequest, String> {
        if call.name != SHELL_TOOL {
            return Err(format!(
                "unknown tool `{}`; the only tool is `{SHELL_TOOL}`",
                call.name
            ));
        }
        let args = call
            .arguments
            .as_object()
            .ok_or("invalid arguments: expected an object")?;
        let command = match args.get("command") {
            Some(Value::String(c)) if !c.trim().is_empty() => c.clone(),
            _ => return Err("invalid arguments: `command` must be a non-empty string".into()),
        };
        let limits = self.limits();
        let timeout_ms = match args.get("timeout_ms") {
            None | Some(Value::Null) => limits.default_timeout_ms,
            Some(v) => match v.as_u64() {
                Some(ms) if ms > 0 => ms.min(limits.max_timeout_ms),
                _ => {
                    return Err("invalid arguments: `timeout_ms` must be a positive integer".into())
                }
            },
        };
        Ok(ShellRequest {
            command,
            timeout: Duration::from_millis(timeout_ms),
        })
    }
}

fn budget(limit: Limit) -> TurnOutcome {
    TurnOutcome::BudgetExhausted { limit }
}

fn describe(outcome: &TurnOutcome) -> &'static str {
    match outcome {
        TurnOutcome::Cancelled => "the turn was cancelled",
        TurnOutcome::BudgetExhausted {
            limit: Limit::ToolCalls,
        } => "the tool call limit of this turn is reached",
        TurnOutcome::BudgetExhausted {
            limit: Limit::Tokens,
        } => "the token budget of this turn is spent",
        _ => "the turn stopped",
    }
}

/// The tool result the model reads.
fn render_output(output: &ShellOutput, timeout_ms: u64) -> String {
    let mut text = match output.status {
        ShellStatus::Exited { code: Some(code) } => format!("exit code: {code}\n"),
        ShellStatus::Exited { code: None } => "ended by a signal\n".to_string(),
        ShellStatus::TimedOut => format!(
            "timed out after {timeout_ms} ms; the command and its child processes were killed\n"
        ),
        ShellStatus::Cancelled => {
            "cancelled; the command and its child processes were killed\n".to_string()
        }
    };
    for (name, body) in [("stdout", &output.stdout), ("stderr", &output.stderr)] {
        if !body.is_empty() {
            text.push_str(&format!("{name}:\n{body}"));
            if !body.ends_with('\n') {
                text.push('\n');
            }
        }
    }
    text
}
