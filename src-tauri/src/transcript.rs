//! Claude Code transcripts as a live source for the chat view.
//!
//! Claude Code appends one JSON line per event to
//! `~/.claude/projects/<mangled cwd>/<session id>.jsonl` while the session
//! runs. The chat view reads the file's tail once, then only what was appended
//! (byte offsets), and a single poller thread watches the file the view is
//! looking at and raises `deck://transcript` when it grows. No ANSI, no
//! screen scraping: the conversation itself.
//!
//! The transcript lives on the machine the agent runs on, so it is asked
//! for where the pane is: a server that serves transcripts is asked over the
//! same connection as everything else, local or remote: in pages
//! (`deck.transcript.page`; long strings stay out of them and come with
//! [`part_on`] when somebody looks), an older deck-server with
//! `deck.transcript.read`. Only a local server without either (stock Herdr)
//! falls back to reading the file here.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::bridge::Cancel;
use crate::herdr::HerdrError;
use crate::lanes::Prio;
use crate::runtime::How;
use crate::transcript_cache::{self as cache, Copy, Page, Place};

pub const EVENT: &str = "deck://transcript";
const POLL: Duration = Duration::from_millis(250);
/// Longest single read.
const MAX_CHUNK: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub session_id: String,
    pub path: String,
    /// Byte offset the returned lines start at (line-aligned).
    pub start: u64,
    /// Byte offset after the last complete line; pass it back as `from`.
    pub end: u64,
    /// File length at read time.
    pub len: u64,
    /// There are more lines in the direction asked for: read on from there.
    #[serde(default)]
    pub more: bool,
    /// The file is another one than that of the offset asked with: these are
    /// its last lines, and nothing shown before belongs to it.
    #[serde(default)]
    pub reset: bool,
    /// Deck's own copy, the server was not asked: read on from `end` for what
    /// was written since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// JSON each. What was too long for a page is `{"deck_elided": {offset,
    /// bytes, kind}}`, in place of a string or (`kind` "line") of a whole line.
    pub lines: Vec<String>,
}

/// The transcript on screen: its server, session, where it is read from,
/// and the length last reported.
struct Watched {
    server: Option<String>,
    id: String,
    /// `None`: asked of the server; `Some(path)`: a local file (maybe not there yet).
    file: Option<Option<PathBuf>>,
    len: u64,
    /// The length the view was told of last.
    told: Option<u64>,
}

impl Watched {
    /// It is `len` long now. Whether the view has to read: it grew since the
    /// last look, or is not what the view's last read found (`shown`). The
    /// first look alone cannot tell what was written before it.
    fn look(&mut self, len: u64, shown: Option<u64>) -> bool {
        let grew = self.len != UNKNOWN_LEN && self.len != len;
        // (Told once for a length: a read that finds another one each time
        // would go on for ever.)
        let missed = shown.is_some_and(|shown| shown != len) && self.told != Some(len);
        self.len = len;
        if grew || missed {
            self.told = Some(len);
        }
        grew || missed
    }
}

/// What a server lacks of `deck.transcript.*`.
#[derive(Clone, Copy, PartialEq)]
enum Lacks {
    /// An older deck-server: `page` and `part`.
    Pages,
    /// Stock Herdr: all of it.
    Everything,
}

#[derive(Default)]
pub struct Watch {
    inner: Mutex<Option<Watched>>,
    /// Servers that answered `deck.transcript.*` with "unknown method", and when.
    lacks: Mutex<HashMap<String, (Lacks, Instant)>>,
    reads: Reads,
    shown: Shown,
}

/// Which conversation a read is of: its server and its id.
type Of = (String, String);

/// The reads that run, by conversation: they end when another one comes on
/// screen, whose first page would else wait behind them.
#[derive(Default)]
struct Reads(Mutex<HashMap<Of, Cancel>>);

impl Watch {
    /// The view read this of a transcript.
    fn was_read(&self, server: Option<&str>, chunk: &Chunk) {
        self.shown.note(server, chunk);
    }

    /// The transcript on screen is `len` long now; `Some` when the view has to
    /// read it. (The view may have moved on while a server was asked.)
    fn looked(&self, server: Option<&str>, id: &str, len: u64) -> Option<(String, u64)> {
        let mut guard = self.inner.lock().ok()?;
        let w = guard
            .as_mut()
            .filter(|w| w.id == id && w.server.as_deref() == server)?;
        let shown = self.shown.take(server, id);
        w.look(len, shown).then(|| (id.to_string(), len))
    }
}

impl Reads {
    fn of(&self, server: Option<&str>, id: &str) -> Cancel {
        let of = (server.unwrap_or("").to_string(), id.to_string());
        lock(&self.0).entry(of).or_default().clone()
    }

    /// Only the reads of this conversation go on.
    fn only(&self, server: Option<&str>, id: &str) {
        lock(&self.0).retain(|of, cancel| {
            let same = of.0 == server.unwrap_or("") && of.1 == id;
            if !same {
                cancel.cancel();
            }
            same
        });
    }
}

/// How long the transcript was that the view read last, from the server or
/// from Deck's copy. The next look compares with this: what was written
/// between that read and the first look would else never be told.
#[derive(Default)]
struct Shown(Mutex<Option<(Of, u64)>>);

impl Shown {
    fn note(&self, server: Option<&str>, chunk: &Chunk) {
        let of = (server.unwrap_or("").to_string(), chunk.session_id.clone());
        // (The copy does not know how long the file is.)
        let len = if chunk.stale { chunk.end } else { chunk.len };
        *lock(&self.0) = Some((of, len));
    }

    /// Of this transcript, once.
    fn take(&self, server: Option<&str>, id: &str) -> Option<u64> {
        let mut noted = lock(&self.0);
        let of_it = noted.take_if(|(of, _)| of.0 == server.unwrap_or("") && of.1 == id);
        of_it.map(|(_, len)| len)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long a server's "no such method" is believed (it may update itself).
const LACKS_FOR: Duration = Duration::from_secs(120);

/// The server answered that it has no such method (stock Herdr).
fn is_unknown_method(err: &HerdrError) -> bool {
    matches!(err, HerdrError::Api { message, .. }
        if message.contains("deck.transcript") || message.contains("unknown variant") || message.contains("unknown method"))
}

fn lacks(app: &AppHandle, server: Option<&str>) -> Option<Lacks> {
    let watch = app.state::<Watch>();
    let known = lock(&watch.lacks).get(server.unwrap_or("")).copied();
    known
        .filter(|(_, at)| at.elapsed() < LACKS_FOR)
        .map(|(what, _)| what)
}

fn note_lacks(app: &AppHandle, server: Option<&str>, what: Lacks) {
    let server = server.unwrap_or("").to_string();
    lock(&app.state::<Watch>().lacks).insert(server, (what, Instant::now()));
}

/// Where a server's transcripts come from.
enum Source {
    /// The server serves them (any machine).
    Server(crate::runtime::SharedRuntime),
    /// A local server that does not: Deck reads `~/.claude` itself.
    Local,
}

fn source(app: &AppHandle, server: Option<&str>) -> Result<Source, String> {
    let rt = crate::servers::runtime_for(app, server)?;
    if lacks(app, server) != Some(Lacks::Everything) {
        return Ok(Source::Server(rt));
    }
    if rt.is_remote() {
        Err(not_served())
    } else {
        Ok(Source::Local)
    }
}

fn not_served() -> String {
    "this server does not serve transcripts (deck-server does); the chat view of a remote machine needs it".into()
}

/// Deck's copy of a transcript (`transcript_cache.rs`).
fn copy_of(app: &AppHandle, server: Option<&str>, id: &str) -> Option<Copy> {
    let root = app.path().app_cache_dir().ok()?.join(cache::FOLDER);
    Copy::new(&root, server, id)
}

/// The lines from byte `from` on, or the last ones, about `tail` bytes, from
/// wherever the pane's server keeps the transcript, through Deck's copy of it.
/// The last lines come from the copy alone when it has some ([`Chunk::stale`]).
pub fn read_on(
    app: &AppHandle,
    server: Option<&str>,
    session_id: &str,
    from: Option<u64>,
    tail: Option<u64>,
) -> Result<Chunk, String> {
    let chunk = served(
        app,
        server,
        session_id,
        Prio::P1,
        0,
        |copy, fetch| match from {
            Some(from) => cache::after(copy, session_id, from, fetch),
            None => cache::tail(copy, session_id, tail.unwrap_or(u64::MAX), fetch),
        },
    )?;
    app.state::<Watch>().was_read(server, &chunk);
    Ok(chunk)
}

/// Whole lines that end at `before`: a page, or up to `max` bytes of what
/// Deck has already (`start == 0`: the transcript's beginning).
pub fn read_before_on(
    app: &AppHandle,
    server: Option<&str>,
    session_id: &str,
    before: u64,
    max: u64,
) -> Result<Chunk, String> {
    served(app, server, session_id, Prio::P3, max, |copy, fetch| {
        cache::older(copy, session_id, before, max, fetch)
    })
}

/// Run `op` against the transcript's source: the server (with Deck's copy),
/// or this machine's files for a local server that does not serve them. A
/// server that is not connected leaves what the copy has.
/// `max`: see [`cache::page_of_read`].
fn served(
    app: &AppHandle,
    server: Option<&str>,
    session_id: &str,
    prio: Prio,
    max: u64,
    op: impl Fn(Option<&Copy>, &mut cache::Fetch) -> Result<Chunk, String>,
) -> Result<Chunk, String> {
    let copy = copy_of(app, server, session_id);
    let source = match source(app, server) {
        Ok(source) => source,
        Err(err) => return op(copy.as_ref(), &mut |_| Err(err.clone())),
    };
    if let Source::Server(rt) = source {
        let cancel = app.state::<Watch>().reads.of(server, session_id);
        let how = How {
            prio: Some(prio),
            cancel: Some(&cancel),
            ..How::default()
        };
        let mut asked = Asked {
            call: &|method, params| rt.call_with(method, params, how),
            session_id,
            max,
            pages: lacks(app, server).is_none(),
            nothing: false,
            // A local server that says "nothing there" for a transcript this
            // machine has (a deck-server on Windows started without HOME,
            // before it looked in USERPROFILE): the file is read here instead.
            here: !rt.is_remote() && find_transcript(session_id).is_some(),
        };
        let had_pages = asked.pages;
        let result = op(copy.as_ref(), &mut |place| asked.page(place));
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if !asked.nothing {
            if had_pages && !asked.pages {
                note_lacks(app, server, Lacks::Pages);
            }
            return result;
        }
        note_lacks(app, server, Lacks::Everything);
        if rt.is_remote() {
            return Err(not_served());
        }
    }
    op(None, &mut |place| {
        cache::page_of_read(place, max, &mut |from, tail| read(session_id, from, tail))
    })
}

/// A call to a transcript's server.
type Call<'a> = dyn Fn(&str, Value) -> Result<Value, HerdrError> + 'a;

/// One transcript asked of its server.
struct Asked<'a> {
    call: &'a Call<'a>,
    session_id: &'a str,
    max: u64,
    /// It has `deck.transcript.page`, as far as is known.
    pages: bool,
    /// It has no transcripts, or does not find this one, which is `here`.
    nothing: bool,
    here: bool,
}

impl Asked<'_> {
    fn page(&mut self, place: Place) -> Result<Page, String> {
        if self.pages {
            let mut params = json!({ "session_id": self.session_id });
            match place {
                Place::Newest => {}
                Place::Before(at) => params["before"] = at.into(),
                Place::After(at) => params["after"] = at.into(),
            }
            match (self.call)("deck.transcript.page", params) {
                Err(err) if is_unknown_method(&err) => self.pages = false,
                reply => {
                    let page: Page = parsed(reply)?;
                    self.nothing |= self.here && page.len == 0;
                    return Ok(page);
                }
            }
        }
        let max = self.max;
        cache::page_of_read(place, max, &mut |from, tail| {
            let params = json!({ "session_id": self.session_id, "from": from, "tail": tail });
            let reply = (self.call)("deck.transcript.read", params);
            self.nothing |= reply.as_ref().is_err_and(is_unknown_method);
            let chunk: Chunk = parsed(reply)?;
            self.nothing |= self.here && chunk.len == 0;
            Ok(chunk)
        })
    }
}

fn parsed<T: serde::de::DeserializeOwned>(reply: Result<Value, HerdrError>) -> Result<T, String> {
    let reply = reply.map_err(|err| err.to_string())?;
    serde_json::from_value(reply).map_err(|e| format!("transcript reply: {e}"))
}

/// What a page left out, whole: the value of the string (or the text of the
/// line) that `deck_elided` stands for.
pub fn part_on(
    app: &AppHandle,
    server: Option<&str>,
    session_id: &str,
    offset: u64,
    bytes: u64,
) -> Result<String, String> {
    let rt = crate::servers::runtime_for(app, server)?;
    let cancel = app.state::<Watch>().reads.of(server, session_id);
    let how = How {
        cancel: Some(&cancel),
        ..How::default()
    };
    let call = |method: &str, params: Value| rt.call_with(method, params, how);
    whole_part(&call, session_id, offset, bytes)
}

fn whole_part(call: &Call, session_id: &str, offset: u64, bytes: u64) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Part {
        text: String,
        next: Option<u64>,
    }
    let mut whole = String::new();
    let mut from = 0;
    loop {
        let params = json!({
            "session_id": session_id, "offset": offset, "bytes": bytes, "from": from,
        });
        let part: Part = parsed(call("deck.transcript.part", params))?;
        whole.push_str(&part.text);
        match part.next {
            Some(next) if next > from => from = next,
            _ => return Ok(whole),
        }
    }
}

type Stats = HashMap<String, (u64, u64)>;

/// `(len, mtime_ms)` of each session's transcript on its server; `None` when
/// a local server does not serve them (read the files here).
fn stat_on(
    app: &AppHandle,
    server: Option<&str>,
    session_ids: &[String],
) -> Result<Option<Stats>, String> {
    let Source::Server(rt) = source(app, server)? else {
        return Ok(None);
    };
    match rt.transcript_stat(session_ids) {
        Ok(v) => {
            let mut out = Stats::new();
            if let Some(map) = v.get("sessions").and_then(|s| s.as_object()) {
                for (id, st) in map {
                    let len = st.get("len").and_then(|x| x.as_u64()).unwrap_or(0);
                    let ms = st.get("mtime_ms").and_then(|x| x.as_u64()).unwrap_or(0);
                    out.insert(id.clone(), (len, ms));
                }
            }
            // The same blind local server (see `served`): the files are here.
            let blind = !rt.is_remote()
                && session_ids.iter().any(|id| {
                    out.get(id).is_none_or(|(len, _)| *len == 0) && find_transcript(id).is_some()
                });
            if blind {
                note_lacks(app, server, Lacks::Everything);
                return Ok(None);
            }
            Ok(Some(out))
        }
        Err(err) if is_unknown_method(&err) => {
            note_lacks(app, server, Lacks::Everything);
            if rt.is_remote() {
                Err(not_served())
            } else {
                Ok(None)
            }
        }
        Err(err) => Err(err.to_string()),
    }
}

/// [`mtimes`] wherever the server keeps the transcripts.
pub fn mtimes_on(
    app: &AppHandle,
    server: Option<&str>,
    session_ids: &[String],
) -> Result<HashMap<String, u64>, String> {
    match stat_on(app, server, session_ids)? {
        Some(m) => Ok(m.into_iter().map(|(id, (_, ms))| (id, ms)).collect()),
        None => Ok(mtimes(session_ids)),
    }
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let key = "USERPROFILE";
    #[cfg(not(windows))]
    let key = "HOME";
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `<projects>/<any dir>/<id>.jsonl`: the project directory name is a mangled
/// cwd, so the file is found by its name (a few dozen directories).
pub fn find_transcript(session_id: &str) -> Option<PathBuf> {
    if !crate::archive::looks_like_session_id(session_id) {
        return None;
    }
    let projects = home_dir()?.join(".claude").join("projects");
    let name = format!("{session_id}.jsonl");
    for dir in std::fs::read_dir(projects).ok()?.flatten() {
        let candidate = dir.path().join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Modified time in ms since the epoch for each session that has a transcript.
pub fn mtimes(session_ids: &[String]) -> HashMap<String, u64> {
    session_ids
        .iter()
        .filter_map(|id| {
            let path = find_transcript(id)?;
            let modified = std::fs::metadata(path).ok()?.modified().ok()?;
            let ms = modified
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            Some((id.clone(), ms))
        })
        .collect()
}

/// Read complete lines from `from` (or from `len - tail` when `from` is None),
/// at most `MAX_CHUNK` bytes.
pub fn read(session_id: &str, from: Option<u64>, tail: Option<u64>) -> Result<Chunk, String> {
    // A session that has not spoken yet has no file: an empty chunk, not an
    // error; the poller reports when the file appears.
    let Some(path) = find_transcript(session_id) else {
        return Ok(Chunk {
            session_id: session_id.to_string(),
            path: String::new(),
            start: 0,
            end: 0,
            len: 0,
            more: false,
            reset: false,
            stale: false,
            lines: Vec::new(),
        });
    };
    let mut file = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut start = match (from, tail) {
        (Some(f), _) => f.min(len),
        (None, Some(t)) => len.saturating_sub(t),
        (None, None) => 0,
    };
    let want = (len - start).min(MAX_CHUNK);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; want as usize];
    file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&buf).to_string();
    // A tail read lands mid-line: drop the partial first line.
    if from.is_none() && start > 0 {
        match text.find('\n') {
            Some(i) => {
                start += (i + 1) as u64;
                text = text[i + 1..].to_string();
            }
            None => {
                text.clear();
                start = len;
            }
        }
    }
    // Only complete lines: a line still being written waits for the next read.
    let complete = text.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let body = &text[..complete];
    let end = start + body.len() as u64;
    let lines = body
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    Ok(Chunk {
        session_id: session_id.to_string(),
        path: path.to_string_lossy().to_string(),
        start,
        end,
        len,
        more: false,
        reset: false,
        stale: false,
        lines,
    })
}

/// Watch one transcript (the pane on screen) on `server`; `None` stops
/// watching. The file may not exist yet (a fresh session): the poller keeps
/// looking for it.
pub fn watch(
    app: &AppHandle,
    server: Option<String>,
    session_id: Option<String>,
) -> Result<(), String> {
    let next = match session_id {
        None => None,
        Some(id) => {
            app.state::<Watch>().reads.only(server.as_deref(), &id);
            let local = matches!(source(app, server.as_deref())?, Source::Local);
            let (file, len) = if local {
                let path = find_transcript(&id);
                let len = path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .unwrap_or(0);
                (Some(path), len)
            } else {
                // Unknown until the first poll; the view has just read it anyway.
                (None, UNKNOWN_LEN)
            };
            Some(Watched {
                server,
                id,
                file,
                len,
                told: None,
            })
        }
    };
    let state = app.state::<Watch>();
    let mut guard = state
        .inner
        .lock()
        .map_err(|_| "watch poisoned".to_string())?;
    *guard = next;
    Ok(())
}

const UNKNOWN_LEN: u64 = u64::MAX;

/// Ask a server about its transcript at most this often (a call is a round
/// trip, maybe over SSH); a local file is looked at every [`POLL`].
const SERVER_POLL: Duration = Duration::from_secs(1);

/// One thread for the app's lifetime: size polling is cheap and needs no
/// extra crate; 250 ms is well under Claude Code's own write cadence.
pub fn start_poller(app: AppHandle) {
    std::thread::spawn(move || {
        if let Ok(dir) = app.path().app_cache_dir() {
            cache::prune(&dir);
        }
        let mut server_polled = Instant::now();
        loop {
            std::thread::sleep(POLL);
            if let Some((id, len)) = poll_once(&app, &mut server_polled) {
                let _ = app.emit(EVENT, serde_json::json!({ "session_id": id, "len": len }));
            }
        }
    });
}

/// One look at the watched transcript: `Some((id, len))` when it grew.
fn poll_once(app: &AppHandle, server_polled: &mut Instant) -> Option<(String, u64)> {
    let state = app.state::<Watch>();
    let mut guard = state.inner.lock().ok()?;
    let w = guard.as_mut()?;
    if let Some(path) = &mut w.file {
        if path.is_none() {
            *path = find_transcript(&w.id);
        }
        // (Without a file nothing can be said of what was shown.)
        let len = std::fs::metadata(path.as_ref()?).ok()?.len();
        let (server, id) = (w.server.clone(), w.id.clone());
        drop(guard);
        return state.looked(server.as_deref(), &id, len);
    }
    if server_polled.elapsed() < SERVER_POLL {
        return None;
    }
    *server_polled = Instant::now();
    let (server, id) = (w.server.clone(), w.id.clone());
    // No lock across the call: it is a round trip to the server.
    drop(guard);
    let stat = stat_on(app, server.as_deref(), std::slice::from_ref(&id));
    let len = match stat {
        Ok(Some(m)) => m.get(&id).map(|(len, _)| *len).unwrap_or(0),
        // A local server without transcript methods after all: read the file.
        Ok(None) => {
            let mut guard = state.inner.lock().ok()?;
            let w = guard
                .as_mut()
                .filter(|w| w.id == id && w.server == server)?;
            w.file = Some(find_transcript(&id));
            return None;
        }
        Err(_) => return None,
    };
    state.looked(server.as_deref(), &id, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn tail_read_is_line_aligned_and_resumable() {
        let dir = std::env::temp_dir().join(format!("deck-tr-{}", std::process::id()));
        let projects = dir.join(".claude").join("projects").join("proj");
        std::fs::create_dir_all(&projects).unwrap();
        let id = "7f0cff8f-729c-4907-b694-6f5ace18360e";
        let path = projects.join(format!("{id}.jsonl"));
        std::fs::write(&path, "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n{\"partial\":").unwrap();
        // Point the lookup at the temp home for this test.
        #[cfg(windows)]
        std::env::set_var("USERPROFILE", &dir);
        #[cfg(not(windows))]
        std::env::set_var("HOME", &dir);

        let tail = read(id, None, Some(20)).unwrap();
        assert_eq!(
            tail.lines,
            vec!["{\"c\":3}"],
            "partial first and last lines are dropped: {tail:?}"
        );
        assert_eq!(tail.start, 16);
        let whole = read(id, Some(0), None).unwrap();
        assert_eq!(whole.lines.len(), 3);
        assert_eq!(whole.end, 24);
        let more = read(id, Some(whole.end), None).unwrap();
        assert!(more.lines.is_empty());
        std::fs::write(&path, "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n{\"partial\":4}\n").unwrap();
        let more = read(id, Some(whole.end), None).unwrap();
        assert_eq!(more.lines, vec!["{\"partial\":4}"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    const ID: &str = "7f0cff8f-729c-4907-b694-6f5ace18360e";

    #[test]
    fn only_the_conversation_on_screen_is_read_on() {
        let reads = Reads::default();
        let (a, b) = (reads.of(None, "a"), reads.of(None, "b"));
        let elsewhere = reads.of(Some("node"), "b");
        reads.only(None, "b");
        assert!(a.is_cancelled() && elsewhere.is_cancelled());
        assert!(!b.is_cancelled());
        // Opened again it is read again.
        assert!(!reads.of(None, "a").is_cancelled());
    }

    fn watched() -> Watched {
        Watched {
            server: None,
            id: "a".into(),
            file: None,
            len: UNKNOWN_LEN,
            told: None,
        }
    }

    fn read_to(id: &str, end: u64, len: u64, stale: bool) -> Chunk {
        Chunk {
            session_id: id.into(),
            path: String::new(),
            start: 0,
            end,
            len,
            more: false,
            reset: false,
            stale,
            lines: Vec::new(),
        }
    }

    #[test]
    fn a_read_is_noted_for_its_own_transcript_once() {
        let shown = Shown::default();
        shown.note(None, &read_to("a", 700, 700, true));
        // Another chat, or the same id elsewhere.
        assert_eq!(shown.take(None, "b"), None);
        assert_eq!(shown.take(Some("node"), "a"), None);
        assert_eq!(shown.take(None, "a"), Some(700));
        assert_eq!(shown.take(None, "a"), None);
        // A line that is still being written is not news, its end is.
        shown.note(None, &read_to("a", 700, 730, false));
        assert_eq!(shown.take(None, "a"), Some(730));
    }

    /// The answer is written after the view's read and before the first look:
    /// whichever of the two comes back first, the view is told.
    #[test]
    fn what_was_written_before_the_first_look_is_told_once() {
        let mut read_first = watched();
        assert!(read_first.look(900, Some(700)));
        assert!(!read_first.look(900, Some(900)));
        assert!(!read_first.look(900, None));
        assert!(read_first.look(950, None));

        let mut look_first = watched();
        assert!(!look_first.look(900, None));
        assert!(look_first.look(900, Some(700)));
        assert!(!look_first.look(900, Some(900)));

        let mut nothing_new = watched();
        assert!(!nothing_new.look(700, Some(700)));
    }

    /// The way the view's read and the poller's look go: the answer that was
    /// written between them is told, whoever served the read.
    #[test]
    fn the_poller_tells_what_the_last_read_did_not_have() {
        for (server, stale) in [
            (None, false),
            (None, true),
            (Some("node"), false),
            (Some("node"), true),
        ] {
            let watch = Watch::default();
            *lock(&watch.inner) = Some(Watched {
                server: server.map(str::to_string),
                ..watched()
            });
            watch.was_read(server, &read_to("a", 700, 700, stale));
            assert_eq!(watch.looked(Some("other"), "a", 900), None);
            assert_eq!(watch.looked(server, "b", 900), None);
            assert_eq!(watch.looked(server, "a", 900), Some(("a".into(), 900)));
            watch.was_read(server, &read_to("a", 900, 900, false));
            assert_eq!(watch.looked(server, "a", 900), None);
            assert_eq!(watch.looked(server, "a", 950), Some(("a".into(), 950)));
        }
    }

    #[test]
    fn a_read_that_never_agrees_is_not_asked_for_again_and_again() {
        let mut w = watched();
        assert!(w.look(900, Some(700)));
        assert!(!w.look(900, Some(700)));
        assert!(w.look(901, Some(700)));
    }

    #[test]
    fn only_a_copy_says_that_it_is_stale() {
        let chunk = read("00000000-0000-0000-0000-000000000000", None, None).unwrap();
        assert!(json!(chunk).get("stale").is_none());
        let stale = Chunk {
            stale: true,
            ..chunk
        };
        assert_eq!(json!(stale)["stale"], true);
    }

    fn asked<'a>(call: &'a Call<'a>) -> Asked<'a> {
        Asked {
            call,
            session_id: ID,
            max: 0,
            pages: true,
            nothing: false,
            here: false,
        }
    }

    fn unknown(method: &str, message: &str) -> HerdrError {
        HerdrError::Api {
            method: method.into(),
            message: message.into(),
        }
    }

    #[test]
    fn a_server_with_pages_is_asked_for_pages() {
        let mut asked = asked(&|method, params| {
            assert_eq!(method, "deck.transcript.page");
            assert_eq!(params["before"], 700);
            Ok(json!({
                "session_id": ID, "path": "/p", "len": 900, "start": 0, "end": 700,
                "more": false, "lines": [{ "o": 0, "n": 700, "t": "{}" }],
            }))
        });
        let page = asked.page(Place::Before(700)).unwrap();
        assert_eq!((page.start, page.end, page.lines.len()), (0, 700, 1));
        assert!(asked.pages && !asked.nothing);
        // The same answer for a transcript this machine has, but empty.
        asked.call =
            &|_, _| Ok(json!({ "len": 0, "start": 0, "end": 0, "more": false, "lines": [] }));
        asked.here = true;
        asked.page(Place::Newest).unwrap();
        assert!(asked.nothing);
    }

    #[test]
    fn an_older_server_is_asked_once_for_pages_and_then_for_reads() {
        let methods = RefCell::new(Vec::new());
        let call = |method: &str, params: Value| {
            methods.borrow_mut().push(method.to_string());
            if method != "deck.transcript.read" {
                return Err(unknown(method, &format!("unknown method {method}")));
            }
            let (start, lines) = match params["from"].as_u64() {
                Some(0) => (0, vec!["{\"a\":1}"]),
                _ => (8, Vec::new()),
            };
            Ok(json!({
                "session_id": ID, "path": "/p", "len": 8, "start": start, "end": 8, "lines": lines,
            }))
        };
        let mut asked = asked(&call);
        for _ in 0..2 {
            let page = asked.page(Place::Newest).unwrap();
            assert_eq!((page.start, page.end, page.lines.len()), (0, 8, 1));
        }
        assert!(!asked.pages && !asked.nothing);
        let pages = |m: &&String| *m == "deck.transcript.page";
        assert_eq!(methods.borrow().iter().filter(pages).count(), 1);
        // Stock Herdr knows neither.
        asked.call = &|method, _| Err(unknown(method, "unknown variant `deck.x`"));
        asked.pages = true;
        assert!(asked.page(Place::Newest).is_err());
        assert!(asked.nothing);
    }

    #[test]
    fn a_part_comes_whole() {
        let call = |method: &str, params: Value| {
            assert_eq!(method, "deck.transcript.part");
            assert_eq!(
                (&params["offset"], &params["bytes"]),
                (&json!(40), &json!(9))
            );
            Ok(match params["from"].as_u64().unwrap() {
                0 => json!({ "text": "abc", "next": 3, "total": 7 }),
                3 => json!({ "text": "def", "next": 6, "total": 7 }),
                _ => json!({ "text": "g", "next": null, "total": 7 }),
            })
        };
        let whole = whole_part(&call, ID, 40, 9);
        assert_eq!(whole.unwrap(), "abcdefg");
    }
}
