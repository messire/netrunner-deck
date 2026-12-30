//! HARNESS › SYNC, other clients: the personal Claude harness is the one
//! source; Codex, Copilot CLI and Gemini CLI get files made from it, only
//! where the client is installed (its home folder exists) and only for what
//! the client can use. Nothing here is compared or synced: these files are
//! output, made again after every sync or on request.
//!
//! | object       | Codex                   | Copilot CLI                         | Gemini CLI                 |
//! |--------------|-------------------------|-------------------------------------|----------------------------|
//! | instructions | `~/.codex/AGENTS.md`    | `~/.copilot/copilot-instructions.md`| `~/.gemini/GEMINI.md`      |
//! | skill        | `~/.agents/skills/<n>` (one copy, read by all three)                                       |
//! | agent        | —                       | `~/.copilot/agents/<n>.agent.md`    | —                          |
//! | command      | `~/.codex/prompts/<n>.md` | —                                 | `~/.gemini/commands/<n>.toml` |
//! | rule         | —                       | `~/.copilot/instructions/<n>.instructions.md` | —                |
//! | mcp          | `~/.codex/config.toml`  | `~/.copilot/mcp-config.json`        | `~/.gemini/settings.json`  |
//! | hook, setting| —                       | —                                   | —                          |
//!
//! Repository harnesses need no copies: Copilot reads `CLAUDE.md`,
//! `.claude/skills` and `.mcp.json` itself; Codex and Gemini are told once
//! to read `CLAUDE.md` too (`project_doc_fallback_filenames`, `context.fileName`).
//!
//! Ownership: a file made here carries a "deck: generated" mark (a skill
//! folder, a `.deck-generated` file), and the list of what was made is kept
//! in `<data>/generated.json`. A file without the mark is the person's own and
//! is never overwritten or removed; a JSON entry or TOML table of the same
//! name that was not made here is left alone too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::harness_sync::{objects_in, read_text_strict, tokens_in, Content, Places, Scope};

pub(crate) const MARK: &str = "deck: generated from";
pub(crate) const SKILL_MARK: &str = ".deck-generated";
pub(crate) const TOML_TOP_BEGIN: &str = "# >>> deck harness (generated, top) >>>";
pub(crate) const TOML_TOP_END: &str = "# <<< deck harness (generated, top) <<<";
pub(crate) const TOML_BEGIN: &str = "# >>> deck harness (generated) >>>";
pub(crate) const TOML_END: &str = "# <<< deck harness (generated) <<<";

pub const CLIENTS: &[(&str, &str)] = &[
    ("codex", ".codex"),
    ("copilot", ".copilot"),
    ("gemini", ".gemini"),
];

/// The other clients installed on this machine.
pub fn installed(home: &Path) -> Vec<&'static str> {
    CLIENTS
        .iter()
        .filter(|(_, dir)| home.join(dir).is_dir())
        .map(|(n, _)| *n)
        .collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    files: BTreeSet<String>,
    #[serde(default)]
    dirs: BTreeSet<String>,
    /// file → map pointer (`mcpServers`, `context`) → entry names made here
    #[serde(default)]
    json: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub clients: Vec<&'static str>,
    pub written: Vec<String>,
    pub removed: Vec<String>,
    pub skipped: Vec<Skip>,
}

#[derive(Debug, Serialize)]
pub struct Skip {
    pub path: String,
    pub why: String,
}

/// `~/.codex/config.toml`: its path, top-level keys and tables (name, text).
type CodexPlan = (PathBuf, Vec<(String, String)>, Vec<(String, String)>);

/// Everything wanted on this machine now.
#[derive(Default)]
struct Plan {
    files: BTreeMap<PathBuf, Vec<u8>>,
    dirs: BTreeMap<PathBuf, BTreeMap<String, Vec<u8>>>,
    /// file → pointer → name → value
    json: BTreeMap<PathBuf, BTreeMap<String, BTreeMap<String, Value>>>,
    /// `~/.codex/config.toml`: top-level keys, tables
    toml: Option<CodexPlan>,
}

// ---- text helpers ------------------------------------------------------------------

fn flat(name: &str) -> String {
    name.replace('/', "-")
}

fn md_mark(id: &str) -> String {
    format!("<!-- {MARK} Claude {id}; edit that instead -->\n")
}

/// `---` frontmatter lines and the body; no frontmatter → `(None, text)`.
fn split(text: &str) -> (Option<&str>, &str) {
    match crate::harness::split_frontmatter(text) {
        Some((fm, body)) => (Some(fm), body),
        None => (None, text),
    }
}

/// The mark goes after the frontmatter (clients read the frontmatter first).
fn marked(text: &str, id: &str) -> String {
    let text = text.replace("\r\n", "\n");
    match split(&text) {
        (Some(fm), body) => format!("---\n{fm}\n---\n{}{body}", md_mark(id)),
        (None, body) => format!("{}{body}", md_mark(id)),
    }
}

fn fm_value(fm: &str, key: &str) -> Option<String> {
    let line = fm.lines().find(|l| l.starts_with(&format!("{key}:")))?;
    let v = line[key.len() + 1..]
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string();
    (!v.is_empty()).then_some(v)
}

fn yaml_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// Codex and Gemini need `name` and `description` in `SKILL.md`.
fn skill_md(text: &str, name: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let (fm, body) = split(&text);
    let fm = fm.unwrap_or("");
    let mut lines: Vec<String> = Vec::new();
    if fm_value(fm, "name").is_none() {
        lines.push(format!("name: {}", yaml_str(name)));
    }
    if fm_value(fm, "description").is_none() {
        lines.push(format!("description: {}", yaml_str(name)));
    }
    lines.extend(fm.lines().filter(|l| !l.is_empty()).map(str::to_string));
    format!("---\n{}\n---\n{body}", lines.join("\n"))
}

/// Copilot agent: only `name` and `description` mean the same there.
fn agent_md(text: &str, name: &str, id: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let (fm, body) = split(&text);
    let fm = fm.unwrap_or("");
    let n = fm_value(fm, "name").unwrap_or_else(|| flat(name));
    let mut out = format!("---\nname: {}\n", yaml_str(&n));
    if let Some(d) = fm_value(fm, "description") {
        out.push_str(&format!("description: {}\n", yaml_str(&d)));
    }
    format!("{out}---\n{}{body}", md_mark(id))
}

/// Claude rule `paths:` → Copilot `applyTo:`.
fn rule_md(text: &str, id: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let (fm, body) = split(&text);
    let mut globs: Vec<String> = Vec::new();
    if let Some(fm) = fm {
        let mut lines = fm.lines().peekable();
        while let Some(l) = lines.next() {
            if let Some(v) = l.strip_prefix("paths:") {
                let v = v.trim().trim_start_matches('[').trim_end_matches(']');
                globs.extend(
                    v.split(',')
                        .map(|g| g.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                        .filter(|g| !g.is_empty()),
                );
                while let Some(n) = lines.peek() {
                    let Some(item) = n.trim_start().strip_prefix("- ") else {
                        break;
                    };
                    globs.push(
                        item.trim()
                            .trim_matches(|c| c == '"' || c == '\'')
                            .to_string(),
                    );
                    lines.next();
                }
            }
        }
    }
    let apply = if globs.is_empty() {
        "**".to_string()
    } else {
        globs.join(",")
    };
    format!(
        "---\napplyTo: {}\n---\n{}{body}",
        yaml_str(&apply),
        md_mark(id)
    )
}

pub(crate) fn toml_key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        k.to_string()
    } else {
        yaml_str(k)
    }
}

/// A JSON value as a TOML value (`None` for null).
fn toml_value(v: &Value) -> Option<String> {
    Some(match v {
        Value::Null => return None,
        Value::String(s) => yaml_str(s),
        Value::Bool(_) | Value::Number(_) => v.to_string(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter()
                .filter_map(toml_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(m) => format!(
            "{{ {} }}",
            m.iter()
                .filter_map(|(k, x)| toml_value(x).map(|x| format!("{} = {x}", toml_key(k))))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// Gemini command: `$ARGUMENTS` is `{{args}}` there.
fn gemini_command(text: &str, id: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let (fm, body) = split(&text);
    let mut out = format!("# {MARK} Claude {id}; edit that instead\n");
    if let Some(d) = fm.and_then(|f| fm_value(f, "description")) {
        out.push_str(&format!("description = {}\n", yaml_str(&d)));
    }
    let body = body
        .replace("$ARGUMENTS", "{{args}}")
        .replace('\\', "\\\\")
        .replace("\"\"\"", "\"\"\\\"");
    out.push_str(&format!("prompt = \"\"\"\n{body}\"\"\"\n"));
    out
}

fn server_type(v: &Value) -> &str {
    match v.get("type").and_then(Value::as_str) {
        Some(t) => t,
        None if v.get("url").is_some() => "http",
        None => "stdio",
    }
}

fn pick(v: &Value, keys: &[(&str, &str)]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|(from, to)| v.get(*from).map(|x| (to.to_string(), x.clone())))
        .collect()
}

fn copilot_server(v: &Value) -> Value {
    let t = server_type(v);
    let mut m = if t == "stdio" {
        let mut m = pick(
            v,
            &[
                ("command", "command"),
                ("args", "args"),
                ("env", "env"),
                ("cwd", "cwd"),
            ],
        );
        m.insert("type".into(), json!("local"));
        m
    } else {
        let mut m = pick(v, &[("url", "url"), ("headers", "headers")]);
        m.insert("type".into(), json!(t));
        m
    };
    m.insert("tools".into(), json!(["*"]));
    Value::Object(m)
}

fn gemini_server(v: &Value) -> Value {
    Value::Object(match server_type(v) {
        "stdio" => pick(
            v,
            &[
                ("command", "command"),
                ("args", "args"),
                ("env", "env"),
                ("cwd", "cwd"),
            ],
        ),
        "sse" => pick(v, &[("url", "url"), ("headers", "headers")]),
        _ => pick(v, &[("url", "httpUrl"), ("headers", "headers")]),
    })
}

fn codex_server(name: &str, v: &Value) -> String {
    let m = if server_type(v) == "stdio" {
        pick(
            v,
            &[
                ("command", "command"),
                ("args", "args"),
                ("env", "env"),
                ("cwd", "cwd"),
            ],
        )
    } else {
        pick(v, &[("url", "url"), ("headers", "http_headers")])
    };
    let mut out = format!("[mcp_servers.{}]\n", toml_key(name));
    for (k, x) in &m {
        if let Some(x) = toml_value(x) {
            out.push_str(&format!("{k} = {x}\n"));
        }
    }
    out
}

// ---- what is wanted ----------------------------------------------------------------------

fn plan(pl: &Places, clients: &[&str]) -> crate::Result<Plan> {
    let mut p = Plan::default();
    let has = |c: &str| clients.contains(&c);
    let h = &pl.home;
    let sc = Scope::personal(pl);
    let mut codex_tables: Vec<(String, String)> = Vec::new();
    for (o, c) in objects_in(&sc)? {
        let one = match &c {
            Content::Files(f) => f
                .values()
                .next()
                .map(|b| String::from_utf8_lossy(b).to_string()),
            Content::Json(_) => None,
        };
        match (o.kind.as_str(), &c) {
            ("instructions", _) => {
                let Some(t) = one else { continue };
                let text = marked(&t, &o.id).into_bytes();
                for (client, path) in [
                    ("codex", ".codex/AGENTS.md"),
                    ("copilot", ".copilot/copilot-instructions.md"),
                    ("gemini", ".gemini/GEMINI.md"),
                ] {
                    if has(client) {
                        p.files.insert(h.join(path), text.clone());
                    }
                }
            }
            ("skill", Content::Files(files)) if !clients.is_empty() => {
                let mut files = files.clone();
                if let Some(md) = files.get("SKILL.md") {
                    let md = skill_md(&String::from_utf8_lossy(md), &o.name);
                    files.insert("SKILL.md".into(), md.into_bytes());
                }
                files.insert(
                    SKILL_MARK.into(),
                    format!("{MARK} Claude {}; edit that instead\n", o.id).into_bytes(),
                );
                p.dirs.insert(h.join(".agents/skills").join(&o.name), files);
            }
            ("agent", _) if has("copilot") => {
                let Some(t) = one else { continue };
                p.files.insert(
                    h.join(".copilot/agents")
                        .join(format!("{}.agent.md", flat(&o.name))),
                    agent_md(&t, &o.name, &o.id).into_bytes(),
                );
            }
            ("rule", _) if has("copilot") => {
                let Some(t) = one else { continue };
                p.files.insert(
                    h.join(".copilot/instructions")
                        .join(format!("{}.instructions.md", flat(&o.name))),
                    rule_md(&t, &o.id).into_bytes(),
                );
            }
            ("command", _) => {
                let Some(t) = one else { continue };
                if has("codex") {
                    p.files.insert(
                        h.join(".codex/prompts")
                            .join(format!("{}.md", flat(&o.name))),
                        marked(&t, &o.id).into_bytes(),
                    );
                }
                if has("gemini") {
                    p.files.insert(
                        h.join(".gemini/commands").join(format!("{}.toml", o.name)),
                        gemini_command(&t, &o.id).into_bytes(),
                    );
                }
            }
            ("mcp", Content::Json(v)) => {
                let v = tokens_in(v, &sc.tokens);
                if has("copilot") {
                    p.json
                        .entry(h.join(".copilot/mcp-config.json"))
                        .or_default()
                        .entry("mcpServers".into())
                        .or_default()
                        .insert(o.name.clone(), copilot_server(&v));
                }
                if has("gemini") {
                    p.json
                        .entry(h.join(".gemini/settings.json"))
                        .or_default()
                        .entry("mcpServers".into())
                        .or_default()
                        .insert(o.name.clone(), gemini_server(&v));
                }
                if has("codex") {
                    codex_tables.push((o.name.clone(), codex_server(&o.name, &v)));
                }
            }
            _ => {}
        }
    }
    // Repository CLAUDE.md for the two that do not read it by themselves.
    if has("gemini") {
        p.json
            .entry(h.join(".gemini/settings.json"))
            .or_default()
            .entry("context".into())
            .or_default()
            .insert(
                "fileName".into(),
                json!(["GEMINI.md", "AGENTS.md", "CLAUDE.md"]),
            );
    }
    if has("codex") {
        p.toml = Some((
            h.join(".codex/config.toml"),
            vec![(
                "project_doc_fallback_filenames".into(),
                "project_doc_fallback_filenames = [\"CLAUDE.md\"]\n".into(),
            )],
            codex_tables,
        ));
    }
    Ok(p)
}

// ---- making it so --------------------------------------------------------------------------

fn show(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn ours(path: &Path) -> bool {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).contains(MARK))
        .unwrap_or(false)
}

fn write(path: &Path, bytes: &[u8]) -> crate::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Removes emptied folders up to (not including) the client's own folder.
fn prune(path: &Path, home: &Path) {
    let mut dir = path.parent().map(Path::to_path_buf);
    while let Some(d) = dir {
        if d.parent() == Some(home) || d == home || std::fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
}

fn files_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            if p.is_dir() {
                walk(&p, &format!("{prefix}{name}/"), out);
            } else if let Ok(b) = std::fs::read(&p) {
                out.insert(format!("{prefix}{name}"), b);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out);
    out
}

/// Strips the managed blocks; returns the rest.
fn strip_block(text: &str, begin: &str, end: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        let l = line.trim_end();
        if l == begin {
            inside = true;
        } else if l == end {
            inside = false;
        } else if !inside {
            out.push_str(line);
        }
    }
    out
}

fn codex_config(
    path: &Path,
    top: &[(String, String)],
    tables: &[(String, String)],
    rep: &mut Report,
) -> crate::Result<()> {
    let old = read_text_strict(path)?;
    let rest = strip_block(
        &strip_block(&old, TOML_TOP_BEGIN, TOML_TOP_END),
        TOML_BEGIN,
        TOML_END,
    );
    // The person's own keys and tables win.
    let first_table = rest
        .lines()
        .position(|l| l.trim_start().starts_with('['))
        .unwrap_or(usize::MAX);
    let own_key = |k: &str| {
        rest.lines().take(first_table).any(|l| {
            l.trim_start().starts_with(&format!("{k} "))
                || l.trim_start().starts_with(&format!("{k}="))
        })
    };
    let own_table = |n: &str| {
        let h1 = format!("[mcp_servers.{}]", toml_key(n));
        let h2 = format!("[mcp_servers.{}]", yaml_str(n));
        rest.lines().any(|l| l.trim() == h1 || l.trim() == h2)
    };
    let mut top_text = String::new();
    for (k, t) in top {
        if own_key(k) {
            rep.skipped.push(Skip {
                path: format!("{} ({k})", show(path)),
                why: "set by hand".into(),
            });
        } else {
            top_text.push_str(t);
        }
    }
    let mut tail = String::new();
    for (n, t) in tables {
        if own_table(n) {
            rep.skipped.push(Skip {
                path: format!("{} (mcp_servers.{n})", show(path)),
                why: "set by hand".into(),
            });
        } else {
            tail.push('\n');
            tail.push_str(t);
        }
    }
    let mut new = String::new();
    if !top_text.is_empty() {
        new.push_str(&format!("{TOML_TOP_BEGIN}\n{top_text}{TOML_TOP_END}\n"));
    }
    new.push_str(rest.trim_end_matches('\n'));
    if !rest.trim().is_empty() {
        new.push('\n');
    }
    if !tail.is_empty() {
        new.push_str(&format!("\n{TOML_BEGIN}{tail}{TOML_END}\n"));
    }
    if new != old && !(old.is_empty() && new.trim().is_empty()) {
        write(path, new.as_bytes())?;
        rep.written.push(show(path));
    }
    Ok(())
}

fn json_file(
    path: &Path,
    want: &BTreeMap<String, BTreeMap<String, Value>>,
    owned: &BTreeMap<String, BTreeSet<String>>,
    rep: &mut Report,
) -> crate::Result<BTreeMap<String, BTreeSet<String>>> {
    let mut now_owned: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut root = if text.trim().is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(m)) => m,
            _ => {
                rep.skipped.push(Skip {
                    path: show(path),
                    why: "not plain JSON, left as it is".into(),
                });
                return Ok(owned.clone());
            }
        }
    };
    let before = root.clone();
    let pointers: BTreeSet<&String> = want.keys().chain(owned.keys()).collect();
    for ptr in pointers {
        let mine = owned.get(ptr).cloned().unwrap_or_default();
        let entries = want.get(ptr).cloned().unwrap_or_default();
        let mut map = match root.remove(ptr.as_str()) {
            Some(Value::Object(m)) => m,
            Some(other) => {
                root.insert(ptr.clone(), other);
                continue;
            }
            None => Map::new(),
        };
        for gone in mine.iter().filter(|n| !entries.contains_key(*n)) {
            map.remove(gone);
        }
        let set = now_owned.entry(ptr.clone()).or_default();
        for (name, v) in entries {
            if map.contains_key(&name) && !mine.contains(&name) {
                rep.skipped.push(Skip {
                    path: format!("{} ({ptr}.{name})", show(path)),
                    why: "set by hand".into(),
                });
                continue;
            }
            map.insert(name.clone(), v);
            set.insert(name);
        }
        if !map.is_empty() {
            root.insert(ptr.clone(), Value::Object(map));
        }
    }
    if root != before {
        let t = serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())?;
        write(path, format!("{t}\n").as_bytes())?;
        rep.written.push(show(path));
    }
    now_owned.retain(|_, s| !s.is_empty());
    Ok(now_owned)
}

/// What Deck made in JSON files: file (`/` path) → pointer → entry names.
pub(crate) fn owned_json(data: &Path) -> BTreeMap<String, BTreeMap<String, BTreeSet<String>>> {
    std::fs::read_to_string(data.join("generated.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<State>(&t).ok())
        .map(|s| s.json)
        .unwrap_or_default()
}

/// Makes the other clients' files of this machine again.
pub fn render(pl: &Places) -> crate::Result<Report> {
    let clients = installed(&pl.home);
    let state_path = pl.data.join("generated.json");
    let old: State = std::fs::read_to_string(&state_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    // All that is read comes before the first write: what cannot be read is not gone.
    let p = plan(pl, &clients)?;
    let mut rep = Report {
        clients: clients.clone(),
        ..Report::default()
    };
    let mut st = State::default();

    for (path, bytes) in &p.files {
        let key = show(path);
        if path.exists() && !old.files.contains(&key) && !ours(path) {
            rep.skipped.push(Skip {
                path: key,
                why: "the person's own file".into(),
            });
            continue;
        }
        if std::fs::read(path).ok().as_deref() != Some(bytes.as_slice()) {
            write(path, bytes)?;
            rep.written.push(key.clone());
        }
        st.files.insert(key);
    }
    for key in old.files.iter().filter(|k| !st.files.contains(*k)) {
        let path = PathBuf::from(key);
        if path.exists() && ours(&path) && !p.files.contains_key(&path) {
            let _ = std::fs::remove_file(&path);
            prune(&path, &pl.home);
            rep.removed.push(key.clone());
        }
    }

    for (dir, files) in &p.dirs {
        let key = show(dir);
        if dir.exists() && !dir.join(SKILL_MARK).is_file() {
            rep.skipped.push(Skip {
                path: key,
                why: "the person's own skill".into(),
            });
            continue;
        }
        let have = files_of(dir);
        if &have != files {
            for old_file in have.keys().filter(|k| !files.contains_key(*k)) {
                let _ = std::fs::remove_file(dir.join(old_file));
            }
            for (rel, b) in files {
                if have.get(rel) != Some(b) {
                    write(&dir.join(rel), b)?;
                }
            }
            rep.written.push(key.clone());
        }
        st.dirs.insert(key);
    }
    for key in old.dirs.iter().filter(|k| !st.dirs.contains(*k)) {
        let dir = PathBuf::from(key);
        if dir.join(SKILL_MARK).is_file() && !p.dirs.contains_key(&dir) {
            let _ = std::fs::remove_dir_all(&dir);
            rep.removed.push(key.clone());
        }
    }

    let files: BTreeSet<PathBuf> = p
        .json
        .keys()
        .cloned()
        .chain(old.json.keys().map(PathBuf::from))
        .collect();
    for path in files {
        let key = show(&path);
        let want = p.json.get(&path).cloned().unwrap_or_default();
        let owned = old.json.get(&key).cloned().unwrap_or_default();
        if want.is_empty() && !path.exists() {
            continue;
        }
        let now = json_file(&path, &want, &owned, &mut rep)?;
        if !now.is_empty() {
            st.json.insert(key, now);
        }
    }

    match &p.toml {
        Some((path, top, tables)) => codex_config(path, top, tables, &mut rep)?,
        None => {
            let path = pl.home.join(".codex/config.toml");
            if path.is_file() {
                codex_config(&path, &[], &[], &mut rep)?;
            }
        }
    }

    let text = serde_json::to_string_pretty(&st).map_err(|e| e.to_string())?;
    write(&state_path, text.as_bytes())?;
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(tag: &str) -> Places {
        let root = std::env::temp_dir().join(format!("deck-hrender-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        Places {
            claude_home: home.join(".claude"),
            global_config: home.join(".claude.json"),
            home,
            data: root.join("data"),
        }
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn a_source_that_cannot_be_read_changes_nothing() {
        let pl = places("broken");
        let h = pl.home.clone();
        std::fs::create_dir_all(h.join(".gemini")).unwrap();
        std::fs::write(pl.claude_home.join("CLAUDE.md"), "# me").unwrap();
        let servers = json!({"mcpServers": {"gh": {"command": "gh"}}}).to_string();
        std::fs::write(&pl.global_config, &servers).unwrap();
        render(&pl).unwrap();
        let made = || [".gemini/settings.json", ".gemini/GEMINI.md"].map(|f| read(&h.join(f)));
        let before = made();
        assert!(before[0].contains("\"gh\""));

        std::fs::write(pl.claude_home.join("CLAUDE.md"), "# new").unwrap();
        std::fs::write(&pl.global_config, format!("{servers},")).unwrap();
        let err = render(&pl).unwrap_err();
        assert!(err.contains(".claude.json"), "{err}");
        assert_eq!(made(), before);
        std::fs::write(&pl.global_config, &servers).unwrap();
        render(&pl).unwrap();
        assert!(made()[1].contains("# new"));
    }

    #[test]
    fn renders_only_for_installed_clients_and_respects_own_files() {
        let pl = places("a");
        let h = pl.home.clone();
        let ch = &pl.claude_home;
        std::fs::write(ch.join("CLAUDE.md"), "# me\r\n").unwrap();
        std::fs::create_dir_all(ch.join("skills/review")).unwrap();
        std::fs::write(
            ch.join("skills/review/SKILL.md"),
            "---\ndescription: Review\n---\nbody\n",
        )
        .unwrap();
        std::fs::create_dir_all(ch.join("commands/git")).unwrap();
        std::fs::write(
            ch.join("commands/git/sync.md"),
            "---\ndescription: Sync\n---\nsync $ARGUMENTS \"\"\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(ch.join("agents")).unwrap();
        std::fs::write(
            ch.join("agents/rev.md"),
            "---\nname: rev\ndescription: Reviewer\ntools: Read\n---\nYou review.\n",
        )
        .unwrap();
        std::fs::create_dir_all(ch.join("rules")).unwrap();
        std::fs::write(
            ch.join("rules/ts.md"),
            "---\npaths:\n  - \"src/**/*.ts\"\n---\nUse strict.\n",
        )
        .unwrap();
        let home = h.to_string_lossy().replace('\\', "/");
        std::fs::write(
            &pl.global_config,
            json!({"mcpServers": {"gh": {"command": format!("{home}/bin/gh"), "args": ["mcp"], "env": {"A": "1"}}, "web": {"type": "http", "url": "https://x"}}}).to_string(),
        )
        .unwrap();

        // Nothing installed: nothing written.
        let r = render(&pl).unwrap();
        assert!(r.written.is_empty(), "{:?}", r.written);

        std::fs::create_dir_all(h.join(".codex")).unwrap();
        std::fs::create_dir_all(h.join(".gemini")).unwrap();
        std::fs::create_dir_all(h.join(".copilot")).unwrap();
        std::fs::write(
            h.join(".codex/config.toml"),
            "model = \"o3\"\n\n[mcp_servers.web]\nurl = \"mine\"\n",
        )
        .unwrap();
        std::fs::write(h.join(".gemini/GEMINI.md"), "my own").unwrap();
        std::fs::write(h.join(".gemini/settings.json"), "{\"theme\": \"x\"}").unwrap();
        let r = render(&pl).unwrap();
        assert_eq!(r.clients, vec!["codex", "copilot", "gemini"]);

        assert!(read(&h.join(".codex/AGENTS.md")).contains("# me"));
        assert_eq!(read(&h.join(".gemini/GEMINI.md")), "my own");
        assert!(r
            .skipped
            .iter()
            .any(|s| s.path.ends_with(".gemini/GEMINI.md")));
        let skill = read(&h.join(".agents/skills/review/SKILL.md"));
        assert!(skill.starts_with("---\nname: \"review\"\ndescription: Review\n---\nbody"));
        assert!(h.join(".agents/skills/review/.deck-generated").is_file());
        let toml = read(&h.join(".gemini/commands/git/sync.toml"));
        assert!(toml.contains("description = \"Sync\"") && toml.contains("sync {{args}} \"\"\\\""));
        assert!(read(&h.join(".codex/prompts/git-sync.md")).contains("sync $ARGUMENTS"));
        let agent = read(&h.join(".copilot/agents/rev.agent.md"));
        assert!(agent.contains("description: \"Reviewer\"") && !agent.contains("tools"));
        assert!(read(&h.join(".copilot/instructions/ts.instructions.md"))
            .starts_with("---\napplyTo: \"src/**/*.ts\""));
        let cfg = read(&h.join(".codex/config.toml"));
        assert!(cfg.starts_with(TOML_TOP_BEGIN));
        assert!(cfg.contains("model = \"o3\"") && cfg.contains("[mcp_servers.gh]"));
        assert!(cfg.contains(&format!("command = \"{home}/bin/gh\"")));
        assert_eq!(cfg.matches("[mcp_servers.web]").count(), 1);
        let gem: Value = serde_json::from_str(&read(&h.join(".gemini/settings.json"))).unwrap();
        assert_eq!(gem["theme"], "x");
        assert_eq!(gem["mcpServers"]["web"]["httpUrl"], "https://x");
        assert_eq!(gem["context"]["fileName"][2], "CLAUDE.md");
        let cop: Value = serde_json::from_str(&read(&h.join(".copilot/mcp-config.json"))).unwrap();
        assert_eq!(cop["mcpServers"]["gh"]["type"], "local");

        // Second run changes nothing.
        let r2 = render(&pl).unwrap();
        assert!(r2.written.is_empty(), "{:?}", r2.written);

        // Removed in Claude → removed from the others; own things stay.
        std::fs::remove_dir_all(ch.join("skills/review")).unwrap();
        std::fs::remove_file(ch.join("commands/git/sync.md")).unwrap();
        std::fs::write(&pl.global_config, json!({"mcpServers": {}}).to_string()).unwrap();
        let r3 = render(&pl).unwrap();
        assert!(!h.join(".agents/skills/review").exists());
        assert!(!h.join(".gemini/commands/git").exists());
        assert!(!h.join(".codex/prompts/git-sync.md").exists());
        assert!(!r3.removed.is_empty());
        let cfg = read(&h.join(".codex/config.toml"));
        assert!(!cfg.contains("[mcp_servers.gh]") && cfg.contains("url = \"mine\""));
        let gem: Value = serde_json::from_str(&read(&h.join(".gemini/settings.json"))).unwrap();
        assert!(gem.get("mcpServers").is_none() && gem["theme"] == "x");
    }
}
