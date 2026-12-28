//! `deck.transcript.page` / `deck.transcript.part`: a conversation in pages
//! that a slow link can carry (docs/adr/0017-node-sync.md), and
//! `deck.agent.replies`. The files are read by `deck_agent::pages`.
//!
//! * `deck.transcript.page {session_id, before?|after?, max?}` →
//!   `{session_id, path, len, start, end, more, lines: [{o, n, t}], reset?}`:
//!   whole lines, oldest first, from the end of the file, up to `before` or
//!   from `after` on. `o` is where a line begins in the file and `n` its
//!   length there with its line end, so the next one begins at `o + n`. The
//!   next older page is `before: start`, the next newer one `after: end`;
//!   `more` says whether there is one in the direction asked for. `reset`: the
//!   file is not the one the given place was in, and this is its newest page.
//!   Long strings in `t` are `{"deck_elided": {offset, bytes, kind, head?}}`,
//!   `head` being the first 512 characters of a text over 32 KB as far as the
//!   line has room for it; a line
//!   that is too long even so is `{o, n, elided: true}`, without `t`. So no
//!   line takes more than 240 KB, and no reply more than 256 KB.
//! * `deck.transcript.part {session_id, offset, bytes, from?}` →
//!   `{session_id, offset, from, next, total, text}`: a piece of a string that
//!   a page left out. `from`, `next` (null at the end) and `total` count bytes
//!   of the string as it is written in the file, without its quotes; `text` is
//!   decoded, so all pieces together are the value. For a line that was left
//!   out `offset` is its `o` and `bytes` its `n`; the pieces together are the
//!   line as it stands there, without its end.

use std::fs::File;
use std::path::Path;

use deck_agent::pages::{self, NoPart, Page, Place};
use serde_json::{json, Value};

use super::Failure;

/// The longest reply, and the default.
const MAX_REPLY: usize = 256 * 1024;
/// At most this many sessions in one `deck.agent.replies`.
const MAX_SESSIONS: usize = 512;

/// An optional whole number: another type is refused, not taken for "none".
fn number(params: &Value, name: &str) -> Result<Option<u64>, Failure> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or(("invalid_request", format!("{name} is not a whole number"))),
    }
}

/// The reply line for `deck.transcript.page`, `id` the request's.
pub(super) fn page(params: &Value, id: &str) -> Result<String, Failure> {
    let session = super::session_id(params)?;
    let place = match (number(params, "before")?, number(params, "after")?) {
        (None, None) => Place::Newest,
        (Some(p), None) => Place::Before(p),
        (None, Some(p)) => Place::After(p),
        _ => {
            let message = "before and after do not go together";
            return Err(("invalid_request", message.into()));
        }
    };
    let max = number(params, "max")?.map_or(MAX_REPLY, |m| m.min(MAX_REPLY as u64) as usize);
    let path = super::find(session);
    let shown = path.as_deref().map(Path::to_string_lossy);
    let reply = |page: &Page| {
        let mut result = json!({
            "session_id": session, "path": shown.as_deref().unwrap_or_default(), "len": page.len,
            "start": page.start, "end": page.end, "more": page.more,
        });
        if page.reset {
            result["reset"] = true.into();
        }
        let head = json!({ "id": id, "result": result }).to_string();
        // The lines are JSON already.
        let head = head.strip_suffix("}}").unwrap_or(&head);
        format!("{head},\"lines\":[{}]}}}}", page.lines.join(","))
    };
    let Some(path) = &path else {
        let reset = !matches!(place, Place::Newest | Place::Before(0) | Place::After(0));
        return Ok(reply(&Page {
            reset,
            ..Page::default()
        }));
    };
    let longest = reply(&Page {
        len: u64::MAX,
        start: u64::MAX,
        end: u64::MAX,
        reset: true,
        ..Page::default()
    });
    // The longest line must fit beside it.
    if longest.len() + 2 > MAX_REPLY - pages::MAX_ENTRY {
        return Err(("invalid_request", "the id or the path is too long".into()));
    }
    // (One more for the line end.)
    let left = max.saturating_sub(longest.len() + 1);
    File::open(path)
        .and_then(|mut file| pages::page(&mut file, place, left))
        .map(|page| reply(&page))
        .map_err(|e| ("io_error", format!("{}: {e}", path.display())))
}

/// `deck.transcript.part`.
pub(super) fn part(params: &Value) -> Result<Value, Failure> {
    let session = super::session_id(params)?;
    let need =
        |name| number(params, name)?.ok_or(("invalid_request", format!("{name} is required")));
    let (offset, bytes) = (need("offset")?, need("bytes")?);
    let from = number(params, "from")?.unwrap_or(0);
    let path = super::find(session).ok_or(("not_found", "no such conversation here".into()))?;
    let part = pages::part(&path, offset, bytes, from).map_err(|e| match e {
        NoPart::NotElided => (
            "not_found",
            format!("no {bytes} bytes at {offset} were left out of a page"),
        ),
        NoPart::Inside => ("invalid_request", format!("no character begins at {from}")),
        NoPart::Io(e) => ("io_error", format!("{}: {e}", path.display())),
    })?;
    Ok(json!({
        "session_id": session, "offset": offset, "from": from, "next": part.next,
        "total": part.total, "text": part.text,
    }))
}

/// `deck.agent.replies {sessions: [{session, after?}]}` → `{sessions: {id:
/// [{id, at}]}, more?: [id], far?: [id], unread?: [id]}`: the finished answers
/// after `after`, the oldest first; without `after`, or when it is not there,
/// only the newest. A session without a transcript has none. The lists name
/// sessions:
///
/// * `more`: it has further answers; ask again after the last given.
/// * `far`: `after` is not in the last 64 MB of the conversation, which were
///   looked at; only the newest is given, there may be others between.
/// * `unread`: the call had read or found enough before it; not in
///   `sessions`, ask for it again.
pub(crate) fn replies(params: &Value) -> Result<Value, Failure> {
    let asked = params
        .get("sessions")
        .and_then(Value::as_array)
        .ok_or(("invalid_request", "sessions is required".to_string()))?;
    if asked.len() > MAX_SESSIONS {
        let message = format!("at most {MAX_SESSIONS} sessions at once");
        return Err(("invalid_request", message));
    }
    let asked: Vec<_> = asked
        .iter()
        .map(|one| {
            let word = |name| one.get(name).and_then(Value::as_str);
            Some((word("session")?, word("after")))
        })
        .collect::<Option<_>>()
        .ok_or(("invalid_request", "session is required".to_string()))?;
    Ok(pages::all_replies(&asked, super::find))
}
