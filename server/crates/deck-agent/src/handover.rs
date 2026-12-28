//! The messages a host still has when a newer host runs its pane (the server
//! was started again and began the pane anew): a file beside the socket, which
//! the newer one takes. Their uuids stay, so none is taken twice.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// A conversation that was not on disk has no successor to know it by: for so
/// long the pane's next host is taken for it.
const SOON_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    /// As `claude` reads it.
    pub line: String,
    /// The edited message, and where the conversation is cut for it.
    pub edit: bool,
    pub at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    pub session: String,
    /// The conversation is on disk.
    pub exists: bool,
    pub at_ms: u64,
    /// Oldest first.
    pub messages: Vec<Message>,
}

impl Left {
    /// Whether the host that has `session` now is the one they are for.
    pub fn is_for(&self, session: &str, now_ms: u64) -> bool {
        self.session == session || (!self.exists && now_ms < self.at_ms + SOON_MS)
    }

    fn to_json(&self) -> Value {
        let messages: Vec<Value> = self
            .messages
            .iter()
            .map(|m| json!({ "id": m.id, "line": m.line, "edit": m.edit, "at": m.at }))
            .collect();
        json!({ "session": self.session, "exists": self.exists, "at_ms": self.at_ms, "messages": messages })
    }

    fn from_json(text: &str) -> Option<Left> {
        let v: Value = serde_json::from_str(text).ok()?;
        let string = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
        let messages = v["messages"].as_array()?.iter().filter_map(|m| {
            Some(Message {
                id: string(m, "id")?,
                line: string(m, "line")?,
                edit: m["edit"] == true,
                at: string(m, "at"),
            })
        });
        Some(Left {
            session: string(&v, "session")?,
            exists: v["exists"] == true,
            at_ms: v["at_ms"].as_u64()?,
            messages: messages.collect(),
        })
    }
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

/// Leaves them there, after those another host left that nobody took.
pub fn leave(file: &Path, mut left: Left) -> io::Result<()> {
    if let Some(before) = take(file).filter(|b| b.is_for(&left.session, left.at_ms)) {
        let mut messages = before.messages;
        messages.retain(|m| left.messages.iter().all(|l| l.id != m.id));
        messages.append(&mut left.messages);
        left.messages = messages;
    }
    let tmp = own(file, "new");
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&tmp).and_then(|mut out| {
        out.write_all(left.to_json().to_string().as_bytes())?;
        out.sync_all()
    });
    let done = written.and_then(|()| fs::rename(&tmp, file));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// What was left, for whoever comes first.
pub fn take(file: &Path) -> Option<Left> {
    let mine = own(file, "taken");
    fs::rename(file, &mine).ok()?;
    let text = fs::read_to_string(&mine);
    let _ = fs::remove_file(&mine);
    Left::from_json(&text.ok()?)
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
        leave(&file, one.clone()).unwrap();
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

    #[test]
    fn a_second_host_adds_its_own() {
        let (dir, file) = place("second");
        leave(&file, left("s", &["a", "b"])).unwrap();
        leave(&file, left("s", &["b", "c"])).unwrap();
        assert_eq!(take(&file), Some(left("s", &["a", "b", "c"])));
        fs::remove_dir_all(dir).unwrap();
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
    fn panes_have_files_of_their_own() {
        let of = |pane| file(Path::new("/d/s.sock"), pane);
        assert_eq!(of("w1:p2"), Path::new("/d/s.sock.left-w1_3ap2"));
        assert_ne!(of("a:b"), of("a_b"));
    }
}
