//! A bot's own harness (`work.agent.harness`, #226): what of the user's
//! environment a whole Claude Code gets, and nothing else. Here is all that
//! can be decided without starting anything: what a profile may say, what is
//! a new right in it, which things of the node it means, the arguments of the
//! start, and whether what Claude Code says it has (`init`) is what was asked
//! for. `deck_work::limited` writes the files, the server starts it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::spec::{AgentStep, Harness, Spec};

/// The oldest Claude Code this was measured with (`tools/bot-context`).
pub const SINCE: [u64; 3] = [2, 1, 50];
/// The plugin that carries a kit: Claude Code calls what is in it `kit:NAME`.
const KIT: &str = "kit";
/// Nobody is there to answer, and the bot has its own clock.
const NEVER: [&str; 3] = ["AskUserQuestion", "CronCreate", "ScheduleWakeup"];
/// Some versions (2.1.150) add these to whatever `--tools` names; the first
/// one runs commands.
const UNASKED: [&str; 2] = ["Monitor", "PushNotification"];
/// Only with these does the stream say how much an answer was.
pub const PARTIAL: &str = "--include-partial-messages";
/// All files of `instructions` together.
const TEXT_MAX: u64 = 64 * 1024;
/// Claude Code's own agents: one of the user's may bear the same name.
pub(crate) const OWN_AGENTS: [&str; 8] = [
    "general-purpose",
    "Explore",
    "Plan",
    "statusline-setup",
    "output-style-setup",
    "claude-code-guide",
    "claude",
    "Bash",
];
/// What no `init` tells.
const UNVERIFIED: [&str; 2] = [
    "managed settings of the organisation",
    "which instructions Claude Code read",
];
/// Added to what a bot wants when the user's guards do not run in it.
pub const NO_HOOKS: &str = "to run without the PreToolUse hooks of the user's settings";
/// So many versions of a bot are known by what they had.
const KEPT: usize = 5;

/// `Task` was the name of `Agent`, and older ones know no other.
fn tool(name: &str) -> &str {
    match name {
        "Task" => "Agent",
        n => n,
    }
}

/// A name in the kit is that name: `kit:review` is `review`.
fn plain(name: &str) -> &str {
    let name = name.strip_prefix('/').unwrap_or(name);
    name.strip_prefix(KIT)
        .and_then(|n| n.strip_prefix(':'))
        .unwrap_or(name)
}

/// A server's name as it stands in the names of its tools.
fn in_tools(server: &str) -> String {
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let one = |c: char| if fits(c) { c } else { '_' };
    server.chars().map(one).collect()
}

/// A connector of the claude.ai account: it is there with the login, no
/// setting of the node names it.
fn of_account(connector: &str) -> bool {
    connector.starts_with("claude.ai ")
}

// ---- what a profile may say -------------------------------------------------

pub(crate) fn check(a: &AgentStep) -> Result<(), String> {
    let Some(h) = &a.harness else { return Ok(()) };
    let bad = |why: String| Err(format!("work.agent.harness.{why}"));
    let twice = |list: &[String]| {
        let mut seen = BTreeSet::new();
        list.iter().find(|x| !seen.insert(tool(x))).cloned()
    };
    for (name, list) in [
        ("tools", h.tools.as_deref().unwrap_or_default()),
        ("needs", &h.needs),
        ("instructions", &h.instructions),
    ] {
        if list.len() > 100 {
            return bad(format!("{name}: at most 100"));
        }
        if let Some(x) = twice(list) {
            return bad(format!("{name}: {x} is there twice"));
        }
    }
    for t in h.tools.iter().flatten() {
        if t.starts_with("mcp__") {
            return bad(format!("tools: {t} is of an MCP server: name the server in needs (`mcp/NAME`), all its tools come with it"));
        }
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_alphanumeric()) {
            return bad(format!("tools: {t} is no name of a tool (`Read`, `Bash`)"));
        }
        if NEVER.contains(&t.as_str()) {
            return bad(format!("tools: no bot has {t}"));
        }
    }
    let has = |name: &str| {
        let list = h.tools.as_ref();
        list.is_none_or(|l| l.iter().any(|t| tool(t) == name))
    };
    for need in &h.needs {
        let (kind, name) = need.split_once('/').unwrap_or((need, ""));
        let out = |p: &str| p.is_empty() || p == "." || p == ".." || p.contains(['\\', ':', '\0']);
        if name.len() > 200 || name.split('/').any(out) {
            return bad(format!("needs: {need} is not KIND/NAME"));
        }
        match kind {
            "skill" if !has("Skill") => {
                return bad(format!(
                    "needs: {need} cannot be used without the tool Skill: add it to tools"
                ));
            }
            "agent" if !has("Agent") => {
                return bad(format!(
                    "needs: {need} cannot be used without the tool Agent: add it to tools"
                ));
            }
            "skill" | "agent" | "command" | "mcp" => {}
            _ => {
                return bad(format!(
                    "needs: {need}: the kinds are skill, agent, command and mcp"
                ))
            }
        }
    }
    for path in &h.instructions {
        let inside = |c: Component| matches!(c, Component::Normal(_));
        // Also what is a way out on the other system only.
        let odd = path.contains(['\\', ':', '\0', '\n']);
        if path.is_empty() || odd || !Path::new(path).components().all(inside) {
            return bad(format!(
                "instructions: {path} is not a path inside the package or the workspace"
            ));
        }
    }
    if let Some(c) = a.connectors.iter().find(|c| c.starts_with("plugin:")) {
        return Err(format!(
            "work.agent.connectors: {c} comes with a plugin, and a harness of the bot's own takes no plugin: name an MCP server of the node instead"
        ));
    }
    Ok(())
}

/// What it is to be given of the node, `KIND/NAME`: a connector that is not
/// the account's is an ordinary server.
pub fn wanted(h: &Harness, connectors: &[String]) -> Vec<String> {
    let mut out = h.needs.clone();
    let servers = connectors.iter().filter(|c| !of_account(c));
    for need in servers.map(|c| format!("mcp/{c}")) {
        if !out.contains(&need) {
            out.push(need);
        }
    }
    out
}

/// With one of the account's, Claude Code has to look for them itself.
pub fn asks_account(connectors: &[String]) -> bool {
    connectors.iter().any(|c| of_account(c))
}

// ---- rights -----------------------------------------------------------------

const ALL_TOOLS: &str = "of its harness: every tool of Claude Code";
const EVERYTHING: &str = "everything of the user's harness";

/// What it has at hand by its own profile, one line each; without a profile
/// the one line of a whole Claude Code says it all.
pub(crate) fn rights(a: &AgentStep) -> Vec<String> {
    let Some(h) = &a.harness else {
        return Vec::new();
    };
    let of = |what: String| format!("of its harness: {what}");
    let mut out = Vec::new();
    match &h.tools {
        None => out.push(ALL_TOOLS.to_string()),
        Some(t) => out.extend(t.iter().map(|t| of(format!("tool/{}", tool(t))))),
    }
    out.extend(wanted(h, &a.connectors).into_iter().map(of));
    let account = a.connectors.iter().filter(|c| of_account(c));
    out.extend(account.map(|c| of(format!("connector/{c}"))));
    let texts = h.instructions.iter();
    out.extend(texts.map(|i| of(format!("instructions {i}"))));
    out
}

/// What `new` has at hand that `old` had not. A profile only takes away: the
/// first one is no gain, and leaving it out again is all of it.
pub(crate) fn gains(old: Option<&AgentStep>, new: &AgentStep) -> Vec<String> {
    let Some(old) = old else { return rights(new) };
    match (&old.harness, &new.harness) {
        (None, _) => Vec::new(),
        (Some(_), None) => vec![EVERYTHING.into()],
        (Some(h), Some(_)) => {
            let had = rights(old);
            let tools = h.tools.is_none();
            let mut out = rights(new);
            out.retain(|r| {
                let any_tool = tools && r.starts_with("of its harness: tool/");
                !had.contains(r) && !any_tool
            });
            out
        }
    }
}

// ---- which things of the node -------------------------------------------------

/// A thing of the node's index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Have {
    /// `<scope>/<kind>/<name>`
    pub id: String,
    pub hash: String,
    /// `mcp/NAME`: a server its tools are of.
    pub needs: Vec<String>,
    /// Why it cannot start here.
    pub broken: Option<String>,
}

/// Exactly the named ones and the servers they need, or what is missing: no
/// stand-in, nothing by its likeness. `scopes`: the workspace's project.
pub fn resolve(
    h: &Harness,
    connectors: &[String],
    scopes: &[String],
    look: &dyn Fn(&str) -> Option<Have>,
) -> Result<Vec<Have>, Vec<String>> {
    let (mut out, mut lacks) = (Vec::<Have>::new(), Vec::new());
    let mut open: std::collections::VecDeque<(String, Option<String>)> = (wanted(h, connectors)
        .into_iter())
    .map(|w| (w, None))
    .collect();
    let mut seen = BTreeSet::new();
    while let Some((need, of)) = open.pop_front() {
        if !seen.insert(need.clone()) {
            continue;
        }
        let for_it = of.map_or(String::new(), |o| format!(" ({o} needs it)"));
        let user = std::iter::once(format!("user/{need}"));
        let own = scopes.iter().map(|s| format!("{s}/{need}"));
        // Whose comes first where both have one: as in Claude Code.
        let ids: Vec<String> = match need.starts_with("skill/") {
            true => user.chain(own).collect(),
            false => own.chain(user).collect(),
        };
        let found: Vec<Have> = ids.iter().filter_map(|id| look(id)).collect();
        let is_server = need.starts_with("mcp/");
        let works = |x: &&Have| !is_server || x.broken.is_none();
        let Some(one) = found.iter().find(works) else {
            let why = found.into_iter().find_map(|x| x.broken);
            let why = why.unwrap_or_else(|| "it is not on this node".into());
            lacks.push(format!("{need}: {why}{for_it}"));
            continue;
        };
        for server in one.needs.iter().filter_map(|n| n.strip_prefix("mcp/")) {
            if connectors.iter().any(|c| in_tools(c) == server) {
                continue;
            }
            if server.starts_with("claude_ai_") {
                lacks.push(format!("{need} uses {server}, a connector of the claude.ai account: name it in work.agent.connectors"));
            } else if server.starts_with("plugin_") {
                lacks.push(format!("{need} uses {server}, a server of a plugin: a harness of the bot's own takes no plugin"));
            } else {
                open.push_back((format!("mcp/{server}"), Some(need.clone())));
            }
        }
        out.push(one.clone());
    }
    match lacks.is_empty() {
        true => Ok(out),
        false => Err(lacks),
    }
}

/// A file that was given in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub path: String,
    pub bytes: u64,
}

/// The named files as they are, each under its name: the bot's own first,
/// else that of the workspace.
pub fn instructions(
    h: &Harness,
    package: &Path,
    workspace: &Path,
) -> Result<(String, Vec<Text>), String> {
    let (mut all, mut texts, mut sum) = (String::new(), Vec::new(), 0);
    for path in &h.instructions {
        let fail = |why: String| Err(format!("instructions {path}: {why}"));
        let at = [package, workspace].into_iter().find_map(|root| {
            let root = root.canonicalize().ok()?;
            let file = root.join(path).canonicalize().ok()?;
            file.is_file().then_some((root, file))
        });
        let Some((root, file)) = at else {
            return fail("neither the bot's files nor its workspace have it".into());
        };
        // By a link, too.
        if !file.starts_with(&root) {
            return fail("it leads out of its folder".into());
        }
        let len = file.metadata().map_or(0, |m| m.len());
        if sum + len > TEXT_MAX {
            return fail("all of them together are larger than 64 KB".into());
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) => return fail(e.to_string()),
        };
        sum += text.len() as u64;
        all += &format!("\n\n# {path}\n\n{}", text.trim_end());
        texts.push(Text {
            path: path.clone(),
            bytes: text.len() as u64,
        });
    }
    Ok((all, texts))
}

// ---- the user's settings --------------------------------------------------------

/// What the settings of the user and the project say that a run without them
/// has to keep, or has to be told about.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Theirs {
    /// `deny`, and `ask` too: nobody is there to be asked.
    pub deny: Vec<String>,
    /// The events of their hooks: those do not run.
    pub hooks_off: Vec<String>,
    /// Set there and not taken over, by name.
    pub left: Vec<String>,
    /// Servers they switch off, by name.
    pub servers_off: Vec<String>,
    /// Servers they switch off by command or address, in this file.
    pub servers_by: Option<String>,
}

/// One settings file, and the folder a rule like `Read(/docs/**)` starts at.
pub struct File {
    pub path: PathBuf,
    pub base: PathBuf,
}

/// Those a Claude Code in `folders` would read: the user's, and the shared and
/// the local one of each folder.
pub fn settings_files(claude_home: &Path, folders: &[PathBuf]) -> Vec<File> {
    let mut out = vec![File {
        path: claude_home.join("settings.json"),
        base: claude_home.into(),
    }];
    let mut seen = BTreeSet::new();
    for dir in folders.iter().filter(|d| seen.insert((*d).clone())) {
        let named = ["settings.json", "settings.local.json"];
        out.extend(named.map(|name| File {
            path: dir.join(".claude").join(name),
            base: dir.clone(),
        }));
    }
    out
}

/// A rule as it has to stand in a file elsewhere: `/x` is a path from where its
/// own file counts, which nobody says the same way of the user's, so it is
/// both that and from the folder; `Skill(x)` means the one in the kit too.
fn moved(rule: &str, bases: &[&Path]) -> Vec<String> {
    let inner = rule.split_once('(').and_then(|(tool, rest)| {
        let what = rest.strip_suffix(')')?;
        Some((tool, what))
    });
    match inner {
        Some((
            tool @ ("Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Glob" | "Grep"),
            path,
        )) if path.starts_with('/') && !path.starts_with("//") => {
            let from = |base: &&Path| {
                let mut base = base.to_string_lossy().replace('\\', "/");
                if base.as_bytes().get(1) == Some(&b':') {
                    // `C:/x` is `//c/x` in a rule.
                    base = format!("{}{}", base[..1].to_lowercase(), &base[2..]);
                }
                let base = base.trim_matches('/');
                match base.is_empty() {
                    true => format!("{tool}(/{path})"),
                    false => format!("{tool}(//{base}{path})"),
                }
            };
            bases.iter().map(from).collect()
        }
        Some((kind @ ("Skill" | "Agent" | "Task"), name)) if !name.contains(':') => {
            vec![rule.into(), format!("{kind}({KIT}:{name})")]
        }
        _ => vec![rule.into()],
    }
}

/// One that is there and cannot be read is an error: it may forbid something.
pub fn theirs(files: &[File], folder: &Path) -> Result<Theirs, String> {
    let mut out = Theirs::default();
    let mut add = |rule: String| {
        if !out.deny.contains(&rule) {
            out.deny.push(rule);
        }
    };
    let mut hooks = BTreeSet::new();
    for File { path, base } in files {
        let fail = |why: String| format!("the settings {}: {why}", path.display());
        let text = match std::fs::read_to_string(path) {
            Ok(t) if t.trim().is_empty() => continue,
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(fail(e.to_string())),
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let all: Value = serde_json::from_str(text).map_err(|e| fail(e.to_string()))?;
        if !all.is_object() {
            return Err(fail("not an object".into()));
        }
        // A run with a harness of its own works in that mode or not at all.
        if all["permissions"]["disableBypassPermissionsMode"] == "disable" {
            return Err(fail(
                "it switches off bypassPermissions, and a bot with a harness of its own works in that mode only".into(),
            ));
        }
        let off = all["disabledMcpjsonServers"]
            .as_array()
            .into_iter()
            .flatten();
        let off = off.filter_map(Value::as_str).map(str::to_string);
        out.servers_off.extend(off);
        for one in all["deniedMcpServers"].as_array().into_iter().flatten() {
            match one["serverName"].as_str() {
                Some(name) => out.servers_off.push(name.into()),
                None => out.servers_by = Some(path.display().to_string()),
            }
        }
        for list in ["deny", "ask"] {
            let rules = &all["permissions"][list];
            if rules.is_null() {
                continue;
            }
            let rules = rules.as_array();
            for rule in rules.ok_or_else(|| fail(format!("permissions.{list} is no list")))? {
                let rule = rule.as_str();
                let rule = rule.ok_or_else(|| fail(format!("permissions.{list} is not known")))?;
                moved(rule, &[base, folder]).into_iter().for_each(&mut add);
            }
        }
        for (event, list) in all["hooks"].as_object().into_iter().flatten() {
            if list.as_array().is_some_and(|l| !l.is_empty()) {
                hooks.insert(event.clone());
            }
        }
        let of = |what: &str| format!("{what} of {}", path.display());
        if let Some(env) = all["env"].as_object().filter(|e| !e.is_empty()) {
            // Never a value: it may be a key.
            let names: Vec<&str> = env.keys().map(String::as_str).collect();
            out.left
                .push(format!("{}: {}", of("env"), names.join(", ")));
        }
        let plugins = all["enabledPlugins"].as_object().into_iter().flatten();
        let plugins: Vec<&str> = plugins
            .filter(|(_, on)| **on != false)
            .map(|(name, _)| name.as_str())
            .collect();
        if !plugins.is_empty() {
            let line = format!("{}, their hooks too: {}", of("plugins"), plugins.join(", "));
            out.left.push(line);
        }
        for key in ["apiKeyHelper", "sandbox"] {
            if !all[key].is_null() {
                out.left.push(of(key));
            }
        }
    }
    out.hooks_off = hooks.into_iter().collect();
    Ok(out)
}

impl Theirs {
    /// Calls the user's own guards would have looked at.
    pub fn guards(&self) -> bool {
        self.hooks_off.iter().any(|e| e == "PreToolUse")
    }

    /// What the run would have though the user or the project switched it off.
    pub fn forbids(&self, found: &[Have], connectors: &[String]) -> Vec<String> {
        let of = |h: &Have| h.id.rsplit_once("mcp/").map(|(_, n)| n.to_string());
        let mut names: Vec<String> = found.iter().filter_map(of).collect();
        names.extend(connectors.iter().cloned());
        names.sort_unstable();
        names.dedup();
        let off = names.iter().filter(|n| self.servers_off.contains(n));
        let mut out: Vec<String> = off
            .map(|n| format!("mcp/{n}: the settings there switch it off"))
            .collect();
        if let (Some(file), false) = (&self.servers_by, names.is_empty()) {
            out.push(format!(
                "{file} forbids servers by command or address, and whether {} is one of them cannot be told",
                names.join(", ")
            ));
        }
        out
    }
}

/// The one settings file of the run: ICE as in every chat, the servers there
/// may be, and what the user forbids. `None` for the servers: not to be said.
///
/// A name with other letters would make versions before 2.1.300 drop the whole
/// file without a word, ICE with it (measured): such a list is left out, and
/// `--strict-mcp-config` and `init` hold the line alone.
pub fn settings(ice: &Value, servers: Option<&[String]>, deny: &[String]) -> Value {
    let mut out = ice.clone();
    out["permissions"] = json!({ "deny": deny });
    let named = servers.filter(|l| l.iter().all(|s| !s.is_empty() && in_tools(s) == **s));
    if let Some(list) = named {
        let list: Vec<Value> = list.iter().map(|s| json!({ "serverName": s })).collect();
        out["allowedMcpServers"] = json!(list);
    }
    out
}

/// The other connectors of the account, as far as Claude Code noted them in
/// its own file: rules that take their tools away.
pub fn others_of_account(global: &Value, connectors: &[String]) -> Vec<String> {
    let known = global["claudeAiMcpEverConnected"].as_array();
    let known = known.into_iter().flatten().filter_map(Value::as_str);
    known
        .filter(|c| of_account(c) && !connectors.iter().any(|x| x == c))
        .map(|c| format!("mcp__{}", in_tools(c)))
        .collect()
}

// ---- the start --------------------------------------------------------------

/// Where the files of one run are.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    pub settings: PathBuf,
    pub plugin: PathBuf,
    pub mcp: PathBuf,
    /// The whole text that is added to the system prompt: as an argument it
    /// would be too long for Windows.
    pub system: PathBuf,
    pub tmp: PathBuf,
}

/// One start of a whole Claude Code.
#[derive(Debug, Clone, Copy, Default)]
pub struct Start<'a> {
    pub mode: &'a str,
    /// The settings file with ICE's hook.
    pub ice: &'a str,
    pub also: Option<&'a str>,
    pub model: Option<&'a str>,
    pub system: Option<&'a str>,
    pub connectors: &'a [String],
    pub own: Option<(&'a Harness, &'a Placed)>,
}

/// The arguments of `claude`. Without a profile they are those of before there
/// was one.
pub fn args(s: &Start) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |list: &[&str]| out.extend(list.iter().map(|x| x.to_string()));
    let path = |p: &Path| p.to_string_lossy().into_owned();
    add(&[
        "-p",
        "--no-session-persistence",
        "--permission-mode",
        s.mode,
    ]);
    add(&["--output-format", "stream-json", "--verbose", PARTIAL]);
    match s.own {
        None => add(&["--settings", s.ice]),
        Some((_, at)) => add(&["--settings", &path(&at.settings)]),
    }
    let mut never = NEVER.to_vec();
    if let Some((Harness { tools: Some(t), .. }, _)) = s.own {
        never.extend(UNASKED.iter().filter(|u| !t.iter().any(|t| t == *u)));
    }
    add(&["--disallowedTools", &never.join(",")]);
    if let Some((h, at)) = s.own {
        add(&["--setting-sources", ""]);
        add(&["--plugin-dir", &path(&at.plugin)]);
        add(&["--mcp-config", &path(&at.mcp)]);
        if !asks_account(s.connectors) {
            add(&["--strict-mcp-config"]);
        }
        if let Some(tools) = &h.tools {
            // The old name: every version knows it.
            let old = |t: &String| if tool(t) == "Agent" { "Task" } else { t }.to_string();
            let tools: Vec<String> = tools.iter().map(old).collect();
            add(&["--tools", &tools.join(",")]);
        }
    } else if let Some(also) = s.also {
        // (In BYPASS it may go there anyway; with a profile nothing of that
        // folder's `.claude` is to come along.)
        add(&["--add-dir", also]);
    }
    if let Some(m) = s.model.filter(|m| !m.is_empty()) {
        add(&["--model", m]);
    }
    match (s.own, s.system) {
        (Some((_, at)), _) => add(&["--append-system-prompt-file", &path(&at.system)]),
        (None, Some(text)) => add(&["--append-system-prompt", text]),
        (None, None) => {}
    }
    out
}

/// What a profile adds to the environment; without one: nothing.
pub fn env(own: Option<&Placed>) -> Vec<(&'static str, String)> {
    let Some(at) = own else { return Vec::new() };
    let tmp = at.tmp.to_string_lossy().into_owned();
    let off = [
        "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
        "CLAUDE_CODE_DISABLE_CLAUDE_MDS",
        "CLAUDE_CODE_DISABLE_BUNDLED_SKILLS",
    ];
    let mut out: Vec<_> = off.map(|name| (name, "1".to_string())).into();
    out.extend(["TMPDIR", "TEMP", "TMP"].map(|name| (name, tmp.clone())));
    out
}

// ---- what `init` says -----------------------------------------------------------

/// What the run was given, for the comparison with what it has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Given {
    /// `skill/review` and its hash.
    pub items: BTreeMap<String, String>,
    pub texts: Vec<Text>,
    pub theirs: Theirs,
    /// The names of the user's and the project's own.
    pub skills: Vec<String>,
    pub agents: Vec<String>,
}

impl Given {
    fn of(&self, kind: &str) -> Vec<&str> {
        let names = self.items.keys();
        names
            .filter_map(|n| n.strip_prefix(kind)?.strip_prefix('/'))
            .collect()
    }
}

fn version(text: &str) -> Option<[u64; 3]> {
    let core = text.split(['-', '+', ' ']).next()?;
    let parts: Vec<u64> = core
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// What Claude Code says it has, for `Sign::Has`, and why it must not work
/// with that. Never the whole environment instead of what was asked for.
pub fn verdict(
    h: &Harness,
    connectors: &[String],
    given: &Given,
    init: &Value,
) -> (Value, Result<(), String>) {
    let list = |name: &str| -> Vec<&str> {
        let all = init[name].as_array().into_iter().flatten();
        all.filter_map(|x| x.as_str().or(x["name"].as_str()))
            .collect()
    };
    let said = init["claude_code_version"].as_str().unwrap_or("");
    let ours = |name: &&str| plain(name) != *name;
    let is_command = |name: &str| {
        let mut all = given.of("command").into_iter();
        all.any(|c| c.replace('/', ":") == name)
    };
    let all_tools = list("tools");
    let mut tools: Vec<&str> = all_tools
        .iter()
        .filter(|t| !t.starts_with("mcp__"))
        .map(|t| tool(t))
        .collect();
    tools.sort_unstable();
    let (skills, agents, servers) = (list("skills"), list("agents"), list("mcp_servers"));
    let commands = list("slash_commands");
    let has = |name: &str| {
        let mut all = skills.iter().chain(&commands).filter(|n| ours(n));
        all.any(|x| plain(x) == name)
    };
    let status = |name: &str| {
        let all = init["mcp_servers"].as_array().into_iter().flatten();
        let mut one = all.filter(|s| s["name"].as_str() == Some(name));
        one.next()
            .map(|s| s["status"].as_str().unwrap_or("unknown"))
    };
    let own: Vec<&str> = skills
        .iter()
        .filter(|s| !ours(s) && !s.contains(':') && !given.skills.iter().any(|u| u == *s))
        .copied()
        .collect();
    let mut unverified: Vec<String> = UNVERIFIED.map(String::from).into();
    let left = given.theirs.left.iter();
    unverified.extend(left.map(|l| format!("not taken over: {l}")));
    let mut wants: Vec<&str> = given.of("mcp");
    wants.extend(connectors.iter().map(String::as_str));
    // Still on its way: the first use waits for it.
    let pending = wants.iter().filter(|s| status(s) == Some("pending"));
    let pending: BTreeSet<&&str> = pending.collect();
    unverified.extend(pending.iter().map(|s| format!("mcp/{s} still connects")));
    let kit = |all: &[&str]| -> Vec<String> {
        let all = all.iter().filter(|n| ours(n)).map(|n| plain(n).to_string());
        all.filter(|n| !is_command(n)).collect()
    };
    let there: Vec<&str> = given.of("command").into_iter().collect();
    let there: Vec<&str> = there
        .into_iter()
        .filter(|c| has(&c.replace('/', ":")))
        .collect();
    let mut got = json!({
        "claude": said, "tools": tools, "skills": kit(&skills), "agents": kit(&agents), "commands": there,
        "servers": servers, "instructions": given.texts, "hooks_off": given.theirs.hooks_off,
    });
    for name in ["skills", "agents", "servers"] {
        // In which order they came up says nothing.
        if let Some(list) = got[name].as_array_mut() {
            list.sort_by_key(|x| x.as_str().map(str::to_string));
        }
    }
    let told = json!({ "got": got, "own": own, "unverified": unverified, "hashes": given.items });

    let judge = || {
        let since = SINCE.map(|n| n.to_string()).join(".");
        match version(said) {
            None => return Err(format!("Claude Code does not say its version: a harness of the bot's own needs {since} or newer")),
            Some(v) if v < SINCE => return Err(format!("Claude Code {said} is too old for a harness of the bot's own: {since} or newer is needed")),
            Some(_) => {}
        }
        let memory = &init["memory_paths"];
        if memory.as_object().is_some_and(|m| !m.is_empty())
            || memory.as_array().is_some_and(|m| !m.is_empty())
        {
            return Err("the user's memory is in its context, though it was switched off".into());
        }
        if let Some(asked) = &h.tools {
            let asked: Vec<&str> = asked.iter().map(|t| tool(t)).collect();
            if let Some(t) = asked.iter().find(|t| !tools.contains(t)) {
                let by_rule = given.theirs.deny.iter().any(|d| tool(d) == *t);
                return Err(match by_rule {
                    true => format!("the tool {t} is forbidden by the settings of the user or the project (deny or ask)"),
                    false => format!("there is no tool {t} in Claude Code {said}"),
                });
            }
            if let Some(t) = tools.iter().find(|t| !asked.contains(t)) {
                return Err(format!(
                    "the tool {t} is there, and the bot's harness does not name it"
                ));
            }
        }
        for name in given.items.keys() {
            let (kind, short) = name.split_once('/').unwrap_or((name, ""));
            let short = short.replace('/', ":");
            let there = match kind {
                "agent" => agents.iter().any(|a| ours(a) && plain(a) == short),
                "mcp" => true,
                _ => has(&short),
            };
            if !there {
                return Err(format!(
                    "{name} was given to Claude Code, and it does not have it"
                ));
            }
        }
        for s in &wants {
            match status(s) {
                Some("connected" | "pending") => {}
                Some(how) => return Err(format!("{s} is not connected ({how})")),
                None => return Err(format!("{s} is not among the servers Claude Code has")),
            }
        }
        for s in servers.iter().filter(|s| !wants.contains(s)) {
            let its = format!("mcp__{}", in_tools(s));
            let silent = given.theirs.deny.contains(&its)
                && !all_tools.iter().any(|t| t.starts_with(&format!("{its}__")));
            if !silent {
                return Err(format!(
                    "the server {s} is there, and the bot's harness does not name it"
                ));
            }
        }
        let plugins = init["plugins"].as_array().into_iter().flatten();
        for p in plugins {
            let name = p["name"].as_str().unwrap_or("?");
            if name != KIT && p["path"] != "builtin" {
                return Err(format!(
                    "the plugin {name} is there, and a harness of the bot's own takes none"
                ));
            }
        }
        let foreign = |what: &str, all: &[&str], users: &[String]| {
            let user = |n: &&&str| users.iter().any(|u| u == **n);
            let odd = |n: &&&str| !ours(n) && (n.contains(':') || user(n));
            all.iter().find(odd).map(|n| {
                format!(
                    "the {what} {n} of the user's is there, and the bot's harness does not name it"
                )
            })
        };
        let users: Vec<String> = given
            .agents
            .iter()
            .filter(|a| !OWN_AGENTS.contains(&a.as_str()))
            .cloned()
            .collect();
        let odd = foreign("Skill", &skills, &given.skills).or(foreign("agent", &agents, &users));
        odd.map_or(Ok(()), Err)
    };
    let judged = judge();
    (told, judged)
}

/// Is `/name` there? Of a kit under the kit's name.
pub fn has_command(init: &Value, name: &str, own: bool) -> bool {
    ["slash_commands", "skills"].iter().any(|list| {
        let all = init[*list].as_array().into_iter().flatten();
        let mut all = all.filter_map(Value::as_str);
        all.any(|x| x == name || (own && plain(x) == name))
    })
}

/// What a call was of, for `Sign::Used`: `Read`, `skill/x`, `agent/x`,
/// `mcp/x`. Names only, never what it was called with. `servers`: as `init`
/// names them.
pub fn used(name: &str, input: &Value, servers: &[String]) -> String {
    let said = |keys: &[&str], kind: &str| {
        let one = keys.iter().find_map(|k| input[*k].as_str());
        let one = one.and_then(|n| n.split_whitespace().next()).map(plain);
        one.filter(|n| !n.is_empty() && n.len() <= 200)
            .map(|n| format!("{kind}/{n}"))
    };
    let of = match name {
        "Skill" => said(&["skill", "command"], "skill"),
        "Task" | "Agent" => said(&["subagent_type"], "agent"),
        _ => name.strip_prefix("mcp__").map(|rest| {
            let its = |s: &&String| {
                rest.strip_prefix(&in_tools(s))
                    .is_some_and(|r| r.is_empty() || r.starts_with("__"))
            };
            let known = servers.iter().filter(its).max_by_key(|s| s.len());
            let short = rest.split("__").next().unwrap_or(rest);
            format!("mcp/{}", known.map_or(short, String::as_str))
        }),
    };
    of.unwrap_or_else(|| tool(name).chars().take(200).collect())
}

// ---- what a bot is known to have -------------------------------------------------

/// What a version had at hand when it was last seen to start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub got: Value,
    pub own: Vec<String>,
    pub unverified: Vec<String>,
    /// The hashes of what its trial was given, and of what it has now.
    pub tried: BTreeMap<String, String>,
    pub hashes: BTreeMap<String, String>,
}

/// By version.
pub type Known = BTreeMap<u32, Seen>;

/// Takes in what `Sign::Has` told of `version`. `false`: nothing new, nothing
/// to write.
pub fn heard(known: &Known, version: u32, has: &Value, trial: bool) -> Option<Known> {
    let mut now: Seen = serde_json::from_value(has.clone()).ok()?;
    let had = known.get(&version);
    now.tried = match had {
        Some(had) if !trial && !had.tried.is_empty() => had.tried.clone(),
        _ => now.hashes.clone(),
    };
    // That a server still connects comes and goes.
    let same = |a: &Seen| Seen {
        unverified: Vec::new(),
        ..a.clone()
    };
    if had.is_some_and(|had| same(had) == same(&now)) {
        return None;
    }
    let mut all = known.clone();
    all.insert(version, now);
    while all.len() > KEPT {
        let old = *all.keys().find(|v| **v != version)?;
        all.remove(&old);
    }
    Some(all)
}

/// `harness` in `check`, a trial and `get`: `null` for a bot without a profile.
pub fn shown(spec: &Spec, seen: Option<&Seen>) -> Option<Value> {
    let (a, _) = spec.whole()?;
    let asked = a.harness.as_ref()?;
    let Some(seen) = seen else {
        return Some(
            json!({ "asked": asked, "got": null, "own": [], "unverified": UNVERIFIED, "changed": [] }),
        );
    };
    // The same name, another content: the bot goes on, and the user sees it.
    let changed: Vec<&String> = (seen.hashes.iter())
        .filter(|(name, hash)| seen.tried.get(*name) != Some(hash))
        .map(|(name, _)| name)
        .collect();
    Some(json!({
        "asked": asked, "got": seen.got, "own": seen.own, "unverified": seen.unverified, "changed": changed,
    }))
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
