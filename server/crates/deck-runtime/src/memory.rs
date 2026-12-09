//! Deck's long-term memory (OR-06): short records the user keeps for an
//! account, a project or a task, apart from the agent's own context.
//!
//! - Only the user writes rules and facts. An agent may add notes, which
//!   stay unverified (never a rule or a fact) until the user confirms one.
//! - Every record has its scope, its origin, a version and times; the user
//!   revises, confirms and deletes by version.
//! - A search returns the few records that match its words, from the
//!   account's own records, its project and its task only: nothing of
//!   another account, project or task, and never the whole memory.
//! - Text with a credential in it is refused; nothing is generated or
//!   embedded (plain word matching).
//! - The text lives in one file per record, apart from the journal, so a
//!   delete erases it: the journal keeps only its digest and length.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::artifact::find_secret;
use crate::store::{Entry, Store, StoreError};

pub const MAX_TEXT_BYTES: usize = 2000;
pub const MAX_TAGS: usize = 8;
pub const MAX_TAG_BYTES: usize = 40;
/// Live records of one account at most.
pub const MAX_RECORDS: usize = 2000;
/// Live notes one task's agent may keep at most (the rest of the
/// account's room stays the user's).
pub const MAX_NOTES_PER_TASK: usize = 50;
pub const MAX_RESULTS: usize = 20;
pub const DEFAULT_RESULTS: usize = 5;
/// A search answers with this much text at most.
pub const MAX_RESULT_BYTES: usize = 8000;
pub const MAX_QUERY_BYTES: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum Scope {
    /// Every project of the account.
    User,
    /// One workspace folder.
    Project {
        path: String,
    },
    Task {
        task: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rule,
    Fact,
    /// Unverified: what an agent wrote, or what the user keeps as a note.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Origin {
    User,
    Agent { task: String },
}

/// One record as the journal keeps it (no text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub id: String,
    pub identity: String,
    pub scope: Scope,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub origin: Origin,
    pub version: u64,
    pub sha256: String,
    pub bytes: usize,
    pub created_ms: u64,
    pub updated_ms: u64,
    #[serde(default)]
    pub expires_ms: Option<u64>,
    /// Whether the user confirmed an agent's note.
    #[serde(default)]
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MemoryEntry {
    Added {
        head: Head,
    },
    Revised {
        id: String,
        version: u64,
        sha256: String,
        bytes: usize,
        tags: Vec<String>,
        expires_ms: Option<u64>,
    },
    /// The user turned a note into a rule or a fact (or kept it a note but
    /// vouched for it).
    Confirmed {
        id: String,
        version: u64,
        as_kind: Kind,
    },
    Deleted {
        id: String,
        version: u64,
    },
}

impl Entry for MemoryEntry {}

/// A record with its text, as reads return it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    #[serde(flatten)]
    pub head: Head,
    pub text: String,
    /// A rule or fact of the user's, or a note the user confirmed.
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    Invalid(String),
    Secret(String),
    Full(usize),
    NotFound(String),
    Conflict {
        version: u64,
    },
    /// Not the user's to change, or not this task's to see.
    Denied(String),
    Store(String),
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MemoryError::Invalid(e) => write!(f, "{e}"),
            MemoryError::Secret(what) => {
                write!(
                    f,
                    "the text looks like it holds {what}: Deck keeps no credentials in memory"
                )
            }
            MemoryError::Full(n) => write!(
                f,
                "the account keeps {n} records already: delete some first"
            ),
            MemoryError::NotFound(id) => write!(f, "no record {id}"),
            MemoryError::Conflict { version } => {
                write!(f, "the record changed (now version {version})")
            }
            MemoryError::Denied(e) => write!(f, "{e}"),
            MemoryError::Store(e) => write!(f, "memory store: {e}"),
        }
    }
}

impl From<StoreError> for MemoryError {
    fn from(e: StoreError) -> Self {
        MemoryError::Store(e.to_string())
    }
}

/// Who asks: the user (for an account), or an agent's task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asker {
    pub identity: String,
    /// The task's (or the user's chosen) workspace folder.
    pub project: Option<String>,
    /// Set for an agent: the task it runs.
    pub task: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    #[serde(flatten)]
    pub record: Record,
    pub score: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Matching records not returned (over the limit or the byte budget).
    pub more: usize,
}

pub struct Memory {
    store: Store<MemoryEntry>,
    heads: BTreeMap<String, Head>,
    /// Records whose text file is missing or does not match its digest.
    damaged: BTreeSet<String>,
    texts: PathBuf,
    halted: Option<String>,
    next: u64,
}

fn sha(text: &str) -> String {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    format!("{:x}", h.finalize())
}

fn fold(heads: &mut BTreeMap<String, Head>, e: &MemoryEntry, at: u64) {
    match e {
        MemoryEntry::Added { head } => {
            heads.insert(head.id.clone(), head.clone());
        }
        MemoryEntry::Revised {
            id,
            version,
            sha256,
            bytes,
            tags,
            expires_ms,
        } => {
            if let Some(h) = heads.get_mut(id) {
                h.version = *version;
                h.sha256 = sha256.clone();
                h.bytes = *bytes;
                h.tags = tags.clone();
                h.expires_ms = *expires_ms;
                h.updated_ms = at;
            }
        }
        MemoryEntry::Confirmed {
            id,
            version,
            as_kind,
        } => {
            if let Some(h) = heads.get_mut(id) {
                h.version = *version;
                h.kind = *as_kind;
                h.confirmed = true;
                h.updated_ms = at;
            }
        }
        MemoryEntry::Deleted { id, .. } => {
            heads.remove(id);
        }
    }
}

fn clean_tags(tags: &[String]) -> Result<Vec<String>, MemoryError> {
    if tags.len() > MAX_TAGS {
        return Err(MemoryError::Invalid(format!("at most {MAX_TAGS} tags")));
    }
    let mut out = Vec::new();
    for t in tags {
        let t = t.trim().to_lowercase();
        if t.is_empty() || t.len() > MAX_TAG_BYTES || t.chars().any(char::is_whitespace) {
            return Err(MemoryError::Invalid(format!(
                "a tag is one word of at most {MAX_TAG_BYTES} bytes"
            )));
        }
        if let Some(what) = find_secret(&t) {
            return Err(MemoryError::Secret(what));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    Ok(out)
}

fn clean_text(text: &str) -> Result<String, MemoryError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(MemoryError::Invalid("the text is empty".into()));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(MemoryError::Invalid(format!(
            "the text is longer than {MAX_TEXT_BYTES} bytes"
        )));
    }
    if let Some(what) = find_secret(text) {
        return Err(MemoryError::Secret(what));
    }
    Ok(text.to_string())
}

/// Lower-case words of two or more letters or digits.
fn words(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

impl Memory {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let dir = dir.as_ref();
        let store: Store<MemoryEntry> = Store::open_or_create(dir, "memory")?;
        let texts = dir.join("texts");
        fs::create_dir_all(&texts).map_err(|e| MemoryError::Store(e.to_string()))?;
        let mut heads = BTreeMap::new();
        for r in store.records() {
            fold(&mut heads, &r.entry, r.at_ms);
        }
        // A text whose record was deleted (the erase did not finish), or
        // never journaled (the add did not finish), goes now.
        if let Ok(rd) = fs::read_dir(&texts) {
            for f in rd.flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                let id = name.strip_suffix(".txt").unwrap_or(&name);
                if !heads.contains_key(id) {
                    let _ = fs::remove_file(f.path());
                }
            }
        }
        let mut m = Memory {
            next: store.last_seq() + 1,
            store,
            heads,
            damaged: BTreeSet::new(),
            texts,
            halted: None,
        };
        let ids: Vec<String> = m.heads.keys().cloned().collect();
        for id in ids {
            if m.read_text(&id).is_none() {
                m.damaged.insert(id);
            }
        }
        Ok(m)
    }

    pub fn halted(&self) -> Option<&str> {
        self.halted.as_deref()
    }

    /// Records whose text is lost or changed outside Deck: never returned.
    pub fn damaged(&self) -> Vec<String> {
        self.damaged.iter().cloned().collect()
    }

    fn path(&self, id: &str) -> PathBuf {
        self.texts.join(format!("{id}.txt"))
    }

    fn read_text(&self, id: &str) -> Option<String> {
        let h = self.heads.get(id)?;
        let text = fs::read_to_string(self.path(id)).ok()?;
        (sha(&text) == h.sha256).then_some(text)
    }

    fn write_text(&self, id: &str, text: &str) -> Result<(), MemoryError> {
        let tmp = self.texts.join(format!("{id}.tmp"));
        fs::write(&tmp, text).map_err(|e| MemoryError::Store(e.to_string()))?;
        fs::rename(&tmp, self.path(id)).map_err(|e| MemoryError::Store(e.to_string()))
    }

    fn write(&mut self, entry: MemoryEntry) -> Result<(), MemoryError> {
        if let Some(h) = &self.halted {
            return Err(MemoryError::Store(format!("halted: {h}")));
        }
        match self.store.append(entry) {
            Ok(r) => {
                let (entry, at) = (r.entry.clone(), r.at_ms);
                fold(&mut self.heads, &entry, at);
                Ok(())
            }
            Err(e) => {
                self.halted = Some(e.to_string());
                Err(e.into())
            }
        }
    }

    pub fn inject(&mut self, fault: crate::store::Fault) {
        self.store.inject(fault);
    }

    fn new_id(&mut self) -> String {
        self.next += 1;
        format!(
            "mem-{}-{}-{}",
            crate::store::now_ms(),
            std::process::id(),
            self.next
        )
    }

    fn record(&self, h: &Head) -> Option<Record> {
        if self.damaged.contains(&h.id) {
            return None;
        }
        let text = self.read_text(&h.id)?;
        Some(Record {
            verified: (matches!(h.origin, Origin::User) && h.kind != Kind::Note) || h.confirmed,
            head: h.clone(),
            text,
        })
    }

    pub fn get(&self, id: &str) -> Option<Record> {
        self.heads.get(id).and_then(|h| self.record(h))
    }

    /// Whether `asker` may see a record in `scope` of `identity`.
    fn visible(asker: &Asker, identity: &str, scope: &Scope) -> bool {
        if asker.identity != identity {
            return false;
        }
        match scope {
            Scope::User => true,
            Scope::Project { path } => asker.project.as_deref() == Some(path.as_str()),
            Scope::Task { task } => match &asker.task {
                Some(t) => t == task,
                // The user sees every task's records of the account.
                None => true,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        identity: &str,
        scope: Scope,
        kind: Kind,
        origin: Origin,
        text: &str,
        tags: &[String],
        expires_ms: Option<u64>,
    ) -> Result<Record, MemoryError> {
        if identity.is_empty() {
            return Err(MemoryError::Invalid("no account".into()));
        }
        let text = clean_text(text)?;
        let tags = clean_tags(tags)?;
        let live = self
            .heads
            .values()
            .filter(|h| h.identity == identity)
            .count();
        if live >= MAX_RECORDS {
            return Err(MemoryError::Full(live));
        }
        let now = crate::store::now_ms();
        if expires_ms.is_some_and(|e| e <= now) {
            return Err(MemoryError::Invalid(
                "it would expire before it is kept".into(),
            ));
        }
        let id = self.new_id();
        // The text first: a journaled record always has its text; a text
        // without a record is removed on the next open.
        self.write_text(&id, &text)?;
        let head = Head {
            id: id.clone(),
            identity: identity.to_string(),
            scope,
            kind,
            tags,
            origin,
            version: 1,
            sha256: sha(&text),
            bytes: text.len(),
            created_ms: now,
            updated_ms: now,
            expires_ms,
            confirmed: false,
        };
        if let Err(e) = self.write(MemoryEntry::Added { head }) {
            let _ = fs::remove_file(self.path(&id));
            return Err(e);
        }
        Ok(self.get(&id).expect("just written"))
    }

    /// The user keeps a rule, a fact or a note.
    pub fn add_user(
        &mut self,
        identity: &str,
        scope: Scope,
        kind: Kind,
        text: &str,
        tags: &[String],
        expires_ms: Option<u64>,
    ) -> Result<Record, MemoryError> {
        self.add(identity, scope, kind, Origin::User, text, tags, expires_ms)
    }

    /// An agent's note for its task or its project: always unverified.
    pub fn add_note(
        &mut self,
        asker: &Asker,
        for_project: bool,
        text: &str,
        tags: &[String],
    ) -> Result<Record, MemoryError> {
        let Some(task) = asker.task.clone() else {
            return Err(MemoryError::Denied(
                "only a task's agent adds notes this way".into(),
            ));
        };
        let mine = self
            .heads
            .values()
            .filter(|h| h.origin == Origin::Agent { task: task.clone() })
            .count();
        if mine >= MAX_NOTES_PER_TASK {
            return Err(MemoryError::Denied(format!(
                "this task keeps {mine} notes already, its limit"
            )));
        }
        let scope = if for_project {
            let Some(path) = asker.project.clone() else {
                return Err(MemoryError::Denied("the task has no project folder".into()));
            };
            Scope::Project { path }
        } else {
            Scope::Task { task: task.clone() }
        };
        self.add(
            &asker.identity,
            scope,
            Kind::Note,
            Origin::Agent { task },
            text,
            tags,
            None,
        )
    }

    fn owned(&self, identity: &str, id: &str, version: u64) -> Result<Head, MemoryError> {
        let h = self
            .heads
            .get(id)
            .filter(|h| h.identity == identity)
            .ok_or_else(|| MemoryError::NotFound(id.to_string()))?;
        if h.version != version {
            return Err(MemoryError::Conflict { version: h.version });
        }
        Ok(h.clone())
    }

    /// The user corrects a record's text, tags or expiry.
    pub fn revise(
        &mut self,
        identity: &str,
        id: &str,
        version: u64,
        text: &str,
        tags: &[String],
        expires_ms: Option<u64>,
    ) -> Result<Record, MemoryError> {
        let h = self.owned(identity, id, version)?;
        let text = clean_text(text)?;
        let tags = clean_tags(tags)?;
        let old = self.read_text(id);
        self.write_text(id, &text)?;
        let r = self.write(MemoryEntry::Revised {
            id: id.to_string(),
            version: h.version + 1,
            sha256: sha(&text),
            bytes: text.len(),
            tags,
            expires_ms,
        });
        if let Err(e) = r {
            // The journal still names the old text: put it back.
            if let Some(old) = old {
                let _ = self.write_text(id, &old);
            }
            return Err(e);
        }
        self.damaged.remove(id);
        Ok(self.get(id).expect("just written"))
    }

    /// The user vouches for a record, as a rule, a fact or a note.
    pub fn confirm(
        &mut self,
        identity: &str,
        id: &str,
        version: u64,
        as_kind: Kind,
    ) -> Result<Record, MemoryError> {
        let h = self.owned(identity, id, version)?;
        self.write(MemoryEntry::Confirmed {
            id: id.to_string(),
            version: h.version + 1,
            as_kind,
        })?;
        self.get(id)
            .ok_or_else(|| MemoryError::NotFound(id.to_string()))
    }

    /// The user deletes a record: its text file is erased.
    pub fn delete(&mut self, identity: &str, id: &str, version: u64) -> Result<(), MemoryError> {
        let h = self.owned(identity, id, version)?;
        self.write(MemoryEntry::Deleted {
            id: id.to_string(),
            version: h.version + 1,
        })?;
        self.damaged.remove(id);
        // If this fails, the next open removes it.
        let _ = fs::remove_file(self.path(id));
        Ok(())
    }

    /// The asker's records, newest first (expired ones included, marked by
    /// their `expires_ms`).
    pub fn list(&self, asker: &Asker) -> Vec<Record> {
        let mut v: Vec<Record> = self
            .heads
            .values()
            .filter(|h| Self::visible(asker, &h.identity, &h.scope))
            .filter_map(|h| self.record(h))
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.head.updated_ms));
        v
    }

    /// The records that match `query`'s words, best first: verified before
    /// notes, then the most words matched, then the newest. Expired records
    /// are left out.
    pub fn search(
        &self,
        asker: &Asker,
        query: &str,
        limit: usize,
        now_ms: u64,
    ) -> Result<Found, MemoryError> {
        if query.len() > MAX_QUERY_BYTES {
            return Err(MemoryError::Invalid(format!(
                "the query is longer than {MAX_QUERY_BYTES} bytes"
            )));
        }
        let terms = words(query);
        if terms.is_empty() {
            return Err(MemoryError::Invalid("the query has no words".into()));
        }
        let limit = limit.clamp(1, MAX_RESULTS);
        let mut hits: Vec<Hit> = self
            .heads
            .values()
            .filter(|h| Self::visible(asker, &h.identity, &h.scope))
            .filter(|h| h.expires_ms.is_none_or(|e| e > now_ms))
            .filter_map(|h| self.record(h))
            .filter_map(|r| {
                let mut have = words(&r.text);
                have.extend(r.head.tags.iter().cloned());
                let score = terms.iter().filter(|t| have.contains(*t)).count();
                (score > 0).then_some(Hit { record: r, score })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.record
                .verified
                .cmp(&a.record.verified)
                .then(b.score.cmp(&a.score))
                .then(a.record.head.kind.cmp(&b.record.head.kind))
                .then(b.record.head.updated_ms.cmp(&a.record.head.updated_ms))
        });
        let total = hits.len();
        let mut out = Vec::new();
        let mut bytes = 0;
        for h in hits {
            if out.len() == limit || bytes + h.record.text.len() > MAX_RESULT_BYTES {
                break;
            }
            bytes += h.record.text.len();
            out.push(h);
        }
        Ok(Found {
            more: total - out.len(),
            hits: out,
        })
    }
}
