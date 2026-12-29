//! What a host still has when it ends before its pane does (the server was
//! stopped, or a newer host runs the pane): a file beside the socket, which the
//! pane's next host takes. Messages keep their uuids, so none is taken twice.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::courier::{Kind, Order};
use crate::{message_id, proto, Op, Status, Tracker};

/// The next host soon after the last one: a conversation that was not on disk
/// has no other sign to be known by, and nothing goes on by itself later.
const SOON_MS: u64 = 10 * 60 * 1000;
/// A turn that was cut so often in a row is not begun again: it may be what
/// stops the server.
const CUTS: u32 = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    /// As `claude` reads it.
    pub line: String,
    /// The edited message, and where the conversation is cut for it.
    pub edit: bool,
    pub at: Option<String>,
    /// Not of a user: it goes on with a turn that was cut, so many times in a
    /// row by now.
    pub go_on: Option<u32>,
    /// The user interrupted it before its turn had begun.
    pub stopped: bool,
    /// No `claude` was allowed to have it yet.
    pub held: bool,
}

/// The end of the newest turn: which event of which host it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Last {
    pub epoch: String,
    pub seq: u64,
    pub msg: Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Left {
    pub session: String,
    /// The conversation is on disk.
    pub exists: bool,
    pub at_ms: u64,
    /// Oldest first.
    pub messages: Vec<Message>,
    /// If no turn began since.
    pub last: Option<Last>,
    /// The next host is to open `session`, whatever it was started with.
    pub open: bool,
    pub model: Option<String>,
    pub mode: Option<String>,
    /// Whose program it was, if not Claude's.
    pub provider: Option<String>,
}

/// What became of the turn when its `claude` was stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cut {
    /// It had ended.
    No,
    /// The user had interrupted it.
    Interrupted,
    /// It goes on with these words.
    GoOn(String),
}

impl Cut {
    pub fn of(tracker: &Tracker, interrupted: bool) -> Cut {
        let runs = tracker.status() != Status::Idle || tracker.turn_begun();
        if !runs && tracker.helpers() == 0 {
            return Cut::No;
        }
        if interrupted {
            return Cut::Interrupted;
        }
        Cut::GoOn(go_on_text(&tracker.open_tools()))
    }
}

/// `asked`: the tools it waited for an answer about.
pub fn go_on_text(asked: &[&str]) -> String {
    let mut text = String::from(
        "deck-server was restarted and cut your turn off. Go on where you were. \
A tool call without a result may have run in part: check before you repeat it.",
    );
    if !asked.is_empty() {
        text.push_str(&format!(
            " What you asked the user with {} was not answered and is closed: make that call again to ask.",
            asked.join(", ")
        ));
    }
    text
}

/// The end of a turn that was cut and does not go on.
pub fn cut_result(session: &str, why: &str) -> Value {
    json!({ "type": "result", "subtype": "error_during_execution", "is_error": true,
        "session_id": session,
        "result": format!("deck-server was restarted and cut this turn off. It does not go on by itself: {why}.") })
}

/// What starts a pane again when its server does. The model and the mode are in
/// it for a server that is older than the file above, and for one that was
/// killed. Not the mode that asks for nothing: only the host's file, which is
/// used at once, brings that back.
pub fn resume_argv(session: &str, (model, mode): (Option<String>, Option<String>)) -> Vec<String> {
    let mut argv = ["deck-server", "agent", "--resume", session]
        .map(String::from)
        .to_vec();
    // (The server refuses a command with one of these.)
    let bad = |c: char| c.is_control() || c == '\'';
    if let Some(model) = model.filter(|m| !m.is_empty() && !m.contains(bad)) {
        argv.extend(["--model".to_string(), model]);
    }
    let kept =
        |m: &String| m != "bypassPermissions" && proto::set_permission_mode("check", m).is_ok();
    if let Some(mode) = mode.filter(kept) {
        argv.extend(["--permission-mode".to_string(), mode]);
    }
    argv
}

/// The message that goes on with a turn cut for the `cuts`th time in a row.
pub fn go_on(id: &str, text: &str, cuts: u32) -> Message {
    Message {
        id: id.into(),
        line: proto::user_message(text, &[], Some(id)).unwrap_or_default(),
        go_on: Some(cuts),
        ..Message::default()
    }
}

/// What the next host does with a "go on".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoOn {
    Yes,
    TooLate,
    TooOften,
}

impl Left {
    /// Whether the host that has `session` now is the one they are for.
    pub fn is_for(&self, session: &str, now_ms: u64) -> bool {
        self.session == session || (!self.exists && !self.is_late(now_ms))
    }

    /// Whether so much time went by that nothing goes on by itself. (Not if
    /// the clock was set back.)
    pub fn is_late(&self, now_ms: u64) -> bool {
        now_ms >= self.at_ms.saturating_add(SOON_MS)
    }

    pub fn goes_on(&self, cuts: u32, now_ms: u64) -> GoOn {
        if self.is_late(now_ms) {
            GoOn::TooLate
        } else if cuts > CUTS {
            GoOn::TooOften
        } else {
            GoOn::Yes
        }
    }

    /// The conversation a host opens that was started for `resume`. Without
    /// one its pane was saved before the first turn had begun.
    pub fn opens(&self, resume: Option<&str>, now_ms: u64) -> Option<&str> {
        let first = resume.is_none() && self.exists && !self.is_late(now_ms);
        (self.open || first)
            .then_some(self.session.as_str())
            .filter(|s| crate::valid_session_id(s))
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
            && self.last.is_none()
            && !self.open
            && self.model.is_none()
            && self.mode.is_none()
    }

    /// The same after what an earlier host left and nobody took.
    pub fn after(mut self, before: Option<Left>) -> Left {
        let Some(before) = before.filter(|b| b.is_for(&self.session, self.at_ms)) else {
            return self;
        };
        let mut messages = before.messages;
        messages.retain(|m| self.messages.iter().all(|l| l.id != m.id));
        if self.messages.iter().any(|m| m.edit || m.go_on.is_some()) {
            // One of each is enough: the later.
            messages.retain(|m| !m.edit && m.go_on.is_none());
        }
        messages.append(&mut self.messages);
        // The conversation is opened for an edit before anything is said.
        messages.sort_by_key(|m| (!m.edit, m.go_on.is_none()));
        self.messages = messages;
        self.last = self.last.or(before.last);
        self.open |= before.open;
        self.model = self.model.or(before.model);
        self.mode = self.mode.or(before.mode);
        self.provider = self.provider.or(before.provider);
        self
    }

    /// Adds an order that never reached the pane's host.
    pub fn order(&mut self, order: &Order) {
        if order.kind == Kind::Interrupt {
            // For the turn that was cut, else for all of the user's that waits.
            let cut = self.messages.iter().any(|m| m.go_on.is_some());
            let its = |m: &&mut Message| match cut {
                true => m.go_on.is_some(),
                false => !crate::echoes::is_signal(&m.line),
            };
            let all = self.messages.iter_mut().filter(its);
            all.for_each(|m| m.stopped = true);
        }
        if order.kind != Kind::Lasting {
            return;
        }
        let id = |id: Option<String>, line: &str, n: usize| {
            id.unwrap_or_else(|| message_id(&format!("order {} {n} {line}", self.at_ms)))
        };
        let n = self.messages.len();
        match Op::from_line(&order.line) {
            Ok(Op::Send {
                text,
                images,
                id: i,
            }) => {
                let id = id(i, &order.line, n);
                if let Ok(line) = proto::user_message(&text, &images, Some(&id)) {
                    self.messages.push(Message {
                        id,
                        line,
                        ..Message::default()
                    });
                }
            }
            Ok(Op::Rewind {
                at,
                text,
                images,
                id: i,
            }) => {
                let id = id(i, &order.line, n);
                if let Ok(line) = proto::user_message(&text, &images, Some(&id)) {
                    self.messages.retain(|m| !m.edit && m.go_on.is_none());
                    let edit = Message {
                        id,
                        line,
                        edit: true,
                        at,
                        ..Message::default()
                    };
                    self.messages.insert(0, edit);
                }
            }
            Ok(Op::Resume { session_id }) => {
                let (at_ms, model, mode) = (self.at_ms, self.model.take(), self.mode.take());
                *self = Left {
                    session: session_id,
                    exists: true,
                    at_ms,
                    open: true,
                    model,
                    mode,
                    ..Left::default()
                };
            }
            Ok(Op::Set {
                model,
                permission_mode,
            }) => {
                if let Some(model) = model {
                    self.model = model;
                }
                self.mode = permission_mode.or(self.mode.take());
            }
            _ => {}
        }
    }

    fn to_json(&self) -> Value {
        let messages: Vec<Value> = self
            .messages
            .iter()
            .map(|m| {
                let mut v = json!({ "id": m.id, "line": m.line, "edit": m.edit, "at": m.at });
                if let Some(cuts) = m.go_on {
                    v["go_on"] = json!(cuts);
                }
                if m.stopped {
                    v["stopped"] = json!(true);
                }
                if m.held {
                    v["held"] = json!(true);
                }
                v
            })
            .collect();
        let mut v = json!({ "session": self.session, "exists": self.exists, "at_ms": self.at_ms, "messages": messages });
        let mut more = Map::new();
        if let Some(l) = &self.last {
            let last = json!({ "epoch": l.epoch, "seq": l.seq, "msg": l.msg });
            more.insert("last".into(), last);
        }
        let more_of_it = [
            ("model", &self.model),
            ("mode", &self.mode),
            ("provider", &self.provider),
        ];
        for (key, text) in more_of_it {
            if let Some(text) = text {
                more.insert(key.into(), json!(text));
            }
        }
        if self.open {
            more.insert("open".into(), json!(true));
        }
        if let Some(fields) = v.as_object_mut() {
            fields.append(&mut more);
        }
        v
    }

    fn from_json(text: &str) -> Option<Left> {
        let mut v: Value = serde_json::from_str(text).ok()?;
        let string = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
        let messages = v["messages"].as_array()?.iter().filter_map(|m| {
            Some(Message {
                id: string(m, "id")?,
                line: string(m, "line")?,
                edit: m["edit"] == true,
                at: string(m, "at"),
                go_on: m["go_on"].as_u64().map(|n| n as u32),
                stopped: m["stopped"] == true,
                held: m["held"] == true,
            })
        });
        let messages = messages.collect();
        let last = v.get_mut("last").map(Value::take).and_then(|mut l| {
            Some(Last {
                epoch: string(&l, "epoch")?,
                seq: l["seq"].as_u64()?,
                msg: Some(l["msg"].take()).filter(Value::is_object)?,
            })
        });
        Some(Left {
            session: string(&v, "session")?,
            exists: v["exists"] == true,
            at_ms: v["at_ms"].as_u64()?,
            messages,
            last,
            open: v["open"] == true,
            model: string(&v, "model"),
            mode: string(&v, "mode"),
            provider: string(&v, "provider"),
        })
    }
}

/// The key under which a `result` that a host took over names its event.
const FROM: &str = "deck_from";

impl Last {
    /// The newest turn's end in what a host kept, unless another turn began.
    pub fn of(entry: Option<(u64, Value)>, epoch: &str, tracker: &Tracker) -> Option<Last> {
        if tracker.status() != Status::Idle || tracker.turn_begun() {
            return None;
        }
        let (seq, mut msg) = entry?;
        // It may have been taken over itself.
        let from = origin(&msg).map(|(e, s)| (e.to_string(), s));
        if let Some(fields) = msg.as_object_mut() {
            fields.remove(FROM);
        }
        let (epoch, seq) = from.unwrap_or_else(|| (epoch.to_string(), seq));
        Some(Last { epoch, seq, msg })
    }

    /// As an event of the next host. `late`: nothing goes on from it.
    pub fn event(self, late: bool) -> Value {
        let mut msg = self.msg;
        msg[FROM] = json!({ "epoch": self.epoch, "seq": self.seq, "late": late });
        msg
    }
}

/// The host and event a `result` came from, if another host took it over.
pub fn origin(msg: &Value) -> Option<(&str, u64)> {
    let from = msg.get(FROM)?;
    Some((from["epoch"].as_str()?, from["seq"].as_u64()?))
}

/// Whether it was taken over so late that nothing goes on by itself.
pub fn is_late(msg: &Value) -> bool {
    msg.pointer("/deck_from/late") == Some(&Value::Bool(true))
}

/// The file of one pane; the server removes it with the pane.
pub fn file(socket: &Path, pane_id: &str) -> PathBuf {
    let mut name = socket.file_name().unwrap_or_default().to_os_string();
    name.push(".left-");
    for b in pane_id.bytes() {
        if b.is_ascii_alphanumeric() {
            name.push((b as char).to_string());
        } else {
            name.push(format!("_{b:02x}"));
        }
    }
    socket.with_file_name(name)
}

/// Leaves it there, in place of what there was: at every moment there is one
/// whole file. (`Left::after` first, if that is not this host's own.) `sync`:
/// also for a machine that goes down.
pub fn leave(file: &Path, left: &Left, sync: bool) -> io::Result<()> {
    let tmp = own(file, "new");
    let _ = fs::remove_file(&tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&tmp).and_then(|mut out| {
        out.write_all(left.to_json().to_string().as_bytes())?;
        if sync {
            out.sync_all()?;
        }
        Ok(())
    });
    let done = written.and_then(|()| fs::rename(&tmp, file));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// What is there, without taking it.
pub fn look(file: &Path) -> Option<Left> {
    Left::from_json(&fs::read_to_string(file).ok()?)
}

/// What was left, for whoever comes first.
pub fn take(file: &Path) -> Option<Left> {
    let mine = own(file, "taken");
    fs::rename(file, &mine).ok()?;
    let text = fs::read_to_string(&mine);
    let _ = fs::remove_file(&mine);
    Left::from_json(&text.ok()?)
}

/// Removes what is there for a pane: its file, and what a host that was
/// killed while it wrote or read one left beside it.
pub fn remove(file: &Path) {
    let _ = fs::remove_file(file);
    tidy(file, Duration::ZERO);
}

/// The second of these only, if untouched for `age` (another host may be at it
/// now).
pub fn tidy(file: &Path, age: Duration) {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return;
    };
    let ours = format!("{}.", name.to_string_lossy());
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let part = name.starts_with(&ours) && (name.ends_with("-new") || name.ends_with("-taken"));
        let old = || {
            let at = entry.metadata().and_then(|m| m.modified()).ok()?;
            Some(at.elapsed().unwrap_or_default() >= age)
        };
        if part && old() == Some(true) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn own(file: &Path, what: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{what}", std::process::id()));
    file.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(session: &str, ids: &[&str]) -> Left {
        Left {
            session: session.into(),
            exists: true,
            at_ms: 1_000,
            messages: ids
                .iter()
                .map(|id| Message {
                    id: id.to_string(),
                    line: format!("line {id}"),
                    ..Message::default()
                })
                .collect(),
            ..Left::default()
        }
    }

    fn place(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("deck-left-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = file(&dir.join("s.sock"), "w1:p2");
        (dir, file)
    }

    #[test]
    fn what_is_left_is_taken_once() {
        let (dir, file) = place("once");
        assert_eq!(take(&file), None);
        let mut one = left("s", &["a"]);
        one.messages[0].edit = true;
        one.messages[0].at = Some("cut".into());
        leave(&file, &one, true).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(take(&file), Some(one));
        assert_eq!(take(&file), None);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    fn ids(left: &Left) -> Vec<&str> {
        left.messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn a_second_host_adds_its_own() {
        let (dir, file) = place("second");
        leave(&file, &left("s", &["a", "b"]), false).unwrap();
        let before = look(&file);
        // Its first look, and what is still true later: what was taken since
        // is gone, what the host before it left is not.
        leave(
            &file,
            &left("s", &["b", "c", "d"]).after(before.clone()),
            false,
        )
        .unwrap();
        assert_eq!(ids(&look(&file).unwrap()), ["a", "b", "c", "d"]);
        leave(&file, &left("s", &["d"]).after(before), false).unwrap();
        assert_eq!(ids(&take(&file).unwrap()), ["a", "b", "d"]);
        // Of another conversation.
        let other = left("other", &["x"]).after(Some(left("s", &["a"])));
        assert_eq!(ids(&other), ["x"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_edit_taken_in_between_is_not_left_again() {
        let (dir, file) = place("edit");
        let mut first = left("s", &["edit", "a"]);
        first.messages[0].edit = true;
        first.messages[0].at = Some("cut".into());
        leave(&file, &first, false).unwrap();
        leave(&file, &left("s", &["a"]), false).unwrap();
        assert_eq!(take(&file), Some(left("s", &["a"])));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_is_read_by_older_and_newer_hosts() {
        let old = r#"{"session":"s","exists":true,"at_ms":1000,"messages":[{"id":"a","line":"line a","edit":false,"at":null}]}"#;
        assert_eq!(Left::from_json(old), Some(left("s", &["a"])));
        assert_eq!(
            left("s", &["a"]).to_json(),
            serde_json::from_str::<Value>(old).unwrap()
        );
        let mut full = left("s", &["a"]);
        full.messages.insert(0, go_on("g", "go", 2));
        full.messages[1].stopped = true;
        full.last = Some(Last {
            epoch: "1-2".into(),
            seq: 7,
            msg: json!({ "type": "result" }),
        });
        full.open = true;
        full.model = Some("m".into());
        full.mode = Some("plan".into());
        assert_eq!(
            Left::from_json(&full.to_json().to_string()),
            Some(full.clone())
        );
        // An older host gives `claude` the "go on" like any other message.
        let v = full.to_json();
        let line = v["messages"][0]["line"].as_str().unwrap();
        assert!(line.contains("\"uuid\":\"g\""), "{line}");
    }

    fn tracker(msgs: &[Value]) -> Tracker {
        let mut t = Tracker::default();
        for msg in msgs {
            t.observe(msg);
        }
        t
    }

    fn asks() -> Value {
        json!({ "type": "control_request", "request_id": "r",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } })
    }

    #[test]
    fn a_turn_that_was_cut_goes_on() {
        let user = json!({ "type": "user", "message": { "content": "do" }, "uuid": "u" });
        let result = json!({ "type": "result", "result": "done" });
        assert_eq!(Cut::of(&tracker(&[]), false), Cut::No);
        assert_eq!(
            Cut::of(&tracker(&[user.clone(), result.clone()]), false),
            Cut::No
        );
        assert_eq!(
            Cut::of(&tracker(std::slice::from_ref(&user)), false),
            Cut::GoOn(go_on_text(&[]))
        );
        let asked = Cut::of(&tracker(&[user.clone(), asks()]), false);
        assert_eq!(asked, Cut::GoOn(go_on_text(&["Bash"])));
        assert!(go_on_text(&["Bash"]).contains("with Bash was not answered"));
        // Never what the user had stopped.
        assert_eq!(
            Cut::of(&tracker(std::slice::from_ref(&user)), true),
            Cut::Interrupted
        );
        assert_eq!(
            Cut::of(&tracker(&[user.clone(), result.clone()]), true),
            Cut::No
        );
        // A subagent works on after the turn.
        let helper = json!({ "type": "system", "subtype": "task_started", "task_id": "h", "task_type": "local_agent" });
        let t = tracker(&[user, helper, result]);
        assert!(matches!(Cut::of(&t, false), Cut::GoOn(_)));
    }

    #[test]
    fn nothing_goes_on_by_itself_late_or_for_ever() {
        let l = left("s", &[]);
        assert_eq!(l.goes_on(1, 2_000), GoOn::Yes);
        assert_eq!(l.goes_on(CUTS, 2_000), GoOn::Yes);
        assert_eq!(l.goes_on(CUTS + 1, 2_000), GoOn::TooOften);
        assert_eq!(l.goes_on(1, 1_000 + SOON_MS), GoOn::TooLate);
        // The clock was set back.
        assert_eq!(l.goes_on(1, 0), GoOn::Yes);
    }

    #[test]
    fn a_turn_that_does_not_go_on_has_failed() {
        let msg = cut_result("s", "you had interrupted it");
        let t = tracker(&[json!({ "type": "assistant" }), msg.clone()]);
        assert_eq!(t.status(), Status::Idle);
        assert!(t.meter.turn_failed && !t.meter.api_failed && !t.meter.limit_hit);
        let end = crate::orchestra::transition(&msg, None, &t.meter, false);
        assert_eq!(
            end.map(|(kind, _)| kind),
            Some(crate::orchestra::Kind::Failed)
        );
    }

    #[test]
    fn the_end_of_the_last_turn_keeps_its_name() {
        let result = json!({ "type": "result", "result": "done" });
        let t = tracker(std::slice::from_ref(&result));
        let last = Last::of(Some((9, result.clone())), "1-1", &t).unwrap();
        let event = last.event(false);
        assert_eq!(origin(&event), Some(("1-1", 9)));
        assert!(!is_late(&event));
        // Handed on once more by a host that only had it from there.
        let again = Last::of(Some((1, event)), "2-2", &t).unwrap();
        assert_eq!((again.epoch.as_str(), again.seq), ("1-1", 9));
        assert_eq!(again.msg, result);
        assert!(is_late(&again.event(true)));
        assert_eq!(origin(&result), None);
        let runs = tracker(&[json!({ "type": "assistant" })]);
        assert_eq!(Last::of(Some((9, result)), "1-1", &runs), None);
    }

    #[test]
    fn only_another_provider_than_claude_is_named() {
        let mut l = left("s", &["a"]);
        assert!(l.to_json().get("provider").is_none());
        l.provider = Some("demo".into());
        let read = Left::from_json(&l.to_json().to_string()).unwrap();
        assert_eq!(read, l);
        assert_eq!(
            left("s", &[]).after(Some(l)).provider.as_deref(),
            Some("demo")
        );
    }

    #[test]
    fn orders_no_host_read_are_left_too() {
        let order =
            |method: &str, params: Value| Order::new(&Op::from_request(method, &params).unwrap());
        let mut l = Left {
            at_ms: 5,
            ..Left::default()
        };
        l.order(&order("send", json!({ "text": "one" })));
        l.order(&order("send", json!({ "text": "one" })));
        l.order(&order(
            "set",
            json!({ "model": "opus", "permission_mode": "plan" }),
        ));
        l.order(&order("interrupt", json!({})));
        l.order(&order("rewind", json!({ "at": "cut", "text": "edited" })));
        assert_eq!(l.messages.len(), 3);
        assert!(l.messages[0].edit && l.messages[0].line.contains("edited"));
        assert_ne!(l.messages[1].id, l.messages[2].id);
        assert_eq!(
            (l.model.as_deref(), l.mode.as_deref()),
            (Some("opus"), Some("plan"))
        );
        // Another conversation is wanted: what was for this one is not for it.
        l.order(&order("resume", json!({ "session_id": "other" })));
        l.order(&order("send", json!({ "text": "two" })));
        assert_eq!(l.messages.len(), 1);
        assert_eq!(l.opens(Some("s"), 5), Some("other"));
    }

    #[test]
    fn a_pane_comes_back_with_its_model_and_mode_under_an_older_server_too() {
        let argv = |model: Option<&str>, mode: Option<&str>| {
            resume_argv("sid", (model.map(String::from), mode.map(String::from))).join(" ")
        };
        let plain = "deck-server agent --resume sid";
        assert_eq!(argv(None, None), plain);
        assert_eq!(
            argv(Some("opus[1m]"), Some("plan")),
            format!("{plain} --model opus[1m] --permission-mode plan")
        );
        assert_eq!(
            argv(Some("opus"), Some("bypassPermissions")),
            format!("{plain} --model opus")
        );
        // The server would refuse the first, and no host start with the second.
        assert_eq!(argv(Some("it's"), Some("no such")), plain);
    }

    #[test]
    fn an_interrupt_no_host_read_is_for_what_was_sent_before_it() {
        let order =
            |method: &str, params: Value| Order::new(&Op::from_request(method, &params).unwrap());
        let stopped = |l: &Left| l.messages.iter().map(|m| m.stopped).collect::<Vec<_>>();
        let mut l = left("s", &["kept"]);
        l.order(&order("send", json!({ "text": "one" })));
        l.order(&order("interrupt", json!({})));
        l.order(&order("send", json!({ "text": "two" })));
        assert_eq!(stopped(&l), [true, true, false]);
        // Not for what a worker's end has to say.
        let mut l = left("s", &["kept"]);
        l.order(&order(
            "send",
            json!({ "text": "[deck:worker-events] done" }),
        ));
        l.order(&order("interrupt", json!({})));
        assert_eq!(stopped(&l), [true, false]);
        // A turn ran: that one only.
        let mut l = left("s", &["kept"]);
        l.messages.insert(0, go_on("g", "go", 1));
        l.order(&order("interrupt", json!({})));
        assert_eq!(stopped(&l), [true, false]);
    }

    #[test]
    fn a_pane_saved_before_its_first_turn_finds_its_conversation() {
        let l = left("s", &[]);
        assert_eq!(l.opens(None, 2_000), Some("s"));
        assert_eq!(l.opens(Some("other"), 2_000), None);
        assert_eq!(l.opens(None, 1_000 + SOON_MS), None);
    }

    #[test]
    fn they_are_for_the_same_conversation() {
        let mut l = left("s", &["a"]);
        assert!(l.is_for("s", u64::MAX) && !l.is_for("other", 1_000));
        // Its first message never arrived: the next host began a new one.
        l.exists = false;
        assert!(l.is_for("other", 1_000) && !l.is_for("other", 1_000 + SOON_MS));
    }

    #[test]
    fn what_a_killed_host_left_beside_the_file_is_removed() {
        let dir = std::env::temp_dir().join(format!("deck-left-{}-parts", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let at = |pane: &str| file(&dir.join("herdr.sock"), pane);
        let part = |pane: &str, what: &str| {
            let mut name = at(pane).into_os_string();
            name.push(format!(".7-{what}"));
            PathBuf::from(name)
        };
        let (mine, other) = (
            [part("w1:p1", "new"), part("w1:p1", "taken")],
            part("w1:p10", "new"),
        );
        for path in mine.iter().chain([&other, &at("w1:p1")]) {
            fs::write(path, "x").unwrap();
        }
        tidy(&at("w1:p1"), Duration::from_secs(60));
        assert!(mine.iter().all(|p| p.exists()), "a host may be at them now");
        tidy(&at("w1:p1"), Duration::ZERO);
        assert!(!mine.iter().any(|p| p.exists()));
        assert!(at("w1:p1").exists() && other.exists());
        remove(&at("w1:p1"));
        assert!(!at("w1:p1").exists() && other.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn panes_have_files_of_their_own() {
        let of = |pane| file(Path::new("/d/s.sock"), pane);
        assert_eq!(of("w1:p2"), Path::new("/d/s.sock.left-w1_3ap2"));
        assert_ne!(of("a:b"), of("a_b"));
    }
}
