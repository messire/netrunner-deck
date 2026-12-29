//! Codex through `codex app-server`: JSON-RPC, one object a line, without the
//! `jsonrpc` field. Written against the schema of `rust-v0.180.0`
//! (`codex-rs/app-server-protocol/schema/typescript`).
//!
//! * **Who answers for a call.** `approvalsReviewer: "user"` goes with every
//!   thread and turn, and a thread whose reply names anybody else gets no
//!   message: by default a model of the provider answers instead of Deck.
//! * **Account.** Always a slot's own `CODEX_HOME`, never `~/.codex`, and a
//!   ChatGPT sign-in, never a key. Only `initialize` is written at the start;
//!   the thread, with its instructions, waits for the account's name.
//! * **What is not asked about.** `untrusted` lets commands known to only read
//!   run unasked, and hosted tools never ask: so there is no work under a data
//!   class here ([`Ability::Bound`]).
//! * **Once.** A message carries its uuid; one the thread already has when it
//!   is opened again is echoed and not sent a second time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use serde_json::{json, Value};

use super::{
    tried, Abilities, Ability, Able, Adapter, Answer, Ask, Billing, Call, Fault, Launch, Limit,
    Model, Op, Outcome, Probe, ProbeEnv, Refusal, RefusalCode, Session, Start, Step, CODEX,
    OUTCOME, REFUSED_TOOLS,
};

/// The oldest version whose protocol this file knows.
pub const LEAST: [u64; 3] = [0, 180, 0];
/// The field of a `result` row with its [`Fault`], when there was one.
pub const FAULT: &str = "deck_fault";
/// The field of the `system/init` row with the provider's own session id.
pub const NATIVE: &str = "native";
/// So many pages of 20 turns are read when a thread is opened again. A message
/// that comes a second time is one of the last before the program ended.
const PAGES: u32 = 5;
const DOUBT: &str = "it is not known whether Codex has this message already: look at the conversation, and write it again if not";
/// Keys in the environment would be billed by use: the program gets none.
const KEYS: &[&str] = &["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"];

pub fn can() -> Abilities {
    use Ability::*;
    let no = |why: &str| Able::No { why: why.into() };
    Abilities::of([
        (Approvals, Able::Yes),
        (Interrupt, Able::Yes),
        (Steer, Able::Yes),
        (Resume, Able::Yes),
        (Model, Able::Yes),
        (Images, Able::Yes),
        (Usage, Able::Yes),
        (Limits, Able::Yes),
        (Rewind, no("Deck cannot cut a Codex session back")),
        (Mode, no("Codex has none of Claude's modes")),
        (
            Bound,
            no("it runs commands that only read, and its web search, without asking"),
        ),
        (Kit, no("only its instructions are handed over")),
    ])
}

/// What an answer of the program is to.
#[derive(Debug, Clone, PartialEq)]
enum Want {
    Init,
    Account,
    Models,
    Thread,
    /// Older turns of a thread that is opened again: so many pages before.
    Older(u32),
    Turn(String),
    Steer(String),
    Other,
}

/// A request of the program that waits for an answer.
#[derive(Debug, Clone)]
struct Asked {
    rpc: Value,
    /// The item it is about.
    item: String,
    how: How,
}

#[derive(Debug, Clone)]
enum How {
    /// A command or a change of files, by `decision`. `left`: the calls made
    /// of it that have no answer yet; one refused refuses all.
    Decision {
        left: BTreeMap<String, (String, Value)>,
        denied: bool,
    },
    /// More rights: those that were asked for, for this turn.
    Rights { call: (String, Value) },
    /// An MCP server's tool.
    Mcp { call: (String, Value) },
    /// Questions to the user: the text of each with its id.
    Questions {
        id: String,
        names: Vec<(String, String)>,
    },
}

#[derive(Debug, Default)]
pub struct Codex {
    rows: Rows,
    cwd: String,
    model: Option<String>,
    sandbox: &'static str,
    instructions: Option<String>,
    /// The thread to go on with, then the one that is open.
    thread: Option<String>,
    open: bool,
    /// Why no message goes to this program any more.
    stopped: Option<Refusal>,
    next: u64,
    wants: BTreeMap<u64, Want>,
    account: Option<Value>,
    /// Messages that were not written yet, or were given back.
    queue: VecDeque<(String, String)>,
    /// Written, not taken yet.
    given: Vec<(String, String)>,
    /// The messages the thread had when it was opened again.
    known: BTreeSet<String>,
    /// Messages of which nobody knows whether the thread has them.
    doubted: BTreeSet<String>,
    /// `turn/start` was written, its answer has not come.
    starting: bool,
    /// The message of it, until the answer or the end of the turn.
    first: Option<String>,
    /// The turn before this one: what is still said of it is late.
    over: Option<String>,
    turn: Option<String>,
    /// `system/init` was said for this turn: whoever reads it takes it for
    /// work that goes on.
    said_init: bool,
    /// This turn takes no message in between.
    no_steer: bool,
    /// An interrupt that came before the turn had a name.
    stop: bool,
    asked: Vec<Asked>,
    /// Refused calls of the turn: item and tool.
    refused: Vec<(String, String)>,
    /// Items that began and did not end, for what a request leaves out.
    items: BTreeMap<String, Value>,
    limits: Limits,
    /// Tokens of the turn, and the window.
    spent: Tokens,
    /// All since the program started, by model: as `claude` tells them.
    totals: BTreeMap<String, Tokens>,
    calls: u64,
    /// The message that is being written.
    said: Option<String>,
    /// The last one that is finished.
    words: String,
    error: Option<(Option<Fault>, String)>,
}

// ---- rows --------------------------------------------------------------------

/// The rows both translators make, in Claude's words.
#[derive(Debug, Default, Clone)]
pub(super) struct Rows {
    pub session: String,
    pub model: String,
}

impl Rows {
    pub fn event(&self, event: Value) -> String {
        json!({ "type": "stream_event", "session_id": self.session, "parent_tool_use_id": null, "event": event })
            .to_string()
    }
    pub fn delta(&self, text: &str) -> String {
        self.event(json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } }))
    }
    pub fn assistant(&self, id: &str, content: Value) -> String {
        json!({ "type": "assistant", "uuid": id, "session_id": self.session, "parent_tool_use_id": null,
            "message": { "id": id, "role": "assistant", "model": self.model, "content": content } })
        .to_string()
    }
    pub fn tool_use(&self, id: &str, name: &str, input: &Value) -> String {
        let block = json!([{ "type": "tool_use", "id": id, "name": name, "input": input }]);
        self.assistant(&format!("{id}/use"), block)
    }
    pub fn tool_result(&self, id: &str, content: &str, is_error: bool) -> String {
        json!({ "type": "user", "uuid": format!("{id}/result"), "session_id": self.session, "parent_tool_use_id": null,
            "message": { "role": "user", "content":
                [{ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error }] } })
        .to_string()
    }
    /// The message `row` was taken.
    pub fn echo(&self, id: &str, row: &str) -> String {
        let mut row = serde_json::from_str(row)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({ "type": "user" }));
        row["uuid"] = json!(id);
        row["isReplay"] = json!(true);
        row["session_id"] = json!(self.session);
        row.to_string()
    }
    /// A message that was taken before: its echo, and that no turn follows.
    pub fn known(&self, id: &str, row: &str) -> [String; 2] {
        let over = json!({ "type": "command_lifecycle", "state": "completed", "command_uuid": id,
            "session_id": self.session });
        [self.echo(id, row), over.to_string()]
    }
    /// The account the program itself says it uses.
    pub fn hello(&self, account: Value, models: &[Model]) -> String {
        let models: Vec<Value> = models
            .iter()
            .map(|m| json!({ "value": m.id, "displayName": m.title, "description": "" }))
            .collect();
        json!({ "type": "control_response", "response": { "subtype": "success",
            "request_id": crate::INIT_REQUEST_ID, "response": { "account": account, "models": models } } })
        .to_string()
    }
    pub fn init(&self, cwd: &str, native: &str) -> String {
        json!({ "type": "system", "subtype": "init", "session_id": self.session, "model": self.model,
            "cwd": cwd, NATIVE: native })
        .to_string()
    }
    /// A call or a card that needs no answer any more.
    pub fn withdrawn(&self, id: &str) -> String {
        json!({ "type": "control_cancel_request", "request_id": id }).to_string()
    }
    pub fn log(&self, text: &str) -> String {
        crate::proto::host_state("log", Some(text)).to_string()
    }
    /// The one end of a turn.
    pub fn result(&self, end: End) -> String {
        let ok = end.outcome == Outcome::Completed;
        let mut row = json!({
            "type": "result", "subtype": if ok { "success" } else { "error_during_execution" },
            "is_error": !ok, "session_id": self.session, "result": end.text,
            OUTCOME: end.outcome, REFUSED_TOOLS: end.refused,
        });
        if let Some(fault) = &end.fault {
            row[FAULT] = json!(fault);
            // What today's retry and the meter read.
            if let Some(status) = status(fault) {
                row["api_error_status"] = json!(status);
            }
            if *fault == Fault::Network {
                row["result"] = json!(format!("connection error: {}", end.text));
            }
        }
        row.to_string()
    }
}

pub(super) struct End {
    pub outcome: Outcome,
    pub fault: Option<Fault>,
    pub text: String,
    pub refused: Vec<String>,
}

/// Tokens of a call: `input` without those from the cache and to it.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Tokens {
    pub input: u64,
    pub cached: u64,
    pub written: u64,
    pub out: u64,
    pub window: u64,
}

impl Tokens {
    fn usage(&self) -> Value {
        json!({ "inputTokens": self.input, "outputTokens": self.out,
            "cacheReadInputTokens": self.cached, "cacheCreationInputTokens": self.written,
            "contextWindow": Some(self.window).filter(|w| *w > 0) })
    }
}

fn status(fault: &Fault) -> Option<u16> {
    match fault {
        Fault::Limit { .. } => Some(429),
        Fault::Auth => Some(401),
        Fault::Denied => Some(403),
        Fault::Overloaded => Some(529),
        Fault::Network | Fault::Protocol | Fault::Lost => None,
    }
}

/// How a turn with this fault ended.
pub(super) fn outcome(fault: Option<&Fault>) -> Outcome {
    match fault {
        Some(Fault::Limit { .. }) => Outcome::Limit,
        Some(Fault::Auth) => Outcome::Auth,
        Some(Fault::Lost) => Outcome::Lost,
        _ => Outcome::Failed,
    }
}

pub(super) fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

// ---- limits ------------------------------------------------------------------

/// `RateLimitSnapshot`s as they came; a later one may leave things out.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Limits(Value);

/// One window of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// Its length; `None`: not said.
    pub minutes: Option<u64>,
    /// 0 to 100.
    pub used: f64,
    pub until_ms: Option<u64>,
}

impl Window {
    /// For a person: `5 h`, `7 d`.
    pub fn name(&self) -> String {
        match self.minutes {
            Some(m) if m > 0 && m % 1440 == 0 => format!("{} d", m / 1440),
            Some(m) if m > 0 && m % 60 == 0 => format!("{} h", m / 60),
            Some(m) => format!("{m} min"),
            None => "limit".into(),
        }
    }

    /// Claude's word for it, or one of its own.
    fn kind(&self) -> String {
        match self.minutes {
            Some(300) => "five_hour".into(),
            Some(10_080) => "seven_day".into(),
            Some(m) => format!("window_{m}m"),
            None => "window".into(),
        }
    }
}

impl Limits {
    pub fn take(&mut self, snapshot: &Value) {
        if !self.0.is_object() {
            self.0 = json!({});
        }
        for (key, value) in snapshot.as_object().into_iter().flatten() {
            // Whether a limit is reached is news also when it no longer is.
            if !value.is_null() || key == "rateLimitReachedType" {
                self.0[key] = value.clone();
            }
        }
    }

    pub fn windows(&self) -> Vec<Window> {
        ["primary", "secondary"]
            .iter()
            .filter_map(|w| {
                let w = self.0.get(w)?;
                Some(Window {
                    minutes: w["windowDurationMins"].as_u64(),
                    used: w["usedPercent"].as_f64()?,
                    until_ms: w["resetsAt"].as_u64().map(|s| s.saturating_mul(1000)),
                })
            })
            .collect()
    }

    fn reached(&self) -> bool {
        self.0["rateLimitReachedType"].is_string() || self.0["spendControlReached"] == true
    }

    /// When all that is used up is there again; `None`: not said.
    fn until_ms(&self) -> Option<u64> {
        let full: Vec<Window> = self
            .windows()
            .into_iter()
            .filter(|w| w.used >= 100.0)
            .collect();
        full.iter()
            .map(|w| w.until_ms)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()
    }

    pub fn limit(&self) -> Limit {
        let windows = self.windows();
        if self.reached() || windows.iter().any(|w| w.used >= 100.0) {
            Limit::UsedUp {
                until_ms: self.until_ms(),
            }
        } else if windows.is_empty() {
            Limit::NotKnown
        } else {
            Limit::HasRoom
        }
    }

    pub fn plan(&self) -> Option<&str> {
        self.0["planType"].as_str()
    }

    /// Bought credits go on by themselves when the plan is used up, and no
    /// switch for it is known: who has some gets no work without a person.
    pub fn billing(&self) -> (Billing, Option<String>) {
        let credits = &self.0["credits"];
        match (
            credits["hasCredits"].as_bool(),
            credits["unlimited"].as_bool(),
        ) {
            (Some(true), _) | (_, Some(true)) => (
                Billing::Refused,
                Some("bought credits go on after the plan's limit".into()),
            ),
            (Some(false), _) => (Billing::Confirmed, None),
            _ => (
                Billing::Unknown,
                Some("Codex does not say whether credits go on after the plan's limit".into()),
            ),
        }
    }

    fn rows(&self, rows: &Rows) -> Vec<String> {
        let windows = self.windows();
        windows
            .iter()
            .map(|w| {
                let rejected = self.reached() && w.used >= 100.0;
                json!({ "type": "rate_limit_event", "session_id": rows.session, "rate_limit_info": {
                    "status": if rejected { "rejected" } else { "allowed" },
                    "rateLimitType": w.kind(), "utilization": w.used / 100.0,
                    "resetsAt": w.until_ms.map(|ms| ms / 1000) } })
                .to_string()
            })
            .collect()
    }
}

/// `codexErrorInfo` in Deck's words; `None`: it failed, and that is no fault
/// of the way there (the task was too long, a filter of the provider).
fn fault(info: &Value, limits: &Limits) -> Option<Fault> {
    let limit = || Fault::Limit {
        until_ms: limits.until_ms(),
    };
    if let Some(word) = info.as_str() {
        return match word {
            "usageLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded"
            | "gatewaySpendLimitExceeded" => Some(limit()),
            "rateLimitExceeded"
            | "flexUnavailable"
            | "serverOverloaded"
            | "policyCapacityUnavailable"
            | "internalServerError" => Some(Fault::Overloaded),
            "unauthorized" => Some(Fault::Auth),
            "modelNotFound" => Some(Fault::Denied),
            "badRequest" => Some(Fault::Protocol),
            _ => None,
        };
    }
    let (kind, more) = info.as_object()?.iter().next()?;
    match kind.as_str() {
        "httpConnectionFailed"
        | "responseStreamConnectionFailed"
        | "responseStreamDisconnected"
        | "responseTooManyFailedAttempts" => Some(match more["httpStatusCode"].as_u64() {
            Some(401) => Fault::Auth,
            Some(403) => Fault::Denied,
            Some(429 | 500..=599) => Fault::Overloaded,
            _ => Fault::Network,
        }),
        _ => None,
    }
}

// ---- the program's words -----------------------------------------------------

fn initialize() -> Value {
    json!({ "clientInfo": { "name": "deck_server", "title": "Netrunner Deck",
        "version": env!("CARGO_PKG_VERSION") } })
}

fn models_of(reply: &Value) -> Vec<Model> {
    let all = reply["data"].as_array().into_iter().flatten();
    all.filter(|m| m["hidden"] != true)
        .filter_map(|m| {
            let id = m["model"].as_str().or(m["id"].as_str())?;
            let images = m["inputModalities"].as_array();
            Some(Model {
                id: id.into(),
                title: m["displayName"].as_str().unwrap_or(id).into(),
                context: None,
                images: images.is_some_and(|all| all.iter().any(|k| k == "image")),
                usual: m["isDefault"] == true,
            })
        })
        .collect()
}

/// Whether this account may be used at all, from the reply to `account/read`.
fn signed_in(reply: &Value) -> Result<(), Refusal> {
    let refused = |code, message: &str| {
        Err(Refusal {
            code,
            message: message.into(),
        })
    };
    match reply["account"]["type"].as_str() {
        Some("chatgpt") => Ok(()),
        None if reply["account"].is_null() => refused(RefusalCode::Login, "Codex is not signed in"),
        _ => refused(
            RefusalCode::Billing,
            "Codex is signed in with a key, not with a ChatGPT plan",
        ),
    }
}

/// What it runs, by ICE's name for the shell.
pub(super) fn shell(command: &str) -> &'static str {
    let first = command.trim_start().trim_start_matches(['"', '\'']);
    let program = first.split(['"', '\'']).next().unwrap_or(first);
    // A path in quotes may hold blanks.
    let program = if command.trim_start().starts_with(['"', '\'']) {
        program
    } else {
        first.split_whitespace().next().unwrap_or_default()
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.to_ascii_lowercase().trim_end_matches(".exe") {
        "powershell" | "pwsh" => "PowerShell",
        _ => "Bash",
    }
}

/// The tools of an item, each with its input: a change of files is one for
/// each file, so that ICE sees every path.
fn tools(item: &Value, cwd: &str) -> Vec<(String, String, Value)> {
    let id = text_of(item, "id").to_string();
    match text_of(item, "type") {
        "commandExecution" => {
            let command = text_of(item, "command");
            vec![(id, shell(command).into(), json!({ "command": command }))]
        }
        "fileChange" => {
            let full = |path: &str| {
                let path = Path::new(path);
                Path::new(cwd).join(path).display().to_string()
            };
            let mut all = Vec::new();
            for change in item["changes"].as_array().into_iter().flatten() {
                let kind = &change["kind"];
                let what = kind.as_str().unwrap_or(text_of(kind, "type"));
                let moved = kind["move_path"].as_str();
                for path in change["path"].as_str().into_iter().chain(moved) {
                    all.push((
                        format!("{id}#{}", all.len()),
                        "Write".to_string(),
                        json!({ "file_path": full(path), "content": change["diff"], "change": what }),
                    ));
                }
            }
            all
        }
        "mcpToolCall" => {
            let name = format!(
                "mcp__{}__{}",
                text_of(item, "server"),
                text_of(item, "tool")
            );
            vec![(id, name, item["arguments"].clone())]
        }
        "webSearch" => vec![(
            id,
            "other__web_search".into(),
            json!({ "query": item["query"] }),
        )],
        "dynamicToolCall" | "collabAgentToolCall" => {
            let input = item.get("arguments").unwrap_or(&item["prompt"]);
            let input = json!({ "input": input });
            vec![(id, format!("other__{}", text_of(item, "tool")), input)]
        }
        "imageGeneration" | "imageView" => {
            vec![(id, format!("other__{}", text_of(item, "type")), json!({}))]
        }
        _ => Vec::new(),
    }
}

/// What a finished item gave, and whether that was an error.
fn outcome_of(item: &Value) -> (String, bool) {
    let bad = matches!(item["status"].as_str(), Some("failed" | "declined"));
    match text_of(item, "type") {
        "commandExecution" => {
            let code = item["exitCode"].as_i64();
            let mut out = text_of(item, "aggregatedOutput").to_string();
            if let Some(code) = code.filter(|c| *c != 0) {
                out.push_str(&format!("\nexit code {code}"));
            }
            (out, bad || code.is_some_and(|c| c != 0))
        }
        "mcpToolCall" => {
            let error = item["error"]["message"].as_str();
            let content = item["result"]["content"].as_array().into_iter().flatten();
            let said: Vec<&str> = content.filter_map(|c| c["text"].as_str()).collect();
            let text = error.map_or_else(|| said.join("\n"), str::to_string);
            (text, bad || error.is_some())
        }
        _ => {
            let word = item["status"].as_str().unwrap_or("completed");
            (word.into(), bad || item["success"] == false)
        }
    }
}

// ---- the adapter -------------------------------------------------------------

impl Codex {
    fn request(&mut self, step: &mut Step, want: Want, method: &str, params: Value) {
        self.next += 1;
        self.wants.insert(self.next, want);
        step.write
            .push(json!({ "id": self.next, "method": method, "params": params }).to_string());
    }

    fn answer(step: &mut Step, rpc: &Value, result: Value) {
        step.write
            .push(json!({ "id": rpc, "result": result }).to_string());
    }

    /// No message goes to this program any more; those that wait end with why.
    fn stop(&mut self, step: &mut Step, refusal: Refusal, fault: Option<Fault>) {
        if self.stopped.is_some() {
            return;
        }
        let waiting: Vec<_> = self.given.drain(..).chain(self.queue.drain(..)).collect();
        for (id, row) in &waiting {
            step.rows.push(self.rows.echo(id, row));
        }
        if !waiting.is_empty() || self.busy() {
            self.end(
                step,
                outcome(fault.as_ref()),
                fault.clone(),
                refusal.message.clone(),
                None,
            );
        } else {
            step.rows.push(self.rows.log(&refusal.message));
        }
        self.stopped = Some(refusal);
        self.open = false;
    }

    fn busy(&self) -> bool {
        self.starting || self.turn.is_some()
    }

    fn open_thread(&mut self, step: &mut Step) {
        let mut params = json!({
            "cwd": self.cwd, "approvalPolicy": "untrusted", "approvalsReviewer": "user",
            "sandbox": self.sandbox,
        });
        if let Some(model) = &self.model {
            params["model"] = json!(model);
        }
        if let Some(text) = &self.instructions {
            params["developerInstructions"] = json!(text);
        }
        let method = match &self.thread {
            Some(id) => {
                params["threadId"] = json!(id);
                "thread/resume"
            }
            None => "thread/start",
        };
        self.request(step, Want::Thread, method, params);
    }

    /// Writes what waits, as far as the program takes it now.
    fn pump(&mut self, step: &mut Step) {
        while self.open && !self.starting && !(self.turn.is_some() && self.no_steer) {
            let Some((id, row)) = self.queue.pop_front() else {
                return;
            };
            if self.known.contains(&id) {
                step.rows.extend(self.rows.known(&id, &row));
                continue;
            }
            let mut params =
                json!({ "threadId": self.thread, "clientUserMessageId": id, "input": input(&row) });
            self.given.push((id.clone(), row));
            if let Some(turn) = &self.turn {
                params["expectedTurnId"] = json!(turn);
                self.request(step, Want::Steer(id), "turn/steer", params);
            } else {
                params["approvalPolicy"] = json!("untrusted");
                params["approvalsReviewer"] = json!("user");
                if let Some(model) = &self.model {
                    params["model"] = json!(model);
                }
                (self.starting, self.first) = (true, Some(id.clone()));
                self.request(step, Want::Turn(id), "turn/start", params);
            }
        }
    }

    /// The messages of these turns are in the thread. `false`: not all items of
    /// them were told, so there may be more.
    fn knows(&mut self, turns: &Value) -> bool {
        let turns = turns.as_array().into_iter().flatten();
        let whole = turns.clone().all(|t| t["itemsView"] == "full");
        let items = turns.flat_map(|t| t["items"].as_array().into_iter().flatten());
        let ids = items.filter_map(|i| i["clientId"].as_str());
        self.known.extend(ids.map(str::to_string));
        whole
    }

    /// `cursor`: `None`: from the newest turn on.
    fn older(&mut self, step: &mut Step, cursor: Option<&str>, pages: u32) {
        let params = json!({ "threadId": self.thread, "cursor": cursor, "limit": 20,
            "sortDirection": "desc", "itemsView": "full" });
        self.request(step, Want::Older(pages + 1), "thread/turns/list", params);
    }

    fn taken(&mut self, step: &mut Step, id: &str) {
        if let Some(at) = self.given.iter().position(|(g, _)| g == id) {
            let (id, row) = self.given.remove(at);
            if !std::mem::replace(&mut self.said_init, true) {
                let native = self.thread.as_deref().unwrap_or_default();
                step.rows.push(self.rows.init(&self.cwd, native));
            }
            step.rows.push(self.rows.echo(&id, &row));
            self.known.insert(id);
        }
    }

    fn began(&mut self, step: &mut Step, turn: &str) {
        self.starting = false;
        if self.turn.is_none() {
            self.turn = Some(turn.to_string());
        }
        if std::mem::take(&mut self.stop) {
            self.interrupt(step);
        }
    }

    fn interrupt(&mut self, step: &mut Step) {
        if self.starting && self.turn.is_none() {
            self.stop = true;
        } else if let Some(turn) = &self.turn {
            let params = json!({ "threadId": self.thread, "turnId": turn });
            self.request(step, Want::Other, "turn/interrupt", params);
        }
    }

    fn end(
        &mut self,
        step: &mut Step,
        outcome: Outcome,
        fault: Option<Fault>,
        text: String,
        ms: Option<u64>,
    ) {
        for asked in std::mem::take(&mut self.asked) {
            step.rows
                .extend(asked.ids().iter().map(|id| self.rows.withdrawn(id)));
        }
        let mut refused: Vec<String> = Vec::new();
        for (_, tool) in std::mem::take(&mut self.refused) {
            if !refused.contains(&tool) {
                refused.push(tool);
            }
        }
        let spent = std::mem::take(&mut self.spent);
        let mut row = self.rows.result(End {
            outcome,
            fault,
            text,
            refused,
        });
        if self.calls > 0 {
            let all = self.totals.entry(self.rows.model.clone()).or_default();
            all.input += spent.input;
            all.cached += spent.cached;
            all.written += spent.written;
            all.out += spent.out;
            all.window = spent.window;
        }
        if let Ok(mut v) = serde_json::from_str::<Value>(&row) {
            if let Some(ms) = ms {
                v["duration_ms"] = json!(ms);
            }
            if self.calls > 0 {
                let all = self.totals.iter().map(|(m, t)| (m.clone(), t.usage()));
                v["modelUsage"] = Value::Object(all.collect());
            }
            row = v.to_string();
        }
        step.rows.push(row);
        self.over = self.turn.take().or(self.over.take());
        (self.starting, self.no_steer, self.stop) = (false, false, false);
        self.first = None;
        (self.calls, self.said, self.error) = (0, None, None);
        self.said_init = false;
        self.words.clear();
        self.items.clear();
    }

    fn refuse(&mut self, item: &str, tool: &str) {
        if !self.refused.iter().any(|(i, _)| i == item) {
            self.refused.push((item.into(), tool.into()));
        }
    }

    fn replied(&mut self, step: &mut Step, want: Want, v: &Value) {
        let (ok, error) = (&v["result"], &v["error"]);
        let failed = error.is_object();
        let why = || text_of(error, "message").to_string();
        match want {
            Want::Init if failed => self.stop(step, protocol(why()), Some(Fault::Protocol)),
            Want::Init => match tried(ok["userAgent"].as_str(), LEAST) {
                Able::Yes => {
                    step.write
                        .push(json!({ "method": "initialized" }).to_string());
                    self.request(
                        step,
                        Want::Account,
                        "account/read",
                        json!({ "refreshToken": false }),
                    );
                }
                Able::No { why } => self.stop(step, version(&why), None),
                Able::Unknown => self.stop(step, version("this version was not tried yet"), None),
            },
            Want::Account if failed => self.stop(step, protocol(why()), Some(Fault::Protocol)),
            Want::Account => match signed_in(ok) {
                Ok(()) => {
                    self.account = Some(ok["account"].clone());
                    self.request(step, Want::Models, "model/list", json!({}));
                }
                Err(refusal) => {
                    if refusal.code == RefusalCode::Login {
                        step.rows
                            .push(self.rows.hello(json!({ "tokenSource": "none" }), &[]));
                    }
                    self.stop(step, refusal, Some(Fault::Auth));
                }
            },
            Want::Models => {
                let account = self.account.take().unwrap_or_default();
                let account =
                    json!({ "email": account["email"], "subscriptionType": account["planType"] });
                step.rows.push(self.rows.hello(account, &models_of(ok)));
                self.open_thread(step);
            }
            Want::Thread if failed => self.stop(step, protocol(why()), Some(Fault::Protocol)),
            Want::Thread => {
                if let Err(refusal) = ours(ok, self.sandbox) {
                    return self.stop(step, refusal, None);
                }
                self.thread = Some(text_of(&ok["thread"], "id").to_string());
                self.rows.model = text_of(ok, "model").to_string();
                let whole = self.knows(&ok["thread"]["turns"]);
                match ok["turnsBackwardsCursor"].as_str() {
                    _ if !whole => self.older(step, None, 0),
                    Some(cursor) => self.older(step, Some(cursor), 0),
                    None => {
                        self.open = true;
                        self.pump(step);
                    }
                }
            }
            Want::Older(_) if failed || !ok["data"].is_array() || !self.knows(&ok["data"]) => {
                // Sent again it might be done twice; not echoed, it is nobody's.
                self.doubted = self.queue.drain(..).map(|(id, _)| id).collect();
                if !self.doubted.is_empty() {
                    let text = DOUBT.to_string();
                    self.end(step, Outcome::Lost, Some(Fault::Lost), text, None);
                }
                self.open = true;
            }
            Want::Older(pages) => match ok["nextCursor"].as_str() {
                Some(cursor) if pages < PAGES => self.older(step, Some(cursor), pages),
                _ => {
                    self.open = true;
                    self.pump(step);
                }
            },
            // Its turn is over, and the message was echoed there.
            Want::Turn(id) if self.first.as_ref() != Some(&id) => {
                let turn = &ok["turn"]["id"];
                if self.stopped.is_some() && turn.is_string() {
                    let params = json!({ "threadId": self.thread, "turnId": turn });
                    self.request(step, Want::Other, "turn/interrupt", params);
                }
            }
            Want::Turn(id) if failed => {
                self.taken(step, &id);
                let fault = match error["code"].as_i64() {
                    Some(-32001) => Fault::Overloaded,
                    _ => Fault::Protocol,
                };
                self.end(step, Outcome::Failed, Some(fault), why(), None);
                self.pump(step);
            }
            Want::Turn(id) => {
                self.first = None;
                self.taken(step, &id);
                if self.starting {
                    self.began(step, text_of(&ok["turn"], "id"));
                }
                self.pump(step);
            }
            Want::Steer(id) if failed => {
                // Not taken: the next turn has it.
                if let Some(at) = self.given.iter().position(|(g, _)| *g == id) {
                    let back = self.given.remove(at);
                    self.queue.push_front(back);
                }
                self.no_steer = self.turn.is_some();
                self.pump(step);
            }
            Want::Steer(id) if self.busy() && self.said_init => self.taken(step, &id),
            Want::Steer(id) => {
                // Taken by the turn that is over: no other follows for it.
                if let Some(at) = self.given.iter().position(|(g, _)| *g == id) {
                    let (id, row) = self.given.remove(at);
                    step.rows.extend(self.rows.known(&id, &row));
                    self.known.insert(id);
                }
            }
            Want::Other => {}
        }
    }

    fn told(&mut self, step: &mut Step, method: &str, p: &Value) {
        if method == "account/rateLimits/updated" {
            self.limits.take(&p["rateLimits"]);
            step.rows.extend(self.limits.rows(&self.rows));
            return;
        }
        if method == "serverRequest/resolved" {
            if let Some(at) = self.asked.iter().position(|a| a.rpc == p["requestId"]) {
                let gone = self.asked.remove(at);
                step.rows
                    .extend(gone.ids().iter().map(|id| self.rows.withdrawn(id)));
            }
            return;
        }
        // A helper's thread: only its requests are ours.
        if self.thread.is_none() || p["threadId"].as_str() != self.thread.as_deref() {
            return;
        }
        match method {
            "turn/started" | "turn/completed"
                if self.over.is_some() && self.over.as_deref() == p["turn"]["id"].as_str() => {}
            "turn/started" if self.stopped.is_none() => self.began(step, text_of(&p["turn"], "id")),
            "item/autoApprovalReview/started" => {
                self.interrupt(step);
                self.stop(step, not_ours("a model of the provider"), None);
            }
            "item/agentMessage/delta" => {
                if self.said.as_deref() != p["itemId"].as_str() {
                    self.said = p["itemId"].as_str().map(str::to_string);
                    step.rows.push(self.rows.event(
                        json!({ "type": "content_block_start", "content_block": { "type": "text" } }),
                    ));
                }
                step.rows.push(self.rows.delta(text_of(p, "delta")));
            }
            "item/started" => {
                let item = &p["item"];
                if let (Some("userMessage"), Some(id)) =
                    (item["type"].as_str(), item["clientId"].as_str())
                {
                    return self.taken(step, id);
                }
                for (id, tool, input) in tools(item, &self.cwd) {
                    step.rows.push(self.rows.tool_use(&id, &tool, &input));
                }
                self.items.insert(text_of(item, "id").into(), item.clone());
            }
            "item/completed" => self.item(step, &p["item"]),
            "thread/tokenUsage/updated" => self.spend(step, &p["tokenUsage"]),
            "error" if p["willRetry"] != true => self.error = Some(self.why(&p["error"])),
            "turn/completed" if self.busy() => {
                let turn = &p["turn"];
                // Over before the answer to its start: the message comes first.
                if let Some(id) = self.first.take() {
                    self.taken(step, &id);
                }
                if self.turn.is_none() {
                    self.turn = turn["id"].as_str().map(str::to_string);
                }
                let (outcome, fault, text) = match text_of(turn, "status") {
                    "completed" => (Outcome::Completed, None, self.last_words(turn)),
                    "interrupted" => (Outcome::Interrupted, None, "interrupted".into()),
                    _ => {
                        let said = turn["error"].is_object().then(|| self.why(&turn["error"]));
                        let (fault, text) = said.or(self.error.take()).unwrap_or_default();
                        (outcome(fault.as_ref()), fault, text)
                    }
                };
                self.end(step, outcome, fault, text, turn["durationMs"].as_u64());
                self.pump(step);
            }
            _ => {}
        }
    }

    fn why(&self, error: &Value) -> (Option<Fault>, String) {
        let fault = fault(&error["codexErrorInfo"], &self.limits);
        (fault, text_of(error, "message").to_string())
    }

    fn last_words(&self, turn: &Value) -> String {
        let mut items = turn["items"].as_array().into_iter().flatten();
        let last = items.rfind(|i| i["type"] == "agentMessage");
        last.map_or(self.words.as_str(), |i| text_of(i, "text"))
            .to_string()
    }

    fn item(&mut self, step: &mut Step, item: &Value) {
        let id = text_of(item, "id").to_string();
        let began = self.items.remove(&id).is_some();
        match text_of(item, "type") {
            "userMessage" => {
                if let Some(client) = item["clientId"].as_str() {
                    self.taken(step, client);
                }
            }
            "agentMessage" => {
                let text = json!([{ "type": "text", "text": item["text"] }]);
                step.rows.push(self.rows.assistant(&id, text));
                self.words = text_of(item, "text").to_string();
            }
            "reasoning" => {
                let parts = item["summary"].as_array().into_iter().flatten();
                let text: Vec<&str> = parts.filter_map(Value::as_str).collect();
                if !text.is_empty() {
                    let block = json!([{ "type": "thinking", "thinking": text.join("\n\n") }]);
                    step.rows.push(self.rows.assistant(&id, block));
                }
            }
            "contextCompaction" => step.rows.push(
                json!({ "type": "system", "subtype": "compact_boundary", "session_id": self.rows.session })
                    .to_string(),
            ),
            _ => {
                let (text, bad) = outcome_of(item);
                for (call, tool, input) in tools(item, &self.cwd) {
                    if !began {
                        step.rows.push(self.rows.tool_use(&call, &tool, &input));
                    }
                    step.rows.push(self.rows.tool_result(&call, &text, bad));
                    if item["status"] == "declined" {
                        self.refuse(&id, &tool);
                    }
                }
            }
        }
    }

    /// One call of the model: `last` is that call, `inputTokens` with those of
    /// the cache.
    fn spend(&mut self, step: &mut Step, usage: &Value) {
        let n = |name: &str| usage["last"][name].as_u64().unwrap_or(0);
        let (cached, written) = (n("cachedInputTokens"), n("cacheWriteInputTokens"));
        let input = n("inputTokens").saturating_sub(cached + written);
        let out = n("outputTokens");
        self.calls += 1;
        let all = &mut self.spent;
        all.input += input;
        all.cached += cached;
        all.written += written;
        all.out += out;
        all.window = usage["modelContextWindow"].as_u64().unwrap_or(all.window);
        // Without a uuid and words it is drawn nowhere, but counted.
        let turn = self.turn.as_deref().unwrap_or_default();
        let id = format!("{CODEX}:{turn}/{}", self.calls);
        step.rows.push(
            json!({ "type": "assistant", "session_id": self.rows.session, "parent_tool_use_id": null,
                "message": { "id": id, "role": "assistant", "model": self.rows.model, "content": [],
                    "usage": { "input_tokens": input, "cache_read_input_tokens": cached,
                        "cache_creation_input_tokens": written, "output_tokens": out } } })
            .to_string(),
        );
    }

    /// The program asks.
    fn wanted(&mut self, step: &mut Step, rpc: &Value, method: &str, p: &Value) {
        let item = text_of(p, "itemId").to_string();
        let mut ask = |me: &mut Codex, calls: Vec<(String, String, Value)>, how: How| {
            for (id, tool, input) in calls {
                let cwd = p["cwd"].as_str().unwrap_or(&me.cwd).to_string();
                step.calls.push(Call {
                    id,
                    tool,
                    input,
                    cwd: Some(cwd),
                });
            }
            let (rpc, item) = (rpc.clone(), item.clone());
            me.asked.push(Asked { rpc, item, how });
        };
        // Two approvals of one item have names of their own.
        let id = match p["approvalId"].as_str() {
            Some(own) => format!("{item}:{own}"),
            None => item.clone(),
        };
        match method {
            "item/commandExecution/requestApproval" => {
                let command = text_of(p, "command");
                let plain = matches!(p["kind"].as_str(), None | Some("command"));
                let call = if plain && !command.is_empty() && p["networkApprovalContext"].is_null() {
                    (id, shell(command).to_string(), json!({ "command": command }))
                } else {
                    let kind = p["kind"].as_str().filter(|_| !plain).unwrap_or("network");
                    let input = json!({ "command": p["command"], "reason": p["reason"], "network": p["networkApprovalContext"] });
                    (id, format!("other__{kind}"), input)
                };
                ask(self, vec![call.clone()], decision(vec![call]));
            }
            "item/fileChange/requestApproval" => {
                let mut calls = self.items.get(&item).map(|i| tools(i, &self.cwd)).unwrap_or_default();
                // Not known which files, or a whole folder: a question.
                if calls.is_empty() || !p["grantRoot"].is_null() {
                    let input = json!({ "grant_root": p["grantRoot"], "reason": p["reason"] });
                    calls.push((format!("{id}#root"), "other__file_change".into(), input));
                }
                ask(self, calls.clone(), decision(calls));
            }
            "item/permissions/requestApproval" => {
                let tool = "other__permissions".to_string();
                let input = json!({ "permissions": p["permissions"], "reason": p["reason"] });
                let call = (id.clone(), input.clone());
                ask(self, vec![(id, tool, input)], How::Rights { call });
            }
            "mcpServer/elicitation/request" => {
                let server = text_of(p, "serverName");
                // It does not say for which call it asks: the one that waits.
                let of_it = |i: &&Value| i["type"] == "mcpToolCall" && i["server"] == server;
                let waits: Vec<&Value> = self.items.values().filter(of_it).collect();
                let approval = p["_meta"]["codex_approval_kind"] == "mcp_tool_call";
                if !approval {
                    let none = json!({ "action": "decline", "content": null, "_meta": null });
                    Codex::answer(step, rpc, none);
                    let text = format!("{server} asked for input, which Deck does not pass on: declined");
                    step.rows.push(self.rows.log(&text));
                    return;
                }
                let (id, tool, input) = match waits.as_slice() {
                    [one] => tools(one, &self.cwd).remove(0),
                    _ => {
                        let input = json!({ "message": p["message"], "params": p["_meta"]["tool_params"] });
                        (format!("elicitation-{rpc}"), "other__mcp".to_string(), input)
                    }
                };
                let call = (id.clone(), input.clone());
                ask(self, vec![(id, tool, input)], How::Mcp { call });
            }
            "item/tool/requestUserInput" => {
                let all: Vec<&Value> = p["questions"].as_array().into_iter().flatten().collect();
                // A secret would stand in the transcript.
                if all.is_empty() || all.iter().any(|q| q["isSecret"] == true) {
                    return Codex::answer(step, rpc, json!({ "answers": {} }));
                }
                let shown: Vec<Value> = all
                    .iter()
                    .map(|q| {
                        let options = if q["options"].is_array() { q["options"].clone() } else { json!([]) };
                        json!({ "question": q["question"], "header": q["header"], "multiSelect": false, "options": options })
                    })
                    .collect();
                let names = all.iter().map(|q| (text_of(q, "question").into(), text_of(q, "id").into()));
                let how = How::Questions {
                    id: id.clone(),
                    names: names.collect(),
                };
                let call = (id, crate::guard::QUESTION.into(), json!({ "questions": shown }));
                ask(self, vec![call], how);
            }
            _ => step.write.push(
                json!({ "id": rpc, "error": { "code": -32601, "message": "Deck does not do this" } }).to_string(),
            ),
        }
    }
}

/// Is `told`, the id of a result, how `call` ended? An approval's call may be
/// named after its item and itself (see `wanted`); the result has the item's.
pub fn ends(told: &str, call: &str) -> bool {
    let item = told.split_once('#').map_or(told, |(item, _)| item);
    let own = call.strip_prefix(item).unwrap_or_default();
    told == call || own.starts_with(':') || own == "#root"
}

fn decision(calls: Vec<(String, String, Value)>) -> How {
    How::Decision {
        left: calls
            .into_iter()
            .map(|(id, tool, input)| (id, (tool, input)))
            .collect(),
        denied: false,
    }
}

impl Asked {
    /// The calls or the card that still wait.
    fn ids(&self) -> Vec<String> {
        match &self.how {
            How::Decision { left, .. } => left.keys().cloned().collect(),
            How::Rights { call } | How::Mcp { call } => vec![call.0.clone()],
            How::Questions { id, .. } => vec![id.clone()],
        }
    }
}

fn protocol(message: String) -> Refusal {
    let code = RefusalCode::Protocol;
    Refusal { code, message }
}

fn version(why: &str) -> Refusal {
    Refusal {
        code: RefusalCode::Version,
        message: format!("Codex: {why}"),
    }
}

fn not_ours(who: &str) -> Refusal {
    protocol(format!(
        "Codex lets {who} answer for its calls instead of Deck"
    ))
}

/// Is the thread as it was asked for? The names are required in the reply.
fn ours(reply: &Value, sandbox: &str) -> Result<(), Refusal> {
    let who = reply["approvalsReviewer"].as_str();
    if who != Some("user") {
        return Err(not_ours(who.unwrap_or("nobody knows whom")));
    }
    // The user's settings may name another one, which is not the plan's.
    if reply["modelProvider"] != "openai" {
        return Err(Refusal {
            code: RefusalCode::Billing,
            message: "Codex works with another provider here than the ChatGPT plan".into(),
        });
    }
    if reply["approvalPolicy"] != "untrusted" {
        return Err(protocol("Codex does not ask before its calls".into()));
    }
    let kind = text_of(&reply["sandbox"], "type");
    let fits = kind == "readOnly" || (kind == "workspaceWrite" && sandbox == "workspace-write");
    if !fits {
        return Err(protocol(
            "Codex does not work in the sandbox it was given".into(),
        ));
    }
    match reply["thread"]["id"].as_str() {
        Some(_) => Ok(()),
        None => Err(protocol("Codex names no thread".into())),
    }
}

/// Claude's `user` line as Codex takes it.
fn input(row: &str) -> Value {
    let row: Value = serde_json::from_str(row).unwrap_or_default();
    let text = |t: &str| json!({ "type": "text", "text": t, "text_elements": [] });
    let content = &row["message"]["content"];
    if let Some(t) = content.as_str() {
        return json!([text(t)]);
    }
    let blocks = content.as_array().into_iter().flatten();
    blocks
        .filter_map(|b| match b["type"].as_str()? {
            "text" => Some(text(b["text"].as_str()?)),
            "image" => {
                let (kind, data) = (
                    b["source"]["media_type"].as_str()?,
                    b["source"]["data"].as_str()?,
                );
                Some(json!({ "type": "image", "url": format!("data:{kind};base64,{data}") }))
            }
            _ => None,
        })
        .collect()
}

/// A look at one account's program: what it is, and its limits as they stand;
/// `None`: it did not say, which is no news about them.
pub fn look(env: &ProbeEnv) -> (Probe, Option<Limits>) {
    let mut probe = Probe {
        can: can(),
        at_ms: env.now_ms,
        ..Probe::default()
    };
    let ask = |args: &[&str], lines: Vec<String>, until| Ask {
        args: args.iter().map(|a| a.to_string()).collect(),
        lines,
        until,
        within_ms: 20_000,
    };
    let Ok(said) = (env.run)(&ask(&["--version"], vec![], 0)) else {
        return (probe, None);
    };
    probe.installed = true;
    probe.version = super::numbers(&said.out).map(|[a, b, c]| format!("{a}.{b}.{c}"));
    probe.support = tried(probe.version.as_deref(), LEAST);
    // Without a slot there is no account to look at, and ~/.codex is the user's.
    if probe.support != Able::Yes || env.home.is_none() {
        return (probe, None);
    }
    let line = |id: u64, method: &str, params| {
        json!({ "id": id, "method": method, "params": params }).to_string()
    };
    let lines = vec![
        line(1, "initialize", initialize()),
        json!({ "method": "initialized" }).to_string(),
        line(2, "account/read", json!({ "refreshToken": false })),
        line(3, "model/list", json!({})),
        line(4, "account/rateLimits/read", json!({})),
    ];
    let Ok(ran) = (env.run)(&ask(&["app-server"], lines, 4)) else {
        return (probe, None);
    };
    let replies: Vec<Value> = ran
        .out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let reply = |id: u64| {
        let of = replies
            .iter()
            .find(|r| r["id"] == id && r["method"].is_null());
        of.map(|r| &r["result"]).filter(|r| r.is_object())
    };
    match reply(2).map(signed_in) {
        Some(Ok(())) => probe.signed_in = Able::Yes,
        Some(Err(no)) => {
            if no.code == RefusalCode::Billing {
                probe.billing = Billing::Refused;
                probe.billing_why = Some(no.message.clone());
            }
            probe.signed_in = Able::No { why: no.message };
            return (probe, None);
        }
        None => return (probe, None),
    }
    probe.login = reply(2)
        .and_then(|r| r["account"]["email"].as_str())
        .map(str::to_string);
    probe.models = reply(3).map(models_of).unwrap_or_default();
    let snapshot = reply(4).map(|all| &all["rateLimits"]);
    let limits = snapshot.filter(|s| s.is_object()).map(|s| {
        let mut limits = Limits::default();
        limits.take(s);
        limits
    });
    let shown = limits.clone().unwrap_or_default();
    probe.limit = shown.limit();
    (probe.billing, probe.billing_why) = shown.billing();
    (probe, limits)
}

impl Adapter for Codex {
    fn probe(&self, env: &ProbeEnv) -> Probe {
        look(env).0
    }

    fn launch(&mut self, start: &Start) -> Result<Launch, Refusal> {
        let (session, thread) = match &start.session {
            Session::New { id } => (id.clone(), None),
            Session::Resume { id, native } => (id.clone(), Some(native.clone())),
            Session::ResumeAt { id, .. } => {
                can().need(CODEX, Ability::Rewind)?;
                (id.clone(), None)
            }
        };
        if start.bound {
            let no = can().need(CODEX, Ability::Bound);
            no.map_err(|r| Refusal {
                code: RefusalCode::Policy,
                ..r
            })?;
        }
        let Some(home) = &start.home else {
            return Err(Refusal {
                code: RefusalCode::Login,
                message: "no Codex account is signed in here".into(),
            });
        };
        let kit = start.kit.as_ref().and_then(|k| k.instructions.clone());
        let text: Vec<String> = start.prompt.clone().into_iter().chain(kit).collect();
        *self = Codex {
            rows: Rows {
                session,
                model: start.model.clone().unwrap_or_default(),
            },
            cwd: start.cwd.display().to_string(),
            model: start.model.clone(),
            sandbox: match start.mode.as_deref() {
                Some("plan") => "read-only",
                _ => "workspace-write",
            },
            instructions: (!text.is_empty()).then(|| text.join("\n\n")),
            thread,
            ..Codex::default()
        };
        let mut first = Step::default();
        self.request(&mut first, Want::Init, "initialize", initialize());
        let mut env: Vec<_> = KEYS.iter().map(|k| (k.to_string(), None)).collect();
        env.push(("CODEX_HOME".into(), Some(home.display().to_string())));
        Ok(Launch {
            program: start.program.clone().unwrap_or("codex".into()),
            args: vec!["app-server".into()],
            env,
            files: Vec::new(),
            lines: first.write,
        })
    }

    fn op(&mut self, op: &Op) -> Result<Step, Refusal> {
        let mut step = Step::default();
        match op {
            Op::Say { id, row } => {
                if let Some(why) = &self.stopped {
                    return Err(why.clone());
                }
                if self.doubted.contains(id) {
                    return Err(protocol(DOUBT.into()));
                }
                self.queue.push_back((id.clone(), row.clone()));
                self.pump(&mut step);
            }
            Op::Interrupt { id } => {
                self.interrupt(&mut step);
                step.rows.push(
                    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id } })
                        .to_string(),
                );
            }
            Op::Answer { call, answer } => self.answered(&mut step, call, answer),
            Op::Model(model) => {
                self.model = Some(model.clone());
                step.rows
                    .push(crate::proto::settings(Some(Some(model)), None).to_string());
            }
            Op::Mode(_) => can().need(CODEX, Ability::Mode)?,
            Op::Control(line) => {
                let line: Value = serde_json::from_str(line).unwrap_or_default();
                let what = text_of(&line["request"], "subtype");
                if what != "initialize" {
                    return Err(Refusal {
                        code: RefusalCode::Unsupported,
                        message: format!("{CODEX} has no {what}"),
                    });
                }
            }
        }
        Ok(step)
    }

    fn line(&mut self, line: &str) -> Step {
        let mut step = Step::default();
        let v: Value = serde_json::from_str(line).unwrap_or_default();
        match (v["method"].as_str(), v.get("id")) {
            (Some(method), Some(id)) => self.wanted(&mut step, id, method, &v["params"]),
            (Some(method), None) => self.told(&mut step, method, &v["params"]),
            (None, Some(id)) => {
                if let Some(want) = id.as_u64().and_then(|id| self.wants.remove(&id)) {
                    self.replied(&mut step, want, &v);
                }
            }
            (None, None) => {}
        }
        step
    }

    fn ended(&mut self, code: Option<i32>) -> Step {
        let mut step = Step::default();
        if self.busy() {
            let code = code.map_or("without a code".into(), |c| format!("with code {c}"));
            let text = format!("Codex ended {code} in the middle of the turn");
            self.end(&mut step, Outcome::Lost, Some(Fault::Lost), text, None);
        }
        self.open = false;
        step
    }
}

impl Codex {
    fn answered(&mut self, step: &mut Step, call: &str, answer: &Answer) {
        let Some(at) = self
            .asked
            .iter()
            .position(|a| a.ids().iter().any(|id| id == call))
        else {
            return;
        };
        let item = self.asked[at].item.clone();
        // It cannot be made to do something else than it asked for.
        let allowed = |asked: &Value| match answer {
            Answer::Allow { input } => input.as_ref().is_none_or(|i| i == asked),
            Answer::Deny { .. } => false,
        };
        let mut refused = None;
        let result = match &mut self.asked[at].how {
            How::Decision { left, denied } => {
                let Some((tool, input)) = left.remove(call) else {
                    return;
                };
                if !allowed(&input) {
                    *denied = true;
                    refused = Some(tool);
                }
                if !*denied && !left.is_empty() {
                    return;
                }
                json!({ "decision": if *denied { "decline" } else { "accept" } })
            }
            How::Rights { call } => {
                let ok = allowed(&call.1);
                if !ok {
                    refused = Some("other__permissions".into());
                }
                let rights = if ok {
                    call.1["permissions"].clone()
                } else {
                    json!({})
                };
                json!({ "permissions": rights, "scope": "turn" })
            }
            How::Mcp { call } => {
                let ok = allowed(&call.1);
                if !ok {
                    let of = self
                        .items
                        .get(&call.0)
                        .map(|i| tools(i, &self.cwd).remove(0).1);
                    refused = Some(of.unwrap_or("other__mcp".into()));
                }
                let (action, content) = if ok {
                    ("accept", json!({}))
                } else {
                    ("decline", Value::Null)
                };
                json!({ "action": action, "content": content, "_meta": null })
            }
            How::Questions { names, .. } => {
                let said = match answer {
                    Answer::Allow { input: Some(i) } => i["answers"].clone(),
                    _ => Value::Null,
                };
                let answers = names.iter().filter_map(|(question, id)| {
                    let one = match &said[question] {
                        Value::Array(all) => json!(all),
                        Value::String(one) => json!([one]),
                        _ => return None,
                    };
                    Some((id.clone(), json!({ "answers": one })))
                });
                json!({ "answers": answers.collect::<serde_json::Map<_, _>>() })
            }
        };
        let asked = self.asked.remove(at);
        // Refused for one file, the others need no answer.
        let rest = asked.ids().into_iter().filter(|id| id != call);
        if matches!(asked.how, How::Decision { .. }) {
            step.rows.extend(rest.map(|id| self.rows.withdrawn(&id)));
        }
        if let Some(tool) = refused {
            self.refuse(&item, &tool);
        }
        Codex::answer(step, &asked.rpc, result);
    }
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
