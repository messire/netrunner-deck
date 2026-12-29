//! What a session is bound by, on disk: the class it was raised to and the
//! projects it has seen. It is there before the call runs, and nothing takes
//! it back but a new session.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{strictest, Class, Who};

/// The folder under the server's data.
pub const FOLDER: &str = "session-class";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bound {
    pub class: Option<Class>,
    pub seen: Vec<String>,
}

fn file(data: &Path, session: &str) -> PathBuf {
    data.join(FOLDER).join(crate::task::file_name(session))
}

/// `Err`: there is something and nobody can read it, which is no "nothing".
pub fn read(data: &Path, session: &str) -> Result<Bound, String> {
    let path = file(data, session);
    let at = |e: String| format!("{}: {e}", path.display());
    match std::fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| at(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Bound::default()),
        Err(e) => Err(at(e.to_string())),
    }
}

/// Adds to what the session is bound by; on disk when it returns.
pub fn raise(
    data: &Path,
    session: &str,
    class: Option<Class>,
    seen: &[String],
) -> Result<Bound, String> {
    // Two calls of one session run at once.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut now = read(data, session)?;
    let was = now.clone();
    now.class = strictest([now.class, class]);
    now.seen.extend(seen.iter().cloned());
    now.seen.sort();
    now.seen.dedup();
    if now == was {
        return Ok(now);
    }
    let path = file(data, session);
    let at = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(data.join(FOLDER)).map_err(at)?;
    let text = serde_json::to_vec(&now).map_err(|e| e.to_string())?;
    super::write_whole(&path, &text).map_err(at)?;
    Ok(now)
}

/// A session that goes on with what another one said (a fork) is bound as it was.
pub fn carry(data: &Path, from: &str, to: &str) -> Result<(), String> {
    let was = read(data, from)?;
    raise(data, to, was.class, &was.seen).map(|_| ())
}

impl Bound {
    pub fn on(self, who: &mut Who) {
        who.class = strictest([who.class, self.class]);
        who.seen.extend(self.seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_goes_up_and_never_down() {
        let dir = std::env::temp_dir().join(format!("deck-bound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read(&dir, "s"), Ok(Bound::default()));
        raise(&dir, "s", Some(Class::Private), &["/w/acme".into()]).unwrap();
        raise(&dir, "s", Some(Class::Internal), &["/w/open".into()]).unwrap();
        let now = read(&dir, "s").unwrap();
        assert_eq!((now.class, now.seen.len()), (Some(Class::Private), 2));
        carry(&dir, "s", "fork").unwrap();
        assert_eq!(read(&dir, "fork"), Ok(now));
        assert_eq!(read(&dir, "new"), Ok(Bound::default()));
        std::fs::write(file(&dir, "s"), "{").unwrap();
        assert!(read(&dir, "s").is_err() && raise(&dir, "s", None, &[]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
