//! `deck.secrets.*`: the one environment file Claude Code reads on this
//! machine, `<home>/.claude/.env`, for Deck's PREFERENCES › SECRETS.
//!
//! * `deck.secrets.read {}` → `{path, exists, text, version}`;
//! * `deck.secrets.replace {text, was}` → `{path, replaced}`: writes only over
//!   the version `was` that a read gave; `replaced: false` is a conflict, and
//!   nothing was written. A method of its own, not a parameter of `write`: a
//!   deck-server that does not know it refuses, and cannot miss the condition;
//! * `deck.secrets.write {text}` → `{path}`: over whatever is there, for a
//!   Deck from before `replace`.
//!
//! There is no path parameter: nothing but that file can be read or written
//! through these. A write goes to a temporary file next to it and is renamed
//! over it, so a reader never sees half a file; on Unix the file is 0600.
//!
//! Each connection has a bridge, a process of its own, so writers take turns
//! by a lock on a file beside it: between the comparison and the write no
//! other one of these comes in. What does not take that lock is not held off:
//! an editor, Claude Code or an older deck-server that writes in this moment
//! is overwritten; all they wrote before it is a conflict. The lock is waited
//! for without a limit, so a write may still land after its caller gave up; it
//! compares first then, too. A link in the place of the file is read through
//! and replaced by a file.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::lock_file;
use crate::replace::{replace_file, Access};

/// The largest file read or written.
pub const MAX_BYTES: usize = 256 * 1024;

/// `<home>/.claude/.env`.
pub fn env_path(home: &Path) -> PathBuf {
    home.join(".claude").join(".env")
}

/// What the writers of that file lock. Not the file itself: each write puts a new one there.
fn lock_path(home: &Path) -> PathBuf {
    home.join(".claude").join(".env.lock")
}

fn home() -> crate::Result<PathBuf> {
    crate::home_dir().ok_or_else(|| "no home folder on this machine".to_string())
}

/// The file as it is, `None`: there is none. All else that keeps it from being read is an error.
fn current(path: &Path) -> crate::Result<Option<String>> {
    let shown = path.display();
    let absent = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    match std::fs::metadata(path) {
        Err(e) if absent(&e) => return Ok(None),
        Err(e) => return Err(format!("{shown}: {e}")),
        Ok(m) if !m.is_file() => return Err(format!("{shown} is not a file")),
        Ok(m) if m.len() > MAX_BYTES as u64 => {
            return Err(format!("{shown} is larger than {} KB", MAX_BYTES / 1024))
        }
        Ok(_) => {}
    }
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{shown} is not UTF-8 text")),
        Err(e) if absent(&e) => Ok(None),
        Err(e) => Err(format!("{shown}: {e}")),
    }
}

/// Tells one state of the file from another: its text, or that there is none
/// (an empty file is another state). Made from the values: for no log and no error.
fn version(text: Option<&str>) -> String {
    match text {
        Some(text) => crate::hex(&Sha256::digest(text.as_bytes())),
        None => "absent".to_string(),
    }
}

/// `deck.secrets.read` against `home`.
pub fn read_in(home: &Path) -> crate::Result<Value> {
    let path = env_path(home);
    let text = current(&path)?;
    Ok(json!({
        "path": path.to_string_lossy(),
        "exists": text.is_some(),
        "version": version(text.as_deref()),
        "text": text.unwrap_or_default(),
    }))
}

/// `deck.secrets.write {text}` against `home`. It does not read what is there: it may be what cannot be read.
pub fn write_in(home: &Path, text: &str) -> crate::Result<Value> {
    fits(text)?;
    let _turn = lock_file(&lock_path(home))?;
    let path = env_path(home);
    put(&path, text)?;
    Ok(json!({ "path": path.to_string_lossy() }))
}

/// `deck.secrets.replace {text, was}` against `home`.
pub fn replace_in(home: &Path, text: &str, was: &str) -> crate::Result<Value> {
    fits(text)?;
    let _turn = lock_file(&lock_path(home))?;
    let path = env_path(home);
    let now = current(&path)?;
    let same = version(now.as_deref()) == was;
    if same {
        put(&path, text)?;
    }
    // (Asked again after its answer was lost: the text is there.)
    let there = same || now.as_deref() == Some(text);
    Ok(json!({ "path": path.to_string_lossy(), "replaced": there }))
}

fn fits(text: &str) -> crate::Result<()> {
    if text.len() > MAX_BYTES {
        return Err(format!("the file may be at most {} KB", MAX_BYTES / 1024));
    }
    if text.contains('\0') {
        return Err("the text has a NUL byte".to_string());
    }
    Ok(())
}

fn put(path: &Path, text: &str) -> crate::Result<()> {
    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(format!("{} is a folder", path.display()));
    }
    replace_file(path, text.as_bytes(), Access::Owner)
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
    let given = |key: &str| {
        let value = params.get(key).and_then(Value::as_str);
        value.ok_or_else(|| format!("{key} is required"))
    };
    match method {
        "read" => read_in(&home()?),
        "replace" => {
            let (text, was) = (given("text")?, given("was")?);
            replace_in(&home()?, text, was)
        }
        "write" => {
            let text = given("text")?;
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
        assert_eq!(beside(&h), [".env", ".env.lock"]);
        assert_eq!(std::fs::read(lock_path(&h)).unwrap(), b"");
    }

    /// All that lies in the folder of the file.
    fn beside(home: &Path) -> Vec<String> {
        let all = std::fs::read_dir(home.join(".claude")).unwrap();
        let mut names: Vec<_> = all
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn version_in(home: &Path) -> String {
        read_in(home).unwrap()["version"].as_str().unwrap().into()
    }

    fn replaced(home: &Path, text: &str, was: &str) -> bool {
        replace_in(home, text, was).unwrap()["replaced"]
            .as_bool()
            .unwrap()
    }

    #[test]
    fn a_file_is_replaced_only_in_the_version_that_was_read() {
        let h = home();
        let absent = version_in(&h);
        assert!(replaced(&h, "A=1\n", &absent), "made where there was none");
        let first = version_in(&h);
        assert!(
            !replaced(&h, "A=2\n", &absent),
            "one was made there meanwhile"
        );
        assert!(replaced(&h, "A=3\n", &first));
        assert!(!replaced(&h, "A=4\n", &first), "it changed meanwhile");
        assert_eq!(read_in(&h).unwrap()["text"], "A=3\n");
        assert!(replaced(&h, "A=3\n", &first), "asked again: it is there");

        let third = version_in(&h);
        std::fs::remove_file(env_path(&h)).unwrap();
        assert!(
            !replaced(&h, "A=5\n", &third),
            "it was deleted there meanwhile"
        );
        assert!(!env_path(&h).exists());
        assert_eq!(version_in(&h), absent);
        std::fs::write(env_path(&h), "").unwrap();
        assert_ne!(version_in(&h), absent, "an empty file is a file");
        assert_eq!(beside(&h), [".env", ".env.lock"]);
    }

    #[test]
    fn what_cannot_be_read_is_not_replaced_only_written() {
        let h = home();
        write_in(&h, "A=1\n").unwrap();
        let was = version_in(&h);
        let big = "x".repeat(MAX_BYTES + 1).into_bytes();
        for there in [b"A=\xff\xfe\n".to_vec(), big] {
            std::fs::write(env_path(&h), &there).unwrap();
            assert!(replace_in(&h, "A=2\n", "absent").is_err());
            let e = replace_in(&h, "A=2\n", &was).unwrap_err();
            assert!(!e.contains(&was) && !e.contains("A="), "{e}");
            assert_eq!(std::fs::read(env_path(&h)).unwrap(), there);
        }
        write_in(&h, "A=2\n").unwrap();
        assert_eq!(read_in(&h).unwrap()["text"], "A=2\n");

        std::fs::remove_file(env_path(&h)).unwrap();
        std::fs::create_dir(env_path(&h)).unwrap();
        assert!(replace_in(&h, "A=3\n", "absent").is_err());
        assert!(write_in(&h, "A=3\n").unwrap_err().contains("is a folder"));
        assert!(env_path(&h).is_dir());
    }

    /// The text of one writer: long, so that a mix of two would show, and new
    /// in each round: writing what is there already would not change the version.
    fn text_of(writer: usize, round: usize) -> String {
        format!("WRITER_{writer}={round}\n").repeat(2000)
    }

    #[test]
    fn of_two_writers_with_one_version_one_wins_whole() {
        let h = home();
        for round in 0..30 {
            // Every other time there is no file yet.
            let _ = (round % 2 == 0).then(|| std::fs::remove_file(env_path(&h)));
            let was = version_in(&h);
            let start = std::sync::Barrier::new(2);
            let won = std::thread::scope(|s| {
                let writers = [0, 1].map(|w| {
                    let (h, was, start) = (&h, &was, &start);
                    s.spawn(move || {
                        start.wait();
                        replaced(h, &text_of(w, round), was)
                    })
                });
                writers.map(|w| w.join().unwrap())
            });
            assert_ne!(won[0], won[1], "round {round}");
            let winner = usize::from(won[1]);
            assert_eq!(read_in(&h).unwrap()["text"], text_of(winner, round));
        }
        assert_eq!(beside(&h), [".env", ".env.lock"]);
    }

    /// The writers of two connections are two processes: this test runs itself
    /// as each of them, and lets them go on together.
    #[test]
    fn of_two_processes_with_one_version_one_wins_whole() {
        const HOME: &str = "DECK_TEST_VAULT_HOME";
        const WRITER: &str = "DECK_TEST_VAULT_WRITER";
        if let Some(h) = std::env::var_os(HOME).map(PathBuf::from) {
            let writer: usize = std::env::var(WRITER).unwrap().parse().unwrap();
            let was = version_in(&h);
            std::fs::write(h.join(format!("ready-{writer}")), "").unwrap();
            let won = replaced(&h, &text_of(writer, 0), &was);
            std::fs::write(h.join(format!("won-{writer}")), won.to_string()).unwrap();
            return;
        }
        let h = home();
        write_in(&h, "A=1\n").unwrap();
        let turn = lock_file(&lock_path(&h)).unwrap();
        let mut writers = [0, 1].map(|w: usize| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "secrets::tests::of_two_processes_with_one_version_one_wins_whole",
                ])
                .env(HOME, &h)
                .env(WRITER, w.to_string())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !(0..2).all(|w| h.join(format!("ready-{w}")).exists()) {
            assert!(
                std::time::Instant::now() < until,
                "the writers did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(turn);
        assert!(writers.iter_mut().all(|w| w.wait().unwrap().success()));
        let won = [0, 1].map(|w| std::fs::read_to_string(h.join(format!("won-{w}"))).unwrap());
        assert_ne!(won[0], won[1]);
        let winner = usize::from(won[1] == "true");
        assert_eq!(read_in(&h).unwrap()["text"], text_of(winner, 0));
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
        // Without its condition it must not turn into a plain write.
        for was in [
            json!({ "text": "A=1" }),
            json!({ "text": "A=1", "was": null }),
        ] {
            assert_eq!(call("replace", &was).unwrap_err(), "was is required");
        }
        assert!(call("delete", &json!({})).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let h = home();
        let rights = || std::fs::metadata(env_path(&h)).unwrap().permissions();
        write_in(&h, "A=1\n").unwrap();
        assert_eq!(rights().mode() & 0o777, 0o600);
        std::fs::set_permissions(env_path(&h), PermissionsExt::from_mode(0o644)).unwrap();
        assert!(replaced(&h, "A=2\n", &version_in(&h)));
        assert_eq!(rights().mode() & 0o777, 0o600);
    }
}
