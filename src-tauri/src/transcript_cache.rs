//! A local copy of the transcripts Deck has shown, so a chat opens at once,
//! and how a chat is read in pages (docs/adr/0017-node-sync.md, "Pages of
//! history").
//!
//! The chat view reads a session's transcript from the server the session
//! runs on, a page of whole lines at a time ([`Page`]). Deck keeps what it has
//! read in its cache folder. Opening a chat again shows that at once, whether
//! or not the server can be reached, and then asks only for what was written
//! since; "older messages" come from here as far as they were read before,
//! then from the server.
//!
//! A copy may have holes: a chat that is far behind gets its newest page, and
//! what lies between is read when somebody scrolls there. So every line is
//! kept with its place in the server's file, and only lines without a hole
//! between them are ever given out together.
//!
//! On disk, for a session: `<session>.pages`, a line `{o, n, t}` for each line
//! of the transcript as `deck.transcript.page` says it, in the order they
//! came; and `<session>.json`, which ranges of the server's file those are and
//! where in `.pages` ([`Part`]). The index is replaced after the lines are
//! written, so a crash leaves at most lines that nothing points to.
//!
//! The copy is only a cache: when the server says that a place is none of its
//! file any more, or something here does not add up, it is dropped. The files
//! are locked per session, and never while the server is asked. Two Decks may
//! run and share the folder: who writes or removes holds `<session>.lock`, and
//! a Deck that does not get it only reads. [`prune`] removes old copies at
//! startup.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::node::lock_file;
use crate::transcript::Chunk;

/// The folder of the copies in Deck's cache folder. Another format gets
/// another name.
pub const FOLDER: &str = "transcript-pages";
/// What earlier versions kept.
const OLD_FOLDER: &str = "transcripts";
/// Copies not written for this long are removed at startup.
const KEEP_DAYS: u64 = 30;
/// And the oldest of those that take more than this together.
const KEEP_BYTES: u64 = 512 * 1024 * 1024;
/// Lines that come one by one are added to one part up to this size.
const PART: u64 = 256 * 1024;
/// A chat that is further behind than this gets the newest page at once, and
/// what is between when somebody scrolls there.
const FAR: u64 = 1024 * 1024;
/// `deck.transcript.read` of an older server: how much is asked for first, and
/// the most it gives.
const PIECE: u64 = 512 * 1024;
const MAX_CHUNK: u64 = 4 * 1024 * 1024;

/// A line of a transcript: its place there, its length with its line end, and
/// its text; without one when it is too long for a page.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    o: u64,
    n: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t: Option<String>,
}

impl Line {
    fn size(&self) -> u64 {
        self.t.as_ref().map_or(0, String::len) as u64
    }

    /// As the chat view gets it: a line that was left out is a stub of the
    /// same form as a string that was.
    fn into_text(self) -> String {
        let Line { o, n, t } = self;
        t.unwrap_or_else(|| {
            json!({ "deck_elided": { "offset": o, "bytes": n, "kind": "line" } }).to_string()
        })
    }
}

/// The reply of `deck.transcript.page`: whole lines of the range `start..end`.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Page {
    #[serde(default)]
    pub path: String,
    pub len: u64,
    pub start: u64,
    pub end: u64,
    /// There are more lines in the direction asked for.
    pub more: bool,
    /// The place asked for is none of this file: this is its newest page.
    #[serde(default)]
    pub reset: bool,
    /// Where its lines are in the file is not known: not for the copy.
    #[serde(skip)]
    loose: bool,
    pub lines: Vec<Line>,
}

/// Which page is asked for: the last one, the one that ends here, or the one
/// that begins here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Newest,
    Before(u64),
    After(u64),
}

/// Reads a page from where the transcript is.
pub type Fetch<'a> = dyn FnMut(Place) -> Result<Page, String> + 'a;

/// A range of the server's file that is here: `size` bytes at `at` of `.pages`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
struct Part {
    start: u64,
    end: u64,
    at: u64,
    size: u64,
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

/// The copy of one session's transcript.
pub struct Copy {
    data: PathBuf,
    index: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl Copy {
    /// `None` for an id that is none.
    pub fn new(root: &Path, server: Option<&str>, id: &str) -> Option<Copy> {
        type Locks = HashMap<PathBuf, Arc<Mutex<()>>>;
        static LOCKS: Mutex<Option<Locks>> = Mutex::new(None);
        if !safe_id(id) {
            return None;
        }
        let dir = root.join(server_dir(server));
        let data = dir.join(format!("{id}.pages"));
        let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        let locks = locks.get_or_insert_default();
        Some(Copy {
            lock: locks.entry(data.clone()).or_default().clone(),
            index: dir.join(format!("{id}.json")),
            data,
        })
    }

    fn locked(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is here, by place; none of the ranges overlap. `None`: the files
    /// do not fit together. An error: they cannot be read now.
    fn parts(&self) -> std::io::Result<Option<Vec<Part>>> {
        let parts: Vec<Part> = match fs::read(&self.index) {
            Ok(text) => match serde_json::from_slice(&text) {
                Ok(parts) => parts,
                Err(_) => return Ok(None),
            },
            Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
            Err(err) => return Err(err),
        };
        let size = fs::metadata(&self.data).map_or(0, |m| m.len());
        let inside = |p: &Part| p.at.checked_add(p.size).is_some_and(|end| end <= size);
        let sound = parts.iter().all(|p| p.start < p.end && inside(p))
            && parts.windows(2).all(|two| two[0].end <= two[1].start);
        Ok(sound.then_some(parts))
    }

    /// The right to write, until it is dropped; `None` while another Deck has it.
    fn writer(&self) -> Option<File> {
        lock_file(&self.data.with_extension("lock"))
    }

    /// Says whether nothing is here any more.
    fn remove(&self, _: &File) -> bool {
        // (Lines without an index are none.)
        for path in [&self.index, &self.data] {
            match fs::remove_file(path) {
                Err(err) if err.kind() != ErrorKind::NotFound => {
                    tracing::warn!(path = %path.display(), %err, "an old copy of a chat could not be removed");
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    /// Says whether nothing is here any more.
    pub fn forget(&self) -> bool {
        let _guard = self.locked();
        self.writer().is_some_and(|writer| self.remove(&writer))
    }

    /// Where the newest line that is here ends.
    fn end(&self) -> Option<u64> {
        let _guard = self.locked();
        self.parts().ok()??.last().map(|p| p.end)
    }

    /// Keep what of `page` is not here yet.
    fn add(&self, page: &Page) {
        if page.loose || page.start >= page.end {
            return;
        }
        let _guard = self.locked();
        let Some(writer) = self.writer() else {
            return;
        };
        let kept = self.parts().and_then(|parts| {
            let mut parts = match parts {
                Some(parts) => parts,
                None => {
                    tracing::warn!(path = %self.index.display(), "the copy of a chat does not fit; it is taken anew");
                    if !self.remove(&writer) {
                        return Ok(());
                    }
                    Vec::new()
                }
            };
            self.write(&mut parts, page)
        });
        if let Err(err) = kept {
            // What was here is as it was: the index is replaced last.
            tracing::warn!(path = %self.data.display(), %err, "a page of a chat is not kept");
        }
    }

    fn write(&self, parts: &mut Vec<Part>, page: &Page) -> std::io::Result<()> {
        let mut missing = Vec::new();
        let mut from = page.start;
        for p in parts.iter().filter(|p| p.end > page.start) {
            if p.start >= page.end {
                break;
            }
            if from < p.start {
                missing.push(from..p.start);
            }
            from = p.end;
        }
        if from < page.end {
            missing.push(from..page.end);
        }
        if missing.is_empty() {
            return Ok(());
        }
        let was = fs::metadata(&self.data).map_or(0, |m| m.len());
        let kept = self.append(parts, page, missing);
        if kept.is_err() {
            // No index knows of what was appended. (Not with the handle that
            // appends: Windows does not let it cut.)
            let _ = OpenOptions::new()
                .write(true)
                .open(&self.data)
                .and_then(|file| file.set_len(was));
        }
        kept
    }

    fn append(
        &self,
        parts: &mut Vec<Part>,
        page: &Page,
        missing: Vec<Range<u64>>,
    ) -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.data)?;
        let mut at = file.metadata()?.len();
        for range in missing {
            let mut text = Vec::new();
            for line in page.lines.iter().filter(|l| range.contains(&l.o)) {
                serde_json::to_writer(&mut text, line)?;
                text.push(b'\n');
            }
            file.write_all(&text)?;
            let size = text.len() as u64;
            let grows = parts
                .iter_mut()
                .find(|p| p.end == range.start && p.at + p.size == at && p.size < PART);
            match grows {
                Some(p) => {
                    p.end = range.end;
                    p.size += size;
                }
                None => parts.push(Part {
                    start: range.start,
                    end: range.end,
                    at,
                    size,
                }),
            }
            at += size;
        }
        parts.sort_by_key(|p| p.start);
        let new = self.index.with_extension("json.tmp");
        fs::write(&new, serde_json::to_vec(parts)?)?;
        fs::rename(&new, &self.index)
    }

    /// The lines that end at `hi`, back to the next hole or until they have
    /// `max` bytes of text, and where they begin. `None`: none are here.
    fn before(&self, hi: u64, max: u64) -> Option<(u64, Vec<Line>)> {
        let _guard = self.locked();
        let parts = self.parts().ok()??;
        let mut file = File::open(&self.data).ok()?;
        let mut found = Vec::new();
        let (mut start, mut size) = (hi, 0);
        for p in parts.iter().rev().skip_while(|p| p.start >= hi) {
            if p.end < start || size >= max {
                break;
            }
            let Some(lines) = lines_of(&mut file, p) else {
                tracing::warn!(path = %self.data.display(), "the copy of a chat does not fit; it is dropped");
                if let Some(writer) = self.writer() {
                    self.remove(&writer);
                }
                return None;
            };
            let upto = start;
            start = p.start;
            for line in lines.into_iter().rev().filter(|l| l.o < upto) {
                // `hi` is no line's end: another file than this one.
                if line.o + line.n > upto {
                    return None;
                }
                if size >= max {
                    start = line.o + line.n;
                    break;
                }
                size += line.size();
                found.push(line);
            }
        }
        found.reverse();
        (start < hi).then_some((start, found))
    }
}

/// The lines of `part`; `None` when they are not those of its range, one
/// after another.
fn lines_of(file: &mut File, part: &Part) -> Option<Vec<Line>> {
    let mut text = vec![0; part.size as usize];
    file.seek(SeekFrom::Start(part.at)).ok()?;
    file.read_exact(&mut text).ok()?;
    let lines = serde_json::Deserializer::from_slice(&text)
        .into_iter::<Line>()
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let mut from = part.start;
    for line in &lines {
        if line.o < from {
            return None;
        }
        from = line.o.checked_add(line.n)?;
    }
    (from <= part.end).then_some(lines)
}

/// What the chat view gets of a page.
fn chunk(id: &str, page: Page) -> Chunk {
    Chunk {
        session_id: id.to_string(),
        path: page.path,
        start: page.start,
        end: page.end,
        len: page.len,
        more: page.more,
        reset: page.reset,
        stale: false,
        lines: page.lines.into_iter().map(Line::into_text).collect(),
    }
}

/// A page for somebody who had another file: the copy is of that one too.
fn start_anew(copy: Option<&Copy>, page: &Page) {
    if let Some(copy) = copy {
        if copy.forget() {
            copy.add(page);
        }
    }
}

/// The end of a transcript: up to `max` bytes of what is here, without asking
/// anybody (`stale`: what was written since comes with [`after`]), or, when
/// nothing is, the newest page.
pub fn tail(copy: Option<&Copy>, id: &str, max: u64, fetch: &mut Fetch) -> Result<Chunk, String> {
    let end = copy.and_then(Copy::end);
    if let Some(page) = end.and_then(|end| here(copy, end, max)) {
        return Ok(Chunk {
            more: false,
            stale: true,
            ..chunk(id, page)
        });
    }
    let newest = fetch(Place::Newest)?;
    if end.is_some() {
        // The copy could not be read.
        start_anew(copy, &newest);
    } else if let Some(copy) = copy {
        copy.add(&newest);
    }
    let more = false;
    Ok(chunk(id, Page { more, ..newest }))
}

/// The lines that end at `before` as far as they are here, up to `max` bytes.
fn here(copy: Option<&Copy>, before: u64, max: u64) -> Option<Page> {
    let copy = copy?;
    let (start, lines) = copy.before(before, max)?;
    Some(Page {
        len: copy.end().unwrap_or(before),
        start,
        end: before,
        more: start > 0,
        lines,
        ..Page::default()
    })
}

/// What was written from `from` on. When that is far more than a page, only
/// the newest page: then `start` is after `from`, and what is between comes
/// with [`older`].
pub fn after(copy: Option<&Copy>, id: &str, from: u64, fetch: &mut Fetch) -> Result<Chunk, String> {
    catch_up(copy, from, fetch).map(|page| chunk(id, page))
}

/// The pages from `from` on, one after another, as one. When one of them does
/// not come, those before it, with `more`.
fn catch_up(copy: Option<&Copy>, from: u64, fetch: &mut Fetch) -> Result<Page, String> {
    let mut got = fetch(Place::After(from))?;
    if got.reset {
        start_anew(copy, &got);
        got.more = false;
        return Ok(got);
    }
    let keep = |page: &Page| {
        if let Some(copy) = copy {
            copy.add(page);
        }
    };
    keep(&got);
    while got.more {
        let far = got.len.saturating_sub(got.end) > FAR;
        let place = if far {
            Place::Newest
        } else {
            Place::After(got.end)
        };
        let next = match fetch(place) {
            Ok(next) => next,
            Err(_) if got.end > from => break,
            Err(err) => return Err(err),
        };
        if next.reset {
            start_anew(copy, &next);
            return Ok(Page {
                more: false,
                ..next
            });
        }
        keep(&next);
        if next.start > got.end {
            return Ok(Page {
                more: false,
                ..next
            });
        }
        let nothing = next.end <= got.end;
        let end = got.end;
        got.lines
            .extend(next.lines.into_iter().filter(|l| l.o >= end));
        got.loose |= next.loose;
        got.end = next.end.max(end);
        got.len = next.len;
        got.more = !far && !nothing && next.more;
    }
    Ok(got)
}

/// Whole lines that end at `before`: up to `max` bytes of them when they are
/// here, else one page. `start == 0` in the answer means the transcript's
/// beginning.
pub fn older(
    copy: Option<&Copy>,
    id: &str,
    before: u64,
    max: u64,
    fetch: &mut Fetch,
) -> Result<Chunk, String> {
    if before == 0 {
        return Ok(chunk(id, Page::default()));
    }
    if let Some(page) = here(copy, before, max) {
        return Ok(chunk(id, page));
    }
    let page = fetch(Place::Before(before))?;
    if page.reset {
        start_anew(copy, &page);
    } else if page.end != before {
        return Err(mismatch());
    } else if let Some(copy) = copy {
        copy.add(&page);
    }
    Ok(chunk(id, page))
}

fn mismatch() -> String {
    "older messages do not line up with the transcript; open the chat again".into()
}

/// Reads as `deck.transcript.read` does: `(from, tail)`.
pub type ReadOld<'a> = dyn FnMut(Option<u64>, Option<u64>) -> Result<Chunk, String> + 'a;

/// A page out of `deck.transcript.read`, for a server without
/// `deck.transcript.page` and for the files of this machine. It can be told
/// where to begin but not where to end: an older page brings everything after
/// it too, up to 4 MB, so that one is asked for as large as the caller wants
/// it (`max`).
pub fn page_of_read(place: Place, max: u64, read: &mut ReadOld) -> Result<Page, String> {
    match place {
        Place::Newest => newest_of_read(read),
        Place::After(from) => {
            let len = read(Some(u64::MAX), None)?.len;
            if len < from {
                return newest_of_read(read).map(|page| Page {
                    reset: true,
                    ..page
                });
            }
            // Too much to ask for: the caller takes the newest page then.
            let more = len - from > FAR;
            if more || len == from {
                let (start, end) = (from, from);
                return Ok(Page {
                    len,
                    start,
                    end,
                    more,
                    ..Page::default()
                });
            }
            let c = read(Some(from), None)?;
            let another = c.start != from || c.lines.first().is_some_and(|l| !l.starts_with('{'));
            if another {
                return newest_of_read(read).map(|page| Page {
                    reset: true,
                    ..page
                });
            }
            Ok(page_of(c.path, c.len, c.start, c.end, c.lines))
        }
        Place::Before(before) => before_of_read(before, max, read),
    }
}

/// Lines that fill `start..end`; `loose` when they do not.
fn page_of(path: String, len: u64, start: u64, end: u64, lines: Vec<String>) -> Page {
    let mut o = start;
    let lines: Vec<Line> = lines
        .into_iter()
        .map(|t| {
            let n = t.len() as u64 + 1;
            o += n;
            Line {
                o: o - n,
                n,
                t: Some(t),
            }
        })
        .collect();
    Page {
        path,
        len,
        start,
        end,
        loose: o != end,
        lines,
        ..Page::default()
    }
}

fn newest_of_read(read: &mut ReadOld) -> Result<Page, String> {
    // The server's own tail read counts its offsets in decoded text (see
    // [`whole_lines`]), so ask for the length, then read from an offset.
    let probe = read(Some(u64::MAX), None)?;
    let len = probe.len;
    if len == 0 {
        return Ok(page_of(probe.path, 0, 0, 0, Vec::new()));
    }
    let mut want = PIECE;
    loop {
        let from = len.saturating_sub(want);
        let c = read(Some(from), None)?;
        let Some((start, end, lines)) = whole_lines(&c, from) else {
            // Not plain JSON lines: show what the server says, keep no copy.
            let c = read(None, Some(PIECE))?;
            let page = page_of(c.path, c.len, c.start, c.end, c.lines);
            return Ok(Page {
                loose: true,
                ..page
            });
        };
        if lines.is_empty() && from > 0 && want < MAX_CHUNK {
            want *= 2;
            continue;
        }
        return Ok(page_of(c.path, c.len, start, end, lines));
    }
}

fn before_of_read(before: u64, max: u64, read: &mut ReadOld) -> Result<Page, String> {
    let mut want = max.clamp(PIECE, MAX_CHUNK);
    loop {
        let from = before.saturating_sub(want);
        let c = read(Some(from), None)?;
        let (start, end, lines) = whole_lines(&c, from).ok_or_else(mismatch)?;
        let mut page = page_of(c.path, c.len, start, end, lines);
        // One line must end exactly there.
        page.lines.retain(|l| l.o < before);
        let ends = page.lines.last().map_or(start, |l| l.o + l.n);
        if end < before || (ends != before && start < before) {
            return Err(mismatch());
        }
        if page.lines.is_empty() {
            if want >= MAX_CHUNK || from == 0 {
                return Err("a single message is over 4 MB; older messages cannot be shown".into());
            }
            want = (want * 2).min(MAX_CHUNK);
            continue;
        }
        page.end = before;
        page.more = page.start > 0;
        return Ok(page);
    }
}

/// Bytes a line takes in the file (`\n`-terminated).
fn line_bytes(lines: &[String]) -> u64 {
    lines.iter().map(|l| l.len() as u64 + 1).sum()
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

/// Remove the copies of earlier versions in Deck's cache folder, those not
/// written for [`KEEP_DAYS`], and the oldest ones above [`KEEP_BYTES`] (run
/// once, off the UI thread).
pub fn prune(cache_dir: &Path) {
    let _ = fs::remove_dir_all(cache_dir.join(OLD_FOLDER));
    prune_to(&cache_dir.join(FOLDER), KEEP_BYTES);
}

fn prune_to(root: &Path, most: u64) {
    let old = SystemTime::now()
        .checked_sub(Duration::from_secs(KEEP_DAYS * 24 * 3600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let inside = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = inside(root)
        .flat_map(|server| inside(&server.path()))
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), f.path()))
        })
        .collect();
    files.sort_by_key(|(written, ..)| std::cmp::Reverse(*written));
    let mut total = 0;
    for (written, size, path) in files {
        total += size;
        let lock = path.with_extension("lock");
        // (A lock goes when its copy is gone.)
        if written >= old && total <= most || path == lock && path.with_extension("pages").exists()
        {
            continue;
        }
        // (An index without its lines, or the other way round, is no copy.)
        if let Some(_writer) = lock_file(&lock) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "7f0cff8f-729c-4907-b694-6f5ace18360e";

    /// A server's file, and what it was asked for.
    struct Server {
        text: String,
        /// How much one page takes.
        page: usize,
        asked: Vec<Place>,
        sent: usize,
    }

    impl Server {
        fn new(text: String, page: usize) -> Server {
            Server {
                text,
                page,
                asked: Vec::new(),
                sent: 0,
            }
        }

        fn all(&self) -> Vec<Line> {
            let mut o = 0;
            let whole = self.text.split_inclusive('\n');
            whole
                .filter(|l| l.ends_with('\n'))
                .map(|l| {
                    let n = l.len() as u64;
                    o += n;
                    Line {
                        o: o - n,
                        n,
                        t: Some(l.trim_end().to_string()),
                    }
                })
                .collect()
        }

        /// As `deck.transcript.page`.
        fn page(&mut self, place: Place) -> Result<Page, String> {
            self.asked.push(place);
            let all = self.all();
            let last = all.last().map_or(0, |l| l.o + l.n);
            let begins = |p: u64| p == last || all.iter().any(|l| l.o == p);
            let reset = match place {
                Place::Newest => false,
                Place::Before(p) | Place::After(p) => !begins(p),
            };
            let place = if reset { Place::Newest } else { place };
            let mut lines: Vec<Line> = Vec::new();
            let mut size = 0;
            let mut fits = |l: &&Line| {
                size += l.size() as usize;
                size <= self.page || size == l.size() as usize
            };
            let (start, end, more) = match place {
                Place::After(p) => {
                    let from = all.iter().filter(|l| l.o >= p);
                    lines.extend(from.take_while(|l| fits(l)).cloned());
                    let end = lines.last().map_or(p, |l| l.o + l.n);
                    (p, end, end < last)
                }
                _ => {
                    let end = match place {
                        Place::Before(p) => p,
                        _ => last,
                    };
                    let upto = all.iter().rev().filter(|l| l.o < end);
                    lines.extend(upto.take_while(|l| fits(l)).cloned());
                    lines.reverse();
                    let start = lines.first().map_or(end, |l| l.o);
                    (start, end, start > 0)
                }
            };
            self.sent += lines.iter().map(|l| l.size() as usize).sum::<usize>();
            Ok(Page {
                len: self.text.len() as u64,
                start,
                end,
                more,
                reset,
                lines,
                ..Page::default()
            })
        }

        /// As `deck.transcript.read`.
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
                let cut = text.find('\n').map_or(text.len(), |i| i + 1);
                start += cut as u64;
                text = text.split_off(cut);
            }
            let complete = text.rfind('\n').map_or(0, |i| i + 1);
            let body = &text[..complete];
            self.sent += body.len();
            Ok(Chunk {
                session_id: ID.into(),
                path: "p".into(),
                start,
                end: start + body.len() as u64,
                len,
                more: false,
                reset: false,
                stale: false,
                lines: body
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .collect(),
            })
        }
    }

    fn lines(n: usize) -> String {
        (0..n)
            .map(|i| format!("{{\"n\":{i},\"t\":\"привет {i}\"}}\n"))
            .collect()
    }

    /// `n` lines of 1000 bytes.
    fn long_lines(n: usize) -> String {
        (0..n).map(|i| format!("{{\"n\":{i:0993}}}\n")).collect()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-tc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn copy(root: &Path) -> Copy {
        Copy::new(root, Some("node-a"), ID).unwrap()
    }

    /// A chat is opened: what is here, then what is new, joined as the view
    /// does it.
    fn open(copy: &Copy, srv: &mut Server, max: u64) -> Chunk {
        let mut c = tail(Some(copy), ID, max, &mut |p| srv.page(p)).unwrap();
        if c.stale {
            let new = after(Some(copy), ID, c.end, &mut |p| srv.page(p)).unwrap();
            assert!(!new.stale);
            if new.reset || new.start > c.end {
                return new;
            }
            c.end = new.end;
            c.lines.extend(new.lines);
        }
        c
    }

    /// From `chunk` up to the start of the file, each piece joined to the next.
    fn walk(copy: Option<&Copy>, srv: &mut Server, first: Chunk, max: u64) -> Vec<String> {
        let mut before = first.start;
        let mut all = first.lines;
        while before > 0 {
            let c = older(copy, ID, before, max, &mut |p| srv.page(p)).unwrap();
            assert_eq!(c.end, before);
            assert!(c.start < before && !c.reset);
            all.splice(0..0, c.lines);
            before = c.start;
        }
        all
    }

    fn texts(srv: &Server) -> Vec<String> {
        srv.text.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_page_of_the_server_is_understood() {
        let page: Page = serde_json::from_str(
            r#"{"session_id":"s","path":"/p","len":900,"start":10,"end":800,"more":true,
                "lines":[{"o":10,"n":20,"t":"{\"a\":1}"},{"o":30,"n":770,"elided":true}]}"#,
        )
        .unwrap();
        let c = chunk(ID, page);
        assert_eq!((c.start, c.end, c.more, c.reset), (10, 800, true, false));
        assert_eq!(c.lines[0], "{\"a\":1}");
        let stub: serde_json::Value = serde_json::from_str(&c.lines[1]).unwrap();
        assert_eq!(
            stub,
            json!({ "deck_elided": { "offset": 30, "bytes": 770, "kind": "line" } })
        );
    }

    #[test]
    fn reopening_reads_only_whats_new_and_older_walks_to_the_start() {
        let root = tmp("walk");
        let copy = copy(&root);
        let mut srv = Server::new(lines(400), 1500);
        let first = tail(Some(&copy), ID, 4000, &mut |p| srv.page(p)).unwrap();
        assert!(first.start > 0 && !first.lines.is_empty());
        assert_eq!(srv.asked, [Place::Newest]);

        // More is written; opening again fetches just that.
        srv.text.push_str("{\"n\":\"new\"}\n");
        srv.sent = 0;
        let again = open(&copy, &mut srv, 4000);
        assert_eq!(srv.sent, "{\"n\":\"new\"}".len());
        assert_eq!(
            (again.start, again.end),
            (first.start, srv.text.len() as u64)
        );
        assert_eq!(again.lines.last().unwrap(), "{\"n\":\"new\"}");

        // Older history down to byte 0, every line once and in order.
        let start = again.start;
        let all = walk(Some(&copy), &mut srv, again, 1500);
        assert_eq!(all, texts(&srv));

        // The copy now holds everything: the same walk needs no server.
        srv.asked.clear();
        let whole = older(Some(&copy), ID, start, u64::MAX, &mut |p| srv.page(p)).unwrap();
        assert_eq!((whole.start, whole.more), (0, false));
        assert!(srv.asked.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_here_needs_no_server() {
        let root = tmp("offline");
        let copy = copy(&root);
        let mut away = |_| Err("not reachable".to_string());
        assert!(tail(Some(&copy), ID, FAR, &mut away).is_err());
        let mut srv = Server::new(long_lines(100), 50_000);
        let first = tail(Some(&copy), ID, FAR, &mut |p| srv.page(p)).unwrap();
        assert!(!first.stale);

        let mut nobody = |p| panic!("{p:?} was asked for");
        let c = tail(Some(&copy), ID, 9_990, &mut nobody).unwrap();
        assert!(c.stale && !c.more && !c.reset);
        assert_eq!((c.start, c.end, c.len), (90_000, 100_000, 100_000));
        assert_eq!(c.lines, texts(&srv)[90..]);
        let up = older(Some(&copy), ID, c.start, FAR, &mut nobody).unwrap();
        assert_eq!((up.start, up.end, up.stale), (50_000, 90_000, false));
        // Only what is not here is missing.
        assert!(older(Some(&copy), ID, up.start, FAR, &mut away).is_err());
        assert!(after(Some(&copy), ID, c.end, &mut away).is_err());

        // The server is back, with another file.
        srv.text = lines(3);
        let c = open(&copy, &mut srv, FAR);
        assert!(c.reset);
        assert_eq!(c.lines, texts(&srv));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_little_behind_reads_page_after_page() {
        let root = tmp("behind");
        let copy = copy(&root);
        let mut srv = Server::new(long_lines(10), 100_000);
        let first = tail(Some(&copy), ID, FAR, &mut |p| srv.page(p)).unwrap();
        srv.text = long_lines(500);
        srv.asked.clear();
        let more = after(Some(&copy), ID, first.end, &mut |p| srv.page(p)).unwrap();
        assert_eq!((more.start, more.end), (first.end, srv.text.len() as u64));
        assert_eq!(more.lines.len(), 490);
        assert!(!more.more);
        assert_eq!(srv.asked.len(), 5);
        assert!(srv.asked.iter().all(|p| matches!(p, Place::After(_))));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn far_behind_gets_the_newest_page_and_the_hole_is_filled_from_above() {
        let root = tmp("far");
        let copy = copy(&root);
        let mut srv = Server::new(long_lines(100), 50_000);
        let first = tail(Some(&copy), ID, 20_000, &mut |p| srv.page(p)).unwrap();
        srv.text = long_lines(3000);
        srv.asked.clear();
        let c = after(Some(&copy), ID, first.end, &mut |p| srv.page(p)).unwrap();
        assert_eq!(srv.asked, [Place::After(first.end), Place::Newest]);
        // The hole can be seen, and only what is after it is given.
        assert!(c.start > first.end && !c.reset);
        assert_eq!(c.end, srv.text.len() as u64);
        assert_eq!(c.lines.len(), 50);
        // Opened again it is still there: nothing before it is shown as if
        // it came right before.
        let again = tail(Some(&copy), ID, FAR, &mut |p| srv.page(p)).unwrap();
        assert_eq!(again.start, c.start);
        let all = walk(Some(&copy), &mut srv, c, FAR);
        assert_eq!(all, texts(&srv));
        let whole = tail(Some(&copy), ID, u64::MAX, &mut |p| srv.page(p)).unwrap();
        assert_eq!((whole.start, whole.lines.len()), (0, 3000));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn another_file_drops_the_copy_and_says_so() {
        let root = tmp("rewrite");
        let copy = copy(&root);
        let mut srv = Server::new(lines(50), 100_000);
        let first = tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
        srv.text = lines(3);
        let c = after(Some(&copy), ID, first.end, &mut |p| srv.page(p)).unwrap();
        assert!(c.reset);
        assert_eq!((c.start, c.lines.len()), (0, 3));
        let c = tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
        assert!(!c.reset);
        assert_eq!(c.lines, texts(&srv));
        // No transcript any more.
        srv.text.clear();
        let c = after(Some(&copy), ID, c.end, &mut |p| srv.page(p)).unwrap();
        assert!(c.reset && c.lines.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_that_does_not_come_leaves_those_before_it() {
        let mut srv = Server::new(long_lines(300), 100_000);
        let mut calls = 0;
        let c = after(None, ID, 0, &mut |p| {
            calls += 1;
            if calls == 3 {
                return Err("timed out".into());
            }
            srv.page(p)
        })
        .unwrap();
        assert!(c.more);
        assert_eq!((c.start, c.end, c.lines.len()), (0, 200_000, 200));
        assert!(after(None, ID, 0, &mut |_| Err("timed out".into())).is_err());
    }

    /// The lock is not held while the server is asked: another reader of the
    /// same session goes on meanwhile, and both keep what they got.
    #[test]
    fn a_slow_server_holds_nobody() {
        let root = tmp("lock");
        let text = long_lines(300);
        let (inside, came) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let slow = {
            let (root, text) = (root.clone(), text.clone());
            std::thread::spawn(move || {
                let mut srv = Server::new(text, 50_000);
                older(Some(&copy(&root)), ID, 100_000, 1, &mut |p| {
                    inside.send(()).unwrap();
                    wait.recv().unwrap();
                    srv.page(p)
                })
                .unwrap()
            })
        };
        came.recv().unwrap();
        let mut srv = Server::new(text, 50_000);
        let c = tail(Some(&copy(&root)), ID, 1, &mut |p| srv.page(p)).unwrap();
        assert_eq!(c.end, 300_000);
        go.send(()).unwrap();
        assert_eq!(slow.join().unwrap().start, 50_000);
        let parts = copy(&root).parts().unwrap().unwrap();
        let ranges: Vec<_> = parts.iter().map(|p| (p.start, p.end)).collect();
        assert_eq!(ranges, [(50_000, 100_000), (250_000, 300_000)]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_copy_is_read_anew() {
        let root = tmp("broken");
        let copy = copy(&root);
        let mut srv = Server::new(lines(50), 100_000);
        for spoil in [&copy.data, &copy.index] {
            tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
            fs::write(spoil, "nonsense").unwrap();
            let c = tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
            assert!(!c.stale);
            assert_eq!(c.lines, texts(&srv));
        }
        // Lines without an index, as a crash between the two leaves them.
        fs::remove_file(&copy.index).unwrap();
        for _ in 0..2 {
            let c = tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
            assert_eq!(c.lines, texts(&srv));
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_that_cannot_be_written_costs_only_itself() {
        let root = tmp("unwritten");
        let copy = copy(&root);
        let mut srv = Server::new(long_lines(20), 5000);
        let first = open(&copy, &mut srv, 5000);
        // (A folder in its place: the index cannot be replaced.)
        let blocked = copy.index.with_extension("json.tmp");
        fs::create_dir(&blocked).unwrap();
        let mut read =
            |copy: &Copy| older(Some(copy), ID, first.start, 5000, &mut |p| srv.page(p)).unwrap();
        let size = || fs::metadata(&copy.data).unwrap().len();
        let was = size();
        let page = read(&copy);
        assert_eq!(size(), was, "nothing is left of what no index knows");
        assert_eq!(copy.end(), Some(first.end), "what was here is still here");
        assert_eq!(copy.parts().unwrap().unwrap()[0].start, first.start);
        fs::remove_dir(&blocked).unwrap();
        assert_eq!(read(&copy).lines, page.lines);
        assert_eq!(copy.parts().unwrap().unwrap()[0].start, page.start);
        let _ = fs::remove_dir_all(&root);
    }

    /// Two Decks: one that finds the other writing shows everything all the
    /// same, and changes nothing.
    #[test]
    fn a_deck_without_the_lock_reads_and_does_not_write() {
        let root = tmp("two");
        let copy = copy(&root);
        let mut srv = Server::new(lines(50), 100_000);
        tail(Some(&copy), ID, 100_000, &mut |p| srv.page(p)).unwrap();
        let files = || {
            (
                fs::read(&copy.data).unwrap(),
                fs::read(&copy.index).unwrap(),
            )
        };
        let before = files();
        let other = copy.writer().unwrap();
        srv.text.push_str("{\"n\":\"new\"}\n");
        srv.asked.clear();
        for _ in 0..2 {
            assert_eq!(open(&copy, &mut srv, 100_000).lines, texts(&srv));
        }
        assert!(srv.asked.iter().all(|p| matches!(p, Place::After(_))));
        copy.forget();
        assert_eq!(files(), before);
        drop(other);
        open(&copy, &mut srv, 100_000);
        assert!(files().0.len() > before.0.len());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lines_that_are_not_of_their_range_drop_the_copy() {
        let line = |o, n| Line {
            o,
            n,
            t: Some("{}".into()),
        };
        for (name, lines) in [
            ("early", [line(90, 10), line(100, 100)]),
            ("over", [line(100, 60), line(150, 50)]),
            ("late", [line(100, 50), line(150, 60)]),
            ("order", [line(150, 50), line(100, 50)]),
        ] {
            let root = tmp(name);
            let copy = copy(&root);
            drop(copy.writer().unwrap());
            let text: String = lines
                .iter()
                .map(|l| serde_json::to_string(l).unwrap() + "\n")
                .collect();
            let part = Part {
                start: 100,
                end: 200,
                at: 0,
                size: text.len() as u64,
            };
            fs::write(&copy.data, text).unwrap();
            fs::write(&copy.index, serde_json::to_vec(&[part]).unwrap()).unwrap();
            assert_eq!(copy.end(), Some(200));
            assert!(copy.before(200, u64::MAX).is_none(), "{name}");
            assert!(!copy.data.exists() && copy.end().is_none(), "{name}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn pages_out_of_reads_have_the_same_lines() {
        // Offsets that land inside two-byte letters and emoji.
        let text: String = (0..30_000)
            .map(|i| format!("{{\"n\":{i},\"t\":\"ёжик 🦔 {}\"}}\n", "ж".repeat(i % 7)))
            .collect();
        for max in [1, PIECE + 1, PIECE + 2, 3 * PIECE] {
            let root = tmp(&format!("read{max}"));
            let copy = copy(&root);
            for copy in [Some(&copy), None] {
                let mut srv = Server::new(text.clone(), 0);
                let mut fetch = |p| page_of_read(p, max, &mut |f, t| srv.read(f, t));
                let first = tail(copy, ID, 1000, &mut fetch).unwrap();
                assert_eq!(first.end, text.len() as u64);
                let mut before = first.start;
                let mut all = first.lines;
                while before > 0 {
                    let c = older(copy, ID, before, max, &mut fetch).unwrap();
                    assert_eq!(c.end, before);
                    all.splice(0..0, c.lines);
                    before = c.start;
                }
                assert!(all.iter().eq(text.lines()), "max {max}");
            }
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn reads_of_an_older_server_are_small() {
        let root = tmp("small");
        let copy = copy(&root);
        let mut srv = Server::new(long_lines(3000), 0);
        let fetch = |srv: &mut Server, p| page_of_read(p, 1, &mut |f, t| srv.read(f, t));
        let first = tail(Some(&copy), ID, FAR, &mut |p| fetch(&mut srv, p)).unwrap();
        assert!(srv.sent as u64 <= PIECE);
        // Nothing new, a little, far too much.
        srv.sent = 0;
        let none = after(Some(&copy), ID, first.end, &mut |p| fetch(&mut srv, p)).unwrap();
        assert!(none.lines.is_empty() && !none.reset);
        assert_eq!((none.start, none.end), (first.end, first.end));
        srv.text.push_str("{\"x\":1}\n");
        let one = after(Some(&copy), ID, first.end, &mut |p| fetch(&mut srv, p)).unwrap();
        assert_eq!(one.lines, ["{\"x\":1}"]);
        assert!(srv.sent < 100);
        srv.text.push_str(&long_lines(2000));
        let c = after(Some(&copy), ID, one.end, &mut |p| fetch(&mut srv, p)).unwrap();
        assert!(c.start > one.end && !c.reset);
        assert!(srv.sent as u64 <= PIECE + 100);
        // Shorter than it was.
        srv.text = lines(3);
        let c = after(Some(&copy), ID, c.end, &mut |p| fetch(&mut srv, p)).unwrap();
        assert!(c.reset);
        assert_eq!(c.lines, texts(&srv));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_line_widens_the_step_of_a_read() {
        let big = format!("{{\"img\":\"{}\"}}\n", "A".repeat(PIECE as usize * 3));
        let mut srv = Server::new(format!("{}{big}{}", lines(5), lines(5)), 0);
        let mut fetch = |p| page_of_read(p, 1, &mut |f, t| srv.read(f, t));
        let first = tail(None, ID, 1, &mut fetch).unwrap();
        let mut seen = first.lines.len();
        let mut before = first.start;
        while before > 0 {
            let c = older(None, ID, before, 1, &mut fetch).unwrap();
            seen += c.lines.len();
            before = c.start;
        }
        assert_eq!(seen, 11);
    }

    #[test]
    fn old_copies_go_and_the_newest_stay() {
        let cache = tmp("prune");
        fs::create_dir_all(cache.join(OLD_FOLDER).join("node-a")).unwrap();
        let dir = cache.join(FOLDER).join("node-a");
        fs::create_dir_all(&dir).unwrap();
        prune(&cache);
        assert!(!cache.join(OLD_FOLDER).exists());
        let now = SystemTime::now();
        for (name, days) in [("a", 0), ("b", 1), ("c", 2), ("d", KEEP_DAYS + 1)] {
            let file = File::create(dir.join(name)).unwrap();
            file.set_len(100).unwrap();
            file.set_modified(now - Duration::from_secs(days * 24 * 3600))
                .unwrap();
        }
        let kept = |f: &fs::DirEntry| f.path().extension().is_none_or(|e| e != "lock");
        let left = || {
            let files = fs::read_dir(&dir).unwrap().flatten();
            files.filter(kept).count()
        };
        prune_to(&cache.join(FOLDER), 1000);
        assert_eq!(left(), 3);
        prune_to(&cache.join(FOLDER), 200);
        assert_eq!(left(), 2);
        assert!(dir.join("a").exists() && dir.join("b").exists());
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn server_dirs_are_safe() {
        assert!(server_dir(Some("../..")).starts_with("_____-"));
        assert_ne!(server_dir(Some("a/b")), server_dir(Some("a_b")));
        assert!(server_dir(None).starts_with("local-"));
        assert!(Copy::new(Path::new("x"), None, "../../etc/passwd").is_none());
    }
}
