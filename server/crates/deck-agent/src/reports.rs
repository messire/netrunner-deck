//! Worker reports (ADR 0012): which conversation stands behind each worker
//! event an owner was told of, so the user can answer, open, close and
//! bring back exactly that one from the owner's chat.
//!
//! A run is one worker conversation, named by its Claude session id: pane
//! ids come and go (a closed worker, a restored one, another session in
//! the same pane), the session id stays. Kept next to the journal, longer
//! than it (the owner's transcript shows its reports for good):
//!
//! * `runs.json`: every run with its title, owner, whether it was closed,
//!   where it stood then, the ids of its events, and when which
//!   conversation handed it work.
//! * `reports/<session>.json`: the text of each event and what the user
//!   answered to it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::orchestra::Kind;
use crate::orchestra_store::write_durably;

/// How a user's answer to a report starts in the worker's conversation.
pub const REPLY_TAG: &str = "[deck:reply-to";
/// Closed runs kept; past it the longest untouched go.
const MAX_CLOSED: usize = 500;
/// Events kept per run.
const MAX_EVENTS: usize = 400;
/// Hand-overs told of at once: the newest.
const MAX_HANDED: usize = 500;
/// The type of a hand-over among a run's events.
pub const HANDED: &str = "handed";
/// Characters of the chosen message put in front of an answer.
const MAX_QUOTE: usize = 1200;

/// Work another conversation gave a run (`work start`, `work send`): an
/// event of the run like its reports, so the user can act on the run before
/// it has said anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HandOver {
    pub event: String,
    /// The Claude session id of the owner, whose chat tells of it.
    pub by: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Run {
    /// The task's name: given once at the start, then only by the user.
    pub title: String,
    /// The pane it runs in, or ran in last.
    pub pane: String,
    /// The pane that started it.
    pub owner: Option<String>,
    pub closed_ms: Option<u64>,
    pub touched_ms: u64,
    /// What a restore puts back (folder, space, model, mode, task record).
    pub place: Value,
    pub events: Vec<String>,
    pub handed: Vec<HandOver>,
}

impl Run {
    fn to_json(&self) -> Value {
        json!({
            "title": self.title, "pane_id": self.pane, "owner_id": self.owner,
            "closed_at": self.closed_ms,
            "touched_at": self.touched_ms, "place": self.place, "events": self.events,
            "handed": self.handed.iter()
                .map(|h| json!({ "event": h.event, "by": h.by, "at": h.at_ms }))
                .collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &Value) -> Run {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Run {
            title: s("title").unwrap_or_default(),
            pane: s("pane_id").unwrap_or_default(),
            owner: s("owner_id"),
            closed_ms: v.get("closed_at").and_then(Value::as_u64),
            touched_ms: v.get("touched_at").and_then(Value::as_u64).unwrap_or(0),
            place: v.get("place").cloned().unwrap_or(Value::Null),
            events: v
                .get("events")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| e.as_str().map(str::to_string))
                .collect(),
            handed: v
                .get("handed")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|h| {
                    Some(HandOver {
                        event: h["event"].as_str()?.to_string(),
                        by: h["by"].as_str()?.to_string(),
                        at_ms: h["at"].as_u64()?,
                    })
                })
                .collect(),
        }
    }
}

/// A run as it is first heard of.
pub struct Seen<'a> {
    pub session: &'a str,
    pub pane: &'a str,
    pub owner: Option<&'a str>,
}

/// A turn an older server finished without noting whose words they were:
/// what the journal and the kept results still say about its event.
#[derive(Debug, Clone, PartialEq)]
pub struct OldEvent {
    pub id: String,
    pub worker: String,
    pub owner: Option<String>,
    pub turn: u64,
    pub kind: Kind,
    pub text: Option<String>,
    pub at_ms: u64,
}

/// How far the time of the last words in a transcript may be from the end
/// of the turn as the server saw it.
const SAME_TURN_MS: i64 = 120_000;

/// Which of `old` this conversation said: its transcript has exactly these
/// words of the assistant at that time. `time_ms` reads a line's timestamp.
pub fn said_in<'a>(
    lines: impl Iterator<Item = &'a str>,
    old: &[OldEvent],
    time_ms: impl Fn(&str) -> Option<i64>,
) -> Vec<usize> {
    let mut found = Vec::new();
    for line in lines.filter(|l| l.contains("\"assistant\"")) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v["type"].as_str() != Some("assistant") || v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        let Some(at) = v["timestamp"].as_str().and_then(&time_ms) else {
            continue;
        };
        for block in v
            .pointer("/message/content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(words) = block["text"].as_str().map(str::trim) else {
                continue;
            };
            for (i, e) in old.iter().enumerate() {
                let same = !words.is_empty()
                    && e.text.as_deref().map(str::trim) == Some(words)
                    && (e.at_ms as i64 - at).abs() <= SAME_TURN_MS;
                if same && !found.contains(&i) {
                    found.push(i);
                }
            }
        }
    }
    found
}

pub struct Reports {
    dir: PathBuf,
    runs: BTreeMap<String, Run>,
    by_event: BTreeMap<String, String>,
    pub error: Option<String>,
}

impl Reports {
    pub fn open(dir: &Path) -> Reports {
        let v: Value = std::fs::read_to_string(dir.join("runs.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let mut runs = BTreeMap::new();
        let mut by_event = BTreeMap::new();
        for (session, run) in v.as_object().into_iter().flatten() {
            let run = Run::from_json(run);
            for e in &run.events {
                by_event.insert(e.clone(), session.clone());
            }
            runs.insert(session.clone(), run);
        }
        Reports {
            dir: dir.to_path_buf(),
            runs,
            by_event,
            error: None,
        }
    }

    fn texts_path(&self, session: &str) -> PathBuf {
        self.dir
            .join("reports")
            .join(crate::work::task_file_name(session))
    }

    fn texts(&self, session: &str) -> Value {
        std::fs::read_to_string(self.texts_path(session))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    fn write_texts(&mut self, session: &str, v: &Value) {
        if let Err(err) = write_durably(&self.texts_path(session), &v.to_string()) {
            self.error = Some(format!("reports of {session} not written: {err}"));
        }
    }

    fn save(&mut self) {
        let mut closed: Vec<(u64, String)> = self
            .runs
            .iter()
            .filter(|(_, r)| r.closed_ms.is_some())
            .map(|(s, r)| (r.touched_ms, s.clone()))
            .collect();
        if closed.len() > MAX_CLOSED {
            closed.sort();
            for (_, session) in closed.drain(..closed.len() - MAX_CLOSED) {
                if let Some(run) = self.runs.remove(&session) {
                    for e in &run.events {
                        self.by_event.remove(e);
                    }
                }
                let _ = std::fs::remove_file(self.texts_path(&session));
            }
        }
        let all: serde_json::Map<String, Value> = self
            .runs
            .iter()
            .map(|(s, r)| (s.clone(), r.to_json()))
            .collect();
        if let Err(err) =
            write_durably(&self.dir.join("runs.json"), &Value::Object(all).to_string())
        {
            self.error = Some(format!("runs not written: {err}"));
        }
    }

    /// The run of a conversation that works in a pane now; a new one gets
    /// `title`, a known one keeps its own.
    pub fn open_run(&mut self, seen: &Seen, title: Option<String>, now_ms: u64) {
        let run = self.runs.entry(seen.session.to_string()).or_default();
        let before = run.clone();
        run.pane = seen.pane.to_string();
        run.closed_ms = None;
        if seen.owner.is_some() {
            run.owner = seen.owner.map(str::to_string);
        }
        if run.title.is_empty() {
            run.title = title.unwrap_or_default();
        }
        if *run != before {
            run.touched_ms = now_ms;
            self.save();
        }
    }

    /// A known conversation came up in a pane (a restart, a restore from
    /// the archive). Its title when it is a pane it was not in before.
    pub fn came_up(&mut self, session: &str, pane: &str, now_ms: u64) -> Option<String> {
        let run = self.runs.get_mut(session)?;
        let moved = run.pane != pane || run.closed_ms.is_some();
        if moved {
            run.pane = pane.to_string();
            run.closed_ms = None;
            run.touched_ms = now_ms;
            let title = run.title.clone();
            self.save();
            return Some(title).filter(|t| !t.is_empty());
        }
        None
    }

    /// Keeps one event of a run (the run is there, see [`Self::open_run`]).
    pub fn note(
        &mut self,
        session: &str,
        event: &str,
        turn: u64,
        kind: Kind,
        text: Option<&str>,
        now_ms: u64,
    ) {
        let kept = json!({ "turn": turn, "type": kind.as_str(), "text": text, "at": now_ms });
        self.keep(session, event, kept, now_ms);
    }

    /// The conversation `by` gave this run work (the run is there).
    pub fn handed(&mut self, session: &str, event: &str, by: &str, now_ms: u64) {
        if self.by_event.contains_key(event) {
            return;
        }
        let Some(run) = self.runs.get_mut(session) else {
            return;
        };
        run.handed.push(HandOver {
            event: event.to_string(),
            by: by.to_string(),
            at_ms: now_ms,
        });
        self.keep(
            session,
            event,
            json!({ "type": HANDED, "at": now_ms }),
            now_ms,
        );
    }

    /// What the conversation `by` handed on, oldest first.
    pub fn handed_by(&self, by: &str) -> Vec<HandOver> {
        let mut all: Vec<HandOver> = self
            .runs
            .values()
            .flat_map(|r| r.handed.iter().filter(|h| h.by == by).cloned())
            .collect();
        all.sort_by(|a, b| (a.at_ms, &a.event).cmp(&(b.at_ms, &b.event)));
        all.split_off(all.len().saturating_sub(MAX_HANDED))
    }

    fn keep(&mut self, session: &str, event: &str, kept: Value, now_ms: u64) {
        if self.by_event.contains_key(event) {
            return;
        }
        let Some(run) = self.runs.get_mut(session) else {
            return;
        };
        run.events.push(event.to_string());
        run.touched_ms = now_ms;
        let mut texts = self.texts(session);
        texts[event] = kept;
        let run = self.runs.get_mut(session).expect("looked up above");
        while run.events.len() > MAX_EVENTS {
            let old = run.events.remove(0);
            run.handed.retain(|h| h.event != old);
            self.by_event.remove(&old);
            if let Some(o) = texts.as_object_mut() {
                o.remove(&old);
            }
        }
        self.by_event.insert(event.to_string(), session.to_string());
        self.write_texts(session, &texts);
        self.save();
    }

    /// Keeps an event from before this record began, in front of the run's
    /// own ones; a full run takes no more.
    pub fn note_old(&mut self, session: &str, old: &OldEvent) {
        if self.by_event.contains_key(&old.id) {
            return;
        }
        let Some(run) = self.runs.get_mut(session) else {
            return;
        };
        if run.events.len() >= MAX_EVENTS {
            return;
        }
        run.events.insert(0, old.id.clone());
        let mut texts = self.texts(session);
        texts[&old.id] = json!({
            "turn": old.turn, "type": old.kind.as_str(), "text": old.text, "at": old.at_ms,
        });
        self.by_event.insert(old.id.clone(), session.to_string());
        self.write_texts(session, &texts);
        self.save();
    }

    pub fn closed(&mut self, session: &str, now_ms: u64) {
        if let Some(run) = self.runs.get_mut(session) {
            if run.closed_ms.is_none() {
                run.closed_ms = Some(now_ms);
                run.touched_ms = now_ms;
                self.save();
            }
        }
    }

    pub fn set_place(&mut self, session: &str, place: Value) {
        if let Some(run) = self.runs.get_mut(session) {
            run.place = place;
            self.save();
        }
    }

    /// The user renamed the tab or pane of an open run.
    pub fn renamed(&mut self, pane: &str, title: &str) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        let Some(run) = self
            .runs
            .values_mut()
            .find(|r| r.pane == pane && r.closed_ms.is_none())
        else {
            return;
        };
        if run.title != title {
            run.title = title.to_string();
            self.save();
        }
    }

    pub fn run(&self, session: &str) -> Option<&Run> {
        self.runs.get(session)
    }

    pub fn session_of(&self, event: &str) -> Option<&str> {
        self.by_event.get(event).map(String::as_str)
    }

    /// The conversation that ended `turn` of the host `<worker>/<epoch>`: a
    /// stop in the middle of that turn was its own too.
    pub fn session_of_turn(&self, host: &str, turn: u64) -> Option<String> {
        let mut files: BTreeMap<&str, Value> = BTreeMap::new();
        self.by_event.iter().find_map(|(event, session)| {
            let seq = event.strip_prefix(host)?.strip_prefix('/')?;
            let texts = files.entry(session).or_insert_with(|| self.texts(session));
            (seq != "closed" && texts[event]["turn"].as_u64() == Some(turn))
                .then(|| session.clone())
        })
    }

    /// Titles of the owner's open runs, with their panes.
    pub fn open_titles(&self, owner: &str) -> Vec<(String, String)> {
        self.runs
            .values()
            .filter(|r| r.closed_ms.is_none() && r.owner.as_deref() == Some(owner))
            .map(|r| (r.pane.clone(), r.title.clone()))
            .collect()
    }

    /// One event as kept: `{turn, type, text, at, replies?}`.
    pub fn event(&self, event: &str) -> Option<Value> {
        let texts = self.texts(self.session_of(event)?);
        texts.get(event).cloned()
    }

    /// Several events at once, reading each run's file once.
    pub fn events(&self, ids: &[String]) -> Vec<(String, String, Value)> {
        let mut files: BTreeMap<&str, Value> = BTreeMap::new();
        ids.iter()
            .filter_map(|id| {
                let session = self.session_of(id)?;
                let texts = files.entry(session).or_insert_with(|| self.texts(session));
                Some((id.clone(), session.to_string(), texts.get(id)?.clone()))
            })
            .collect()
    }

    /// `false` when that answer to this event was delivered already. Read
    /// from disk: the same answer may be sent again after a restart.
    pub fn is_new_reply(&self, event: &str, reply_id: &str) -> bool {
        self.event(event).is_none_or(|e| {
            !e["replies"]
                .as_array()
                .is_some_and(|l| l.iter().any(|r| r["id"].as_str() == Some(reply_id)))
        })
    }

    /// The user's answer went to the run: kept under the event it answers.
    pub fn replied(&mut self, event: &str, reply_id: &str, text: &str, quote: &str, now_ms: u64) {
        let Some(session) = self.session_of(event).map(str::to_string) else {
            return;
        };
        let mut texts = self.texts(&session);
        if let Some(e) = texts.get_mut(event).and_then(Value::as_object_mut) {
            let list = e.entry("replies").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                let short: String = quote.chars().take(200).collect();
                list.push(json!({ "id": reply_id, "text": text, "quote": short, "at": now_ms }));
            }
            self.write_texts(&session, &texts);
        }
    }
}

/// What the worker's `claude` gets for an answer to one of its reports: the
/// message it answers, quoted, then the user's words.
pub fn reply_text(event: &str, turn: u64, quote: &str, text: &str) -> String {
    let short: String = quote.trim().chars().take(MAX_QUOTE).collect();
    let cut = if quote.trim().chars().count() > MAX_QUOTE {
        "…"
    } else {
        ""
    };
    let quoted: Vec<String> = format!("{short}{cut}")
        .lines()
        .map(|l| format!("> {l}"))
        .collect();
    format!(
        "{REPLY_TAG} turn {turn} (event {event})] The user answers this message:\n{}\n\n{text}",
        quoted.join("\n")
    )
}

/// What a report without words of its own is quoted as.
pub fn event_words(kind: &str, turn: u64) -> String {
    match kind {
        "blocked" => format!("turn {turn} waits for the user"),
        "failed" => format!("turn {turn} failed"),
        "closed" => "the session was closed".to_string(),
        HANDED => "the task was handed on".to_string(),
        _ => format!("turn {turn} completed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("deck-reports-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seen<'a>(session: &'a str, pane: &'a str) -> Seen<'a> {
        Seen {
            session,
            pane,
            owner: Some("m"),
        }
    }

    fn old(id: &str, text: &str, at_ms: u64) -> OldEvent {
        OldEvent {
            id: id.into(),
            worker: "p2".into(),
            owner: Some("m".into()),
            turn: 1,
            kind: Kind::Completed,
            text: Some(text.into()),
            at_ms,
        }
    }

    #[test]
    fn an_old_event_is_found_by_its_exact_words_at_that_time() {
        let line = |kind: &str, text: &str, at: u64| {
            json!({ "type": kind, "timestamp": at.to_string(),
                    "message": { "content": [{ "type": "text", "text": text }] } })
            .to_string()
        };
        let said = [
            line("user", "done", 1_000_000),
            line("assistant", "all green\n", 1_000_000),
            line("assistant", "done", 9_000_000),
            "broken \"assistant\"".to_string(),
        ];
        let events = [
            old("p2/e/1", "all green", 1_001_000),
            // The words are there, but from another time.
            old("p2/e/2", "done", 1_001_000),
            // Only a part of what was said.
            old("p2/e/3", "all", 1_001_000),
            old("p2/e/4", "", 1_001_000),
        ];
        let found = said_in(said.iter().map(String::as_str), &events, |t| t.parse().ok());
        assert_eq!(found, [0]);
    }

    #[test]
    fn an_old_event_joins_its_run_with_its_own_time() {
        let dir = temp("old");
        let mut r = Reports::open(&dir);
        r.note_old("A", &old("p2/e/1", "one", 5));
        assert_eq!(r.session_of("p2/e/1"), None);
        r.open_run(&seen("A", "p2"), Some("Import".into()), 50);
        r.note("A", "p2/e/9", 2, Kind::Completed, Some("two"), 60);
        r.note_old("A", &old("p2/e/1", "one", 5));
        r.note_old("A", &old("p2/e/9", "other", 5));
        let r = Reports::open(&dir);
        assert_eq!(r.run("A").unwrap().events, ["p2/e/1", "p2/e/9"]);
        assert_eq!(r.event("p2/e/1").unwrap()["at"], 5);
        assert_eq!(r.event("p2/e/9").unwrap()["text"], "two");
        assert_eq!(r.session_of_turn("p2/e", 2).as_deref(), Some("A"));
        // Another turn, another run of the host, another pane.
        assert_eq!(r.session_of_turn("p2/e", 3), None);
        assert_eq!(r.session_of_turn("p2/f", 2), None);
        assert_eq!(r.session_of_turn("p", 2), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_event_leads_to_its_own_conversation_over_restarts() {
        let dir = temp("link");
        let mut r = Reports::open(&dir);
        r.open_run(&seen("A", "p2"), Some("Import".into()), 1);
        r.open_run(&seen("B", "p3"), Some("Import".into()), 1);
        r.note("A", "p2/e/1", 1, Kind::Completed, Some("a one"), 2);
        r.note("B", "p3/e/1", 1, Kind::Completed, Some("b one"), 3);
        r.note("A", "p2/e/9", 2, Kind::Completed, Some("a two"), 4);
        // Seen again in a replay: nothing changes.
        r.note("A", "p2/e/1", 7, Kind::Failed, None, 9);
        let mut r = Reports::open(&dir);
        assert_eq!(r.session_of("p2/e/1"), Some("A"));
        assert_eq!(r.session_of("p3/e/1"), Some("B"));
        assert_eq!(r.event("p2/e/1").unwrap()["text"], "a one");
        assert_eq!(r.event("p2/e/9").unwrap()["turn"], 2);
        // A is closed; another conversation takes its pane.
        r.closed("A", 5);
        r.open_run(&seen("C", "p2"), Some("Other".into()), 6);
        assert_eq!(r.session_of("p2/e/1"), Some("A"));
        assert!(r.run("A").unwrap().closed_ms.is_some());
        // Restored elsewhere: same run, same events, same title.
        assert_eq!(r.came_up("A", "p8", 7).as_deref(), Some("Import"));
        assert_eq!(r.came_up("A", "p8", 8), None);
        let r = Reports::open(&dir);
        let a = r.run("A").unwrap();
        assert_eq!((a.pane.as_str(), a.closed_ms), ("p8", None));
        assert_eq!(a.events.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hand_over_leads_to_its_run_before_it_said_anything() {
        let dir = temp("handed");
        let mut r = Reports::open(&dir);
        r.handed("A", "p2/e/handed-1", "M", 1);
        assert!(r.handed_by("M").is_empty(), "no such run yet");
        r.open_run(&seen("A", "p2"), Some("Import".into()), 1);
        r.open_run(&seen("B", "p3"), Some("Export".into()), 1);
        r.handed("B", "p3/e/handed-3", "M", 3);
        r.handed("A", "p2/e/handed-2", "M", 2);
        r.handed("A", "p2/e/handed-2", "M", 9);
        r.handed("A", "p2/e/handed-4", "other", 4);
        r.note("A", "p2/e/7", 1, Kind::Completed, Some("done"), 5);
        r.closed("A", 6);
        // Another conversation takes the pane.
        r.open_run(&seen("C", "p2"), Some("Stranger".into()), 7);
        let mut r = Reports::open(&dir);
        let of = |r: &Reports, by: &str| -> Vec<(String, u64)> {
            let all = r.handed_by(by).into_iter();
            all.map(|h| (h.event, h.at_ms)).collect()
        };
        assert_eq!(
            of(&r, "M"),
            [("p2/e/handed-2".into(), 2), ("p3/e/handed-3".into(), 3)]
        );
        assert_eq!(r.session_of("p2/e/handed-2"), Some("A"));
        assert_eq!(r.event("p2/e/handed-2").unwrap()["type"], HANDED);
        // It is no turn of the run.
        assert_eq!(r.session_of_turn("p2/e", 0), None);
        // An event too many takes the hand-over with it.
        for n in 0..MAX_EVENTS as u64 {
            r.note("A", &format!("p8/e/{n}"), n, Kind::Completed, None, 10);
        }
        assert_eq!(of(&r, "M"), [("p3/e/handed-3".into(), 3)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_title_is_given_once_and_changed_only_by_a_rename() {
        let dir = temp("title");
        let mut r = Reports::open(&dir);
        r.open_run(&seen("A", "p2"), Some("Calendar".into()), 1);
        r.open_run(&seen("B", "p3"), Some("Calendar".into()), 1);
        r.open_run(&seen("A", "p2"), Some("Generated again".into()), 2);
        assert_eq!(r.run("A").unwrap().title, "Calendar");
        r.renamed("p2", " Leave calendar ");
        r.renamed("p2", "  ");
        r.closed("A", 3);
        // The pane of a closed run says nothing about it any more.
        r.renamed("p2", "Stranger");
        r.came_up("A", "p9", 4);
        let r = Reports::open(&dir);
        assert_eq!(r.run("A").unwrap().title, "Leave calendar");
        assert_eq!(r.run("B").unwrap().title, "Calendar");
        assert_eq!(r.open_titles("m").len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_answer_is_delivered_once_and_kept_with_its_message() {
        let dir = temp("reply");
        let mut r = Reports::open(&dir);
        r.open_run(&seen("A", "p2"), None, 1);
        r.note("A", "p2/e/1", 1, Kind::Completed, Some("Open a PR?"), 2);
        assert!(r.is_new_reply("p2/e/1", "r1"));
        r.replied("p2/e/1", "r1", "Yes", "Open a PR?", 3);
        assert!(!r.is_new_reply("p2/e/1", "r1"));
        assert!(r.is_new_reply("p2/e/1", "r2"));
        // The same answer sent again after a restart is known too.
        assert!(!Reports::open(&dir).is_new_reply("p2/e/1", "r1"));
        let e = r.event("p2/e/1").unwrap();
        assert_eq!(e["replies"][0]["text"], "Yes");
        let text = reply_text("p2/e/1", 1, "Open a PR?\nOr wait?", "Yes");
        assert!(text.starts_with("[deck:reply-to turn 1 (event p2/e/1)]"));
        assert!(text.contains("\n> Open a PR?\n> Or wait?\n\nYes"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_closed_runs_go_open_ones_stay() {
        let dir = temp("prune");
        let mut r = Reports::open(&dir);
        r.open_run(&seen("open", "p0"), None, 0);
        for n in 0..MAX_CLOSED {
            r.runs.insert(
                format!("s{n}"),
                Run {
                    closed_ms: Some(1),
                    touched_ms: 10 + n as u64,
                    events: vec![format!("e{n}")],
                    ..Run::default()
                },
            );
            r.by_event.insert(format!("e{n}"), format!("s{n}"));
        }
        r.open_run(&seen("last", "p1"), None, 5000);
        r.closed("last", 5001);
        assert!(r.run("open").is_some() && r.run("last").is_some());
        assert!(r.run("s0").is_none() && r.session_of("e0").is_none());
        assert!(r.run("s1").is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
