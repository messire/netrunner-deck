//! HARNESS › SYNC: the personal harness of this machine (`~/.claude` and
//! the user-scope MCP servers) as objects with a content hash, and the
//! hashes both machines had when they last agreed (the base), so that a
//! comparison with another machine can tell "changed here" from "changed
//! there" from "both changed".
//!
//! An object is one thing a person edits on its own: the instructions
//! (`CLAUDE.md`), a skill (its whole folder), an agent, a command, a rule,
//! the hooks of one event, one setting of `settings.json`, one MCP server.
//! The Claude Code files are the source; nothing is copied aside. What
//! never travels: `settings.local.json`, credentials, accounts, `env` and
//! the other secret-bearing settings, transcripts and history.
//!
//! The home folder inside settings, hooks and MCP servers is written as
//! `{{HOME}}`, so the same hook on Windows and on Linux has one hash and
//! lands with the right home on each machine.
//!
//! Deck asks both machines (`deck.harness.sync.*`) and carries contents
//! between them over the same connection as everything else; the machines
//! never talk to each other.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::replace::{replace_file, Access};

const HOME_TOKEN: &str = "{{HOME}}";
const REPO_TOKEN: &str = "{{REPO}}";

/// Settings that hold secrets or belong to one machine: never compared, never written.
const PRIVATE_SETTINGS: &[&str] = &[
    "env",
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "otelHeadersHelper",
    "forceLoginMethod",
    "forceLoginOrgUUID",
    "hooks",
];

const KINDS: &[&str] = &[
    "instructions",
    "setting",
    "mcp",
    "skill",
    "agent",
    "command",
    "rule",
    "hook",
];

/// Where one machine's personal harness lives.
#[derive(Debug, Clone)]
pub struct Places {
    /// `~/.claude` (or `CLAUDE_CONFIG_DIR`).
    pub claude_home: PathBuf,
    /// `~/.claude.json` (user-scope MCP servers live there).
    pub global_config: PathBuf,
    /// The user's home, written as `{{HOME}}`.
    pub home: PathBuf,
    /// This module's own files (machine id, bases per peer).
    pub data: PathBuf,
}

impl Places {
    pub(crate) fn from_env() -> Places {
        let data = crate::machine::data_dir();
        let paths = crate::Paths::from_env(data.join("accounts"));
        Places {
            claude_home: paths.claude_home,
            global_config: paths.global_config,
            home: crate::home_dir().unwrap_or_default(),
            data: data.join("harness-sync"),
        }
    }
}

/// A repository as Deck names it on this machine: the same `key` on both
/// machines is the same repository, wherever each one keeps it.
#[derive(Debug, Clone, Deserialize)]
pub struct Repo {
    pub key: String,
    pub root: PathBuf,
}

/// One harness: the personal one, or one repository's.
#[derive(Debug, Clone)]
pub struct Scope {
    /// `None` for the personal harness, the repository key otherwise.
    pub key: Option<String>,
    /// The folder with `skills/`, `agents/`, `settings.json`: `~/.claude` or `<repo>/.claude`.
    pub claude: PathBuf,
    /// Instruction files by object name.
    pub instructions: Vec<(&'static str, PathBuf)>,
    /// The JSON file with `mcpServers`: `~/.claude.json` or `<repo>/.mcp.json`.
    pub mcp: PathBuf,
    /// Folders written as tokens in JSON, most specific first.
    pub tokens: Vec<(&'static str, PathBuf)>,
    /// Personal only: the home of the other clients' own harness.
    pub clients: Option<crate::harness_clients::Home>,
}

impl Scope {
    pub fn personal(pl: &Places) -> Scope {
        Scope {
            key: None,
            claude: pl.claude_home.clone(),
            instructions: vec![("CLAUDE.md", pl.claude_home.join("CLAUDE.md"))],
            mcp: pl.global_config.clone(),
            tokens: vec![(HOME_TOKEN, pl.home.clone())],
            clients: Some(crate::harness_clients::Home {
                home: pl.home.clone(),
                data: pl.data.clone(),
            }),
        }
    }

    pub fn repo(pl: &Places, repo: &Repo) -> crate::Result<Scope> {
        if !valid_key(&repo.key) {
            return Err(format!("bad repository key {}", repo.key));
        }
        if !repo.root.is_absolute() || !repo.root.is_dir() {
            return Err(format!("{}: no such folder", repo.root.display()));
        }
        let r = &repo.root;
        Ok(Scope {
            key: Some(repo.key.clone()),
            claude: r.join(".claude"),
            instructions: vec![
                ("CLAUDE.md", r.join("CLAUDE.md")),
                (".claude/CLAUDE.md", r.join(".claude").join("CLAUDE.md")),
            ],
            mcp: r.join(".mcp.json"),
            tokens: vec![(REPO_TOKEN, r.clone()), (HOME_TOKEN, pl.home.clone())],
            clients: None,
        })
    }

    fn id(&self, kind: &str, name: &str) -> String {
        match &self.key {
            Some(k) => format!("@{k}:{kind}/{name}"),
            None => format!("{kind}/{name}"),
        }
    }
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k != "."
        && k != ".."
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The personal harness and the given repositories.
pub fn scopes(pl: &Places, repos: &[Repo]) -> crate::Result<Vec<Scope>> {
    let mut out = vec![Scope::personal(pl)];
    for r in repos {
        let s = Scope::repo(pl, r)?;
        if out.iter().any(|o| o.key == s.key) {
            return Err(format!("repository {} given twice", r.key));
        }
        out.push(s);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Obj {
    /// `kind/name`, or `@repo:kind/name` in a repository
    pub id: String,
    /// `""` for the personal harness, the repository key otherwise
    #[serde(default)]
    pub scope: String,
    pub kind: String,
    pub name: String,
    pub hash: String,
    #[serde(default)]
    pub mtime_ms: u64,
    #[serde(default)]
    pub description: Option<String>,
}

/// What an object is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Files by path inside the object (`SKILL.md`, `scripts/run.sh`, `agent.md`).
    Files(BTreeMap<String, Vec<u8>>),
    /// A JSON value (a setting, the hooks of an event, an MCP server).
    Json(Value),
}

// ---- hashing -----------------------------------------------------------------------

/// JSON with object keys sorted at every level (insertion order never changes a hash).
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// Text files compare without their line endings (`\r\n` and `\n` are the same file).
fn normalized(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    match std::str::from_utf8(bytes) {
        Ok(s) if s.contains("\r\n") => {
            std::borrow::Cow::Owned(s.replace("\r\n", "\n").into_bytes())
        }
        _ => std::borrow::Cow::Borrowed(bytes),
    }
}

pub fn hash(c: &Content) -> String {
    let mut h = Sha256::new();
    match c {
        Content::Files(files) => {
            for (rel, bytes) in files {
                h.update(rel.as_bytes());
                h.update([0u8]);
                h.update(normalized(bytes));
                h.update([0u8]);
            }
        }
        Content::Json(v) => {
            h.update(b"json\0");
            h.update(canonical(v).as_bytes());
        }
    }
    h.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---- home folder in JSON -------------------------------------------------------------

fn path_forms(p: &Path) -> Vec<String> {
    let s = p.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    if s.is_empty() {
        return Vec::new();
    }
    let mut forms = vec![
        s.replace('\\', "/"),
        s.replace('/', "\\"),
        s.replace('\\', "\\\\"),
    ];
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    forms
}

fn map_strings(v: &Value, f: &dyn Fn(&str) -> String) -> Value {
    match v {
        Value::String(s) => Value::String(f(s)),
        Value::Array(a) => Value::Array(a.iter().map(|x| map_strings(x, f)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), map_strings(x, f)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Folders of this machine → tokens.
pub fn tokens_out(v: &Value, tokens: &[(&str, PathBuf)]) -> Value {
    let forms: Vec<(&str, Vec<String>)> = tokens.iter().map(|(t, p)| (*t, path_forms(p))).collect();
    map_strings(v, &|s| {
        let mut out = s.to_string();
        for (t, fs) in &forms {
            for f in fs {
                if out.contains(f.as_str()) {
                    out = out.replace(f.as_str(), t);
                }
            }
        }
        out
    })
}

/// Tokens → folders of this machine.
pub fn tokens_in(v: &Value, tokens: &[(&str, PathBuf)]) -> Value {
    let real: Vec<(&str, String)> = tokens
        .iter()
        .map(|(t, p)| {
            let f = path_forms(p)
                .into_iter()
                .find(|f| !f.contains('\\'))
                .unwrap_or_default();
            (*t, f)
        })
        .collect();
    map_strings(v, &|s| {
        let mut out = s.to_string();
        for (t, f) in &real {
            out = out.replace(t, f);
        }
        out
    })
}

// ---- reading ---------------------------------------------------------------------------

pub(crate) fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn description(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (fm, _) = crate::harness::split_frontmatter(text)?;
    let line = fm.lines().find(|l| l.starts_with("description:"))?;
    let v = line["description:".len()..]
        .trim()
        .trim_matches(|c| c == '"' || c == '\'');
    (!v.is_empty()).then(|| v.to_string())
}

fn skip_file(name: &str) -> bool {
    name == ".DS_Store" || name == "Thumbs.db" || name.ends_with('~')
}

/// What was read, and what could not be. An object that is missing here looks
/// deleted to SYNC, so only a read without failures may be compared; whoever
/// just uses what is there ([`crate::harness_index`]) takes the objects.
#[derive(Debug, Default)]
pub struct Read {
    pub objects: Vec<(Obj, Content)>,
    /// One text for each file or folder, with its path.
    pub failed: Vec<String>,
}

impl Read {
    fn whole(self) -> crate::Result<Vec<(Obj, Content)>> {
        if self.failed.is_empty() {
            Ok(self.objects)
        } else {
            Err(self.failed.join("; "))
        }
    }
}

/// The value, or its default and the reason on the list.
pub(crate) fn or_failed<T: Default>(r: crate::Result<T>, failed: &mut Vec<String>) -> T {
    r.unwrap_or_else(|e| {
        failed.push(e);
        T::default()
    })
}

fn cannot_read(path: &Path, e: std::io::Error) -> String {
    format!("cannot read {}: {e}", path.display())
}

fn absent(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory)
}

/// `None`: nothing there (also a link that leads nowhere).
fn there(path: &Path) -> crate::Result<Option<std::fs::Metadata>> {
    match std::fs::metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if absent(&e) => Ok(None),
        Err(e) => Err(cannot_read(path, e)),
    }
}

/// `None`: no such file.
pub(crate) fn read_file(path: &Path) -> crate::Result<Option<Vec<u8>>> {
    if !there(path)?.is_some_and(|m| m.is_file()) {
        return Ok(None);
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if absent(&e) => Ok(None),
        Err(e) => Err(cannot_read(path, e)),
    }
}

/// The files in `dir` (with `deep`, in every subfolder too), by
/// `/`-separated path inside it. No such folder: none.
pub(crate) fn list(dir: &Path, deep: bool, failed: &mut Vec<String>) -> Vec<(String, PathBuf)> {
    fn walk(
        dir: &Path,
        prefix: &str,
        deep: bool,
        out: &mut Vec<(String, PathBuf)>,
        failed: &mut Vec<String>,
    ) {
        let entries = match std::fs::read_dir(dir).and_then(|rd| rd.collect::<Result<Vec<_>, _>>())
        {
            Ok(entries) => entries,
            Err(e) if absent(&e) => return,
            Err(e) => return failed.push(cannot_read(dir, e)),
        };
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            match there(&p) {
                Ok(Some(m)) if m.is_dir() => {
                    if deep {
                        walk(&p, &format!("{prefix}{name}/"), deep, out, failed);
                    }
                }
                Ok(Some(m)) if m.is_file() => out.push((format!("{prefix}{name}"), p)),
                Ok(_) => {}
                Err(e) => failed.push(e),
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, "", deep, &mut out, failed);
    out.sort();
    out
}

/// Every file under `dir`, by `/`-separated path inside it.
fn files_in(dir: &Path) -> crate::Result<BTreeMap<String, Vec<u8>>> {
    let mut failed = Vec::new();
    let mut out = BTreeMap::new();
    for (rel, path) in list(dir, true, &mut failed) {
        if skip_file(rel.rsplit('/').next().unwrap_or(&rel)) {
            continue;
        }
        if let Some(bytes) = or_failed(read_file(&path), &mut failed) {
            out.insert(rel, bytes);
        }
    }
    if failed.is_empty() {
        Ok(out)
    } else {
        Err(failed.join("; "))
    }
}

/// One skill folder.
pub(crate) struct Skill {
    pub name: String,
    pub files: BTreeMap<String, Vec<u8>>,
    pub description: Option<String>,
    /// Of its newest file.
    pub mtime_ms: u64,
}

/// The folders of `dir` with a `SKILL.md`, by name. `skip` leaves one out
/// before it is read.
pub(crate) fn skills_in(
    dir: &Path,
    skip: &dyn Fn(&Path) -> bool,
    failed: &mut Vec<String>,
) -> Vec<Skill> {
    let entries = match std::fs::read_dir(dir).and_then(|rd| rd.collect::<Result<Vec<_>, _>>()) {
        Ok(entries) => entries,
        Err(e) if absent(&e) => return Vec::new(),
        Err(e) => {
            failed.push(cannot_read(dir, e));
            return Vec::new();
        }
    };
    let mut paths: Vec<PathBuf> = entries.iter().map(|e| e.path()).collect();
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        let main = or_failed(there(&path.join("SKILL.md")), failed);
        if !main.is_some_and(|m| m.is_file()) || skip(&path) {
            continue;
        }
        match files_in(&path) {
            Ok(files) => out.push(Skill {
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                description: files.get("SKILL.md").and_then(|b| description(b)),
                mtime_ms: files
                    .keys()
                    .map(|r| mtime(&path.join(r)))
                    .max()
                    .unwrap_or(0),
                files,
            }),
            Err(e) => failed.push(e),
        }
    }
    out
}

fn folder_of(kind: &str) -> &'static str {
    match kind {
        "skill" => "skills",
        "agent" => "agents",
        "command" => "commands",
        _ => "rules",
    }
}

/// What an MCP server's JSON keeps to its machine: keys and tokens live there.
const MCP_PRIVATE: &[&str] = &["env", "headers"];

/// An MCP server as it travels: without [`MCP_PRIVATE`].
pub(crate) fn mcp_public(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| !MCP_PRIVATE.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => v.clone(),
    }
}

/// An arriving MCP server with the private part this machine already has for it.
pub(crate) fn mcp_with_private(new: &Value, old: Option<&Value>) -> Value {
    let mut v = mcp_public(new);
    if let (Value::Object(m), Some(Value::Object(old))) = (&mut v, old) {
        for k in MCP_PRIVATE {
            if let Some(x) = old.get(*k) {
                m.insert((*k).to_string(), x.clone());
            }
        }
    }
    v
}

/// Every object of these harnesses as it travels: the other clients' own ones
/// included, MCP servers without their private part. [`objects_in`] is the
/// Claude harness alone and whole, what `harness_render` makes the other
/// clients' files from on this same machine. A file that cannot be read is an
/// error with its path.
pub fn objects(scopes: &[Scope]) -> crate::Result<Vec<(Obj, Content)>> {
    read(scopes).whole()
}

/// [`objects`] as far as they can be read.
pub fn read(scopes: &[Scope]) -> Read {
    let mut out = Read::default();
    for sc in scopes {
        let mut one = read_in(sc);
        for (o, c) in one.objects.iter_mut().filter(|(o, _)| o.kind == "mcp") {
            if let Content::Json(v) = c {
                *v = mcp_public(v);
                o.hash = hash(c);
            }
        }
        out.objects.append(&mut one.objects);
        out.failed.append(&mut one.failed);
        if let Some(h) = &sc.clients {
            let mut own = crate::harness_clients::read(h);
            out.objects.append(&mut own.objects);
            out.failed.append(&mut own.failed);
        }
    }
    out
}

/// Every object of one harness with its content.
pub fn objects_in(sc: &Scope) -> crate::Result<Vec<(Obj, Content)>> {
    read_in(sc).whole()
}

/// [`objects_in`] as far as they can be read.
pub(crate) fn read_in(sc: &Scope) -> Read {
    let mut failed = Vec::new();
    let mut out: Vec<(Obj, Content)> = Vec::new();
    let scope = sc.key.clone().unwrap_or_default();
    let mut push =
        |kind: &str, name: &str, content: Content, mtime_ms: u64, description: Option<String>| {
            out.push((
                Obj {
                    id: sc.id(kind, name),
                    scope: scope.clone(),
                    kind: kind.into(),
                    name: name.into(),
                    hash: hash(&content),
                    mtime_ms,
                    description,
                },
                content,
            ));
        };
    let ch = &sc.claude;
    for (name, path) in &sc.instructions {
        if let Some(bytes) = or_failed(read_file(path), &mut failed) {
            let file = name.rsplit('/').next().unwrap_or(name).to_string();
            push(
                "instructions",
                name,
                Content::Files(BTreeMap::from([(file, bytes)])),
                mtime(path),
                None,
            );
        }
    }
    for s in skills_in(&ch.join("skills"), &|_| false, &mut failed) {
        push(
            "skill",
            &s.name,
            Content::Files(s.files),
            s.mtime_ms,
            s.description,
        );
    }
    for kind in ["agent", "command", "rule"] {
        for (rel, path) in list(&ch.join(folder_of(kind)), true, &mut failed) {
            let Some(name) = rel.strip_suffix(".md") else {
                continue;
            };
            if let Some(bytes) = or_failed(read_file(&path), &mut failed) {
                let desc = description(&bytes);
                let file = format!("{}.md", name.rsplit('/').next().unwrap_or(name));
                push(
                    kind,
                    name,
                    Content::Files(BTreeMap::from([(file, bytes)])),
                    mtime(&path),
                    desc,
                );
            }
        }
    }
    let settings_path = ch.join("settings.json");
    let settings = or_failed(read_json_strict(&settings_path), &mut failed);
    let st = mtime(&settings_path);
    for (k, v) in &settings {
        if !PRIVATE_SETTINGS.contains(&k.as_str()) {
            push(
                "setting",
                k,
                Content::Json(tokens_out(v, &sc.tokens)),
                st,
                None,
            );
        }
    }
    if let Some(Value::Object(hooks)) = settings.get("hooks") {
        for (event, v) in hooks {
            push(
                "hook",
                event,
                Content::Json(tokens_out(v, &sc.tokens)),
                st,
                None,
            );
        }
    }
    let gt = mtime(&sc.mcp);
    let config = or_failed(read_json_strict(&sc.mcp), &mut failed);
    if let Some(Value::Object(servers)) = config.get("mcpServers") {
        for (name, v) in servers {
            push(
                "mcp",
                name,
                Content::Json(tokens_out(v, &sc.tokens)),
                gt,
                None,
            );
        }
    }
    out.sort_by(|a, b| {
        let ka = KINDS.iter().position(|k| *k == a.0.kind);
        let kb = KINDS.iter().position(|k| *k == b.0.kind);
        ka.cmp(&kb)
            .then_with(|| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase()))
    });
    Read {
        objects: out,
        failed,
    }
}

// ---- writing ---------------------------------------------------------------------------

/// Repository key (`None`: personal), `kind` and `name` of an id, refused
/// when it could leave its folder.
pub fn parse_id(id: &str) -> crate::Result<(Option<&str>, &str, &str)> {
    let (key, rest) = match id.strip_prefix('@') {
        Some(r) => {
            let (k, rest) = r
                .split_once(':')
                .ok_or_else(|| format!("bad object id {id}"))?;
            if !valid_key(k) {
                return Err(format!("bad repository key {k}"));
            }
            (Some(k), rest)
        }
        None => (None, id),
    };
    let (kind, name) = rest
        .split_once('/')
        .ok_or_else(|| format!("bad object id {id}"))?;
    let client = crate::harness_clients::KINDS.contains(&kind);
    if !KINDS.contains(&kind) && !client {
        return Err(format!("bad object kind {kind}"));
    }
    if client && key.is_some() {
        return Err(format!("{kind} is personal only"));
    }
    if client && name.contains('/') && !crate::harness_clients::nested(kind) {
        return Err(format!("bad object name {name}"));
    }
    if name.is_empty()
        || name.contains('\\')
        || name.contains(':')
        || name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(format!("bad object name {name}"));
    }
    if kind == "setting" && PRIVATE_SETTINGS.contains(&name) {
        return Err(format!("{name} never travels"));
    }
    if matches!(kind, "skill" | "setting" | "hook" | "mcp") && name.contains('/') {
        return Err(format!("bad object name {name}"));
    }
    Ok((key, kind, name))
}

/// A text file: missing is empty, unreadable is an error (never overwritten).
pub(crate) fn read_text_strict(path: &Path) -> crate::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// A JSON file: missing is empty, unreadable is an error (never overwritten, never compared).
pub(crate) fn read_json_strict(path: &Path) -> crate::Result<Map<String, Value>> {
    json_of(path, &read_text_strict(path)?)
}

/// The JSON object `text` of `path` is; no text, no entries.
pub(crate) fn json_of(path: &Path, text: &str) -> crate::Result<Map<String, Value>> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(format!(
            "{} is not a JSON object; left as it is",
            path.display()
        )),
    }
}

pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> crate::Result<()> {
    replace_file(path, bytes, Access::Kept)
}

pub(crate) fn write_json(path: &Path, m: Map<String, Value>, access: Access) -> crate::Result<()> {
    let text = serde_json::to_string_pretty(&Value::Object(m)).map_err(|e| e.to_string())?;
    replace_file(path, format!("{text}\n").as_bytes(), access)
}

/// Makes `dir` this skill: files it no longer has go away.
pub(crate) fn write_skill(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> crate::Result<()> {
    if !files.contains_key("SKILL.md") {
        return Err("SKILL.md is missing".into());
    }
    for rel in files.keys() {
        check_rel(rel)?;
    }
    for old in files_in(dir)?.keys() {
        if !files.contains_key(old) {
            remove(&dir.join(old))?;
        }
    }
    for (rel, bytes) in files {
        replace_file(&dir.join(rel), bytes, Access::KeptOrScript)?;
    }
    Ok(())
}

/// Files of an object must stay inside it.
pub(crate) fn check_rel(rel: &str) -> crate::Result<()> {
    if rel.is_empty()
        || rel.contains('\\')
        || rel.starts_with('/')
        || rel.contains(':')
        || rel
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(format!("bad file {rel}"));
    }
    Ok(())
}

/// Puts one object on this machine (`None` removes it).
pub fn put(scopes: &[Scope], id: &str, content: Option<&Content>) -> crate::Result<()> {
    let (key, kind, name) = parse_id(id)?;
    let sc = scopes
        .iter()
        .find(|s| s.key.as_deref() == key)
        .ok_or_else(|| format!("repository {} is not open here", key.unwrap_or("?")))?;
    if crate::harness_clients::KINDS.contains(&kind) {
        let h = sc.clients.as_ref().ok_or("personal only")?;
        return crate::harness_clients::put(h, kind, name, content);
    }
    let ch = &sc.claude;
    match kind {
        "instructions" => {
            let path = sc
                .instructions
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, p)| p.clone())
                .ok_or_else(|| format!("bad object name {name}"))?;
            match content {
                None => remove(&path),
                Some(Content::Files(f)) => {
                    write_file(&path, f.values().next().ok_or("empty object")?)
                }
                Some(_) => Err("instructions are a file".into()),
            }
        }
        "skill" => {
            let dir = ch.join("skills").join(name);
            match content {
                None => remove_dir(&dir),
                Some(Content::Files(files)) => write_skill(&dir, files),
                Some(_) => Err("a skill is a folder".into()),
            }
        }
        "agent" | "command" | "rule" => {
            let path = ch.join(folder_of(kind)).join(format!("{name}.md"));
            match content {
                None => {
                    remove(&path)?;
                    // An emptied subfolder (`commands/git/`) goes too.
                    let top = ch.join(folder_of(kind));
                    let mut dir = path.parent().map(Path::to_path_buf);
                    while let Some(d) = dir {
                        if d == top || std::fs::remove_dir(&d).is_err() {
                            break;
                        }
                        dir = d.parent().map(Path::to_path_buf);
                    }
                    Ok(())
                }
                Some(Content::Files(f)) => {
                    write_file(&path, f.values().next().ok_or("empty object")?)
                }
                Some(_) => Err(format!("{kind} is a file")),
            }
        }
        "setting" | "hook" => {
            let path = ch.join("settings.json");
            if !path.is_file() && content.is_none() {
                return Ok(());
            }
            let mut m = read_json_strict(&path)?;
            let value = match content {
                None => None,
                Some(Content::Json(v)) => Some(tokens_in(v, &sc.tokens)),
                Some(_) => return Err(format!("{kind} is JSON")),
            };
            if kind == "setting" {
                match value {
                    Some(v) => m.insert(name.to_string(), v),
                    None => m.remove(name),
                };
            } else {
                let mut hooks = match m.remove("hooks") {
                    Some(Value::Object(h)) => h,
                    _ => Map::new(),
                };
                match value {
                    Some(v) => hooks.insert(name.to_string(), v),
                    None => hooks.remove(name),
                };
                if !hooks.is_empty() {
                    m.insert("hooks".into(), Value::Object(hooks));
                }
            }
            write_json(&path, m, Access::Kept)
        }
        "mcp" => {
            let path = &sc.mcp;
            if !path.is_file() && content.is_none() {
                return Ok(());
            }
            let mut m = read_json_strict(path)?;
            let mut servers = match m.remove("mcpServers") {
                Some(Value::Object(s)) => s,
                _ => Map::new(),
            };
            match content {
                None => {
                    servers.remove(name);
                }
                Some(Content::Json(v)) => {
                    let v = mcp_with_private(&tokens_in(v, &sc.tokens), servers.get(name));
                    servers.insert(name.to_string(), v);
                }
                Some(_) => return Err("an MCP server is JSON".into()),
            }
            m.insert("mcpServers".into(), Value::Object(servers));
            // The personal one holds the login's identity and the keys of the servers.
            let access = match sc.key {
                None => Access::Owner,
                Some(_) => Access::Kept,
            };
            write_json(path, m, access)
        }
        _ => Err(format!("bad object kind {kind}")),
    }
}

pub(crate) fn remove(path: &Path) -> crate::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

pub(crate) fn remove_dir(path: &Path) -> crate::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

// ---- wire form of contents -------------------------------------------------------------

pub fn content_to_json(c: &Content) -> Value {
    match c {
        Content::Files(files) => {
            let b64 = base64::engine::general_purpose::STANDARD;
            let m: Map<String, Value> = files
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(b64.encode(v))))
                .collect();
            json!({ "files": m })
        }
        Content::Json(v) => json!({ "json": v }),
    }
}

pub fn content_from_json(v: &Value) -> crate::Result<Option<Content>> {
    if v.is_null() {
        return Ok(None);
    }
    if let Some(j) = v.get("json") {
        return Ok(Some(Content::Json(j.clone())));
    }
    let files = v
        .get("files")
        .and_then(Value::as_object)
        .ok_or("content needs files or json")?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = BTreeMap::new();
    for (k, x) in files {
        let s = x.as_str().ok_or("file content must be base64 text")?;
        out.insert(k.clone(), b64.decode(s).map_err(|e| format!("{k}: {e}"))?);
    }
    Ok(Some(Content::Files(out)))
}

// ---- machine id and bases ----------------------------------------------------------------

/// This machine's id for its peers (made once, kept in the data dir).
pub fn machine_id(pl: &Places) -> crate::Result<String> {
    let path = pl.data.join("machine-id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        let id = id.trim().to_string();
        if !id.is_empty() {
            return Ok(id);
        }
    }
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    write_file(&path, id.as_bytes())?;
    Ok(id)
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Base {
    #[serde(default)]
    pub at_ms: u64,
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
    /// Objects the person left out of SYNC with this peer.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub skip: BTreeSet<String>,
}

fn peer_file(pl: &Places, peer: &str) -> crate::Result<PathBuf> {
    if peer.is_empty() || !peer.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("bad peer id {peer}"));
    }
    Ok(pl.data.join("peers").join(format!("{peer}.json")))
}

pub fn base(pl: &Places, peer: &str) -> crate::Result<Base> {
    let path = peer_file(pl, peer)?;
    Ok(std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default())
}

/// Sets (`Some`) or forgets (`None`) the agreed hash of each id.
pub fn record(
    pl: &Places,
    peer: &str,
    changes: &BTreeMap<String, Option<String>>,
    now_ms: u64,
) -> crate::Result<Base> {
    let mut b = base(pl, peer)?;
    for (id, h) in changes {
        match h {
            Some(h) => b.hashes.insert(id.clone(), h.clone()),
            None => b.hashes.remove(id),
        };
    }
    b.at_ms = now_ms;
    write_base(pl, peer, &b)?;
    Ok(b)
}

fn write_base(pl: &Places, peer: &str, b: &Base) -> crate::Result<()> {
    let text = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    write_file(&peer_file(pl, peer)?, text.as_bytes())
}

/// Remembers (or forgets) that these objects are left out with this peer.
pub fn set_skip(pl: &Places, peer: &str, ids: &[String], skip: bool) -> crate::Result<Base> {
    let mut b = base(pl, peer)?;
    for id in ids {
        if skip {
            parse_id(id)?;
            b.skip.insert(id.clone());
        } else {
            b.skip.remove(id);
        }
    }
    write_base(pl, peer, &b)?;
    Ok(b)
}

// ---- comparing ---------------------------------------------------------------------------

/// One row of SYNC: an object as this machine (here) and the peer (there) have it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Row {
    pub id: String,
    pub scope: String,
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
    pub here: Option<String>,
    pub there: Option<String>,
    pub base: Option<String>,
    pub here_mtime_ms: u64,
    pub there_mtime_ms: u64,
    /// same | here | there | conflict | newhere | newthere | delhere | delthere
    pub status: String,
    /// push | pull | delete_there | delete_here | none
    pub action: String,
}

/// Status and default action from the three hashes.
pub fn classify(
    here: Option<&str>,
    there: Option<&str>,
    base: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    Some(match (here, there, base) {
        (None, None, _) => return None,
        (Some(h), Some(t), _) if h == t => ("same", "none"),
        (Some(_), None, None) => ("newhere", "push"),
        (None, Some(_), None) => ("newthere", "pull"),
        (Some(_), Some(_), None) => ("conflict", "none"),
        (Some(_), Some(t), Some(b)) if t == b => ("here", "push"),
        (Some(h), Some(_), Some(b)) if h == b => ("there", "pull"),
        (Some(_), Some(_), Some(_)) => ("conflict", "none"),
        (None, Some(t), Some(b)) if t == b => ("delhere", "delete_there"),
        (Some(h), None, Some(b)) if h == b => ("delthere", "delete_here"),
        // Deleted on one side, changed on the other.
        _ => ("conflict", "none"),
    })
}

pub fn compare(mine: &[Obj], theirs: &[Obj], base: &Base) -> Vec<Row> {
    let mut ids: Vec<&str> = mine.iter().map(|o| o.id.as_str()).collect();
    for o in theirs {
        if !ids.contains(&o.id.as_str()) {
            ids.push(&o.id);
        }
    }
    let rank = |kind: &str| {
        KINDS
            .iter()
            .chain(crate::harness_clients::KINDS)
            .position(|k| *k == kind)
            .unwrap_or(99)
    };
    let mut rows: Vec<Row> = ids
        .into_iter()
        .filter_map(|id| {
            let h = mine.iter().find(|o| o.id == id);
            let t = theirs.iter().find(|o| o.id == id);
            let any = h.or(t)?;
            let b = base.hashes.get(id).map(String::as_str);
            let (status, action) =
                classify(h.map(|o| o.hash.as_str()), t.map(|o| o.hash.as_str()), b)?;
            Some(Row {
                id: id.to_string(),
                scope: any.scope.clone(),
                kind: any.kind.clone(),
                name: any.name.clone(),
                description: h
                    .and_then(|o| o.description.clone())
                    .or_else(|| t.and_then(|o| o.description.clone())),
                here: h.map(|o| o.hash.clone()),
                there: t.map(|o| o.hash.clone()),
                base: b.map(str::to_string),
                here_mtime_ms: h.map(|o| o.mtime_ms).unwrap_or(0),
                there_mtime_ms: t.map(|o| o.mtime_ms).unwrap_or(0),
                status: status.into(),
                action: action.into(),
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        rank(&a.kind)
            .cmp(&rank(&b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    rows
}

// ---- deck.harness.sync.* -------------------------------------------------------------------

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn text<'a>(params: &'a Value, key: &str) -> crate::Result<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} is required"))
}

/// Every method takes `repos: [{key, root}]`, the repositories to include
/// besides the personal harness (Deck gives the ones both machines have).
///
/// - `manifest {}` → `{machine, objects: [Obj], clients: [name]}`
/// - `compare {peer, objects: [Obj]}` → `{rows: [Row], last_sync_ms}` (here = this machine)
/// - `get {ids}` → `{objects: {id: content | null}}`
/// - `put {objects: {id: content | null}, expected?: {id: hash | null}}` → `{written: [id], objects: [Obj]}`;
///   `expected` is what this machine had at the comparison (`null`: nothing): if one differs now, nothing is written
/// - `record {peer, hashes: {id: hash | null}}` → `{last_sync_ms}`
/// - `render {}` → the files of the other clients, made again (see `harness_render`)
pub fn call(method: &str, params: &Value) -> crate::Result<Value> {
    call_in(&Places::from_env(), method, params)
}

fn repos_of(params: &Value) -> crate::Result<Vec<Repo>> {
    match params.get("repos") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("repos: {e}")),
    }
}

/// When SYNC last wrote to this machine's harness (unix ms; 0: never). Running
/// `claude` processes read the harness when they start, so a server that
/// started before this still runs sessions on the old one.
pub fn changed_ms(pl: &Places) -> u64 {
    std::fs::read_to_string(pl.data.join("changed"))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

/// [`changed_ms`] of this machine.
pub fn changed_here_ms() -> u64 {
    changed_ms(&Places::from_env())
}

fn ids_of(params: &Value) -> Vec<String> {
    params
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

pub fn call_in(pl: &Places, method: &str, params: &Value) -> crate::Result<Value> {
    let sc = scopes(pl, &repos_of(params)?)?;
    match method {
        "manifest" => {
            let objects: Vec<Obj> = objects(&sc)?.into_iter().map(|(o, _)| o).collect();
            Ok(json!({
                "machine": machine_id(pl)?,
                "objects": objects,
                "clients": crate::harness_render::installed(&pl.home),
            }))
        }
        "render" => crate::harness_render::render(pl).map(|r| json!(r)),
        "compare" => {
            let peer = text(params, "peer")?;
            let theirs: Vec<Obj> =
                serde_json::from_value(params.get("objects").cloned().unwrap_or_else(|| json!([])))
                    .map_err(|e| format!("objects: {e}"))?;
            let mine: Vec<Obj> = objects(&sc)?.into_iter().map(|(o, _)| o).collect();
            let b = base(pl, peer)?;
            Ok(
                json!({ "machine": machine_id(pl)?, "rows": compare(&mine, &theirs, &b), "last_sync_ms": b.at_ms, "skipped": b.skip }),
            )
        }
        "skip" => {
            let on = params
                .get("skip")
                .and_then(Value::as_bool)
                .ok_or("skip is required")?;
            let b = set_skip(pl, text(params, "peer")?, &ids_of(params), on)?;
            Ok(json!({ "skipped": b.skip }))
        }
        "get" => {
            let ids = ids_of(params);
            let all = objects(&sc)?;
            let mut out = Map::new();
            for id in ids {
                let c = all
                    .iter()
                    .find(|(o, _)| o.id == id)
                    .map(|(_, c)| content_to_json(c));
                out.insert(id, c.unwrap_or(Value::Null));
            }
            Ok(json!({ "objects": out }))
        }
        "put" => {
            let objs = params
                .get("objects")
                .and_then(Value::as_object)
                .ok_or("objects is required")?;
            // What cannot be read here, or changed since the comparison, stops the
            // call before its first write.
            let expected: BTreeMap<String, Option<String>> = match params.get("expected") {
                None | Some(Value::Null) => BTreeMap::new(),
                Some(v) => {
                    serde_json::from_value(v.clone()).map_err(|e| format!("expected: {e}"))?
                }
            };
            let mine = objects(&sc)?;
            let moved = expected.iter().filter(|(id, hash)| {
                let now = mine.iter().find(|(o, _)| o.id == **id);
                now.map(|(o, _)| &o.hash) != hash.as_ref()
            });
            let moved: Vec<&str> = moved.map(|(id, _)| id.as_str()).collect();
            if !moved.is_empty() {
                // Deck knows this refusal by its first words.
                return Err(format!(
                    "changed since the comparison: {}; nothing was written",
                    moved.join(", ")
                ));
            }
            let mut written = Vec::new();
            if !objs.is_empty() {
                // Before the first write: a failure halfway has changed things too.
                write_file(&pl.data.join("changed"), now_ms().to_string().as_bytes())?;
            }
            for (id, v) in objs {
                let c = content_from_json(v)?;
                put(&sc, id, c.as_ref()).map_err(|e| format!("{id}: {e}"))?;
                written.push(id.clone());
            }
            let now: Vec<Obj> = objects(&sc)?
                .into_iter()
                .map(|(o, _)| o)
                .filter(|o| written.contains(&o.id))
                .collect();
            Ok(json!({ "written": written, "objects": now }))
        }
        "record" => {
            let peer = text(params, "peer")?;
            let changes: BTreeMap<String, Option<String>> =
                serde_json::from_value(params.get("hashes").cloned().unwrap_or_else(|| json!({})))
                    .map_err(|e| format!("hashes: {e}"))?;
            let b = record(pl, peer, &changes, now_ms())?;
            Ok(json!({ "last_sync_ms": b.at_ms }))
        }
        other => Err(format!("unknown method deck.harness.sync.{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_json(path: &Path) -> Map<String, Value> {
        read_json_strict(path).unwrap()
    }

    fn places(tag: &str) -> Places {
        let root = std::env::temp_dir().join(format!("deck-hsync-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        Places {
            claude_home: home.join(".claude"),
            global_config: home.join(".claude.json"),
            home: home.clone(),
            data: root.join("data"),
        }
    }

    fn ids(pl: &Places) -> Vec<(String, String)> {
        objects(&[Scope::personal(pl)])
            .unwrap()
            .into_iter()
            .map(|(o, _)| (o.id, o.hash))
            .collect()
    }

    #[test]
    fn classify_covers_every_case() {
        assert_eq!(classify(Some("a"), Some("a"), None), Some(("same", "none")));
        assert_eq!(classify(Some("a"), None, None), Some(("newhere", "push")));
        assert_eq!(classify(None, Some("a"), None), Some(("newthere", "pull")));
        assert_eq!(
            classify(Some("a"), Some("b"), None),
            Some(("conflict", "none"))
        );
        assert_eq!(
            classify(Some("n"), Some("o"), Some("o")),
            Some(("here", "push"))
        );
        assert_eq!(
            classify(Some("o"), Some("n"), Some("o")),
            Some(("there", "pull"))
        );
        assert_eq!(
            classify(Some("x"), Some("y"), Some("o")),
            Some(("conflict", "none"))
        );
        assert_eq!(
            classify(None, Some("o"), Some("o")),
            Some(("delhere", "delete_there"))
        );
        assert_eq!(
            classify(Some("o"), None, Some("o")),
            Some(("delthere", "delete_here"))
        );
        assert_eq!(
            classify(None, Some("n"), Some("o")),
            Some(("conflict", "none"))
        );
        assert_eq!(classify(None, None, Some("o")), None);
    }

    #[test]
    fn what_a_machine_learned_stays_there() {
        let pl = places("learned");
        // Where the catalogue is, and where somebody might look for it.
        for root in [&pl.data, &pl.claude_home, &pl.home] {
            for file in [
                "catalog/learned/l-1/item.json",
                "catalog/curator.json",
                "kits/k/a.md",
            ] {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, r#"{"title": "LEARNED-HERE"}"#).unwrap();
            }
        }
        std::fs::write(pl.claude_home.join("CLAUDE.md"), "# me").unwrap();
        let repo = pl.home.join("repo");
        let item = repo.join("catalog/learned/l-1");
        std::fs::create_dir_all(&item).unwrap();
        std::fs::write(item.join("item.json"), "LEARNED-HERE").unwrap();
        let repo = Repo {
            key: "app-1".into(),
            root: repo,
        };
        let all = objects(&scopes(&pl, &[repo]).unwrap()).unwrap();
        let ids: Vec<&str> = all.iter().map(|(o, _)| o.id.as_str()).collect();
        assert_eq!(ids, ["instructions/CLAUDE.md"]);
        for id in ["learned/l-1", "catalog/learned", "role/critic"] {
            assert!(put(&[Scope::personal(&pl)], id, None).is_err(), "{id}");
        }
    }

    #[test]
    fn objects_are_read_hashed_and_written_back_on_another_machine() {
        let a = places("a");
        let ch = &a.claude_home;
        std::fs::create_dir_all(ch.join("skills/review/scripts")).unwrap();
        std::fs::write(
            ch.join("skills/review/SKILL.md"),
            "---\r\ndescription: Review code\r\n---\r\nbody\r\n",
        )
        .unwrap();
        std::fs::write(ch.join("skills/review/scripts/run.sh"), "echo hi\n").unwrap();
        std::fs::create_dir_all(ch.join("commands/git")).unwrap();
        std::fs::write(ch.join("commands/git/sync.md"), "sync").unwrap();
        std::fs::write(ch.join("CLAUDE.md"), "# me").unwrap();
        let home = a.home.to_string_lossy().replace('\\', "/");
        std::fs::write(
            ch.join("settings.json"),
            json!({"model": "opus", "env": {"TOKEN": "x"}, "hooks": {"Stop": [{"hooks": [{"type": "command", "command": format!("{home}/bin/notify")}]}]}}).to_string(),
        )
        .unwrap();
        std::fs::write(ch.join("settings.local.json"), "{}").unwrap();
        std::fs::write(
            &a.global_config,
            json!({"oauthAccount": {"x": 1}, "mcpServers": {"gh": {"command": "gh"}}}).to_string(),
        )
        .unwrap();

        let got = objects(&[Scope::personal(&a)]).unwrap();
        let names: Vec<&str> = got.iter().map(|(o, _)| o.id.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "instructions/CLAUDE.md",
                "setting/model",
                "mcp/gh",
                "skill/review",
                "command/git/sync",
                "hook/Stop"
            ]
        );
        assert_eq!(got[3].0.description.as_deref(), Some("Review code"));
        let Content::Json(stop) = &got[5].1 else {
            panic!()
        };
        assert!(stop.to_string().contains("{{HOME}}/bin/notify"));

        // Copy everything to b through the wire form; hashes match.
        let b = places("b");
        let wire = call_in(&a, "get", &json!({"ids": names})).unwrap();
        let put_res = call_in(&b, "put", &json!({"objects": wire["objects"]})).unwrap();
        assert_eq!(put_res["written"].as_array().unwrap().len(), 6);
        assert_eq!(ids(&a), ids(&b));
        let settings_b = read_json(&b.claude_home.join("settings.json"));
        let bhome = b.home.to_string_lossy().replace('\\', "/");
        assert!(settings_b["hooks"]
            .to_string()
            .contains(&format!("{bhome}/bin/notify")));
        assert!(!settings_b.contains_key("env"));
        assert!(b.claude_home.join("skills/review/scripts/run.sh").is_file());

        // CRLF vs LF is the same file.
        std::fs::write(
            b.claude_home.join("skills/review/SKILL.md"),
            "---\ndescription: Review code\n---\nbody\n",
        )
        .unwrap();
        assert_eq!(ids(&a), ids(&b));

        // Deleting on b removes the files and empty folders.
        call_in(&b, "put", &json!({"objects": {"skill/review": null, "command/git/sync": null, "hook/Stop": null, "mcp/gh": null}})).unwrap();
        assert!(!b.claude_home.join("skills/review").exists());
        assert!(!b.claude_home.join("commands/git").exists());
        assert!(read_json(&b.claude_home.join("settings.json"))
            .get("hooks")
            .is_none());
        assert_eq!(read_json(&b.global_config)["mcpServers"], json!({}));
    }

    #[test]
    fn compare_uses_the_base_of_that_peer() {
        let a = places("c");
        std::fs::write(a.claude_home.join("CLAUDE.md"), "v1").unwrap();
        let m1: Vec<Obj> = objects(&[Scope::personal(&a)])
            .unwrap()
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        let peer = "peer1";
        let rows = compare(&m1, &m1, &base(&a, peer).unwrap());
        assert_eq!(rows[0].status, "same");
        record(
            &a,
            peer,
            &BTreeMap::from([(m1[0].id.clone(), Some(m1[0].hash.clone()))]),
            5,
        )
        .unwrap();
        std::fs::write(a.claude_home.join("CLAUDE.md"), "v2").unwrap();
        let m2: Vec<Obj> = objects(&[Scope::personal(&a)])
            .unwrap()
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        let rows = compare(&m2, &m1, &base(&a, peer).unwrap());
        assert_eq!(
            (rows[0].status.as_str(), rows[0].action.as_str()),
            ("here", "push")
        );
        let rows = compare(&m1, &m2, &base(&a, peer).unwrap());
        assert_eq!(
            (rows[0].status.as_str(), rows[0].action.as_str()),
            ("there", "pull")
        );
        assert!(call_in(
            &a,
            "put",
            &json!({"objects": {"setting/env": {"json": {}}}})
        )
        .is_err());
        assert!(call_in(&a, "put", &json!({"objects": {"skill/../x": null}})).is_err());
        assert!(call_in(
            &a,
            "put",
            &json!({"objects": {"skill/x": {"files": {"../SKILL.md": ""}}}})
        )
        .is_err());
        assert!(peer_file(&a, "../x").is_err());
    }

    #[test]
    fn skipped_objects_are_remembered_per_peer() {
        let a = places("sa");
        let skipped = |peer: &str| {
            call_in(&a, "compare", &json!({"peer": peer, "objects": []})).unwrap()["skipped"]
                .clone()
        };
        assert_eq!(skipped("p1"), json!([]));
        let set = |ids: Value, skip: bool| {
            call_in(&a, "skip", &json!({"peer": "p1", "ids": ids, "skip": skip}))
        };
        set(json!(["skill/x", "@deck:agent/y"]), true).unwrap();
        // A sync in between keeps them; another peer has its own.
        call_in(
            &a,
            "record",
            &json!({"peer": "p1", "hashes": {"skill/z": "h"}}),
        )
        .unwrap();
        assert_eq!(skipped("p1"), json!(["@deck:agent/y", "skill/x"]));
        assert_eq!(skipped("p2"), json!([]));
        set(json!(["skill/x"]), false).unwrap();
        assert_eq!(skipped("p1"), json!(["@deck:agent/y"]));
        assert_eq!(base(&a, "p1").unwrap().hashes["skill/z"], "h");
        assert!(set(json!(["nope"]), true).is_err());
    }

    #[test]
    fn a_write_marks_the_harness_changed_and_reading_does_not() {
        let a = places("ch");
        call_in(&a, "manifest", &json!({})).unwrap();
        call_in(&a, "put", &json!({"objects": {}})).unwrap();
        assert_eq!(changed_ms(&a), 0);
        call_in(&a, "put", &json!({"objects": {"skill/none": null}})).unwrap();
        assert!(changed_ms(&a) > 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_sync_leaves_the_rights_of_files_and_closes_the_one_with_keys() {
        use std::os::unix::fs::PermissionsExt;
        let a = places("rights");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let set = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let skill = a.claude_home.join("skills/review");
        std::fs::create_dir_all(skill.join("scripts")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "old").unwrap();
        std::fs::write(skill.join("scripts/run"), "echo old").unwrap();
        set(&skill.join("scripts/run"), 0o755);
        std::fs::write(a.claude_home.join("settings.json"), "{}").unwrap();
        set(&a.claude_home.join("settings.json"), 0o640);
        std::fs::write(&a.global_config, "{}").unwrap();
        set(&a.global_config, 0o644);
        let repo = a.home.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join(".mcp.json"), "{}").unwrap();
        set(&repo.join(".mcp.json"), 0o644);
        let files = json!({ "files": {
            "SKILL.md": b64("new"), "scripts/run": b64("echo new"),
            "scripts/new": b64("#!/bin/sh\n"), "scripts/data": b64("x"),
        }});
        call_in(
            &a,
            "put",
            &json!({
                "repos": [{ "key": "app", "root": repo }],
                "objects": {
                    "skill/review": files, "copilot-skill/review": files,
                    "setting/model": { "json": "opus" },
                    "mcp/gh": { "json": { "command": "gh" } },
                    "@app:mcp/gh": { "json": { "command": "gh" } },
                },
            }),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(skill.join("scripts/run")).unwrap(),
            "echo new"
        );
        assert_eq!(mode(&skill.join("scripts/run")), 0o755);
        for dir in [&skill, &a.home.join(".copilot/skills/review")] {
            assert_eq!(mode(&dir.join("scripts/new")) & 0o100, 0o100);
            assert_eq!(mode(&dir.join("scripts/data")) & 0o111, 0);
        }
        assert_eq!(mode(&a.claude_home.join("settings.json")), 0o640);
        assert_eq!(mode(&a.global_config), 0o600);
        assert_eq!(mode(&repo.join(".mcp.json")), 0o644);
        // Nothing is left beside them.
        assert_eq!(std::fs::read_dir(skill.join("scripts")).unwrap().count(), 3);
    }

    #[test]
    fn a_put_writes_only_over_what_was_compared() {
        let a = places("expected");
        let rule = |n: &str| a.claude_home.join(format!("rules/{n}.md"));
        std::fs::create_dir_all(a.claude_home.join("rules")).unwrap();
        for n in ["one", "two"] {
            std::fs::write(rule(n), n).unwrap();
        }
        let hashes: BTreeMap<String, String> = ids(&a).into_iter().collect();
        let (one, two) = (&hashes["rule/one"], &hashes["rule/two"]);
        let text = |n: &str| std::fs::read_to_string(rule(n)).ok();
        let new = json!({ "files": { "x.md": "bmV3" } }); // "new"
        let put = |objects: Value, expected: Value| {
            call_in(
                &a,
                "put",
                &json!({ "objects": objects, "expected": expected }),
            )
        };
        let refused = |objects: Value, expected: Value, names: &str| {
            let err = put(objects, expected).unwrap_err();
            let start = format!("changed since the comparison: {names};");
            assert!(err.starts_with(&start), "{err}");
            assert_eq!(changed_ms(&a), 0);
        };

        // Changed, deleted and made here meanwhile; the other object of the call waits too.
        refused(
            json!({ "rule/one": new, "rule/two": new }),
            json!({ "rule/one": one, "rule/two": "old" }),
            "rule/two",
        );
        refused(
            json!({ "rule/one": null, "rule/two": null }),
            json!({ "rule/one": one, "rule/two": "old" }),
            "rule/two",
        );
        refused(
            json!({ "rule/one": new, "rule/gone": new }),
            json!({ "rule/one": null, "rule/gone": "old" }),
            "rule/gone, rule/one",
        );
        assert_eq!(text("one").as_deref(), Some("one"));
        assert_eq!(text("two").as_deref(), Some("two"));
        assert_eq!(text("gone"), None);

        // As it was compared: written, made and deleted.
        put(
            json!({ "rule/one": new, "rule/three": new, "rule/two": null }),
            json!({ "rule/one": one, "rule/three": null, "rule/two": two }),
        )
        .unwrap();
        assert_eq!(text("one").as_deref(), Some("new"));
        assert_eq!(text("three").as_deref(), Some("new"));
        assert_eq!(text("two"), None);
        // An older Deck says nothing of it.
        call_in(&a, "put", &json!({ "objects": { "rule/one": null } })).unwrap();
        assert_eq!(text("one"), None);
    }

    #[test]
    fn what_cannot_be_read_is_an_error_and_not_a_deletion() {
        let a = places("broken");
        let repo = a.home.join("app");
        std::fs::create_dir_all(repo.join(".claude")).unwrap();
        let repos = json!([{ "key": "app", "root": repo }]);
        let good = json!({ "model": "opus", "hooks": { "Stop": [] } }).to_string();
        let servers = json!({ "mcpServers": { "gh": { "command": "gh" } } }).to_string();
        let files = [
            (a.claude_home.join("settings.json"), &good),
            (a.global_config.clone(), &servers),
            (repo.join(".claude").join("settings.json"), &good),
            (repo.join(".mcp.json"), &servers),
        ];
        for (path, text) in &files {
            std::fs::write(path, text).unwrap();
        }
        let ask = |method: &str, mut params: Value| {
            params["repos"] = repos.clone();
            call_in(&a, method, &params)
        };
        let theirs = ask("manifest", json!({})).unwrap()["objects"].clone();
        let hashes: Map<String, Value> = theirs
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["id"].as_str().unwrap().into(), o["hash"].clone()))
            .collect();
        assert_eq!(hashes.len(), 6);
        ask("record", json!({ "peer": "p1", "hashes": hashes })).unwrap();
        let compare = || ask("compare", json!({ "peer": "p1", "objects": theirs }));

        for (path, text) in &files {
            std::fs::write(path, format!("{text},")).unwrap();
            for broken in [
                ask("manifest", json!({})),
                compare(),
                ask("get", json!({ "ids": ["setting/model"] })),
                ask(
                    "put",
                    json!({ "objects": { "rule/x": { "files": { "x.md": "" } } } }),
                ),
            ] {
                let err = broken.unwrap_err();
                assert!(err.contains(&*path.to_string_lossy()), "{err}");
            }
            assert!(!a.claude_home.join("rules/x.md").exists());
            std::fs::write(path, text).unwrap();
        }

        // Really gone is still a deletion, one entry or the whole file.
        std::fs::write(&files[0].0, r#"{"model": "opus"}"#).unwrap();
        std::fs::remove_file(&files[3].0).unwrap();
        let rows = compare().unwrap()["rows"].clone();
        let deleted: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["action"] == "delete_there")
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(deleted, ["@app:mcp/gh", "hook/Stop"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_of_a_skill_that_cannot_be_read_is_an_error() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let a = places("unreadable");
        let skill = a.claude_home.join("skills/review");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "x").unwrap();
        // A link that leads nowhere is no file, as before.
        symlink(a.home.join("nowhere"), skill.join("old")).unwrap();
        assert_eq!(ids(&a).len(), 1);
        let manifest = || call_in(&a, "manifest", &json!({}));
        // A file whose reading fails for every user, root too.
        symlink("/proc/self/mem", skill.join("data")).unwrap();
        let err = manifest().unwrap_err();
        assert!(err.contains("skills/review/data"), "{err}");
        std::fs::remove_file(skill.join("data")).unwrap();
        // Closed folders: root reads them all the same.
        let set = |mode: u32| {
            std::fs::set_permissions(&skill, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        set(0o000);
        let closed = std::fs::read_dir(&skill).is_err();
        let read = manifest();
        set(0o755);
        assert_eq!(read.is_err(), closed);
    }

    #[test]
    fn mcp_env_and_headers_stay_on_their_machine() {
        let a = places("ma");
        let b = places("mb");
        let put_cfg = |pl: &Places, servers: Value| {
            std::fs::write(
                &pl.global_config,
                json!({ "mcpServers": servers }).to_string(),
            )
            .unwrap()
        };
        put_cfg(
            &a,
            json!({"gh": {"command": "gh", "env": {"T": "one"}}, "web": {"url": "https://x", "headers": {"H": "one"}}}),
        );
        put_cfg(&b, json!({"gh": {"command": "gh", "env": {"T": "two"}}}));
        let m = |pl: &Places| call_in(pl, "manifest", &json!({})).unwrap()["objects"].clone();
        assert_eq!(m(&a)[0]["id"], "mcp/gh");
        assert_eq!(m(&a)[0]["hash"], m(&b)[0]["hash"]);
        let wire = call_in(&a, "get", &json!({"ids": ["mcp/gh", "mcp/web"]})).unwrap();
        assert!(!wire.to_string().contains("one"));

        // An older peer may still send them: they are dropped here too.
        let r = call_in(
            &b,
            "put",
            &json!({"objects": {
                "mcp/gh": {"json": {"command": "gh2", "env": {"T": "one"}}},
                "mcp/web": {"json": {"url": "https://x", "headers": {"H": "one"}}}
            }}),
        )
        .unwrap();
        assert_eq!(
            read_json(&b.global_config)["mcpServers"],
            json!({"gh": {"command": "gh2", "env": {"T": "two"}}, "web": {"url": "https://x"}})
        );
        assert_eq!(r["objects"][0]["hash"], m(&b)[0]["hash"]);
        // The other clients' files on this machine are made from the whole server.
        let whole = objects_in(&Scope::personal(&b)).unwrap();
        assert!(whole
            .iter()
            .any(|(_, c)| matches!(c, Content::Json(v) if v["env"]["T"] == "two")));
    }

    #[test]
    fn other_clients_own_files_are_listed_and_travel() {
        let a = places("ca");
        let b = places("cb");
        std::fs::create_dir_all(a.home.join(".codex/prompts")).unwrap();
        std::fs::write(a.home.join(".codex/prompts/fix.md"), "fix it").unwrap();
        let m = call_in(&a, "manifest", &json!({})).unwrap();
        assert_eq!(m["objects"][0]["id"], "codex-prompt/fix");
        let wire = call_in(&a, "get", &json!({"ids": ["codex-prompt/fix"]})).unwrap();
        let r = call_in(&b, "put", &json!({"objects": wire["objects"]})).unwrap();
        assert_eq!(r["objects"][0]["hash"], m["objects"][0]["hash"]);
        assert_eq!(
            std::fs::read_to_string(b.home.join(".codex/prompts/fix.md")).unwrap(),
            "fix it"
        );
    }

    #[test]
    fn repository_harness_travels_by_key_with_its_own_paths() {
        let a = places("ra");
        let b = places("rb");
        let ra = a.home.join("work/deck");
        let rb = b.home.join("src/other-place");
        std::fs::create_dir_all(ra.join(".claude/skills/build")).unwrap();
        std::fs::create_dir_all(&rb).unwrap();
        std::fs::write(ra.join("CLAUDE.md"), "repo rules").unwrap();
        std::fs::write(ra.join(".claude/CLAUDE.md"), "more").unwrap();
        std::fs::write(ra.join("CLAUDE.local.md"), "mine only").unwrap();
        std::fs::write(ra.join(".claude/skills/build/SKILL.md"), "build").unwrap();
        std::fs::write(ra.join(".claude/settings.local.json"), "{}").unwrap();
        let root = ra.to_string_lossy().replace('\\', "/");
        std::fs::write(
            ra.join(".claude/settings.json"),
            json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": format!("{root}/x.sh")}]}]}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            ra.join(".mcp.json"),
            json!({"mcpServers": {"db": {"command": "db"}}}).to_string(),
        )
        .unwrap();
        let repos_a = json!([{"key": "deck", "root": ra}]);
        let repos_b = json!([{"key": "deck", "root": rb}]);

        let m = call_in(&a, "manifest", &json!({"repos": repos_a})).unwrap();
        let ids: Vec<&str> = m["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "@deck:instructions/.claude/CLAUDE.md",
                "@deck:instructions/CLAUDE.md",
                "@deck:mcp/db",
                "@deck:skill/build",
                "@deck:hook/Stop"
            ]
        );
        assert_eq!(m["objects"][0]["scope"], "deck");

        let wire = call_in(&a, "get", &json!({"repos": repos_a, "ids": ids})).unwrap();
        call_in(
            &b,
            "put",
            &json!({"repos": repos_b, "objects": wire["objects"]}),
        )
        .unwrap();
        let mb = call_in(&b, "manifest", &json!({"repos": repos_b})).unwrap();
        let hashes = |m: &Value| {
            m["objects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| (o["id"].clone(), o["hash"].clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(hashes(&m), hashes(&mb));
        let rbs = rb.to_string_lossy().replace('\\', "/");
        assert!(read_json(&rb.join(".claude/settings.json"))["hooks"]
            .to_string()
            .contains(&format!("{rbs}/x.sh")));
        assert!(rb.join(".claude/CLAUDE.md").is_file() && !rb.join("CLAUDE.local.md").exists());

        // A repository the call did not name cannot be written.
        assert!(call_in(&b, "put", &json!({"objects": {"@deck:skill/build": null}})).is_err());
        assert!(call_in(
            &b,
            "put",
            &json!({"repos": repos_b, "objects": {"@deck:instructions/x.md": null}})
        )
        .is_err());
        assert!(call_in(
            &b,
            "manifest",
            &json!({"repos": [{"key": "../x", "root": rb}]})
        )
        .is_err());
        // A settings file that is not JSON is never overwritten.
        std::fs::write(rb.join(".claude/settings.json"), "{ broken").unwrap();
        assert!(call_in(
            &b,
            "put",
            &json!({"repos": repos_b, "objects": {"@deck:hook/Stop": null}})
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(rb.join(".claude/settings.json")).unwrap(),
            "{ broken"
        );
    }
}
