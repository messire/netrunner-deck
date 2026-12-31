//! The files, `<config>/usage/`:
//!
//! * `store.json`: the store's id;
//! * `calls/YYYY-MM-DD.jsonl`: what the transcripts gave, by the UTC day of
//!   the request; written by whoever holds `reader.lock`;
//! * `runs/<server>-YYYY-MM.jsonl`: what one server knows ([`crate::facts`]);
//! * `bots/<server>-YYYY-MM.jsonl`: what it knows of its bots' runs
//!   ([`crate::bots`]); apart, because an older server would take the lines
//!   for broken ones;
//! * `proofs/<server>-YYYY-MM.jsonl`: what was found of the results their
//!   sessions spoke of ([`crate::bots::Proof`]); apart for the same reason;
//! * `files.json`: how far each transcript is read; `status.json`: how far
//!   all of it is.
//!
//! Lines are only ever added. Two servers of one user share the store.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::bots::{Note, Proof};
use crate::facts::{Facts, Line};
use crate::record::Record;
use crate::{day_of, DAY_MS};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub days: u64,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            days: 400,
            bytes: 256 * 1024 * 1024,
        }
    }
}

/// How far the reader is; for whoever answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub importing: bool,
    pub behind: u64,
    pub undecided: u64,
}

/// Nobody has read anything yet: what there is is not all.
impl Default for Status {
    fn default() -> Self {
        Status {
            importing: true,
            behind: 0,
            undecided: 0,
        }
    }
}

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    id: String,
    server: String,
    /// How far each server's file is read.
    read: Mutex<BTreeMap<PathBuf, u64>>,
}

/// There as a whole or not at all, also after a power cut.
pub fn write_durably(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut file = File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Adds whole lines. One that a crash cut before is ended first.
fn append(path: &Path, lines: &[String]) -> io::Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let mut text = String::new();
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            text.push('\n');
        }
    }
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    file.write_all(text.as_bytes())?;
    file.sync_data()
}

/// The whole lines from `from` on, and where the next one begins.
fn lines_from<T: DeserializeOwned>(path: &Path, from: u64) -> io::Result<(Vec<T>, u64, u64)> {
    let mut file = File::open(path)?;
    let from = if file.metadata()?.len() < from {
        0
    } else {
        from
    };
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let mut bad = 0;
    let mut all = Vec::new();
    for line in bytes[..whole].split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(v) => all.push(v),
            Err(_) => bad += 1,
        }
    }
    Ok((all, from + whole as u64, bad))
}

impl Store {
    /// `server`: the name of this server among those that share the store.
    pub fn open(dir: &Path, server: &str) -> io::Result<Store> {
        std::fs::create_dir_all(dir.join("calls"))?;
        std::fs::create_dir_all(dir.join("runs"))?;
        std::fs::create_dir_all(dir.join("bots"))?;
        std::fs::create_dir_all(dir.join("proofs"))?;
        let file = dir.join("store.json");
        let id = || {
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
            Some(v["id"].as_str()?.to_string())
        };
        if id().is_none() {
            let seed = format!(
                "{:?}{}{server}",
                std::time::SystemTime::now(),
                std::process::id()
            );
            let new = crate::hash(seed.as_bytes(), 8);
            // Of two that start at once the first one names it.
            let text = format!("{{\"v\":1,\"id\":\"{new}\"}}");
            let made = OpenOptions::new().write(true).create_new(true).open(&file);
            match made {
                Ok(mut f) => {
                    f.write_all(text.as_bytes())?;
                    f.sync_all()?;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    if id().is_none() {
                        write_durably(&file, &text)?;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(Store {
            id: id().ok_or_else(|| io::Error::other("the usage store has no id"))?,
            dir: dir.to_path_buf(),
            server: server.to_string(),
            read: Mutex::default(),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Held by the one server that reads the transcripts; `None`: another does.
    pub fn lock(&self) -> io::Result<Option<File>> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("reader.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }

    /// Notes what this server knows, for good.
    pub fn note(&self, lines: &[Line], now: u64) -> io::Result<()> {
        self.write("runs", lines, now)
    }

    /// The same of its bots' runs.
    pub fn note_bots(&self, notes: &[Note], now: u64) -> io::Result<()> {
        self.write("bots", notes, now)
    }

    pub fn note_proofs(&self, proofs: &[Proof], now: u64) -> io::Result<()> {
        self.write("proofs", proofs, now)
    }

    fn write<T: Serialize>(&self, part: &str, lines: &[T], now: u64) -> io::Result<()> {
        let name = format!("{}-{}.jsonl", self.server, &day_of(now)[..7]);
        let text: Vec<String> = lines.iter().map(json).collect();
        append(&self.dir.join(part).join(name), &text)
    }

    /// Reads what the servers have noted since the last time.
    pub fn refresh(&self, facts: &mut Facts) -> io::Result<()> {
        let mut read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        facts.bad += self.news("runs", &mut read, |l: Line| facts.take(l))?;
        facts.bad += self.news("bots", &mut read, |n: Note| facts.bots.take(n))?;
        facts.bad += self.news("proofs", &mut read, |p: Proof| facts.bots.proved(p))?;
        Ok(())
    }

    /// The new lines of `part`; returned: how many could not be read.
    fn news<T: DeserializeOwned>(
        &self,
        part: &str,
        read: &mut BTreeMap<PathBuf, u64>,
        mut take: impl FnMut(T),
    ) -> io::Result<u64> {
        let mut broken = 0;
        for path in files_in(&self.dir.join(part))? {
            let from = read.get(&path).copied().unwrap_or(0);
            if std::fs::metadata(&path)?.len() == from {
                continue;
            }
            let (lines, to, bad) = lines_from::<T>(&path, from)?;
            broken += bad;
            lines.into_iter().for_each(&mut take);
            read.insert(path, to);
        }
        Ok(broken)
    }

    /// Adds what the transcripts gave. Nothing older than what is kept.
    pub fn add(&self, records: &[Record], now: u64, limits: Limits) -> io::Result<()> {
        let oldest = day_of(now.saturating_sub(limits.days * DAY_MS));
        let mut days: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for r in records {
            let day = day_of(r.at);
            if day >= oldest {
                days.entry(day).or_default().push(json(r));
            }
        }
        for (day, lines) in days {
            append(&self.day_file(&day), &lines)?;
        }
        Ok(())
    }

    fn day_file(&self, day: &str) -> PathBuf {
        self.dir.join("calls").join(format!("{day}.jsonl"))
    }

    /// How long a day's file is: it changes with every line.
    pub fn day_len(&self, day: &str) -> u64 {
        std::fs::metadata(self.day_file(day)).map_or(0, |m| m.len())
    }

    pub fn day(&self, day: &str) -> (Vec<Record>, u64) {
        match lines_from(&self.day_file(day), 0) {
            Ok((records, _, bad)) => (records, bad),
            Err(_) => (Vec::new(), 0),
        }
    }

    /// The days there are, the oldest first.
    pub fn days(&self) -> Vec<String> {
        let files = files_in(&self.dir.join("calls")).unwrap_or_default();
        let name = |p: PathBuf| Some(p.file_stem()?.to_str()?.to_string());
        files.into_iter().filter_map(name).collect()
    }

    pub fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let text = std::fs::read_to_string(self.dir.join(name)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> io::Result<()> {
        write_durably(&self.dir.join(name), &json(value))
    }

    /// Drops what is older than `limits` say, days and what the servers noted
    /// alike, and the oldest days while all of it is too large.
    pub fn clean(&self, now: u64, limits: Limits) -> io::Result<()> {
        let oldest = day_of(now.saturating_sub(limits.days * DAY_MS));
        let mut kept = Vec::new();
        let mut noted = files_in(&self.dir.join("runs"))?;
        noted.extend(files_in(&self.dir.join("bots"))?);
        noted.extend(files_in(&self.dir.join("proofs"))?);
        for path in noted {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            // The month at its end.
            let month = stem.get(stem.len().saturating_sub(7)..).unwrap_or("");
            if month < &oldest[..7] {
                std::fs::remove_file(&path)?;
            } else {
                kept.push((format!("{month}-99"), path));
            }
        }
        for path in files_in(&self.dir.join("calls"))? {
            let day = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if day < oldest.as_str() {
                std::fs::remove_file(&path)?;
            } else {
                kept.push((day.to_string(), path));
            }
        }
        kept.sort();
        let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
        let mut all: u64 = kept.iter().map(|(_, p)| size(p)).sum();
        // The month that is written now stays.
        let this = format!("{}-99", &day_of(now)[..7]);
        for (day, path) in kept {
            if all <= limits.bytes || day == this {
                break;
            }
            all -= size(&path);
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }
}

fn json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

fn files_in(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .collect();
    all.sort();
    Ok(all)
}
