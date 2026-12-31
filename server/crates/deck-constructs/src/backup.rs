//! Copies of the ledger and the bots, whether they can be read back, and the
//! way back (ADR 0016). A copy is a folder in `constructs-backup/`, or in the
//! user's `backup_dir`, with a `manifest.json` that names every file and its
//! SHA-256. It gets its name once it is whole; a file that did not change is
//! a hard link into the copy before it, once its digest was looked at again.
//!
//! `registry.json` beside the copies says without the ledger, the engine or a
//! server what there is, where it lies, which secrets it needs and how to get
//! it back.
//!
//! **Going back** brings only what is missing or cannot be read, next to the
//! bots that run: one that is there is never written over, what is replaced is
//! moved to `constructs-backup/replaced/`, nothing is deleted. So it needs no
//! stop. A server that runs does it itself; without one the command does it,
//! holding the lock no server starts without. What came back stands still, and
//! what it may have written since the copy is looked up before it writes.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::compare;
use crate::engine::{internal, invalid, text, Answer, Engine, Live, Refusal, NEVER};
use crate::hold;
use crate::ledger::{self, Ledger, Query, Record};
use crate::ran;
use crate::settings::Settings;
use crate::store::{write_whole, Bot, Desired, Event, Stage};

const FORMAT: u32 = 1;
const DAILY: &str = "daily";
const DAILY_KEPT: usize = 14;
/// Those made by hand or before a step that may go wrong.
const OTHERS_KEPT: usize = 5;
/// A `data` folder above this is left out, and named.
const DATA_MAX: u64 = 4 * 1024 * 1024;
/// The server has more to do in its first minutes, and one that crashes at
/// once should not fill the disk.
const SETTLED_MS: u64 = 600_000;
const LOOK_EVERY_MS: u64 = 60_000;
const AGAIN_AFTER_MS: u64 = 3_600_000;
const REGISTRY: &str = "registry.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    /// `daily`, `hand`, or the step it was made before.
    pub why: String,
    pub at_ms: u64,
    /// Of the folder of bots it was made of: another one's rights do not count here.
    pub node: String,
    pub version: String,
    /// By path, with `/`: `constructs/<id>/...`, `constructs-ledger/...`, `constructs-archive/...`.
    pub files: BTreeMap<String, FileOf>,
    /// Id and name of every bot that is whole in it.
    pub bots: BTreeMap<String, String>,
    pub archived: BTreeMap<String, String>,
    /// What is not in it, and why.
    #[serde(default)]
    pub left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOf {
    pub size: u64,
    pub sha256: String,
}

/// Where all of it lies.
#[derive(Debug, Clone)]
pub struct Places {
    /// The folder of the bots; its neighbours are the rest.
    pub root: PathBuf,
    /// The folder of the copies.
    pub copies: PathBuf,
    pub node: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn at(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn make_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(at(dir))?;
    ledger::private(dir, 0o700).map_err(at(dir))
}

impl Places {
    /// By the settings of the node. `root` as the engine has it.
    pub fn new(root: &Path, settings: &Settings) -> Result<Places, String> {
        let local = ledger::beside(root, "backup");
        make_dir(&local)?;
        let node = node_id(&local)?;
        let copies = match &settings.backup_dir {
            None => local,
            Some(dir) => {
                // A disk that is not there must not become a folder on this one.
                if !dir.is_dir() && !dir.parent().is_some_and(Path::is_dir) {
                    return Err(format!("backup_dir {} is not there", dir.display()));
                }
                let own = dir.join(format!("constructs-{node}"));
                make_dir(&own)?;
                own
            }
        };
        Ok(Places {
            root: root.into(),
            copies,
            node,
        })
    }

    fn local(&self) -> PathBuf {
        ledger::beside(&self.root, "backup")
    }
    fn part(&self, what: &str) -> PathBuf {
        ledger::beside(&self.root, what)
    }
}

/// Tells this folder of bots from any other whose copies lie in the same place.
fn node_id(local: &Path) -> Result<String, String> {
    // The daily copy and the migration's may both be the first to ask.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let path = local.join("node");
    if let Ok(id) = std::fs::read_to_string(&path) {
        let id = id.trim();
        if id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(id.into());
        }
    }
    let id = crate::runs::random()[..12].to_string();
    write_whole(&path, &id)?;
    Ok(id)
}

fn stamp(ms: u64) -> String {
    // `2027-01-15T08:00:00Z` as a file name of every system.
    ledger::when(ms).replace([':', '-'], "")
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Below `dir`, never through a link; the deepest first is not promised.
fn walk(dir: &Path, on: &mut dyn FnMut(&Path)) {
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    all.sort_by_key(std::fs::DirEntry::file_name);
    for e in all {
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path(), on),
            Ok(t) if t.is_file() => on(&e.path()),
            _ => {}
        }
    }
}

fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join("manifest.json");
    let text = std::fs::read_to_string(&path).map_err(at(&path))?;
    let said = std::fs::read_to_string(dir.join("manifest.sha256")).unwrap_or_default();
    if said.trim() != crate::digest(text.as_bytes()) {
        return Err(format!("{}: its digest is another", path.display()));
    }
    let m: Manifest =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if m.format > FORMAT {
        return Err(format!("{} is of a newer server", path.display()));
    }
    // The paths lead to where files are written.
    let inside = |p: &String| {
        Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    };
    if !m.files.keys().all(inside) || p_bad(&m) {
        return Err(format!(
            "{} names a file outside of the copy",
            path.display()
        ));
    }
    Ok(m)
}

fn p_bad(m: &Manifest) -> bool {
    let id = |id: &String| {
        id.starts_with("bot-") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    !m.bots.keys().chain(m.archived.keys()).all(id)
}

/// The copies in `dir` and in the folders of nodes below it, the newest
/// first; what cannot be read, with the reason.
pub fn copies_in(dir: &Path) -> (Vec<(PathBuf, Manifest)>, Vec<String>) {
    let (mut found, mut bad) = (Vec::new(), Vec::new());
    let mut look = |dir: &Path, deeper: &mut Vec<PathBuf>| {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if name.starts_with('.') || !path.is_dir() {
                continue;
            }
            if path.join("manifest.json").exists() {
                match read_manifest(&path) {
                    Ok(m) => found.push((path, m)),
                    Err(e) => bad.push(e),
                }
            } else if name.starts_with("constructs-") {
                deeper.push(path);
            }
        }
    };
    let mut deeper = Vec::new();
    look(dir, &mut deeper);
    for d in deeper {
        look(&d, &mut Vec::new());
    }
    found.sort_by(|(_, a), (_, b)| (b.at_ms, &b.name).cmp(&(a.at_ms, &a.name)));
    (found, bad)
}

fn told_of(m: &Manifest) -> Value {
    let named = |of: &BTreeMap<String, String>| {
        of.iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect::<Vec<_>>()
    };
    json!({
        "name": m.name, "why": m.why, "at_ms": m.at_ms, "version": m.version, "node": m.node,
        "bytes": m.files.values().map(|f| f.size).sum::<u64>(), "files": m.files.len(),
        "bots": named(&m.bots), "archived": named(&m.archived), "left_out": m.left_out,
    })
}

/// Makes one copy, file by file.
struct Copy<'a> {
    dir: PathBuf,
    before: Option<&'a (PathBuf, Manifest)>,
    files: BTreeMap<String, FileOf>,
}

impl Copy<'_> {
    fn put(&mut self, name: String, bytes: &[u8]) -> Result<(), String> {
        let of = FileOf {
            size: bytes.len() as u64,
            sha256: crate::digest(bytes),
        };
        let to = self.dir.join(&name);
        make_dir(to.parent().unwrap_or(&self.dir))?;
        let had = self
            .before
            .filter(|(_, m)| m.files.get(&name) == Some(&of))
            .map(|(dir, _)| dir.join(&name))
            // Looked at again: a file that went bad is not carried on.
            .filter(|p| std::fs::read(p).is_ok_and(|b| crate::digest(&b) == of.sha256));
        if had.is_none_or(|p| std::fs::hard_link(p, &to).is_err()) {
            let mut f = File::create(&to).map_err(at(&to))?;
            ledger::private(&to, 0o600).map_err(at(&to))?;
            f.write_all(bytes)
                .and_then(|()| f.sync_all())
                .map_err(at(&to))?;
        }
        self.files.insert(name, of);
        Ok(())
    }
}

/// The files of a bot that the engine writes anew all the time: taken
/// together, under its lock, or the state would not fit its parts. (What this
/// node was told of its runs, and what a comparison came to, is no news
/// anywhere else.)
fn state_files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(at(dir))?.flatten() {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if path.is_file() && !name.ends_with(".tmp") && name != ran::FILE && name != compare::FILE {
            out.push((name, std::fs::read(&path).map_err(at(&path))?));
        }
    }
    Ok(out)
}

/// Makes a copy of everything now. Its name.
///
/// Only one at a time, and never beside `Ledger::shrink`: the caller holds
/// the keeper's place (`Keeper::alone`).
fn make(engine: &Engine, places: &Places, why: &str) -> Result<Manifest, String> {
    let stop = engine.going_down();
    let now = engine.host.now_ms();
    let (had, _) = copies_in(&places.copies);
    let mut name = stamp(now);
    while places.copies.join(&name).exists() {
        name.push('x');
    }
    // Of one that was cut.
    for e in std::fs::read_dir(&places.copies)
        .map_err(at(&places.copies))?
        .flatten()
    {
        if e.file_name().to_string_lossy().starts_with(".new-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    // Beside every copy, also in a folder set since the last one.
    lock(&engine.keeper.state).registry.clear();
    write_registry(engine, places);
    let dir = places.copies.join(format!(".new-{name}"));
    make_dir(&dir)?;
    let mut copy = Copy {
        dir: dir.clone(),
        before: had.first(),
        files: BTreeMap::new(),
    };
    let mut left_out = Vec::new();
    let mut bots = BTreeMap::new();
    let gone = || "the server goes down".to_string();

    // The bots before the ledger: what a state says was done stands in it.
    let ids: Vec<String> = engine.lock().keys().cloned().collect();
    for id in ids {
        if stop.load(Ordering::Relaxed) {
            return Err(gone());
        }
        let state = {
            let all = engine.lock();
            let Some(l) = all.get(&id) else { continue };
            (
                l.bot.spec.name.clone(),
                l.bot.dir.clone(),
                state_files(&l.bot.dir)?,
            )
        };
        let (title, from, files) = state;
        for (file, bytes) in files {
            copy.put(format!("constructs/{id}/{file}"), &bytes)?;
        }
        add_folder(
            &mut copy,
            &from.join("versions"),
            &format!("constructs/{id}/versions"),
        )?;
        let data = from.join("data");
        let heavy = crate::move_to::size_of(&data);
        if heavy > DATA_MAX {
            left_out.push(format!(
                "the data folder of {title} ({id}): {} MB",
                heavy / 1024 / 1024
            ));
        } else {
            add_folder(&mut copy, &data, &format!("constructs/{id}/data"))?;
        }
        bots.insert(id, title);
    }
    for (id, why) in engine.broken().iter() {
        left_out.push(format!("{id}: it cannot be read ({why})"));
    }
    let of_all = places.root.join(crate::migrate::FILE);
    if let Ok(bytes) = std::fs::read(&of_all) {
        copy.put(format!("constructs/{}", crate::migrate::FILE), &bytes)?;
    }
    let mut archived = BTreeMap::new();
    let archive = places.part("archive");
    for e in std::fs::read_dir(&archive).into_iter().flatten().flatten() {
        let (id, from) = (e.file_name().to_string_lossy().into_owned(), e.path());
        let Ok(bot) = Bot::load(&from) else {
            left_out.push(format!("{id} of the archive: it cannot be read"));
            continue;
        };
        let heavy = crate::move_to::size_of(&bot.data()) > DATA_MAX;
        if heavy {
            left_out.push(format!(
                "the data folder of {} ({id}), archived",
                bot.spec.name
            ));
        }
        let data = bot.data();
        let mut all = Vec::new();
        walk(&from, &mut |p| {
            if !(heavy && p.starts_with(&data))
                && p != from.join(ran::FILE)
                && p != from.join(compare::FILE)
            {
                all.push(p.to_path_buf());
            }
        });
        for p in all {
            let rel = slashed(p.strip_prefix(&from).unwrap_or(&p));
            copy.put(
                format!("constructs-archive/{id}/{rel}"),
                &std::fs::read(&p).map_err(at(&p))?,
            )?;
        }
        archived.insert(id, bot.spec.name.clone());
    }
    for (path, len) in engine.ledger.parts()? {
        if stop.load(Ordering::Relaxed) {
            return Err(gone());
        }
        let mut bytes = std::fs::read(&path).map_err(at(&path))?;
        bytes.truncate(len as usize);
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        copy.put(format!("constructs-ledger/{file}"), &bytes)?;
    }
    if let Some(bytes) = engine.host.settings().and_then(|p| std::fs::read(p).ok()) {
        copy.put("settings.json".into(), &bytes)?;
    }
    copy.put(REGISTRY.into(), registry(engine, places)?.as_bytes())?;

    let manifest = Manifest {
        format: FORMAT,
        name: name.clone(),
        why: why.into(),
        at_ms: now,
        node: places.node.clone(),
        version: engine.host.version(),
        files: copy.files,
        bots,
        archived,
        left_out,
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_whole(
        &dir.join("manifest.sha256"),
        &crate::digest(text.as_bytes()),
    )?;
    write_whole(&dir.join("manifest.json"), &text)?;
    ledger::sync_dir(&dir).map_err(at(&dir))?;
    let done = places.copies.join(&name);
    std::fs::rename(&dir, &done).map_err(at(&done))?;
    ledger::sync_dir(&places.copies).map_err(at(&places.copies))?;
    prune(engine, places);
    Ok(manifest)
}

fn add_folder(copy: &mut Copy, from: &Path, to: &str) -> Result<(), String> {
    let mut all = Vec::new();
    walk(from, &mut |p| all.push(p.to_path_buf()));
    for p in all {
        let rel = slashed(p.strip_prefix(from).unwrap_or(&p));
        match std::fs::read(&p) {
            Ok(bytes) => copy.put(format!("{to}/{rel}"), &bytes)?,
            // A program of the bot works in there meanwhile.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(at(&p)(e)),
        }
    }
    Ok(())
}

/// Lets the oldest go. The last copy that holds a bot which cannot be read
/// now stays: it is the only way back.
fn prune(engine: &Engine, places: &Places) {
    let (all, _) = copies_in(&places.copies);
    let needed: HashSet<&Path> = engine
        .broken()
        .iter()
        .filter_map(|(id, _)| all.iter().find(|(_, m)| m.bots.contains_key(id)))
        .map(|(dir, _)| dir.as_path())
        .collect();
    let (mut daily, mut others) = (0, 0);
    for (dir, m) in &all {
        let (n, most) = if m.why == DAILY {
            (&mut daily, DAILY_KEPT)
        } else {
            (&mut others, OTHERS_KEPT)
        };
        *n += 1;
        if *n > most && !needed.contains(dir.as_path()) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

// ---- can it be read back? ----

/// Reads every file of a copy into a folder of its own, opens the ledger and
/// the bots in there as a server would, and compares them with the ones it was
/// made of (`engine`; `None`: only the copy itself). What is wrong with it is
/// in `problems`.
pub fn verify(
    places: &Places,
    dir: &Path,
    m: &Manifest,
    engine: Option<&Engine>,
) -> Result<Value, String> {
    let scratch = places
        .local()
        .join(format!(".try-{}", crate::runs::random()));
    make_dir(&scratch)?;
    let done = verify_in(&scratch, places, dir, m, engine);
    let _ = std::fs::remove_dir_all(&scratch);
    done
}

/// A file of the copy, if it is still what was put there.
fn read_file(dir: &Path, name: &str, of: &FileOf) -> Result<Vec<u8>, String> {
    let path = dir.join(name);
    let bytes = std::fs::read(&path).map_err(|e| format!("{name}: {e}"))?;
    if bytes.len() as u64 != of.size || crate::digest(&bytes) != of.sha256 {
        return Err(format!("{name}: it is not what was put there"));
    }
    Ok(bytes)
}

/// Writes the files below `what` of the copy to `to`.
fn unpack(dir: &Path, m: &Manifest, what: &str, to: &Path, sync: bool) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    for (name, of) in &m.files {
        let Some(rel) = name.strip_prefix(what).and_then(|r| r.strip_prefix('/')) else {
            continue;
        };
        let put = |bytes: Vec<u8>| -> Result<(), String> {
            let path = to.join(rel);
            make_dir(path.parent().unwrap_or(to))?;
            let mut f = File::create(&path).map_err(at(&path))?;
            // A program of a package is started as it is.
            let mode = if rel.contains("/files/") {
                0o700
            } else {
                0o600
            };
            ledger::private(&path, mode).map_err(at(&path))?;
            f.write_all(&bytes).map_err(at(&path))?;
            if sync {
                f.sync_all().map_err(at(&path))?;
            }
            Ok(())
        };
        if let Err(e) = read_file(dir, name, of).and_then(put) {
            problems.push(e);
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn verify_in(
    scratch: &Path,
    places: &Places,
    dir: &Path,
    m: &Manifest,
    engine: Option<&Engine>,
) -> Result<Value, String> {
    let mut problems = Vec::new();
    unpack(dir, m, "constructs", &scratch.join("constructs"), false)
        .unwrap_or_else(|p| problems.extend(p));
    unpack(
        dir,
        m,
        "constructs-archive",
        &scratch.join("archive"),
        false,
    )
    .unwrap_or_else(|p| problems.extend(p));
    let copy = scratch.join("constructs-ledger");
    unpack(dir, m, "constructs-ledger", &copy, false).unwrap_or_else(|p| problems.extend(p));
    for (name, of) in m.files.iter().filter(|(n, _)| !n.contains('/')) {
        problems.extend(read_file(dir, name, of).err());
    }
    for (all, from) in [(&m.bots, "constructs"), (&m.archived, "archive")] {
        for (id, name) in all {
            let of = scratch.join(from).join(id);
            if let Err(e) = Bot::load(&of).and_then(Live::open) {
                problems.push(format!(
                    "{name} ({id}) does not open: {}",
                    e.replace(&slashed(scratch), "")
                ));
            }
            // A version is never changed once it is written.
            let own = |v: &Path| v.join("versions");
            let live = own(&places.root.join(id));
            if engine.is_some() && from == "constructs" && live.is_dir() {
                walk(&own(&of), &mut |p| {
                    let now = p.strip_prefix(own(&of)).map(|r| live.join(r));
                    if now.is_ok_and(|now| std::fs::read(now).ok() != std::fs::read(p).ok()) {
                        problems.push(format!(
                            "{name} ({id}): {} is another one here",
                            slashed(p.strip_prefix(&of).unwrap_or(p))
                        ));
                    }
                });
            }
        }
    }
    let of_copy = Ledger::open(copy);
    let had = of_copy.ids()?;
    for segment in of_copy.torn() {
        problems.push(format!(
            "the ledger's segment {segment} has lines nobody can read"
        ));
    }
    let mut shorter = Value::Null;
    if let Some(engine) = engine {
        // The live one has more by now, and less of what `shrink` took.
        let now: BTreeMap<u64, _> = engine.ledger.ids()?.into_iter().map(|e| (e.0, e)).collect();
        let mut gone = 0;
        for e in &had {
            match now.get(&e.0) {
                Some(n) if n == e => {}
                Some(_) => {
                    problems.push(format!("record {} of the ledger is another one here", e.0));
                    break;
                }
                None => gone += 1,
            }
        }
        shorter = gone.into();
    }
    problems.truncate(50);
    Ok(json!({
        "ok": problems.is_empty(), "name": m.name, "at_ms": m.at_ms, "files": m.files.len(),
        "bytes": m.files.values().map(|f| f.size).sum::<u64>(), "bots": m.bots.len() + m.archived.len(),
        "records": had.len(), "only_in_copy": shorter, "left_out": m.left_out, "problems": problems,
    }))
}

// ---- the way back ----

/// What stands in the way of a bot of the copy, or nothing: it can come back.
fn in_the_way(
    places: &Places,
    ledger: &Ledger,
    engine: Option<&Engine>,
    id: &str,
    named: bool,
) -> Option<String> {
    let (here, broken) = match engine {
        Some(e) => (
            e.read(id, |_| ()).is_ok(),
            e.broken().iter().any(|(b, _)| b == id),
        ),
        None => {
            let dir = places.root.join(id);
            let sound = Bot::load(&dir).and_then(Live::open).is_ok();
            (sound, dir.exists() && !sound)
        }
    };
    if here {
        return Some("it is here: a bot that can be read is never written over".into());
    }
    if places.part("archive").join(id).exists() {
        return Some("it is in the archive".into());
    }
    if places.root.join(id).join("bot.json").exists() && !broken {
        return Some("it is another user's".into());
    }
    if named || broken {
        return None;
    }
    let q = Query {
        bot: Some(id.into()),
        kind: Some("decision".into()),
        action: Some(GONE.into()),
        limit: 1,
        ..Default::default()
    };
    let (found, _) = ledger.search(&q).ok()?;
    found
        .first()
        .map(|r| format!("{} Name it with --bot to have it back", r.text))
}

/// The `action` of the record a bot leaves when its folder goes.
const GONE: &str = "gone";

pub(crate) fn gone(bot: &Bot, now: u64) -> Record {
    let text = match &bot.meta.leaving {
        Some(to) => format!("The bot was moved to {to}: it goes on there."),
        None => "The bot was deleted here.".into(),
    };
    Record {
        at_ms: now,
        kind: "decision".into(),
        bot: Some(bot.meta.id.clone()),
        bot_name: Some(bot.spec.name.clone()),
        bot_version: Some(bot.meta.version),
        action: Some(GONE.into()),
        text,
        ..Default::default()
    }
}

/// An event taken by a bot that came back from a copy: it may have been
/// written since, so the target is looked at first; without `verify` the user is asked.
pub(crate) fn first_look(bot: &Bot, mut e: Event) -> Event {
    if bot.state.look_first && bot.spec.work.act.is_some() {
        e.stage = Stage::Unknown;
        e.error = Some("the bot came back from a copy: this may have been written since".into());
        e.due_ms = if bot.spec.work.verify.is_some() {
            0
        } else {
            NEVER
        };
    }
    e
}

/// A bot out of a copy, before it takes its place. It stands still, and
/// nothing it may have done since the copy is done again blindly.
fn settle(
    dir: &Path,
    m: &Manifest,
    places: &Places,
    owner: &str,
    ledger: &Ledger,
    now: u64,
) -> Result<(), String> {
    let bot = Bot::load(dir)?;
    let (id, mut live) = (bot.meta.id.clone(), Live::open(bot)?);
    let since = format!("It came back from the copy of {}", ledger::when(m.at_ms));
    for o in &mut live.sessions.open {
        // Numbers of another life, maybe of another machine.
        (o.pid, o.born) = (None, None);
    }
    live.sessions.left(now, |_| false);
    // What the ledger here knows to be written since is through.
    let q = Query {
        bot: Some(id.clone()),
        kind: Some("result".into()),
        limit: usize::MAX,
        ..Default::default()
    };
    let (results, _) = ledger.search(&q)?;
    let mark = format!("{id}/event/");
    for r in &results {
        let key = r.op.as_deref().and_then(|o| o.strip_prefix(mark.as_str()));
        if let Some((key, _)) = key.and_then(|k| k.rsplit_once('/')) {
            live.bot.through(key);
        }
    }
    let whole = live.bot.spec.whole().is_some();
    let b = &mut live.bot;
    b.state.look_first = true;
    let events = std::mem::take(&mut b.state.events);
    b.state.events = events
        .into_iter()
        .map(|e| {
            if e.stage == Stage::Failed {
                e
            } else {
                first_look(b, e)
            }
        })
        .collect();
    if whole {
        // Its next session is told, as after one that was cut.
        let why = format!("{since}; what was done after that is not in it");
        let tasks = b.state.events.iter().map(|e| Some(e.key.clone()));
        for task in std::iter::once(None).chain(tasks) {
            let who = crate::runs::RunRef {
                bot: id.clone(),
                task,
                run: "of the copy".into(),
                ..Default::default()
            };
            live.sessions.cut(&who, m.at_ms, now, why.clone());
        }
    }
    hold::of_a_copy(&mut live, m.node != places.node);
    let b = &mut live.bot;
    let s = &mut b.state;
    if s.desired == Desired::Active {
        s.desired = Desired::Stopped;
    }
    (s.next_ms, s.waiting) = (None, Some(since));
    b.meta.leaving = None;
    b.meta.revision += 1;
    if m.node != places.node {
        // What was allowed there, or what somebody wrote into the copy, says nothing here.
        *live.confirm = Default::default();
        b.meta.owner = owner.into();
        (b.meta.made_by, b.meta.parent) = (None, None);
        b.state.tested.clear();
        b.state.asks.clear();
        b.state.no_hooks.clear();
        for v in b.versions() {
            let spec = b.spec_of(v)?;
            let mut asks = spec.rights(&b.files(v));
            // Whether there are any on this node is not looked up here.
            if spec.whole().is_some_and(|(a, _)| a.harness.is_some()) {
                asks.push(crate::profile::NO_HOOKS.into());
            }
            if asks.is_empty() {
                asks.push("to run at all: it came from another node's copy".into());
            }
            b.state.asks.insert(v, asks);
        }
    }
    live.save()?;
    live.bot.save_meta()
}

/// How the ledger comes back.
enum Merge {
    /// Everything of the copy is here.
    Nothing,
    /// Segments that are missing or damaged here.
    Segments(Vec<u32>),
    /// The one here is another, younger one: it goes on behind the copy's.
    Behind,
}

fn merge_of(ledger: &Ledger, copy: &Ledger) -> Result<Merge, String> {
    let (had, now) = (copy.ids()?, ledger.ids()?);
    if had.is_empty() {
        return Ok(Merge::Nothing);
    }
    let here: BTreeMap<u64, _> = now.iter().map(|e| (e.0, e)).collect();
    let common = had.iter().filter(|e| here.contains_key(&e.0)).count();
    let same = had.iter().filter(|e| here.get(&e.0) == Some(e)).count();
    let later = common == 0 && now.first().is_some_and(|n| n.0 > had[had.len() - 1].0);
    if later || (same > 0 && same == common) {
        // One history. Records that `shrink` took are not missing.
        let torn = ledger.torn();
        let (there, own) = (copy.numbers()?, ledger.numbers()?);
        let lost: Vec<u32> = there
            .into_iter()
            .filter(|n| torn.contains(n) || !own.contains(n))
            .collect();
        return Ok(if lost.is_empty() {
            Merge::Nothing
        } else {
            Merge::Segments(lost)
        });
    }
    Ok(Merge::Behind)
}

/// Puts what the ledger here lacks before or between what it has.
fn bring_ledger(
    places: &Places,
    ledger: &Ledger,
    copy: &Ledger,
    merge: &Merge,
    now: u64,
) -> Result<(), String> {
    let aside = places
        .local()
        .join("replaced")
        .join(format!("{}-ledger", stamp(now)));
    match merge {
        Merge::Nothing => Ok(()),
        Merge::Segments(lost) => ledger.swap(|dir| {
            make_dir(&aside)?;
            for n in lost {
                let (from, to) = (ledger::path_of(copy.dir(), *n), ledger::path_of(dir, *n));
                let bytes = join_lines(
                    &std::fs::read(&from).map_err(at(&from))?,
                    &std::fs::read(&to).unwrap_or_default(),
                );
                if to.exists() {
                    std::fs::copy(&to, aside.join(to.file_name().unwrap_or_default()))
                        .map_err(at(&to))?;
                }
                let tmp = to.with_extension("tmp");
                let mut f = File::create(&tmp).map_err(at(&tmp))?;
                ledger::private(&tmp, 0o600).map_err(at(&tmp))?;
                f.write_all(&bytes)
                    .and_then(|()| f.sync_all())
                    .map_err(at(&tmp))?;
                drop(f);
                std::fs::rename(&tmp, &to).map_err(at(&to))?;
            }
            ledger::sync_dir(dir).map_err(at(dir))
        }),
        Merge::Behind => ledger.swap(|dir| {
            let ready = ledger::made_ready(dir);
            let building = ready.with_extension("tmp");
            for old in [&ready, &building] {
                if old.exists() {
                    std::fs::remove_dir_all(old).map_err(at(old))?;
                }
            }
            make_dir(&building)?;
            for n in copy.numbers()? {
                let to = ledger::path_of(&building, n);
                std::fs::copy(ledger::path_of(copy.dir(), n), &to).map_err(at(&to))?;
                File::options()
                    .write(true)
                    .open(&to)
                    .and_then(|f| f.sync_all())
                    .map_err(at(&to))?;
            }
            // Its records get numbers behind those of the copy.
            let whole = Ledger::open(building.clone());
            let young = Ledger::open(dir.into());
            let (mut all, _) = young.search(&Query {
                limit: usize::MAX,
                ..Default::default()
            })?;
            all.reverse();
            for r in all {
                whole.append(r, &[])?;
            }
            whole.parts()?;
            drop((whole, young));
            std::fs::rename(&building, &ready).map_err(at(&ready))?;
            make_dir(aside.parent().unwrap_or(&aside))?;
            // Cut in between, the next start takes `ready` (`Ledger::open`).
            std::fs::rename(dir, &aside).map_err(at(dir))?;
            std::fs::rename(&ready, dir).map_err(at(dir))
        }),
    }
}

/// The records of both by `seq`; of one that both have, the first.
fn join_lines(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut all: BTreeMap<u64, &[u8]> = BTreeMap::new();
    for line in b
        .split_inclusive(|c| *c == b'\n')
        .chain(a.split_inclusive(|c| *c == b'\n'))
    {
        if let Ok(r) = serde_json::from_slice::<Record>(line) {
            if line.ends_with(b"\n") {
                all.insert(r.seq, line);
            }
        }
    }
    all.into_values().collect::<Vec<_>>().concat()
}

/// What to bring back.
pub struct Wish<'a> {
    pub dir: &'a Path,
    pub manifest: &'a Manifest,
    /// This bot alone; the ledger stays as it is.
    pub bot: Option<&'a str>,
    /// Without it: only what would be done.
    pub confirm: bool,
}

/// Brings back what is missing here or cannot be read. The caller holds the
/// lock of the folder: the engine, or a command while no server runs.
pub fn restore(
    places: &Places,
    ledger: &Ledger,
    engine: Option<&Engine>,
    owner: &str,
    wish: &Wish,
    now: u64,
) -> Result<Value, Refusal> {
    let (dir, m) = (wish.dir, wish.manifest);
    if let Some(id) = wish.bot {
        if !m.bots.contains_key(id) && !m.archived.contains_key(id) {
            return Err(("not_found", format!("the copy {} has no bot {id}", m.name)));
        }
    }
    let (mut back, mut stay) = (Vec::new(), Vec::new());
    for (all, archived) in [(&m.bots, false), (&m.archived, true)] {
        for (id, name) in all
            .iter()
            .filter(|(id, _)| wish.bot.is_none_or(|b| b == *id))
        {
            match in_the_way(places, ledger, engine, id, wish.bot.is_some()) {
                None => back.push((id, name, archived)),
                Some(why) => stay.push(json!({ "id": id, "name": name, "why": why })),
            }
        }
    }
    let scratch = places
        .local()
        .join(format!(".try-{}", crate::runs::random()));
    make_dir(&scratch).map_err(internal)?;
    let done = (|| {
        let broken = |p: Vec<String>| {
            (
                "broken",
                format!(
                    "the copy {} is damaged, nothing was changed: {}",
                    m.name,
                    p.join("; ")
                ),
            )
        };
        // All of it is read and proved before the first thing here changes.
        let copy = scratch.join("constructs-ledger");
        let mut merge = Merge::Nothing;
        let mut of_copy = None;
        if wish.bot.is_none() {
            unpack(dir, m, "constructs-ledger", &copy, true).map_err(broken)?;
            let l = Ledger::open(copy);
            merge = merge_of(ledger, &l).map_err(internal)?;
            of_copy = Some(l);
        }
        for (id, _, archived) in &back {
            let from = if *archived {
                "constructs-archive"
            } else {
                "constructs"
            };
            unpack(dir, m, &format!("{from}/{id}"), &scratch.join(id), true).map_err(broken)?;
            std::fs::create_dir_all(scratch.join(id).join("data"))
                .map_err(|e| internal(e.to_string()))?;
            Bot::load(&scratch.join(id)).map_err(|e| broken(vec![e]))?;
        }
        let mut told = json!({
            "name": m.name, "at_ms": m.at_ms, "restored": false,
            "bots": back.iter().map(|(id, name, _)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
            "stay": stay,
            "ledger": match &merge {
                Merge::Nothing => "nothing is missing",
                Merge::Segments(_) => "missing or damaged parts come back",
                Merge::Behind => "the copy's records come back, before those written here since",
            },
            "left_out": m.left_out,
        });
        if !wish.confirm {
            return Ok(told);
        }
        if let Some(copy) = &of_copy {
            bring_ledger(places, ledger, copy, &merge, now).map_err(internal)?;
        }
        for (id, name, archived) in &back {
            let from = scratch.join(id);
            settle(&from, m, places, owner, ledger, now).map_err(internal)?;
            let to = if *archived {
                places.part("archive")
            } else {
                places.root.clone()
            };
            std::fs::create_dir_all(&to).map_err(|e| internal(e.to_string()))?;
            let to = to.join(id);
            if to.exists() {
                let aside = places.local().join("replaced");
                make_dir(&aside).map_err(internal)?;
                let aside = aside.join(format!("{}-{id}", stamp(now)));
                std::fs::rename(&to, &aside).map_err(|e| internal(at(&to)(e)))?;
            }
            std::fs::rename(&from, &to).map_err(|e| internal(at(&to)(e)))?;
            let _ = ledger::sync_dir(to.parent().unwrap_or(&to));
            if let Some(engine) = engine {
                let bot = Bot::load(&to).map_err(internal)?;
                if *archived {
                    let live = Live::open(bot).map_err(internal)?;
                    engine.archive().adopt(&live);
                } else {
                    engine.adopt(bot)?;
                }
                engine.broken().retain(|(b, _)| b != *id);
            }
            let r = Record {
                at_ms: now,
                kind: "decision".into(),
                bot: Some(id.to_string()),
                bot_name: Some(name.to_string()),
                action: Some("restored".into()),
                text: format!(
                    "The bot came back from the copy of {}, stopped.",
                    ledger::when(m.at_ms)
                ),
                ..Default::default()
            };
            ledger.append(r, &[]).map_err(internal)?;
        }
        ledger.flush();
        told["restored"] = true.into();
        Ok(told)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    done
}

// ---- the registry ----

/// What there is on this node and how to get it back, for whoever has nothing
/// but this file. Only names of secrets, and no configuration itself: where it lies.
fn registry(engine: &Engine, places: &Places) -> Result<String, String> {
    let bots: Vec<Value> = engine
        .lock()
        .values()
        .map(|l| {
            let (m, s) = (&l.bot.meta, &l.bot.spec);
            let secrets: Vec<Value> = s.secrets.iter().map(|x| json!({ "env": x.env, "from": x.from })).collect();
            let agent = s.work.agent.as_ref();
            json!({
                "id": m.id, "name": s.name, "about": s.about, "owner": m.owner, "version": m.version, "contract": s.contract,
                "desired": l.bot.state.desired, "trigger": s.trigger, "path": l.bot.dir,
                "spec": l.bot.dir.join(format!("versions/{}/spec.json", m.version)),
                "secrets": secrets, "workspace": s.whole().map(|(_, d)| d),
                "connectors": agent.map(|a| &a.connectors), "programs": s.work.programs().map(|(_, argv)| &argv[0]).collect::<BTreeSet<_>>(),
            })
        })
        .collect();
    let secrets: BTreeSet<String> = bots
        .iter()
        .flat_map(|b| b["secrets"].as_array().into_iter().flatten())
        .filter_map(|s| s["from"].as_str().map(str::to_string))
        .collect();
    let mut v = json!({
        "what": "The bots of one deck-server node: what there is, where it lies and how to get it back. Written by the server; changes are lost.",
        "format": FORMAT, "node": places.node, "server": engine.host.version(), "os": std::env::consts::OS,
        "components": {
            "bots": { "path": places.root, "holds": "one folder a bot: bot.json, state.json, versions/<n>/spec.json and files/, data/", "bots": bots },
            "ledger": { "path": engine.ledger.dir(), "holds": "what bots did and why: JSON lines, 000001.jsonl and on, the oldest first" },
            "archive": { "path": places.part("archive"), "holds": "bots that ended and were put away" },
            "copies": { "path": places.copies, "holds": "one folder a copy; manifest.json has every file with its SHA-256" },
            "settings": { "path": engine.host.settings(), "holds": "ledger_mb, backup_dir, postmortem_every_days" },
        },
        "secrets": secrets,
        "secrets_are": "names only. vault:NAME is an entry of KEY VAULT on the node, github its GitHub sign-in: put them there again on a new machine",
        "restore": [
            "See what there is: deck-server construct backup list",
            "Look whether a copy can be read back: deck-server construct backup verify [NAME]",
            "See what would come back: deck-server construct backup restore NAME",
            "Bring it back: deck-server construct backup restore NAME --confirm. Only what is missing or cannot be read; bots come back stopped. It works with the server running and without it",
            "On another machine: the same with --from FOLDER, the folder of the copies. There every bot needs the user's yes and a trial again",
            "By hand: each copy is plain files. constructs/<id>, constructs-ledger and constructs-archive go beside each other under the paths above while no server runs",
            "What a bot did and where it stood, without the bot: deck-server construct context ID",
        ],
    });
    crate::secrets::clean_value(&mut v["components"], &engine.known_secrets());
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

// ---- what runs by itself ----

/// Does the slow things one at a time, on a thread of their own.
#[derive(Default)]
pub(crate) struct Keeper {
    busy: AtomicBool,
    state: Mutex<Turn>,
    /// The last change `ledger::tick` looked at.
    seen: Mutex<Option<u64>>,
}

#[derive(Default)]
struct Turn {
    began_ms: Option<u64>,
    looked_ms: u64,
    /// Not before, after something went wrong.
    not_before_ms: u64,
    /// The day of the last daily copy.
    day: Option<String>,
    error: Option<String>,
    registry: String,
    changes: u64,
    verified: Value,
}

pub(crate) struct Alone<'a>(&'a AtomicBool);
impl Drop for Alone<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Keeper {
    pub fn alone(&self) -> Option<Alone<'_>> {
        (!self.busy.swap(true, Ordering::AcqRel)).then_some(Alone(&self.busy))
    }
    /// Waits for its turn.
    fn turn(&self, at_most: Duration) -> Result<Alone<'_>, Refusal> {
        let until = Instant::now() + at_most;
        loop {
            if let Some(a) = self.alone() {
                return Ok(a);
            }
            if Instant::now() >= until {
                return Err(("busy", "a copy is being made: try again in a moment".into()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    /// Is `changes` something `ledger::tick` has not looked at?
    pub fn news(&self, changes: u64) -> bool {
        lock(&self.seen).replace(changes) != Some(changes)
    }
    /// Until it does nothing any more.
    pub fn rest(&self, at_most: Duration) {
        let until = Instant::now() + at_most;
        while self.busy.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Everything that is not over, for `Ledger::shrink`.
fn open_work(engine: &Engine) -> ledger::Open {
    let mut open = ledger::Open {
        chats: engine.host.open_tasks(),
        ..Default::default()
    };
    // Nobody knows what is open of one that cannot be read: all of it stays.
    for (id, _) in engine.broken().iter() {
        open.bots.insert(id.clone());
        open.lives.insert(id.clone());
    }
    for (id, l) in engine.lock().iter() {
        open.bots.insert(id.clone());
        let ended = crate::life::is_ended(l);
        if l.bot.spec.life().kind != crate::spec::LifeKind::Persistent && !ended {
            open.lives.insert(id.clone());
        }
        let keys = l
            .bot
            .state
            .events
            .iter()
            .map(|e| &e.key)
            .chain(l.tasks.tasks.keys());
        let waits = l.holds.holds.iter().filter(|h| h.matters());
        open.tasks.extend(keys.map(|k| (id.clone(), k.clone())));
        for h in waits {
            open.tasks.extend(h.task.clone().map(|t| (id.clone(), t)));
            open.runs.insert(h.run.clone());
        }
        open.runs.extend(l.runs.keys().cloned());
        open.runs
            .extend(l.sessions.open.iter().map(|o| o.who.run.clone()));
        open.runs
            .extend(l.sessions.cut.iter().map(|c| c.run.clone()));
    }
    open
}

/// Called every second, without the engine's lock.
pub(crate) fn tick(engine: &Arc<Engine>, now: u64) {
    let keeper = &engine.keeper;
    let settled = {
        let mut t = lock(&keeper.state);
        let began = *t.began_ms.get_or_insert(now);
        if now < t.looked_ms + LOOK_EVERY_MS {
            return;
        }
        t.looked_ms = now;
        now >= began + SETTLED_MS && now >= t.not_before_ms
    };
    // Whoever is at it is slow: its turn comes again in a minute.
    let Some(alone) = keeper.alone() else { return };
    let wrong = |e: String| {
        let mut t = lock(&keeper.state);
        if t.error.as_ref() != Some(&e) {
            eprintln!("copies of the bots: {e}");
        }
        t.error = Some(e);
        t.not_before_ms = now + AGAIN_AFTER_MS;
    };
    // A node that never had a bot has nothing to keep.
    if engine.lock().is_empty() && engine.broken().is_empty() && engine.ledger.bytes() == 0 {
        return;
    }
    let settings = match Settings::load(engine.host.settings().as_deref()) {
        Ok(s) => s,
        Err(e) => return wrong(e),
    };
    let places = match Places::new(&engine.root, &settings) {
        Ok(p) => p,
        Err(e) => {
            // The registry is there all the same.
            if let Ok(p) = Places::new(&engine.root, &Settings::default()) {
                write_registry(engine, &p);
            }
            return wrong(e);
        }
    };
    write_registry(engine, &places);
    if !settled {
        return;
    }
    let day = crate::schedule::day_of(now);
    let due = {
        let mut t = lock(&keeper.state);
        if t.day.is_none() {
            let (all, _) = copies_in(&places.copies);
            let last = all
                .iter()
                .find(|(_, m)| m.why == DAILY && m.node == places.node);
            t.day = Some(last.map_or(String::new(), |(_, m)| crate::schedule::day_of(m.at_ms)));
        }
        t.day.as_deref() != Some(day.as_str())
    };
    let max = settings.ledger_mb * 1024 * 1024;
    let long = engine.ledger.bytes() > max;
    if !due && !long {
        return;
    }
    // The place goes over to the thread.
    std::mem::forget(alone);
    let engine = engine.clone();
    std::thread::spawn(move || {
        let _alone = Alone(&engine.keeper.busy);
        let work = || -> Result<(), String> {
            // The copy first: it still has what is taken then.
            if due {
                let m = make(&engine, &places, DAILY)?;
                lock(&engine.keeper.state).day = Some(day);
                let v = verify(&places, &places.copies.join(&m.name), &m, Some(&engine))?;
                let bad = v["problems"]
                    .as_array()
                    .and_then(|p| p.first())
                    .map(ToString::to_string);
                lock(&engine.keeper.state).verified = v;
                if let Some(p) = bad {
                    return Err(format!("the copy {} cannot be read back: {p}", m.name));
                }
            }
            if long {
                engine
                    .ledger
                    .shrink(max, &open_work(&engine), engine.going_down())?;
            }
            Ok(())
        };
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err("the node hit an error of its own (see its log)".into()));
        let mut t = lock(&engine.keeper.state);
        t.error = done.err();
        if t.error.is_some() {
            t.not_before_ms = now + AGAIN_AFTER_MS;
        }
    });
}

/// Written when it changed, on this disk and beside the copies.
fn write_registry(engine: &Engine, places: &Places) {
    let changes = engine.changes();
    let t = lock(&engine.keeper.state);
    if t.changes == changes && !t.registry.is_empty() {
        return;
    }
    drop(t);
    let Ok(text) = registry(engine, places) else {
        return;
    };
    let mut t = lock(&engine.keeper.state);
    let mut done = true;
    if t.registry != text {
        for dir in BTreeSet::from([places.local(), places.copies.clone()]) {
            let path = dir.join(REGISTRY);
            let wrote = write_whole(&path, &text)
                .and_then(|()| ledger::private(&path, 0o600).map_err(at(&path)));
            if let Err(e) = wrote {
                t.error = Some(e);
                done = false;
            }
        }
    }
    if done {
        (t.registry, t.changes) = (text, changes);
    }
}

/// A copy before a step that may go wrong (`migrate`, an update). Its name.
/// Never with the engine's lock held; it takes as long as it takes.
pub(crate) fn take(engine: &Engine, why: &str) -> Result<Manifest, Refusal> {
    let _alone = engine.keeper.turn(Duration::from_secs(300))?;
    let places = here(engine)?;
    make(engine, &places, why).map_err(internal)
}

// ---- what a client asks ----

fn here(engine: &Engine) -> Result<Places, Refusal> {
    let settings = Settings::load(engine.host.settings().as_deref()).map_err(internal)?;
    Places::new(&engine.root, &settings).map_err(internal)
}

/// The copy called `name` in `from` or among the node's own; without a name the newest.
pub fn find(
    places: &Places,
    from: Option<&str>,
    name: Option<&str>,
) -> Result<(PathBuf, Manifest), Refusal> {
    let dir = match from {
        Some(f) if !Path::new(f).is_absolute() => return Err(invalid("from must be a whole path")),
        Some(f) => PathBuf::from(f),
        None => places.copies.clone(),
    };
    let (all, bad) = copies_in(&dir);
    let found = all.into_iter().find(|(_, m)| {
        name.is_none_or(|n| n == m.name) && (from.is_some() || m.node == places.node)
    });
    found.ok_or_else(|| {
        let what = name.map_or("no copy".into(), |n| format!("no copy {n}"));
        let bad = if bad.is_empty() {
            String::new()
        } else {
            format!(" ({})", bad.join("; "))
        };
        (
            "not_found",
            format!("there is {what} in {}{bad}", dir.display()),
        )
    })
}

pub fn list(places: &Places, from: Option<&str>) -> Value {
    let dir = from.map_or(places.copies.clone(), PathBuf::from);
    let (all, bad) = copies_in(&dir);
    let copies: Vec<Value> = all.iter().map(|(_, m)| told_of(m)).collect();
    json!({ "dir": dir, "copies": copies, "unreadable": bad, "registry": places.local().join(REGISTRY) })
}

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    let word = |n: &str| {
        params
            .get(n)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    Some(match method {
        "backup.list" => (|| {
            // Where the copies should be is away: what is here, and why.
            let (places, away) = match here(engine) {
                Ok(p) => (p, None),
                Err((_, why)) => {
                    let local = Places::new(&engine.root, &Settings::default());
                    (local.map_err(internal)?, Some(why))
                }
            };
            let mut v = list(&places, word("from"));
            let t = lock(&engine.keeper.state);
            v["error"] = json!(away.as_ref().or(t.error.as_ref()));
            v["verified"] = t.verified.clone();
            v["ledger_bytes"] = engine.ledger.bytes().into();
            Ok(v)
        })(),
        "backup.now" => take(engine, "hand").map(|m| told_of(&m)),
        "ledger.verify" => (|| {
            let _alone = engine.keeper.turn(Duration::from_secs(300))?;
            let places = here(engine)?;
            let found = match find(&places, word("from"), word("name")) {
                // None yet: then there is one now.
                Err(("not_found", _)) if word("name").is_none() && word("from").is_none() => {
                    let m = make(engine, &places, "hand").map_err(internal)?;
                    (places.copies.join(&m.name), m)
                }
                r => r?,
            };
            let own = found.1.node == places.node;
            let v = verify(&places, &found.0, &found.1, own.then_some(engine)).map_err(internal)?;
            lock(&engine.keeper.state).verified = v.clone();
            Ok(v)
        })(),
        "backup.restore" => (|| {
            let name = text(params, "name")?;
            if engine.author(params)?.is_some() {
                return Err(("not_allowed", "a bot's run brings nothing back".into()));
            }
            let _alone = engine.keeper.turn(Duration::from_secs(300))?;
            let places = here(engine)?;
            let (dir, manifest) = find(&places, word("from"), Some(name))?;
            let wish = Wish {
                dir: &dir,
                manifest: &manifest,
                bot: word("id"),
                confirm: params.get("confirm").and_then(Value::as_bool) == Some(true),
            };
            restore(
                &places,
                &engine.ledger,
                Some(engine),
                &engine.owner,
                &wish,
                engine.host.now_ms(),
            )
        })(),
        _ => return None,
    })
}

/// Lists, looks and brings back while no server runs: the command holds the
/// lock of the folder, without which none starts.
pub fn offline(
    root: &Path,
    settings: Option<&Path>,
    owner: &str,
    method: &str,
    params: &Value,
    now: u64,
) -> Result<Answer, String> {
    std::fs::create_dir_all(root).map_err(at(root))?;
    ledger::private(root, 0o700).map_err(at(root))?;
    let path = root.join("lock");
    let held = File::create(&path).map_err(at(&path))?;
    held.try_lock().map_err(|_| {
        "a deck-server runs the bots of this folder but does not answer: end it first".to_string()
    })?;
    let root = crate::run::canonical(root).map_err(at(root))?;
    let places = Places::new(&root, &Settings::load(settings)?)?;
    let word = |n: &str| {
        params
            .get(n)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    Ok(match method {
        "backup.list" => Ok(list(&places, word("from"))),
        "ledger.verify" => find(&places, word("from"), word("name"))
            .and_then(|(dir, m)| verify(&places, &dir, &m, None).map_err(internal)),
        "backup.restore" => text(params, "name").and_then(|name| {
            let (dir, manifest) = find(&places, word("from"), Some(name))?;
            let ledger = Ledger::open(ledger::beside(&root, "ledger"));
            let wish = Wish {
                dir: &dir,
                manifest: &manifest,
                bot: word("id"),
                confirm: params.get("confirm").and_then(Value::as_bool) == Some(true),
            };
            restore(&places, &ledger, None, owner, &wish, now)
        }),
        _ => Err(("not_running", "this needs a running deck-server".into())),
    })
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
