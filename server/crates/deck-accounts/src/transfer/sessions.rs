//! The sessions of a pack: which of them are written here, and the writing.
//!
//! [`compare`] says which of two transcripts goes on, [`Plan::of`] reads and
//! decides for a whole pack, [`Plan::place`] does what was decided and nothing
//! else. A conversation that is here already is never cut.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{io_err, looks_like_session_id, project_dir_name, PathMap, Places};
use crate::jobs::Job;
use crate::pack;

/// Told of each session just before it is put here: its id, its last row and
/// the time of the last row of all it comes with.
pub static ON_SESSION: std::sync::OnceLock<fn(&str, Option<&str>, &str)> =
    std::sync::OnceLock::new();

/// The `uuid` of the last row of a transcript, and the time of the last row of
/// all: its own and those in the folder `side`.
pub(super) fn last_row(transcript: &Path, side: &Path) -> (Option<String>, String) {
    let (mut last, mut at) = (None, String::new());
    let mut read = |path: &Path, own: bool| {
        let text = read_text(path).unwrap_or_default();
        for row in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(row) else {
                continue;
            };
            if let (Some(uuid), true) = (v["uuid"].as_str(), own) {
                last = Some(uuid.to_string());
            }
            // (Always UTC and written the same way: the later one is greater.)
            if let Some(t) = v["timestamp"].as_str().filter(|t| *t > at.as_str()) {
                at = t.to_string();
            }
        }
    };
    read(transcript, true);
    for (rel, path) in pack::files_under(side).unwrap_or_default() {
        if rel.ends_with(".jsonl") {
            read(&path, false);
        }
    }
    (last, at)
}

/// A transcript as text; what is not UTF-8 in it does not lose the rest.
fn read_text(path: &Path) -> crate::Result<String> {
    let bytes = std::fs::read(path).map_err(io_err(path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a transcript that is here is beside the one that was sent.
#[derive(Debug, Clone, Copy, PartialEq)]
enum History {
    /// The same turns. Not the same file: each may have notes of its own.
    Same,
    /// It has all that was sent, and more.
    Longer,
    /// All of it was sent, and more.
    Shorter,
    /// Each has turns of its own.
    Apart,
}

/// A turn is known by its `uuid`: the paths in it may have been rewritten with
/// another map. Rows without one are Claude's own notes; they decide only
/// between the same turns, and in a file that has nothing else.
fn compare(here: &str, sent: &str) -> History {
    let rows = |text: &str| -> Vec<Value> {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!(l)))
            // Of a turn its name is all that counts.
            .map(|row: Value| match row["uuid"].as_str() {
                Some(uuid) => json!({ "uuid": uuid }),
                None => row,
            })
            .collect()
    };
    let turns = |rows: &[Value]| -> Vec<Value> {
        let named = rows.iter().filter(|r| r["uuid"].is_string());
        named.cloned().collect()
    };
    let goes_on = |here: &[Value], sent: &[Value]| {
        if here.iter().zip(sent).any(|(a, b)| a != b) {
            return History::Apart;
        }
        match here.len().cmp(&sent.len()) {
            Ordering::Less => History::Shorter,
            Ordering::Equal => History::Same,
            Ordering::Greater => History::Longer,
        }
    };
    let (here, sent) = (rows(here), rows(sent));
    let (own, came) = (turns(&here), turns(&sent));
    match goes_on(&own, &came) {
        History::Same => match goes_on(&here, &sent) {
            History::Apart if !own.is_empty() => History::Same,
            by_notes => by_notes,
        },
        by_turns => by_turns,
    }
}

/// One session of a pack and where it goes.
struct Placing {
    id: String,
    cwd: String,
    /// The conversation here is at least as long: it stays.
    kept: bool,
    /// What it comes with, unpacked: the folder beside its transcript.
    side: PathBuf,
    /// What is written: from, to.
    files: Vec<(PathBuf, PathBuf)>,
}

/// Where the sessions of a pack go under their new folders.
pub(super) struct Plan {
    map: PathMap,
    sessions: Vec<Placing>,
}

impl Plan {
    /// Reads what was unpacked into `staging` and what is here, and writes
    /// nothing. One session that went another way here is an error for all.
    /// `map` leads from the paths there to those here.
    pub(super) fn of(
        places: &Places,
        manifest: &Value,
        staging: &Path,
        target: &Path,
        map: PathMap,
    ) -> crate::Result<Self> {
        let projects = places.claude_home.join("projects");
        let mut sessions = Vec::new();
        for s in manifest
            .get("sessions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(id), Some(cwd)) = (
                s.get("id").and_then(Value::as_str),
                s.get("cwd").and_then(Value::as_str),
            ) else {
                continue;
            };
            if !looks_like_session_id(id) {
                continue;
            }
            let cwd = map
                .rewrite(cwd)
                .unwrap_or_else(|| target.to_string_lossy().into_owned());
            let dir = projects.join(project_dir_name(&cwd));
            let side = staging.join(format!("sessions/{id}"));
            sessions.push(Placing::of(id, cwd, &dir, side, &map)?);
        }
        Ok(Plan { map, sessions })
    }

    /// Writes the sessions, the paths in them rewritten.
    pub(super) fn place(self, job: &Job) -> crate::Result<()> {
        job.set_phase("Placing sessions", Some(85));
        for s in &self.sessions {
            if let (false, Some(on)) = (s.kept, ON_SESSION.get()) {
                let (last, at) = last_row(&s.side.with_extension("jsonl"), &s.side);
                on(&s.id, last.as_deref(), &at);
            }
            for (from, to) in &s.files {
                if let Some(d) = to.parent() {
                    std::fs::create_dir_all(d).map_err(io_err(d.display()))?;
                }
                if from.extension().is_some_and(|e| e == "jsonl") {
                    // The shorter one that is here stays whole until the new one is.
                    let new = to.with_extension("jsonl.part");
                    let r = std::fs::write(&new, self.map.rewrite_jsonl(&read_text(from)?))
                        .and_then(|()| std::fs::rename(&new, to));
                    if r.is_err() {
                        let _ = std::fs::remove_file(&new);
                    }
                    r.map_err(io_err(to.display()))?;
                } else {
                    std::fs::copy(from, to).map_err(io_err(to.display()))?;
                }
            }
        }
        let placed = self
            .sessions
            .iter()
            .map(|s| json!({ "id": s.id, "cwd": s.cwd }))
            .collect();
        job.set_extra("sessions", Value::Array(placed));
        Ok(())
    }
}

impl Placing {
    /// The session `id` for the project folder `dir`; `side`: see the field.
    fn of(id: &str, cwd: String, dir: &Path, side: PathBuf, map: &PathMap) -> crate::Result<Self> {
        let stays = |src: &Path, dest: &Path| -> crate::Result<bool> {
            if !dest.exists() {
                return Ok(false);
            }
            let sent = map.rewrite_jsonl(&read_text(src)?);
            match compare(&read_text(dest)?, &sent) {
                History::Same | History::Longer => Ok(true),
                History::Shorter => Ok(false),
                History::Apart => Err(format!("the session {id} went on differently here and where it comes from — nothing was changed on either side")),
            }
        };
        let (src, dest) = (
            side.with_extension("jsonl"),
            dir.join(format!("{id}.jsonl")),
        );
        let kept = stays(&src, &dest)?;
        let mut files = Vec::new();
        if !kept {
            files.push((src, dest));
        }
        if side.is_dir() {
            for (rel, path) in pack::files_under(&side).map_err(io_err("sessions"))? {
                let dest = pack::safe_join(&dir.join(id), &rel)?;
                let stays = if rel.ends_with(".jsonl") {
                    stays(&path, &dest)?
                } else {
                    kept && dest.exists()
                };
                if !stays {
                    files.push((path, dest));
                }
            }
        }
        Ok(Placing {
            id: id.to_string(),
            cwd,
            kept,
            side,
            files,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_of_two_transcripts_goes_on() {
        use History::*;
        // `a`, `b`, `c` are turns, `x` and `y` notes without a `uuid`.
        let text = |rows: &str| -> String {
            rows.chars()
                .map(|r| match r {
                    'x' | 'y' => format!("{{\"type\":\"{r}\"}}\n"),
                    _ => format!("{{\"type\":\"user\",\"uuid\":\"{r}\"}}\n"),
                })
                .collect()
        };
        for (here, sent, want) in [
            // The turns decide, whatever is noted between them.
            ("ab", "ac", Apart),
            ("ax", "b", Apart),
            ("ab", "axx", Longer),
            ("a", "", Longer),
            ("xa", "ab", Shorter),
            ("x", "a", Shorter),
            // The same turns: notes that only follow come along, others stay.
            ("ab", "ab", Same),
            ("axb", "axb", Same),
            ("ax", "ay", Same),
            ("xab", "abx", Same),
            ("ax", "a", Longer),
            ("a", "ax", Shorter),
            // A file without any turn (a journal of subagents) is compared whole.
            ("x", "y", Apart),
            ("xy", "xx", Apart),
            ("xy", "x", Longer),
            ("x", "x", Same),
            ("", "", Same),
            ("x", "xy", Shorter),
        ] {
            assert_eq!(compare(&text(here), &text(sent)), want, "{here} | {sent}");
        }
    }

    /// The paths in a turn differ on two machines, and a line may be cut off.
    #[test]
    fn a_turn_is_its_uuid_and_a_broken_line_is_a_note() {
        let here = "{\"uuid\":\"a\",\"cwd\":\"/home/me/atlas\"}\n\n{\"uuid\":";
        let sent = "{\"uuid\":\"a\",\"cwd\":\"/srv/atlas\"}\n";
        assert_eq!(compare(here, sent), History::Longer);
        assert_eq!(compare("{\"uu", "{\"ty"), History::Apart);
    }
}
