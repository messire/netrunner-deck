//! What of the harness is there, may be used by this task, and works now:
//! three questions, three answers (ADR 0018). In memory, over
//! `harness_sync::read` and `harness_clients::read`, and over what the
//! server hands in ([`Item`]): this crate knows neither catalogue nor policy.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::harness::split_frontmatter;
use crate::harness_sync::{self, Content, Obj, Places, Repo, Scope};

/// So many a brief names at most.
pub const IN_BRIEF: usize = 8;

/// One thing the index knows. A body is read only by `get` and `use`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// `<scope>/<kind>/<name>`
    pub id: String,
    /// `skill`, `agent`, `command`, `mcp`, `role`, `learned`, ...
    pub kind: String,
    /// `user`, a project's key, or `task/<id>`.
    pub scope: String,
    pub name: String,
    pub about: String,
    /// More words to find it by: signs of a learned item, tools of a server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Of its content: what a kit keeps.
    pub hash: String,
    /// The clients that take it as it is: `claude`, `codex`, `copilot`, `gemini`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<String>,
    /// What it cannot do without: `mcp/<name>`, `program/<name>`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The tools it asks for, by its own words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Who made it, when that is not the user's own file: `builtin`, `agent`...
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Works {
    Yes,
    No {
        why: String,
    },
    #[default]
    NotTried,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    #[serde(flatten)]
    pub item: Item,
    pub works: Works,
    /// Higher is nearer to the words that were asked for.
    pub score: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    pub words: String,
    pub kind: Option<String>,
    pub limit: Option<usize>,
}

/// The reply of `deck.harness.find`. What a policy hides is left out before
/// ranking, and nothing says that there was more.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub items: Vec<Found>,
}

/// The reply of `deck.harness.get` and `.use`. `use` notes that the task took it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Whole {
    pub item: Item,
    pub works: Works,
    /// Material to read, never a system prompt.
    pub text: String,
    /// Files beside it, by their path in its folder.
    pub files: Vec<String>,
}

/// May this caller see the item?
pub type May<'a> = &'a dyn Fn(&Item) -> bool;

/// The boundary to the index.
pub trait Index: Send + Sync {
    fn find(&self, find: &Find, may: May) -> Vec<Found>;
    /// `None`: not there, or not for this caller; it does not say which.
    fn get(&self, id: &str, may: May) -> Option<Whole>;
}

/// So many a search gives at most, whatever was asked for.
const MOST: usize = 50;

/// Kinds one picks from. Instructions, rules, settings and hooks are loaded
/// or run by themselves.
const PICKED: [&str; 13] = [
    "skill",
    "agent",
    "command",
    "mcp",
    "codex-prompt",
    "codex-mcp",
    "copilot-agent",
    "copilot-skill",
    "copilot-mcp",
    "gemini-command",
    "gemini-skill",
    "gemini-mcp",
    "agents-skill",
];

/// How the files were when they were read, and what was in them.
type Read = (u64, Arc<Vec<Item>>);

/// The harness on this node's disk, for the personal scope and the projects a
/// caller is in. Read again when one of its files changed.
pub struct Live {
    places: Places,
    kept: Mutex<BTreeMap<Vec<PathBuf>, Read>>,
}

impl Live {
    pub fn new(places: Places) -> Live {
        Live {
            places,
            kept: Mutex::default(),
        }
    }

    /// Of this machine's user.
    pub fn here() -> Live {
        Live::new(Places::from_env())
    }

    fn scopes(&self, projects: &[Repo]) -> Vec<Scope> {
        let one = std::iter::once(Scope::personal(&self.places));
        one.chain(
            projects
                .iter()
                .filter_map(|r| Scope::repo(&self.places, r).ok()),
        )
        .collect()
    }

    fn items(&self, projects: &[Repo]) -> Arc<Vec<Item>> {
        let scopes = self.scopes(projects);
        let now = stamp(&self.places, &scopes);
        let key: Vec<PathBuf> = projects.iter().map(|r| r.root.clone()).collect();
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((then, items)) = kept.get(&key) {
            if *then == now {
                return Arc::clone(items);
            }
        }
        // One broken file does not stop a task: what can be read is offered,
        // and read again until all of it can.
        let read = harness_sync::read(&scopes);
        let items = read
            .objects
            .iter()
            .filter(|(o, _)| PICKED.contains(&o.kind.as_str()));
        let items = Arc::new(items.map(|(o, c)| item_of(o, c)).collect::<Vec<_>>());
        if read.failed.is_empty() {
            kept.insert(key, (now, Arc::clone(&items)));
        } else {
            eprintln!("harness index: {}", read.failed.join("; "));
        }
        items
    }

    /// The content of an item as it is on this machine, for a kit, and its hash
    /// as the index gives it: an MCP server with its keys, which are not in the
    /// hash, and paths as they are here. Never for a reply.
    pub fn content(&self, projects: &[Repo], id: &str) -> Option<(String, Content)> {
        for scope in self.scopes(projects) {
            let mut all = harness_sync::read_in(&scope).objects;
            let own = scope.clients.iter().map(crate::harness_clients::read);
            all.extend(own.flat_map(|read| read.objects));
            if let Some((o, c)) = all.into_iter().find(|(o, _)| id_of(o) == id) {
                return Some(match c {
                    // By the same part of it as in the index.
                    Content::Json(v) => (
                        harness_sync::hash(&Content::Json(harness_sync::mcp_public(&v))),
                        Content::Json(harness_sync::tokens_in(&v, &scope.tokens)),
                    ),
                    c => (o.hash, c),
                });
            }
        }
        None
    }

    /// The names of all of Claude's skills, whoever may see them: to switch off.
    pub fn skills(&self, projects: &[Repo]) -> Vec<String> {
        self.names(projects, "skill")
    }

    /// The same for any kind of thing.
    pub fn names(&self, projects: &[Repo], kind: &str) -> Vec<String> {
        let all = self.items(projects);
        let of = all.iter().filter(|i| i.kind == kind);
        of.map(|i| i.name.clone()).collect()
    }

    /// The index for one caller: the disk, and what the server hands in.
    pub fn with<'a>(&'a self, projects: &'a [Repo], extra: Vec<Whole>) -> impl Index + 'a {
        Here {
            live: self,
            projects,
            extra,
        }
    }
}

struct Here<'a> {
    live: &'a Live,
    projects: &'a [Repo],
    extra: Vec<Whole>,
}

impl Index for Here<'_> {
    fn find(&self, find: &Find, may: May) -> Vec<Found> {
        let disk = self.live.items(self.projects);
        let all = disk.iter().map(|i| (i, None));
        let all = all.chain(self.extra.iter().map(|w| (&w.item, Some(&w.works))));
        // First what the caller may not see: neither the weight of a word nor
        // what is missing somewhere else may tell of it.
        let seen: Vec<_> = all.filter(|(i, _)| may(i)).collect();
        let there = there(seen.iter().map(|(i, _)| *i));
        let found = rank(&seen, find);
        let mut found: Vec<Found> = found
            .into_iter()
            .map(|(item, works, score)| Found {
                works: works.cloned().unwrap_or_else(|| works_now(item, &there)),
                item: item.clone(),
                score,
            })
            .collect();
        // What does not work is named, after all that may.
        found.sort_by_key(|f| matches!(f.works, Works::No { .. }));
        found.truncate(find.limit.unwrap_or(IN_BRIEF).min(MOST));
        found
    }

    fn get(&self, id: &str, may: May) -> Option<Whole> {
        if let Some(whole) = self.extra.iter().find(|w| w.item.id == id) {
            return may(&whole.item).then(|| whole.clone());
        }
        let disk = self.live.items(self.projects);
        let item = disk.iter().find(|i| i.id == id).filter(|i| may(i))?;
        let there = there(disk.iter().filter(|i| may(i)));
        let (text, files) = match self.live.content(self.projects, id)?.1 {
            // Arguments, addresses and settings may hold a key: its program or
            // its host is all that is said.
            _ if plain_kind(&item.kind) == "mcp" => (item.about.clone(), Vec::new()),
            Content::Json(_) => return None,
            Content::Files(files) => {
                let main = main_file(&files)?;
                let text = String::from_utf8_lossy(&files[&main]).into_owned();
                (text, files.into_keys().filter(|f| *f != main).collect())
            }
        };
        Some(Whole {
            works: works_now(item, &there),
            item: item.clone(),
            text,
            files,
        })
    }
}

/// `SKILL.md`, or the only file there is.
pub fn main_file(files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let skill = files
        .contains_key("SKILL.md")
        .then(|| "SKILL.md".to_string());
    skill.or_else(|| files.keys().next().cloned())
}

fn id_of(o: &Obj) -> String {
    let scope = if o.scope.is_empty() { "user" } else { &o.scope };
    format!("{scope}/{}/{}", o.kind, o.name)
}

/// `skill/review`: how a role and another item call what they need. The same
/// kind of thing in another client's folder has the same name.
pub fn need_of(item: &Item) -> String {
    format!("{}/{}", plain_kind(&item.kind), item.name)
}

/// `copilot-skill` is a skill too.
pub fn plain_kind(kind: &str) -> &str {
    kind.rsplit('-').next().unwrap_or(kind)
}

fn item_of(o: &Obj, content: &Content) -> Item {
    let front = match content {
        Content::Files(files) => main_file(files)
            .and_then(|main| String::from_utf8(files[&main].clone()).ok())
            .and_then(|text| split_frontmatter(&text).map(|(fm, _)| fm.to_string())),
        Content::Json(_) => None,
    };
    let field = |keys: &[&str]| {
        let mut lines = front.as_deref().unwrap_or("").lines();
        let v = lines.find_map(|l| {
            let (k, v) = l.split_once(':')?;
            keys.contains(&k)
                .then(|| v.trim().trim_matches(['"', '\'', '[', ']']))
        });
        v.filter(|v| !v.is_empty()).map(str::to_string)
    };
    let tools = field(&["allowed-tools", "tools"]).unwrap_or_default();
    let tools: Vec<String> = tools
        .split(',')
        .map(|t| t.trim().trim_matches(['"', '\'']).to_string())
        .filter(|t| !t.is_empty())
        .collect();
    let mut needs: Vec<String> = tools
        .iter()
        .filter_map(|t| t.strip_prefix("mcp__")?.split("__").next())
        .map(|server| format!("mcp/{server}"))
        .collect();
    let mut about = o.description.clone().unwrap_or_default();
    let toml = |files: &BTreeMap<String, Vec<u8>>| {
        // One table of Codex's settings: the two plain values this asks for.
        let text = String::from_utf8_lossy(&files[&main_file(files)?]).into_owned();
        let value = |key: &str| {
            let mut lines = text.lines().filter_map(|l| l.split_once('='));
            let (_, v) = lines.find(|(k, _)| k.trim() == key)?;
            let v = v.trim().strip_prefix(['"', '\''])?;
            Some(v.split(['"', '\'']).next()?.replace("\\\\", "\\"))
        };
        Some(serde_json::json!({ "command": value("command"), "url": value("url") }))
    };
    let server = match content {
        Content::Json(server) => Some(server.clone()),
        Content::Files(files) if plain_kind(&o.kind) == "mcp" => toml(files),
        Content::Files(_) => None,
    };
    if let Some(server) = server {
        about = "MCP server".into();
        // The arguments may hold a key: only the program or the host is named.
        if let Some(command) = server["command"].as_str() {
            needs.push(format!("program/{command}"));
            let name = command.rsplit(['/', '\\']).next().unwrap_or(command);
            about = format!("MCP server, started with {name}");
        } else if let Some(url) = server["url"].as_str() {
            let host = url.split("://").nth(1).unwrap_or("");
            let host = host.split(['/', '?', '#']).next().unwrap_or("");
            let host = host.rsplit('@').next().unwrap_or("");
            about = format!("MCP server at {host}");
        }
    }
    needs.sort_unstable();
    needs.dedup();
    let clients: &[&str] = match o.kind.split_once('-') {
        None => &["claude"],
        Some(("codex", _)) => &["codex"],
        Some(("copilot", _)) => &["copilot"],
        Some(("gemini", _)) => &["gemini"],
        Some(_) => &["codex", "copilot", "gemini"],
    };
    Item {
        id: id_of(o),
        kind: o.kind.clone(),
        scope: if o.scope.is_empty() {
            "user".into()
        } else {
            o.scope.clone()
        },
        name: o.name.clone(),
        about,
        words: Vec::new(),
        hash: o.hash.clone(),
        clients: clients.iter().map(|c| c.to_string()).collect(),
        needs,
        tools,
        version: field(&["version"]),
        origin: None,
    }
}

/// What another item may count on, by [`need_of`].
fn there<'a>(all: impl Iterator<Item = &'a Item>) -> BTreeSet<String> {
    let none = BTreeSet::new();
    let starts = |i: &&Item| {
        plain_kind(&i.kind) != "mcp" || !matches!(works_now(i, &none), Works::No { .. })
    };
    all.filter(starts).map(need_of).collect()
}

/// Without starting anything: a server whose program is there may still fail.
fn works_now(item: &Item, there: &BTreeSet<String>) -> Works {
    for need in &item.needs {
        let missing = match need.strip_prefix("program/") {
            Some(program) => !has_program(program),
            None => !there.contains(need),
        };
        if missing {
            return Works::No {
                why: format!("{need} is not to be had here"),
            };
        }
    }
    match plain_kind(&item.kind) {
        "mcp" => Works::NotTried,
        _ => Works::Yes,
    }
}

fn has_program(name: &str) -> bool {
    let there = |p: &Path| {
        let ext = |x: &str| {
            let mut p = p.as_os_str().to_owned();
            p.push(x);
            PathBuf::from(p).is_file()
        };
        p.is_file() || (cfg!(windows) && [".exe", ".cmd", ".bat"].into_iter().any(ext))
    };
    if name.contains(['/', '\\']) {
        return there(Path::new(name));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|d| there(&d.join(name)))
}

// ---- words -----------------------------------------------------------------

fn words(text: &str) -> BTreeSet<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|w| w.chars().count() > 1);
    words.map(str::to_lowercase).collect()
}

/// `reviews` and `reviewing` are one word, `commit` and `common` are not.
fn alike(a: &str, b: &str) -> bool {
    let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let rest = |w: &str| w.chars().count() - same;
    let (short, long) = (rest(a).min(rest(b)), rest(a).max(rest(b)));
    long == 0 || (same >= 4 && (short == 0 || (short == 1 && long <= 3)))
}

type Seen<'a> = (&'a Item, Option<&'a Works>);

/// The nearest first; without words all of the kind, by name.
fn rank<'a>(all: &[Seen<'a>], find: &Find) -> Vec<(&'a Item, Option<&'a Works>, f64)> {
    let asked = words(&find.words);
    let kind = find.kind.as_deref();
    let of_kind = |i: &Item| kind.is_none_or(|k| k == i.kind || k == plain_kind(&i.kind));
    let texts: Vec<_> = all
        .iter()
        .filter(|(i, _)| of_kind(i))
        .map(|(i, w)| {
            let fields = [
                (3.0, words(&i.name)),
                (2.0, words(&i.words.join(" "))),
                (1.0, words(&i.about)),
            ];
            (*i, *w, fields)
        })
        .collect();
    let weight = |fields: &[(f64, BTreeSet<String>); 3], word: &str| {
        let hit = |of: &BTreeSet<String>| of.iter().any(|w| alike(w, word));
        fields
            .iter()
            .filter(|(_, of)| hit(of))
            .map(|(n, _)| n)
            .sum::<f64>()
    };
    // A word that half of them have says little.
    let rare: Vec<(&String, f64)> = asked
        .iter()
        .map(|word| {
            let n = texts.iter().filter(|t| weight(&t.2, word) > 0.0).count();
            (word, (1.0 + texts.len() as f64 / (n.max(1) as f64)).ln())
        })
        .collect();
    let mut found: Vec<_> = texts
        .iter()
        .map(|(i, w, fields)| {
            let score = rare
                .iter()
                .map(|(word, rare)| rare * weight(fields, word))
                .sum::<f64>();
            (*i, *w, (score * 100.0).round() / 100.0)
        })
        .filter(|(_, _, score)| asked.is_empty() || *score > 0.0)
        .collect();
    found.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.id.cmp(&b.0.id)));
    found
}

// ---- changes ---------------------------------------------------------------

/// Of names, sizes and times of all files the index is made of.
fn stamp(places: &Places, scopes: &[Scope]) -> u64 {
    fn look(path: &Path, h: &mut DefaultHasher) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if meta.is_dir() {
            let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
            let mut paths: Vec<PathBuf> = entries.map(|e| e.path()).collect();
            paths.sort_unstable();
            paths.iter().for_each(|p| look(p, h));
        } else {
            (path, meta.len(), harness_sync::mtime(path)).hash(h);
        }
    }
    let mut h = DefaultHasher::new();
    for scope in scopes {
        for folder in ["skills", "agents", "commands"] {
            look(&scope.claude.join(folder), &mut h);
        }
        look(&scope.mcp, &mut h);
    }
    for client in [
        ".codex/prompts",
        ".codex/config.toml",
        ".copilot/agents",
        ".copilot/skills",
        ".copilot/mcp-config.json",
        ".gemini/commands",
        ".gemini/skills",
        ".gemini/settings.json",
        ".agents/skills",
    ] {
        look(&places.home.join(client), &mut h);
    }
    h.finish()
}

/// The project a folder is in: the nearest folder above with `.git`, for a
/// worktree that of its repository. The key names it on this machine; two
/// folders of one name have two keys.
pub fn project(cwd: &Path) -> Option<Repo> {
    let cwd = cwd.canonicalize().ok()?;
    let top = cwd.ancestors().find(|d| d.join(".git").exists())?;
    let git = top.join(".git");
    let main = std::fs::read_to_string(&git).ok().and_then(|text| {
        let dir = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
        let dir = if dir.is_absolute() {
            dir
        } else {
            top.join(dir)
        };
        // <main>/.git/worktrees/<name>
        let main = dir.canonicalize().ok()?;
        let main = main.parent().filter(|p| p.ends_with("worktrees"))?;
        Some(main.parent()?.parent()?.to_path_buf())
    });
    let root = main.unwrap_or_else(|| top.to_path_buf());
    // As everybody else writes it: `canonicalize` puts `\\?\` before a path on Windows.
    let root = match root.to_string_lossy().strip_prefix(r"\\?\") {
        Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
        _ => root,
    };
    let name = root.file_name()?.to_string_lossy();
    let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let name: String = name
        .chars()
        .map(|c| if fits(c) { c } else { '_' })
        .collect();
    let mark = crate::harness_sync::hash(&Content::Json(Value::from(root.to_string_lossy())));
    Some(Repo {
        key: format!("{name}-{}", &mark[..8]),
        root,
    })
}

/// A few items in memory, found by a word of their name or description.
#[derive(Debug, Default)]
pub struct FakeIndex(pub Vec<Whole>);

impl Index for FakeIndex {
    fn find(&self, find: &Find, may: May) -> Vec<Found> {
        let has = |i: &Item| {
            let text = format!("{} {}", i.name, i.about).to_lowercase();
            let mut words = find.words.split_whitespace();
            words.any(|w| text.contains(&w.to_lowercase()))
        };
        let all = self.0.iter().filter(|w| may(&w.item) && has(&w.item));
        all.filter(|w| find.kind.as_ref().is_none_or(|k| *k == w.item.kind))
            .take(find.limit.unwrap_or(IN_BRIEF))
            .map(|w| Found {
                item: w.item.clone(),
                works: w.works.clone(),
                score: 1.0,
            })
            .collect()
    }
    fn get(&self, id: &str, may: May) -> Option<Whole> {
        let whole = self.0.iter().find(|w| w.item.id == id)?;
        may(&whole.item).then(|| whole.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_samples_are_what_the_types_say() {
        let v = |text: &str| -> serde_json::Value { serde_json::from_str(text).unwrap() };
        let find = v(include_str!(
            "../../../fixtures/orch/deck.harness.find.json"
        ));
        let read: List = serde_json::from_value(find["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), find["result"]);
        for text in [
            include_str!("../../../fixtures/orch/deck.harness.get.json"),
            include_str!("../../../fixtures/orch/deck.harness.use.json"),
        ] {
            let get = v(text);
            let read: Whole = serde_json::from_value(get["result"].clone()).unwrap();
            assert_eq!(serde_json::to_value(&read).unwrap(), get["result"]);
        }
    }

    #[test]
    fn what_is_hidden_is_not_there() {
        let item = Item {
            id: "user/skill/deploy".into(),
            name: "deploy".into(),
            ..Default::default()
        };
        let index = FakeIndex(vec![Whole {
            item,
            ..Default::default()
        }]);
        let find = Find {
            words: "deploy".into(),
            ..Default::default()
        };
        assert_eq!(index.find(&find, &|_| true).len(), 1);
        assert!(index.find(&find, &|_| false).is_empty());
        assert!(index.get("user/skill/deploy", &|_| false).is_none());
    }

    struct Home(PathBuf);
    impl Home {
        fn new(name: &str) -> Home {
            let dir =
                std::env::temp_dir().join(format!("deck-index-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Home(dir)
        }
        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        fn skill(&self, base: &str, name: &str, more: &str) {
            let text = format!("---\nname: {name}\n{more}\n---\nThe body of {name}.\n");
            self.write(&format!("{base}/skills/{name}/SKILL.md"), &text);
        }
        fn live(&self) -> Live {
            Live::new(Places {
                claude_home: self.0.join(".claude"),
                global_config: self.0.join(".claude.json"),
                home: self.0.clone(),
                data: self.0.join("data"),
            })
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn find(words: &str) -> Find {
        Find {
            words: words.into(),
            ..Default::default()
        }
    }

    #[test]
    fn of_160_items_eight_names_come_and_no_body() {
        let home = Home::new("many");
        for n in 0..158 {
            home.skill(
                ".claude",
                &format!("tool-{n}"),
                "description: Reviews a thing of the team",
            );
        }
        home.skill(
            ".claude",
            "sql-review",
            "description: Reviews queries\nversion: 1.2\nallowed-tools: Read, mcp__docs__search",
        );
        home.write(".claude.json", r#"{"mcpServers": {
            "docs": {"command": "no-such-program", "args": ["--key", "SECRET"], "env": {"K": "SECRET"}},
            "web": {"url": "https://u:SECRET@docs.example/x?k=SECRET"}}}"#);
        let live = home.live();
        let index = live.with(&[], Vec::new());
        let found = index.find(&find("reviewing queries"), &|_| true);
        assert_eq!(found.len(), IN_BRIEF);
        assert_eq!(live.items(&[]).len(), 161);
        // The nearest stands behind those that work: the server it needs does not start.
        let sql = Find {
            limit: Some(MOST),
            ..find("queries")
        };
        let sql = &index.find(&sql, &|_| true)[0];
        assert_eq!(sql.item.id, "user/skill/sql-review");
        assert_eq!(sql.item.needs, ["mcp/docs"]);
        assert_eq!(sql.item.version.as_deref(), Some("1.2"));
        assert!(matches!(sql.works, Works::No { .. }));
        assert!(found.iter().all(|f| f.works == Works::Yes));
        let text = serde_json::to_string(&found).unwrap();
        assert!(!text.contains("The body of"));
        let mcp = Find {
            kind: Some("mcp".into()),
            ..find("")
        };
        let mcp = index.find(&mcp, &|_| true);
        let is = |id: &str| mcp.iter().find(|f| f.item.id == id).unwrap();
        assert!(matches!(is("user/mcp/docs").works, Works::No { .. }));
        assert_eq!(is("user/mcp/web").works, Works::NotTried);
        assert_eq!(is("user/mcp/web").item.about, "MCP server at docs.example");
        assert!(!serde_json::to_string(&mcp).unwrap().contains("SECRET"));
        home.write(
            ".codex/config.toml",
            "[mcp_servers.own]\ncommand = \"own-server\"\nargs = [\"--key\", \"SECRET\"]\n",
        );
        for (id, text) in [
            ("user/mcp/docs", "MCP server, started with no-such-program"),
            ("user/mcp/web", "MCP server at docs.example"),
            ("user/codex-mcp/own", "MCP server, started with own-server"),
        ] {
            let whole = index.get(id, &|_| true).unwrap();
            assert_eq!(whole.text, text);
            assert!(!serde_json::to_string(&whole).unwrap().contains("SECRET"));
        }
        let (hash, _) = live.content(&[], "user/mcp/docs").unwrap();
        assert_eq!(hash, is("user/mcp/docs").item.hash);
        let whole = index.get("user/skill/sql-review", &|_| true).unwrap();
        assert!(whole.text.contains("The body of sql-review."));
        // Without the right to the server it is as if there were none.
        let no_docs = |i: &Item| i.name != "docs";
        let whole = index.get("user/skill/sql-review", &no_docs).unwrap();
        assert!(matches!(whole.works, Works::No { .. }));
    }

    #[test]
    fn a_word_is_found_in_its_other_forms() {
        for (a, b) in [
            ("reviews", "reviewing"),
            ("query", "queries"),
            ("test", "tester"),
        ] {
            assert!(alike(a, b) && alike(b, a), "{a} {b}");
        }
        for (a, b) in [("commit", "common"), ("go", "google"), ("change", "chance")] {
            assert!(!alike(a, b), "{a} {b}");
        }
    }

    #[test]
    fn a_change_on_disk_is_found_and_another_project_is_not() {
        let home = Home::new("change");
        home.skill(".claude", "one", "description: Bakes bread");
        home.skill("a/app/.claude", "bake-a", "description: Bakes bread");
        home.skill("b/app/.claude", "bake-b", "description: Bakes bread");
        for p in ["a/app/.git/HEAD", "b/app/.git/HEAD", "a/app/src/x"] {
            home.write(p, "");
        }
        home.write(
            "tree/.git",
            &format!(
                "gitdir: {}",
                home.0.join("a/app/.git/worktrees/tree").display()
            ),
        );
        home.write("a/app/.git/worktrees/tree/HEAD", "");
        let a = project(&home.0.join("a/app/src")).unwrap();
        let b = project(&home.0.join("b/app")).unwrap();
        assert_ne!(a.key, b.key);
        assert_eq!(project(&home.0.join("tree")).unwrap().key, a.key);
        let live = home.live();
        let a = [a];
        let names = |live: &Live| {
            let found = live.with(&a, Vec::new()).find(&find("bread"), &|_| true);
            found
                .into_iter()
                .map(|f| f.item.name)
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(names(&live), ["bake-a", "one"].map(String::from).into());
        home.skill(".claude", "two", "description: Bakes bread, too");
        assert_eq!(names(&live).len(), 3);
        std::fs::remove_dir_all(home.0.join(".claude/skills/one")).unwrap();
        assert_eq!(names(&live), ["bake-a", "two"].map(String::from).into());
    }

    #[test]
    fn a_broken_file_leaves_the_rest_to_a_task() {
        let home = Home::new("broken");
        home.skill(".claude", "one", "description: Bakes bread");
        home.write(".claude.json", r#"{"mcpServers": {"docs": {"url": "x"}},}"#);
        home.write(".claude/settings.json", "{ broken");
        let live = home.live();
        let index = live.with(&[], Vec::new());
        let found = || {
            let found = index.find(&find(""), &|_| true).into_iter();
            found.map(|f| f.item.name).collect::<Vec<_>>()
        };
        assert_eq!(found(), ["one"]);
        // What is offered can be taken.
        assert!(live.content(&[], "user/skill/one").is_some());
        home.write(".claude.json", r#"{"mcpServers": {"docs": {"url": "x"}}}"#);
        assert_eq!(found(), ["docs", "one"]);
    }

    #[test]
    fn what_the_server_hands_in_is_found_by_its_signs() {
        let home = Home::new("extra");
        let item = Item {
            id: "user/learned/lock".into(),
            kind: "learned".into(),
            words: vec!["deadlock in the queue".into()],
            ..Default::default()
        };
        let extra = Whole {
            item,
            works: Works::Yes,
            text: "steps".into(),
            files: Vec::new(),
        };
        let live = home.live();
        let index = live.with(&[], vec![extra]);
        assert_eq!(index.find(&find("a deadlock"), &|_| true).len(), 1);
        assert_eq!(
            index.get("user/learned/lock", &|_| true).unwrap().text,
            "steps"
        );
        assert!(index.get("user/learned/lock", &|_| false).is_none());
    }
}
