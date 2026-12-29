//! What Deck keeps itself of a session that is not Claude's:
//! `<data>/sessions/<session>.jsonl`, in the shape of a transcript, so that
//! pages, replies and `--resume` find it as they find Claude's. Its first row
//! ([`SessionHead`]) says whose it is; Claude's own have none.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::SessionHead;
use crate::message_id;

const KIND: &str = "deck_session";
/// A first row is never longer.
const HEAD_MAX: u64 = 64 * 1024;

pub fn file(dir: &Path, session: &str) -> Option<PathBuf> {
    crate::valid_session_id(session).then(|| dir.join(format!("{session}.jsonl")))
}

/// Whose session it is; `None`: Claude's, or not begun.
pub fn head(dir: &Path, session: &str) -> Option<SessionHead> {
    let mut first = String::new();
    let file = File::open(file(dir, session)?).ok()?;
    let mut lines = BufReader::new(file.take(HEAD_MAX));
    lines.read_line(&mut first).ok()?;
    let head: SessionHead = serde_json::from_str(&first).ok()?;
    (head.kind == KIND).then_some(head)
}

/// The data class a session has by what it read (`deck_work::policy::Class`'s
/// word): it stays with it, whatever host and provider run it.
pub fn class(dir: &Path, session: &str) -> io::Result<Option<String>> {
    let file = file(dir, session).ok_or(io::ErrorKind::InvalidInput)?;
    match fs::read_to_string(file.with_extension("class")) {
        Ok(text) => Ok(Some(text.trim().to_string())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// On disk when it returns: the call that raises it runs only then.
pub fn raise(dir: &Path, session: &str, class: &str) -> io::Result<()> {
    let file = file(dir, session).ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let new = file.with_extension("class-new");
    let mut out = File::create(&new)?;
    out.write_all(class.as_bytes())?;
    out.sync_all()?;
    fs::rename(&new, file.with_extension("class"))
}

/// The rows of one session as they come.
#[derive(Debug, Default)]
pub struct Log {
    dir: PathBuf,
    session: String,
    provider: String,
    account: Option<String>,
    cwd: String,
    /// The last row that was kept, which the next one follows.
    last: Option<String>,
    rows: u64,
    epoch: String,
}

impl Log {
    /// `epoch`: this host's, so that the rows it names itself are its own.
    pub fn new(dir: &Path, epoch: &str) -> Log {
        Log {
            dir: dir.into(),
            epoch: epoch.into(),
            ..Log::default()
        }
    }

    /// The program was started on this conversation.
    pub fn open(&mut self, provider: &str, session: &str, cwd: &Path, account: Option<&str>) {
        if self.session != session {
            self.last = file(&self.dir, session).and_then(|f| last_row(&f));
        }
        self.provider = provider.into();
        self.session = session.into();
        self.cwd = cwd.display().to_string();
        self.account = account.map(str::to_string);
    }

    /// A row as the host sends it on: one of the conversation has a name, and
    /// is on disk before anybody hears of it.
    pub fn row(&mut self, mut row: Value, now_ms: u64) -> io::Result<Value> {
        let kind = row["type"].as_str().unwrap_or_default().to_string();
        if kind == "system" && row["subtype"] == "init" {
            self.begin(&row)?;
            // The provider's own name of it stays in the file.
            row["session_id"] = json!(self.session);
            return Ok(row);
        }
        // (No streamed words: the whole message follows them.)
        if !matches!(kind.as_str(), "user" | "assistant") || !row["message"].is_object() {
            return Ok(row);
        }
        self.rows += 1;
        if row["uuid"].as_str().is_none_or(str::is_empty) {
            let seed = format!("{} {} {}", self.epoch, self.session, self.rows);
            row["uuid"] = json!(message_id(&seed));
        }
        if kind == "assistant" && row["message"]["id"].as_str().is_none() {
            // A reply is known by it.
            row["message"]["id"] = row["uuid"].clone();
        }
        let mut kept = Map::new();
        kept.insert("parentUuid".into(), json!(self.last));
        kept.insert("isSidechain".into(), json!(false));
        for key in ["type", "uuid", "message", "toolUseResult"] {
            if let Some(v) = row.get(key) {
                kept.insert(key.into(), v.clone());
            }
        }
        kept.insert("sessionId".into(), json!(self.session));
        kept.insert("cwd".into(), json!(self.cwd));
        kept.insert("timestamp".into(), json!(stamp(now_ms)));
        self.add(&Value::Object(kept))?;
        self.last = row["uuid"].as_str().map(str::to_string);
        Ok(row)
    }

    /// The first row, once the provider has named the session.
    fn begin(&self, init: &Value) -> io::Result<()> {
        let named = init["native"].as_str().or(init["session_id"].as_str());
        let head = SessionHead {
            kind: KIND.into(),
            provider: self.provider.clone(),
            native: named.unwrap_or(&self.session).into(),
            account: self.account.clone(),
            cwd: self.cwd.clone(),
            model: init["model"].as_str().map(str::to_string),
        };
        let before = self::head(&self.dir, &self.session);
        if before.as_ref().is_some_and(|b| b.native == head.native) {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        private(&self.dir, 0o700)?;
        let file = file(&self.dir, &self.session).ok_or(io::ErrorKind::InvalidInput)?;
        // Another native session goes on with this conversation: what was said stays.
        let mut rest = Vec::new();
        if before.is_some() {
            let mut old = BufReader::new(File::open(&file)?);
            old.read_until(b'\n', &mut Vec::new())?;
            old.read_to_end(&mut rest)?;
        }
        let new = file.with_extension("new");
        let mut out = File::create(&new)?;
        private(&new, 0o600)?;
        out.write_all(format!("{}\n", serde_json::to_string(&head)?).as_bytes())?;
        out.write_all(&rest)?;
        out.sync_all()?;
        fs::rename(&new, &file)
    }

    fn add(&self, row: &Value) -> io::Result<()> {
        let file = file(&self.dir, &self.session).ok_or(io::ErrorKind::InvalidInput)?;
        // (Not made here: without its first row it would be taken for Claude's.)
        let mut out = OpenOptions::new().read(true).append(true).open(file)?;
        let mut line = format!("{row}\n");
        if out.seek(SeekFrom::End(-1)).is_ok() {
            let mut end = [0];
            out.read_exact(&mut end)?;
            if end != *b"\n" {
                // The one before broke off.
                line.insert(0, '\n');
            }
        }
        out.write_all(line.as_bytes())
    }
}

/// Unix ms as a transcript has it.
fn stamp(ms: u64) -> String {
    let (days, of_day) = (ms / 86_400_000, ms % 86_400_000);
    // The years begin in March, so that a leap day is their last.
    let z = days + 719_468;
    let (era, of_era) = (z / 146_097, z % 146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let day = of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let (h, min, s) = (of_day / 3_600_000, of_day / 60_000 % 60, of_day / 1000 % 60);
    let ms = of_day % 1000;
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{min:02}:{s:02}.{ms:03}Z")
}

fn last_row(file: &Path) -> Option<String> {
    let mut file = File::open(file).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(1024 * 1024)))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    text.lines().rev().find_map(|l| {
        let row: Value = serde_json::from_str(l).ok()?;
        row["uuid"].as_str().map(str::to_string)
    })
}

#[cfg(unix)]
fn private(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// (Under the user's own folder, which others do not read.)
#[cfg(not(unix))]
fn private(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::DEMO;

    const NOW: u64 = 1_798_545_600_123;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("deck-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn said(text: &str) -> Value {
        json!({ "type": "assistant", "message": { "role": "assistant",
            "content": [{ "type": "text", "text": text }] } })
    }

    fn rows(dir: &Path, session: &str) -> Vec<Value> {
        let text = fs::read_to_string(file(dir, session).unwrap()).unwrap();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn a_conversation_is_kept_as_a_transcript_is() {
        let dir = dir("log");
        let mut log = Log::new(&dir, "e1");
        log.open(DEMO, "s-1", Path::new("/work"), None);
        let init =
            json!({ "type": "system", "subtype": "init", "session_id": "n-1", "model": "m" });
        let shown = log.row(init.clone(), NOW).unwrap();
        assert_eq!(shown["session_id"], "s-1", "Deck knows its own id only");
        assert_eq!(head(&dir, "s-1").unwrap().native, "n-1");
        let echo = json!({ "type": "user", "uuid": "u-1", "isReplay": true,
            "message": { "role": "user", "content": "hi" } });
        log.row(echo, NOW).unwrap();
        let shown = log.row(said("done"), NOW).unwrap();
        for passing in ["stream_event", "result", "rate_limit_event"] {
            log.row(json!({ "type": passing }), NOW).unwrap();
        }
        let kept = rows(&dir, "s-1");
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[1]["sessionId"], "s-1");
        assert_eq!(kept[1]["timestamp"], "2026-12-29T12:00:00.123Z");
        assert_eq!(stamp(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(kept[2]["parentUuid"], "u-1");
        assert_eq!(kept[2]["uuid"], shown["uuid"], "live and kept are one");
        assert!(kept[1].get("isReplay").is_none());
        let text = fs::read_to_string(file(&dir, "s-1").unwrap()).unwrap();
        assert_eq!(crate::meter::last_reply(&text).as_deref(), Some("done"));

        // The next host goes on in it, after a line that broke off.
        let mut out = OpenOptions::new()
            .append(true)
            .open(file(&dir, "s-1").unwrap())
            .unwrap();
        out.write_all(b"{\"type\":\"assi").unwrap();
        let mut log = Log::new(&dir, "e2");
        log.open(DEMO, "s-1", Path::new("/work"), None);
        log.row(init, NOW).unwrap();
        let next = log.row(said("more"), NOW).unwrap();
        assert_ne!(next["uuid"], shown["uuid"]);
        let text = fs::read_to_string(file(&dir, "s-1").unwrap()).unwrap();
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(last["parentUuid"], shown["uuid"]);

        // The provider began a session of its own anew: what was said stays.
        let lines = text.lines().count();
        let again = json!({ "type": "system", "subtype": "init", "native": "n-2" });
        log.row(again, NOW).unwrap();
        assert_eq!(head(&dir, "s-1").unwrap().native, "n-2");
        let text = fs::read_to_string(file(&dir, "s-1").unwrap()).unwrap();
        assert_eq!(text.lines().count(), lines);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_class_stays_with_the_session() {
        let dir = dir("class");
        assert_eq!(class(&dir, "s-1").unwrap(), None);
        raise(&dir, "s-1", "internal").unwrap();
        raise(&dir, "s-1", "private").unwrap();
        assert_eq!(class(&dir, "s-1").unwrap().as_deref(), Some("private"));
        assert_eq!(class(&dir, "s-2").unwrap(), None);
        assert!(class(&dir, "../s-1").is_err() && raise(&dir, "../x", "private").is_err());
        assert!(head(&dir, "s-1").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_without_the_first_row_is_nobodys() {
        let dir = dir("head");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("s-1.jsonl"), "{\"type\":\"user\"}\n").unwrap();
        assert!(head(&dir, "s-1").is_none() && head(&dir, "s-2").is_none());
        assert!(file(&dir, "../s-1").is_none() && head(&dir, "../s-1").is_none());
        let mut log = Log::new(&dir, "e");
        log.open(DEMO, "s-3", Path::new("/work"), None);
        assert!(log.row(said("early"), NOW).is_err());
        assert!(!dir.join("s-3.jsonl").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
