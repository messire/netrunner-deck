//! Between the host and an adapter that is not Claude's: what a client asks
//! for as an [`Op`], and what becomes of a tool call the program asks about.
//! Claude's own lines need none of this.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::{claude, Ability, Answer, Call, Op};
use crate::guard::READ_ONLY;

/// What the operation needs of the provider; without it nothing is sent.
pub fn needs(op: &crate::Op) -> Option<Ability> {
    match op {
        crate::Op::Send { images, .. } if !images.is_empty() => Some(Ability::Images),
        crate::Op::Rewind { .. } => Some(Ability::Rewind),
        crate::Op::Interrupt => Some(Ability::Interrupt),
        crate::Op::Set {
            permission_mode: Some(_),
            ..
        } => Some(Ability::Mode),
        crate::Op::Set { model: Some(_), .. } => Some(Ability::Model),
        _ => None,
    }
}

/// `cards`: the calls the user is asked about, by their ids.
pub fn ops(op: &crate::Op, n: u64, cards: &HashMap<String, Call>) -> Result<Vec<Op>, String> {
    Ok(match op {
        crate::Op::Respond {
            request_id,
            response,
        } => {
            let call = cards.get(request_id).ok_or("nothing waits for that")?;
            let answer = match response["behavior"].as_str() {
                Some("allow") => Answer::Allow {
                    input: Some(&response["updatedInput"])
                        .filter(|i| i.is_object() && **i != call.input)
                        .cloned(),
                },
                Some("deny") => Answer::Deny {
                    why: response["message"].as_str().unwrap_or("denied").into(),
                },
                _ => return Err("behavior must be allow or deny".into()),
            };
            let call = request_id.clone();
            vec![Op::Answer { call, answer }]
        }
        crate::Op::Set {
            model,
            permission_mode,
        } => {
            let model = model.clone().map(|m| Op::Model(m.unwrap_or_default()));
            let mode = permission_mode.clone().map(Op::Mode);
            model.into_iter().chain(mode).collect()
        }
        other => claude::ops(other, n)?,
    })
}

/// What becomes of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goes {
    Now,
    /// The user is asked.
    Card,
    No(String),
}

/// `verdict`: the reply of `deck.guard.check`; `None`: the server is away.
/// `mode`: the chat's permission mode, which nobody but the host keeps here.
pub fn goes(verdict: Option<&Value>, mode: Option<&str>, tool: &str) -> Goes {
    let Some(verdict) = verdict else {
        return Goes::No("the server is away: try again in a minute".into());
    };
    match verdict["decision"].as_str() {
        Some("deny") => Goes::No(verdict["reason"].as_str().unwrap_or("refused").into()),
        Some("ask") => Goes::Card,
        // A tool nobody knows is always asked about.
        _ if tool.starts_with("other__") => Goes::Card,
        _ => match mode {
            Some("bypassPermissions") => Goes::Now,
            _ if READ_ONLY.contains(&tool) => Goes::Now,
            Some("acceptEdits") if matches!(tool, "Write" | "Edit") => Goes::Now,
            Some("dontAsk") => Goes::No("this chat asks for nothing and allows no more".into()),
            _ => Goes::Card,
        },
    }
}

/// The question to the user, as Claude would ask it.
pub fn card(call: &Call) -> Value {
    json!({ "type": "control_request", "request_id": call.id,
        "request": { "subtype": "can_use_tool", "tool_name": call.tool, "input": call.input,
            "tool_use_id": call.id } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_goes_asks_or_does_not() {
        let nothing = json!({});
        let of = |mode, tool| goes(Some(&nothing), mode, tool);
        assert_eq!(of(None, "Bash"), Goes::Card);
        assert_eq!(of(None, "Read"), Goes::Now);
        assert_eq!(of(Some("acceptEdits"), "Write"), Goes::Now);
        assert_eq!(of(Some("acceptEdits"), "Bash"), Goes::Card);
        assert_eq!(of(Some("bypassPermissions"), "Bash"), Goes::Now);
        assert_eq!(of(Some("bypassPermissions"), "other__x"), Goes::Card);
        let says = |decision: &str| json!({ "decision": decision, "reason": "rule" });
        let bypass = Some("bypassPermissions");
        assert_eq!(goes(Some(&says("ask")), bypass, "Bash"), Goes::Card);
        let no = goes(Some(&says("deny")), bypass, "Bash");
        assert_eq!(no, Goes::No("rule".into()));
        assert!(matches!(goes(None, bypass, "Read"), Goes::No(_)));
    }

    #[test]
    fn an_answer_is_for_the_call_that_waits() {
        let call = Call {
            id: "c".into(),
            tool: "Bash".into(),
            input: json!({ "command": "ls" }),
            cwd: None,
        };
        assert_eq!(crate::permission_request_id(&card(&call)), Some("c"));
        let cards = HashMap::from([("c".to_string(), call)]);
        let answer = |id: &str, response: Value| {
            let params = json!({ "request_id": id, "response": response });
            let op = crate::Op::from_request("respond", &params).unwrap();
            ops(&op, 1, &cards)
        };
        let allow =
            |command: &str| json!({ "behavior": "allow", "updatedInput": { "command": command } });
        let given = |input| {
            let answer = Answer::Allow { input };
            Ok(vec![Op::Answer {
                call: "c".into(),
                answer,
            }])
        };
        assert_eq!(answer("c", allow("ls")), given(None));
        let other = json!({ "command": "ls -l" });
        assert_eq!(answer("c", allow("ls -l")), given(Some(other)));
        assert!(answer("d", allow("ls")).is_err());
    }
}
