//! A deterministic stand-in for the stock agent's headless mode, for tests.
//! It speaks the stream-json control protocol on stdin/stdout like
//! `claude -p --input-format stream-json --output-format stream-json`, and
//! answers `auth status` with JSON. It never touches the network.
//!
//! Behaviour comes from the JSON scenario at `$FAKE_AGENT_SCENARIO`:
//!
//! ```json
//! { "auth_status": {..}, "auth_exit": 0, "version": "2.1.336",
//!   "account": {..} | null, "api_key_source": "none",
//!   "turns": [[step, ..], ..] }
//! ```
//!
//! One list of steps per user message, in order across restarts (the count
//! is kept in the log). Steps: any event object (sent as is), or
//! `{"$text": ".."}`, `{"$tool": "Bash"}`, `{"$ask": "Bash", "$input": {..}}`
//! (a permission request, waits for its answer), `{"$wait_interrupt": true}`,
//! `{"$sleep_ms": n}`, `{"$exit": code}`, `{"$result": {..}}`,
//! `{"$write": {"path": .., "text": ..}}` (a file in the working folder),
//! `{"$verdict": "approve"|"reject", "$reasons": [..]}` (a judge's JSON
//! naming the revision found in its goal),
//! `{"$mcp": {"tool": "deck_check", "arguments": {..}}}` (starts the `netrunner_deck`
//! server from `--mcp-config` like the real agent does, lists its tools and
//! calls one if `--allowedTools` names it; logs `MCP LIST ..` and
//! `MCP CALL ..` and says the result as text). A turn with
//! no result ends with a successful one. Everything read from stdin is
//! appended to `$FAKE_AGENT_LOG` as `IN <line>`, the arguments as
//! `ARGS <args>`.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

fn log(line: &str) {
    if let Ok(path) = std::env::var("FAKE_AGENT_LOG") {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn logged_user_messages() -> usize {
    std::env::var("FAKE_AGENT_LOG")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.lines().filter(|l| l.starts_with("USER ")).count())
        .unwrap_or(0)
}

fn out(v: &Value) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{v}");
    let _ = stdout.flush();
}

fn main() {
    let scenario: Value = std::env::var("FAKE_AGENT_SCENARIO")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("auth") {
        println!(
            "{}",
            scenario.get("auth_status").cloned().unwrap_or(json!({}))
        );
        std::process::exit(
            scenario
                .get("auth_exit")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
        );
    }
    log(&format!("ARGS {}", args.join(" ")));
    let session_id = args
        .windows(2)
        .find(|w| w[0] == "--session-id" || w[0] == "--resume")
        .map(|w| w[1].clone())
        .unwrap_or_else(|| "fake-session".into());
    let version = scenario
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("2.1.336")
        .to_string();

    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    let mut init_sent = false;
    let mut turn;
    while let Some(Ok(line)) = lines.next() {
        log(&format!("IN {line}"));
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match msg.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                let id = msg.get("request_id").cloned().unwrap_or(Value::Null);
                let subtype = msg.pointer("/request/subtype").and_then(Value::as_str);
                let mut response = json!({});
                if subtype == Some("initialize") {
                    response = json!({
                        "claude_code_version": version,
                        "capabilities": ["interrupt_receipt_v1"],
                        "commands": [],
                        "models": [],
                    });
                    if let Some(acc) = scenario.get("account").filter(|a| !a.is_null()) {
                        response["account"] = acc.clone();
                    }
                }
                out(
                    &json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":response}}),
                );
            }
            Some("user") => {
                // Counted across every fake agent sharing the log: several
                // sessions take the scenario's turns in the order they come.
                turn = logged_user_messages();
                log(&format!("USER {turn}"));
                if !init_sent {
                    init_sent = true;
                    out(&json!({
                        "type":"system","subtype":"init","session_id":session_id,
                        "apiKeySource": scenario.get("api_key_source").cloned().unwrap_or(json!("none")),
                        "claude_code_version": version, "model":"fake-model", "permissionMode":"default",
                        "tools":["Bash"],
                    }));
                }
                let mut echo = msg.clone();
                echo["session_id"] = json!(session_id);
                out(&echo);
                let steps = scenario
                    .pointer(&format!("/turns/{turn}"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_else(|| vec![json!({"$text": "ok"})]);
                let prompt = user_text(&msg);
                run_turn(&steps, &session_id, &args, &prompt, &mut lines);
            }
            _ => {}
        }
    }
}

fn run_turn(
    steps: &[Value],
    session_id: &str,
    args: &[String],
    prompt: &str,
    lines: &mut impl Iterator<Item = std::io::Result<String>>,
) {
    let mut last_text = String::new();
    let assistant = |content: Value| {
        out(
            &json!({"type":"assistant","session_id":session_id,"message":{"role":"assistant","content":[content]}}),
        );
    };
    let result = |extra: Option<&Value>, text: &str| {
        let mut r = json!({
            "type":"result","subtype":"success","is_error":false,"result":text,
            "session_id":session_id,"num_turns":1,"duration_ms":5,
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},
        });
        if let Some(Value::Object(m)) = extra {
            for (k, v) in m {
                r[k] = v.clone();
            }
        }
        out(&r);
    };
    for step in steps {
        if let Some(t) = step.get("$text").and_then(Value::as_str) {
            last_text = t.to_string();
            assistant(json!({"type":"text","text":t}));
        } else if let Some(name) = step.get("$tool").and_then(Value::as_str) {
            assistant(json!({"type":"tool_use","id":"tu1","name":name,"input":{}}));
        } else if let Some(name) = step.get("$ask").and_then(Value::as_str) {
            let input = step.get("$input").cloned().unwrap_or(json!({}));
            out(
                &json!({"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":name,"input":input}}),
            );
            for line in lines.by_ref() {
                let Ok(line) = line else { return };
                log(&format!("IN {line}"));
                if line.contains("\"control_response\"") && line.contains("perm-1") {
                    break;
                }
            }
        } else if step.get("$wait_interrupt").is_some() {
            for line in lines.by_ref() {
                let Ok(line) = line else { return };
                log(&format!("IN {line}"));
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if msg.pointer("/request/subtype").and_then(Value::as_str) == Some("interrupt") {
                    out(
                        &json!({"type":"control_response","response":{"subtype":"success","request_id":msg["request_id"],"response":{}}}),
                    );
                    // Like the real CLI: the interruption shows as a user
                    // message (echoed with --replay-user-messages).
                    out(
                        &json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"session_id":session_id}),
                    );
                    out(
                        &json!({"type":"result","subtype":"error_during_execution","is_error":true,"session_id":session_id,"errors":["interrupted"]}),
                    );
                    return;
                }
            }
            return;
        } else if let Some(w) = step.get("$write") {
            // A file in the working folder, as an agent's edit would leave it.
            let path = w["path"].as_str().unwrap_or("out.txt");
            let _ = std::fs::write(path, w["text"].as_str().unwrap_or(""));
            log(&format!("WRITE {path}"));
        } else if let Some(v) = step.get("$verdict").and_then(Value::as_str) {
            // A judge naming the revision its goal gives.
            let revision = prompt
                .split("Revision ")
                .nth(1)
                .and_then(|r| r.split_whitespace().next())
                .unwrap_or("none");
            let mut reply =
                json!({ "verdict": v, "revision": revision, "reasons": [], "dismissed": [] });
            if let Some(r) = step.get("$reasons") {
                reply["reasons"] = r.clone();
            }
            last_text = reply.to_string();
            assistant(json!({"type":"text","text":last_text}));
        } else if let Some(call) = step.get("$mcp") {
            let text = mcp_call(args, call);
            last_text = text.clone();
            assistant(json!({"type":"text","text":text}));
        } else if let Some(ms) = step.get("$sleep_ms").and_then(Value::as_u64) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        } else if let Some(code) = step.get("$exit").and_then(Value::as_i64) {
            std::process::exit(code as i32);
        } else if let Some(extra) = step.get("$result") {
            result(Some(extra), &last_text);
            return;
        } else {
            if step.get("type").and_then(Value::as_str) == Some("result") {
                out(step);
                return;
            }
            out(step);
        }
    }
    result(None, &last_text);
}

/// The text of a user message.
fn user_text(msg: &Value) -> String {
    match &msg["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// The value after `flag` in the agent's arguments.
fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

/// Talks to the `deck` MCP server the way the agent does: initialize,
/// tools/list, then tools/call when the tool is allowed.
fn mcp_call(args: &[String], call: &Value) -> String {
    let tool = call.get("tool").and_then(Value::as_str).unwrap_or("");
    let arguments = call.get("arguments").cloned().unwrap_or(json!({}));
    let Some(config) =
        arg_after(args, "--mcp-config").and_then(|c| serde_json::from_str::<Value>(c).ok())
    else {
        log("MCP NONE");
        return "no MCP servers".into();
    };
    let server = &config["mcpServers"]["netrunner_deck"];
    let Some(command) = server["command"].as_str() else {
        log("MCP NONE");
        return "no deck server".into();
    };
    let server_args: Vec<String> = server["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let mut child = match std::process::Command::new(command)
        .args(&server_args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log(&format!("MCP SPAWN-FAILED {e}"));
            return format!("could not start the deck server: {e}");
        }
    };
    let mut stdin = child.stdin.take().expect("piped");
    let mut stdout = std::io::BufReader::new(child.stdout.take().expect("piped")).lines();
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let _ = writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        );
        let _ = stdin.flush();
        for line in stdout.by_ref() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v["id"] == json!(id) {
                    return v;
                }
            }
        }
        json!({"error":{"message":"the server closed"}})
    };
    let init = ask(
        1,
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-agent","version":"0"}}),
    );
    if init.get("result").is_none() {
        log(&format!("MCP INIT-FAILED {init}"));
        return "the deck server did not start".into();
    }
    let list = ask(2, "tools/list", json!({}));
    let names: Vec<String> = list["result"]["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    log(&format!("MCP LIST {}", names.join(",")));
    let allowed_name = format!("mcp__netrunner_deck__{tool}");
    let allowed = args
        .iter()
        .skip_while(|a| *a != "--allowedTools")
        .skip(1)
        .take_while(|a| !a.starts_with("--"))
        .any(|a| a.split([',', ' ']).any(|t| t == allowed_name));
    let text = if !allowed {
        log(&format!("MCP NOT-ALLOWED {tool}"));
        format!("{allowed_name} is not allowed")
    } else {
        let r = ask(
            3,
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        );
        log(&format!("MCP CALL {tool} {}", r["result"]));
        r["result"]["content"][0]["text"]
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| r.to_string())
    };
    let _ = child.kill();
    let _ = child.wait();
    text
}
