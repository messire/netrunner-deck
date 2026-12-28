//! A conversation's transcript in pieces that a slow link can carry
//! (docs/adr/0017-node-sync.md): pages of whole lines with their places in
//! the file, the long strings those leave out, and which answers came after
//! a known one. deck-server finds the file and speaks the protocol
//! (`api/transcript/pages.rs`).

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use serde_json::{json, Value};

use crate::{said, Reply};

/// The most that one line of a page, or the text of one part, takes in a
/// reply, as it is written there. The same for every page, whatever size it
/// is asked for: so a part is found by the same rule. What is left of the 256
/// KB of a reply is for the envelope.
pub const MAX_ENTRY: usize = 240 * 1024;
/// A longer string always stays out of a page.
const ELIDE: usize = 32 * 1024;
/// So many characters of such a text are given all the same: what a service
/// message is about stands at its begin.
const HEAD: usize = 512;
/// From a line that is still too long shorter ones go too, down to this.
const ELIDE_MIN: usize = 256;
/// At least what stands for a string that was left out takes in a reply.
const STUB: usize = 120;
/// The same for the fields of a line without its text.
const FIELDS: usize = 64;
/// How much is read at once when going backwards.
const BLOCK: u64 = 128 * 1024;
/// How much of the file one page reads, once it has a line.
const MAX_READ: u64 = 4 * 1024 * 1024;
/// At most this many answers at once.
const MAX_REPLIES: usize = 200;
/// How far back a known answer is looked for.
const MAX_BACK: u64 = 64 * 1024 * 1024;
/// How much [`all_replies`] reads, and how much its answers take, before the
/// other sessions are left for another call.
const MAX_SEARCH: u64 = 256 * 1024 * 1024;
const MAX_ANSWERS: usize = 160 * 1024;
/// So many strings and lines are remembered as left out of a page.
const VERIFIED: usize = 64;

/// The lines of a file from `end` (where a line begins) back to its start.
struct Back<'a, F> {
    file: &'a mut F,
    /// `buf` is the file from here on, up to the last line given.
    at: u64,
    buf: Vec<u8>,
    read: u64,
}

impl<'a, F: Read + Seek> Back<'a, F> {
    fn new(file: &'a mut F, end: u64) -> Back<'a, F> {
        Back {
            file,
            at: end,
            buf: Vec::new(),
            read: 0,
        }
    }

    /// The line before, with its line end, and where it begins.
    fn next(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        loop {
            let body = self.buf.len().saturating_sub(1);
            let cut = match self.buf[..body].iter().rposition(|&b| b == b'\n') {
                Some(i) => i + 1,
                None if self.at == 0 && self.buf.is_empty() => return Ok(None),
                None if self.at == 0 => 0,
                None => {
                    // Twice as much each time: a line of many MB is not copied per block.
                    let more = BLOCK.max(self.buf.len() as u64).min(self.at);
                    self.file.seek(SeekFrom::Start(self.at - more))?;
                    let mut longer = Vec::with_capacity(more as usize + self.buf.len());
                    longer.resize(more as usize, 0);
                    self.file.read_exact(&mut longer)?;
                    longer.append(&mut self.buf);
                    self.buf = longer;
                    self.at -= more;
                    self.read += more;
                    continue;
                }
            };
            return Ok(Some((self.at + cut as u64, self.buf.split_off(cut))));
        }
    }
}

/// Where the line that holds byte `pos` begins: after the last line end
/// before it. For the file's length that is the end of its last whole line.
fn line_start<F: Read + Seek>(file: &mut F, pos: u64) -> io::Result<u64> {
    let mut hi = pos;
    let mut buf = Vec::new();
    while hi > 0 {
        let lo = hi.saturating_sub(BLOCK);
        buf.resize((hi - lo) as usize, 0);
        file.seek(SeekFrom::Start(lo))?;
        file.read_exact(&mut buf)?;
        if let Some(i) = buf.iter().rposition(|&b| b == b'\n') {
            return Ok(lo + i as u64 + 1);
        }
        hi = lo;
    }
    Ok(0)
}

fn begins_line<F: Read + Seek>(file: &mut F, pos: u64) -> io::Result<bool> {
    if pos == 0 {
        return Ok(true);
    }
    let mut byte = [0];
    file.seek(SeekFrom::Start(pos - 1))?;
    file.read_exact(&mut byte)?;
    Ok(byte[0] == b'\n')
}

/// The strings of a line that may be left out, quotes included. Not the names of fields: without
/// them the line would be no JSON.
fn strings(line: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(open) = line[i..].iter().position(|&b| b == b'"') {
        let start = i + open;
        let mut end = start + 1;
        while end < line.len() && line[end] != b'"' {
            end += if line[end] == b'\\' { 2 } else { 1 };
        }
        if end >= line.len() {
            break; // Not JSON.
        }
        i = end + 1;
        let next = line[i..].iter().find(|b| !b.is_ascii_whitespace());
        if i - start > ELIDE_MIN && next != Some(&b':') {
            found.push(start..i);
        }
    }
    found
}

/// How long these bytes of a line are inside a JSON string.
fn wire(raw: &[u8]) -> usize {
    let one = |b: u8| match b {
        b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 8 | 12 => 2,
        0..=0x1f => 6,
        _ => 1,
    };
    raw.utf8_chunks()
        .map(|c| {
            // (What is no UTF-8 becomes one U+FFFD.)
            let bad = if c.invalid().is_empty() { 0 } else { 3 };
            c.valid().bytes().map(one).sum::<usize>() + bad
        })
        .sum()
}

/// The strings that a page leaves out of a line, in their order, and how much
/// room is left then; `None` when
/// the line is too long even without them, and stays out as a whole. The
/// line alone decides, so that [`part`] finds the same.
fn elided(line: &[u8]) -> Option<(Vec<Range<usize>>, usize)> {
    let mut left = FIELDS + wire(line);
    let mut found: Vec<(usize, Range<usize>)> = strings(line)
        .into_iter()
        .map(|s| (wire(&line[s.clone()]), s))
        .collect();
    // The longest first (of equal ones, the first).
    found.sort_by_key(|(size, s)| (s.len() <= ELIDE, std::cmp::Reverse(*size)));
    let mut out = Vec::new();
    for (size, s) in found {
        if s.len() <= ELIDE && left <= MAX_ENTRY {
            break;
        }
        left = left + STUB - size;
        out.push(s);
    }
    out.sort_by_key(|s| s.start);
    MAX_ENTRY.checked_sub(left).map(|room| (out, room))
}

/// A picture is known by how its data begins, wherever its type is written.
fn kind_of(token: &[u8]) -> &'static str {
    let starts: [&[u8]; 5] = [b"iVBORw0KGgo", b"/9j/", b"R0lGOD", b"UklGR", b"data:image/"];
    if starts.iter().any(|s| token[1..].starts_with(s)) {
        "image"
    } else {
        "text"
    }
}

/// How a text that was left out begins, as a field of its stub. Not of a
/// picture, nor of a shorter string that only made its line too long.
fn head_of(token: &[u8]) -> Option<String> {
    if token.len() <= ELIDE || kind_of(token) == "image" {
        return None;
    }
    // (No character is written with more than 12 bytes.)
    let (text, _) = slice(&token[1..token.len() - 1], HEAD * 12, true);
    let head: String = text.chars().take(HEAD).collect();
    Some(format!(",\"head\":{}", json!(head)))
}

/// One line of a page, as JSON; `None` for an empty one.
fn entry(offset: u64, line: &[u8]) -> Option<String> {
    let body = line.trim_ascii_end();
    if body.is_empty() {
        return None;
    }
    let Some((tokens, mut room)) = elided(body) else {
        return Some(json!({ "o": offset, "n": line.len(), "elided": true }).to_string());
    };
    let mut text = Vec::new();
    let mut done = 0;
    for token in tokens {
        text.extend_from_slice(&body[done..token.start]);
        let stub = json!({ "deck_elided": {
            "offset": offset + token.start as u64,
            "bytes": token.len(),
            "kind": kind_of(&body[token.clone()]),
        }});
        let mut stub = stub.to_string();
        // Heads only take what is left: they change nothing about which
        // strings go.
        let head = head_of(&body[token.clone()]).map(|h| (wire(h.as_bytes()), h));
        if let Some((size, head)) = head.filter(|(size, _)| *size <= room) {
            room -= size;
            stub.insert_str(stub.len() - 2, &head);
        }
        text.extend_from_slice(stub.as_bytes());
        done = token.end;
    }
    text.extend_from_slice(&body[done..]);
    let text = String::from_utf8_lossy(&text);
    Some(json!({ "o": offset, "n": line.len(), "t": text }).to_string())
}

/// What fits into one page. The first line always does, whatever was asked
/// for: it has at most [`MAX_ENTRY`].
struct Room {
    left: usize,
    lines: Vec<String>,
}

impl Room {
    /// Whether the line was taken; an empty one is, and takes nothing.
    fn take(&mut self, offset: u64, line: &[u8]) -> bool {
        let Some(entry) = entry(offset, line) else {
            return true;
        };
        // (With the comma between two.)
        let size = entry.len() + 1;
        if size > self.left && !self.lines.is_empty() {
            return false;
        }
        self.left = self.left.saturating_sub(size);
        self.lines.push(entry);
        true
    }
}

/// Which page is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Newest,
    /// The lines that end here.
    Before(u64),
    /// The lines that begin here.
    After(u64),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Page {
    pub len: u64,
    pub start: u64,
    pub end: u64,
    /// There are more lines in the direction asked for.
    pub more: bool,
    /// The place asked for is none of this file (rewound, replaced): this is
    /// its newest page.
    pub reset: bool,
    /// `{o, n, t}` each, or `{o, n, elided: true}` for a line that is too long
    /// even without its strings; oldest first. JSON already, made to know its
    /// size.
    pub lines: Vec<String>,
}

/// One page of whole lines, which take at most `left` bytes with a comma
/// each; when not even one fits, one of at most [`MAX_ENTRY`] goes alone.
pub fn page<F: Read + Seek>(file: &mut F, place: Place, left: usize) -> io::Result<Page> {
    let len = file.seek(SeekFrom::End(0))?;
    // A line still being written waits for a later page.
    let last = line_start(file, len)?;
    let reset = match place {
        Place::Newest => false,
        Place::Before(p) if p == len => false,
        Place::Before(p) | Place::After(p) => p > len || !begins_line(file, p)?,
    };
    let place = if reset { Place::Newest } else { place };
    let mut room = Room {
        left,
        lines: Vec::new(),
    };
    // Lines of which little is left would else have it read without end.
    let enough = |room: &Room, read: u64| read >= MAX_READ && !room.lines.is_empty();
    let (start, end, more) = if let Place::After(start) = place {
        file.seek(SeekFrom::Start(start))?;
        let mut rest =
            BufReader::with_capacity(BLOCK as usize, file.take(last.saturating_sub(start)));
        let (mut end, mut line) = (start, Vec::new());
        while !enough(&room, end - start) {
            line.clear();
            let n = rest.read_until(b'\n', &mut line)?;
            if n == 0 || !room.take(end, &line) {
                break;
            }
            end += n as u64;
        }
        (start, end, end < last)
    } else {
        let end = match place {
            Place::Before(p) => p.min(last),
            _ => last,
        };
        let mut start = end;
        let mut back = Back::new(file, end);
        while !enough(&room, end - start) {
            match back.next()? {
                Some((at, line)) if room.take(at, &line) => start = at,
                _ => break,
            }
        }
        room.lines.reverse();
        (start, end, start > 0)
    };
    Ok(Page {
        len,
        start,
        end,
        more,
        reset,
        lines: room.lines,
    })
}

/// A piece of a string that a page left out, or of a whole line. Places
/// count bytes as written in the file, of a string without its quotes, of a
/// line without its end. A string's text is decoded, a line's is as it
/// stands there: all pieces together are the value, or the line.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub text: String,
    /// Where the next piece begins.
    pub next: Option<u64>,
    pub total: u64,
}

#[derive(Debug)]
pub enum NoPart {
    /// No page leaves out such a string or line.
    NotElided,
    /// No character begins there.
    Inside,
    Io(io::Error),
}

impl From<io::Error> for NoPart {
    fn from(e: io::Error) -> NoPart {
        NoPart::Io(e)
    }
}

/// Something that a page left out, once found by the page's own rule. The
/// next piece of a picture then costs no second look at its whole line.
struct Verified {
    path: PathBuf,
    offset: u64,
    bytes: u64,
    len: u64,
    changed: Option<SystemTime>,
    edges: Vec<u8>,
    line: bool,
    total: u64,
    /// Where characters are known to begin: where pieces ended.
    cuts: HashSet<u64>,
}

static KNOWN: Mutex<Vec<Verified>> = Mutex::new(Vec::new());

/// Begin and end of a string or line, and what is before it: a file that
/// only grew still has them.
fn edges<F: Read + Seek>(file: &mut F, offset: u64, bytes: u64) -> io::Result<Vec<u8>> {
    let end = offset + bytes;
    let mut found = Vec::new();
    for (lo, hi) in [
        (offset.saturating_sub(64), end.min(offset + 64)),
        (offset.max(end.saturating_sub(64)), end),
    ] {
        file.seek(SeekFrom::Start(lo))?;
        file.by_ref().take(hi - lo).read_to_end(&mut found)?;
    }
    Ok(found)
}

/// A piece from `from` on of the string or line of `bytes` bytes at `offset`,
/// at most [`MAX_ENTRY`] in the reply. Only what a page leaves out is given,
/// found by the same rule: the caller's numbers alone would let it read any
/// bytes of the file.
pub fn part(path: &Path, offset: u64, bytes: u64, from: u64) -> Result<Part, NoPart> {
    let mut file = File::open(path)?;
    let changed = file.metadata()?.modified().ok();
    part_of(&mut file, path, changed, offset, bytes, from)
}

fn part_of<F: Read + Seek>(
    file: &mut F,
    path: &Path,
    changed: Option<SystemTime>,
    offset: u64,
    bytes: u64,
    from: u64,
) -> Result<Part, NoPart> {
    let len = file.seek(SeekFrom::End(0))?;
    if bytes < 2 || offset.checked_add(bytes).is_none_or(|end| end > len) {
        return Err(NoPart::NotElided);
    }
    let edges = edges(file, offset, bytes)?;
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let same = |v: &Verified| v.path == path && v.offset == offset && v.bytes == bytes;
    let before = || {
        let mut known = known();
        let at = known.iter().position(|v| {
            let kept = v.len < len || (v.len == len && v.changed == changed);
            same(v) && kept && v.edges == edges && v.cuts.contains(&from)
        })?;
        // What is used stays the longest.
        let v = known.remove(at);
        let found = (v.line, v.total);
        known.push(v);
        Some(found)
    };
    let (line, total) = match before() {
        Some(found) => found,
        None => {
            let (line, raw) = left_out(file, offset, bytes, len)?;
            let at = usize::try_from(from).map_err(|_| NoPart::Inside)?;
            if !begins_char(&raw, at, !line) {
                return Err(NoPart::Inside);
            }
            let total = raw.len() as u64;
            let mut known = known();
            known.retain(|v| !same(v));
            if known.len() >= VERIFIED {
                known.remove(0);
            }
            known.push(Verified {
                path: path.to_path_buf(),
                offset,
                bytes,
                len,
                changed,
                edges,
                line,
                total,
                cuts: HashSet::from([0, from]),
            });
            (line, total)
        }
    };
    // (A little more than is used, so that no character is cut by the read.)
    let size = (total - from).min(MAX_ENTRY as u64 + 16);
    let mut raw = vec![0; size as usize];
    file.seek(SeekFrom::Start(offset + u64::from(!line) + from))?;
    file.read_exact(&mut raw)?;
    let (text, used) = slice(&raw, MAX_ENTRY, !line);
    let next = from + used as u64;
    if next < total {
        if let Some(v) = known().iter_mut().find(|v| same(v)) {
            v.cuts.insert(next);
        }
    }
    Ok(Part {
        text,
        next: (next < total).then_some(next),
        total,
    })
}

/// What a page leaves out at this place: whether it is a line, and its bytes
/// without quotes or line end.
fn left_out<F: Read + Seek>(
    file: &mut F,
    offset: u64,
    bytes: u64,
    len: u64,
) -> Result<(bool, Vec<u8>), NoPart> {
    let start = line_start(file, offset)?;
    file.seek(SeekFrom::Start(start))?;
    let mut line = Vec::new();
    BufReader::new(file.take(len - start)).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(NoPart::NotElided);
    }
    let body = line.trim_ascii_end();
    match elided(body) {
        None if start == offset && line.len() as u64 == bytes => Ok((true, body.to_vec())),
        None => Err(NoPart::NotElided),
        Some((tokens, _)) => tokens
            .into_iter()
            .find(|t| start + t.start as u64 == offset && t.len() as u64 == bytes)
            .map(|t| (false, body[t.start + 1..t.end - 1].to_vec()))
            .ok_or(NoPart::NotElided),
    }
}

/// Whether a character begins at `from`, or the text ends there.
fn begins_char(raw: &[u8], from: usize, escapes: bool) -> bool {
    let mut at = 0;
    while at < from && at < raw.len() {
        at += char_len(&raw[at..], escapes);
    }
    at == from
}

/// The first characters of `raw` that take at most `limit` bytes, both here
/// and in a reply, and how many bytes of `raw` they are.
fn slice(raw: &[u8], limit: usize, escapes: bool) -> (String, usize) {
    let mut at = 0;
    let mut room = limit;
    let mut text = String::new();
    while at < raw.len() {
        let size = char_len(&raw[at..], escapes);
        let c = &raw[at..at + size];
        let c = if escapes && c[0] == b'\\' {
            let quoted = [b"\"", c, b"\""].concat();
            // (Half of a pair, as cut off texts have it, is no character.)
            serde_json::from_slice(&quoted)
                .unwrap_or("\u{FFFD}".to_string())
                .into()
        } else {
            String::from_utf8_lossy(c)
        };
        let takes = wire(c.as_bytes());
        if at + size > limit || takes > room {
            break;
        }
        room -= takes;
        text.push_str(&c);
        at += size;
    }
    (text, at)
}

/// How many bytes the first character takes, in a JSON string with its
/// escapes.
fn char_len(raw: &[u8], escapes: bool) -> usize {
    let unit = |raw: &[u8]| {
        let hex = raw.strip_prefix(b"\\u")?.get(..4)?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let size = match raw[0] {
        b'\\' if escapes => match unit(raw) {
            Some(0xD800..=0xDBFF) if matches!(unit(&raw[6..]), Some(0xDC00..=0xDFFF)) => 12,
            Some(_) => 6,
            None => 2,
        },
        0..=0x7f => 1,
        _ => {
            let rest = raw[1..].iter().take(3);
            1 + rest.take_while(|&&b| b & 0xC0 == 0x80).count()
        }
    };
    size.min(raw.len())
}

/// What [`replies`] found.
#[derive(Debug, Default, Clone, PartialEq)]
struct Found {
    /// The oldest first.
    replies: Vec<Reply>,
    /// There are further ones after the last given.
    more: bool,
    /// The search ended at its limit: the known one may be further back, and
    /// this is only the newest.
    far: bool,
    /// How much of the file was read.
    read: u64,
}

/// The replies ([`said`]) after `after`, looked for in the lines that begin or
/// end in the last `limit` bytes; without `after`, or when it is not there, only the newest.
fn replies<F: Read + Seek>(file: &mut F, after: Option<&str>, limit: u64) -> io::Result<Found> {
    let len = file.seek(SeekFrom::End(0))?;
    let end = line_start(file, len)?;
    let mut back = Back::new(file, end);
    // From the newest on. Each block of a message is a line of its own, so
    // one is known to call no tool only when all its lines were seen.
    let mut found: Vec<Reply> = Vec::new();
    let mut ids: HashSet<String> = HashSet::new();
    let mut calls: HashSet<String> = HashSet::new();
    let (mut known, mut far, mut searched) = (false, false, 0);
    while let Some((at, line)) = back.next()? {
        if searched > limit {
            far = after.is_some() || ids.is_empty();
            break;
        }
        searched = end - at;
        let Some(v) = std::str::from_utf8(&line)
            .ok()
            .filter(|l| l.contains("\"assistant\""))
            .and_then(|l| serde_json::from_str::<Value>(l).ok())
        else {
            continue;
        };
        let Some(said) = said(&v).filter(|s| !s.id.is_empty()) else {
            continue;
        };
        if after == Some(said.id) {
            known = true;
            break;
        }
        if after.is_none() && !ids.is_empty() && !ids.contains(said.id) {
            break;
        }
        if said.calls {
            ids.remove(said.id);
            calls.insert(said.id.to_string());
        } else if said.text && !calls.contains(said.id) && ids.insert(said.id.to_string()) {
            let at = v["timestamp"].as_str().and_then(crate::loops::unix_ms);
            found.push(Reply {
                id: said.id.to_string(),
                at: at.unwrap_or(0),
            });
        }
    }
    found.retain(|r| ids.contains(&r.id));
    if !known {
        found.truncate(1);
    }
    found.reverse();
    let more = found.len() > MAX_REPLIES;
    found.truncate(MAX_REPLIES);
    Ok(Found {
        replies: found,
        more,
        far,
        read: back.read + (len - end),
    })
}

/// What `deck.agent.replies` answers for these sessions, each with the answer
/// its caller knows: `{sessions: {id: [{id, at}]}, more?: [id], far?: [id],
/// unread?: [id]}`. `find` gives a session's file. The first session is always
/// read, so asking again for the unread ones comes to an end.
pub fn all_replies(
    asked: &[(&str, Option<&str>)],
    find: impl Fn(&str) -> Option<PathBuf>,
) -> Value {
    replies_within(asked, find, MAX_SEARCH, MAX_BACK)
}

fn replies_within(
    asked: &[(&str, Option<&str>)],
    find: impl Fn(&str) -> Option<PathBuf>,
    budget: u64,
    back: u64,
) -> Value {
    let mut sessions = serde_json::Map::new();
    let (mut more, mut far, mut unread) = (Vec::new(), Vec::new(), Vec::new());
    let (mut left, mut size) = (budget, 0);
    for &(session, after) in asked {
        if left == 0 || size > MAX_ANSWERS {
            unread.push(session);
            continue;
        }
        let limit = left.min(back);
        // (One that cannot be read does not cost the others their answer.)
        let found = find(session)
            .and_then(|path| replies(&mut File::open(path).ok()?, after, limit).ok())
            .unwrap_or_default();
        left = left.saturating_sub(found.read);
        if found.far && limit < back {
            unread.push(session);
            continue;
        }
        if found.more {
            more.push(session);
        }
        if found.far {
            far.push(session);
        }
        let answers: Value = found.replies.iter().map(Reply::to_json).collect();
        size += answers.to_string().len();
        sessions.insert(session.to_string(), answers);
    }
    let mut result = json!({ "sessions": sessions });
    for (name, list) in [("more", more), ("far", far), ("unread", unread)] {
        if !list.is_empty() {
            result[name] = json!(list);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const MAX: usize = 256 * 1024;

    /// A made-up transcript, gone with the test.
    struct Scratch {
        dir: PathBuf,
        file: PathBuf,
    }

    impl Scratch {
        fn new(name: &str, body: &[u8]) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("deck-pages-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("t.jsonl");
            std::fs::write(&file, body).unwrap();
            Scratch { dir, file }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Counts what is read.
    struct Count {
        file: File,
        read: u64,
    }

    impl Count {
        fn open(path: &Path) -> Count {
            let file = File::open(path).unwrap();
            Count { file, read: 0 }
        }
    }

    impl Read for Count {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.file.read(buf)?;
            self.read += n as u64;
            Ok(n)
        }
    }

    impl Seek for Count {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.file.seek(to)
        }
    }

    fn append(path: &Path, more: &str) {
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(more.as_bytes()).unwrap();
    }

    /// A page by the names that the protocol has.
    fn ask(path: &Path, params: Value) -> Value {
        let max = params["max"].as_u64().map_or(MAX, |m| m as usize);
        let place = match (params["before"].as_u64(), params["after"].as_u64()) {
            (Some(p), _) => Place::Before(p),
            (_, Some(p)) => Place::After(p),
            _ => Place::Newest,
        };
        let page = page(&mut File::open(path).unwrap(), place, max).unwrap();
        let size: usize = page.lines.iter().map(|l| l.len() + 1).sum();
        assert!(size <= max || page.lines.len() == 1, "{size} over {max}");
        assert!(page.lines.iter().all(|l| l.len() <= MAX_ENTRY));
        let lines: Vec<Value> = page
            .lines
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let mut v = json!({
            "len": page.len, "start": page.start, "end": page.end, "more": page.more, "lines": lines,
        });
        if page.reset {
            v["reset"] = true.into();
        }
        v
    }

    fn piece(path: &Path, offset: u64, bytes: u64, from: u64) -> Result<Part, NoPart> {
        let part = part(path, offset, bytes, from)?;
        assert!(json!(part.text).to_string().len() <= MAX_ENTRY + 2);
        Ok(part)
    }

    /// All pieces of what `{offset, bytes}` names, and how many they were.
    fn pieces(path: &Path, offset: &Value, bytes: &Value) -> (String, usize) {
        let (offset, bytes) = (offset.as_u64().unwrap(), bytes.as_u64().unwrap());
        let (mut whole, mut from, mut count) = (String::new(), Some(0), 0);
        while let Some(at) = from {
            let part = piece(path, offset, bytes, at).unwrap();
            whole.push_str(&part.text);
            count += 1;
            from = part.next;
        }
        (whole, count)
    }

    /// Every line of a page is what the file has at its place.
    fn check(file: &[u8], page: &Value) {
        let mut at = page["start"].as_u64().unwrap();
        for line in page["lines"].as_array().unwrap() {
            let (o, n) = (line["o"].as_u64().unwrap(), line["n"].as_u64().unwrap());
            assert_eq!(o, at);
            at = o + n;
            let there = &file[o as usize..at as usize];
            assert_eq!(there.last(), Some(&b'\n'));
            assert_eq!(
                line["t"].as_str().unwrap().as_bytes(),
                there.trim_ascii_end()
            );
        }
        assert_eq!(at, page["end"].as_u64().unwrap());
    }

    fn offsets(page: &Value) -> Vec<u64> {
        let lines = page["lines"].as_array().unwrap();
        lines.iter().map(|l| l["o"].as_u64().unwrap()).collect()
    }

    #[test]
    fn pages_give_every_line_of_a_long_file_once() {
        let mut body = Vec::new();
        let mut begins = Vec::new();
        let mut i = 0;
        while body.len() < 40 * 1024 * 1024 {
            begins.push(body.len() as u64);
            let words = "слово 🙂 \"x\" ".repeat(1 + i * 7919 % 1000);
            body.extend_from_slice(json!({ "i": i, "text": words }).to_string().as_bytes());
            body.push(b'\n');
            i += 1;
        }
        let tmp = Scratch::new("long", &body);
        for place in [Place::Newest, Place::Before(begins[900]), Place::After(0)] {
            let mut file = Count::open(&tmp.file);
            let page = page(&mut file, place, MAX).unwrap();
            assert!(!page.lines.is_empty());
            assert!(file.read < 1024 * 1024, "{} for {place:?}", file.read);
        }
        let first = ask(&tmp.file, json!({}));
        assert_eq!(first["end"], body.len());

        let mut found = Vec::new();
        let mut page = first;
        loop {
            check(&body, &page);
            found.splice(0..0, offsets(&page));
            if page["more"] == false {
                break;
            }
            page = ask(&tmp.file, json!({ "before": page["start"] }));
        }
        assert_eq!(page["start"], 0);
        assert!(found == begins, "backwards");

        found.clear();
        let mut after = json!(0);
        loop {
            let page = ask(&tmp.file, json!({ "after": after }));
            check(&body, &page);
            found.extend(offsets(&page));
            after = page["end"].clone();
            if page["more"] == false {
                break;
            }
        }
        assert!(found == begins, "forward");
        let none = ask(&tmp.file, json!({ "after": after }));
        assert_eq!(none["lines"], json!([]));
        assert!(none.get("reset").is_none());
    }

    #[test]
    fn a_page_reads_little_more_than_it_gives() {
        let body = "{\"a\":\"0123456789\"}\n".repeat(200_000);
        let tmp = Scratch::new("little", body.as_bytes());
        let mut file = File::open(&tmp.file).unwrap();
        let mut back = Back::new(&mut file, body.len() as u64);
        for _ in 0..5000 {
            back.next().unwrap().unwrap();
        }
        assert_eq!(back.read, BLOCK);
    }

    #[test]
    fn the_size_asked_for_is_kept() {
        let line = json!({ "text": "\\\"\u{1}я".repeat(40) }).to_string() + "\r\n";
        let tmp = Scratch::new("size", line.repeat(300).as_bytes());
        for max in [2000, 5000, 20_000] {
            let page = ask(&tmp.file, json!({ "max": max }));
            assert!(page["lines"].as_array().unwrap().len() > 1, "{max}");
        }
        // Never less than a line.
        let one = ask(&tmp.file, json!({ "max": 0, "after": 0 }));
        assert_eq!(one["lines"].as_array().unwrap().len(), 1);
        assert_eq!(one["lines"][0]["n"], line.len());
    }

    #[test]
    fn a_line_too_long_without_its_strings_stays_out_whole() {
        let short = json!({ "list": vec!["y\"ü"; 200_000] }).to_string();
        let many = json!({ "list": vec!["y".repeat(1000); 3000] }).to_string();
        for long in [short, many, "no JSON, \t \" 🙂 ".repeat(100_000)] {
            let long = long.trim_end();
            let body = format!("{{\"a\":1}}\n{long}\r\n{{\"b\":2}}\n");
            let tmp = Scratch::new("whole", body.as_bytes());
            let page = ask(&tmp.file, json!({}));
            assert_eq!(page["more"], false);
            assert_eq!(page["lines"][0]["t"], "{\"a\":1}");
            assert_eq!(page["lines"][2]["t"], "{\"b\":2}");
            let stub = &page["lines"][1];
            assert_eq!(
                *stub,
                json!({ "o": 8, "n": long.len() + 2, "elided": true })
            );
            let (whole, count) = pieces(&tmp.file, &stub["o"], &stub["n"]);
            assert!(whole == long);
            assert!(count > 1);
            // Its strings are not to be had one by one, nor a part of it.
            for (offset, bytes) in [(17, 1002), (8, long.len() as u64), (9, 5000)] {
                assert!(piece(&tmp.file, offset, bytes, 0).is_err());
            }
        }
    }

    #[test]
    fn heads_give_way_before_strings_do() {
        // Each head takes four times its characters in a reply.
        let list = vec!["\"".repeat(20_000); 200];
        let line = json!({ "list": list, "short": "s".repeat(ELIDE - 2) }).to_string();
        let tmp = Scratch::new("heads", format!("{line}\n").as_bytes());
        let page = ask(&tmp.file, json!({}));
        let given: Value = serde_json::from_str(page["lines"][0]["t"].as_str().unwrap()).unwrap();
        assert!(given["short"].is_string());
        let stubs = given["list"].as_array().unwrap();
        let heads = stubs
            .iter()
            .filter(|s| s["deck_elided"]["head"] == "\"".repeat(HEAD))
            .count();
        assert!(heads > 50 && heads < 200, "{heads}");
        for s in [&stubs[0], &stubs[199]] {
            let s = &s["deck_elided"];
            assert_eq!(pieces(&tmp.file, &s["offset"], &s["bytes"]).0, list[0]);
        }
    }

    #[test]
    fn escapes_and_broken_text_count_as_they_are_sent() {
        // 400 KB in the file, the double and more in a reply.
        let list = vec!["\"\\".repeat(1000); 100];
        let line = json!({ "list": list }).to_string();
        let tmp = Scratch::new("escapes", format!("{line}\n").as_bytes());
        let page = ask(&tmp.file, json!({}));
        let given: Value = serde_json::from_str(page["lines"][0]["t"].as_str().unwrap()).unwrap();
        let given = given["list"].as_array().unwrap();
        assert!(given.iter().any(Value::is_string));
        let left_out = &given.iter().find(|s| s.is_object()).unwrap()["deck_elided"];
        let whole = pieces(&tmp.file, &left_out["offset"], &left_out["bytes"]).0;
        assert_eq!(whole, list[0]);

        let body = [b"{\"a\":\"", vec![0xff; 300_000].as_slice(), b"\"}\n"].concat();
        let tmp = Scratch::new("broken", &body);
        ask(&tmp.file, json!({}));
        let (whole, count) = pieces(&tmp.file, &json!(5), &json!(300_002));
        assert_eq!(whole.chars().count(), 300_000);
        assert_eq!(count, 4);
    }

    #[test]
    fn the_rule_knows_the_size_of_a_line_in_a_reply() {
        let body: Vec<u8> = (0..=255u8).chain("я🙂".bytes()).collect();
        let sent = json!(String::from_utf8_lossy(&body)).to_string();
        assert_eq!(wire(&body) + 2, sent.len());
        let fields = json!({ "o": u64::MAX, "n": u64::MAX, "t": "" });
        assert!(fields.to_string().len() <= FIELDS);
        let stub =
            json!({ "deck_elided": { "offset": u64::MAX, "bytes": u64::MAX, "kind": "image" } });
        assert!(json!(stub.to_string()).to_string().len() <= STUB);
    }

    #[test]
    fn a_file_that_grows_is_walked_without_gaps() {
        let line = |i: usize| json!({ "i": i, "text": "w".repeat(500) }).to_string() + "\n";
        let mut body: String = (0..2000).map(line).collect();
        let tmp = Scratch::new("grows", body.as_bytes());
        let mut found = Vec::new();
        let mut page = ask(&tmp.file, json!({}));
        let newest = page["end"].clone();
        let mut i = 2000;
        loop {
            check(body.as_bytes(), &page);
            found.splice(0..0, offsets(&page));
            if page["more"] == false {
                break;
            }
            // One line and the begin of another; the rest comes the next time.
            let more = line(i) + &line(i + 1);
            let (now, later) = more.split_at(more.len() - 100);
            append(&tmp.file, now);
            page = ask(&tmp.file, json!({ "before": page["start"] }));
            assert!(page.get("reset").is_none());
            append(&tmp.file, later);
            body += &more;
            i += 2;
        }
        assert!(i > 2004);
        let mut after = newest;
        loop {
            append(&tmp.file, &line(i)[..50]);
            let page = ask(&tmp.file, json!({ "after": after }));
            append(&tmp.file, &line(i)[50..]);
            body += &line(i);
            i += 1;
            check(body.as_bytes(), &page);
            found.extend(offsets(&page));
            after = page["end"].clone();
            if page["more"] == false {
                break;
            }
        }
        // All but the one that was not finished at the last page.
        let begins: Vec<u64> = (0..i - 1)
            .scan(0, |at, i| {
                let begin = *at;
                *at += line(i).len() as u64;
                Some(begin)
            })
            .collect();
        assert!(found == begins);
    }

    #[test]
    fn a_picture_stays_out_and_comes_in_parts() {
        let picture = format!("iVBORw0KGgo{}", "QUJD+/".repeat(1_500_000));
        let output = "Zeile \"ü\"\n\t\\ 🙂\u{1b}[0m ".repeat(20_000);
        let line = json!({
            "type": "user", "note": "say \"hi\": \\",
            "message": { "content": [
                { "type": "image", "source": { "type": "base64", "data": picture, "media_type": "image/png" } },
                { "type": "tool_result", "content": output },
            ]},
        });
        let body = format!("{{\"a\":1}}\n{line}\n{{\"b\":2}}\n");
        let tmp = Scratch::new("picture", body.as_bytes());
        let page = ask(&tmp.file, json!({}));
        let short = &page["lines"][0];
        assert_eq!(short["n"], line.to_string().len() + 1);
        let given: Value = serde_json::from_str(short["t"].as_str().unwrap()).unwrap();
        assert_eq!(given["note"], line["note"]);
        for (at, kind, value) in [
            (
                "/message/content/0/source/data/deck_elided",
                "image",
                &picture,
            ),
            ("/message/content/1/content/deck_elided", "text", &output),
        ] {
            let left_out = given.pointer(at).unwrap();
            assert_eq!(left_out["kind"], kind);
            let head: String = value.chars().take(HEAD).collect();
            let head = (kind == "text").then_some(head);
            assert_eq!(left_out["head"].as_str(), head.as_deref());
            let (whole, parts) = pieces(&tmp.file, &left_out["offset"], &left_out["bytes"]);
            assert!(whole == *value, "{kind}");
            assert!(parts > 1);
        }
    }

    #[test]
    fn a_long_string_is_looked_for_once() {
        let picture = "iVBORw0KGgo\\n".repeat(700_000);
        let body = format!("{{\"a\":\"{picture}\"}}\n");
        let tmp = Scratch::new("once", body.as_bytes());
        let (offset, bytes) = (5, picture.len() as u64 + 2);
        let read = std::cell::Cell::new(0);
        let piece = |from| {
            let mut file = Count::open(&tmp.file);
            let changed = file.file.metadata().unwrap().modified().ok();
            let part = part_of(&mut file, &tmp.file, changed, offset, bytes, from);
            read.set(read.get() + file.read);
            part
        };
        let (mut from, mut parts, mut got) = (Some(0), 0, 0);
        while let Some(at) = from {
            let part = piece(at).unwrap();
            got += part.text.len();
            from = part.next;
            parts += 1;
            // The conversation goes on meanwhile.
            append(&tmp.file, "{\"b\":2}\n");
        }
        assert_eq!(got, 12 * 700_000);
        assert!(parts > 30);
        assert!(matches!(piece(12), Err(NoPart::Inside)));
        // The line twice (the last call too), and every piece.
        assert!(read.get() < 4 * body.len() as u64, "{read:?}");
        // Another file under the name.
        std::fs::write(&tmp.file, body.replace("\\n", "\"\"")).unwrap();
        assert!(matches!(piece(0), Err(NoPart::NotElided)));
        std::fs::write(&tmp.file, "{}\n").unwrap();
        assert!(matches!(piece(0), Err(NoPart::NotElided)));
    }

    #[test]
    fn a_string_replaced_in_its_middle_is_looked_for_again() {
        let half = "m".repeat(200_000);
        let body = format!("{{\"a\":\"{half}12345{half}\"}}\n");
        let tmp = Scratch::new("middle", body.as_bytes());
        let piece = |from, second| {
            let changed = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(second);
            let mut file = File::open(&tmp.file).unwrap();
            part_of(&mut file, &tmp.file, Some(changed), 5, 400_007, from)
        };
        let next = piece(0, 1).unwrap().next.unwrap();
        assert!(piece(next, 1).is_ok());
        // As long as before, and the same at both ends.
        std::fs::write(&tmp.file, body.replace("12345", "\",\"\":")).unwrap();
        assert_eq!(
            std::fs::metadata(&tmp.file).unwrap().len(),
            body.len() as u64
        );
        assert!(matches!(piece(next, 2), Err(NoPart::NotElided)));
    }

    #[test]
    fn many_long_lines_do_not_make_one_page_read_them_all() {
        let line = json!({ "text": "z".repeat(1024 * 1024) }).to_string() + "\n";
        let tmp = Scratch::new("many", line.repeat(12).as_bytes());
        for asked in [json!({}), json!({ "after": 0 })] {
            let page = ask(&tmp.file, asked);
            assert_eq!(page["lines"].as_array().unwrap().len(), 4);
            assert_eq!(page["more"], true);
        }
    }

    #[test]
    fn a_part_is_only_what_a_page_left_out() {
        let long = "x".repeat(ELIDE);
        let body = format!("{{\"k\":\"short\",\"a\":\"{long}\",\"{long}\":\"\\\"{long}\"}}\n");
        let tmp = Scratch::new("part", body.as_bytes());
        let a = body.find(&long).unwrap() - 1;
        let bytes = long.len() + 2;
        let part = |offset: usize, bytes: usize, from: usize| match piece(
            &tmp.file,
            offset as u64,
            bytes as u64,
            from as u64,
        ) {
            Ok(part) => Ok((part.text, part.next)),
            Err(NoPart::Inside) => Err("inside"),
            Err(NoPart::NotElided) => Err("not elided"),
            Err(NoPart::Io(e)) => panic!("{e}"),
        };
        assert_eq!(part(a, bytes, 0), Ok((long.clone(), None)));
        assert_eq!(part(a, bytes, long.len()), Ok((String::new(), None)));
        assert_eq!(part(a, bytes, long.len() + 1), Err("inside"));
        for (offset, bytes) in [
            (a + 1, bytes),
            (a, bytes - 1),
            (a, bytes + 1),
            (0, body.len()),
            (5, 7),
            // From the end of one string to the begin of the next, a name.
            (a + bytes - 1, 3),
            (a + bytes + 1, bytes),
            (body.len(), bytes),
            (usize::MAX, usize::MAX),
        ] {
            assert_eq!(
                part(offset, bytes, 0),
                Err("not elided"),
                "{offset} {bytes}"
            );
        }
        // Inside an escape.
        let b = body.rfind("\"\\\"").unwrap();
        assert_eq!(part(b, long.len() + 4, 1), Err("inside"));
        assert_eq!(part(b, long.len() + 4, 2), Ok((long, None)));
    }

    #[test]
    fn a_line_of_many_strings_gives_up_the_longest_first() {
        let list: Vec<String> = (0..400).map(|i| "s".repeat(4000 + i * 10)).collect();
        let line = json!({ "list": list, "big": "b".repeat(ELIDE) }).to_string();
        let tmp = Scratch::new("strings", format!("{line}\n").as_bytes());
        let page = ask(&tmp.file, json!({}));
        let text = page["lines"][0]["t"].as_str().unwrap();
        let sent = page["lines"][0].to_string().len();
        assert!(sent > MAX_ENTRY - 30_000, "{sent}");
        let given: Value = serde_json::from_str(text).unwrap();
        assert_eq!(given["big"]["deck_elided"]["head"], "b".repeat(HEAD));
        let given = given["list"].as_array().unwrap();
        let kept = given.iter().take_while(|s| s.is_string()).count();
        assert!(kept > 20 && kept < 100, "{kept}");
        for (s, whole) in given.iter().zip(&list).skip(kept) {
            let s = &s["deck_elided"];
            assert!(s.get("head").is_none());
            assert_eq!(pieces(&tmp.file, &s["offset"], &s["bytes"]).0, *whole);
        }
        // One that the page has is not given again.
        let at = line.find(&format!("\"{}\"", list[0])).unwrap() as u64;
        assert!(piece(&tmp.file, at, list[0].len() as u64 + 2, 0).is_err());
        // A line that fits keeps them all.
        let line = json!({ "list": list[..40] }).to_string();
        let tmp = Scratch::new("fits", format!("{line}\n").as_bytes());
        assert_eq!(ask(&tmp.file, json!({}))["lines"][0]["t"], line);
    }

    #[test]
    fn pieces_are_cut_between_characters() {
        let raw = r#"aя🙂\n\u0434\ud83d\ude00\ud83dz"#.as_bytes();
        let whole = "aя🙂\nд😀\u{FFFD}z";
        assert_eq!(slice(raw, 1000, true), (whole.to_string(), raw.len()));
        // A line is given as it stands there.
        let (text, used) = slice(raw, 1000, false);
        assert_eq!((text.as_bytes(), used), (raw, raw.len()));
        for limit in 12..raw.len() {
            for escapes in [true, false] {
                let (mut text, mut from) = (String::new(), 0);
                while from < raw.len() {
                    let (piece, used) = slice(&raw[from..], limit, escapes);
                    assert!(used > 0 && used <= limit);
                    assert!(json!(piece).to_string().len() <= limit + 2);
                    text.push_str(&piece);
                    from += used;
                    assert!(begins_char(raw, from, escapes));
                }
                let whole = if escapes { whole.as_bytes() } else { raw };
                assert_eq!(text.as_bytes(), whole, "{limit}");
            }
        }
        for inside in [2, 4, 8, 12, raw.len() + 1] {
            assert!(!begins_char(raw, inside, true), "{inside}");
        }
    }

    #[test]
    fn a_line_still_being_written_is_not_given() {
        let tmp = Scratch::new("unfinished", b"{\"a\":1}\n\n{\"b\":2}\n{\"c\":");
        let page = ask(&tmp.file, json!({}));
        assert_eq!(offsets(&page), [0, 9]);
        assert_eq!((&page["end"], &page["len"]), (&json!(17), &json!(22)));
        let at_len = ask(&tmp.file, json!({ "before": 22 }));
        assert_eq!(at_len, page);
        let after = ask(&tmp.file, json!({ "after": 17 }));
        assert_eq!((&after["end"], &after["more"]), (&json!(17), &json!(false)));
        std::fs::write(&tmp.file, "{\"a\":1}\n\n{\"b\":2}\n{\"c\":3}\n").unwrap();
        let after = ask(&tmp.file, json!({ "after": 17 }));
        assert_eq!(
            after["lines"],
            json!([{ "o": 17, "n": 8, "t": "{\"c\":3}" }])
        );
        std::fs::write(&tmp.file, "{\"never ended").unwrap();
        let none = ask(&tmp.file, json!({}));
        assert_eq!((&none["end"], &none["lines"]), (&json!(0), &json!([])));
    }

    #[test]
    fn another_file_under_the_name_is_said() {
        let tmp = Scratch::new("rewound", b"{\"a\":1}\n{\"b\":2}\n");
        let newest = ask(&tmp.file, json!({}));
        // Shorter than the place asked for, or no line begins there.
        for asked in [
            json!({ "after": 24 }),
            json!({ "before": 24 }),
            json!({ "after": 10 }),
            json!({ "before": 10 }),
        ] {
            let mut page = ask(&tmp.file, asked);
            assert_eq!(page["reset"], true);
            page.as_object_mut().unwrap().remove("reset");
            assert_eq!(page, newest);
        }
        let ended = ask(&tmp.file, json!({ "before": 0 }));
        assert_eq!(
            (&ended["lines"], &ended["more"]),
            (&json!([]), &json!(false))
        );
        assert!(ended.get("reset").is_none());
    }

    fn line(id: &str, second: usize, block: Value) -> String {
        json!({ "type": "assistant", "timestamp": format!("2026-12-28T10:{:02}:{:02}.250Z", second / 60, second % 60),
            "message": { "id": id, "content": [block] } })
        .to_string()
            + "\n"
    }

    fn says(id: &str, second: usize) -> String {
        line(id, second, json!({ "type": "text", "text": "Done." }))
    }

    fn calls(id: &str, second: usize) -> String {
        line(
            id,
            second,
            json!({ "type": "tool_use", "id": "t", "name": "Bash", "input": {} }),
        )
    }

    fn ids(found: &[Reply]) -> Vec<&str> {
        found.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn answers_after_a_known_one() {
        let aside = says("side", 7).replacen('{', "{\"isSidechain\":true,", 1);
        // What Claude Code writes when the API failed.
        let failed = says("err", 10)
            .replacen('{', "{\"isApiErrorMessage\":true,", 1)
            .replacen("\"id\"", "\"model\":\"<synthetic>\",\"id\"", 1);
        let body = [
            says("a", 1),
            says("b", 2),
            says("b", 3),
            json!({ "type": "user", "message": { "content": "the \"assistant\"" } }).to_string()
                + "\n",
            // Words before a call, words after one, a call alone.
            says("c", 4),
            calls("c", 5),
            calls("d", 5),
            says("d", 5),
            calls("e", 6),
            aside,
            line("f", 8, json!({ "type": "thinking", "thinking": "hm" })),
            says("g", 9),
            says("h", 10),
            failed,
            // Not written to its end.
            says("i", 11).trim_end().to_string(),
        ]
        .concat();
        let tmp = Scratch::new("replies", body.as_bytes());
        let after = |id| {
            let found = replies(&mut File::open(&tmp.file).unwrap(), id, MAX_BACK).unwrap();
            assert!(!found.far);
            (found.replies, found.more)
        };
        let (found, more) = after(Some("a"));
        assert_eq!(ids(&found), ["b", "g", "h"]);
        assert!(!more);
        let at = 1_798_452_003_250;
        assert_eq!(found[0].at, at, "the last words of the answer");
        assert_eq!(found[1].at, at + 6000);
        assert_eq!(ids(&after(Some("c")).0), ["g", "h"]);
        assert_eq!(after(Some("h")), (Vec::new(), false));
        assert_eq!(ids(&after(None).0), ["h"]);
        assert_eq!(ids(&after(Some("rewound")).0), ["h"]);
    }

    #[test]
    fn many_answers_come_in_turns() {
        let body: String = (0..450).map(|i| says(&format!("m{i}"), i)).collect();
        let tmp = Scratch::new("turns", body.as_bytes());
        let mut last = "m0".to_string();
        let mut got = 0;
        for (count, rest) in [(200, true), (200, true), (49, false)] {
            let mut file = File::open(&tmp.file).unwrap();
            let found = replies(&mut file, Some(&last), MAX_BACK).unwrap();
            assert_eq!((found.replies.len(), found.more), (count, rest));
            for Reply { id, .. } in found.replies {
                got += 1;
                assert_eq!(id, format!("m{got}"));
                last = id;
            }
        }
    }

    #[test]
    fn a_search_that_ends_early_is_said() {
        let other = json!({ "type": "user", "text": "u".repeat(1000) }).to_string() + "\n";
        let body = says("a", 1) + &says("b", 2) + &other.repeat(2000) + &says("c", 3);
        let tmp = Scratch::new("far", body.as_bytes());
        let search = |after, limit| {
            let mut file = Count::open(&tmp.file);
            let found = replies(&mut file, after, limit).unwrap();
            assert!(found.read <= limit + 2 * BLOCK);
            assert!(file.read <= found.read + BLOCK);
            (ids(&found.replies).join(" "), found.far)
        };
        let whole = body.len() as u64;
        assert_eq!(search(Some("a"), whole), ("b c".into(), false));
        assert_eq!(search(Some("gone"), whole), ("c".into(), false));
        assert_eq!(search(Some("a"), whole / 2), ("c".into(), true));
        assert_eq!(search(None, whole / 2), ("c".into(), false));
        // No answer at all in what was looked at.
        std::fs::write(&tmp.file, says("a", 1) + &other.repeat(2000)).unwrap();
        assert_eq!(search(None, whole / 2), (String::new(), true));
        // How far was looked, not how much was read at once.
        std::fs::write(&tmp.file, says("a", 1) + &says("b", 2) + &says("c", 3)).unwrap();
        assert_eq!(search(Some("a"), 200), ("c".into(), true));
        assert_eq!(search(Some("a"), 1000), ("b c".into(), false));
    }

    #[test]
    fn sessions_left_unread_are_named_and_read_when_asked_again() {
        let other = json!({ "type": "user", "text": "u".repeat(1000) }).to_string() + "\n";
        let body = says("a", 1) + &other.repeat(1000) + &says("b", 2);
        let tmp = Scratch::new("unread", body.as_bytes());
        let find = |id: &str| (id != "none").then(|| tmp.file.clone());
        // Enough for one whole search and a part of the next.
        let back = 2 * body.len() as u64;
        let mut left = vec!["none", "s1", "s2", "s3", "s4"];
        let mut got = Vec::new();
        let mut calls = 0;
        while !left.is_empty() {
            let asked: Vec<_> = left.iter().map(|s| (*s, Some("a"))).collect();
            let found = replies_within(&asked, find, back + back / 4, back);
            assert!(found.get("far").is_none());
            let unread = found["unread"].as_array().cloned().unwrap_or_default();
            let sessions = found["sessions"].as_object().unwrap();
            assert_eq!(sessions.len() + unread.len(), left.len());
            for (id, answers) in sessions {
                let count = answers.as_array().unwrap().len();
                assert_eq!(count, usize::from(id != "none"), "{id}");
                got.push(id.clone());
            }
            assert!(!sessions.is_empty());
            left.retain(|s| unread.contains(&json!(s)));
            calls += 1;
        }
        got.sort();
        assert_eq!(got, ["none", "s1", "s2", "s3", "s4"]);
        assert_eq!(calls, 2);
    }

    #[test]
    fn many_answers_leave_sessions_for_another_call() {
        let body: String = (0..200)
            .map(|i| says(&format!("m{i}-{}", "x".repeat(100)), i))
            .collect();
        let tmp = Scratch::new("answers", (says("a", 0) + &body).as_bytes());
        let ids: Vec<String> = (0..12).map(|i| format!("s{i}")).collect();
        let asked: Vec<_> = ids.iter().map(|s| (s.as_str(), Some("a"))).collect();
        let found = all_replies(&asked, |_| Some(tmp.file.clone()));
        let unread = found["unread"].as_array().unwrap().len();
        assert_eq!(found["sessions"].as_object().unwrap().len() + unread, 12);
        assert!(unread > 0 && found.to_string().len() < MAX);
    }
}
