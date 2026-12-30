//! HARNESS › SYNC, the other clients' own harness: what a person set up in
//! Codex, Copilot CLI or Gemini CLI directly (not made by Deck from the
//! Claude harness) is an object too, so it travels like the Claude one.
//!
//! | kind                  | where                                              |
//! |-----------------------|----------------------------------------------------|
//! | `codex-instructions`  | `~/.codex/AGENTS.md`                               |
//! | `codex-prompt`        | `~/.codex/prompts/<n>.md`                          |
//! | `codex-mcp`           | a `[mcp_servers.<n>]` table of `~/.codex/config.toml` |
//! | `copilot-instructions`| `~/.copilot/copilot-instructions.md`               |
//! | `copilot-instruction` | `~/.copilot/instructions/<n>.instructions.md`      |
//! | `copilot-agent`       | `~/.copilot/agents/<n>.agent.md`                   |
//! | `copilot-skill`       | `~/.copilot/skills/<n>/`                           |
//! | `copilot-mcp`         | `mcpServers.<n>` of `~/.copilot/mcp-config.json`   |
//! | `gemini-instructions` | `~/.gemini/GEMINI.md`                              |
//! | `gemini-command`      | `~/.gemini/commands/<n>.toml`                      |
//! | `gemini-skill`        | `~/.gemini/skills/<n>/`                            |
//! | `gemini-mcp`          | `mcpServers.<n>` of `~/.gemini/settings.json`      |
//! | `agents-skill`        | `~/.agents/skills/<n>/` (Codex, Copilot, Gemini)   |
//!
//! An MCP server travels without its env and headers: each machine keeps its own.
//!
//! What Deck made from the Claude harness (`harness_render`: the "deck:
//! generated" mark, a `.deck-generated` skill, its own JSON entries and
//! TOML block) is output and never listed here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::harness_render::{
    owned_json, toml_key, MARK, SKILL_MARK, TOML_BEGIN, TOML_END, TOML_TOP_BEGIN, TOML_TOP_END,
};
use crate::harness_sync::{
    description, hash, json_of, list, mcp_public, mcp_with_private, mtime, or_failed, read_file,
    read_json_strict, read_text_strict, remove, remove_dir, skills_in, tokens_in, tokens_out,
    write_file, write_json, write_skill, Content, Obj, Read,
};
use crate::replace::Access;

pub const KINDS: &[&str] = &[
    "codex-instructions",
    "codex-prompt",
    "codex-mcp",
    "copilot-instructions",
    "copilot-instruction",
    "copilot-agent",
    "copilot-skill",
    "copilot-mcp",
    "gemini-instructions",
    "gemini-command",
    "gemini-skill",
    "gemini-mcp",
    "agents-skill",
];

/// Kinds whose name may hold `/` (a file in a subfolder).
pub fn nested(kind: &str) -> bool {
    kind == "gemini-command"
}

/// The machine's home and Deck's data folder (for what Deck made there).
#[derive(Debug, Clone)]
pub struct Home {
    pub home: PathBuf,
    pub data: PathBuf,
}

impl Home {
    fn tokens(&self) -> Vec<(&'static str, PathBuf)> {
        vec![("{{HOME}}", self.home.clone())]
    }

    /// A single file object: its path.
    fn file(&self, kind: &str, name: &str) -> Option<PathBuf> {
        let h = &self.home;
        Some(match kind {
            "codex-instructions" => h.join(".codex/AGENTS.md"),
            "codex-prompt" => h.join(".codex/prompts").join(format!("{name}.md")),
            "copilot-instructions" => h.join(".copilot/copilot-instructions.md"),
            "copilot-instruction" => h
                .join(".copilot/instructions")
                .join(format!("{name}.instructions.md")),
            "copilot-agent" => h.join(".copilot/agents").join(format!("{name}.agent.md")),
            "gemini-instructions" => h.join(".gemini/GEMINI.md"),
            "gemini-command" => h.join(".gemini/commands").join(format!("{name}.toml")),
            _ => return None,
        })
    }

    fn skill_dir(&self, kind: &str) -> Option<PathBuf> {
        let h = &self.home;
        Some(match kind {
            "copilot-skill" => h.join(".copilot/skills"),
            "gemini-skill" => h.join(".gemini/skills"),
            "agents-skill" => h.join(".agents/skills"),
            _ => return None,
        })
    }

    fn json_file(&self, kind: &str) -> Option<PathBuf> {
        let h = &self.home;
        Some(match kind {
            "copilot-mcp" => h.join(".copilot/mcp-config.json"),
            "gemini-mcp" => h.join(".gemini/settings.json"),
            _ => return None,
        })
    }

    fn codex_config(&self) -> PathBuf {
        self.home.join(".codex/config.toml")
    }
}

fn show(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn generated(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes).contains(MARK)
}

fn obj(kind: &str, name: &str, c: &Content, mtime_ms: u64, desc: Option<String>) -> Obj {
    Obj {
        id: format!("{kind}/{name}"),
        scope: String::new(),
        kind: kind.into(),
        name: name.into(),
        hash: hash(c),
        mtime_ms,
        description: desc,
    }
}

fn one_file(name: String, bytes: Vec<u8>) -> Content {
    Content::Files(BTreeMap::from([(name, bytes)]))
}

// ---- config.toml tables -----------------------------------------------------------------

/// The server a `[mcp_servers.<n>…]` header belongs to.
fn table_server(line: &str) -> Option<String> {
    let t = line.trim();
    let inner = t.strip_prefix('[')?.trim_start_matches('[');
    let rest = inner.strip_prefix("mcp_servers.")?;
    if let Some(q) = rest.strip_prefix('"') {
        let end = q.find('"')?;
        return Some(q[..end].to_string());
    }
    let end = rest.find(['.', ']']).unwrap_or(rest.len());
    let n = rest[..end].trim();
    (!n.is_empty()).then(|| n.to_string())
}

/// Every line range (`[start, end)`) of a server in the person's own part of
/// `config.toml`, Deck's own blocks left out. A server may have several:
/// its subtables can stand apart from its main table.
fn codex_ranges(text: &str) -> Vec<(String, usize, usize)> {
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    let mut current: Option<(String, usize)> = None;
    let mut managed = false;
    let mut count = 0;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        count = i + 1;
        let t = l.trim_end();
        let begins = t == TOML_BEGIN || t == TOML_TOP_BEGIN;
        if begins || (!managed && t.trim_start().starts_with('[')) {
            let server = if begins { None } else { table_server(t) };
            if current.as_ref().map(|(n, _)| n) != server.as_ref() {
                if let Some((n, s)) = current.take() {
                    out.push((n, s, i));
                }
                current = server.map(|s| (s, i));
            }
        }
        if begins {
            managed = true;
        } else if t == TOML_END || t == TOML_TOP_END {
            managed = false;
        }
    }
    if let Some((n, s)) = current {
        out.push((n, s, count));
    }
    out
}

/// Keys and subtables of a Codex MCP server that hold secrets: they stay on
/// their machine.
const CODEX_PRIVATE: &[&str] = &[
    "env",
    "http_headers",
    "env_http_headers",
    "bearer_token",
    "experimental_bearer_token",
];

/// The first segment of a dotted TOML key, unquoted, and what follows it.
fn key_head(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    for q in ['"', '\''] {
        if let Some(r) = s.strip_prefix(q) {
            if let Some(end) = r.find(q) {
                return (&r[..end], &r[end + 1..]);
            }
        }
    }
    let end = s.find(['.', '=', ']', ' ', '\t']).unwrap_or(s.len());
    (&s[..end], &s[end..])
}

/// How many brackets a TOML line leaves open, strings and comments aside.
fn open_brackets(line: &str) -> i32 {
    let (mut n, mut quote, mut escaped) = (0, None, false);
    for c in line.chars() {
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' && q == '"' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '#' => break,
                '{' | '[' => n += 1,
                '}' | ']' => n -= 1,
                _ => {}
            },
        }
    }
    n
}

/// A server's TOML split into what travels, the private lines of its main
/// table, and its private subtables.
#[derive(Default)]
struct CodexServer {
    main: String,
    tables: String,
    private_keys: String,
    private_tables: String,
}

impl CodexServer {
    fn split(block: &str) -> Self {
        let mut s = Self::default();
        let (mut in_main, mut in_private) = (true, false);
        let mut open = 0;
        for l in block.replace("\r\n", "\n").split_inclusive('\n') {
            let t = l.trim();
            if open > 0 {
                // A private value that goes on over several lines.
                open += open_brackets(t);
                s.private_keys.push_str(l);
                continue;
            }
            if table_server(t).is_some() {
                let rest = key_head(t.trim_start_matches('[')).1;
                let rest = key_head(rest.trim_start().trim_start_matches('.')).1;
                let sub = rest.trim_start().strip_prefix('.').map(|r| key_head(r).0);
                in_main = sub.is_none();
                in_private = sub.is_some_and(|k| CODEX_PRIVATE.contains(&k));
            } else if in_main {
                // A commented-out `# env = …` holds the same secrets.
                let code = t.trim_start_matches(['#', ' ']);
                let (key, rest) = key_head(code);
                if CODEX_PRIVATE.contains(&key) && rest.contains('=') {
                    if !t.starts_with('#') {
                        open = open_brackets(t).max(0);
                    }
                    s.private_keys.push_str(l);
                    continue;
                }
            }
            match (in_main, in_private) {
                (true, _) => s.main.push_str(l),
                (_, true) => s.private_tables.push_str(l),
                _ => s.tables.push_str(l),
            }
        }
        s
    }

    fn join(parts: &[&str]) -> String {
        let parts: Vec<&str> = parts
            .iter()
            .map(|p| p.trim_end())
            .filter(|p| !p.is_empty())
            .collect();
        parts.join("\n\n")
    }

    /// What travels.
    fn public(&self) -> String {
        Self::join(&[&self.main, &self.tables])
    }

    /// This server with the private part `old` has on this machine.
    fn with_private(&self, old: &Self, name: &str) -> String {
        let mut main = self.main.trim_end().to_string();
        if !old.private_keys.trim().is_empty() {
            if main.is_empty() {
                main = format!("[mcp_servers.{}]", toml_key(name));
            }
            main.push('\n');
            main.push_str(&old.private_keys);
        }
        Self::join(&[&main, &self.tables, &old.private_tables])
    }
}

/// All ranges of server `name`, put together.
fn codex_block(lines: &[&str], ranges: &[(String, usize, usize)], name: &str) -> String {
    let mut out = String::new();
    for (_, s, e) in ranges.iter().filter(|(n, _, _)| n == name) {
        out.push_str(&lines[*s..*e].concat());
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn text_out(s: &str, h: &Home) -> String {
    match tokens_out(&Value::String(s.to_string()), &h.tokens()) {
        Value::String(t) => t,
        _ => s.to_string(),
    }
}

fn text_in(s: &str, h: &Home) -> String {
    match tokens_in(&Value::String(s.to_string()), &h.tokens()) {
        Value::String(t) => t,
        _ => s.to_string(),
    }
}

// ---- reading ---------------------------------------------------------------------------

/// `// …` and `/* … */` outside of strings blanked: Gemini CLI allows them in its settings.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if c == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            end.map_or(rest.len(), |i| i + 2)
        } else if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
            continue;
        } else if rest.starts_with("/*") {
            rest = rest[2..].find("*/").map_or("", |i| &rest[i + 4..]);
            continue;
        } else {
            c.len_utf8()
        };
        out.push_str(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

/// Every object the person set up in the other clients themselves, as far as
/// they can be read.
pub fn read(h: &Home) -> Read {
    let mut failed = Vec::new();
    let mut out: Vec<(Obj, Content)> = Vec::new();
    let mut push = |kind: &str, name: &str, c: Content, m: u64, d: Option<String>| {
        out.push((obj(kind, name, &c, m, d), c));
    };
    // Single files.
    for (kind, file) in [
        ("codex-instructions", "AGENTS.md"),
        ("copilot-instructions", "copilot-instructions.md"),
        ("gemini-instructions", "GEMINI.md"),
    ] {
        let p = h.file(kind, "").unwrap_or_default();
        if let Some(b) = or_failed(read_file(&p), &mut failed) {
            if !generated(&b) {
                push(kind, file, one_file(file.into(), b), mtime(&p), None);
            }
        }
    }
    for (kind, dir, suffix, deep) in [
        ("codex-prompt", ".codex/prompts", ".md", false),
        (
            "copilot-instruction",
            ".copilot/instructions",
            ".instructions.md",
            false,
        ),
        ("copilot-agent", ".copilot/agents", ".agent.md", false),
        ("gemini-command", ".gemini/commands", ".toml", true),
    ] {
        for (rel, p) in list(&h.home.join(dir), deep, &mut failed) {
            let Some(name) = rel.strip_suffix(suffix).filter(|n| !n.is_empty()) else {
                continue;
            };
            let Some(b) = or_failed(read_file(&p), &mut failed) else {
                continue;
            };
            if generated(&b) {
                continue;
            }
            let d = description(&b);
            let file = p
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            push(kind, name, one_file(file, b), mtime(&p), d);
        }
    }
    // Skills.
    for kind in ["copilot-skill", "gemini-skill", "agents-skill"] {
        let Some(dir) = h.skill_dir(kind) else {
            continue;
        };
        let made = |skill: &Path| skill.join(SKILL_MARK).exists();
        for s in skills_in(&dir, &made, &mut failed) {
            push(
                kind,
                &s.name,
                Content::Files(s.files),
                s.mtime_ms,
                s.description,
            );
        }
    }
    // MCP servers in JSON, without the ones Deck made.
    let owned = owned_json(&h.data);
    for kind in ["copilot-mcp", "gemini-mcp"] {
        let Some(path) = h.json_file(kind) else {
            continue;
        };
        let mine = owned
            .get(&show(&path))
            .and_then(|m| m.get("mcpServers"))
            .cloned()
            .unwrap_or_default();
        let m = mtime(&path);
        let config =
            read_text_strict(&path).and_then(|text| json_of(&path, &without_comments(&text)));
        if let Some(Value::Object(servers)) = or_failed(config, &mut failed).get("mcpServers") {
            for (name, v) in servers {
                if !mine.contains(name) {
                    push(
                        kind,
                        name,
                        Content::Json(mcp_public(&tokens_out(v, &h.tokens()))),
                        m,
                        None,
                    );
                }
            }
        }
    }
    // Codex MCP tables.
    let cfg = h.codex_config();
    let text = or_failed(read_text_strict(&cfg), &mut failed);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let m = mtime(&cfg);
    let ranges = codex_ranges(&text);
    let mut names: Vec<&String> = Vec::new();
    for (n, _, _) in &ranges {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    for name in names {
        let block = CodexServer::split(&codex_block(&lines, &ranges, name)).public();
        if block.is_empty() {
            continue;
        }
        let block = format!("{block}\n");
        push(
            "codex-mcp",
            name,
            one_file(format!("{name}.toml"), text_out(&block, h).into_bytes()),
            m,
            None,
        );
    }
    Read {
        objects: out,
        failed,
    }
}

// ---- writing ---------------------------------------------------------------------------

fn the_file(c: Option<&Content>) -> crate::Result<Option<&Vec<u8>>> {
    match c {
        None => Ok(None),
        Some(Content::Files(f)) => f
            .values()
            .next()
            .map(Some)
            .ok_or_else(|| "empty object".into()),
        Some(_) => Err("this object is a file".into()),
    }
}

/// Puts one object of another client on this machine (`None` removes it).
pub fn put(h: &Home, kind: &str, name: &str, content: Option<&Content>) -> crate::Result<()> {
    if let Some(path) = h.file(kind, name) {
        return match the_file(content)? {
            None => {
                remove(&path)?;
                if nested(kind) {
                    let top = h.home.join(".gemini/commands");
                    let mut dir = path.parent().map(Path::to_path_buf);
                    while let Some(d) = dir {
                        if d == top || std::fs::remove_dir(&d).is_err() {
                            break;
                        }
                        dir = d.parent().map(Path::to_path_buf);
                    }
                }
                Ok(())
            }
            Some(b) => write_file(&path, b),
        };
    }
    if let Some(top) = h.skill_dir(kind) {
        let dir = top.join(name);
        return match content {
            None => remove_dir(&dir),
            Some(Content::Files(files)) => write_skill(&dir, files),
            Some(_) => Err("a skill is a folder".into()),
        };
    }
    if let Some(path) = h.json_file(kind) {
        if !path.is_file() && content.is_none() {
            return Ok(());
        }
        let mut m = read_json_strict(&path)?;
        let mut servers = match m.remove("mcpServers") {
            Some(Value::Object(s)) => s,
            _ => Map::new(),
        };
        match content {
            None => {
                servers.remove(name);
            }
            Some(Content::Json(v)) => {
                let v = mcp_with_private(&tokens_in(v, &h.tokens()), servers.get(name));
                servers.insert(name.to_string(), v);
            }
            Some(_) => return Err("an MCP server is JSON".into()),
        }
        if !servers.is_empty() {
            m.insert("mcpServers".into(), Value::Object(servers));
        }
        return write_json(&path, m, Access::Kept);
    }
    if kind == "codex-mcp" {
        let path = h.codex_config();
        let text = read_text_strict(&path)?;
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let ranges = codex_ranges(&text);
        // Every range of this server goes (its subtables too).
        let mut new: String = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                !ranges
                    .iter()
                    .any(|(n, s, e)| n == name && (*s..*e).contains(i))
            })
            .map(|(_, l)| *l)
            .collect();
        if let Some(b) = the_file(content)? {
            let old = CodexServer::split(&codex_block(&lines, &ranges, name));
            let block = CodexServer::split(&text_in(&String::from_utf8_lossy(b), h))
                .with_private(&old, name);
            if !new.is_empty() && !new.ends_with("\n\n") {
                new.push_str(if new.ends_with('\n') { "\n" } else { "\n\n" });
            }
            new.push_str(&block);
            new.push('\n');
        }
        if new == text || (text.is_empty() && content.is_none()) {
            return Ok(());
        }
        return write_file(&path, new.as_bytes());
    }
    Err(format!("bad object kind {kind}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn objects(h: &Home) -> Vec<(Obj, Content)> {
        let read = read(h);
        assert!(read.failed.is_empty(), "{:?}", read.failed);
        read.objects
    }
    use serde_json::json;

    fn home(tag: &str) -> Home {
        let root = std::env::temp_dir().join(format!("deck-hclients-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        Home {
            home: root.join("home"),
            data: root.join("data"),
        }
    }

    fn w(p: PathBuf, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn comments_in_the_settings_are_read_and_broken_ones_are_an_error() {
        let a = home("comments");
        let path = a.home.join(".gemini/settings.json");
        w(
            path.clone(),
            "{ // mine\n \"mcpServers\": { /* \"old\": {} */ \"own\": { \"url\": \"http://x/\\\"//\" } }\n}",
        );
        let got = objects(&a);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, Content::Json(json!({ "url": "http://x/\"//" })));
        w(path, "{ \"mcpServers\": ");
        w(a.home.join(".codex/prompts/fix.md"), "fix it");
        let read = read(&a);
        assert_eq!(read.objects.len(), 1);
        assert!(
            read.failed[0].contains("settings.json"),
            "{:?}",
            read.failed
        );
    }

    #[test]
    fn own_client_harness_travels_and_generated_files_do_not() {
        let a = home("a");
        let h = &a.home;
        let hs = h.to_string_lossy().replace('\\', "/");
        w(h.join(".codex/AGENTS.md"), "codex rules");
        w(
            h.join(".codex/prompts/fix.md"),
            "---\ndescription: Fix\n---\nfix it",
        );
        w(
            h.join(".codex/prompts/gen.md"),
            &format!("<!-- {MARK} Claude command/gen -->\nx"),
        );
        w(
            h.join(".codex/config.toml"),
            &format!(
                "{TOML_TOP_BEGIN}\nproject_doc_fallback_filenames = [\"CLAUDE.md\"]\n{TOML_TOP_END}\nmodel = \"o3\"\n\n[mcp_servers.db]\ncommand = \"{hs}/bin/db\"\n\n[mcp_servers.db.env]\nA = \"1\"\n\n[profiles.x]\nmodel = \"y\"\n\n{TOML_BEGIN}\n[mcp_servers.gh]\ncommand = \"gh\"\n{TOML_END}\n"
            ),
        );
        w(
            h.join(".agents/skills/mine/SKILL.md"),
            "---\ndescription: Mine\n---\n",
        );
        w(h.join(".agents/skills/made/SKILL.md"), "x");
        w(h.join(".agents/skills/made/.deck-generated"), "x");
        w(
            h.join(".gemini/commands/git/sync.toml"),
            "prompt = \"sync\"\n",
        );
        w(
            h.join(".gemini/settings.json"),
            &json!({"theme": "x", "mcpServers": {"own": {"command": "own"}, "gh": {"command": "gh"}}}).to_string(),
        );
        w(
            a.data.join("generated.json"),
            &json!({"json": {show(&h.join(".gemini/settings.json")): {"mcpServers": ["gh"]}}})
                .to_string(),
        );

        let got = objects(&a);
        let mut ids: Vec<&str> = got.iter().map(|(o, _)| o.id.as_str()).collect();
        ids.sort();
        assert_eq!(
            ids,
            vec![
                "agents-skill/mine",
                "codex-instructions/AGENTS.md",
                "codex-mcp/db",
                "codex-prompt/fix",
                "gemini-command/git/sync",
                "gemini-mcp/own"
            ]
        );
        let db = got.iter().find(|(o, _)| o.id == "codex-mcp/db").unwrap();
        let Content::Files(f) = &db.1 else { panic!() };
        let t = String::from_utf8_lossy(&f["db.toml"]).to_string();
        assert!(t.contains("{{HOME}}/bin/db") && !t.contains("env") && !t.contains("profiles"));

        // Onto another machine: same objects, same hashes, paths of that home.
        let b = home("b");
        w(b.home.join(".codex/config.toml"), "model = \"o4\"\n");
        for (o, c) in &got {
            let (kind, name) = o.id.split_once('/').unwrap();
            put(&b, kind, name, Some(c)).unwrap();
        }
        let mut hb: Vec<(String, String)> = objects(&b)
            .into_iter()
            .map(|(o, _)| (o.id, o.hash))
            .collect();
        let mut ha: Vec<(String, String)> = got
            .iter()
            .map(|(o, _)| (o.id.clone(), o.hash.clone()))
            .collect();
        ha.sort();
        hb.sort();
        assert_eq!(ha, hb);
        let cfg = std::fs::read_to_string(b.home.join(".codex/config.toml")).unwrap();
        let bs = b.home.to_string_lossy().replace('\\', "/");
        assert!(cfg.starts_with("model = \"o4\"") && cfg.contains(&format!("{bs}/bin/db")));

        // An unreadable config is never overwritten.
        let c = home("c");
        std::fs::create_dir_all(c.home.join(".codex")).unwrap();
        std::fs::write(c.home.join(".codex/config.toml"), [0xff, 0xfe, b'x']).unwrap();
        assert!(put(&c, "codex-mcp", "db", Some(&db.1)).is_err());
        assert_eq!(
            std::fs::read(c.home.join(".codex/config.toml")).unwrap(),
            [0xff, 0xfe, b'x']
        );

        // Changed and removed.
        let Content::Files(mut f2) = db.1.clone() else {
            panic!()
        };
        f2.insert(
            "db.toml".into(),
            b"[mcp_servers.db]\ncommand = \"db2\"\n".to_vec(),
        );
        put(&b, "codex-mcp", "db", Some(&Content::Files(f2))).unwrap();
        let cfg = std::fs::read_to_string(b.home.join(".codex/config.toml")).unwrap();
        assert!(cfg.contains("db2") && !cfg.contains("env"));
        put(&b, "codex-mcp", "db", None).unwrap();
        put(&b, "gemini-command", "git/sync", None).unwrap();
        put(&b, "gemini-mcp", "own", None).unwrap();
        let cfg = std::fs::read_to_string(b.home.join(".codex/config.toml")).unwrap();
        assert!(!cfg.contains("mcp_servers") && cfg.contains("model"));
        assert!(!b.home.join(".gemini/commands/git").exists());
    }

    #[test]
    fn codex_private_part_stays_on_its_machine() {
        let a = home("pa");
        let b = home("pb");
        w(
            a.home.join(".codex/config.toml"),
            "[mcp_servers.db]\ncommand = \"db\"\nbearer_token = \"s1\"\n# env = { K = \"s1\" }\nargs = [\"a\"]\n\n[mcp_servers.db.env]\n# s1\nA = \"s1\"\n\n[mcp_servers.db.tools.x]\non = true\n\n[other]\nk = 1\n\n[mcp_servers.db.http_headers]\nH = \"s1\"\n",
        );
        let theirs = "model = \"o4\"\n\n[mcp_servers.db]\nenv = {\n  A = \"s2}\",\n}\n\"http_headers\".H = \"s2\"\ncommand = \"db\"\nargs = [\"a\"]\n\n[mcp_servers.\"db\".tools.x]\non = true\n\n[mcp_servers.db.env_http_headers]\nB = \"s2\"\n";
        w(b.home.join(".codex/config.toml"), theirs);
        let text = |h: &Home| {
            let got = objects(h);
            assert_eq!(got.len(), 1);
            let Content::Files(f) = &got[0].1 else {
                panic!()
            };
            String::from_utf8_lossy(&f["db.toml"]).to_string()
        };
        let want = "[mcp_servers.db]\ncommand = \"db\"\nargs = [\"a\"]\n\n[mcp_servers.db.tools.x]\non = true\n";
        assert_eq!(text(&a), want);
        assert_eq!(text(&b).replace('"', ""), want.replace('"', ""));

        put(&b, "codex-mcp", "db", Some(&objects(&a)[0].1)).unwrap();
        assert_eq!(objects(&a)[0].0.hash, objects(&b)[0].0.hash);
        let cfg = std::fs::read_to_string(b.home.join(".codex/config.toml")).unwrap();
        for kept in [
            "env = {\n  A = \"s2}\",\n}\n",
            "\"http_headers\".H = \"s2\"",
            "[mcp_servers.db.env_http_headers]\nB = \"s2\"",
        ] {
            assert_eq!(cfg.matches(kept).count(), 1, "{cfg}");
        }
        assert!(cfg.starts_with("model") && !cfg.contains("s1"));
        // Putting the same again changes nothing.
        put(&b, "codex-mcp", "db", Some(&objects(&a)[0].1)).unwrap();
        assert_eq!(
            std::fs::read_to_string(b.home.join(".codex/config.toml")).unwrap(),
            cfg
        );

        // JSON clients.
        w(
            a.home.join(".gemini/settings.json"),
            &json!({"mcpServers": {"g": {"command": "g2", "env": {"A": "s1"}}}}).to_string(),
        );
        w(
            b.home.join(".gemini/settings.json"),
            &json!({"mcpServers": {"g": {"command": "g", "env": {"A": "s2"}}}}).to_string(),
        );
        let g = objects(&a)
            .into_iter()
            .find(|(o, _)| o.kind == "gemini-mcp")
            .unwrap();
        put(&b, "gemini-mcp", "g", Some(&g.1)).unwrap();
        assert_eq!(
            read_json_strict(&b.home.join(".gemini/settings.json")).unwrap()["mcpServers"]["g"],
            json!({"command": "g2", "env": {"A": "s2"}})
        );
    }
}
