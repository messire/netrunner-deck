//! Reads the transcripts of this machine a step at a time, the newest first,
//! only those of conversations that are Deck's.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::facts::Facts;
use crate::record::Who;
use crate::scan::{File as What, Scan, State};
use crate::store::{Limits, Status, Store};

const STEP: u64 = 1024 * 1024;
/// So much of a file's beginning tells it from another one.
const HEAD: u64 = 1024;
/// Nobody writes any more: what is open there is all there will be.
const QUIET_MS: u64 = 10 * 60 * 1000;
/// Where Deck's own questions to Claude run (`shadow_prompt`), as Claude Code
/// writes that folder's name.
const OWN: &str = "-netrunner-deck-shadow";
const FILES: &str = "files.json";
const STATUS: &str = "status.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Mark {
    /// How long the file was when it was read.
    len: u64,
    head: (u64, String),
    state: State,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Marks {
    v: u32,
    /// Every old conversation has been read once.
    imported: bool,
    files: BTreeMap<String, Mark>,
}

/// Which old conversations are Deck's, from before it kept this.
#[derive(Debug, Default)]
pub struct History {
    pub known: HashSet<String>,
}

pub struct Reader {
    projects: PathBuf,
    marks: Marks,
    limits: Limits,
}

#[derive(Debug, Clone)]
struct Found {
    path: PathBuf,
    sess: String,
    key: String,
    sub: bool,
    own: bool,
    len: u64,
    mtime: u64,
}

fn ms(t: io::Result<SystemTime>) -> Option<u64> {
    let since = t.ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(since.as_millis() as u64)
}

fn looks_like_session(s: &str) -> bool {
    s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn dirs(path: &Path) -> impl Iterator<Item = PathBuf> {
    let all = std::fs::read_dir(path).into_iter().flatten().flatten();
    all.map(|e| e.path())
}

/// (The folder's name says where the user works: only its hash is kept.)
fn found(path: PathBuf, project: &Path, sess: &str, sub: bool) -> Option<Found> {
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    let rel = path
        .strip_prefix(project)
        .ok()?
        .to_string_lossy()
        .into_owned();
    let place = crate::hash(format!("{}\n{rel}", project.display()).as_bytes(), 8);
    Some(Found {
        key: format!("{sess}/{place}"),
        sess: sess.to_string(),
        len: meta.len(),
        mtime: ms(meta.modified()).unwrap_or(0),
        sub,
        own: project.to_string_lossy().ends_with(OWN),
        path,
    })
}

fn subagents(dir: &Path, project: &Path, sess: &str, all: &mut Vec<Found>) {
    for path in dirs(dir) {
        if path.is_dir() {
            subagents(&path, project, sess, all);
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            all.extend(found(path, project, sess, true));
        }
    }
}

/// What a pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pass {
    pub read: u64,
    pub status: Status,
}

impl Reader {
    /// `projects`: Claude Code's folder of transcripts.
    pub fn open(store: &Store, projects: &Path, limits: Limits) -> Reader {
        Reader {
            projects: projects.to_path_buf(),
            marks: store.load(FILES),
            limits,
        }
    }

    /// The transcripts that are Deck's, and how many others there are.
    fn list(
        &self,
        facts: &Facts,
        history: &History,
        only: Option<&HashSet<String>>,
    ) -> (Vec<Found>, u64) {
        let (mut all, mut others) = (Vec::new(), HashSet::new());
        for project in dirs(&self.projects).filter(|p| p.is_dir()) {
            let own = project.to_string_lossy().ends_with(OWN);
            for path in dirs(&project) {
                let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if path.extension().is_none_or(|e| e != "jsonl") || !looks_like_session(name) {
                    continue;
                }
                if only.is_some_and(|only| !only.contains(name)) {
                    continue;
                }
                let sess = name.to_string();
                if !own && facts.since(&sess).is_none() && !history.known.contains(&sess) {
                    others.insert(sess);
                    continue;
                }
                let side = project.join(&sess).join("subagents");
                all.extend(found(path, &project, &sess, false));
                if side.is_dir() {
                    subagents(&side, &project, &sess, &mut all);
                }
            }
        }
        // The newest conversation first, itself before its subagents.
        let mut newest: HashMap<String, u64> = HashMap::new();
        for f in &all {
            let n = newest.entry(f.sess.clone()).or_default();
            *n = f.mtime.max(*n);
        }
        all.sort_by_key(|f| {
            let age = std::cmp::Reverse(newest[&f.sess]);
            (age, f.sess.clone(), f.sub, f.key.clone())
        });
        (all, others.len() as u64)
    }

    fn is_due(&self, f: &Found, now: u64) -> bool {
        self.marks.files.get(&f.key).is_none_or(|m| {
            m.len != f.len || (m.state.open && now.saturating_sub(f.mtime) >= QUIET_MS)
        })
    }

    /// Reads what is new. `only`: nothing but these conversations. `go`: may
    /// it go on, after a step that took so long? (It waits in there.)
    pub fn pass(
        &mut self,
        store: &Store,
        facts: &Mutex<Facts>,
        history: &History,
        only: Option<&HashSet<String>>,
        now: u64,
        go: &mut dyn FnMut(Duration) -> bool,
    ) -> io::Result<Pass> {
        let lock = || facts.lock().unwrap_or_else(|e| e.into_inner());
        store.refresh(&mut lock())?;
        let (all, others) = self.list(&lock(), history, only);
        let due: Vec<Found> = all.into_iter().filter(|f| self.is_due(f, now)).collect();
        let mut pass = Pass::default();
        let mut left = due.len() as u64;
        let whole = only.is_none();
        let status = |left: u64, imported: bool| Status {
            importing: !imported,
            behind: left,
            undecided: others,
        };
        if whole {
            store.save(STATUS, &status(left, self.marks.imported))?;
        }
        let mut stopped = false;
        for (i, f) in due.iter().enumerate() {
            // (Gone or not readable just now: the next pass sees.)
            match self.read(store, facts, history, f, now, go) {
                Ok(true) => {
                    pass.read += 1;
                    left -= 1;
                }
                Ok(false) => {
                    stopped = true;
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::StorageFull => return Err(e),
                Err(_) => {}
            }
            // One checkpoint for a few: the store is ahead of it, never behind.
            if i % 32 == 31 {
                store.save(FILES, &self.marks)?;
                if whole {
                    store.save(STATUS, &status(left, self.marks.imported))?;
                }
            }
        }
        if whole && !stopped {
            self.marks.imported = true;
        }
        if !due.is_empty() || whole {
            store.save(FILES, &self.marks)?;
        }
        pass.status = status(left, self.marks.imported);
        if whole {
            store.save(STATUS, &pass.status)?;
        }
        Ok(pass)
    }

    /// `false`: it was told to stop.
    fn read(
        &mut self,
        store: &Store,
        facts: &Mutex<Facts>,
        history: &History,
        f: &Found,
        now: u64,
        go: &mut dyn FnMut(Duration) -> bool,
    ) -> io::Result<bool> {
        let mut file = std::fs::File::open(&f.path)?;
        let born = ms(file.metadata()?.created());
        let mut mark = self.marks.files.get(&f.key).cloned().unwrap_or_default();
        let (n, hash) = &mark.head;
        if f.len < mark.state.at.offset || head(&mut file, *n)? != *hash {
            // Another file under the same name.
            mark = Mark::default();
        }
        let (mut parent, mut owner) = (Vec::new(), (None, None));
        if f.sub {
            for at in self.main(&f.sess) {
                parent.extend(at.prompts.iter().cloned());
                owner = (at.at.owner.clone(), at.at.login);
            }
        }
        let quiet = now.saturating_sub(f.mtime) >= QUIET_MS;
        let own = Who {
            cons: Some("component/deck".into()),
            stage: Some(crate::stage::SERVICE.into()),
            src: Some("internal".into()),
            ..Default::default()
        };
        let whole = loop {
            let begun = Instant::now();
            let start = mark.state.at.offset;
            // The facts are held for one step only, and nothing is written then.
            let (records, state, end) = {
                let facts = facts.lock().unwrap_or_else(|e| e.into_inner());
                let known = history.known.contains(&f.sess);
                let what = What {
                    facts: &facts,
                    sess: &f.sess,
                    sub: f.sub,
                    parent: &parent,
                    owner: owner.clone(),
                    born,
                    since: facts.since(&f.sess).filter(|_| !known),
                    who: f.own.then_some(&own),
                };
                let mut scan = Scan::new(what, mark.state.clone());
                file.seek(SeekFrom::Start(start))?;
                let mut lines = BufReader::new((&mut file).take(f.len.saturating_sub(start)));
                let mut line = Vec::new();
                let mut at = start;
                // A call that is still open is read again from its beginning,
                // so a step goes on until something is behind it.
                let ended = loop {
                    if at - start >= STEP && scan.state.at.offset > start {
                        break false;
                    }
                    line.clear();
                    let n = lines.read_until(b'\n', &mut line)? as u64;
                    if n == 0 || line.last() != Some(&b'\n') {
                        break true;
                    }
                    scan.line(&String::from_utf8_lossy(&line), at, at + n);
                    at += n;
                };
                scan.end(ended && quiet);
                (std::mem::take(&mut scan.found), scan.state, ended)
            };
            store.add(&records, now, self.limits)?;
            mark.state = state;
            if end {
                break true;
            }
            if !go(begun.elapsed()) {
                break false;
            }
        };
        let n = mark.state.at.offset.min(HEAD);
        mark.head = (n, head(&mut file, n)?);
        // (Stopped on its way, it is still due and goes on from there.)
        mark.len = if whole { f.len } else { mark.state.at.offset };
        self.marks.files.insert(f.key.clone(), mark);
        Ok(whole && go(Duration::ZERO))
    }

    /// How far the files of the conversation are read, wherever they are.
    fn main(&self, sess: &str) -> impl Iterator<Item = &State> {
        let from = format!("{sess}/");
        self.marks
            .files
            .range(from.clone()..)
            .take_while(move |(k, _)| k.starts_with(&from))
            .map(|(_, m)| &m.state)
            .filter(|s| !s.prompts.is_empty())
    }

    /// How far whoever reads this store is.
    pub fn status(store: &Store) -> Status {
        store.load(STATUS)
    }
}

fn head(file: &mut std::fs::File, n: u64) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(n).read_to_end(&mut bytes)?;
    Ok(crate::hash(&bytes, 8))
}
