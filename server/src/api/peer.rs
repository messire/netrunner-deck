//! Who may do what is the user's alone: approve a bot's rights, answer a held
//! call, undo a migration, switch ICE or lift its lock (ADR 0016). No command
//! and no relay has these methods; here, on Linux, the server also refuses
//! them to a process that an agent started. A seat belt like ICE, not a wall:
//! a detached process with a clean environment is not seen.

use serde_json::{json, Value};

use crate::ipc::LocalStream;

const USERS_OWN: [&str; 10] = [
    "deck.construct.approve",
    "deck.construct.hold.answer",
    "deck.construct.migration.undo",
    "deck.guard.set",
    "deck.guard.unlock",
    "deck.policy.set",
    "deck.providers.set",
    "deck.task.hold.answer",
    "deck.learn.approve",
    "deck.learn.curator.set",
];

/// Methods that anybody may ask for, and what in them is the user's to say: a
/// comparison costs calls of the day, a no takes the advice away (#229).
const USERS_WORD: [(&str, &str); 2] = [
    ("deck.construct.compare", "confirm"),
    ("deck.construct.advise", "declined"),
];

/// The method of `line` when it is one of the user's own.
fn users_own(line: &str) -> Option<(&'static str, Value)> {
    // Most lines are none, and some are megabytes.
    let mut all = USERS_OWN.iter().chain(USERS_WORD.iter().map(|(m, _)| m));
    all.find(|m| line.contains(**m))?;
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?;
    let mut words = USERS_WORD.iter();
    let word = words.find(|(m, word)| *m == method && !request["params"][*word].is_null());
    let own = USERS_OWN.iter().find(|m| **m == method);
    let own = own.or(word.map(|(m, _)| m))?;
    Some((own, request.get("id").cloned().unwrap_or(Value::Null)))
}

#[cfg(target_os = "linux")]
fn agent_at(stream: &LocalStream) -> Option<&'static str> {
    const PANE: &str = crate::integration::HERDR_PANE_ID_ENV_VAR;
    const RUN: &str = deck_constructs::run::MARK_ENV;
    let found = crate::platform::local_stream_peer_bears(stream, &[RUN, PANE])?;
    Some(if found == RUN {
        "a bot's run"
    } else {
        "a session or terminal of Deck"
    })
}

#[cfg(not(target_os = "linux"))]
fn agent_at(_: &LocalStream) -> Option<&'static str> {
    None
}

/// A line about what agents and the user share, in which nobody says who asks.
fn nameless(line: &str) -> Option<Value> {
    use deck_work::api::{nameless, SHARED};
    SHARED.iter().find(|m| line.contains(*m))?;
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?;
    nameless(method, &request["params"]).then(|| request.get("id").cloned().unwrap_or(Value::Null))
}

/// The refusal for a line that is not this client's to send; `None`: go on.
pub(crate) fn refuses(line: &str, stream: &LocalStream) -> Option<String> {
    if let Some(id) = nameless(line) {
        // Without a name it would count as the user.
        let agent = agent_at(stream)?;
        tracing::warn!(agent, "refused: an agent that does not say so");
        let message = format!(
            "this goes from {agent} and does not name its pane: use the commands of deck-server"
        );
        return Some(
            json!({ "id": id, "error": { "code": "users_own", "message": message } }).to_string(),
        );
    }
    let (method, id) = users_own(line)?;
    let agent = agent_at(stream)?;
    tracing::warn!(method, agent, "refused: only the user does that");
    let message = format!(
        "{method} is the user's own to do, in Deck: it does not go from {agent}. Ask the user."
    );
    Some(json!({ "id": id, "error": { "code": "users_own", "message": message } }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_for_it_counts() {
        let own = |line: &str| users_own(line).map(|(m, _)| m);
        assert_eq!(
            own(r#"{"id":1,"method":"deck.guard.set","params":{}}"#),
            Some("deck.guard.set")
        );
        assert_eq!(
            own(r#"{"id":1,"method":"deck.guard.check","params":{"tool_input":"deck.guard.set"}}"#),
            None
        );
        // An agent may read the advice and a plan, and no more of it.
        let ask = |method: &str, params: Value| {
            own(&json!({ "id": 1, "method": method, "params": params }).to_string())
        };
        let (advise, compare) = ("deck.construct.advise", "deck.construct.compare");
        assert_eq!(ask(advise, json!({ "id": "a" })), None);
        assert_eq!(ask(compare, json!({ "id": "a" })), None);
        assert_eq!(
            ask(advise, json!({ "id": "a", "declined": false })),
            Some(advise)
        );
        assert_eq!(
            ask(compare, json!({ "id": "a", "confirm": true })),
            Some(compare)
        );
    }
}
