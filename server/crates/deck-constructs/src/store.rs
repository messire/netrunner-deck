//! What a node keeps of its bots, outside every run: one folder a bot.
//!
//! * `bot.json`: who it is and which version runs;
//! * `state.json`: what the user wants, what happened, where the source was
//!   read up to, every event not through yet, the keys of those that are;
//! * `history.jsonl`: its runs; bounded;
//! * `versions/<n>/spec.json`, `versions/<n>/files/`: the package, never
//!   changed once written;
//! * `versions/<n>/as-before`: the migration wrote that version (`as_before`);
//!   an older server does not look at it;
//! * `runs.json`, `life.json`, `holds.json`, `tasks.json`, `postmortem.json`,
//!   `confirm.json`, `used.json`, `compare.json`: the parts of ADR 0016, each its module's own; an older server leaves
//!   them alone;
//! * `data/`: the only folder its programs may write.
//!
//! Every file is replaced whole, so a crash leaves the old or the new one.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ledger::sync_dir;
use crate::runs::RunRef;
use crate::spec::Spec;

pub const RUNS_KEPT: usize = 200;
/// Keys of events that are through: enough that a source read again is known.
pub const DONE_KEPT: usize = 5000;
pub const EVENTS_MAX: usize = 1000;
const PACKAGE_MAX: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Desired {
    Active,
    Paused,
    #[default]
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    /// The user of the node the bot belongs to.
    pub owner: String,
    pub created_ms: u64,
    /// The version that runs.
    pub version: u32,
    /// The newest one written.
    pub last_version: u32,
    /// Counts every change; a change names the one it was made from.
    pub revision: u64,
    /// The request that made it, so a repeated one finds it.
    pub request_id: String,
    /// The chat that asked for it, to be told there; `bot:<id>` for a bot.
    #[serde(default)]
    pub made_by: Option<String>,
    /// The run of another bot that made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RunRef>,
    /// It came from another node and must not start before that one let go.
    #[serde(default)]
    pub arriving: bool,
    /// It is being moved away: nothing starts it here.
    #[serde(default)]
    pub leaving: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Kept, nothing done yet.
    New,
    /// Claude answered; nothing written outside yet.
    Ready,
    /// The write began. Found like this after a crash, it is `Unknown`.
    Acting,
    /// It may have been written or not. Never sent again blindly.
    Unknown,
    /// Given up after the last attempt.
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub key: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub at_ms: u64,
    #[serde(default = "new_stage")]
    pub stage: Stage,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub error: Option<String>,
    /// Not before.
    #[serde(default)]
    pub due_ms: u64,
    /// Of a bot with a queue: what it says about its task.
    #[serde(default, skip_serializing_if = "crate::queue::Wish::is_empty")]
    pub wish: crate::queue::Wish,
    /// What the stage before the main one said of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<crate::first::Route>,
}

fn new_stage() -> Stage {
    Stage::New
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunRecord {
    pub n: u64,
    /// Its id, as in the ledger, and the task it was for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub at_ms: u64,
    pub ms: u64,
    /// check, live, work or trial.
    pub kind: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub events: u32,
    #[serde(default)]
    pub ai: u32,
    /// What Claude said it cost.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub cost: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub log: String,
    /// What came out, one line an event.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// So many checks in a row that found nothing are one entry.
    #[serde(default = "once")]
    pub times: u32,
    pub version: u32,
}

impl RunRecord {
    /// It looked and found nothing: many of them are one line.
    pub fn empty(&self) -> bool {
        self.ok
            && self.kind == "check"
            && self.events == 0
            && self.ai == 0
            && self.log.is_empty()
            && self.notes.is_empty()
    }
}

fn once() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Trial {
    pub version: u32,
    /// running, ok or failed.
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub log: String,
    /// What it found, for whoever judges it.
    #[serde(default)]
    pub events: Vec<Value>,
    #[serde(default)]
    pub result: Option<String>,
    /// Why this version would run, and what a second look at its source found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wakes: Option<crate::wakes::Wakes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::mode::Mode>,
    /// Of a harness of its own: what was asked for and what was there, also
    /// when that is why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<crate::wakes::Idle>,
    /// What the first stage said of the event it was tried with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<crate::first::Shown>,
    #[serde(default)]
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub desired: Desired,
    /// The source has been read once: its cursor stands for something.
    pub begun: bool,
    pub cursor: Value,
    pub next_ms: Option<u64>,
    /// Failures in a row, and why the bot no longer tries.
    pub failures: u32,
    pub failed: Option<String>,
    /// Why nothing happens just now though it is active (a limit, a busy node).
    pub waiting: Option<String>,
    /// Before then no event is taken up: Claude or the target refused one, and
    /// would refuse the others too. The source is looked at all the same.
    pub rest_until_ms: u64,
    pub last_ok_ms: Option<u64>,
    pub last_run: Option<RunRecord>,
    pub runs: u64,
    pub ai_day: String,
    pub ai_used: u32,
    pub ai_total: u64,
    pub events: Vec<Event>,
    pub done: VecDeque<String>,
    /// Ids of what the bot wrote itself.
    pub written: VecDeque<String>,
    pub trial: Trial,
    /// Versions that passed their trial.
    pub tested: Vec<u32>,
    /// A version that wants more than the running one, until the user says yes.
    pub asks: BTreeMap<u32, Vec<String>>,
    /// Folders in which the user lets it run without their PreToolUse hooks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub no_hooks: Vec<String>,
    /// It came back from a copy (`backup`): what it takes from its source now
    /// may have been written since that copy was made, so it is looked up first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub look_first: bool,
    /// What its last versions with a harness of their own had at hand.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub harness: crate::profile::Known,
}

impl State {
    /// Gives back a call counted on `day` that Claude refused to take.
    pub fn not_called(&mut self, day: &str) {
        if self.ai_day == day {
            self.ai_used = self.ai_used.saturating_sub(1);
        }
        self.ai_total = self.ai_total.saturating_sub(1);
    }
}

pub struct Bot {
    pub dir: PathBuf,
    pub meta: Meta,
    pub spec: Spec,
    pub state: State,
    pub history: VecDeque<RunRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    New,
    /// Seen before, or the bot's own.
    Known,
    /// No room: the source must not be read on, or it would be lost.
    Full,
}

/// Makes a folder and those above it that are missing, each on disk in the one
/// that holds it.
pub(crate) fn make_dirs(dir: &Path) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() || dir.is_dir() {
        return Ok(());
    }
    if let Some(above) = dir.parent() {
        make_dirs(above)?;
    }
    match std::fs::create_dir(dir) {
        // Another one was faster.
        Err(_) if dir.is_dir() => {}
        made => made?,
    }
    match dir.parent() {
        Some(above) if !above.as_os_str().is_empty() => sync_dir(above),
        _ => Ok(()),
    }
}

/// Writes `text` so that a crash leaves the old file or the new one, and a
/// power cut after it the new one. An error: it may be either.
pub fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        make_dirs(dir).map_err(err)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp).map_err(err)?;
    f.write_all(text.as_bytes()).map_err(err)?;
    f.sync_all().map_err(err)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(err)?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        sync_dir(dir).map_err(err)?;
    }
    wrote(path);
    Ok(())
}

/// Something is on disk now. A test looks at every such moment: what if the
/// node went down here?
#[cfg(not(test))]
pub(crate) fn wrote(_: &Path) {}

#[cfg(test)]
pub(crate) fn wrote(path: &Path) {
    let on: Vec<_> = {
        let all = WROTE.lock().unwrap();
        all.iter()
            .filter(|(root, _)| path.starts_with(root))
            .map(|(_, f)| f.clone())
            .collect()
    };
    on.iter().for_each(|f| f());
}

#[cfg(test)]
pub(crate) type OnWrite = std::sync::Arc<dyn Fn() + Send + Sync>;
#[cfg(test)]
pub(crate) static WROTE: std::sync::Mutex<Vec<(PathBuf, OnWrite)>> =
    std::sync::Mutex::new(Vec::new());

/// A folder is about to be synced. A test sees it, and can let it fail.
#[cfg(test)]
pub(crate) fn syncs(dir: &Path) -> std::io::Result<()> {
    let all = SYNCS.lock().unwrap().clone();
    let mut on = all.iter().filter(|(root, _)| dir.starts_with(root));
    on.try_for_each(|(_, f)| f(dir))
}

#[cfg(test)]
pub(crate) type OnSync = std::sync::Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;
#[cfg(test)]
pub(crate) static SYNCS: std::sync::Mutex<Vec<(PathBuf, OnSync)>> =
    std::sync::Mutex::new(Vec::new());

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// A file of one part of the engine. It is written only when what it holds
/// changed, so a bot that never uses the part has no such file.
pub(crate) struct Kept<T> {
    path: PathBuf,
    value: T,
    /// As it is on disk; a missing file reads like the default.
    on_disk: String,
}

impl<T: Default + Serialize + for<'a> Deserialize<'a>> Kept<T> {
    /// One that cannot be read is an error, never "nothing there".
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let value = if path.exists() {
            read(&path)?
        } else {
            T::default()
        };
        Ok(Kept {
            on_disk: json(&value),
            path,
            value,
        })
    }
    /// Of a part no bot has to stand still for: unreadable, it begins anew.
    pub fn load_or_new(path: PathBuf) -> Self {
        Self::load(path.clone()).unwrap_or_else(|e| {
            eprintln!("{e}");
            Kept {
                path,
                value: T::default(),
                on_disk: String::new(),
            }
        })
    }
    pub fn save(&mut self) -> Result<(), String> {
        let text = json(&self.value);
        if text != self.on_disk {
            // Until it is there nobody knows what is: the next one writes.
            self.on_disk.clear();
            write_whole(&self.path, &text)?;
            self.on_disk = text;
        }
        Ok(())
    }
}

impl<T> std::ops::Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}
impl<T> std::ops::DerefMut for Kept<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

pub type Files = BTreeMap<String, String>;

/// Beside the spec of a version that the migration wrote.
const AS_BEFORE: &str = "as-before";

/// Was this bot made before contract 2, in the version that runs or in
/// `version`? One of contract 1 was, and what the migration made of it: such a
/// bot works on as it always did. A version somebody writes later is a new
/// one. `dir`: the bot's folder. Read from disk, as the ICE hook asks this too.
pub fn as_before(dir: &Path, version: Option<u32>) -> bool {
    let running = || read::<Meta>(&dir.join("bot.json")).ok().map(|m| m.version);
    let Some(version) = version.or_else(running) else {
        return false;
    };
    let of = dir.join(format!("versions/{version}"));
    let old = |spec: Value| spec["contract"] == 1;
    of.join(AS_BEFORE).is_file() || read(&of.join("spec.json")).is_ok_and(old)
}

/// A package's file name: inside the package, plain on every system.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 200
        && !name.contains(['\\', ':', '\0'])
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

pub fn check_files(files: &Files) -> Result<(), String> {
    if let Some(bad) = files.keys().find(|n| !safe_name(n)) {
        return Err(format!("{bad} is not a file name inside the package"));
    }
    let size: usize = files.values().map(String::len).sum();
    if size > PACKAGE_MAX || files.len() > 200 {
        return Err("the package is too large (at most 2 MB and 200 files)".into());
    }
    Ok(())
}

fn read_files(dir: &Path) -> Files {
    fn walk(root: &Path, dir: &Path, out: &mut Files) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else if let (Ok(rel), Ok(text)) = (p.strip_prefix(root), std::fs::read_to_string(&p))
            {
                out.insert(rel.to_string_lossy().replace('\\', "/"), text);
            }
        }
    }
    let mut out = Files::new();
    walk(dir, dir, &mut out);
    out
}

impl Bot {
    pub fn create(root: &Path, meta: Meta, spec: Spec, files: &Files) -> Result<Bot, String> {
        let bot = Bot {
            dir: root.join(&meta.id),
            meta,
            spec,
            state: State::default(),
            history: VecDeque::new(),
        };
        bot.write_version(bot.meta.version, &bot.spec, files)?;
        make_dirs(&bot.data()).map_err(|e| e.to_string())?;
        bot.save_state()?;
        // Last: a folder without it is not a bot.
        bot.save_meta()?;
        Ok(bot)
    }

    pub fn load(dir: &Path) -> Result<Bot, String> {
        let meta: Meta = read(&dir.join("bot.json"))?;
        let spec = Spec::parse(read(
            &dir.join(format!("versions/{}/spec.json", meta.version)),
        )?)?;
        let state: State = read(&dir.join("state.json"))?;
        let history = std::fs::read_to_string(dir.join("history.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect::<Vec<RunRecord>>();
        let skip = history.len().saturating_sub(RUNS_KEPT);
        let mut bot = Bot {
            dir: dir.to_path_buf(),
            meta,
            spec,
            state,
            history: history.into_iter().skip(skip).collect(),
        };
        // The node went down in the middle.
        for e in &mut bot.state.events {
            if e.stage == Stage::Acting {
                e.stage = Stage::Unknown;
                e.error = Some("the node went down while it was being written".into());
            }
        }
        if bot.state.trial.state == "running" {
            bot.state.trial.state = "failed".into();
            bot.state.trial.reason = Some("the node went down during the trial".into());
        }
        Ok(bot)
    }

    pub fn data(&self) -> PathBuf {
        self.dir.join("data")
    }
    pub fn package(&self, version: u32) -> PathBuf {
        self.dir.join(format!("versions/{version}/files"))
    }
    pub fn files(&self, version: u32) -> Files {
        read_files(&self.package(version))
    }
    pub fn spec_of(&self, version: u32) -> Result<Spec, String> {
        if version == self.meta.version {
            return Ok(self.spec.clone());
        }
        let path = self.dir.join(format!("versions/{version}/spec.json"));
        if !path.is_file() {
            return Err(format!("there is no version {version}"));
        }
        Spec::parse(read(&path)?)
    }
    pub fn versions(&self) -> Vec<u32> {
        (1..=self.meta.last_version)
            .filter(|v| self.dir.join(format!("versions/{v}/spec.json")).is_file())
            .collect()
    }

    pub fn write_version(&self, version: u32, spec: &Spec, files: &Files) -> Result<(), String> {
        check_files(files)?;
        // Left by a migration that was cut before this number was taken.
        match std::fs::remove_file(self.as_before_mark(version)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        let package = self.package(version);
        make_dirs(&package).map_err(|e| e.to_string())?;
        for (name, text) in files {
            write_whole(&package.join(name), text)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    package.join(name),
                    std::fs::Permissions::from_mode(0o700),
                );
            }
        }
        write_whole(
            &self.dir.join(format!("versions/{version}/spec.json")),
            &json(spec),
        )
    }

    pub(crate) fn as_before_mark(&self, version: u32) -> PathBuf {
        self.dir.join(format!("versions/{version}/{AS_BEFORE}"))
    }
    /// That version is an older one in the words of contract 2 ([`as_before`]).
    pub fn mark_as_before(&self, version: u32) -> Result<(), String> {
        write_whole(&self.as_before_mark(version), "")
    }
    pub fn as_before(&self, version: u32) -> bool {
        as_before(&self.dir, Some(version))
    }

    pub fn save_meta(&self) -> Result<(), String> {
        write_whole(&self.dir.join("bot.json"), &json(&self.meta))
    }
    pub fn save_state(&self) -> Result<(), String> {
        write_whole(&self.dir.join("state.json"), &json(&self.state))
    }

    /// Keeps a run. An empty check like the one before it only counts up.
    pub fn record(&mut self, mut run: RunRecord) {
        self.state.runs += 1;
        run.n = self.state.runs;
        run.version = self.meta.version;
        run.times = 1;
        self.state.last_run = Some(run.clone());
        match self.history.back_mut() {
            Some(last) if last.empty() && run.empty() && last.version == run.version => {
                run.times = last.times + 1;
                *last = run;
            }
            _ => self.history.push_back(run),
        }
        while self.history.len() > RUNS_KEPT {
            self.history.pop_front();
        }
        let text: String = self.history.iter().map(|r| json(r) + "\n").collect();
        let _ = write_whole(&self.dir.join("history.jsonl"), &text);
    }

    /// Takes an event in, once.
    pub fn take(&mut self, event: Event) -> Taken {
        let s = &self.state;
        let own = event
            .author
            .as_ref()
            .is_some_and(|a| self.spec.ignore_authors.contains(a))
            || event
                .source_id
                .as_ref()
                .is_some_and(|i| s.written.contains(i));
        if own || s.done.contains(&event.key) || s.events.iter().any(|e| e.key == event.key) {
            return Taken::Known;
        }
        if s.events.len() >= EVENTS_MAX {
            return Taken::Full;
        }
        self.state.events.push(event);
        Taken::New
    }

    /// The event is through: only its key stays.
    pub fn through(&mut self, key: &str) {
        self.state.events.retain(|e| e.key != key);
        self.note_done(key);
    }
    pub fn note_done(&mut self, key: &str) {
        if !self.state.done.contains(&key.to_string()) {
            self.state.done.push_back(key.to_string());
        }
        while self.state.done.len() > DONE_KEPT {
            self.state.done.pop_front();
        }
    }
    pub fn event(&mut self, key: &str) -> Option<&mut Event> {
        self.state.events.iter_mut().find(|e| e.key == key)
    }
}
