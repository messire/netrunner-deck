//! What the bots of this node did and why, longer than any run and any bot:
//! one append-only store in the folder beside theirs. JSON lines in segments,
//! an index in memory, a lock of its own.
//!
//! It is never written while the engine's lock is held (an fsync there would
//! hold up every bot): such code hands its record to `Engine::note`. A record
//! with an `op` is written once, however often the step is repeated.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{invalid, text, Answer, Engine};

/// Every kind there is; an older reader leaves out what it does not know.
pub const KINDS: [&str; 12] = [
    "run",
    "task",
    "fact",
    "hypothesis",
    "attempt",
    "decision",
    "result",
    "next",
    "hold",
    "end",
    "postmortem",
    "migration",
];
/// On disk before the append returns; the rest within a second (`flush`).
const AT_ONCE: [&str; 4] = ["hold", "end", "result", "next"];
/// What a session may write by itself.
const NOTES: [&str; 6] = [
    "fact",
    "hypothesis",
    "attempt",
    "decision",
    "result",
    "next",
];
const SEGMENT_MAX: u64 = 4 * 1024 * 1024;
const TEXT_MAX: usize = 16 * 1024;
const DATA_MAX: usize = 64 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Given by the ledger; grows and is never used twice.
    pub seq: u64,
    /// Names the step it belongs to: a second one with the same does nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    pub at_ms: u64,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The pane of a worker of the bot's that wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// The bot that made this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub data: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub cost: Value,
}

struct Entry {
    seq: u64,
    at_ms: u64,
    kind: String,
    bot: Option<Arc<str>>,
    task: Option<String>,
    segment: u32,
    offset: u64,
    len: usize,
}

#[derive(Default)]
struct Inner {
    /// The last segment, open for writing. `None`: not opened yet, or it failed.
    file: Option<File>,
    segment: u32,
    len: u64,
    seq: u64,
    entries: Vec<Entry>,
    ops: HashSet<String>,
    names: HashSet<Arc<str>>,
    /// The last `next` of each bot: Deck shows it beside its name.
    nexts: BTreeMap<String, String>,
    dirty: bool,
}

pub struct Ledger {
    dir: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
pub struct Query {
    /// All of these words, in any of a record's texts.
    pub words: Vec<String>,
    pub bot: Option<String>,
    pub task: Option<String>,
    pub kind: Option<String>,
    pub from_ms: Option<u64>,
    pub to_ms: Option<u64>,
    /// Only records before this `seq`: the next page.
    pub before: Option<u64>,
    pub limit: usize,
}

/// A folder beside that of the bots: `constructs-ledger`, `constructs-backup`.
pub fn beside(root: &Path, what: &str) -> PathBuf {
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    root.with_file_name(format!("{name}-{what}"))
}

fn path_of(dir: &Path, segment: u32) -> PathBuf {
    dir.join(format!("{segment:06}.jsonl"))
}

fn segments(dir: &Path) -> std::io::Result<Vec<u32>> {
    let mut out: Vec<u32> = std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl")?.parse().ok())
        .collect();
    out.sort_unstable();
    Ok(out)
}

/// For the user alone.
fn private(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

impl Inner {
    fn index(&mut self, r: &Record, segment: u32, offset: u64, len: usize) {
        self.seq = self.seq.max(r.seq);
        if let Some(op) = &r.op {
            self.ops.insert(op.clone());
        }
        if let ("next", Some(bot)) = (r.kind.as_str(), &r.bot) {
            self.nexts.insert(bot.clone(), r.text.clone());
        }
        // The same few names thousands of times.
        let bot = r.bot.as_deref().map(|b| match self.names.get(b) {
            Some(known) => known.clone(),
            None => {
                let name: Arc<str> = b.into();
                self.names.insert(name.clone());
                name
            }
        });
        self.entries.push(Entry {
            seq: r.seq,
            at_ms: r.at_ms,
            kind: r.kind.clone(),
            bot,
            task: r.task.clone(),
            segment,
            offset,
            len,
        });
    }

    fn create(&mut self, dir: &Path, segment: u32) -> std::io::Result<()> {
        let path = path_of(dir, segment);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        private(&path, 0o600)?;
        // The name of a new file is on disk only once its folder is.
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        self.len = file.seek(SeekFrom::End(0))?;
        self.segment = segment;
        self.file = Some(file);
        Ok(())
    }

    fn open(&mut self, dir: &Path) -> std::io::Result<()> {
        *self = Inner::default();
        std::fs::create_dir_all(dir)?;
        private(dir, 0o700)?;
        let all = segments(dir)?;
        for (n, segment) in all.iter().enumerate() {
            let bytes = std::fs::read(path_of(dir, *segment))?;
            let (mut at, mut good) = (0, 0);
            for line in bytes.split_inclusive(|b| *b == b'\n') {
                let whole = line.ends_with(b"\n");
                if let (true, Ok(r)) = (whole, serde_json::from_slice::<Record>(line)) {
                    self.index(&r, *segment, at, line.len());
                    good = at + line.len() as u64;
                }
                at += line.len() as u64;
            }
            // The end of a write that was cut: the next record must not stick to it.
            if n + 1 == all.len() && good < at {
                let f = std::fs::OpenOptions::new()
                    .write(true)
                    .open(path_of(dir, *segment))?;
                f.set_len(good)?;
                f.sync_all()?;
            }
        }
        self.create(dir, all.last().copied().unwrap_or(1))
    }

    fn write(&mut self, dir: &Path, line: &[u8], at_once: bool) -> std::io::Result<()> {
        if self.len > 0 && self.len + line.len() as u64 > SEGMENT_MAX {
            if let Some(f) = &self.file {
                f.sync_data()?;
            }
            self.create(dir, self.segment + 1)?;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("it is not open"))?;
        let done = file
            .write_all(line)
            .and_then(|()| if at_once { file.sync_data() } else { Ok(()) });
        if done.is_err() {
            // Half a line, or one nobody was told is there.
            let back = file
                .set_len(self.len)
                .and_then(|()| file.seek(SeekFrom::Start(self.len)));
            if back.is_err() {
                // Read anew by the next append, which cuts it.
                self.file = None;
            }
        }
        done
    }
}

impl Ledger {
    /// Never fails: bots run without it, and the next append tries again.
    pub fn open(dir: PathBuf) -> Ledger {
        let ledger = Ledger {
            dir,
            inner: Mutex::default(),
        };
        drop(ledger.ready());
        ledger
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn ready(&self) -> Result<MutexGuard<'_, Inner>, String> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.file.is_none() {
            inner
                .open(&self.dir)
                .map_err(|e| format!("the ledger in {}: {e}", self.dir.display()))?;
        }
        Ok(inner)
    }

    /// Writes one record, without the values in `secrets` and without what
    /// looks like a token. Its `seq`; `None`: that step stands there already.
    pub fn append(
        &self,
        mut r: Record,
        secrets: &[(String, String)],
    ) -> Result<Option<u64>, String> {
        clean_record(&mut r, secrets);
        let mut inner = self.ready()?;
        if r.op.as_ref().is_some_and(|op| inner.ops.contains(op)) {
            return Ok(None);
        }
        r.seq = inner.seq + 1;
        let mut line = serde_json::to_vec(&r).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let at_once = AT_ONCE.contains(&r.kind.as_str());
        inner
            .write(&self.dir, &line, at_once)
            .map_err(|e| format!("the ledger in {}: {e}", self.dir.display()))?;
        inner.dirty |= !at_once;
        let (segment, offset) = (inner.segment, inner.len);
        inner.len += line.len() as u64;
        inner.index(&r, segment, offset, line.len());
        crate::store::wrote(&self.dir);
        Ok(Some(r.seq))
    }

    /// What was appended is on disk after this.
    pub fn flush(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.dirty {
            inner.dirty = inner.file.as_ref().is_some_and(|f| f.sync_data().is_err());
        }
    }

    /// Not under the engine's lock either.
    pub fn nexts(&self) -> BTreeMap<String, String> {
        self.ready().map(|i| i.nexts.clone()).unwrap_or_default()
    }

    pub fn has(&self, op: &str) -> bool {
        self.ready().is_ok_and(|i| i.ops.contains(op))
    }

    /// The newest first, and whether there are more.
    pub fn search(&self, q: &Query) -> Result<(Vec<Record>, bool), String> {
        let fits = |e: &&Entry| q.bot.is_none() || q.bot.as_deref() == e.bot.as_deref();
        let places: Vec<(u64, u32, u64, usize)> = self
            .ready()?
            .entries
            .iter()
            .rev()
            .filter(fits)
            .filter(|e| q.task.is_none() || q.task == e.task)
            .filter(|e| q.kind.as_ref().is_none_or(|k| *k == e.kind))
            .filter(|e| q.from_ms.is_none_or(|t| t <= e.at_ms))
            .filter(|e| q.to_ms.is_none_or(|t| e.at_ms <= t))
            .filter(|e| q.before.is_none_or(|b| e.seq < b))
            .map(|e| (e.seq, e.segment, e.offset, e.len))
            .collect();
        // Read without the lock. A segment may be written anew meanwhile, so
        // a line counts only when it is the record that was looked for.
        let mut files: HashMap<u32, Option<File>> = HashMap::new();
        let mut out = Vec::new();
        for (seq, segment, offset, len) in places {
            let file = files
                .entry(segment)
                .or_insert_with(|| File::open(path_of(&self.dir, segment)).ok());
            let mut line = vec![0; len];
            let read = file.as_mut().is_some_and(|f| {
                f.seek(SeekFrom::Start(offset)).is_ok() && f.read_exact(&mut line).is_ok()
            });
            let Some(r) = read
                .then(|| serde_json::from_slice::<Record>(&line).ok())
                .flatten()
                .filter(|r| r.seq == seq)
            else {
                continue;
            };
            if !has_words(&r, &q.words) {
                continue;
            }
            if out.len() == q.limit {
                return Ok((out, true));
            }
            out.push(r);
        }
        Ok((out, false))
    }
}

fn has_words(r: &Record, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let mut all = r.text.to_lowercase();
    for t in [
        &r.bot,
        &r.bot_name,
        &r.task,
        &r.worker,
        &r.thread,
        &r.artifact,
        &r.action,
    ]
    .into_iter()
    .flatten()
    {
        all.push('\n');
        all.push_str(&t.to_lowercase());
    }
    if !r.data.is_null() {
        all.push('\n');
        all.push_str(&r.data.to_string().to_lowercase());
    }
    words.iter().all(|w| all.contains(w.as_str()))
}

/// What a token looks like, whoever's it is.
static TOKENS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r"\bgh[pousr]_[A-Za-z0-9]{16,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bglpat-[A-Za-z0-9_-]{16,}",
        r"\bsk-[A-Za-z0-9_-]{16,}",
        r"\b[sr]k_(live|test)_[A-Za-z0-9]{16,}",
        r"\bxox[a-z]-[A-Za-z0-9-]{10,}",
        r"\bxapp-[A-Za-z0-9-]{10,}",
        r"\b(AKIA|ASIA)[A-Z0-9]{16}\b",
        r"\bAIza[A-Za-z0-9_-]{30,}",
        r"\bnpm_[A-Za-z0-9]{30,}",
        r"\bhf_[A-Za-z0-9]{30,}",
        r"\bSG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("a fixed pattern"))
    .collect()
});
/// Here the word before the token stays.
static AFTER: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/=-]{16,}",
        r"(?i)(\b[a-z][a-z0-9+.-]*://[^\s/:@]*:)[^\s/@]+(?:@)",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("a fixed pattern"))
    .collect()
});

/// `text` without the values of `secrets` (name, value) and without anything
/// that has the shape of a token.
pub fn clean(text: &str, secrets: &[(String, String)]) -> String {
    let mut out = crate::run::redact(text, secrets);
    for re in TOKENS.iter() {
        if let std::borrow::Cow::Owned(cut) = re.replace_all(&out, "[secret]") {
            out = cut;
        }
    }
    let [bearer, url] = &AFTER[..] else {
        return out;
    };
    out = bearer.replace_all(&out, "${1}[secret]").into_owned();
    url.replace_all(&out, "${1}[secret]@").into_owned()
}

pub fn clean_value(v: &mut Value, secrets: &[(String, String)]) {
    match v {
        Value::String(s) => *s = clean(s, secrets),
        Value::Array(all) => all.iter_mut().for_each(|v| clean_value(v, secrets)),
        Value::Object(all) => {
            *all = std::mem::take(all)
                .into_iter()
                .map(|(k, mut v)| {
                    clean_value(&mut v, secrets);
                    (clean(&k, secrets), v)
                })
                .collect();
        }
        _ => {}
    }
}

fn clean_record(r: &mut Record, secrets: &[(String, String)]) {
    // First the whole text, then its length: a token cut in half is no shape any more.
    r.text = clean(&r.text, secrets);
    if r.text.len() > TEXT_MAX {
        let mut end = TEXT_MAX;
        while !r.text.is_char_boundary(end) {
            end -= 1;
        }
        r.text.truncate(end);
        r.text.push('…');
    }
    for t in [
        &mut r.op,
        &mut r.bot_name,
        &mut r.task,
        &mut r.thread,
        &mut r.artifact,
        &mut r.action,
    ]
    .into_iter()
    .flatten()
    {
        *t = clean(t, secrets);
    }
    clean_value(&mut r.data, secrets);
    let size = r.data.to_string().len();
    if size > DATA_MAX {
        r.data = json!({ "too_large": size });
    }
}

// ---- what a client asks ----

pub(crate) fn call(engine: &Arc<Engine>, method: &str, params: &Value) -> Option<Answer> {
    match method {
        "ledger.search" => Some(search(engine, params)),
        "ledger.note" => Some(note(engine, params)),
        _ => None,
    }
}

fn search(engine: &Engine, params: &Value) -> Answer {
    let word = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let number = |name: &str| params.get(name).and_then(Value::as_u64);
    if let Some(kind) = word("kind").filter(|k| !KINDS.contains(&k.as_str())) {
        return Err(invalid(format!(
            "there is no kind {kind}: {}",
            KINDS.join(", ")
        )));
    }
    let q = Query {
        words: word("query")
            .unwrap_or_default()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        bot: word("bot"),
        task: word("task"),
        kind: word("kind"),
        from_ms: number("from_ms"),
        to_ms: number("to_ms"),
        before: number("before"),
        limit: number("limit").unwrap_or(50).clamp(1, 500) as usize,
    };
    let (records, more) = engine.ledger.search(&q).map_err(|e| ("unavailable", e))?;
    Ok(json!({ "records": records, "more": more }))
}

/// One text for the same way in other spaces or capitals.
fn plain(v: &str) -> String {
    v.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn note(engine: &Arc<Engine>, params: &Value) -> Answer {
    let kind = text(params, "kind")?;
    if !NOTES.contains(&kind) {
        return Err(invalid(format!("kind must be one of {}", NOTES.join(", "))));
    }
    let said = text(params, "text")?;
    let who = engine.author(params)?.ok_or((
        "not_a_run",
        "only a bot's own session writes into the ledger: this one belongs to no run".into(),
    ))?;
    let mut data = params.get("data").cloned().unwrap_or(Value::Null);
    if kind == "attempt" {
        let pair = |name| text(params, name).map(|t| plain(&clean(t, &engine.known_secrets())));
        let need = |_| {
            invalid("an attempt needs its way and its conditions: what was tried, and under what")
        };
        let (way, conditions) = (
            pair("way").map_err(need)?,
            pair("conditions").map_err(need)?,
        );
        let q = Query {
            bot: Some(who.bot.clone()),
            kind: Some("attempt".into()),
            limit: usize::MAX,
            ..Default::default()
        };
        let (had, _) = engine.ledger.search(&q).map_err(|e| ("unavailable", e))?;
        let same = had
            .iter()
            .filter(|r| {
                r.task == who.task && r.data["way"] == way && r.data["conditions"] == conditions
            })
            .count();
        if same >= 2 {
            return Err((
                "same_attempt",
                format!("this was tried {same} times under the same conditions, with the same end: take another way, or change what it depends on"),
            ));
        }
        if !data.is_object() {
            data = if data.is_null() {
                json!({})
            } else {
                json!({ "value": data })
            };
        }
        data["way"] = way.into();
        data["conditions"] = conditions.into();
    }
    let word = |name: &str| params.get(name).and_then(Value::as_str).map(str::to_string);
    let mut r = engine.record_of(&who, kind, said);
    r.data = data;
    r.worker = word("worker");
    r.thread = word("thread");
    r.artifact = word("artifact");
    r.action = word("action");
    let shown = kind == "next";
    let seq = engine
        .ledger
        .append(r, &engine.known_secrets())
        .map_err(|e| ("unavailable", e))?;
    if shown {
        engine.touched();
    }
    Ok(json!({ "seq": seq, "bot": who.bot, "task": who.task, "run": who.run }))
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
