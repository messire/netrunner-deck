//! `deck.secrets.*`: the one environment file Claude Code reads on this
//! machine, `<home>/.claude/.env`, for Deck's PREFERENCES › SECRETS.
//!
//! * `deck.secrets.read {}` → `{path, exists, text}`;
//! * `deck.secrets.write {text}` → `{path}`.
//!
//! There is no path parameter: nothing but that file can be read or written
//! through these. A write goes to a temporary file next to it and is renamed
//! over it, so a reader never sees half a file; on Unix the file is 0600.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The largest file read or written.
pub const MAX_BYTES: usize = 256 * 1024;

/// `<home>/.claude/.env`.
pub fn env_path(home: &Path) -> PathBuf {
    home.join(".claude").join(".env")
}

fn home() -> crate::Result<PathBuf> {
    crate::home_dir().ok_or_else(|| "no home folder on this machine".to_string())
}

/// `deck.secrets.read` against `home`.
pub fn read_in(home: &Path) -> crate::Result<Value> {
    let path = env_path(home);
    let shown = path.to_string_lossy().to_string();
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({ "path": shown, "exists": false, "text": "" }))
        }
        Err(e) => return Err(format!("{shown}: {e}")),
        Ok(m) if !m.is_file() => return Err(format!("{shown} is not a file")),
        Ok(m) if m.len() > MAX_BYTES as u64 => {
            return Err(format!("{shown} is larger than {} KB", MAX_BYTES / 1024))
        }
        Ok(_) => {}
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{shown}: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{shown} is not UTF-8 text"))?;
    Ok(json!({ "path": shown, "exists": true, "text": text }))
}

/// `deck.secrets.write {text}` against `home`.
pub fn write_in(home: &Path, text: &str) -> crate::Result<Value> {
    if text.len() > MAX_BYTES {
        return Err(format!("the file may be at most {} KB", MAX_BYTES / 1024));
    }
    if text.contains('\0') {
        return Err("the text has a NUL byte".to_string());
    }
    let path = env_path(home);
    let shown = path.to_string_lossy().to_string();
    let dir = path.parent().expect("<home>/.claude");
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if path.symlink_metadata().map(|m| m.is_dir()).unwrap_or(false) {
        return Err(format!("{shown} is a folder"));
    }
    let tmp = dir.join(format!(".env.deck-{}.tmp", std::process::id()));
    let written = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{shown}: {e}"));
    }
    Ok(json!({ "path": shown }))
}

/// The value of `name` in the text of that file, as Claude Code reads it:
/// `NAME=value`, an `export` before it or quotes around it are not part of it.
pub fn value_in(text: &str, name: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let line = line.trim();
        let (key, value) = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .split_once('=')?;
        if key.trim() != name {
            return None;
        }
        let value = value.trim();
        let bare = ['"', '\'']
            .iter()
            .find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q))
            .unwrap_or(value);
        Some(bare.to_string()).filter(|v| !v.is_empty())
    })
}

/// The secret `name` of this machine.
pub fn value(name: &str) -> crate::Result<String> {
    let file = read_in(&home()?)?;
    value_in(file["text"].as_str().unwrap_or(""), name)
        .ok_or_else(|| format!("{name} is not in this machine's KEY VAULT"))
}

/// All that is in that file, to be cut from what leaves the machine. Of a
/// short value only its name tells that it is a secret: `on` or `8080` are none.
pub fn known() -> crate::Result<Known> {
    let file = read_in(&home()?)?;
    Ok(known_in(file["text"].as_str().unwrap_or("")))
}

/// Does the name of a value in that file say that it is a secret? Else it may
/// be a model or a team as well, which other things are called by.
pub fn says_secret(name: &str) -> bool {
    let last = name.rsplit(['_', ':']).next().unwrap_or(name);
    let word = [
        "key",
        "pat",
        "pass",
        "pw",
        "pwd",
        "auth",
        "credential",
        "credentials",
    ];
    word.contains(&&*last.to_lowercase()) || deck_constructs::secrets::secret_name(name)
}

/// No secret, whatever its length: a folder, or what the name says is a setting.
fn plain(name: &str, value: &str) -> bool {
    let above = value.trim_start_matches(['~', '.']);
    let folder = match above.len() < value.len() {
        true => above.starts_with(['/', '\\']),
        false => value.starts_with('/') && value[1..].contains('/') && !value.contains(['+', '=']),
    };
    let last = name.rsplit('_').next().unwrap_or(name).to_lowercase();
    let setting = [
        "model", "dir", "path", "home", "host", "port", "user", "region", "name", "mode", "level",
    ];
    let drive = value.get(1..3).is_some_and(|d| d == ":\\" || d == ":/");
    drive || folder || setting.contains(&&*last)
}

/// `(vault:<name>, value)`
pub type Known = Vec<(String, String)>;

pub fn known_in(text: &str) -> Known {
    let names = text.lines().filter_map(|line| {
        let line = line.trim();
        let name = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .split_once('=')?;
        Some(name.0.trim()).filter(|n| !n.is_empty() && !n.starts_with('#'))
    });
    let all = names.filter_map(|n| Some((n, value_in(text, n)?)));
    let all = all.filter(|(n, v)| says_secret(n) || (v.len() >= 8 && !plain(n, v)));
    all.map(|(n, v)| (format!("vault:{n}"), v)).collect()
}

/// One `deck.secrets.<method>` request on this machine.
pub fn call(method: &str, params: &Value) -> crate::Result<Value> {
    match method {
        "read" => read_in(&home()?),
        "write" => {
            let text = params
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "text is required".to_string())?;
            write_in(&home()?, text)
        }
        other => Err(format!("unknown method deck.secrets.{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_cut_from_texts_is_told_by_its_name_or_length() {
        let text =
            "# A=commented-out-1\nexport KEY='long-enough-1'\nDB_PASSWORD=ab12\nPORT=8080\nX=\n\
MODEL=claude-large-20260101\nWORK=/srv/work\nAPP_KEY=/long/base64+x\nSMTP_PW=~Xk9\nA1=~Xk93hd82q\nA2=/k93hd82q\nA3=/k93/hd82q=\n\
B1=~/work/shop\nB2=../work/shop\nTEAM=backend-core\n";
        let known = known_in(text);
        let known: Vec<_> = known.iter().map(|(n, v)| (&**n, &**v)).collect();
        let want = [
            ("vault:KEY", "long-enough-1"),
            ("vault:DB_PASSWORD", "ab12"),
            ("vault:APP_KEY", "/long/base64+x"),
            ("vault:SMTP_PW", "~Xk9"),
            ("vault:A1", "~Xk93hd82q"),
            ("vault:A2", "/k93hd82q"),
            ("vault:A3", "/k93/hd82q="),
            ("vault:TEAM", "backend-core"),
        ];
        assert!(says_secret("vault:APP_KEY") && !says_secret("vault:TEAM"));
        assert_eq!(known, want);
    }

    #[test]
    fn one_secret_by_its_name() {
        let text = "# A=no\nA=1\nexport B = \"two words\"\nC='x=y'\nEMPTY=\nA=last\n";
        let v = |n| value_in(text, n);
        assert_eq!(v("A").as_deref(), Some("last"));
        assert_eq!(v("B").as_deref(), Some("two words"));
        assert_eq!(v("C").as_deref(), Some("x=y"));
        assert_eq!((v("EMPTY"), v("D")), (None, None));
    }
    use std::sync::atomic::{AtomicU64, Ordering};

    fn home() -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "deck-secrets-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_file_reads_as_empty() {
        let h = home();
        let r = read_in(&h).unwrap();
        assert_eq!(r["exists"], false);
        assert_eq!(r["text"], "");
        assert!(r["path"].as_str().unwrap().ends_with(".env"));
    }

    #[test]
    fn write_creates_the_folder_and_reads_back() {
        let h = home();
        assert!(!h.join(".claude").exists());
        let text = "# fake\nFAKE_KEY=not-a-secret\r\nexport OTHER=\"a b\"\n";
        let w = write_in(&h, text).unwrap();
        assert_eq!(w["path"], env_path(&h).to_string_lossy().as_ref());
        let r = read_in(&h).unwrap();
        assert_eq!(r["exists"], true);
        assert_eq!(r["text"], text);
        // Nothing else is left beside it.
        let names: Vec<_> = std::fs::read_dir(h.join(".claude"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(".env")]);
    }

    #[test]
    fn write_replaces_the_whole_file() {
        let h = home();
        write_in(&h, "A=1\nB=2\nC=3\n").unwrap();
        write_in(&h, "A=9\n").unwrap();
        assert_eq!(read_in(&h).unwrap()["text"], "A=9\n");
    }

    #[test]
    fn nul_bytes_and_big_files_are_refused() {
        let h = home();
        assert!(write_in(&h, "A=1\0\n").unwrap_err().contains("NUL"));
        assert!(write_in(&h, &"x".repeat(MAX_BYTES + 1)).is_err());
        assert!(!env_path(&h).exists());
        std::fs::create_dir_all(h.join(".claude")).unwrap();
        std::fs::write(env_path(&h), "x".repeat(MAX_BYTES + 1)).unwrap();
        assert!(read_in(&h).is_err());
    }

    #[test]
    fn write_needs_text_and_methods_are_fixed() {
        assert!(call("write", &json!({})).unwrap_err().contains("text"));
        assert!(call("delete", &json!({})).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let h = home();
        write_in(&h, "A=1\n").unwrap();
        let mode = std::fs::metadata(env_path(&h))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
