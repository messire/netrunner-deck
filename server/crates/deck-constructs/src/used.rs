//! Which tools, Skills, agents and servers the sessions of a bot really used
//! (#229): names and counts of the version that runs, noted with the bot's
//! state when a session is over. Nothing of what was asked or answered, and
//! nothing of a trial or a comparison.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spec::Spec;

pub(crate) const FILE: &str = "used.json";
const NAMES_MAX: usize = 200;
const NAME_MAX: usize = 120;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Name {
    pub runs: u32,
    pub last_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub since_ms: u64,
    /// Sessions of this version that came to their end.
    pub runs: u32,
    /// `Read`, `skill/NAME`, `agent/NAME`, `command/NAME`, `mcp/NAME`.
    pub names: BTreeMap<String, Name>,
    /// What was at hand and the bot's own words name, used or not.
    pub named: BTreeSet<String>,
    /// There were more names than are kept.
    pub more: bool,
}

/// What one session says of itself while it runs.
#[derive(Debug, Default)]
pub(crate) struct Session {
    used: BTreeSet<String>,
    named: BTreeSet<String>,
}

/// The one way a name is written here; a tool of a server is the server.
fn plain(name: &str) -> String {
    match name.strip_prefix("mcp__") {
        Some(rest) => format!("mcp/{}", rest.split("__").next().unwrap_or(rest)),
        None if name == "Task" => "Agent".into(),
        None => name.into(),
    }
}

impl Session {
    pub fn used(&mut self, name: &str) {
        if !name.is_empty() && name.len() <= NAME_MAX {
            self.used.insert(plain(name));
        }
    }
    /// `has`: lists of names, or of objects with a `name`, as `init` has them.
    pub fn has(&mut self, spec: &Spec, has: &Value) {
        let text = words_of(spec);
        for (list, kind) in [
            ("tools", ""),
            ("skills", "skill/"),
            ("agents", "agent/"),
            ("commands", "command/"),
            ("slash_commands", "command/"),
            ("servers", "mcp/"),
            ("mcp_servers", "mcp/"),
        ] {
            for v in has[list].as_array().into_iter().flatten() {
                let Some(name) = v.as_str().or(v["name"].as_str()) else {
                    continue;
                };
                // (What a harness of its own brings bears the kit's name.)
                let name = name.strip_prefix("kit:").unwrap_or(name);
                let of_server = name.starts_with("mcp__");
                let named = names(&text, name) && (list != "tools" || as_tool(&text, name));
                if !of_server && name.len() <= NAME_MAX && named {
                    self.named.insert(plain(&format!("{kind}{name}")));
                }
            }
        }
        // Claude Code lists a Skill among its commands too: it is one thing.
        let skills = self.named.clone();
        self.named.retain(|n| {
            n.strip_prefix("command/")
                .is_none_or(|c| !skills.contains(&format!("skill/{c}")))
        });
    }
}

/// All the owner wrote that a session is told.
pub(crate) fn words_of(spec: &Spec) -> String {
    let prompt = spec.work.agent.iter().map(|a| a.prompt.as_str());
    let more = spec.goal.iter().chain(&spec.accept).chain(&spec.effects);
    prompt
        .chain(more.map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Does `name` stand in `text` as a word of its own?
fn names(text: &str, name: &str) -> bool {
    let inside = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    !name.is_empty()
        && text.match_indices(name).any(|(at, _)| {
            !text[..at].ends_with(inside) && !text[at + name.len()..].starts_with(inside)
        })
}

/// `Read` or `Write` begin many a sentence: such a tool is meant when it is
/// marked as one.
fn as_tool(text: &str, name: &str) -> bool {
    let own =
        name.contains("Bash") || name.contains(['_', ' ']) || ["Grep", "Glob"].contains(&name);
    let own = own || name.chars().filter(|c| c.is_uppercase()).count() > 1;
    own || text.contains(&format!("`{name}`")) || text.contains(&format!("{name} tool"))
}

impl State {
    /// A session of the version that runs is over; `ended`: with its last words.
    pub(crate) fn note(&mut self, version: u32, session: Session, ended: bool, now: u64) {
        if version != self.version {
            *self = State {
                version,
                since_ms: now,
                ..Default::default()
            };
        }
        self.runs += u32::from(ended);
        for name in session.used {
            if !self.names.contains_key(&name) && self.names.len() >= NAMES_MAX {
                self.more = true;
                continue;
            }
            let n = self.names.entry(name).or_default();
            (n.runs, n.last_ms) = (n.runs + 1, now);
        }
        for name in session.named {
            if self.named.len() < NAMES_MAX {
                self.named.insert(name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session(used: &[&str]) -> Session {
        let mut s = Session::default();
        used.iter().for_each(|n| s.used(n));
        s
    }

    #[test]
    fn names_are_counted_once_a_session_and_begin_anew_with_a_version() {
        let mut s = State::default();
        let twice = session(&[
            "Read",
            "Read",
            "Task",
            "mcp__docs__search",
            "mcp__docs__get",
        ]);
        s.note(1, twice, true, 5);
        s.note(1, session(&["Read"]), false, 7);
        assert_eq!((s.runs, s.since_ms), (1, 5));
        let all: Vec<_> = s.names.iter().map(|(n, x)| (n.as_str(), x.runs)).collect();
        assert_eq!(all, [("Agent", 1), ("Read", 2), ("mcp/docs", 1)]);
        s.note(2, session(&["Grep"]), true, 9);
        assert_eq!((s.version, s.runs, s.since_ms), (2, 1, 9));
        assert_eq!(s.names.keys().collect::<Vec<_>>(), ["Grep"]);
        for i in 0..NAMES_MAX + 5 {
            s.note(2, session(&[&format!("skill/s{i}")]), true, 9);
        }
        assert_eq!((s.names.len(), s.more), (NAMES_MAX, true));
    }

    #[test]
    fn only_what_is_there_and_the_bot_s_words_name_is_kept_beside() {
        let spec = Spec::parse(json!({
            "contract": 2, "name": "Atlas", "trigger": { "kind": "interval", "every_s": 60 },
            "work": { "agent": { "prompt": "/review, then deploy-check with docs.", "workspace": std::env::temp_dir() } },
            "accept": ["the Bash tests are green", "Read nothing else", "`Write` for the report"],
        }))
        .unwrap();
        let mut s = Session::default();
        s.has(
            &spec,
            &json!({
                "tools": ["Bash", "Read", "Write", "mcp__docs__get"], "skills": ["review", "deploy", "deploy-check"],
                "slash_commands": ["review", "compact"], "mcp_servers": [{ "name": "docs", "status": "connected" }, { "name": "mail" }],
            }),
        );
        let named: Vec<_> = s.named.iter().map(String::as_str).collect();
        assert_eq!(
            named,
            [
                "Bash",
                "Write",
                "mcp/docs",
                "skill/deploy-check",
                "skill/review"
            ]
        );
    }
}
