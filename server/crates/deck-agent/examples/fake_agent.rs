//! The program of the provider `demo` (`deck_agent::provider::demo`), for
//! tests: no network, no account. What it does is in the message:
//!
//! * `tool CMD`: asks for `Bash` with CMD, and says how that was answered;
//! * `hang`: works until it is interrupted; `die`: ends in the turn;
//! * `limit`, `auth`, `failed`: the turn ends so;
//! * `linger`: leaves a child behind that outlives it by 60 s;
//! * anything else: says it back, with the model it was told to use.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

fn say(v: Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|()| out.flush());
}

fn main() {
    if std::env::args().any(|a| a == "--linger") {
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    let (mut model, mut hangs) = (String::new(), false);
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&line).unwrap_or_default();
        if v["hello"].is_string() {
            model = v["model"].as_str().unwrap_or_default().into();
            say(json!({ "hello": v["hello"] }));
        } else if let Some(new) = v["model"].as_str() {
            model = new.into();
        } else if v["stop"] == true {
            if std::mem::take(&mut hangs) {
                say(json!({ "end": "interrupted" }));
            }
        } else if v["answer"].is_string() {
            let done = if v["allow"] == true { "ran" } else { "refused" };
            say(json!({ "text": format!("it {done}") }));
            say(json!({ "end": "completed" }));
        } else if let Some(id) = v["say"].as_str() {
            say(json!({ "taken": id }));
            let content = &v["row"]["message"]["content"];
            let text = content.as_str().unwrap_or("(no text)");
            match text.split_once(' ').unwrap_or((text, "")) {
                ("tool", command) => {
                    let input = json!({ "command": command });
                    say(json!({ "call": format!("call-{id}"), "tool": "Bash", "input": input }));
                }
                ("hang", _) => hangs = true,
                ("die", _) => std::process::exit(1),
                ("limit" | "auth" | "failed", _) => say(json!({ "end": text })),
                ("linger", _) => {
                    let me = std::env::current_exe().expect("a program has a path");
                    let child = std::process::Command::new(me).arg("--linger").spawn();
                    let id = child.map(|c| c.id()).unwrap_or_default();
                    say(json!({ "text": format!("left {id}") }));
                    say(json!({ "end": "completed" }));
                }
                _ => {
                    say(json!({ "text": format!("{model}: {text}") }));
                    say(json!({ "end": "completed" }));
                }
            }
        }
    }
}
