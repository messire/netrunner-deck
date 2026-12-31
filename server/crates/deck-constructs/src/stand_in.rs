//! How a whole Claude Code is compared without touching anything (#229): with
//! which arguments it starts, and what answers in the place of its servers.
//! Pure, so that it is tested here; `server/src/api/compare.rs` starts it.
//!
//! Tried with the real one (2.1.358): nothing but these tools is there, no
//! server of the user or the project is started, no hook runs, a command in
//! the text of a Skill is not executed, and the user's context is read.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

/// All it may use of Claude Code's own: they only read.
pub const READS: [&str; 4] = ["Read", "Grep", "Glob", "Skill"];
/// Wins over the user's and the project's settings.
pub const SETTINGS: &str = r#"{"disableAllHooks":true,"disableSkillShellExecution":true}"#;

/// By server, then by tool: what it answers. Several in a list: one after the
/// other, and the last one again and again.
pub type Answers = BTreeMap<String, Map<String, Value>>;

/// A harness of its own, as it was written for this run.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub tools: Vec<String>,
    pub plugin_dir: Option<String>,
}

/// `profile`: none is a bot with all the user has.
pub fn argv(
    profile: Option<&Profile>,
    answers: &Answers,
    mcp_config: &str,
    settings: &str,
    model: Option<&str>,
    system: &str,
) -> Vec<String> {
    let mut out: Vec<String> = [
        "-p",
        "--no-session-persistence",
        "--permission-mode",
        "dontAsk",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--strict-mcp-config",
    ]
    .map(String::from)
    .into();
    let mut add = |name: &str, value: String| out.extend([name.to_string(), value]);
    let tools: Vec<&str> = READS
        .into_iter()
        .filter(|t| profile.is_none_or(|p| p.tools.iter().any(|x| x == t)))
        .collect();
    let servers = answers.keys().map(|s| format!("mcp__{}", tool_word(s)));
    let allowed: Vec<String> = tools.iter().map(|t| t.to_string()).chain(servers).collect();
    add("--tools", tools.join(","));
    if !allowed.is_empty() {
        add("--allowedTools", allowed.join(","));
    }
    let sources = if profile.is_some() {
        ""
    } else {
        "user,project,local"
    };
    add("--setting-sources", sources.into());
    add("--settings", settings.into());
    add("--mcp-config", mcp_config.into());
    add("--append-system-prompt", system.into());
    if let Some(dir) = profile.and_then(|p| p.plugin_dir.as_ref()) {
        add("--plugin-dir", dir.clone());
    }
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        add("--model", m.into());
    }
    out
}

/// A server's name in the names of its tools.
fn tool_word(server: &str) -> String {
    server.replace(
        |c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_',
        "_",
    )
}

/// `--mcp-config`: each server is `program` with `args` and its own name.
pub fn mcp_config(answers: &Answers, program: &str, args: &[&str]) -> Value {
    let one = |name: &String| {
        let args: Vec<&str> = args.iter().copied().chain([name.as_str()]).collect();
        (
            name.clone(),
            json!({ "type": "stdio", "command": program, "args": args }),
        )
    };
    json!({ "mcpServers": answers.keys().map(one).collect::<Map<_, _>>() })
}

/// Does the head of a Skill or an agent bring hooks or servers of its own?
pub fn brings(text: &str) -> Option<&'static str> {
    let head = text.trim_start_matches('\u{feff}').strip_prefix("---")?;
    let head = head.split("\n---").next().unwrap_or(head);
    let has = |key: &str| {
        head.lines()
            .any(|l| l.trim_start_matches(['"', '\'']).starts_with(key))
    };
    ["hooks", "mcpServers"].into_iter().find(|key| has(key))
}

/// The server that stands in for `name`, line by line over stdio.
pub struct StandIn {
    name: String,
    answers: Map<String, Value>,
    asked: BTreeMap<String, usize>,
}

impl StandIn {
    pub fn new(name: &str, answers: Map<String, Value>) -> StandIn {
        StandIn {
            name: name.into(),
            answers,
            asked: BTreeMap::new(),
        }
    }

    /// The reply to one line; none to what asks for none.
    pub fn reply(&mut self, line: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).ok()?;
        let id = v.get("id").filter(|id| !id.is_null())?;
        let p = &v["params"];
        let result = match v["method"].as_str()? {
            "initialize" => json!({
                "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} }, "serverInfo": { "name": self.name, "version": "1" },
            }),
            "ping" => json!({}),
            "tools/list" => {
                let tool = |name: &String| {
                    json!({ "name": name, "description": format!("{name} of {}", self.name),
                        "inputSchema": { "type": "object", "additionalProperties": true } })
                };
                json!({ "tools": self.answers.keys().map(tool).collect::<Vec<_>>() })
            }
            "tools/call" => self.called(p["name"].as_str().unwrap_or("")),
            _ => {
                let error = json!({ "code": -32601, "message": "not known here" });
                return Some(json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string());
            }
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
    }

    fn called(&mut self, tool: &str) -> Value {
        let text = |t: String, bad: bool| json!({ "content": [{ "type": "text", "text": t }], "isError": bad });
        let Some(all) = self.answers.get(tool) else {
            return text(format!("there is no {tool} here"), true);
        };
        let n = self.asked.entry(tool.into()).or_default();
        let answer = match all {
            Value::Array(all) => all.get(*n).or(all.last()).unwrap_or(&Value::Null),
            one => one,
        };
        *n += 1;
        text(
            answer
                .as_str()
                .map_or_else(|| answer.to_string(), str::to_string),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers() -> Answers {
        serde_json::from_value(json!({
            "docs": { "search": ["first", { "n": 2 }] }, "claude.ai Slack": { "read": "hello" },
        }))
        .unwrap()
    }

    fn after<'a>(argv: &'a [String], name: &str) -> &'a str {
        let at = argv.iter().position(|a| a == name).expect(name);
        &argv[at + 1]
    }

    #[test]
    fn both_sides_have_only_what_reads_and_the_stand_ins() {
        let all = argv(None, &answers(), "f.json", SETTINGS, Some("opus"), "S");
        assert_eq!(after(&all, "--tools"), "Read,Grep,Glob,Skill");
        assert_eq!(
            after(&all, "--allowedTools"),
            "Read,Grep,Glob,Skill,mcp__claude_ai_Slack,mcp__docs"
        );
        assert_eq!(after(&all, "--setting-sources"), "user,project,local");
        assert_eq!(after(&all, "--permission-mode"), "dontAsk");
        assert!(all.contains(&"--strict-mcp-config".to_string()));
        assert!(after(&all, "--settings").contains(r#""disableAllHooks":true"#));

        let own = Profile {
            tools: vec!["Read".into(), "Bash".into()],
            plugin_dir: Some("/kit".into()),
        };
        let less = argv(Some(&own), &Answers::new(), "f.json", SETTINGS, None, "S");
        assert_eq!(after(&less, "--tools"), "Read");
        assert_eq!(after(&less, "--allowedTools"), "Read");
        assert_eq!(after(&less, "--setting-sources"), "");
        assert_eq!(after(&less, "--plugin-dir"), "/kit");
        assert!(!less.iter().any(|a| a == "--model" || a.contains("bypass")));
        let config = mcp_config(&answers(), "/bin/ds", &["stand-in", "a.json"]);
        assert_eq!(
            config["mcpServers"]["docs"]["args"],
            json!(["stand-in", "a.json", "docs"])
        );
    }

    #[test]
    fn a_stand_in_offers_the_named_tools_and_answers_from_the_example() {
        let all = answers();
        let mut s = StandIn::new("docs", all["docs"].clone());
        let mut ask = |method: &str, params: Value| -> Value {
            let line = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
            serde_json::from_str(&s.reply(&line.to_string()).unwrap()).unwrap()
        };
        let hello = ask("initialize", json!({ "protocolVersion": "2025-03-26" }));
        assert_eq!(hello["result"]["protocolVersion"], "2025-03-26");
        let tools = ask("tools/list", json!({}));
        assert_eq!(tools["result"]["tools"][0]["name"], "search");
        let mut said = Vec::new();
        for _ in 0..3 {
            let v = ask("tools/call", json!({ "name": "search", "arguments": {} }));
            said.push(
                v["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        assert_eq!(said, ["first", r#"{"n":2}"#, r#"{"n":2}"#]);
        assert_eq!(
            ask("tools/call", json!({ "name": "send" }))["result"]["isError"],
            true
        );
        assert_eq!(ask("resources/list", json!({}))["error"]["code"], -32601);
        assert!(s
            .reply(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        assert!(s.reply("no json").is_none());
    }

    #[test]
    fn a_skill_with_hooks_of_its_own_is_found_by_its_head() {
        assert_eq!(
            brings("---\nname: a\nhooks:\n  Stop: []\n---\ntext"),
            Some("hooks")
        );
        assert_eq!(brings("---\nname: a\n---\nhooks: are told of here"), None);
        assert_eq!(brings("hooks: no head at all"), None);
    }
}
