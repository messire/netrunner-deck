//! The last message of a whole Claude Code, read in this one place. A marker
//! stands at the start of the message or of a line of it; the last one counts.
//!
//! * `[skip]`, alone: there was nothing to do;
//! * `[failed] WHY`, at the very start: something it needs is away;
//! * `[done] {json}`: what the source says about the bot's own end;
//! * `[hold] QUESTION`, or `[hold H-7]` for what ICE held;
//! * `[wait] WHAT; until ISO-TIME`: for something outside, no question;
//! * anything else is its result.

use serde_json::{json, Value};

use crate::engine::SKIP;

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Skip,
    Failed(String),
    /// Evidence as `work.done` gives it; `{"state": "unknown"}` when it was no JSON.
    Done(Value),
    Hold {
        /// Of a hold that ICE made.
        id: Option<String>,
        question: String,
    },
    Wait {
        what: String,
        until_ms: Option<u64>,
    },
    Result,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub end: End,
    /// All of it, for the history.
    pub text: String,
}

/// The evidence in `text`: its first JSON object, also in a fence.
fn evidence(text: &str) -> Value {
    let from = text.find('{').unwrap_or(text.len());
    serde_json::Deserializer::from_str(&text[from..])
        .into_iter::<Value>()
        .next()
        .and_then(Result::ok)
        .unwrap_or_else(|| json!({ "state": "unknown", "error": "[done] without a JSON object" }))
}

fn wait(rest: &str) -> End {
    let time = |t: &str| {
        let t: jiff::Timestamp = t.trim().trim_end_matches('.').parse().ok()?;
        u64::try_from(t.as_millisecond()).ok()
    };
    if let Some((what, at)) = rest.rsplit_once("until ") {
        if let Some(until_ms) = time(at) {
            let what = what.trim().trim_end_matches([';', ',']).trim();
            return End::Wait {
                what: what.into(),
                until_ms: Some(until_ms),
            };
        }
    }
    End::Wait {
        what: rest.into(),
        until_ms: None,
    }
}

fn marked(line: &str) -> Option<End> {
    if let Some(rest) = line.strip_prefix("[done]") {
        return Some(End::Done(evidence(rest)));
    }
    if let Some(rest) = line.strip_prefix("[wait]") {
        return Some(wait(rest.trim()));
    }
    let rest = line.strip_prefix("[hold")?;
    let (id, question) = rest.split_once(']')?;
    if !id.is_empty() && !id.starts_with(' ') {
        return None;
    }
    let id = Some(id.trim()).filter(|i| !i.is_empty());
    Some(End::Hold {
        id: id.map(str::to_string),
        question: question.trim().to_string(),
    })
}

pub fn read(text: &str) -> Said {
    let text = text.trim();
    let end = if text.is_empty() || text == SKIP {
        End::Skip
    } else if let Some(why) = text.strip_prefix("[failed]") {
        End::Failed(why.trim().chars().take(300).collect())
    } else {
        // From each line's start to the end of the message, the last first.
        let mut starts: Vec<usize> = text.match_indices('\n').map(|(at, _)| at + 1).collect();
        starts.insert(0, 0);
        starts
            .into_iter()
            .rev()
            .find_map(|at| marked(text[at..].trim_start()))
            .unwrap_or(End::Result)
    };
    Said {
        end,
        text: text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_contract_1_knew_stays_as_it_was() {
        assert_eq!(read(" [skip]\n").end, End::Skip);
        assert_eq!(read("").end, End::Skip);
        assert_eq!(read("[skip] but see below").end, End::Result);
        assert_eq!(
            read("[failed] no Slack").end,
            End::Failed("no Slack".into())
        );
        assert_eq!(read("did it\n[failed] is what I'd say").end, End::Result);
        assert_eq!(read("answered two").end, End::Result);
    }

    #[test]
    fn the_end_of_the_life_comes_as_json_or_as_unknown() {
        let End::Done(v) =
            read("Merged.\n[done] ```json\n{\"id\": \"a#1\",\n \"state\": \"done\"}\n```").end
        else {
            panic!()
        };
        assert_eq!(
            (v["id"].as_str(), v["state"].as_str()),
            (Some("a#1"), Some("done"))
        );
        let End::Done(v) = read("[done] all is well").end else {
            panic!()
        };
        assert_eq!(v["state"], "unknown");
    }

    #[test]
    fn questions_and_waiting_are_told_apart() {
        let hold = |id: Option<&str>, q: &str| End::Hold {
            id: id.map(Into::into),
            question: q.into(),
        };
        assert_eq!(
            read("done so far\n[hold] Which room?\nA or B").end,
            hold(None, "Which room?\nA or B")
        );
        assert_eq!(read("[hold H-7]").end, hold(Some("H-7"), ""));
        assert_eq!(read("[holding on]").end, End::Result);
        let wait = |what: &str, until_ms| End::Wait {
            what: what.into(),
            until_ms,
        };
        assert_eq!(
            read("[wait] the review of dev; until 1970-01-01T00:00:05Z").end,
            wait("the review of dev", Some(5000))
        );
        assert_eq!(
            read("[wait] the deploy until it is green").end,
            wait("the deploy until it is green", None)
        );
    }

    #[test]
    fn a_marker_inside_a_line_is_only_text() {
        assert_eq!(read("I would write [done] {} but no").end, End::Result);
    }
}
