//! A local copy of the transcripts Deck has shown, so a chat opens at once.
//!
//! The chat view reads a session's transcript from the server the session
//! runs on. For a remote machine that is a round trip carrying megabytes,
//! and an idle session opened again took seconds to show. Deck now keeps
//! what it has read in its cache folder (`<app cache>/transcripts/<server>/
//! <session>.jsonl`, a contiguous byte range of the server's file with its
//! offsets in a small `.json` beside it). Opening a chat again asks the
//! server only for what was written since and serves the rest from here.
//!
//! The same copy answers "older messages": the chat loads the history above
//! what it shows in steps, from here when this copy has it, otherwise from
//! the server (and the copy grows backwards), until the start of the file —
//! the whole conversation, including what came before a context compaction.
//!
//! The copy is only a cache: anything that does not line up (the file got
//! shorter, offsets do not match, a line is not plain `\n`-terminated JSON)
//! drops it and the server's answer is used as before. Copies not touched
//! for [`KEEP_DAYS`] are removed at startup.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::transcript::Chunk;

/// One reader or writer of the copies at a time (they are small, quick
/// file operations next to the server round trip).
static LOCK: Mutex<()> = Mutex::new(());

/// Copies not written for this long are removed at startup.
const KEEP_DAYS: u64 = 30;
/// The server serves at most this much per read (`deck.transcript.read`).
const MAX_CHUNK: u64 = 4 * 1024 * 1024;

/// Reads a transcript range from its source: `(from, tail)` as in
/// `deck.transcript.read`.
pub type Fetch<'a> = dyn FnMut(Option<u64>, Option<u64>) -> Result<Chunk, String> + 'a;

/// Which byte range of the server's file the copy holds.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
struct Meta {
    start: u64,
    end: u64,
}

/// The copies of one server's transcripts.
pub struct Cache {
    dir: PathBuf,
}

/// A folder name for a server ("" = the primary one) that cannot escape
/// the cache folder or collide with another name.
fn server_dir(server: Option<&str>) -> String {
    let name = server.unwrap_or("");
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    // FNV-1a: stable across runs, unlike the std hasher.
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!(
        "{}-{h:08x}",
        if clean.is_empty() { "local" } else { &clean }
    )
}

/// A Claude session id: a UUID, nothing that could walk the file system.
fn safe_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Bytes a line takes in the file (`\n`-terminated).
fn line_bytes(lines: &[String]) -> u64 {
    lines.iter().map(|l| l.len() as u64 + 1).sum()
}

/// The chunk's lines are exactly its byte range (so they can be stored and
/// served by offset).
fn exact(c: &Chunk) -> bool {
    c.end >= c.start && line_bytes(&c.lines) == c.end - c.start
}

impl Cache {
    pub fn new(root: &Path, server: Option<&str>) -> Cache {
        Cache {
            dir: root.join(server_dir(server)),
        }
    }

    fn data(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.jsonl"))
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// The copy's range, when there is a consistent one.
    fn meta(&self, id: &str) -> Option<Meta> {
        if !safe_id(id) {
            return None;
        }
        let m: Meta = serde_json::from_slice(&fs::read(self.meta_path(id)).ok()?).ok()?;
        let size = fs::metadata(self.data(id)).ok()?.len();
        if m.end < m.start || size != m.end - m.start {
            self.forget(id);
            return None;
        }
        Some(m)
    }

    fn set_meta(&self, id: &str, m: Meta) {
        if let Ok(text) = serde_json::to_vec(&m) {
            let _ = fs::write(self.meta_path(id), text);
        }
    }

    fn forget(&self, id: &str) {
        let _ = fs::remove_file(self.meta_path(id));
        let _ = fs::remove_file(self.data(id));
    }

    fn joined(lines: &[String]) -> Vec<u8> {
        let mut out = Vec::with_capacity(line_bytes(lines) as usize);
        for l in lines {
            out.extend_from_slice(l.as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// Start a copy from a chunk read off the server.
    fn store(&self, id: &str, c: &Chunk) {
        if !safe_id(id) || !exact(c) || c.lines.is_empty() || fs::create_dir_all(&self.dir).is_err()
        {
            return;
        }
        // Range first gone, then data, then range: a crash in between leaves
        // a data file without a range, which is ignored.
        let _ = fs::remove_file(self.meta_path(id));
        if fs::write(self.data(id), Self::joined(&c.lines)).is_ok() {
            self.set_meta(
                id,
                Meta {
                    start: c.start,
                    end: c.end,
                },
            );
        } else {
            self.forget(id);
        }
    }

    /// Add what the server wrote after the copy's end.
    fn append(&self, id: &str, m: Meta, c: &Chunk) -> Option<Meta> {
        if c.start != m.end || !exact(c) {
            self.forget(id);
            return None;
        }
        if c.lines.is_empty() {
            return Some(m);
        }
        let written = OpenOptions::new()
            .append(true)
            .open(self.data(id))
            .and_then(|mut f| f.write_all(&Self::joined(&c.lines)));
        if written.is_err() {
            self.forget(id);
            return None;
        }
        let m = Meta {
            start: m.start,
            end: c.end,
        };
        self.set_meta(id, m);
        Some(m)
    }

    /// Put older lines (ending at the copy's start) in front of it.
    fn prepend(&self, id: &str, m: Meta, start: u64, lines: &[String]) {
        if start + line_bytes(lines) != m.start {
            return;
        }
        let tmp = self.dir.join(format!("{id}.jsonl.tmp"));
        let mut body = Self::joined(lines);
        let ok = fs::read(self.data(id))
            .map(|old| body.extend_from_slice(&old))
            .is_ok()
            && fs::write(&tmp, &body).is_ok();
        let _ = fs::remove_file(self.meta_path(id));
        if ok && fs::rename(&tmp, self.data(id)).is_ok() {
            self.set_meta(id, Meta { start, end: m.end });
        } else {
            let _ = fs::remove_file(&tmp);
            self.forget(id);
        }
    }

    /// Complete lines of the copy between `lo` and `hi` (server offsets),
    /// widened backwards until at least one line fits: `(start, lines)`.
    fn slice(&self, id: &str, m: Meta, lo: u64, hi: u64) -> Option<(u64, Vec<String>)> {
        let mut lo = lo.clamp(m.start, hi);
        let mut file = File::open(self.data(id)).ok()?;
        loop {
            file.seek(SeekFrom::Start(lo - m.start)).ok()?;
            let mut buf = vec![0u8; (hi - lo) as usize];
            file.read_exact(&mut buf).ok()?;
            let mut start = lo;
            let mut body: &[u8] = &buf;
            if lo > m.start {
                // Mid-line unless the previous byte ends a line: drop up to the first `\n`.
                match body.iter().position(|&b| b == b'\n') {
                    Some(i) if i + 1 < body.len() => {
                        start += i as u64 + 1;
                        body = &body[i + 1..];
                    }
                    _ => {
                        // Not even one whole line yet: look further back.
                        let span = (hi - lo).max(64 * 1024);
                        lo = hi.saturating_sub(span * 2).max(m.start);
                        continue;
                    }
                }
            }
            let text = std::str::from_utf8(body).ok()?;
            let lines = text.lines().map(str::to_string).collect();
            return Some((start, lines));
        }
    }
}

/// A read from `from` on, as whole lines with true offsets: `(start, end,
/// lines)`. The server decodes what it read as UTF-8 and counts `end` in the
/// decoded text, so a read that starts inside a multi-byte character (any
/// mid-file offset can) reports `end` two bytes too far for each cut-off byte,
/// each of which became a U+FFFD at the very start. That is undone here; the
/// first line of a mid-file read is cut anyway and never used.
fn whole_lines(c: &Chunk, from: u64) -> Option<(u64, u64, Vec<String>)> {
    if c.start != from || c.end < c.start {
        return None;
    }
    let mut lines = c.lines.clone();
    let mut end = c.end;
    let bytes = line_bytes(&lines);
    // `from` was the `\n` itself: the empty first line is left out by the
    // server, and every line that follows is whole.
    let on_newline = from > 0 && bytes + 1 == c.end - c.start;
    if bytes != c.end - c.start && !on_newline {
        return None;
    }
    if from > 0 && !on_newline && !lines.is_empty() {
        let cut = lines[0]
            .chars()
            .take_while(|&ch| ch == '\u{FFFD}')
            .count()
            .min(3) as u64;
        end = end.checked_sub(2 * cut)?;
        lines.remove(0);
    }
    if !lines.iter().all(|l| l.starts_with('{') && l.ends_with('}')) {
        return None;
    }
    let start = end.checked_sub(line_bytes(&lines))?;
    (from > 0 || start == 0).then_some((start, end, lines))
}

/// The last `tail` bytes of a transcript (line-aligned), through the copy:
/// only what the server wrote since the copy's end travels.
pub fn tail(
    cache: Option<&Cache>,
    id: &str,
    tail: u64,
    fetch: &mut Fetch,
) -> Result<Chunk, String> {
    let Some(cache) = cache else {
        return fetch(None, Some(tail));
    };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = cache.meta(id) {
        let fresh = fetch(Some(m.end), None)?;
        // The file is shorter than the copy, or gone: it was rewritten.
        if fresh.start == m.end && fresh.len >= m.end {
            if let Some(m) = cache.append(id, m, &fresh) {
                if let Some((start, lines)) = cache.slice(id, m, m.end.saturating_sub(tail), m.end)
                {
                    return Ok(Chunk {
                        session_id: id.to_string(),
                        path: fresh.path,
                        start,
                        end: m.end,
                        len: fresh.len,
                        lines,
                    });
                }
            }
        }
        cache.forget(id);
    }
    // Not here yet. The server's own tail read counts its offsets in decoded
    // text (see [`whole_lines`]), so ask for the length, then read from an
    // offset and work the lines out here.
    let probe = fetch(Some(u64::MAX), None)?;
    let len = probe.len;
    if len == 0 {
        return Ok(probe);
    }
    let mut want = tail.clamp(1, MAX_CHUNK);
    loop {
        let from = len.saturating_sub(want);
        let c = fetch(Some(from), None)?;
        let Some((start, end, lines)) = whole_lines(&c, from) else {
            // Not plain JSON lines: show what the server says, keep no copy.
            return fetch(None, Some(tail));
        };
        if lines.is_empty() && from > 0 && want < MAX_CHUNK {
            want = (want * 2).min(MAX_CHUNK);
            continue;
        }
        let chunk = Chunk {
            session_id: id.to_string(),
            path: c.path,
            start,
            end,
            len: c.len,
            lines,
        };
        cache.store(id, &chunk);
        return Ok(chunk);
    }
}

/// What the server has from `from` on (new lines); kept in the copy when it
/// continues it.
pub fn after(
    cache: Option<&Cache>,
    id: &str,
    from: u64,
    fetch: &mut Fetch,
) -> Result<Chunk, String> {
    let chunk = fetch(Some(from), None)?;
    if let Some(cache) = cache {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = cache.meta(id) {
            if m.end == from {
                cache.append(id, m, &chunk);
            }
        }
    }
    Ok(chunk)
}

/// Complete lines that end at or before `before`, about `max` bytes of them
/// (more when a single line is longer): the history above what the chat
/// shows. `start == 0` in the answer means the transcript's beginning.
pub fn older(
    cache: Option<&Cache>,
    id: &str,
    before: u64,
    max: u64,
    fetch: &mut Fetch,
) -> Result<Chunk, String> {
    if before == 0 {
        return Ok(Chunk {
            session_id: id.to_string(),
            path: String::new(),
            start: 0,
            end: 0,
            len: 0,
            lines: Vec::new(),
        });
    }
    let _guard = cache.map(|_| LOCK.lock().unwrap_or_else(|e| e.into_inner()));
    let meta = cache.and_then(|c| c.meta(id).map(|m| (c, m)));
    if let Some((c, m)) = meta {
        if m.start < before && before <= m.end {
            if let Some((start, lines)) = c.slice(id, m, before.saturating_sub(max), before) {
                return Ok(Chunk {
                    session_id: id.to_string(),
                    path: String::new(),
                    start,
                    end: before,
                    len: m.end,
                    lines,
                });
            }
        }
    }
    let mismatch =
        || "older messages do not line up with the transcript; open the chat again".to_string();
    let mut want = max.clamp(1, MAX_CHUNK);
    loop {
        let from = before.saturating_sub(want);
        let c = fetch(Some(from), None)?;
        let (_, end, lines) = whole_lines(&c, from).ok_or_else(mismatch)?;
        if end < before {
            return Err(mismatch());
        }
        // Keep the lines that end at or before `before`; one must end exactly there.
        let mut pos = end;
        let mut cut = None;
        for (i, line) in lines.iter().enumerate().rev() {
            if pos == before {
                cut = Some(i + 1);
                break;
            }
            pos -= line.len() as u64 + 1;
        }
        if cut.is_none() && pos == before {
            cut = Some(0);
        }
        let Some(cut) = cut else {
            return Err(mismatch());
        };
        let kept = lines[..cut].to_vec();
        if kept.is_empty() && from > 0 {
            if want >= MAX_CHUNK {
                return Err("a single message is over 4 MB; older messages cannot be shown".into());
            }
            want = (want * 2).min(MAX_CHUNK);
            continue;
        }
        let start = before - line_bytes(&kept);
        if let Some((cache, m)) = meta {
            if m.start == before {
                cache.prepend(id, m, start, &kept);
            }
        }
        return Ok(Chunk {
            session_id: id.to_string(),
            path: c.path,
            start,
            end: before,
            len: c.len,
            lines: kept,
        });
    }
}

/// Remove copies not written for [`KEEP_DAYS`] (run once, off the UI thread).
pub fn prune(root: &Path) {
    let Some(limit) = SystemTime::now().checked_sub(Duration::from_secs(KEEP_DAYS * 24 * 3600))
    else {
        return;
    };
    let Ok(servers) = fs::read_dir(root) else {
        return;
    };
    for server in servers.flatten() {
        let Ok(files) = fs::read_dir(server.path()) else {
            continue;
        };
        for f in files.flatten() {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .map(|t| t < limit)
                .unwrap_or(false);
            if old {
                let _ = fs::remove_file(f.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake server file and a counter of the bytes it sent.
    struct Server {
        text: String,
        sent: u64,
    }

    impl Server {
        fn read(&mut self, from: Option<u64>, tail: Option<u64>) -> Result<Chunk, String> {
            let bytes = self.text.as_bytes();
            let len = bytes.len() as u64;
            let mut start = match (from, tail) {
                (Some(f), _) => f.min(len),
                (None, Some(t)) => len.saturating_sub(t),
                _ => 0,
            };
            let want = (len - start).min(MAX_CHUNK);
            let mut text = String::from_utf8_lossy(&bytes[start as usize..(start + want) as usize])
                .to_string();
            if from.is_none() && start > 0 {
                match text.find('\n') {
                    Some(i) => {
                        start += i as u64 + 1;
                        text = text[i + 1..].to_string();
                    }
                    None => {
                        text.clear();
                        start = len;
                    }
                }
            }
            let complete = text.rfind('\n').map(|i| i + 1).unwrap_or(0);
            let body = &text[..complete];
            self.sent += body.len() as u64;
            Ok(Chunk {
                session_id: ID.into(),
                path: "p".into(),
                start,
                end: start + body.len() as u64,
                len,
                lines: body
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .collect(),
            })
        }
    }

    const ID: &str = "7f0cff8f-729c-4907-b694-6f5ace18360e";

    fn lines(n: usize) -> String {
        (0..n)
            .map(|i| format!("{{\"n\":{i},\"t\":\"привет {i}\"}}\n"))
            .collect()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-tc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn reopening_reads_only_whats_new_and_older_walks_to_the_start() {
        let root = tmp("walk");
        let cache = Cache::new(&root, Some("chicago"));
        let mut srv = Server {
            text: lines(400),
            sent: 0,
        };
        let first = tail(Some(&cache), ID, 2000, &mut |f, t| srv.read(f, t)).unwrap();
        assert!(first.start > 0 && !first.lines.is_empty());

        // More is written; opening again fetches just that.
        srv.text.push_str("{\"n\":\"new\"}\n");
        srv.sent = 0;
        let again = tail(Some(&cache), ID, 2000, &mut |f, t| srv.read(f, t)).unwrap();
        assert_eq!(srv.sent, "{\"n\":\"new\"}\n".len() as u64);
        assert_eq!(again.end, srv.text.len() as u64);
        assert_eq!(again.lines.last().unwrap(), "{\"n\":\"new\"}");

        // Older history in steps, down to byte 0, every line once and in order.
        let mut all: Vec<String> = again.lines.clone();
        let mut before = again.start;
        while before > 0 {
            let c = older(Some(&cache), ID, before, 1500, &mut |f, t| srv.read(f, t)).unwrap();
            assert_eq!(c.end, before);
            assert!(c.start < before);
            all.splice(0..0, c.lines);
            before = c.start;
        }
        let want: Vec<String> = srv.text.lines().map(str::to_string).collect();
        assert_eq!(all, want);

        // The copy now holds everything: the same walk needs no server.
        srv.sent = 0;
        let c = older(Some(&cache), ID, again.start, 1500, &mut |_, _| {
            Err("offline".into())
        })
        .unwrap();
        assert!(!c.lines.is_empty());
        assert_eq!(srv.sent, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rewritten_file_drops_the_copy() {
        let root = tmp("rewrite");
        let cache = Cache::new(&root, None);
        let mut srv = Server {
            text: lines(50),
            sent: 0,
        };
        tail(Some(&cache), ID, 100_000, &mut |f, t| srv.read(f, t)).unwrap();
        srv.text = lines(3);
        let c = tail(Some(&cache), ID, 100_000, &mut |f, t| srv.read(f, t)).unwrap();
        assert_eq!(c.lines.len(), 3);
        assert_eq!(c.start, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn appends_follow_the_copy_and_long_lines_widen_the_step() {
        let root = tmp("long");
        let cache = Cache::new(&root, None);
        let big = format!("{{\"img\":\"{}\"}}\n", "A".repeat(10_000));
        let mut srv = Server {
            text: format!("{}{big}{}", lines(5), lines(5)),
            sent: 0,
        };
        let first = tail(Some(&cache), ID, 300, &mut |f, t| srv.read(f, t)).unwrap();
        srv.text.push_str("{\"x\":1}\n");
        let more = after(Some(&cache), ID, first.end, &mut |f, t| srv.read(f, t)).unwrap();
        assert_eq!(more.lines, vec!["{\"x\":1}"]);
        let mut before = first.start;
        let mut seen = 0;
        while before > 0 {
            let c = older(Some(&cache), ID, before, 300, &mut |f, t| srv.read(f, t)).unwrap();
            seen += c.lines.len();
            before = c.start;
        }
        assert_eq!(seen + first.lines.len(), 11);
        // Served from the copy the second time, long line included.
        let c = tail(Some(&cache), ID, 10, &mut |f, t| srv.read(f, t)).unwrap();
        assert_eq!(c.lines, vec!["{\"x\":1}"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn any_offset_works_with_multibyte_text() {
        // Steps and tails that land inside two-byte letters and emoji.
        let text: String = (0..120)
            .map(|i| format!("{{\"n\":{i},\"t\":\"ёжик 🦔 {}\"}}\n", "ж".repeat(i % 7)))
            .collect();
        for step in [97u64, 128, 211, 333, 1000] {
            for t in [50u64, 301, 777] {
                let root = tmp(&format!("mb{step}-{t}"));
                let cache = Cache::new(&root, None);
                let mut srv = Server {
                    text: text.clone(),
                    sent: 0,
                };
                let first = tail(Some(&cache), ID, t, &mut |f, t| srv.read(f, t)).unwrap();
                srv.text.push_str("{\"n\":\"конец\"}\n");
                let more = after(Some(&cache), ID, first.end, &mut |f, t| srv.read(f, t)).unwrap();
                assert_eq!(
                    more.lines,
                    vec!["{\"n\":\"конец\"}"],
                    "step {step} tail {t}"
                );
                let mut all = first.lines.clone();
                all.extend(more.lines);
                let mut before = first.start;
                while before > 0 {
                    let c =
                        older(Some(&cache), ID, before, step, &mut |f, t| srv.read(f, t)).unwrap();
                    all.splice(0..0, c.lines);
                    before = c.start;
                }
                let want: Vec<String> = srv.text.lines().map(str::to_string).collect();
                assert_eq!(all, want, "step {step} tail {t}");
                // And without a copy at all (older straight from the server).
                let mut all2: Vec<String> = Vec::new();
                let mut before = srv.text.len() as u64;
                while before > 0 {
                    let c = older(None, ID, before, step, &mut |f, t| srv.read(f, t)).unwrap();
                    all2.splice(0..0, c.lines);
                    before = c.start;
                }
                assert_eq!(all2, want, "no copy, step {step}");
                let _ = fs::remove_dir_all(&root);
            }
        }
    }

    #[test]
    fn server_dirs_are_safe() {
        assert!(server_dir(Some("../..")).starts_with("_____-"));
        assert_ne!(server_dir(Some("a/b")), server_dir(Some("a_b")));
        assert!(server_dir(None).starts_with("local-"));
    }
}
