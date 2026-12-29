//! The parts of ADR 0018, each a module with its own methods. What is not built
//! or not switched on answers `unknown_method`, as an older server does, and
//! Deck leaves it out.

use serde_json::{json, Value};

/// A refusal: its code and the words for a person.
pub(crate) type Refused = (&'static str, String);
type Answer = fn(&str, &Value) -> Result<Value, Refused>;

const PARTS: [(&str, Answer); 6] = [
    ("deck.providers.", super::providers::answer),
    ("deck.policy.", super::policy::answer),
    ("deck.task.", super::task::answer),
    ("deck.role.", super::role::answer),
    ("deck.learn.", super::learn::answer),
    ("deck.harness.", super::harness::answer),
];

/// `deck.harness.*` is older than this: only these are answered here.
const HARNESS: [&str; 3] = ["find", "get", "use"];

pub(crate) fn unknown(prefix: &str, method: &str) -> Refused {
    ("unknown_method", format!("unknown method {prefix}{method}"))
}

/// The reply line for a request of one of the parts; `None` for any other.
pub(crate) fn handle(line: &str) -> Option<String> {
    // Most lines are none, and some are megabytes.
    PARTS.iter().find(|(prefix, _)| line.contains(prefix))?;
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?;
    let (prefix, answer) = PARTS.iter().find(|(p, _)| method.starts_with(p))?;
    let name = &method[prefix.len()..];
    if *prefix == "deck.harness." && !HARNESS.contains(&name) {
        return None;
    }
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(json!({}));
    let reply = match answer(name, &params) {
        Ok(r) => json!({ "id": id, "result": r }),
        Err((code, message)) => json!({ "id": id, "error": { "code": code, "message": message } }),
    };
    Some(reply.to_string())
}
