//! Who may see and do what: `decide` over `<config>/policy.json`.
//!
//! No file: no new question and no refusal. A file that cannot be read:
//! denied for everything it may limit, never "no file".

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub mod bound;
mod call;
mod ways;

use crate::effects::{Kind, Target};
use crate::task::{StoreError, Tasks};

pub use call::{Call, Judged, Path as CallPath};
pub use ways::{leaves, Knows};

/// How far a project's data may go. The order is the strictness. No class at
/// all is another thing: nothing of this runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Public,
    Internal,
    Private,
}

/// The class goes to children and is never lowered but by a new session.
pub fn strictest(all: impl IntoIterator<Item = Option<Class>>) -> Option<Class> {
    all.into_iter().flatten().max()
}

/// `policy.json`. A name nobody knows is an error, not "nothing limited".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct File {
    pub v: u32,
    /// Grows with every write; one that names another is refused.
    pub rev: u64,
    /// For everything on this node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<Rules>,
    /// By the workspace's name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub workspaces: BTreeMap<String, Rules>,
    /// By the project's folder, its real path.
    pub projects: BTreeMap<String, Rules>,
}

/// What one level says. `None`: nothing about it. Every level can only narrow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Class>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<String>>,
    /// `<provider>:<uuid>`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Vec<String>>,
    /// By ICE's names, `*` at the end for the rest of a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// An effect that is not named here is `ask`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub effects: BTreeMap<Kind, Word>,
    /// Branches a push needs no question for, `*` at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub questions: Option<Questions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Questions {
    #[default]
    Card,
    Hold,
}

/// Of the file; a newer one may limit in ways that are not known here.
const VERSION: u32 = 1;

/// The file as it was found.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// As without this module.
    None,
    Read(Box<File>),
    Broken(String),
}

impl Loaded {
    pub fn of(text: Result<Option<String>, String>) -> Loaded {
        match text {
            Ok(None) => Loaded::None,
            Err(why) => Loaded::Broken(why),
            Ok(Some(text)) => match serde_json::from_str::<File>(&text) {
                Ok(file) if file.v > VERSION => {
                    Loaded::Broken(format!("it is of version {}, for a newer Deck", file.v))
                }
                Ok(file) => Loaded::Read(Box::new(file)),
                Err(e) => Loaded::Broken(e.to_string()),
            },
        }
    }
}

/// Who asks. What is not known stays `None` and is no pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub task: Option<String>,
    pub session: Option<String>,
    /// Real path; decides the project.
    pub cwd: Option<String>,
    pub workspace: Option<String>,
    pub provider: Option<String>,
    /// The one the program itself uses, not the one on disk.
    pub account: Option<String>,
    pub model: Option<String>,
    /// What the session has already.
    pub class: Option<Class>,
    /// The projects under a class whose data the session has seen, beside its
    /// own: their rules hold for it too.
    pub seen: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// A message to the provider's program, before the line is written.
    Send,
    /// A path a call reads: real, links resolved.
    Read {
        path: String,
    },
    /// Rows or texts of this project, for this caller: hidden ones are left
    /// out before they are counted or ranked.
    See {
        project: String,
    },
    Tool {
        name: String,
    },
    Effect {
        kind: Kind,
        target: Option<Target>,
    },
    Network {
        host: Option<String>,
    },
    /// Work or a session goes to that node.
    Place {
        node: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allowed {
        /// The class the session has from now on, when the call shows it data of
        /// a project it has not seen: on disk and in the host before it runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raise: Option<Class>,
    },
    /// ICE's `refused`, which sets no lock: another allowed way may be looked for.
    Denied {
        why: String,
        instead: Option<String>,
    },
    Ask {
        rule: String,
        risk: String,
    },
}

impl Decision {
    pub const ALLOWED: Decision = Decision::Allowed { raise: None };
    pub fn allowed(&self) -> bool {
        matches!(self, Decision::Allowed { .. })
    }
    fn denied(why: String) -> Decision {
        Decision::Denied { why, instead: None }
    }
    /// The one that lets less through.
    pub fn stricter(self, other: Decision) -> Decision {
        let rank = |d: &Decision| match d {
            Decision::Allowed { .. } => 0,
            Decision::Ask { .. } => 1,
            Decision::Denied { .. } => 2,
        };
        match (&self, &other) {
            (Decision::Allowed { raise: a }, Decision::Allowed { raise: b }) => Decision::Allowed {
                raise: strictest([*a, *b]),
            },
            _ if rank(&other) > rank(&self) => other,
            _ => self,
        }
    }
}

/// The boundary to the policy: `decide` over the rules as they are now.
pub trait Policy: Send + Sync {
    fn decide(&self, who: &Who, what: &What) -> Decision;
    /// The class a folder has by itself.
    fn class_of(&self, path: &str) -> Option<Class>;
    fn questions(&self, who: &Who) -> Questions;
}

/// Is `path` the folder `root` or below it? Both real, with `/`.
pub fn within(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || root.ends_with('/') || rest.starts_with('/'))
}

/// One of a list, `*` at the end of a name for the rest of it.
fn listed(list: &[String], name: &str) -> bool {
    list.iter().any(|l| match l.strip_suffix('*') {
        Some(start) => name.starts_with(start),
        None => l == name,
    })
}

/// One level of rules that holds for a caller, and how to name it.
struct Level<'a> {
    name: String,
    rules: &'a Rules,
    /// In a project with a policy an effect it does not name is asked about.
    project: bool,
}

/// The rules as they are now: the file, and those of the caller's task and of
/// every task above it. Each level only narrows, so a child is never wider.
#[derive(Debug, Clone)]
pub struct Rulebook {
    pub file: Loaded,
    /// From the task up. `Err`: they could not be read, and that is no pass.
    pub tasks: Result<Vec<(Option<Class>, Rules)>, String>,
    pub trees: Trees,
}

/// The worktrees of repositories, asked on the disk: the rules of a project
/// hold in every worktree of it.
#[derive(Debug, Clone, Copy)]
pub struct Trees {
    /// The same place in the repository's main folder, for a path in a worktree.
    pub main: fn(&str) -> Option<String>,
    /// The worktrees of the repository in this folder.
    pub of: fn(&str) -> Vec<String>,
}

impl Default for Trees {
    fn default() -> Trees {
        Trees {
            main: |_| None,
            of: |_| Vec::new(),
        }
    }
}

/// The rules of a task and of those above it, for [`Rulebook::tasks`].
pub fn of_task(tasks: &dyn Tasks, id: &str) -> Result<Vec<(Option<Class>, Rules)>, String> {
    let mut out = Vec::new();
    let mut next = Some(id.to_string());
    while let Some(id) = next {
        let task = tasks.get(&id).map_err(|e| match e {
            StoreError::Missing => format!("task {id} is not there"),
            e => format!("task {id} cannot be read: {e:?}"),
        })?;
        out.push((task.class, task.rules.unwrap_or_default()));
        if out.len() > 64 {
            return Err(format!("task {id} stands above itself"));
        }
        next = task.parent;
    }
    Ok(out)
}

impl Rulebook {
    pub fn new(file: Loaded) -> Rulebook {
        Rulebook {
            file,
            tasks: Ok(Vec::new()),
            trees: Trees::default(),
        }
    }

    fn read(&self) -> Option<&File> {
        match &self.file {
            Loaded::Read(f) => Some(f),
            _ => None,
        }
    }

    /// Nothing is limited: as without this module.
    pub fn off(&self) -> bool {
        self.file == Loaded::None && matches!(&self.tasks, Ok(t) if t.is_empty())
    }

    /// The projects `path` is in, and with `deep` those below it.
    pub fn projects(&self, path: &str, deep: bool) -> Vec<&str> {
        let Some(file) = self.read().filter(|f| !f.projects.is_empty()) else {
            return Vec::new();
        };
        let main = (self.trees.main)(path);
        let below = |root: &str| {
            within(root, path)
                // From the root of a worktree: what is below its main folder.
                || main.as_ref().is_some_and(|m| within(root, m))
                || (self.trees.of)(root).iter().any(|t| within(t, path))
        };
        let has = |root: &&String| {
            within(path, root)
                || main.as_ref().is_some_and(|m| within(m, root))
                || (deep && below(root))
        };
        file.projects
            .keys()
            .filter(has)
            .map(String::as_str)
            .collect()
    }

    fn project(&self, root: &str) -> Option<Level<'_>> {
        Some(Level {
            name: root.into(),
            rules: self.read()?.projects.get(root)?,
            project: true,
        })
    }

    /// The projects whose rules hold for the caller.
    fn of(&self, who: &Who) -> Vec<&str> {
        let own = who.cwd.iter().chain(&who.seen);
        let mut all: Vec<&str> = own.flat_map(|p| self.projects(p, false)).collect();
        // A class from nobody knows where: every project it may be from.
        let known = all.iter().filter_map(|p| self.project(p)?.rules.data).max();
        if who.class > known.max(self.of_tasks()) {
            let file = self.read().into_iter().flat_map(|f| &f.projects);
            all.extend(
                file.filter(|(_, r)| r.data == who.class)
                    .map(|(p, _)| p.as_str()),
            );
        }
        all.sort_unstable();
        all.dedup();
        all
    }

    fn of_tasks(&self) -> Option<Class> {
        let tasks = self.tasks.iter().flatten();
        strictest(tasks.flat_map(|(class, r)| [*class, r.data]))
    }

    fn levels(&self, who: &Who, more: &[&str]) -> Vec<Level<'_>> {
        let mut out = Vec::new();
        let mut add = |name: String, rules| {
            out.push(Level {
                name,
                rules,
                project: false,
            })
        };
        if let Some(f) = self.read() {
            if let Some(rules) = &f.node {
                add("this node".into(), rules);
            }
            // Which one is not known: then all of them.
            for (name, rules) in &f.workspaces {
                if who.workspace.as_ref().is_none_or(|w| w == name) {
                    add(format!("the workspace {name}"), rules);
                }
            }
        }
        for (i, (_, rules)) in self.tasks.iter().flatten().enumerate() {
            let name = if i == 0 {
                "this task"
            } else {
                "the task above this one"
            };
            add(name.into(), rules);
        }
        let mut projects = self.of(who);
        projects.extend(more);
        projects.sort_unstable();
        projects.dedup();
        out.extend(projects.into_iter().filter_map(|p| self.project(p)));
        out
    }

    /// The class of the session: its own, its folder's, its task's.
    pub fn class(&self, who: &Who) -> Option<Class> {
        let levels = self.levels(who, &[]);
        let of_levels = strictest(levels.iter().map(|l| l.rules.data));
        strictest([who.class, of_levels, self.of_tasks()])
    }

    /// Is this account, with this program and model, one of those named?
    fn reaches(&self, who: &Who, levels: &[Level]) -> Decision {
        for l in levels {
            let r = l.rules;
            for (what, list, has) in [
                ("providers", &r.providers, &who.provider),
                ("accounts", &r.accounts, &who.account),
                ("models", &r.models, &who.model),
            ] {
                let Some(list) = list else { continue };
                if has.as_deref().is_some_and(|h| listed(list, h)) {
                    continue;
                }
                let first = list.first();
                let instead = first.map(|f| f.split(':').next().unwrap_or(f).to_string());
                return Decision::Denied {
                    why: format!("{} is for the {what} named in its policy", l.name),
                    instead,
                };
            }
        }
        Decision::ALLOWED
    }

    fn effect(&self, levels: &[Level], kind: Kind, target: Option<&Target>) -> Decision {
        let mut worst: Option<(Word, &str)> = None;
        for l in levels {
            let named = l.rules.effects.get(&kind).copied();
            let mut word = named.or(l.project.then_some(Word::Ask));
            if let (Kind::Push, Some(free)) = (kind, &l.rules.push) {
                let to = match target {
                    Some(Target::Ref { name, .. }) => Some(name.trim_start_matches("refs/heads/")),
                    _ => None,
                };
                word = match (word, to.is_some_and(|b| listed(free, b))) {
                    (Some(Word::Deny), _) => word,
                    (_, true) => Some(Word::Allow),
                    (w, false) => w.max(Some(Word::Ask)),
                };
            }
            if let Some(w) = word.filter(|w| worst.is_none_or(|(x, _)| *w > x)) {
                worst = Some((w, &l.name));
            }
        }
        // Nobody names it, but there are rules for this caller.
        if worst.is_none() {
            let any = levels.iter().find(|l| *l.rules != Rules::default());
            worst = any.map(|l| (Word::Ask, l.name.as_str()));
        }
        said(worst, kind.word(), "acts outside the worktree")
    }

    /// May the caller have rows of this project without its class being raised?
    /// Only what may go to every account the caller may ever be with.
    fn sees(&self, who: &Who, project: &str) -> Decision {
        let hidden = || Decision::denied(format!("{project} is not for this session"));
        let roots = self.projects(project, false);
        let own = self.levels(who, &[]);
        let class = self.class(who);
        for l in roots.iter().filter_map(|r| self.project(r)) {
            if own.iter().any(|o| o.project && o.name == l.name) {
                continue;
            }
            if l.rules.data > class {
                return hidden();
            }
            let covers = |of: fn(&Rules) -> &Option<Vec<String>>| {
                let Some(theirs) = of(l.rules) else {
                    return true;
                };
                let mut mine = own.iter().filter_map(|o| of(o.rules).as_ref());
                mine.any(|m| m.iter().all(|x| listed(theirs, x)))
            };
            if !(covers(|r| &r.providers) && covers(|r| &r.accounts) && covers(|r| &r.models)) {
                return hidden();
            }
        }
        Decision::ALLOWED
    }
}

fn said(worst: Option<(Word, &str)>, what: &str, risk: &str) -> Decision {
    match worst {
        None | Some((Word::Allow, _)) => Decision::ALLOWED,
        Some((Word::Ask, by)) => Decision::Ask {
            rule: format!("policy:{what}"),
            risk: format!("{risk} ({what}; the policy of {by})"),
        },
        Some((Word::Deny, by)) => Decision::denied(format!("the policy of {by} allows no {what}")),
    }
}

impl Policy for Rulebook {
    fn decide(&self, who: &Who, what: &What) -> Decision {
        if let Loaded::Broken(why) = &self.file {
            return Decision::denied(format!(
                "policy.json cannot be read ({why}), so nothing it may limit goes on. The user puts it right"
            ));
        }
        if let Err(why) = &self.tasks {
            return Decision::denied(format!("the rules of this task are not known: {why}"));
        }
        if self.off() {
            return Decision::ALLOWED;
        }
        let levels = self.levels(who, &[]);
        match what {
            What::Send => self.reaches(who, &levels),
            What::Read { path } => {
                let there = self.projects(path, false);
                let own = self.of(who);
                let new: Vec<&str> = there.into_iter().filter(|p| !own.contains(p)).collect();
                if new.is_empty() {
                    return Decision::ALLOWED;
                }
                let theirs: Vec<Level> = new.iter().filter_map(|p| self.project(p)).collect();
                match self.reaches(who, &theirs) {
                    Decision::Allowed { .. } => Decision::Allowed {
                        raise: strictest(theirs.iter().map(|l| l.rules.data))
                            .and_then(|new| strictest([Some(new), self.class(who)])),
                    },
                    no => no,
                }
            }
            What::See { project } => self.sees(who, project),
            What::Tool { name } => {
                for l in &levels {
                    if l.rules.tools.as_ref().is_some_and(|t| !listed(t, name)) {
                        return Decision::denied(format!("the policy of {} has no {name}", l.name));
                    }
                }
                Decision::ALLOWED
            }
            What::Effect { kind, target } => self.effect(&levels, *kind, target.as_ref()),
            What::Network { .. } => {
                let words = levels
                    .iter()
                    .filter_map(|l| Some((l.rules.network?, l.name.as_str())));
                said(
                    words.max_by_key(|(w, _)| *w),
                    "network",
                    "goes to the network",
                )
            }
            What::Place { node } => {
                for l in &levels {
                    if l.rules.nodes.as_ref().is_some_and(|n| !listed(n, node)) {
                        return Decision::denied(format!("{} does not go to {node}", l.name));
                    }
                }
                Decision::ALLOWED
            }
        }
    }

    fn class_of(&self, path: &str) -> Option<Class> {
        let all = self.projects(path, false);
        strictest(
            all.iter()
                .filter_map(|p| self.project(p))
                .map(|l| l.rules.data),
        )
    }

    fn questions(&self, who: &Who) -> Questions {
        let hold = |l: &Level| l.rules.questions == Some(Questions::Hold);
        match self.levels(who, &[]).iter().any(hold) {
            true => Questions::Hold,
            false => Questions::Card,
        }
    }
}

/// Why `deck.policy.set` did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotSet {
    /// Somebody wrote it since; it is at this `rev`.
    Stale {
        rev: u64,
    },
    Invalid(String),
    Disk(String),
}

pub fn load(path: &Path) -> Loaded {
    Loaded::of(match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    })
}

/// A file for the user alone, whole or not there.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(&new)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&new, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Writes one level. Several servers of one user share the file: under a lock
/// beside it, and whole. `set.project` is a real path.
pub fn store(path: &Path, set: &Set) -> Result<File, NotSet> {
    let disk = |e: std::io::Error| NotSet::Disk(format!("{}: {e}", path.display()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(disk)?;
    }
    let mut options = std::fs::OpenOptions::new();
    let lock = options.create(true).truncate(false).write(true);
    let lock = lock.open(path.with_extension("lock")).map_err(disk)?;
    lock.lock().map_err(disk)?;
    let mut file = match load(path) {
        Loaded::None => File::default(),
        Loaded::Read(f) => *f,
        Loaded::Broken(why) => {
            return Err(NotSet::Invalid(format!(
                "{} cannot be read ({why}): put it right or remove it first",
                path.display()
            )))
        }
    };
    if file.rev != set.rev {
        return Err(NotSet::Stale { rev: file.rev });
    }
    let put = |all: &mut BTreeMap<String, Rules>, name: &String| match &set.rules {
        Some(rules) => drop(all.insert(name.clone(), rules.clone())),
        None => drop(all.remove(name)),
    };
    match (&set.project, &set.workspace) {
        (Some(_), Some(_)) => {
            return Err(NotSet::Invalid("a project or a workspace, not both".into()))
        }
        (Some(p), None) => put(&mut file.projects, p),
        (None, Some(w)) => put(&mut file.workspaces, w),
        (None, None) => file.node = set.rules.clone(),
    }
    (file.v, file.rev) = (VERSION, file.rev + 1);
    let text = serde_json::to_string_pretty(&file).map_err(|e| NotSet::Invalid(e.to_string()))?;
    write_whole(path, text.as_bytes()).map_err(disk)?;
    Ok(file)
}

/// The reply of `deck.policy.get` and `.set`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub state: ShownState,
    pub why: Option<String>,
    pub file: Option<File>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShownState {
    /// No file: "not limited".
    None,
    Read,
    Broken,
}

/// The parameters of `deck.policy.set`. `rules` `null`: nothing about it any
/// more. It has to be said: a call without the key is refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub rev: u64,
    /// The project's folder or the workspace's name; neither: the node.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub rules: Option<Rules>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::MemoryTasks;
    use crate::task::Task;
    use serde_json::{json, Value};

    #[test]
    fn only_a_null_that_was_said_lifts_the_rules() {
        let set = |v: Value| serde_json::from_value::<Set>(v);
        let why = set(json!({ "rev": 1 })).unwrap_err().to_string();
        assert!(why.contains("rules"), "{why}");
        let lifts = set(json!({ "rev": 1, "rules": null })).unwrap();
        assert_eq!(lifts.rules, None);
        let rules = set(json!({ "rev": 1, "rules": { "data": "private" } })).unwrap();
        assert!(rules.rules.is_some());
    }

    #[test]
    fn a_name_nobody_knows_limits_everything() {
        for text in [
            r#"{"project":{"/w/acme":{"data":"private"}}}"#,
            r#"{"projects":{"/w/acme":{"account":["claude:a"]}}}"#,
            r#"{"node":{"netwrok":"deny"}}"#,
            r#"{"v":2,"projects":{}}"#,
        ] {
            let read = Loaded::of(Ok(Some(text.into())));
            assert!(matches!(read, Loaded::Broken(_)), "{text}");
        }
    }

    #[test]
    fn a_broken_file_is_not_no_file() {
        assert_eq!(Loaded::of(Ok(None)), Loaded::None);
        assert!(matches!(
            Loaded::of(Ok(Some("{".into()))),
            Loaded::Broken(_)
        ));
        assert!(matches!(
            Loaded::of(Err("locked".into())),
            Loaded::Broken(_)
        ));
        assert!(matches!(Loaded::of(Ok(Some("{}".into()))), Loaded::Read(_)));
    }

    const A: &str = "claude:a";
    const B: &str = "claude:b";

    fn book(file: Value) -> Rulebook {
        Rulebook::new(Loaded::of(Ok(Some(file.to_string()))))
    }

    fn acme() -> Rulebook {
        book(json!({ "projects": { "/w/acme": {
            "data": "private", "accounts": [A], "nodes": ["node-a"], "tools": ["Bash", "mcp__db__*"],
            "effects": { "push": "allow", "merge": "deny" }, "push": ["work/*"], "network": "ask",
        }}}))
    }

    fn who(cwd: &str, account: &str) -> Who {
        Who {
            cwd: Some(cwd.into()),
            account: Some(account.into()),
            ..Default::default()
        }
    }

    fn word(d: &Decision) -> &'static str {
        match d {
            Decision::Allowed { .. } => "allowed",
            Decision::Ask { .. } => "ask",
            Decision::Denied { .. } => "denied",
        }
    }

    fn push(branch: &str) -> What {
        let (remote, name) = ("origin".into(), branch.into());
        What::Effect {
            kind: Kind::Push,
            target: Some(Target::Ref { remote, name }),
        }
    }

    fn effect(kind: Kind) -> What {
        What::Effect { kind, target: None }
    }

    fn all_kinds_of_what() -> Vec<What> {
        vec![
            What::Send,
            What::Read {
                path: "/w/acme/a".into(),
            },
            What::See {
                project: "/w/acme".into(),
            },
            What::Tool {
                name: "Bash".into(),
            },
            push("work/x"),
            push("main"),
            effect(Kind::Push),
            effect(Kind::Pr),
            effect(Kind::Merge),
            What::Network { host: None },
            What::Place {
                node: "node-a".into(),
            },
        ]
    }

    #[test]
    fn no_file_limits_nothing_and_a_broken_one_all() {
        let none = Rulebook::new(Loaded::None);
        let broken = Rulebook::new(Loaded::Broken("half".into()));
        for what in all_kinds_of_what() {
            assert_eq!(none.decide(&who("/w/acme", A), &what), Decision::ALLOWED);
            assert_eq!(
                word(&broken.decide(&who("/x", A), &what)),
                "denied",
                "{what:?}"
            );
        }
        assert!(none.off() && !broken.off());
    }

    #[test]
    fn a_folder_no_level_speaks_of_is_as_without_a_policy() {
        for what in all_kinds_of_what()
            .into_iter()
            .filter(|w| !matches!(w, What::Read { .. } | What::See { .. }))
        {
            assert_eq!(
                acme().decide(&who("/w/acme2", B), &what),
                Decision::ALLOWED,
                "{what:?}"
            );
        }
    }

    #[test]
    fn what_a_project_says_holds_in_it() {
        let read = |path: &str| What::Read { path: path.into() };
        let tool = |name: &str| What::Tool { name: name.into() };
        let place = |node: &str| What::Place { node: node.into() };
        for (account, what, want) in [
            (A, What::Send, "allowed"),
            (B, What::Send, "denied"),
            (A, read("/w/acme/src/a"), "allowed"),
            (A, tool("Bash"), "allowed"),
            (A, tool("mcp__db__read"), "allowed"),
            (A, tool("mcp__mail__send"), "denied"),
            (A, push("work/x"), "allowed"),
            (A, push("main"), "ask"),
            (A, effect(Kind::Push), "ask"),
            (A, effect(Kind::Pr), "ask"),
            (A, effect(Kind::Merge), "denied"),
            (A, What::Network { host: None }, "ask"),
            (A, place("node-a"), "allowed"),
            (A, place("node-b"), "denied"),
        ] {
            let got = acme().decide(&who("/w/acme/src", account), &what);
            assert_eq!(word(&got), want, "{account} {what:?}: {got:?}");
        }
        // Not known is no pass.
        let nobody = Who {
            account: None,
            ..who("/w/acme", A)
        };
        assert_eq!(word(&acme().decide(&nobody, &What::Send)), "denied");
    }

    #[test]
    fn every_level_only_narrows() {
        let words = ["allow", "ask", "deny"];
        let rules = |w: &str| -> Rules {
            serde_json::from_value(json!({ "effects": { "pr": w } })).unwrap()
        };
        for project in words {
            for level in words {
                let want = words
                    .iter()
                    .position(|w| *w == project)
                    .max(words.iter().position(|w| *w == level));
                let want = ["allowed", "ask", "denied"][want.unwrap()];
                let projects = json!({ "/w/acme": rules(project) });
                let me = Who {
                    workspace: Some("shop".into()),
                    ..who("/w/acme", A)
                };
                let node = book(json!({ "node": rules(level), "projects": projects }));
                let workspace =
                    book(json!({ "workspaces": { "shop": rules(level) }, "projects": projects }));
                let outer =
                    book(json!({ "projects": { "/w": rules(level), "/w/acme": rules(project) } }));
                let task = Rulebook {
                    tasks: Ok(vec![(None, rules(level))]),
                    ..book(json!({ "projects": projects }))
                };
                let parent = Rulebook {
                    tasks: Ok(vec![(None, rules("allow")), (None, rules(level))]),
                    ..task.clone()
                };
                for b in [node, workspace, outer, task, parent] {
                    assert_eq!(
                        word(&b.decide(&me, &effect(Kind::Pr))),
                        want,
                        "{project} {level} {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_child_is_never_wider_than_what_stands_above_it() {
        let list = |a: &[&str]| Rules {
            accounts: Some(a.iter().map(|x| x.to_string()).collect()),
            ..Default::default()
        };
        let tasks = MemoryTasks::default();
        for (id, parent, rules) in [
            ("top", None, list(&[A])),
            ("mid", Some("top"), list(&[A, B])),
            ("low", Some("mid"), Rules::default()),
        ] {
            let task = Task {
                id: id.into(),
                parent: parent.map(Into::into),
                rules: Some(rules),
                class: (id == "top").then_some(Class::Internal),
                ..Default::default()
            };
            tasks.put(&task).unwrap();
        }
        let low = Rulebook {
            file: Loaded::None,
            tasks: of_task(&tasks, "low"),
            trees: Trees::default(),
        };
        assert_eq!(word(&low.decide(&who("/x", A), &What::Send)), "allowed");
        assert_eq!(word(&low.decide(&who("/x", B), &What::Send)), "denied");
        assert_eq!(low.class(&who("/x", A)), Some(Class::Internal));
        let gone = Rulebook {
            file: Loaded::None,
            tasks: of_task(&tasks, "none"),
            trees: Trees::default(),
        };
        assert_eq!(word(&gone.decide(&who("/x", A), &What::Send)), "denied");
    }

    #[test]
    fn what_was_read_binds_the_session() {
        let read = What::Read {
            path: "/w/acme/key".into(),
        };
        let got = acme().decide(&who("/x", A), &read);
        assert_eq!(
            got,
            Decision::Allowed {
                raise: Some(Class::Private)
            }
        );
        assert_eq!(word(&acme().decide(&who("/x", B), &read)), "denied");
        // From then on: this account alone, and the project's effects.
        for seen in [vec!["/w/acme".to_string()], vec![]] {
            let bound = |account| Who {
                class: Some(Class::Private),
                seen: seen.clone(),
                ..who("/x", account)
            };
            assert_eq!(acme().decide(&bound(A), &What::Send), Decision::ALLOWED);
            assert_eq!(word(&acme().decide(&bound(B), &What::Send)), "denied");
            assert_eq!(
                word(&acme().decide(&bound(A), &effect(Kind::Merge))),
                "denied"
            );
            assert_eq!(acme().decide(&bound(A), &read), Decision::ALLOWED);
        }
    }

    #[test]
    fn rows_are_shown_to_whom_they_may_reach_only() {
        let two = book(json!({ "projects": {
            "/w/acme": { "data": "private", "accounts": [A] },
            "/w/shop": { "data": "private", "accounts": [A, B] },
            "/w/open": { "data": "internal" },
        }}));
        let sees = |cwd: &str, project: &str| {
            let what = What::See {
                project: project.into(),
            };
            two.decide(&who(cwd, A), &what).allowed()
        };
        assert!(sees("/x", "/x2") && !sees("/x", "/w/acme") && !sees("/x", "/w/open"));
        assert!(sees("/w/acme", "/w/acme/src") && sees("/w/acme", "/w/open"));
        assert!(
            sees("/w/acme", "/w/shop"),
            "all of its accounts are allowed there"
        );
        assert!(!sees("/w/shop", "/w/acme"), "one of its accounts is not");
    }

    #[test]
    fn two_servers_write_and_none_is_lost() {
        let dir = std::env::temp_dir().join(format!("deck-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("policy.json");
        let set = |rev, name: String| Set {
            rev,
            project: Some(name),
            workspace: None,
            rules: Some(Rules {
                data: Some(Class::Internal),
                ..Default::default()
            }),
        };
        std::thread::scope(|s| {
            for t in 0..4 {
                let (path, set) = (&path, &set);
                s.spawn(move || {
                    for i in 0..5 {
                        let mut rev = 0;
                        while let Err(e) = store(path, &set(rev, format!("/w/{t}-{i}"))) {
                            let NotSet::Stale { rev: now } = e else {
                                panic!("{e:?}")
                            };
                            rev = now;
                        }
                    }
                });
            }
        });
        let Loaded::Read(file) = load(&path) else {
            panic!()
        };
        assert_eq!((file.rev, file.projects.len()), (20, 20));
        let gone = Set {
            rules: None,
            ..set(20, "/w/0-0".into())
        };
        assert_eq!(store(&path, &gone).unwrap().projects.len(), 19);
        std::fs::write(&path, "{").unwrap();
        assert!(matches!(
            store(&path, &set(21, "/w/x".into())),
            Err(NotSet::Invalid(_))
        ));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{",
            "it is left as it was"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_strictest_class_counts() {
        let all = [None, Some(Class::Private), Some(Class::Public)];
        assert_eq!(strictest(all), Some(Class::Private));
        assert_eq!(strictest([None, None]), None);
    }
}
