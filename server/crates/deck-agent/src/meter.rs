//! What a session knows about its own use (ADR 0007): context used and the
//! window, the last turn's length and reply, the plan's 5-hour use as the
//! stream reports it, and whether the plan's limit cut the turn. Read from
//! the same events the chat gets; nothing is asked for.

use serde_json::{json, Value};

/// Environment variables that would let `claude` run on a paid API or
/// another provider instead of the machine's subscription login. The host
/// starts `claude` without them.
pub const PROVIDER_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_VERTEX_PROJECT_ID",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "ANTHROPIC_FOUNDRY_RESOURCE",
    "AWS_BEARER_TOKEN_BEDROCK",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

/// The one paragraph Deck adds to every agent's system prompt: what exists
/// around it, and when to split work. A MAIN has a rule of its own for that
/// ([`crate::orchestra::main_prompt`]), which this one would contradict.
pub fn runtime_prompt(server: &str, main: bool) -> String {
    let split = if main {
        ""
    } else {
        "Without being asked, when a task splits into independent parts that each take real work, \
start one session per part, as many as there are parts (five reports are five sessions, not two), take each result \
as it comes and go on with it, not only when all are done, and give one combined \
result at the end. Asked to split or delegate, use these sessions, which the user sees, \
not built-in subagents. Keep small or dependent steps to yourself or your built-in subagents. "
    };
    format!(
        "You run inside Netrunner Deck, as a chat session on the deck-server of machine \
{server}. The user sees and can answer or stop every session. `deck-server work` in \
your shell reaches this server: `work start --title T [--key K] [--worktree] [--cwd DIR] [--model M] TASK` opens a new \
session (a Claude Code chat) with TASK as its first message and prints its id \
(T: the task's name for the user, 1-3 words in their language; --key: your live session of that key gets it instead; --worktree: it works in its \
own git branch and worktree, which you review and merge yourself, then `work clean`); \
`work task [ID]` prints its \
task, word for word; `work list` shows your sessions and \
their state; `work wait --any ID...` blocks until the next one of them ends (without --any: all); `work result ID [--turn N]` prints \
the last reply (or turn N's); `work send ID TEXT` sends another message; `work stop ID` interrupts; \
`work close ID...` (or `--done`) stops and closes the tabs of sessions you started. \
`work heavy -- CMD` runs a build, a whole test set or the like when the machine has a slot free for it. \
`work meter` shows the accounts, their 5-hour and weekly use, and your context. \
`deck-server construct` makes and manages bots that this server runs without a chat: for a wish to watch or repeat \
something, begin with `construct help` (never /loop, CronCreate). \
{split}Once you have a session's result \
and it needs nothing more, close it; leave open a session that waits for the user. The \
server limits how deep workers nest and how many rounds you make with \
one without the user (`work limits`); when it refuses, tell the user. Risky \
commands are checked (ICE): some wait for the user's OK, some are refused; after a \
refusal only reading tools work until the user writes."
    )
}

/// The meter of one session, as its events go by.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Meter {
    /// Tokens in the context at the last main-thread model call.
    pub context_used: Option<u64>,
    /// The model's context window, when a result named it.
    pub context_window: Option<u64>,
    /// Length of the last finished turn (ms).
    pub turn_ms: Option<u64>,
    /// The plan's 5-hour use (percent) the stream last reported.
    pub five_hour_pct: Option<f64>,
    /// The last turn's final reply.
    pub last_result: Option<String>,
    /// The plan's limit was reported during the current (or last) turn.
    pub limit_hit: bool,
    /// When the limit resets (unix seconds), if said.
    pub limit_resets_at: Option<u64>,
    /// The same, if it is the whole account's limit ([`account_reset`]).
    pub account_resets_at: Option<u64>,
    /// Turns finished so far (results seen).
    pub turns: u64,
    /// The last turn ended on a passing API or network failure.
    pub api_failed: bool,
    /// The last finished turn ended on an error (`is_error` result): the
    /// worker failed until a new turn starts (orchestrators' FAILED).
    pub turn_failed: bool,
}

fn u(v: Option<&Value>) -> Option<u64> {
    v.and_then(Value::as_u64)
}

/// Tokens a model call's `usage` puts in the context.
pub fn context_of(usage: &Value) -> Option<u64> {
    let input = u(usage.get("input_tokens"))?;
    Some(
        input
            + u(usage.get("cache_read_input_tokens")).unwrap_or(0)
            + u(usage.get("cache_creation_input_tokens")).unwrap_or(0),
    )
}

/// The plan's usage limit in one event: `Some(resets_at)` when it says the
/// limit is reached (a rejected `rate_limit_event`, a `rate_limit` error, a
/// 429 result, or a result that says so).
pub fn limit_reached(msg: &Value) -> Option<Option<u64>> {
    let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "rate_limit_event" => {
            let info = msg.get("rate_limit_info")?;
            let rejected = info.get("status").and_then(Value::as_str) == Some("rejected");
            rejected.then(|| u(info.get("resetsAt")))
        }
        "assistant" => {
            (msg.get("error").and_then(Value::as_str) == Some("rate_limit")).then_some(None)
        }
        "result" => {
            let status = u(msg.get("api_error_status")) == Some(429);
            let text = msg
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let said = msg.get("is_error").and_then(Value::as_bool) == Some(true)
                && (text.contains("hit your limit")
                    || text.contains("usage limit")
                    || text.contains("limit reached"));
            (status || said).then_some(None)
        }
        _ => None,
    }
}

/// The reset (unix seconds) of the account's own 5-hour or weekly window, if
/// one event says that it is used up. Other limits (one model's, too many
/// requests at once) say nothing about how long the account is of no use.
pub fn account_reset(msg: &Value) -> Option<u64> {
    let resets = limit_reached(msg)??;
    let kind = msg
        .pointer("/rate_limit_info/rateLimitType")
        .and_then(Value::as_str);
    matches!(kind, None | Some("five_hour" | "seven_day")).then_some(resets)
}

/// A turn that ended on a passing failure of the API or the network
/// (overloaded, a 5xx, a timeout, a lost connection): worth one more try.
/// Not the plan's limit (an account switch handles that) and not a request
/// the API refused (4xx: trying again changes nothing).
pub fn api_failure(msg: &Value) -> bool {
    if msg.get("type").and_then(Value::as_str) != Some("result")
        || msg.get("is_error").and_then(Value::as_bool) != Some(true)
        || limit_reached(msg).is_some()
    {
        return false;
    }
    if let Some(status) = u(msg.get("api_error_status")) {
        return (500..600).contains(&status);
    }
    let text = msg
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if text.contains("api error: 4") {
        return false;
    }
    [
        "api error: 5",
        "overloaded",
        "connection error",
        "timed out",
        "timeout",
        "econnreset",
        "econnrefused",
        "fetch failed",
        "socket hang up",
        "network error",
        "internal server error",
        "service unavailable",
        "bad gateway",
    ]
    .iter()
    .any(|m| text.contains(m))
}

impl Meter {
    /// Feeds one event.
    pub fn observe(&mut self, msg: &Value) {
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
        if let Some(resets) = limit_reached(msg) {
            self.limit_hit = true;
            self.limit_resets_at = resets.or(self.limit_resets_at);
            self.account_resets_at = account_reset(msg).or(self.account_resets_at);
        }
        match kind {
            "assistant" => {
                // A new turn is under way: the last one's error is old news.
                self.turn_failed = false;
                // A sub-agent's calls have their own context.
                let main = msg.get("parent_tool_use_id").is_none_or(Value::is_null);
                if let Some(used) = msg.pointer("/message/usage").and_then(context_of) {
                    if main && used > 0 {
                        self.context_used = Some(used);
                    }
                }
            }
            "rate_limit_event" => {
                let info = msg.get("rate_limit_info").unwrap_or(&Value::Null);
                let five = info
                    .get("rateLimitType")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == "five_hour");
                if let (true, Some(x)) = (five, info.get("utilization").and_then(Value::as_f64)) {
                    // Reported as a fraction (0.42) by Claude Code.
                    self.five_hour_pct = Some(if x <= 1.0 { x * 100.0 } else { x });
                }
            }
            "result" => {
                self.turns += 1;
                self.api_failed = api_failure(msg);
                self.turn_failed = msg.get("is_error").and_then(Value::as_bool) == Some(true);
                self.turn_ms = u(msg.get("duration_ms")).or(self.turn_ms);
                if let Some(text) = msg.get("result").and_then(Value::as_str) {
                    self.last_result = Some(text.to_string());
                }
                let window = msg
                    .get("modelUsage")
                    .and_then(Value::as_object)
                    .and_then(|m| m.values().filter_map(|v| u(v.get("contextWindow"))).max());
                if window.is_some() {
                    self.context_window = window;
                }
            }
            _ => {}
        }
    }

    /// A new user turn starts: the previous turn's limit no longer applies.
    pub fn turn_started(&mut self) {
        self.turn_failed = false;
        self.limit_hit = false;
        self.limit_resets_at = None;
        self.account_resets_at = None;
    }

    /// The window, or a guess from the model name when no result named it.
    pub fn window_or(&self, model: Option<&str>) -> u64 {
        self.context_window.unwrap_or_else(|| {
            if model.is_some_and(|m| m.contains("[1m]")) {
                1_000_000
            } else {
                200_000
            }
        })
    }

    pub fn to_json(&self, model: Option<&str>) -> Value {
        json!({
            "context_used": self.context_used,
            "context_window": self.window_or(model),
            "turn_ms": self.turn_ms,
            "five_hour_pct": self.five_hour_pct,
            "limit_hit": self.limit_hit,
            "limit_resets_at": self.limit_resets_at,
            "turns": self.turns,
            "api_failed": self.api_failed,
            "turn_failed": self.turn_failed,
        })
    }
}

/// The reply that ended the last finished turn in a transcript (or its
/// end): the last words of the assistant in a message that calls no tool.
/// Each block of a message is a line of its own there.
pub fn last_reply(jsonl: &str) -> Option<String> {
    let mut calls: Vec<String> = Vec::new();
    // The message the reply is in, and its texts, the last one first.
    let mut reply: Option<String> = None;
    let mut texts: Vec<String> = Vec::new();
    for line in jsonl.lines().rev().filter(|l| l.contains("\"assistant\"")) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["type"].as_str() != Some("assistant") || v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        let id = v
            .pointer("/message/id")
            .and_then(Value::as_str)
            .unwrap_or("");
        if reply.as_deref().is_some_and(|r| r != id || r.is_empty()) {
            break;
        }
        let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else {
            continue;
        };
        if blocks
            .iter()
            .any(|b| b["type"].as_str() == Some("tool_use"))
            || v.pointer("/message/stop_reason").and_then(Value::as_str) == Some("tool_use")
        {
            calls.push(id.to_string());
        }
        if calls.iter().any(|c| c == id) {
            continue;
        }
        let words = blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !words.trim().is_empty() {
            reply = Some(id.to_string());
            texts.push(words);
        }
    }
    texts.reverse();
    reply.map(|_| texts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tracker;

    fn failed(status: Option<u64>, text: &str) -> Value {
        json!({"type":"result","subtype":"success","is_error":true,"api_error_status":status,"result":text})
    }

    #[test]
    fn api_failures_worth_a_retry() {
        assert!(api_failure(&failed(
            Some(529),
            "API Error: 529 {\"type\":\"overloaded_error\"}"
        )));
        assert!(api_failure(&failed(
            Some(500),
            "API Error: 500 Internal server error"
        )));
        assert!(api_failure(&failed(None, "API Error: Connection error.")));
        assert!(api_failure(&failed(None, "API Error: Request timed out.")));
        assert!(api_failure(&failed(
            None,
            "API Error: 503 Service Unavailable"
        )));
        assert!(
            !api_failure(&failed(Some(429), "API Error: 429 rate limited")),
            "the limit is not a failure"
        );
        assert!(!api_failure(&failed(
            None,
            "You've hit your limit · resets 5pm"
        )));
        assert!(!api_failure(&failed(
            Some(400),
            "API Error: 400 prompt is too long"
        )));
        assert!(!api_failure(&failed(
            None,
            "API Error: 401 OAuth token has expired"
        )));
        assert!(!api_failure(
            &json!({"type":"result","is_error":false,"result":"timed out tests fixed"})
        ));
        assert!(!api_failure(
            &json!({"type":"assistant","is_error":true,"result":"overloaded"})
        ));
        let mut m = Meter::default();
        m.observe(&failed(Some(529), "API Error: 529"));
        assert!(m.api_failed);
        assert_eq!(m.to_json(None)["api_failed"], true);
        m.observe(&json!({"type":"result","is_error":false,"result":"ok"}));
        assert!(!m.api_failed);
        assert!(!m.turn_failed);
    }

    fn assistant(input: u64, cached: u64, parent: Option<&str>) -> Value {
        json!({"type":"assistant","parent_tool_use_id":parent,"message":{"usage":{
            "input_tokens":input,"cache_read_input_tokens":cached,"cache_creation_input_tokens":10}}})
    }

    #[test]
    fn context_follows_main_thread_calls_only() {
        let mut m = Meter::default();
        m.observe(&assistant(5, 1000, None));
        assert_eq!(m.context_used, Some(1015));
        m.observe(&assistant(1, 99_000, Some("toolu_1")));
        assert_eq!(
            m.context_used,
            Some(1015),
            "a sub-agent's context is not ours"
        );
        m.observe(&assistant(7, 2000, None));
        assert_eq!(m.context_used, Some(2017));
    }

    #[test]
    fn result_gives_turn_length_reply_and_window() {
        let mut m = Meter::default();
        assert_eq!(m.window_or(Some("opus")), 200_000);
        assert_eq!(m.window_or(Some("opus[1m]")), 1_000_000);
        m.observe(&json!({"type":"result","subtype":"success","duration_ms":4200,"result":"done.",
            "modelUsage":{"claude-x":{"contextWindow":1000000},"claude-haiku":{"contextWindow":200000}}}));
        assert_eq!(m.turn_ms, Some(4200));
        assert_eq!(m.turns, 1);
        assert_eq!(m.last_result.as_deref(), Some("done."));
        assert_eq!(m.context_window, Some(1_000_000));
        assert_eq!(m.to_json(None)["context_window"], 1_000_000);
    }

    #[test]
    fn five_hour_use_from_rate_limit_events() {
        let mut m = Meter::default();
        m.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.42}}));
        assert_eq!(m.five_hour_pct, Some(42.0));
        m.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","utilization":0.9}}));
        assert_eq!(
            m.five_hour_pct,
            Some(42.0),
            "a weekly figure is not the 5-hour one"
        );
        assert!(!m.limit_hit);
    }

    #[test]
    fn limit_signals() {
        let rejected = json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800003600u64}});
        assert_eq!(limit_reached(&rejected), Some(Some(1_800_003_600)));
        assert_eq!(
            limit_reached(&json!({"type":"assistant","error":"rate_limit"})),
            Some(None)
        );
        assert_eq!(
            limit_reached(
                &json!({"type":"result","is_error":true,"result":"You've hit your limit · resets 3pm"})
            ),
            Some(None)
        );
        assert_eq!(
            limit_reached(&json!({"type":"result","api_error_status":429})),
            Some(None)
        );
        assert_eq!(
            limit_reached(
                &json!({"type":"result","is_error":false,"result":"usage limit explained"})
            ),
            None
        );
        assert_eq!(
            limit_reached(
                &json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}})
            ),
            None
        );
    }

    #[test]
    fn a_new_user_turn_clears_the_limit() {
        let mut t = Tracker::default();
        t.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":7}}));
        t.observe(&json!({"type":"result","is_error":true,"result":"You've hit your limit"}));
        assert!(t.meter.limit_hit);
        assert_eq!(t.meter.limit_resets_at, Some(7));
        t.observe(&json!({"type":"user","message":{"role":"user","content":"continue"}}));
        assert!(!t.meter.limit_hit);
    }

    #[test]
    fn runtime_prompt_is_short_and_descriptive() {
        let main = runtime_prompt("box", true);
        assert!(!main.contains("to yourself") && main.contains("Once you have"));
        let p = runtime_prompt("box", false);
        assert!(p.contains("to yourself or"));
        let words = p.split_whitespace().count();
        assert!((60..=400).contains(&words), "{words} words");
        assert!(p.contains("machine box."));
        assert!(
            !p.contains('"'),
            "no quotes: claude may be a .cmd on Windows"
        );
        for cmd in [
            "work start",
            "work list",
            "work wait",
            "work heavy",
            "work result",
            "work send",
            "work stop",
            "work meter",
            "work task",
            "work close",
            "--key",
            "construct help",
        ] {
            assert!(p.contains(cmd), "{cmd}");
        }
        assert!(!p.to_lowercase().contains("you should"));
        assert!(!p.to_lowercase().contains("you must"));
    }

    #[test]
    fn provider_env_covers_api_keys() {
        for v in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_USE_BEDROCK",
        ] {
            assert!(PROVIDER_ENV.contains(&v));
        }
    }

    #[test]
    fn a_failed_turn_holds_until_the_next_turn() {
        let mut m = Meter::default();
        m.observe(&json!({"type":"result","subtype":"error_during_execution","is_error":true,"result":"boom"}));
        assert!(m.turn_failed);
        assert_eq!(m.to_json(None)["turn_failed"], true);
        m.observe(&json!({"type":"assistant","message":{"content":[]}}));
        assert!(!m.turn_failed);
        m.observe(&json!({"type":"result","is_error":true,"result":"boom"}));
        m.turn_started();
        assert!(!m.turn_failed);
        m.observe(&json!({"type":"result","is_error":false,"result":"ok"}));
        assert!(!m.turn_failed);
    }

    #[test]
    fn the_last_reply_is_found_in_the_transcript() {
        let says = |id: &str, block: Value| {
            json!({"type":"assistant","message":{"id":id,"content":[block]}}).to_string()
        };
        let text = |t: &str| json!({"type":"text","text":t});
        let aside = json!({"type":"assistant","isSidechain":true,"message":{"id":"s","content":[text("a helper")]}});
        let lines = [
            "cut off\"}".to_string(),
            says("0", text("An older one.")),
            says("a", text("Done: **all** green.")),
            says("a", text("Next?")),
            json!({"type":"user","message":{"content":"and now?"}}).to_string(),
            says("b", text("Let me look.")),
            says(
                "b",
                json!({"type":"tool_use","id":"t","name":"Bash","input":{}}),
            ),
            aside.to_string(),
        ];
        assert_eq!(
            last_reply(&lines.join("\n")).as_deref(),
            Some("Done: **all** green.\n\nNext?")
        );
        assert_eq!(last_reply(&lines[5..].join("\n")), None);
    }
}
