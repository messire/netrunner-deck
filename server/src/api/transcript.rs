//! `deck.transcript.read` / `deck.transcript.stat`: Claude Code transcripts
//! of this machine for Netrunner Deck's chat view.
//!
//! Claude Code appends one JSON line per event to
//! `~/.claude/projects/<mangled cwd>/<session id>.jsonl`. Deck shows a
//! pane's conversation from that file; when the pane runs on another
//! machine the file is only here, so the server hands it out over its API,
//! the same connection Deck uses for everything else.
//!
//! These two methods are a Deck extension next to Herdr's API: they are
//! answered on the API thread before the typed request is parsed, so
//! Herdr's method set and schema stay as they are, and a client that does
//! not know them never sees a difference.
//!
//! * `deck.transcript.read {session_id, from?, tail?}` → `{session_id,
//!   path, start, end, len, lines}`: complete lines from byte `from` (or the
//!   last `tail` bytes, line-aligned), at most 4 MiB; a session that has not
//!   written yet is an empty chunk.
//! * `deck.transcript.stat {session_ids}` → `{sessions: {id: {len,
//!   mtime_ms}}}`; sessions without a transcript are left out.
//!
//! `deck.transcript.page` / `deck.transcript.part` ([`pages`]) are the same
//! for a slow link; the two above stay as they are for older Decks.

mod pages;

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use serde_json::{json, Value};

pub(crate) use pages::replies;

const PREFIX: &str = "deck.transcript.";
/// Longest single read; a very large tail is served in several calls.
const MAX_CHUNK: u64 = 4 * 1024 * 1024;
/// At most this many sessions in one `stat`.
const MAX_STAT: usize = 512;

/// The reply line for a `deck.transcript.*` request; `None` for any other
/// line (it goes on to the normal API path).
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?;
    if !method.starts_with(PREFIX) {
        return None;
    }
    let id = request
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "deck.transcript.read" => read(&params),
        "deck.transcript.stat" => stat(&params),
        "deck.transcript.page" => match pages::page(&params, &id) {
            Ok(reply) => return Some(reply),
            Err(failure) => Err(failure),
        },
        "deck.transcript.part" => pages::part(&params),
        other => Err(("unknown_method", format!("unknown method {other}"))),
    };
    Some(
        match result {
            Ok(result) => json!({ "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}

type Failure = (&'static str, String);

/// A Claude session id: a UUID, nothing that could walk the file system.
fn looks_like_session_id(s: &str) -> bool {
    s.len() == 36
        && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        && s.matches('-').count() == 4
}

/// Claude Code's projects folder: under `CLAUDE_CONFIG_DIR` if set, else in
/// the user's home. On Windows the home is `USERPROFILE` (a server started
/// by Windows has no `HOME`; one started from Git Bash has both).
pub(crate) fn projects_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let claude = match var("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => deck_accounts::home_dir()
            .or_else(|| var("HOME").map(PathBuf::from))?
            .join(".claude"),
    };
    Some(claude.join("projects"))
}

/// `<projects>/<any dir>/<id>.jsonl`: the project directory name is a
/// mangled cwd, so the file is found by its name. Else that of a session of
/// another provider, which Deck keeps itself (ADR 0018).
pub(crate) fn find(session_id: &str) -> Option<PathBuf> {
    if !looks_like_session_id(session_id) {
        return None;
    }
    let name = format!("{session_id}.jsonl");
    let projects = projects_dir().and_then(|d| std::fs::read_dir(d).ok());
    let projects = projects.into_iter().flatten().flatten();
    let own = super::socket_path().with_file_name("sessions").join(&name);
    projects
        .map(|dir| dir.path().join(&name))
        .chain([own])
        .find(|candidate| candidate.is_file())
}

/// Reads what the conversation got since the last time (`deck_agent::loops`).
pub(crate) fn follow(
    session_id: &str,
    loops: &mut deck_agent::loops::Loops,
) -> std::io::Result<()> {
    let path = find(session_id).ok_or(std::io::ErrorKind::NotFound)?;
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    loops.follow(&mut file, len)
}

/// The end of the conversation of `session_id` on disk, up to 4 MiB.
pub(crate) fn tail(session_id: &str) -> Option<String> {
    let mut file = std::fs::File::open(find(session_id)?).ok()?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    file.seek(SeekFrom::Start(len.saturating_sub(MAX_CHUNK)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_CHUNK).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The reply that ended the last finished turn of `session_id`.
pub(crate) fn last_reply(session_id: &str) -> Option<String> {
    deck_agent::meter::last_reply(&tail(session_id)?)
}

/// Which of `needles` the conversation of `session_id` holds on disk (in
/// its last 4 MiB): what its `claude` has taken in for good. Asked before
/// a worker signal is sent a second time (`api/agent.rs`), so a restart
/// between the first send and its echo does not put it there twice.
pub(crate) fn holds(session_id: &str, needles: &[String]) -> Vec<String> {
    let Some(text) = tail(session_id) else {
        return Vec::new();
    };
    needles
        .iter()
        .filter(|n| text.contains(n.as_str()))
        .cloned()
        .collect()
}

/// Every conversation of this machine written to since `since_ms`.
pub(crate) fn written_since(since_ms: u64) -> Vec<(String, PathBuf)> {
    let since = std::time::UNIX_EPOCH + std::time::Duration::from_millis(since_ms);
    let Some(projects) = projects_dir().and_then(|d| std::fs::read_dir(d).ok()) else {
        return Vec::new();
    };
    projects
        .flatten()
        .filter_map(|dir| std::fs::read_dir(dir.path()).ok())
        .flat_map(|files| files.flatten())
        .filter_map(|file| {
            let path = file.path();
            let id = path.file_stem()?.to_str()?.to_string();
            let fresh = file.metadata().ok()?.modified().ok()? >= since;
            (fresh && looks_like_session_id(&id) && path.extension().is_some_and(|e| e == "jsonl"))
                .then_some((id, path))
        })
        .collect()
}

/// The folder a conversation was started in (where `claude --resume` finds
/// it again), from the head of its transcript; `None` when there is none.
pub(crate) fn cwd_of(session_id: &str) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(find(session_id)?).ok()?;
    BufReader::new(file.take(MAX_CHUNK))
        .lines()
        .take(200)
        .map_while(Result::ok)
        .find_map(|line| {
            let v: Value = serde_json::from_str(&line).ok()?;
            v.get("cwd")?.as_str().map(str::to_string)
        })
}

/// What a conversation began with, short enough for a name.
pub(crate) fn task_of(session_id: &str) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let file = std::fs::File::open(find(session_id)?).ok()?;
    BufReader::new(file.take(MAX_CHUNK))
        .lines()
        .take(200)
        .map_while(Result::ok)
        .find_map(|line| {
            let v: Value = serde_json::from_str(&line).ok()?;
            if v["type"].as_str() != Some("user") || v["isMeta"].as_bool() == Some(true) {
                return None;
            }
            let content = v.pointer("/message/content")?;
            let words = content
                .as_str()
                .or_else(|| content.as_array()?.iter().find_map(|b| b["text"].as_str()))?;
            // (Not what Claude Code or Deck puts there itself.)
            (!words.trim().is_empty() && !words.starts_with(['<', '[']))
                .then(|| deck_agent::work::title_of(words))
        })
}

/// The `session_id` of a request, checked.
fn session_id(params: &Value) -> Result<&str, Failure> {
    let session_id = params
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or(("invalid_request", "session_id is required".to_string()))?;
    if !looks_like_session_id(session_id) {
        return Err(("invalid_request", "session_id is not a session id".into()));
    }
    Ok(session_id)
}

fn read(params: &Value) -> Result<Value, Failure> {
    let session_id = session_id(params)?;
    let from = params.get("from").and_then(Value::as_u64);
    let tail = params.get("tail").and_then(Value::as_u64);
    let Some(path) = find(session_id) else {
        return Ok(json!({
            "session_id": session_id, "path": "", "start": 0, "end": 0, "len": 0, "lines": []
        }));
    };
    let io = |e: std::io::Error| ("io_error", format!("{}: {e}", path.display()));
    let mut file = std::fs::File::open(&path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    let mut start = match (from, tail) {
        (Some(f), _) => f.min(len),
        (None, Some(t)) => len.saturating_sub(t),
        (None, None) => 0,
    };
    let want = (len - start).min(MAX_CHUNK);
    file.seek(SeekFrom::Start(start)).map_err(io)?;
    let mut buf = vec![0u8; want as usize];
    file.read_exact(&mut buf).map_err(io)?;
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
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    Ok(json!({
        "session_id": session_id,
        "path": path.to_string_lossy(),
        "start": start,
        "end": end,
        "len": len,
        "lines": lines,
    }))
}

fn stat(params: &Value) -> Result<Value, Failure> {
    let ids = params
        .get("session_ids")
        .and_then(Value::as_array)
        .ok_or(("invalid_request", "session_ids is required".to_string()))?;
    let mut sessions = serde_json::Map::new();
    for id in ids.iter().filter_map(Value::as_str).take(MAX_STAT) {
        let Some(meta) = find(id).and_then(|p| std::fs::metadata(p).ok()) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        sessions.insert(
            id.to_string(),
            json!({ "len": meta.len(), "mtime_ms": mtime_ms }),
        );
    }
    Ok(json!({ "sessions": sessions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_methods_pass_through() {
        assert_eq!(handle(r#"{"id":"1","method":"ping","params":{}}"#), None);
        assert_eq!(
            handle(
                r#"{"id":"1","method":"pane.send_text","params":{"text":"deck.transcript.read"}}"#
            ),
            None
        );
    }

    #[test]
    fn bad_session_ids_are_refused_not_looked_up() {
        let r = handle(r#"{"id":"7","method":"deck.transcript.read","params":{"session_id":"../../etc/passwd"}}"#)
            .unwrap();
        let v: Value = serde_json::from_str(&r).unwrap();
        assert_eq!(v["id"], "7");
        assert_eq!(v["error"]["code"], "invalid_request");
        for method in ["page", "part"] {
            for id in [
                "../../etc/passwd",
                "7f0cff8f-729c-4907-b694-6f5ace18360e/..",
                "/tmp/-----/../../aaaaaaaaaaaaaaaaaaa",
                "",
            ] {
                let line = json!({ "id": "7", "method": format!("deck.transcript.{method}"),
                    "params": { "session_id": id, "offset": 0, "bytes": 1 } });
                let v: Value = serde_json::from_str(&handle(&line.to_string()).unwrap()).unwrap();
                assert_eq!(v["error"]["code"], "invalid_request", "{method} {id}");
            }
        }
        let u = handle(r#"{"id":"8","method":"deck.transcript.nope","params":{}}"#).unwrap();
        assert!(u.contains("unknown_method"), "{u}");
    }

    #[test]
    fn read_and_stat_serve_the_transcript() {
        let dir = std::env::temp_dir().join(format!("deck-srv-tr-{}", std::process::id()));
        let projects = dir.join(".claude").join("projects").join("proj");
        std::fs::create_dir_all(&projects).unwrap();
        let id = "7f0cff8f-729c-4907-b694-6f5ace18360e";
        std::fs::write(
            projects.join(format!("{id}.jsonl")),
            "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n{\"partial\":",
        )
        .unwrap();
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let before = std::env::var_os(home);
        std::env::set_var(home, &dir);
        let call = |m: &str, p: Value| -> Value {
            let line = json!({ "id": "x", "method": m, "params": p }).to_string();
            serde_json::from_str(&handle(&line).unwrap()).unwrap()
        };
        let tail = call(
            "deck.transcript.read",
            json!({ "session_id": id, "tail": 20 }),
        );
        assert_eq!(tail["result"]["lines"], json!(["{\"c\":3}"]));
        assert_eq!(tail["result"]["start"], 16);
        let whole = call(
            "deck.transcript.read",
            json!({ "session_id": id, "from": 0 }),
        );
        assert_eq!(whole["result"]["lines"].as_array().unwrap().len(), 3);
        assert_eq!(whole["result"]["end"], 24);
        let st = call(
            "deck.transcript.stat",
            json!({ "session_ids": [id, "00000000-0000-0000-0000-000000000000"] }),
        );
        assert_eq!(st["result"]["sessions"][id]["len"], 35);
        assert!(st["result"]["sessions"]
            .get("00000000-0000-0000-0000-000000000000")
            .is_none());
        let none = call(
            "deck.transcript.read",
            json!({ "session_id": "00000000-0000-0000-0000-000000000000" }),
        );
        assert_eq!(none["result"]["lines"], json!([]));
        let page = call("deck.transcript.page", json!({ "session_id": id }));
        assert_eq!(page["id"], "x");
        assert_eq!(page["result"]["path"], whole["result"]["path"]);
        assert_eq!(
            page["result"]["lines"][2],
            json!({ "o": 16, "n": 8, "t": "{\"c\":3}" })
        );
        let part = call(
            "deck.transcript.part",
            json!({ "session_id": id, "offset": 1, "bytes": 3 }),
        );
        assert_eq!(part["error"]["code"], "not_found");
        for bad in [
            json!({ "before": 8, "after": 8 }),
            json!({ "before": "8" }),
            json!({ "after": -1 }),
        ] {
            let mut params = bad;
            params["session_id"] = id.into();
            let refused = call("deck.transcript.page", params);
            assert_eq!(refused["error"]["code"], "invalid_request");
        }
        let gone = "00000000-0000-0000-0000-000000000000";
        let none = call(
            "deck.transcript.page",
            json!({ "session_id": gone, "after": 9 }),
        );
        assert_eq!(
            none["result"],
            json!({ "session_id": gone, "path": "", "len": 0, "start": 0, "end": 0, "more": false,
                "reset": true, "lines": [] })
        );
        // The whole reply keeps to the size asked for.
        let long = json!({ "text": "\\\"я".repeat(60) }).to_string() + "\n";
        std::fs::write(projects.join(format!("{id}.jsonl")), long.repeat(3000)).unwrap();
        for max in [2000, 9000, 1u64 << 40] {
            let line = json!({ "id": "x", "method": "deck.transcript.page",
                "params": { "session_id": id, "max": max } });
            let reply = handle(&line.to_string()).unwrap();
            assert!((reply.len() as u64) < max.min(256 * 1024));
            assert!(reply.matches("\"o\":").count() > 1);
        }
        // Nor does one line go over the cap, and it can be had whole.
        let long = json!({ "list": vec!["\"\\"; 200_000] }).to_string();
        std::fs::write(projects.join(format!("{id}.jsonl")), format!("{long}\n")).unwrap();
        let page = call("deck.transcript.page", json!({ "session_id": id }));
        let stub = json!({ "o": 0, "n": long.len() + 1, "elided": true });
        assert_eq!(page["result"]["lines"], json!([stub]));
        let part = call(
            "deck.transcript.part",
            json!({ "session_id": id, "offset": 0, "bytes": stub["n"] }),
        );
        assert!(part.to_string().len() < 256 * 1024);
        assert!(long.starts_with(part["result"]["text"].as_str().unwrap()));
        assert!(part["result"]["next"].is_u64());
        let picture = json!({ "data": "iVBORw0KGgo".repeat(60_000) }).to_string();
        std::fs::write(projects.join(format!("{id}.jsonl")), picture + "\n").unwrap();
        let part = call(
            "deck.transcript.part",
            json!({ "session_id": id, "offset": 8, "bytes": 660_002 }),
        );
        assert_eq!(part["result"]["total"], 660_000);
        assert!(part["result"]["next"].is_u64());
        assert!(part.to_string().len() < 256 * 1024);
        assert_eq!(
            replies(&json!({ "sessions": [{ "session": id }, { "session": "../../etc/passwd" }] })),
            Ok(json!({ "sessions": { id: [], "../../etc/passwd": [] } }))
        );
        for bad in [
            json!({}),
            json!({ "sessions": [{}] }),
            json!({ "sessions": vec![json!({ "session": "x" }); 513] }),
        ] {
            assert_eq!(replies(&bad).unwrap_err().0, "invalid_request");
        }
        match before {
            Some(value) => std::env::set_var(home, value),
            None => std::env::remove_var(home),
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
