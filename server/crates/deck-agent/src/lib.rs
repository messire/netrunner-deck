//! Headless Claude Code sessions for deck-server.
//!
//! deck-server runs Claude Code without a terminal: `deck-server agent`
//! (the *host*, one per pane) starts
//! `claude -p --input-format stream-json --output-format stream-json`,
//! the same control protocol the Agent SDK speaks, and relays it to the
//! server, which hands it to every Deck that shows the pane as a chat.
//!
//! This crate is the part of that which needs no server: the command line
//! for `claude`, the lines written to its stdin ([`proto`]), what an output
//! line means for the pane's status ([`Tracker`]), and the replay buffer a
//! client gets when it (re)subscribes ([`Backlog`]). The host and the
//! server's registry both use it, so they agree on every rule.
//!
//! The event stream is numbered by the host: `seq` grows by one per event
//! within an `epoch` (one host process). A client that comes back with the
//! same epoch and its last seq gets only what it missed.

pub mod attach;
pub mod chat;
pub mod courier;
pub mod disk;
pub mod echoes;
pub mod fates;
pub mod guard;
pub mod handover;
pub mod hold;
pub mod hosts;
pub mod links;
pub mod listeners;
pub mod loops;
pub mod meter;
pub mod node;
pub mod ops;
pub mod orchestra;
pub mod orchestra_store;
pub mod owed;
pub mod pages;
pub mod provider;
pub mod reaper;
pub mod refusal;
pub mod reports;
pub mod retry;
pub mod room;
pub mod state;
pub mod tally;
pub mod tree;
pub mod work;
pub mod worktrees;

pub use meter::Meter;
pub use state::{said, turn_error, AgentState, Ask, Directory, Facts, Reply, Said};

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::Arc;

use serde_json::{json, Value};

/// Hook source the host reports the pane's state under (not one of Herdr's
/// native agent sources, so Herdr takes its state from these reports).
pub const SOURCE: &str = "deck:agent";
/// Agent label on the pane while a host runs in it.
pub const AGENT_LABEL: &str = "deck-claude";
/// Request id of the `initialize` control request the host sends first;
/// its response (slash commands, models, account) is kept for every client.
pub const INIT_REQUEST_ID: &str = "deck-init";

/// The lines written to Claude Code's stdin.
pub mod proto {
    use super::*;

    /// One image the user pasted, base64 data with its media type.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Image {
        pub media_type: String,
        pub data: String,
    }

    const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

    /// Arguments for `claude` (without the program name).
    pub fn claude_args(
        session: Session<'_>,
        model: Option<&str>,
        permission_mode: Option<&str>,
    ) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
            // Bypass stays off until the user picks it in the chat; without
            // this flag Claude Code refuses to switch to it at all.
            "--allow-dangerously-skip-permissions",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        match session {
            Session::New(id) => args.extend(["--session-id".into(), id.into()]),
            Session::Resume(id) => args.extend(["--resume".into(), id.into()]),
            Session::ResumeAt(id, at) => args.extend([
                "--resume".into(),
                id.into(),
                "--resume-session-at".into(),
                at.into(),
            ]),
        }
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            args.extend(["--model".into(), model.into()]);
        }
        if let Some(mode) = permission_mode.filter(|m| !m.is_empty()) {
            args.extend(["--permission-mode".into(), mode.into()]);
        }
        args
    }

    /// Which conversation `claude` opens.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Session<'a> {
        /// A new one with this id (`--session-id`), so the id is known at once.
        New(&'a str),
        /// An existing one (`--resume`).
        Resume(&'a str),
        /// An existing one, cut back to the message with this uuid
        /// (`--resume-session-at`): what followed it is left out.
        ResumeAt(&'a str, &'a str),
    }

    /// Claude Code records a conversation's system prompt on its first
    /// request and sends that record on every resume, whatever
    /// `--append-system-prompt` says by then: a chat that got an updated
    /// deck-server, or was made MAIN, would never hear its new rules. So the
    /// record is off here (as `--system-prompt-snapshot off`, but a version
    /// that does not know the field ignores it instead of not starting).
    pub fn initialize() -> String {
        control_request(
            INIT_REQUEST_ID,
            json!({ "subtype": "initialize", "systemPromptSnapshot": false }),
        )
    }

    pub fn control_request(request_id: &str, request: Value) -> String {
        json!({ "type": "control_request", "request_id": request_id, "request": request })
            .to_string()
    }

    /// A user turn: text and pasted images. `claude` names it by `id` (a uuid)
    /// and takes none twice (`echoes`).
    pub fn user_message(text: &str, images: &[Image], id: Option<&str>) -> Result<String, String> {
        if text.trim().is_empty() && images.is_empty() {
            return Err("empty message".into());
        }
        let content = if images.is_empty() {
            Value::String(text.to_string())
        } else {
            let mut blocks = Vec::new();
            for image in images {
                if !IMAGE_TYPES.contains(&image.media_type.as_str()) {
                    return Err(format!("unsupported image type {}", image.media_type));
                }
                blocks.push(json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": image.media_type, "data": image.data },
                }));
            }
            if !text.trim().is_empty() {
                blocks.push(json!({ "type": "text", "text": text }));
            }
            Value::Array(blocks)
        };
        let mut line = json!({
            "type": "user",
            "message": { "role": "user", "content": content },
            "parent_tool_use_id": null,
            "session_id": "",
        });
        if let Some(id) = id {
            line["uuid"] = json!(id);
        }
        Ok(line.to_string())
    }

    /// The answer to a `can_use_tool` request. `response` is what the SDK
    /// returns from `canUseTool`: `{"behavior":"allow","updatedInput":{..}}`
    /// (the input may carry `answers` for AskUserQuestion) or
    /// `{"behavior":"deny","message":".."}`.
    pub fn permission_response(request_id: &str, response: &Value) -> Result<String, String> {
        match response.get("behavior").and_then(Value::as_str) {
            Some("allow") => {
                if !response.get("updatedInput").is_some_and(Value::is_object) {
                    return Err(
                        "allow needs updatedInput (the tool input, possibly changed)".into(),
                    );
                }
            }
            Some("deny") => {}
            _ => return Err("behavior must be allow or deny".into()),
        }
        Ok(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": request_id, "response": response },
        })
        .to_string())
    }

    pub fn interrupt(request_id: &str) -> String {
        control_request(request_id, json!({ "subtype": "interrupt" }))
    }

    pub fn set_model(request_id: &str, model: Option<&str>) -> String {
        control_request(
            request_id,
            json!({ "subtype": "set_model", "model": model }),
        )
    }

    /// Claude Code's permission modes known today (`claude --permission-mode`;
    /// `default` is the older name of `manual`). Not a gate: `claude` itself
    /// decides, so a host built before a new mode still passes it on.
    pub const PERMISSION_MODES: &[&str] = &[
        "default",
        "manual",
        "acceptEdits",
        "plan",
        "auto",
        "dontAsk",
        "bypassPermissions",
    ];

    pub fn set_permission_mode(request_id: &str, mode: &str) -> Result<String, String> {
        if mode.is_empty() || mode.len() > 40 || !mode.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!("not a permission mode: {mode}"));
        }
        Ok(control_request(
            request_id,
            json!({ "subtype": "set_permission_mode", "mode": mode }),
        ))
    }

    /// The host's own note in the event stream that a permission request
    /// was answered (by any client), so the others close their card.
    pub fn resolved(request_id: &str) -> Value {
        json!({ "type": "deck_resolved", "request_id": request_id })
    }

    /// The host's own note that `claude` accepted a model or permission
    /// mode change (`set_model` / `set_permission_mode` succeeded).
    pub fn settings(model: Option<Option<&str>>, permission_mode: Option<&str>) -> Value {
        let mut v = json!({ "type": "deck_settings" });
        if let Some(model) = model {
            v["model"] = json!(model);
        }
        if let Some(mode) = permission_mode {
            v["permission_mode"] = json!(mode);
        }
        v
    }

    /// The host's own note about the `claude` process: `state` is
    /// `running`, `exited` (with the exit code in `detail`) or `log` (a
    /// line `claude` wrote to stderr, in `detail`).
    pub fn host_state(state: &str, detail: Option<&str>) -> Value {
        json!({ "type": "deck_host", "state": state, "detail": detail })
    }

    /// Messages that no `claude` will get any more: a note for the chat, and
    /// their uuids for the server.
    pub fn dropped(ids: &[String], why: &str) -> Value {
        let text = format!("not sent: {} message(s), {why}", ids.len());
        json!({ "type": "deck_host", "state": "log", "detail": text, "dropped": ids })
    }

    /// Messages that `claude` said nothing about: only for the server.
    pub fn unsure(ids: &[String]) -> Value {
        json!({ "type": "deck_host", "state": "unsure", "unsure": ids })
    }

    /// `claude` started on this conversation: clients know the session id
    /// (and can show its transcript) before `claude` says anything. `account`:
    /// the email of the login it started on.
    pub fn running(session_id: &str, account: Option<&str>) -> Value {
        json!({ "type": "deck_host", "state": "running", "detail": null, "session_id": session_id,
            "account": account })
    }
}

/// Of a `deck_host` row: the account that [`Op::LoginChanges`] asked about.
pub const ASKED: &str = "asked";

/// One operation a client asks the host to perform (the server forwards
/// these over the host's inbox, one JSON line each).
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Send {
        text: String,
        images: Vec<proto::Image>,
        /// Its uuid, if the server gave it one: the same message sent again
        /// is taken once.
        id: Option<String>,
    },
    Respond {
        request_id: String,
        response: Value,
    },
    Interrupt,
    Set {
        model: Option<Option<String>>,
        permission_mode: Option<String>,
    },
    /// Open this existing conversation instead (archive restore): the host
    /// stops its `claude` and starts it again with `--resume`.
    Resume {
        session_id: String,
    },
    /// Edit a sent message: `claude` starts again on the same conversation
    /// cut back to the message `at` (the one before the edited message; none
    /// = the first message was edited: a new conversation), then gets
    /// `text` (and `images`) as the next message. Only while idle:
    /// interrupt first.
    Rewind {
        at: Option<String>,
        text: String,
        images: Vec<proto::Image>,
        id: Option<String>,
    },
    /// The attempt `n` of a task in this pane (ADR 0018). `end`: its program
    /// and all it started are ended, and none runs until the next attempt
    /// begins. Else the host asks the server which one works here now.
    Attempt {
        task: String,
        n: u32,
        end: bool,
    },
    /// The machine's login is about to become `account`: a program that may
    /// not go on under it ends now. Answered by a `deck_host` row with
    /// [`ASKED`], when none runs that may not.
    LoginChanges {
        account: String,
    },
    /// Start `claude` again on the same conversation once it is idle (it
    /// reads the account's credentials only when it starts; the server asks
    /// for this after an account switch or a sign-in).
    Restart,
    /// The server was updated: once idle, the host replaces itself with the
    /// server's current binary, on the same conversation (Unix: exec, so the
    /// pane keeps its process and terminal).
    Upgrade,
    /// The server stops: the host ends its `claude`, waiting for its last
    /// words no longer than `claude_ms`, and leaves what it has to the pane's
    /// next host (`handover`). `go_on`: the last turn is to go on there,
    /// although it ended.
    Leave {
        go_on: bool,
        claude_ms: u64,
    },
    /// A line from the server for the user, shown in the chat as a host
    /// note; `claude` does not get it.
    Note {
        text: String,
    },
}

/// The build a host or server was made from: the commit CI builds, else the
/// crate version (local builds). A host whose build differs from its
/// server's is upgraded (see [`Op::Upgrade`]).
/// The error a host gets when a newer host runs its pane; it then ends.
pub const SUPERSEDED: &str = "agent_superseded";

/// When the host with this epoch (`<pid>-<unix ms>`) started.
fn epoch_started_ms(epoch: &str) -> Option<u64> {
    epoch.rsplit_once('-')?.1.parse().ok()
}

/// `epoch` started before `current`: an older host of the same pane. A host
/// ends with its server, except when that was killed: then the next server
/// starts the pane's host again while the old one, cut from its terminal, may
/// run on and reconnect; the server refuses it ([`SUPERSEDED`]) so one session
/// never runs `claude` twice. In a live handover (Linux) the host lives on
/// (or re-execs itself, keeping its pid with a later time), so it is never
/// older than the pane's current host.
pub fn older_epoch(epoch: &str, current: &str) -> bool {
    matches!((epoch_started_ms(epoch), epoch_started_ms(current)), (Some(a), Some(b)) if a < b)
}

pub fn build_id() -> &'static str {
    option_env!("HERDR_BUILD_COMMIT").unwrap_or(concat!("local-", env!("CARGO_PKG_VERSION")))
}

/// A session id the host may pass to `claude --resume`: a uuid-like token.
pub fn valid_session_id(id: &str) -> bool {
    id.len() <= 128
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Op {
    /// From a client's `deck.agent.*` method and params.
    pub fn from_request(method: &str, params: &Value) -> Result<Op, String> {
        let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_string);
        match method {
            "send" => {
                let mut images = Vec::new();
                if let Some(list) = params.get("images").and_then(Value::as_array) {
                    for image in list {
                        let (Some(media_type), Some(data)) = (
                            image.get("media_type").and_then(Value::as_str),
                            image.get("data").and_then(Value::as_str),
                        ) else {
                            return Err("an image needs media_type and data".into());
                        };
                        images.push(proto::Image {
                            media_type: media_type.into(),
                            data: data.into(),
                        });
                    }
                }
                let text = text("text").unwrap_or_default();
                proto::user_message(&text, &images, None)?;
                let id = params.get("uuid").and_then(Value::as_str);
                let id = id.filter(|id| is_uuid(id)).map(str::to_string);
                Ok(Op::Send { text, images, id })
            }
            "respond" => {
                let request_id = text("request_id").ok_or("request_id is required")?;
                let response = params
                    .get("response")
                    .cloned()
                    .ok_or("response is required")?;
                proto::permission_response(&request_id, &response)?;
                Ok(Op::Respond {
                    request_id,
                    response,
                })
            }
            "interrupt" => Ok(Op::Interrupt),
            "set" => {
                let model = match params.get("model") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(Value::String(m)) => Some(Some(m.clone())),
                    Some(_) => return Err("model must be a string or null".into()),
                };
                let permission_mode = text("permission_mode");
                if let Some(mode) = &permission_mode {
                    proto::set_permission_mode("check", mode)?;
                }
                if model.is_none() && permission_mode.is_none() {
                    return Err("nothing to set (model, permission_mode)".into());
                }
                Ok(Op::Set {
                    model,
                    permission_mode,
                })
            }
            "resume" => {
                let session_id = text("session_id").ok_or("session_id is required")?;
                if !valid_session_id(&session_id) {
                    return Err(format!("not a session id: {session_id}"));
                }
                Ok(Op::Resume { session_id })
            }
            "rewind" => {
                let at = text("at").filter(|a| !a.is_empty());
                if let Some(at) = at.as_deref().filter(|a| !valid_session_id(a)) {
                    return Err(format!("not a message id: {at}"));
                }
                let Op::Send { text, images, id } = Op::from_request("send", params)? else {
                    unreachable!("send parses as Send")
                };
                Ok(Op::Rewind {
                    at,
                    text,
                    images,
                    id,
                })
            }
            "attempt" => Ok(Op::Attempt {
                task: text("task").ok_or("task is required")?,
                n: params["n"].as_u64().ok_or("n is required")? as u32,
                end: params["end"] == true,
            }),
            "login_changes" => Ok(Op::LoginChanges {
                account: text("account").ok_or("account is required")?,
            }),
            "restart" => Ok(Op::Restart),
            "upgrade" => Ok(Op::Upgrade),
            "leave" => Ok(Op::Leave {
                go_on: params.get("go_on") == Some(&Value::Bool(true)),
                claude_ms: params
                    .get("claude_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(1_000),
            }),
            "note" => Ok(Op::Note {
                text: text("text")
                    .filter(|t| !t.trim().is_empty())
                    .ok_or("text is required")?,
            }),
            other => Err(format!("unknown agent operation {other}")),
        }
    }

    pub fn to_line(&self) -> String {
        match self {
            Op::Send { text, images, id } => {
                json!({ "op": "send", "uuid": id, "text": text, "images": images.iter().map(|i| json!({"media_type": i.media_type, "data": i.data})).collect::<Vec<_>>() })
            }
            Op::Respond { request_id, response } => {
                json!({ "op": "respond", "request_id": request_id, "response": response })
            }
            Op::Interrupt => json!({ "op": "interrupt" }),
            Op::Set { model, permission_mode } => {
                let mut v = json!({ "op": "set" });
                if let Some(model) = model {
                    v["model"] = json!(model);
                }
                if let Some(mode) = permission_mode {
                    v["permission_mode"] = json!(mode);
                }
                v
            }
            Op::Resume { session_id } => json!({ "op": "resume", "session_id": session_id }),
            Op::Rewind { at, text, images, id } => {
                json!({ "op": "rewind", "uuid": id, "at": at, "text": text, "images": images.iter().map(|i| json!({"media_type": i.media_type, "data": i.data})).collect::<Vec<_>>() })
            }
            Op::Attempt { task, n, end } => {
                json!({ "op": "attempt", "task": task, "n": n, "end": end })
            }
            Op::LoginChanges { account } => json!({ "op": "login_changes", "account": account }),
            Op::Restart => json!({ "op": "restart" }),
            Op::Upgrade => json!({ "op": "upgrade" }),
            Op::Leave { go_on, claude_ms } => {
                json!({ "op": "leave", "go_on": go_on, "claude_ms": claude_ms })
            }
            Op::Note { text } => json!({ "op": "note", "text": text }),
        }
        .to_string()
    }

    pub fn from_line(line: &str) -> Result<Op, String> {
        let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let op = v.get("op").and_then(Value::as_str).ok_or("op is missing")?;
        Op::from_request(op, &v)
    }

    /// For [`Op::Set`]: the control request ids [`Op::stdin_lines`] uses
    /// with `n`, each with the [`proto::settings`] note to emit once
    /// `claude` confirms it.
    pub fn settings_requests(&self, n: u64) -> Vec<(String, Value)> {
        let Op::Set {
            model,
            permission_mode,
        } = self
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(model) = model {
            out.push((
                format!("deck-model-{n}"),
                proto::settings(Some(model.as_deref()), None),
            ));
        }
        if let Some(mode) = permission_mode {
            out.push((format!("deck-mode-{n}"), proto::settings(None, Some(mode))));
        }
        out
    }

    /// The lines this operation writes to `claude`'s stdin; `n` makes the
    /// control request ids unique.
    pub fn stdin_lines(&self, n: u64) -> Result<Vec<String>, String> {
        Ok(match self {
            Op::Send { text, images, id } => {
                vec![proto::user_message(text, images, id.as_deref())?]
            }
            Op::Respond {
                request_id,
                response,
            } => {
                vec![proto::permission_response(request_id, response)?]
            }
            Op::Interrupt => vec![proto::interrupt(&format!("deck-interrupt-{n}"))],
            Op::Set {
                model,
                permission_mode,
            } => {
                let mut lines = Vec::new();
                if let Some(model) = model {
                    lines.push(proto::set_model(
                        &format!("deck-model-{n}"),
                        model.as_deref(),
                    ));
                }
                if let Some(mode) = permission_mode {
                    lines.push(proto::set_permission_mode(&format!("deck-mode-{n}"), mode)?);
                }
                lines
            }
            // The host handles these itself; nothing goes to `claude`.
            Op::Resume { .. }
            | Op::Rewind { .. }
            | Op::Attempt { .. }
            | Op::LoginChanges { .. }
            | Op::Restart
            | Op::Upgrade
            | Op::Leave { .. }
            | Op::Note { .. } => Vec::new(),
        })
    }
}

/// What the pane shows as its agent status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Idle,
    Working,
    Blocked,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Blocked => "blocked",
        }
    }
}

fn msg_type(msg: &Value) -> &str {
    msg.get("type").and_then(Value::as_str).unwrap_or("")
}

fn subtype(msg: &Value) -> &str {
    msg.get("subtype").and_then(Value::as_str).unwrap_or("")
}

/// A successful `control_response` from `claude`: the request id it answers.
pub fn control_success_id(msg: &Value) -> Option<&str> {
    if msg_type(msg) != "control_response" {
        return None;
    }
    let response = msg.get("response")?;
    (response.get("subtype").and_then(Value::as_str) == Some("success"))
        .then(|| response.get("request_id").and_then(Value::as_str))
        .flatten()
}

/// A control request `claude` refused: its request id and why.
pub fn control_error(msg: &Value) -> Option<(&str, &str)> {
    if msg_type(msg) != "control_response" {
        return None;
    }
    let response = msg.get("response")?;
    if response.get("subtype").and_then(Value::as_str) != Some("error") {
        return None;
    }
    let id = response.get("request_id").and_then(Value::as_str)?;
    let why = response
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("refused");
    Some((id, why))
}

/// A `can_use_tool` request from `claude`: its request id.
pub fn permission_request_id(msg: &Value) -> Option<&str> {
    if msg_type(msg) != "control_request" {
        return None;
    }
    let request = msg.get("request")?;
    (request.get("subtype").and_then(Value::as_str) == Some("can_use_tool"))
        .then(|| msg.get("request_id").and_then(Value::as_str))
        .flatten()
}

/// A request that is no longer open: answered (`deck_resolved`) or
/// withdrawn by `claude` (`control_cancel_request`, e.g. after an interrupt).
pub fn closed_request_id(msg: &Value) -> Option<&str> {
    match msg_type(msg) {
        "deck_resolved" | "control_cancel_request" => msg.get("request_id").and_then(Value::as_str),
        _ => None,
    }
}

/// A user turn echoed back (`--replay-user-messages`), not a tool result.
pub fn is_user_turn(msg: &Value) -> bool {
    if msg_type(msg) != "user" {
        return false;
    }
    match msg.pointer("/message/content") {
        Some(Value::String(text)) => !is_local_command_output(text),
        Some(Value::Array(blocks)) => {
            !blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                && !blocks.iter().any(|b| {
                    b.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(is_local_command_output)
                })
        }
        _ => false,
    }
}

/// What a slash command such as `/model` printed, echoed back as a user
/// message (`--replay-user-messages`): no turn follows it.
fn is_local_command_output(text: &str) -> bool {
    text.trim_start().starts_with("<local-command-")
}

/// The messages a host lists under `key`: `dropped` ([`proto::dropped`]) or
/// `unsure` ([`proto::unsure`]).
pub fn message_ids(msg: &Value, key: &str) -> Vec<String> {
    let ids = msg.get(key).and_then(Value::as_array);
    ids.filter(|_| msg_type(msg) == "deck_host")
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect()
}

/// The helper (a built-in subagent or workflow of `claude`) that this event
/// says is at work. Not a background shell or a teammate: a dev server or an
/// idle teammate never ends, so nothing can wait for it.
pub fn helper_started(msg: &Value) -> Option<&str> {
    if (msg_type(msg), subtype(msg)) != ("system", "task_started") {
        return None;
    }
    let text = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("");
    let kind = text("task_type");
    let helper =
        kind.contains("agent") || kind.contains("workflow") || !text("subagent_type").is_empty();
    (helper && !kind.contains("teammate"))
        .then(|| text("task_id"))
        .filter(|id| !id.is_empty())
}

/// The tools this message calls (`true`) and those it brings the result of.
fn tool_steps(msg: &Value) -> impl Iterator<Item = (&str, bool)> {
    let (block, key) = match msg_type(msg) {
        "assistant" => ("tool_use", "id"),
        "user" => ("tool_result", "tool_use_id"),
        _ => ("", ""),
    };
    let blocks = msg.pointer("/message/content").and_then(Value::as_array);
    blocks
        .filter(|_| !block.is_empty())
        .into_iter()
        .flatten()
        .filter(move |b| msg_type(b) == block)
        .filter_map(move |b| Some((b.get(key)?.as_str()?, block == "tool_use")))
}

/// The background task that this event says has ended.
pub fn task_ended(msg: &Value) -> Option<&str> {
    if msg_type(msg) != "system" {
        return None;
    }
    let ended = match subtype(msg) {
        "task_notification" => true,
        "task_updated" => msg
            .pointer("/patch/status")
            .and_then(Value::as_str)
            .is_some_and(|s| !matches!(s, "running" | "pending" | "paused")),
        _ => false,
    };
    ended.then(|| msg.get("task_id").and_then(Value::as_str))?
}

pub fn host_exited(msg: &Value) -> bool {
    msg_type(msg) == "deck_host" && msg.get("state").and_then(Value::as_str) == Some("exited")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// Follows the event stream and says what the pane's status is.
#[derive(Debug, Default, Clone)]
pub struct Tracker {
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    /// Context, turn length, plan use and limit, from the same events.
    pub meter: Meter,
    /// The newest reply of the conversation; unknown until a turn ended here,
    /// or the host or the transcript said it.
    pub last_reply: Option<Reply>,
    /// The `uuid` of the `result` of a turn that failed, until the next turn.
    pub failed_turn: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
    /// The event (its `seq`) that said `claude` has no usable login.
    pub login_refused: Option<u64>,
    /// What the `claude` process does (`running`, `exited`), and its exit.
    host: (&'static str, Option<String>),
    commands: Option<Arc<state::Directory>>,
    models: Option<Arc<state::Directory>>,
    /// `commands` are only the names that `init` lists.
    names_only: bool,
    replies: state::Replies,
    busy: bool,
    open: Vec<Arc<Ask>>,
    /// Built-in subagents at work.
    helpers: BTreeSet<String>,
    /// A helper ended after the running turn had begun: a turn about it may
    /// still follow.
    helper_ended: bool,
    /// Tools that were called and have not given anything back, of the main
    /// conversation and of helpers.
    tools: BTreeSet<String>,
    /// `claude` began a turn that has not ended.
    begun: bool,
    /// The uuid of the message it said last.
    echoed: Option<String>,
}

impl Tracker {
    /// How many built-in subagents are at work.
    pub fn helpers(&self) -> usize {
        self.helpers.len()
    }

    /// How many tools are at work.
    pub fn tools(&self) -> usize {
        self.tools.len()
    }

    /// A turn runs, and nothing is known that it would be waiting for: no
    /// open request, no tool, no helper. Silence then has no reason.
    pub fn owes_a_word(&self) -> bool {
        self.status() == Status::Working && self.tools.is_empty() && self.helpers.is_empty()
    }

    /// Whether one more turn can follow by itself right after the last one.
    pub fn turn_may_follow(&self) -> bool {
        self.helper_ended
    }

    /// A turn has begun, although nothing may be written in it yet.
    pub fn turn_begun(&self) -> bool {
        self.begun
    }

    /// Whether `msg` is of another conversation than the one so far.
    pub fn leaves(&self, msg: &Value) -> bool {
        let now = msg.get("session_id").and_then(Value::as_str);
        let known = self.session_id.as_deref();
        now.is_some_and(|now| !now.is_empty() && known.is_some_and(|s| s != now))
    }

    pub fn status(&self) -> Status {
        if !self.open.is_empty() {
            Status::Blocked
        } else if self.busy {
            Status::Working
        } else {
            Status::Idle
        }
    }

    pub fn open_requests(&self) -> Vec<&str> {
        self.open.iter().map(|a| a.id.as_str()).collect()
    }

    /// The tools it waits for an answer about.
    pub fn open_tools(&self) -> Vec<&str> {
        self.open.iter().map(|a| a.tool()).collect()
    }

    /// The agent's record as far as its events say it. A request that is in
    /// `answered` is closed for every client, although the host has yet to
    /// say so.
    pub fn state(&self, answered: &HashSet<String>) -> AgentState {
        let asks: Vec<Arc<Ask>> = self
            .open
            .iter()
            .filter(|a| !answered.contains(&a.id))
            .cloned()
            .collect();
        AgentState {
            session: self.session_id.clone(),
            connected: true,
            status: match self.status() {
                Status::Blocked if asks.is_empty() => Status::Working,
                status => status,
            },
            model: self.model.clone(),
            mode: self.permission_mode.clone(),
            host: self.host.clone(),
            auth: None,
            main: false,
            started_by: None,
            started_by_bot: None,
            failed: self.meter.turn_failed,
            asks,
            error: self.error.clone(),
            commands: self.commands.clone(),
            models: self.models.clone(),
            last_reply: self.last_reply.clone(),
            failed_turn: self.failed_turn.clone(),
        }
    }

    /// Feeds one event; returns the status when it changed.
    pub fn observe(&mut self, msg: &Value) -> Option<Status> {
        self.observe_at(0, msg, Facts::of(msg))
    }

    /// The same for event `seq`, with what was read out of it before.
    pub fn observe_at(&mut self, seq: u64, msg: &Value, facts: Facts) -> Option<Status> {
        let before = self.status();
        let was_busy = self.busy;
        if self.leaves(msg) {
            // What is known of the last one's turns says nothing about it.
            self.last_reply = None;
            self.failed_turn = None;
            self.error = None;
            self.replies = state::Replies::default();
            self.meter.turn_started();
            self.meter.api_failed = false;
            self.tools.clear();
        }
        if let Some(id) = msg
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.session_id = Some(id.to_string());
        }
        match (msg_type(msg), subtype(msg)) {
            ("system", "init") => {
                self.begun = true;
                self.helper_ended = false;
                if let Some(model) = msg.get("model").and_then(Value::as_str) {
                    self.model = Some(model.into());
                }
                if let Some(mode) = msg.get("permissionMode").and_then(Value::as_str) {
                    self.permission_mode = Some(mode.into());
                }
            }
            ("deck_settings", _) => {
                if let Some(model) = msg.get("model") {
                    self.model = model.as_str().map(str::to_string);
                }
                if let Some(mode) = msg.get("permission_mode").and_then(Value::as_str) {
                    self.permission_mode = Some(mode.into());
                }
            }
            ("result", _) => {
                self.busy = false;
                self.begun = false;
                self.open.clear();
                self.tools.clear();
                let own = self.replies.take();
                let said = msg.get("deck_reply").and_then(Reply::from_json);
                self.last_reply = said.or(own).or(self.last_reply.take());
                self.error = turn_error(msg);
                self.failed_turn = self.error.as_ref().and_then(|_| {
                    let id = msg.get("uuid").and_then(Value::as_str)?;
                    Some(id.to_string())
                });
            }
            ("deck_host", _) => {
                match msg.get("state").and_then(Value::as_str) {
                    Some("running") => self.host = ("running", None),
                    Some("exited") => {
                        let detail = msg.get("detail").and_then(Value::as_str);
                        self.host = ("exited", detail.map(str::to_string));
                        self.last_reply = self.replies.take().or(self.last_reply.take());
                    }
                    _ => {}
                }
                // The process went away: nothing is running or waiting any more.
                if host_exited(msg) {
                    self.busy = false;
                    self.open.clear();
                    self.helpers.clear();
                    self.tools.clear();
                    self.helper_ended = false;
                    self.begun = false;
                }
            }
            ("stream_event", _) | ("assistant", _) => self.busy = true,
            // A message it had taken before was sent again: it is echoed, and
            // no turn follows. (One that runs has begun with `init`; and the
            // end of one message says nothing of a later one.)
            ("command_lifecycle", _)
                if !self.begun && msg.get("state").and_then(Value::as_str) == Some("completed") =>
            {
                let id = msg.get("command_uuid").and_then(Value::as_str);
                if self.echoed.is_none() || self.echoed.as_deref() == id {
                    self.busy = false;
                }
            }
            _ => {}
        }
        if is_user_turn(msg) {
            self.busy = true;
            self.echoed = msg.get("uuid").and_then(Value::as_str).map(str::to_string);
            self.meter.turn_started();
        }
        self.meter.observe(msg);
        self.replies.observe(msg, now_ms());
        if self.busy && !was_busy {
            self.failed_turn = None;
            self.error = None;
        }
        match state::login_refused(msg) {
            Some(true) => self.login_refused = Some(seq),
            Some(false) => self.login_refused = None,
            None => {}
        }
        // `init` comes with every turn, and has only the names.
        if facts.commands.is_some()
            && (!facts.names_only || self.names_only || self.commands.is_none())
        {
            self.commands = facts.commands;
            self.names_only = facts.names_only;
        }
        self.models = facts.models.or(self.models.take());
        for (id, begins) in tool_steps(msg) {
            if begins {
                self.tools.insert(id.to_string());
            } else {
                self.tools.remove(id);
            }
        }
        if let Some(id) = helper_started(msg) {
            self.helpers.insert(id.to_string());
        }
        if task_ended(msg).is_some_and(|id| self.helpers.remove(id)) {
            self.helper_ended = true;
        }
        if let Some(ask) = facts.ask {
            if !self.open.iter().any(|o| o.id == ask.id) {
                self.open.push(ask);
            }
        }
        if let Some(id) = closed_request_id(msg) {
            self.open.retain(|o| o.id != id);
        }
        let after = self.status();
        (after != before).then_some(after)
    }
}

/// One numbered event, kept as its JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub seq: u64,
    pub msg: Arc<str>,
}

/// Why an entry is kept past the end of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pin {
    /// Dropped at the next turn end (or when the buffer is full).
    None,
    /// The latest of its kind is kept for good (`system/init`, the
    /// `initialize` response, the last turn's `result`): a new client, or a
    /// server that restarted, needs it to know the session.
    Meta(&'static str),
    /// An open permission request, kept until it is closed.
    Request,
    /// The start of a helper, kept until it ends: a server that restarts
    /// must know that the work is not done.
    Helper,
}

/// What a (re)subscribing client is sent: the current turn, the session's
/// meta events and every open permission request, in seq order.
///
/// A turn's full history is in the transcript, so at each `result` the
/// buffer drops what came before it; this keeps a long session small.
#[derive(Debug, Default)]
pub struct Backlog {
    entries: VecDeque<(Entry, Pin)>,
    bytes: usize,
    open: BTreeMap<String, u64>,
    helpers: BTreeMap<String, u64>,
    /// The newest event that is not kept any more.
    dropped: u64,
}

/// Oldest unpinned events go first beyond this size.
pub const BACKLOG_MAX_BYTES: usize = 8 * 1024 * 1024;

impl Backlog {
    pub fn push(&mut self, seq: u64, msg: &Value) {
        self.push_text(seq, msg, msg.to_string().into());
    }

    /// The same with `msg`'s text made before.
    pub fn push_text(&mut self, seq: u64, msg: &Value, text: Arc<str>) {
        let pin = if permission_request_id(msg).is_some() {
            Pin::Request
        } else if helper_started(msg).is_some() {
            Pin::Helper
        } else {
            match (msg_type(msg), subtype(msg)) {
                ("system", "init") => Pin::Meta("init"),
                ("control_response", _)
                    if msg.pointer("/response/request_id").and_then(Value::as_str)
                        == Some(INIT_REQUEST_ID) =>
                {
                    Pin::Meta("initialize")
                }
                // Each lists all the commands there are.
                ("system", "commands_changed") => Pin::Meta("commands"),
                ("result", _) => Pin::Meta("result"),
                ("deck_settings", _) if msg.get("model").is_some() => Pin::Meta("model"),
                ("deck_settings", _) => Pin::Meta("mode"),
                _ if state::login_refused(msg) == Some(true) => Pin::Meta("login"),
                ("deck_host", _) if msg.get("state").and_then(Value::as_str) == Some("running") => {
                    Pin::Meta("running")
                }
                _ => Pin::None,
            }
        };
        if let Pin::Meta(kind) = pin {
            self.remove_where(|p, _| *p == Pin::Meta(kind));
        }
        if state::login_refused(msg) == Some(false) {
            self.remove_where(|p, _| *p == Pin::Meta("login"));
        }
        if let Some(id) = closed_request_id(msg) {
            if let Some(req_seq) = self.open.remove(id) {
                self.remove_where(|_, e| e.seq == req_seq);
            }
        }
        if let Some(seq) = task_ended(msg).and_then(|id| self.helpers.remove(id)) {
            self.remove_where(|p, e| *p == Pin::Helper && e.seq == seq);
        }
        if host_exited(msg) {
            self.helpers.clear();
            self.remove_where(|p, _| *p == Pin::Helper);
        }
        if let Some(id) = helper_started(msg) {
            if let Some(old) = self.helpers.insert(id.to_string(), seq) {
                self.remove_where(|p, e| *p == Pin::Helper && e.seq == old);
            }
        }
        if msg_type(msg) == "result" {
            self.remove_where(|p, _| *p == Pin::None);
        }
        if let Some(id) = permission_request_id(msg) {
            self.open.insert(id.to_string(), seq);
        }
        self.bytes += text.len();
        self.entries.push_back((Entry { seq, msg: text }, pin));
        while self.bytes > BACKLOG_MAX_BYTES {
            let Some(pos) = self.entries.iter().position(|(_, p)| *p == Pin::None) else {
                break;
            };
            if let Some((e, _)) = self.entries.remove(pos) {
                self.bytes -= e.msg.len();
                self.dropped = self.dropped.max(e.seq);
            }
        }
    }

    fn remove_where(&mut self, mut drop: impl FnMut(&Pin, &Entry) -> bool) {
        let (mut bytes, mut dropped) = (self.bytes, self.dropped);
        self.entries.retain(|(e, p)| {
            let gone = drop(p, e);
            if gone {
                bytes -= e.msg.len();
                dropped = dropped.max(e.seq);
            }
            !gone
        });
        self.bytes = bytes;
        self.dropped = dropped;
    }

    /// Entries after `after` (all of them for `None`).
    pub fn since(&self, after: Option<u64>) -> Vec<Entry> {
        self.entries
            .iter()
            .filter(|(e, _)| after.is_none_or(|a| e.seq > a))
            .map(|(e, _)| e.clone())
            .collect()
    }

    /// Whether every event after `seq` is still here.
    pub fn has_all_after(&self, seq: u64) -> bool {
        seq >= self.dropped
    }

    /// The newest turn's `result`.
    pub fn last_result(&self) -> Option<(u64, Value)> {
        let pin = Pin::Meta("result");
        let (entry, _) = self.entries.iter().rev().find(|(_, p)| *p == pin)?;
        Some((entry.seq, serde_json::from_str(&entry.msg).ok()?))
    }

    pub fn is_open(&self, request_id: &str) -> bool {
        self.open.contains_key(request_id)
    }

    /// An open request, whole.
    pub fn request(&self, request_id: &str) -> Option<Arc<str>> {
        let seq = self.open.get(request_id)?;
        let (entry, _) = self.entries.iter().find(|(e, _)| e.seq == *seq)?;
        Some(entry.msg.clone())
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.entries.back().map(|(e, _)| e.seq)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The host says with each `result` which reply of the conversation is the
/// newest (`own` has seen the result already): a server that starts later
/// cannot know it from what the host keeps.
pub fn stamp_reply(result: &mut Value, own: &Tracker) {
    if msg_type(result) == "result" {
        if let Some(reply) = &own.last_reply {
            result["deck_reply"] = reply.to_json();
        }
    }
}

/// A line the host sends the server for each event: `{"seq":N,"msg":{..}}`.
pub fn event_line(seq: u64, msg: &Value) -> String {
    json!({ "seq": seq, "msg": msg }).to_string()
}

/// Parses an [`event_line`].
pub fn parse_event_line(line: &str) -> Option<(u64, Value)> {
    let mut v: Value = serde_json::from_str(line).ok()?;
    let seq = v.get("seq")?.as_u64()?;
    let msg = v.get_mut("msg")?.take();
    msg.is_object().then_some((seq, msg))
}

/// A random-enough version-4 UUID from a seed the caller mixes (time, pid,
/// a counter); `claude --session-id` only needs it to be unique.
pub fn uuid_from_seed(seed: [u8; 16]) -> String {
    let mut b = seed;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// The uuid of a message that is known by `seed`.
pub fn message_id(seed: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(seed.as_bytes());
    uuid_from_seed(std::array::from_fn(|i| digest[i]))
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests;
