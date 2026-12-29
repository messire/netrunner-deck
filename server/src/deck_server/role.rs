//! `deck-server role ...`, in an agent's shell: the roles of the catalogue
//! (ADR 0018), with the same operations Deck has. Prints JSON: agents read it.

use std::io::Read;

use deck_catalog::words;
use serde_json::{json, Value};

pub(super) fn read_text(path: &str) -> Result<String, String> {
    if path != "-" {
        return std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    }
    let mut text = String::new();
    let read = std::io::stdin().read_to_string(&mut text);
    read.map(|_| text).map_err(|e| format!("stdin: {e}"))
}

/// Asks this pane's server, in the caller's name.
pub(super) fn send(method: &str, mut params: Value) -> Result<Value, String> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    // Without a pane it is an agent all the same: the user has Deck.
    let pane = env(crate::integration::HERDR_PANE_ID_ENV_VAR);
    params["pane"] = json!(pane.unwrap_or_default());
    if let Some(mark) = env(deck_constructs::run::MARK_ENV) {
        params["mark"] = json!(mark);
    }
    let line = json!({ "id": "deck-role", "method": method, "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or_else(|| {
        let at = crate::api::socket_path();
        format!("this server is not reachable at {}", at.display())
    })?;
    let mut reply: Value = serde_json::from_str(&reply).map_err(|e| format!("bad reply: {e}"))?;
    let error = &reply["error"];
    if error.is_null() {
        return Ok(reply["result"].take());
    }
    let code = error["code"].as_str().unwrap_or("refused");
    if matches!(code, "unknown_method" | "invalid_request") {
        return Err("this is switched off on this server, or it needs an update".into());
    }
    let why = error["message"].as_str().unwrap_or("");
    Err(format!("{code}: {why}"))
}

/// Returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
        println!("{}", words::ROLE);
        return 0;
    }
    let reply = words::role(args, &read_text)
        .and_then(|(method, params)| send(&format!("deck.role.{method}"), params));
    match reply {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
