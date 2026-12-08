//! A session and its agent loop.
//!
//! One turn: the user's input is added to the working context; the model is
//! called with it; each tool call it asks for is checked and run in order,
//! its result added; the model is called again — until it answers without
//! a tool call, the turn is cancelled, a limit is reached, or something
//! fails. Every step is journaled before it takes effect, and the working
//! context is changed only by applying journaled events, so a reopened
//! session rebuilds exactly the same context.
//!
//! An open session owns its directory through an OS file lock. A journal
//! write that fails after a turn began leaves the session in need of
//! recovery: it refuses new turns and edits until it is reopened, which
//! rebuilds the state from the journal.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::context::{ContextError, ContextSnapshot, WorkingContext};
use crate::exec::{ExecError, Executor, ShellOutput, ShellRequest, ShellStatus};
use crate::journal::{
    event_type, lock_dir, read_versioned, write_versioned, Event, EventRecord, Fault, Journal,
    Limit, StoreError, StoredContext, ToolOutcome, TurnOutcome, CONTEXT_FILE, LOCK_FILE,
    SESSION_FILE,
};
use crate::provider::{
    Message, ModelProvider, ModelRequest, ModelResponse, NoObserver, ProviderErrorKind, StopReason,
    StreamObserver, ToolCall, ToolDefinition, Usage,
};
use crate::telemetry::{
    estimate_tokens, IterationMetrics, Measure, Pricing, Tally, TelemetrySummary, ToolCallCounts,
};
use crate::CancelToken;

/// Name of the one tool.
pub const SHELL_TOOL: &str = "shell";

/// Limits of one turn, enforced by the runtime, not by the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// Model calls per turn, at least 1.
    pub max_model_calls: u32,
    /// Commands started per turn, at least 1. Rejected and skipped calls do
    /// not count.
    pub max_tool_calls: u32,
    /// Tokens per turn (input, output and both cache figures). While set,
    /// a call whose usage is not fully reported stops the turn
    /// ([`Limit::TokenUsageUnknown`]): the budget could not be enforced.
    pub max_turn_tokens: Option<u64>,
    /// Timeout of a command that names none; at least 1, at most
    /// `max_timeout_ms`.
    pub default_timeout_ms: u64,
    /// The longest any command may run; at least 1.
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

impl Limits {
    pub fn validate(&self) -> Result<(), String> {
        let positive = [
            ("max_model_calls", self.max_model_calls as u64),
            ("max_tool_calls", self.max_tool_calls as u64),
            ("default_timeout_ms", self.default_timeout_ms),
            ("max_timeout_ms", self.max_timeout_ms),
        ];
        for (name, value) in positive {
            if value == 0 {
                return Err(format!("{name} must be at least 1"));
            }
        }
        if self.max_turn_tokens == Some(0) {
            return Err("max_turn_tokens must be at least 1".into());
        }
        if self.default_timeout_ms > self.max_timeout_ms {
            return Err(format!(
                "default_timeout_ms ({}) exceeds max_timeout_ms ({})",
                self.default_timeout_ms, self.max_timeout_ms
            ));
        }
        Ok(())
    }

    /// The timeout a command runs with: the one asked for or the default,
    /// never above the maximum.
    pub fn effective_timeout_ms(&self, requested: Option<u64>) -> u64 {
        requested
            .unwrap_or(self.default_timeout_ms)
            .min(self.max_timeout_ms)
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
            limits.effective_timeout_ms(None),
            limits.max_timeout_ms
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string"},
                "timeout_ms": {"type": "integer", "minimum": 1, "maximum": limits.max_timeout_ms}
            },
            "required": ["command"]
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    /// Another turn or edit of this session is running.
    TurnInProgress,
    /// The configuration breaks a rule of [`Limits::validate`].
    InvalidConfig(String),
    /// A journal write failed mid-turn or with an unknown outcome; reopen
    /// the session to recover. Carries the original error.
    NeedsRecovery(String),
    Context(ContextError),
    Storage(StoreError),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeError::TurnInProgress => write!(f, "a turn is already running"),
            RuntimeError::InvalidConfig(e) => write!(f, "invalid configuration: {e}"),
            RuntimeError::NeedsRecovery(e) => {
                write!(f, "the session must be reopened to recover from: {e}")
            }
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
    /// The turn is journaled, but `context.json` could not be updated; the
    /// next open rebuilds it from the journal.
    pub snapshot_error: Option<String>,
}

struct State {
    journal: Journal,
    context: WorkingContext,
    turn: u64,
    /// Reported input of the last model call, in this process.
    previous_input: Measure,
    /// Set once the in-memory state may no longer match the journal.
    broken: Option<String>,
    snapshot_error: Option<String>,
    faults: Vec<Fault>,
}

impl State {
    /// Journals an event, then applies it to the context.
    fn record(&mut self, event: Event) -> Result<(), StoreError> {
        let kind = event_type(&event);
        let fault = self
            .faults
            .iter()
            .position(|f| matches!(f, Fault::Append { event, .. } if *event == kind))
            .map(|at| match self.faults.remove(at) {
                Fault::Append { mode, .. } => mode,
                Fault::Snapshot => unreachable!(),
            });
        let record = self.journal.append(event, fault)?;
        apply(&mut self.context, &record.event);
        Ok(())
    }

    /// Updates `context.json`. A failure is kept, not returned: the journal
    /// already holds everything.
    fn save_context(&mut self, dir: &Path) {
        let result = match self.faults.iter().position(|f| *f == Fault::Snapshot) {
            Some(at) => {
                self.faults.remove(at);
                Err(StoreError::Io("injected fault".into()))
            }
            None => write_versioned(
                dir,
                CONTEXT_FILE,
                &StoredContext {
                    journal_seq: self.journal.last_seq(),
                    snapshot: self.context.snapshot(),
                },
            ),
        };
        self.snapshot_error = result.err().map(|e| e.to_string());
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
            provider_state: response.provider_state.clone(),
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

/// Whether `dir` holds anything but the lock file.
fn has_entries(dir: &Path) -> Result<bool, StoreError> {
    for entry in std::fs::read_dir(dir)? {
        if entry?.file_name() != LOCK_FILE {
            return Ok(true);
        }
    }
    Ok(false)
}

pub struct Session {
    dir: PathBuf,
    config: SessionConfig,
    provider: Arc<dyn ModelProvider>,
    executor: Arc<dyn Executor>,
    busy: AtomicBool,
    state: Mutex<State>,
    /// Held open for the session's life: the directory's OS lock.
    _lock: File,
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
        config
            .limits
            .validate()
            .map_err(RuntimeError::InvalidConfig)?;
        std::fs::create_dir_all(&dir).map_err(StoreError::from)?;
        let not_empty = || StoreError::Io(format!("{} is not empty", dir.display()));
        // Lock first when there is a lock file to take (a live owner gets
        // `Locked`); create none in a directory that is not ours to use.
        if !dir.join(LOCK_FILE).exists() && has_entries(&dir)? {
            return Err(not_empty().into());
        }
        let lock = lock_dir(&dir)?;
        if has_entries(&dir)? {
            return Err(not_empty().into());
        }
        write_versioned(&dir, SESSION_FILE, &config)?;
        let journal = Journal::create(&dir)?;
        let mut state = State {
            journal,
            context: WorkingContext::new(config.system.clone()),
            turn: 0,
            previous_input: Measure::Unknown,
            broken: None,
            snapshot_error: None,
            faults: Vec::new(),
        };
        state.save_context(&dir);
        Ok(Self::with_state(
            dir, config, provider, executor, state, lock,
        ))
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
        let lock = lock_dir(&dir)?;
        let config: SessionConfig = read_versioned(&dir, SESSION_FILE)?;
        config
            .limits
            .validate()
            .map_err(RuntimeError::InvalidConfig)?;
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
            previous_input: Measure::Unknown,
            broken: None,
            snapshot_error: None,
            faults: Vec::new(),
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
        state.save_context(&dir);
        Ok(Self::with_state(
            dir, config, provider, executor, state, lock,
        ))
    }

    fn with_state(
        dir: PathBuf,
        config: SessionConfig,
        provider: Arc<dyn ModelProvider>,
        executor: Arc<dyn Executor>,
        state: State,
        lock: File,
    ) -> Self {
        Self {
            dir,
            config,
            provider,
            executor,
            busy: AtomicBool::new(false),
            state: Mutex::new(state),
            _lock: lock,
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

    /// Why the session refuses turns and edits until it is reopened.
    pub fn needs_recovery(&self) -> Option<String> {
        self.lock().broken.clone()
    }

    /// Why the last `context.json` update failed, if it did.
    pub fn snapshot_error(&self) -> Option<String> {
        self.lock().snapshot_error.clone()
    }

    /// Test-only: makes the next matching write fail.
    #[doc(hidden)]
    pub fn inject_fault(&self, fault: Fault) {
        self.lock().faults.push(fault);
    }

    /// Replaces the history of the working context, between turns only.
    /// Returns the new revision; on any error nothing changes, except that
    /// a journal write with an unknown outcome leaves the session in need
    /// of recovery. A failed `context.json` update shows in
    /// [`Session::snapshot_error`].
    pub fn replace_history(
        &self,
        expected_revision: u64,
        messages: Vec<Message>,
    ) -> Result<u64, RuntimeError> {
        let _busy = self.begin().map_err(|e| match e {
            RuntimeError::TurnInProgress => RuntimeError::Context(ContextError::TurnInProgress),
            e => e,
        })?;
        let mut state = self.lock();
        state
            .context
            .check_replacement(expected_revision, &messages)
            .map_err(RuntimeError::Context)?;
        if let Err(e) = state.record(Event::ContextReplaced {
            from_revision: expected_revision,
            messages,
        }) {
            if !matches!(e, StoreError::NotWritten(_)) {
                state.broken = Some(e.to_string());
            }
            return Err(e.into());
        }
        state.save_context(&self.dir);
        Ok(state.context.revision())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes the turn slot of a session that is not broken.
    fn begin(&self) -> Result<Busy<'_>, RuntimeError> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(RuntimeError::TurnInProgress);
        }
        let busy = Busy(&self.busy);
        if let Some(why) = &self.lock().broken {
            return Err(RuntimeError::NeedsRecovery(why.clone()));
        }
        Ok(busy)
    }

    /// Journals an event of a running turn. Any failure breaks the session:
    /// the turn is open in the journal and must be closed by recovery.
    fn record(&self, event: Event) -> Result<(), RuntimeError> {
        let mut state = self.lock();
        state.record(event).map_err(|e| {
            state.broken = Some(e.to_string());
            e.into()
        })
    }

    /// Runs one user turn to its end. `Err` for a competing turn, a session
    /// that needs recovery, or a storage failure (after which, unless the
    /// turn never started, the session needs recovery); every other end is
    /// a [`TurnOutcome`].
    pub fn run_turn(&self, input: &str, cancel: &CancelToken) -> Result<TurnReport, RuntimeError> {
        self.run_turn_observed(input, cancel, &NoObserver)
    }

    /// [`run_turn`](Self::run_turn), reporting each model answer to
    /// `observer` as it streams in.
    pub fn run_turn_observed(
        &self,
        input: &str,
        cancel: &CancelToken,
        observer: &dyn StreamObserver,
    ) -> Result<TurnReport, RuntimeError> {
        let _busy = self.begin()?;
        let turn = {
            let mut state = self.lock();
            let turn = state.turn + 1;
            if let Err(e) = state.record(Event::TurnStarted {
                turn,
                input: input.to_string(),
            }) {
                if !matches!(e, StoreError::NotWritten(_)) {
                    state.broken = Some(e.to_string());
                }
                return Err(e.into());
            }
            state.turn = turn;
            turn
        };
        let mut run = Turn {
            session: self,
            turn,
            cancel,
            observer,
            started: Instant::now(),
            model_calls: 0,
            tools: ToolCallCounts::default(),
            tokens: Tally::default(),
            cost: self.config.pricing.map(|_| Tally::default()),
            iterations: Vec::new(),
        };
        let outcome = run.run()?;
        let iterations = run.iterations;
        self.record(Event::TurnFinished {
            turn,
            outcome: outcome.clone(),
        })?;
        let mut state = self.lock();
        state.save_context(&self.dir);
        Ok(TurnReport {
            turn,
            outcome,
            iterations,
            snapshot_error: state.snapshot_error.clone(),
        })
    }
}

/// The running state of one turn.
struct Turn<'a> {
    session: &'a Session,
    turn: u64,
    cancel: &'a CancelToken,
    observer: &'a dyn StreamObserver,
    started: Instant,
    model_calls: u32,
    tools: ToolCallCounts,
    tokens: Tally<u64>,
    cost: Option<Tally<f64>>,
    iterations: Vec<IterationMetrics>,
}

/// What `run_tool` did with a call.
enum ToolRun {
    Started,
    Rejected,
}

impl Turn<'_> {
    fn limits(&self) -> &Limits {
        &self.session.config.limits
    }

    fn tokens_left(&self) -> Option<Measure> {
        let budget = self.limits().max_turn_tokens?;
        Some(if self.tokens.complete {
            Measure::Exact(budget.saturating_sub(self.tokens.known))
        } else {
            Measure::Unknown
        })
    }

    /// Why no more work may start, if any. `commands_run` counts this
    /// iteration's started commands on top of the turn's.
    fn stop(&self, before_tool: bool, commands_run: u32) -> Option<TurnOutcome> {
        let limits = self.limits();
        if self.cancel.is_cancelled() {
            return Some(TurnOutcome::Cancelled);
        }
        if before_tool && self.tools.run + commands_run >= limits.max_tool_calls {
            return Some(budget(Limit::ToolCalls));
        }
        if !before_tool && self.model_calls >= limits.max_model_calls {
            return Some(budget(Limit::ModelCalls));
        }
        match self.tokens_left() {
            Some(Measure::Unknown) => Some(budget(Limit::TokenUsageUnknown)),
            Some(Measure::Exact(0)) => Some(budget(Limit::Tokens)),
            _ => None,
        }
    }

    /// Adds one call's usage to the turn's tallies; returns its cost.
    fn account(&mut self, usage: &Usage) -> Option<Tally<f64>> {
        for figure in [
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens,
            usage.cache_write_tokens,
        ] {
            self.tokens.add(figure);
        }
        let cost = self.session.config.pricing.map(|p| p.estimate(usage));
        if let (Some(total), Some(cost)) = (&mut self.cost, cost) {
            total.known += cost.known;
            total.complete &= cost.complete;
        }
        cost
    }

    fn summary(&self, estimate: u64, previous_input: Measure) -> TelemetrySummary {
        let limits = self.limits();
        TelemetrySummary {
            context_tokens: Measure::Estimate(estimate),
            previous_input_tokens: previous_input,
            turn_tokens: self.tokens,
            turn_cost_usd: self.cost,
            turn_elapsed_ms: self.started.elapsed().as_millis() as u64,
            model_calls: self.model_calls,
            tool_calls: self.tools,
            model_calls_left: limits.max_model_calls.saturating_sub(self.model_calls),
            tool_calls_left: limits.max_tool_calls.saturating_sub(self.tools.run),
            tokens_left: self.tokens_left(),
        }
    }

    fn run(&mut self) -> Result<TurnOutcome, RuntimeError> {
        loop {
            if let Some(outcome) = self.stop(false, 0) {
                return Ok(outcome);
            }
            let (request, estimate) = {
                let state = self.session.lock();
                let system = state.context.system().to_string();
                let messages = state.context.messages().to_vec();
                let tools = vec![shell_tool(self.limits())];
                let estimate = estimate_tokens(
                    system.len()
                        + serde_json::to_string(&messages).map_or(0, |s| s.len())
                        + serde_json::to_string(&tools).map_or(0, |s| s.len()),
                );
                let telemetry = self.summary(estimate, state.previous_input);
                let request = ModelRequest {
                    system,
                    messages,
                    tools,
                    telemetry,
                };
                (request, estimate)
            };
            self.model_calls += 1;
            let iteration = self.model_calls;
            let model_started = Instant::now();
            let response =
                self.session
                    .provider
                    .complete_streaming(&request, self.cancel, self.observer);
            let model_ms = model_started.elapsed().as_millis() as u64;

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let outcome = match error.kind {
                        ProviderErrorKind::Cancelled => TurnOutcome::Cancelled,
                        ProviderErrorKind::ContextOverflow => budget(Limit::ContextWindow),
                        ProviderErrorKind::Budget => budget(Limit::Tokens),
                        _ => TurnOutcome::Failed {
                            error: format!("model provider: {error}"),
                        },
                    };
                    // A failed call that may have been processed counts what
                    // it reported; the rest of its cost is unknown, never 0.
                    let metrics = (error.uncertain || error.usage.is_some()).then(|| {
                        let usage = error.usage.unwrap_or_default();
                        let cost = self.account(&usage);
                        IterationMetrics {
                            turn: self.turn,
                            iteration,
                            context_tokens: Measure::Estimate(estimate),
                            usage,
                            model_ms,
                            tools_ms: 0,
                            tool_calls: ToolCallCounts::default(),
                            cost_usd: cost,
                        }
                    });
                    self.session.record(Event::ProviderFailed {
                        turn: self.turn,
                        iteration,
                        error,
                    })?;
                    if let Some(metrics) = metrics {
                        self.session.record(Event::Metrics {
                            metrics: metrics.clone(),
                        })?;
                        self.iterations.push(metrics);
                    }
                    return Ok(outcome);
                }
            };

            // What the call cost counts whether or not its answer is used.
            let usage = response.usage;
            let cost = self.account(&usage);
            let reported_input = usage
                .context_tokens()
                .map_or(Measure::Unknown, Measure::Exact);
            self.session.lock().previous_input = reported_input;
            let context_tokens = match reported_input {
                Measure::Exact(n) => Measure::Exact(n),
                _ => Measure::Estimate(estimate),
            };

            let tools_started = Instant::now();
            let mut counts = ToolCallCounts {
                requested: response.tool_calls.len() as u32,
                ..Default::default()
            };
            let mut stopped = None;
            match self.check_response(&response) {
                Err((reason, outcome)) => {
                    counts.skipped = counts.requested;
                    self.session.record(Event::ResponseRejected {
                        turn: self.turn,
                        iteration,
                        reason,
                        response: response.clone(),
                    })?;
                    stopped = Some(outcome);
                }
                Ok(()) => {
                    self.session.record(Event::ModelResponded {
                        turn: self.turn,
                        iteration,
                        response: response.clone(),
                    })?;
                    for call in &response.tool_calls {
                        if stopped.is_none() {
                            stopped = self.stop(true, counts.run);
                        }
                        if let Some(why) = &stopped {
                            counts.skipped += 1;
                            self.session.record(Event::ToolResult {
                                turn: self.turn,
                                call_id: call.id.clone(),
                                outcome: ToolOutcome::Skipped,
                                content: format!("not run: {}", describe(why)),
                                is_error: true,
                            })?;
                            continue;
                        }
                        match self.run_tool(call)? {
                            ToolRun::Started => counts.run += 1,
                            ToolRun::Rejected => counts.rejected += 1,
                        }
                    }
                    if stopped.is_none() && self.cancel.is_cancelled() {
                        stopped = Some(TurnOutcome::Cancelled);
                    }
                }
            }
            self.tools.add(&counts);

            let metrics = IterationMetrics {
                turn: self.turn,
                iteration,
                context_tokens,
                usage,
                model_ms,
                tools_ms: tools_started.elapsed().as_millis() as u64,
                tool_calls: counts,
                cost_usd: cost,
            };
            self.session.record(Event::Metrics {
                metrics: metrics.clone(),
            })?;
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

    /// An answer is used only when its stop reason matches it: `EndTurn`
    /// without tool calls, `ToolUse` with tool calls whose ids are non-empty
    /// and new to the session. Otherwise: why, and how the turn ends.
    fn check_response(&self, response: &ModelResponse) -> Result<(), (String, TurnOutcome)> {
        let failed = |reason: String| {
            let error = format!("invalid model response: {reason}");
            (reason, TurnOutcome::Failed { error })
        };
        let calls = &response.tool_calls;
        match (&response.stop_reason, calls.is_empty()) {
            (StopReason::MaxTokens, _) => {
                return Err((
                    "the model hit its output limit; the answer may be cut off".into(),
                    budget(Limit::OutputTokens),
                ))
            }
            (StopReason::ContextWindow, _) => {
                return Err((
                    "the answer filled the context window and is cut off".into(),
                    budget(Limit::ContextWindow),
                ))
            }
            (StopReason::EndTurn, true) | (StopReason::ToolUse, false) => {}
            (StopReason::EndTurn, false) => {
                return Err(failed("tool calls with stop reason end_turn".into()))
            }
            (StopReason::ToolUse, true) => {
                return Err(failed("stop reason tool_use without tool calls".into()))
            }
            (StopReason::Other(reason), _) => {
                return Err(failed(format!("unsupported stop reason `{reason}`")))
            }
        }
        let state = self.session.lock();
        for (i, call) in calls.iter().enumerate() {
            if call.id.is_empty() {
                return Err(failed("a tool call has an empty id".into()));
            }
            if calls[..i].iter().any(|c| c.id == call.id) || state.context.has_call_id(&call.id) {
                return Err(failed(format!("tool call id {} is not unique", call.id)));
            }
        }
        Ok(())
    }

    fn run_tool(&self, call: &ToolCall) -> Result<ToolRun, RuntimeError> {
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
                self.session
                    .record(result(ToolOutcome::Rejected, why, true))?;
                return Ok(ToolRun::Rejected);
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
        self.session.record(event)?;
        Ok(ToolRun::Started)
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
        let requested = match args.get("timeout_ms") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64() {
                Some(ms) if ms > 0 => Some(ms),
                _ => {
                    return Err("invalid arguments: `timeout_ms` must be a positive integer".into())
                }
            },
        };
        Ok(ShellRequest {
            command,
            timeout: Duration::from_millis(self.limits().effective_timeout_ms(requested)),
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
        TurnOutcome::BudgetExhausted {
            limit: Limit::TokenUsageUnknown,
        } => "token usage went unreported, so the token budget cannot be enforced",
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
