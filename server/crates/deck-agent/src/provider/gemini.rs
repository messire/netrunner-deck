//! Gemini through the Antigravity CLI, `agy acp`: the Agent Client Protocol,
//! version 1, JSON-RPC one object a line.
//!
//! * **Terms.** The program is used as it is, through an interface its maker
//!   supports; its tokens are never read, and no key is ever used
//!   (<https://antigravity.google/terms>, item 6; `/docs/cli/acp`).
//! * **Account.** The login is in the system's keyring: one for the user of
//!   the machine, and the protocol does not name it.
//! * **What is not asked about.** The user's own allow rules in
//!   `~/.gemini/antigravity-cli/settings.json` let calls run unasked, and what
//!   else does is not documented: no work under a data class here.
//! * **Once.** The protocol takes no id of a message: it counts as taken when
//!   the program shows any work on it. Before that nobody knows.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use serde_json::{json, Value};

use super::codex::{outcome, shell, text_of, End, Rows};
use super::{
    tried, Abilities, Ability, Able, Adapter, Answer, Ask, Billing, Call, Fault, Launch, Model, Op,
    Outcome, Probe, ProbeEnv, Refusal, RefusalCode, Session, Start, Step, GEMINI,
};

/// The oldest version whose protocol this file knows.
pub const LEAST: [u64; 3] = [1, 6, 5];
/// The user's settings of the program, below the home folder.
pub const SETTINGS: &str = ".gemini/antigravity-cli/settings.json";
/// With one of these it would work for a key or another endpoint.
const KEYS: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "AGY_ADC_AUTH",
];

pub fn can() -> Abilities {
    use Ability::*;
    let no = |why: &str| Able::No { why: why.into() };
    Abilities::of([
        (Approvals, Able::Yes),
        (Interrupt, Able::Yes),
        (Resume, Able::Yes),
        (Model, Able::Yes),
        (Images, Able::Yes),
        (Steer, no("a message waits for the end of the turn")),
        (Rewind, no("Deck cannot cut a Gemini session back")),
        (Mode, no("Gemini has none of Claude's modes")),
        (Usage, no("Antigravity tells no tokens of a turn")),
        (Limits, no("Antigravity does not say when a limit is over")),
        (
            Bound,
            no("it does not name its account, and the user's own rules let calls run unasked"),
        ),
        (Kit, no("only its instructions are handed over")),
    ])
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    Init,
    Session,
    /// An option of the session; `true`: without it nothing goes on.
    Set(bool),
    Prompt,
}

/// A permission request that waits.
#[derive(Debug)]
struct Asked {
    rpc: Value,
    /// The tool it is about.
    item: String,
    allow: Option<String>,
    reject: Option<String>,
    /// The calls made of it without an answer yet: tool and input.
    left: BTreeMap<String, (String, Value)>,
}

#[derive(Debug, Default)]
struct Item {
    /// All that was said of it, the later over the earlier.
    call: Value,
    /// The calls that were shown.
    shown: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Gemini {
    rows: Rows,
    cwd: String,
    model: Option<String>,
    /// `default` or `plan`; Deck keeps the other modes itself.
    mode: &'static str,
    /// Goes ahead of the first message of a new session.
    instructions: Option<String>,
    native: Option<String>,
    open: bool,
    stopped: Option<Refusal>,
    next: u64,
    wants: BTreeMap<u64, Want>,
    /// Options that must be set before the first message.
    unset: u32,
    queue: VecDeque<(String, String)>,
    /// A turn goes on, for the message with this id.
    turn: Option<String>,
    /// Its row, until the program shows work on it.
    given: Option<String>,
    asked: Vec<Asked>,
    refused: Vec<String>,
    /// The tools that were refused: such a one is an error, also if the
    /// program says that it is done.
    denied: BTreeSet<String>,
    items: BTreeMap<String, Item>,
    /// The words since the last tool, and what kind they are.
    said: String,
    thought: bool,
    /// The last message that is finished.
    words: String,
    parts: u32,
}

fn refusal(code: RefusalCode, message: impl Into<String>) -> Refusal {
    let message = message.into();
    Refusal { code, message }
}

fn fault(error: &Value) -> Option<Fault> {
    match error["code"].as_i64() {
        Some(-32000) => return Some(Fault::Auth),
        Some(-32700 | -32600 | -32601 | -32602) => return Some(Fault::Protocol),
        _ => {}
    }
    // (No code for it is documented.)
    let text = error.to_string().to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["resource_exhausted", "quota"]) {
        Some(Fault::Limit { until_ms: None })
    } else if has(&["overloaded", "unavailable"]) {
        Some(Fault::Overloaded)
    } else {
        None
    }
}

/// The calls of a tool, each with its input, by ICE's names: one for each
/// file, so that ICE sees every path.
fn tools(id: &str, call: &Value, cwd: &str) -> Vec<(String, String, Value)> {
    let raw = &call["rawInput"];
    let kind = call["kind"].as_str().unwrap_or("other");
    let name = call["name"].as_str().filter(|n| !n.is_empty());
    if let Some(mcp) = name.filter(|n| n.starts_with("mcp__")) {
        return vec![(id.into(), mcp.into(), raw.clone())];
    }
    let blocks = || call["content"].as_array().into_iter().flatten();
    let mut files: BTreeMap<String, Value> = BTreeMap::new();
    let mut add = |path: &str, text: Value| {
        let full = Path::new(cwd).join(path).display().to_string();
        let old = files.entry(full).or_default();
        if old.is_null() {
            *old = text;
        }
    };
    for b in blocks().filter(|b| b["type"] == "diff") {
        add(text_of(b, "path"), b["newText"].clone());
    }
    for at in call["locations"].as_array().into_iter().flatten() {
        add(text_of(at, "path"), Value::Null);
    }
    let tool = match kind {
        "execute" => {
            let command = ["command", "commandLine", "CommandLine"]
                .iter()
                .find_map(|k| raw[k].as_str());
            if let Some(command) = command.filter(|c| !c.is_empty()) {
                let input = json!({ "command": command });
                return vec![(id.into(), shell(command).into(), input)];
            }
            None
        }
        "read" => Some("Read"),
        "edit" | "delete" | "move" => Some("Write"),
        _ => None,
    };
    if let Some(tool) = tool.filter(|_| !files.is_empty()) {
        let one = |(n, (path, text)): (usize, (String, Value))| {
            let mut input = json!({ "file_path": path });
            if tool == "Write" {
                input["content"] = text;
                input["change"] = json!(kind);
            }
            (format!("{id}#{n}"), tool.to_string(), input)
        };
        return files.into_iter().enumerate().map(one).collect();
    }
    // Not known what it touches: a question.
    let input = json!({ "title": call["title"], "input": raw });
    let name = format!("other__{}", name.unwrap_or(kind));
    vec![(id.into(), name, input)]
}

/// What a tool gave, as text.
fn output(call: &Value) -> String {
    let blocks = call["content"].as_array().into_iter().flatten();
    let said: Vec<&str> = blocks
        .filter_map(|b| match b["type"].as_str()? {
            "content" => b["content"]["text"].as_str(),
            "diff" => b["path"].as_str(),
            _ => None,
        })
        .collect();
    if !said.is_empty() {
        return said.join("\n");
    }
    match &call["rawOutput"] {
        Value::Null => text_of(call, "status").into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Claude's `user` line as the protocol takes it.
fn prompt(row: &str) -> Vec<Value> {
    let row: Value = serde_json::from_str(row).unwrap_or_default();
    let text = |t: &str| json!({ "type": "text", "text": t });
    let content = &row["message"]["content"];
    if let Some(t) = content.as_str() {
        return vec![text(t)];
    }
    let blocks = content.as_array().into_iter().flatten();
    blocks
        .filter_map(|b| match b["type"].as_str()? {
            "text" => Some(text(b["text"].as_str()?)),
            "image" => {
                let of = &b["source"];
                Some(json!({ "type": "image", "mimeType": of["media_type"].as_str()?, "data": of["data"].as_str()? }))
            }
            _ => None,
        })
        .collect()
}

impl Gemini {
    fn request(&mut self, step: &mut Step, want: Want, method: &str, params: Value) {
        self.next += 1;
        self.wants.insert(self.next, want);
        let line = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        step.write.push(line.to_string());
    }

    fn answer(step: &mut Step, rpc: &Value, outcome: Value) {
        let line = json!({ "jsonrpc": "2.0", "id": rpc, "result": { "outcome": outcome } });
        step.write.push(line.to_string());
    }

    fn set(&mut self, step: &mut Step, must: bool, option: &str, value: &str) {
        self.unset += u32::from(must);
        let params = json!({ "sessionId": self.native, "configId": option, "value": value });
        self.request(step, Want::Set(must), "session/set_config_option", params);
    }

    /// No message goes to this program any more; those that wait end with why.
    fn stop(&mut self, step: &mut Step, why: Refusal, fault: Option<Fault>) {
        if self.stopped.is_some() {
            return;
        }
        let waiting = !self.queue.is_empty();
        for (id, row) in self.queue.drain(..) {
            step.rows.push(self.rows.echo(&id, &row));
        }
        if waiting || self.turn.is_some() {
            self.end(step, outcome(fault.as_ref()), fault, why.message.clone());
        } else {
            step.rows.push(self.rows.log(&why.message));
        }
        self.stopped = Some(why);
        self.open = false;
    }

    fn pump(&mut self, step: &mut Step) {
        if !self.open || self.unset > 0 || self.turn.is_some() {
            return;
        }
        let Some((id, row)) = self.queue.pop_front() else {
            return;
        };
        let mut blocks = prompt(&row);
        if let Some(text) = self.instructions.take() {
            blocks.insert(0, json!({ "type": "text", "text": text }));
        }
        (self.turn, self.given, self.parts) = (Some(id), Some(row), 0);
        let params = json!({ "sessionId": self.native, "prompt": blocks });
        self.request(step, Want::Prompt, "session/prompt", params);
    }

    /// The program works on the message.
    fn taken(&mut self, step: &mut Step) {
        if let (Some(id), Some(row)) = (&self.turn, self.given.take()) {
            // Whoever reads `system/init` takes it for a turn that goes on.
            let native = self.native.as_deref().unwrap_or_default();
            step.rows.push(self.rows.init(&self.cwd, native));
            step.rows.push(self.rows.echo(id, &row));
        }
    }

    /// The words so far are a message of their own.
    fn finish_words(&mut self, step: &mut Step) {
        if self.said.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.said);
        self.parts += 1;
        let id = format!(
            "{}:{}",
            self.turn.as_deref().unwrap_or_default(),
            self.parts
        );
        let block = match self.thought {
            true => json!([{ "type": "thinking", "thinking": text }]),
            false => json!([{ "type": "text", "text": text }]),
        };
        step.rows.push(self.rows.assistant(&id, block));
        if !self.thought {
            self.words = text;
        }
    }

    fn end(&mut self, step: &mut Step, outcome: Outcome, fault: Option<Fault>, text: String) {
        self.finish_words(step);
        for asked in std::mem::take(&mut self.asked) {
            let gone = asked.left.keys().map(|id| self.rows.withdrawn(id));
            step.rows.extend(gone);
        }
        for item in std::mem::take(&mut self.items).into_values() {
            let open = item.shown.iter();
            let open = open.map(|id| self.rows.tool_result(id, "it did not finish", true));
            step.rows.extend(open);
        }
        let text = match outcome {
            Outcome::Completed => std::mem::take(&mut self.words),
            _ => text,
        };
        let refused = std::mem::take(&mut self.refused);
        self.denied.clear();
        step.rows.push(self.rows.result(End {
            outcome,
            fault,
            text,
            refused,
            spent: None,
        }));
        self.turn = None;
        self.words.clear();
    }

    fn replied(&mut self, step: &mut Step, want: Want, v: &Value) {
        let (ok, error) = (&v["result"], &v["error"]);
        let failed = error.is_object();
        let why = text_of(error, "message").to_string();
        let protocol = |why: String| refusal(RefusalCode::Protocol, why);
        match want {
            Want::Init if failed => self.stop(step, protocol(why), Some(Fault::Protocol)),
            Want::Init => {
                let version = ok["agentInfo"]["version"].as_str();
                let no = match tried(version, LEAST) {
                    Able::Yes if ok["protocolVersion"] == 1 => None,
                    Able::Yes => Some("it speaks another version of the protocol".into()),
                    Able::No { why } => Some(why),
                    Able::Unknown => Some("this version was not tried yet".into()),
                };
                if let Some(why) = no {
                    let why = refusal(RefusalCode::Version, format!("Antigravity: {why}"));
                    return self.stop(step, why, None);
                }
                let mut params = json!({ "cwd": self.cwd, "mcpServers": [] });
                let method = match &self.native {
                    Some(id) => {
                        params["sessionId"] = json!(id);
                        "session/resume"
                    }
                    None => "session/new",
                };
                self.request(step, Want::Session, method, params);
            }
            Want::Session if failed => match fault(error) {
                Some(Fault::Auth) => {
                    let none = json!({ "tokenSource": "none" });
                    step.rows.push(self.rows.hello(none, &[]));
                    let why = refusal(
                        RefusalCode::Login,
                        "Gemini is not signed in: run `agy login` on this machine",
                    );
                    self.stop(step, why, Some(Fault::Auth));
                }
                other => self.stop(step, protocol(why), other.or(Some(Fault::Protocol))),
            },
            Want::Session => {
                if let Some(id) = ok["sessionId"].as_str() {
                    self.native = Some(id.into());
                }
                if self.native.is_none() {
                    let why = protocol("Antigravity names no session".into());
                    return self.stop(step, why, Some(Fault::Protocol));
                }
                let model = option(ok, "model");
                self.rows.model = match &self.model {
                    Some(named) => named.clone(),
                    None => text_of(model, "currentValue").to_string(),
                };
                // Who is signed in it does not say.
                step.rows
                    .push(self.rows.hello(json!({}), &models_of(model)));
                self.open = true;
                if let Some(model) = self.model.clone() {
                    self.set(step, true, "model", &model);
                }
                // Another one, by the user's settings, would answer for Deck.
                if option(ok, "mode")["currentValue"] != self.mode {
                    self.set(step, true, "mode", self.mode);
                }
                self.pump(step);
            }
            Want::Set(must) => {
                if must {
                    self.unset -= 1;
                }
                match (failed, must) {
                    (true, true) => {
                        let why = format!("Antigravity does not take the model or the mode: {why}");
                        self.stop(step, protocol(why), Some(Fault::Denied));
                    }
                    (true, false) => step.rows.push(self.rows.log(&why)),
                    (false, _) => {
                        let mode = option(ok, "mode")["currentValue"].as_str();
                        if self.unset == 0 && must && mode.is_some_and(|m| m != self.mode) {
                            let why = "Antigravity stays in a mode in which it does not ask";
                            self.stop(step, protocol(why.into()), Some(Fault::Protocol));
                        }
                        self.pump(step);
                    }
                }
            }
            Want::Prompt => {
                self.taken(step);
                let (outcome, fault, text) = if failed {
                    let fault = fault(error);
                    match error["code"].as_i64() {
                        Some(-32800) => (Outcome::Interrupted, None, "interrupted".into()),
                        _ => (outcome(fault.as_ref()), fault, why),
                    }
                } else {
                    match text_of(ok, "stopReason") {
                        "end_turn" => (Outcome::Completed, None, String::new()),
                        "cancelled" => (Outcome::Interrupted, None, "interrupted".into()),
                        other => (Outcome::Failed, None, format!("it stopped: {other}")),
                    }
                };
                self.end(step, outcome, fault, text);
                self.pump(step);
            }
        }
    }

    fn told(&mut self, step: &mut Step, p: &Value) {
        // Outside a turn it is the history, or a session of a helper.
        if self.turn.is_none() || p["sessionId"].as_str() != self.native.as_deref() {
            return;
        }
        let u = &p["update"];
        let kind = text_of(u, "sessionUpdate");
        match kind {
            "agent_message_chunk" | "agent_thought_chunk" => {
                self.taken(step);
                let Some(text) = u["content"]["text"].as_str() else {
                    return;
                };
                let thought = kind == "agent_thought_chunk";
                if thought != self.thought {
                    self.finish_words(step);
                    self.thought = thought;
                }
                if !thought {
                    if self.said.is_empty() {
                        step.rows.push(self.rows.event(
                            json!({ "type": "content_block_start", "content_block": { "type": "text" } }),
                        ));
                    }
                    step.rows.push(self.rows.delta(text));
                }
                self.said.push_str(text);
            }
            "tool_call" | "tool_call_update" => {
                self.taken(step);
                self.finish_words(step);
                self.tool(step, u);
            }
            _ => {}
        }
    }

    /// What is said of a tool, over what was said before.
    fn tool(&mut self, step: &mut Step, u: &Value) {
        let id = text_of(u, "toolCallId").to_string();
        let item = self.items.entry(id.clone()).or_default();
        if !item.call.is_object() {
            item.call = json!({});
        }
        for (key, value) in u.as_object().into_iter().flatten() {
            if !value.is_null() {
                item.call[key] = value.clone();
            }
        }
        let status = text_of(&item.call, "status").to_string();
        let over = matches!(status.as_str(), "completed" | "failed");
        if over || status == "in_progress" {
            self.show(step, &id);
        }
        if over {
            if let Some(item) = self.items.remove(&id) {
                let text = output(&item.call);
                let bad = status == "failed" || self.denied.contains(&id);
                let result = |id: &String| self.rows.tool_result(id, &text, bad);
                step.rows.extend(item.shown.iter().map(result));
            }
        }
    }

    /// Shows the calls of a tool once.
    fn show(&mut self, step: &mut Step, id: &str) -> Vec<(String, String, Value)> {
        let Some(item) = self.items.get_mut(id) else {
            return Vec::new();
        };
        let all = tools(id, &item.call, &self.cwd);
        if item.shown.is_empty() {
            for (id, tool, input) in &all {
                step.rows.push(self.rows.tool_use(id, tool, input));
                item.shown.push(id.clone());
            }
        }
        all
    }

    fn wanted(&mut self, step: &mut Step, rpc: &Value, method: &str, p: &Value) {
        if method != "session/request_permission" {
            let error = json!({ "code": -32601, "message": "Deck does not do this" });
            let line = json!({ "jsonrpc": "2.0", "id": rpc, "error": error });
            return step.write.push(line.to_string());
        }
        if self.turn.is_none() || p["sessionId"].as_str() != self.native.as_deref() {
            return Gemini::answer(step, rpc, json!({ "outcome": "cancelled" }));
        }
        self.taken(step);
        self.finish_words(step);
        self.tool(step, &p["toolCall"]);
        let item = text_of(&p["toolCall"], "toolCallId").to_string();
        let calls = self.show(step, &item);
        let by = |kind: &str| {
            let mut all = p["options"].as_array().into_iter().flatten();
            let one = all.find(|o| o["kind"] == kind)?;
            one["optionId"].as_str().map(str::to_string)
        };
        let asked = Asked {
            rpc: rpc.clone(),
            item,
            // Never for always: the next call would not be asked about.
            allow: by("allow_once"),
            reject: by("reject_once"),
            left: calls
                .iter()
                .map(|(id, tool, input)| (id.clone(), (tool.clone(), input.clone())))
                .collect(),
        };
        self.asked.push(asked);
        step.calls
            .extend(calls.into_iter().map(|(id, tool, input)| Call {
                id,
                tool,
                input,
                cwd: Some(self.cwd.clone()),
            }));
    }

    fn answered(&mut self, step: &mut Step, call: &str, answer: &Answer) {
        let waits = |a: &Asked| a.left.contains_key(call);
        let Some(at) = self.asked.iter().position(waits) else {
            return;
        };
        let asked = &mut self.asked[at];
        let Some((tool, input)) = asked.left.remove(call) else {
            return;
        };
        // It cannot be made to do something else than it asked for.
        let allowed = asked.allow.is_some()
            && match answer {
                Answer::Allow { input: changed } => changed.as_ref().is_none_or(|i| *i == input),
                Answer::Deny { .. } => false,
            };
        if allowed && !asked.left.is_empty() {
            return;
        }
        let asked = self.asked.remove(at);
        let option = if allowed { asked.allow } else { asked.reject };
        if !allowed {
            self.denied.insert(asked.item.clone());
            if !self.refused.contains(&tool) {
                self.refused.push(tool);
            }
            // Refused for one file, the others need no answer.
            let rest = asked.left.keys().map(|id| self.rows.withdrawn(id));
            step.rows.extend(rest);
        }
        let outcome = match option {
            Some(id) => json!({ "outcome": "selected", "optionId": id }),
            None => json!({ "outcome": "cancelled" }),
        };
        Gemini::answer(step, &asked.rpc, outcome);
    }
}

/// An option of the session, in a reply.
fn option<'a>(reply: &'a Value, id: &str) -> &'a Value {
    let mut all = reply["configOptions"].as_array().into_iter().flatten();
    all.find(|o| o["id"] == id).unwrap_or(&Value::Null)
}

/// The models of the account, from the session's option.
fn models_of(option: &Value) -> Vec<Model> {
    let all = option["options"].as_array().into_iter().flatten();
    // They may stand in groups.
    let one = |o: &Value| match o["options"].as_array() {
        Some(group) => group.clone(),
        None => vec![o.clone()],
    };
    all.flat_map(one)
        .filter_map(|o| {
            let id = o["value"].as_str()?;
            Some(Model {
                id: id.into(),
                title: o["name"].as_str().unwrap_or(id).into(),
                context: None,
                images: true,
                usual: option["currentValue"] == id,
            })
        })
        .collect()
}

/// Why the settings make it work with a key and not with a Google plan.
fn key(text: &str) -> Option<String> {
    let v: Value = serde_json::from_str(text).ok()?;
    let set = v["modelProvider"].as_str()? == "gemini";
    set.then(|| "Antigravity is set to work with a key".into())
}

/// What the user's settings of the program say of who pays, and whether they
/// ask before every call. No file: the program's own way, which asks.
fn settings(text: Option<&str>) -> (Billing, Option<String>, Able) {
    let v = match text.map(serde_json::from_str::<Value>) {
        None => json!({}),
        Some(Ok(v)) if v.is_object() => v,
        Some(_) => {
            let why = "Antigravity's settings cannot be read";
            return (Billing::Unknown, Some(why.into()), Able::Unknown);
        }
    };
    let asks = match &v["permissions"]["allow"] {
        Value::Null => Able::Yes,
        Value::Array(rules) if rules.is_empty() => Able::Yes,
        _ => Able::No {
            why: "rules in the user's settings let calls run unasked".into(),
        },
    };
    let (billing, why) = if let Some(why) = text.and_then(key) {
        return (Billing::Refused, Some(why), asks);
    } else {
        match v["useG1Credits"].as_bool() {
            Some(true) => (Billing::Refused, "credits go on after the plan's limit"),
            Some(false) => return (Billing::Confirmed, None, asks),
            None => (
                Billing::Unknown,
                "it is not set whether credits go on after the plan's limit",
            ),
        }
    };
    (billing, Some(why.into()), asks)
}

/// A look at the program. `text`: what is in the user's [`SETTINGS`]; `None`:
/// there is no such file.
pub fn look(env: &ProbeEnv, text: Option<&str>) -> Probe {
    let mut probe = Probe {
        can: can(),
        at_ms: env.now_ms,
        ..Probe::default()
    };
    let run = |args: &[&str]| {
        (env.run)(&Ask {
            args: args.iter().map(|a| a.to_string()).collect(),
            lines: Vec::new(),
            until: 0,
            within_ms: 20_000,
        })
    };
    let Ok(said) = run(&["--version"]) else {
        return probe;
    };
    probe.installed = true;
    probe.version = super::numbers(&said.out).map(|[a, b, c]| format!("{a}.{b}.{c}"));
    probe.support = tried(probe.version.as_deref(), LEAST);
    if probe.support != Able::Yes {
        return probe;
    }
    let (billing, why, asks) = settings(text);
    (probe.billing, probe.billing_why) = (billing, why);
    probe.can.0.insert(Ability::Approvals, asks);
    if let Some(why) = text.and_then(key) {
        // Not even a person's message goes to a key.
        probe.signed_in = Able::No { why };
        return probe;
    }
    probe.signed_in = match run(&["login", "--status"]).map(|r| r.code) {
        Ok(Some(0)) => Able::Yes,
        Ok(Some(1)) => Able::No {
            why: "run `agy login` on this machine".into(),
        },
        _ => Able::Unknown,
    };
    if probe.signed_in == Able::Yes {
        let all = run(&["models"]).map(|r| r.out).unwrap_or_default();
        // A slug, blanks, its name.
        let line = |l: &str| {
            let (id, title) = l.trim().split_once(char::is_whitespace)?;
            let slug = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-._/".contains(c);
            let fits = id.chars().all(slug) && id.contains(|c: char| c.is_ascii_digit());
            fits.then(|| Model {
                id: id.into(),
                title: title.trim().into(),
                images: true,
                ..Model::default()
            })
        };
        probe.models = all.lines().filter_map(line).collect();
    }
    probe
}

impl Adapter for Gemini {
    fn probe(&self, env: &ProbeEnv) -> Probe {
        look(env, None)
    }

    fn launch(&mut self, start: &Start) -> Result<Launch, Refusal> {
        let (session, native) = match &start.session {
            Session::New { id } => (id.clone(), None),
            Session::Resume { id, native } => (id.clone(), Some(native.clone())),
            Session::ResumeAt { id, .. } => {
                can().need(GEMINI, Ability::Rewind)?;
                (id.clone(), None)
            }
        };
        if start.bound {
            let no = can().need(GEMINI, Ability::Bound);
            no.map_err(|r| refusal(RefusalCode::Policy, r.message))?;
        }
        let kit = start.kit.as_ref().and_then(|k| k.instructions.clone());
        let text: Vec<String> = start.prompt.clone().into_iter().chain(kit).collect();
        *self = Gemini {
            rows: Rows {
                session,
                model: start.model.clone().unwrap_or_default(),
            },
            cwd: start.cwd.display().to_string(),
            model: start.model.clone().filter(|m| !m.is_empty()),
            mode: match start.mode.as_deref() {
                Some("plan") => "plan",
                _ => "default",
            },
            // A session that goes on has them.
            instructions: (native.is_none() && !text.is_empty()).then(|| text.join("\n\n")),
            native,
            ..Gemini::default()
        };
        let mut first = Step::default();
        let hello = json!({ "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "deck-server", "title": "Netrunner Deck", "version": env!("CARGO_PKG_VERSION") } });
        self.request(&mut first, Want::Init, "initialize", hello);
        Ok(Launch {
            program: start.program.clone().unwrap_or("agy".into()),
            // Without it one process serves all, also those of the user.
            args: vec!["acp".into(), "--process-per-session".into()],
            env: KEYS.iter().map(|k| (k.to_string(), None)).collect(),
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
                self.queue.push_back((id.clone(), row.clone()));
                self.pump(&mut step);
            }
            Op::Interrupt { id } => {
                if self.turn.is_some() {
                    let params = json!({ "sessionId": self.native });
                    let line =
                        json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": params });
                    step.write.push(line.to_string());
                    // What it asked needs an answer all the same.
                    for asked in std::mem::take(&mut self.asked) {
                        let gone = asked.left.keys().map(|id| self.rows.withdrawn(id));
                        step.rows.extend(gone);
                        Gemini::answer(&mut step, &asked.rpc, json!({ "outcome": "cancelled" }));
                    }
                }
                step.rows.push(
                    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id } })
                        .to_string(),
                );
            }
            Op::Answer { call, answer } => self.answered(&mut step, call, answer),
            Op::Model(model) => {
                self.model = Some(model.clone()).filter(|m| !m.is_empty());
                if self.open && !model.is_empty() {
                    self.set(&mut step, false, "model", model);
                    self.rows.model = model.clone();
                }
                step.rows
                    .push(crate::proto::settings(Some(Some(model)), None).to_string());
            }
            Op::Mode(_) => can().need(GEMINI, Ability::Mode)?,
            Op::Control(line) => {
                let line: Value = serde_json::from_str(line).unwrap_or_default();
                let what = text_of(&line["request"], "subtype");
                if what != "initialize" {
                    let why = format!("{GEMINI} has no {what}");
                    return Err(refusal(RefusalCode::Unsupported, why));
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
            (Some("session/update"), None) => self.told(&mut step, &v["params"]),
            (None, Some(id)) => {
                if let Some(want) = id.as_u64().and_then(|id| self.wants.remove(&id)) {
                    self.replied(&mut step, want, &v);
                }
            }
            _ => {}
        }
        step
    }

    fn ended(&mut self, code: Option<i32>) -> Step {
        let mut step = Step::default();
        if self.turn.is_some() {
            let code = code.map_or("without a code".into(), |c| format!("with code {c}"));
            let text = format!("Antigravity ended {code} in the middle of the turn");
            self.end(&mut step, Outcome::Lost, Some(Fault::Lost), text);
        }
        self.open = false;
        step
    }
}

#[cfg(test)]
#[path = "gemini_tests.rs"]
mod tests;
