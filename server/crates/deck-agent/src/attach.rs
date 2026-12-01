//! Files a user attaches in Deck's chat.
//!
//! Deck uploads a file to the pane's server in chunks (`deck.agent.attach`,
//! the same connection as every other `deck.agent.*` call, local or remote).
//! The server writes it under [`dir`] on its machine, which is also the
//! machine `claude` runs on, and Deck names the saved path in the message.
//! The host starts `claude` with `--add-dir` [`dir`], so reading an attached
//! file needs no permission prompt.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Largest file one upload may grow to.
pub const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// Upload folders older than this are removed when a new upload starts.
pub const KEEP_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

/// Where attached files are kept on this machine (one folder per user).
pub fn dir() -> PathBuf {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    let user: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let name = if user.is_empty() {
        "deck-attachments".to_string()
    } else {
        format!("deck-attachments-{user}")
    };
    std::env::temp_dir().join(name)
}

/// Creates [`dir`] (owner-only on Unix) and returns it.
pub fn ensure_dir() -> io::Result<PathBuf> {
    let root = dir();
    fs::create_dir_all(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    }
    Ok(root)
}

/// An upload id Deck may choose: a short token of letters, digits, `-`, `_`.
pub fn valid_upload_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The file's own name, safe as one path component on every platform.
pub fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut name: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    name = name.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() || name == "." || name == ".." {
        name = "file".into();
    }
    // Windows device names (CON, NUL, COM1…) cannot be file names there.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        name.insert(0, '_');
    }
    if name.chars().count() > 120 {
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.chars().count() <= 16)
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let keep = 120 - ext.chars().count();
        name = name.chars().take(keep).collect::<String>() + &ext;
    }
    name
}

/// Writes `bytes` at `offset` of upload `upload`'s file `name` under `root`
/// and returns the file's path. Chunks come in order: the first one has
/// offset 0 (and starts the file afresh), each next one starts where the
/// file ends.
pub fn write_chunk(
    root: &Path,
    upload: &str,
    name: &str,
    offset: u64,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if !valid_upload_id(upload) {
        return Err(format!("not an upload id: {upload}"));
    }
    let end = offset.saturating_add(bytes.len() as u64);
    if end > MAX_FILE_BYTES {
        return Err(format!(
            "the file is larger than {} MB",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    let folder = root.join(upload);
    let path = folder.join(safe_name(name));
    let err = |e: io::Error| format!("{}: {e}", path.display());
    if offset == 0 {
        prune(root, KEEP_FOR);
        fs::create_dir_all(&folder).map_err(err)?;
    }
    let mut file = OpenOptions::new()
        .create(offset == 0)
        .write(true)
        .truncate(offset == 0)
        .append(offset != 0)
        .open(&path)
        .map_err(err)?;
    let len = file.metadata().map_err(err)?.len();
    if len != offset {
        return Err(format!("chunk at {offset}, but the file has {len} bytes"));
    }
    file.write_all(bytes).map_err(err)?;
    Ok(path)
}

/// Removes upload folders under `root` last changed more than `age` ago.
pub fn prune(root: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|d| d > age);
        if old && entry.path().is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("deck-attach-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_are_one_safe_component() {
        assert_eq!(safe_name("report.pdf"), "report.pdf");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\a\\notes.txt"), "notes.txt");
        assert_eq!(safe_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("trailing. "), "trailing");
        let long = format!("{}.json", "x".repeat(300));
        let cut = safe_name(&long);
        assert_eq!(cut.chars().count(), 120);
        assert!(cut.ends_with(".json"));
    }

    #[test]
    fn chunks_append_in_order() {
        let root = scratch("order");
        let p = write_chunk(&root, "u1", "a.txt", 0, b"hello ").unwrap();
        let q = write_chunk(&root, "u1", "a.txt", 6, b"world").unwrap();
        assert_eq!(p, q);
        assert_eq!(fs::read_to_string(&p).unwrap(), "hello world");
        // A chunk out of order is refused; a restart at 0 starts afresh.
        assert!(write_chunk(&root, "u1", "a.txt", 3, b"x").is_err());
        write_chunk(&root, "u1", "a.txt", 0, b"new").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "new");
        // A later chunk cannot create a file.
        assert!(write_chunk(&root, "u2", "b.txt", 5, b"x").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bad_ids_and_sizes_are_refused() {
        let root = scratch("refuse");
        assert!(write_chunk(&root, "../x", "a", 0, b"x").is_err());
        assert!(write_chunk(&root, "", "a", 0, b"x").is_err());
        assert!(write_chunk(&root, "u", "a", MAX_FILE_BYTES, b"x").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
