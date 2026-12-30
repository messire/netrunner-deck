//! The JSON files Deck keeps in its data dir (`preferences.json`,
//! `archive.json`, `quickhacks.json`, `uplink.json`): what the user cannot
//! get back is never written over because it could not be read.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

/// One such file, read once when Deck starts.
pub struct DataFile {
    path: PathBuf,
    /// Why it could not be read: it stays as it is until Deck starts again.
    unread: Option<String>,
}

impl DataFile {
    /// The file and its content; `None`: there is no file yet. Broken JSON is
    /// put aside as `<name>.bad-<time>`, and Deck starts with the default.
    pub fn open<T: DeserializeOwned + Default>(path: PathBuf) -> (DataFile, Option<T>) {
        let (content, unread) = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(content) => (Some(content), None),
                Err(err) => {
                    let aside = put_aside(&path);
                    tracing::warn!(path = %path.display(), %err, ?aside, "a broken data file; starting empty");
                    (Some(T::default()), aside.err().map(|e| e.to_string()))
                }
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => (None, None),
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "a data file cannot be read; it is left alone");
                (Some(T::default()), Some(err.to_string()))
            }
        };
        (DataFile { path, unread }, content)
    }

    pub fn save(&self, content: &impl Serialize) -> Result<(), String> {
        let at = self.path.display();
        if let Some(why) = &self.unread {
            return Err(format!(
                "{at} is not written: it could not be read when Deck started ({why})"
            ));
        }
        let text = serde_json::to_string_pretty(content).map_err(|e| e.to_string())?;
        let dir = self.path.parent().unwrap_or(Path::new(""));
        fs::create_dir_all(dir)
            .and_then(|()| replace(&self.path, text.as_bytes()))
            .map_err(|e| format!("write {at}: {e}"))
    }
}

fn put_aside(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut time = deck_accounts::archive::now_ms();
    loop {
        let aside = path.with_file_name(format!("{name}.bad-{time}"));
        if !aside.try_exists()? {
            return fs::rename(path, &aside).map(|()| aside);
        }
        time += 1;
    }
}

/// Whole or not at all, also when the machine stops meanwhile.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map, Value};

    type Content = Map<String, Value>;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("deck-data-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn open(dir: &Path) -> (DataFile, Option<Content>) {
        DataFile::open(dir.join("a.json"))
    }

    fn aside(dir: &Path) -> Vec<String> {
        let files = fs::read_dir(dir).unwrap().flatten();
        let mut all: Vec<String> = files
            .filter(|f| f.file_name().to_string_lossy().starts_with("a.json.bad-"))
            .map(|f| fs::read_to_string(f.path()).unwrap())
            .collect();
        all.sort();
        all
    }

    fn content(n: u64) -> Content {
        Content::from_iter([("n".to_string(), json!(n))])
    }

    #[test]
    fn a_missing_file_is_told_from_an_empty_one_and_is_made() {
        let dir = dir("missing");
        let (file, none) = open(&dir);
        assert_eq!(none, None);
        file.save(&content(1)).unwrap();
        assert_eq!(open(&dir).1, Some(content(1)));
        let text = fs::read_to_string(dir.join("a.json")).unwrap();
        assert_eq!(text, "{\n  \"n\": 1\n}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn broken_files_are_all_kept_aside() {
        let dir = dir("broken");
        fs::create_dir_all(&dir).unwrap();
        for broken in ["{ first", "{ second"] {
            fs::write(dir.join("a.json"), broken).unwrap();
            let (file, empty) = open(&dir);
            assert_eq!(empty, Some(Content::default()));
            file.save(&content(2)).unwrap();
            assert_eq!(open(&dir).1, Some(content(2)));
        }
        assert_eq!(aside(&dir), ["{ first", "{ second"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn what_cannot_be_read_is_not_written() {
        let dir = dir("unread");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        let bytes = b"{\"n\":\"\xff\"}";
        fs::write(&path, bytes).unwrap();
        let (file, empty) = open(&dir);
        assert_eq!(empty, Some(Content::default()));
        assert!(file.save(&content(3)).unwrap_err().contains("not written"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(aside(&dir).is_empty());
        // Deck starts again, and it can be read by then.
        fs::write(&path, "{}").unwrap();
        open(&dir).0.save(&content(3)).unwrap();
        assert_eq!(open(&dir).1, Some(content(3)));
        let _ = fs::remove_dir_all(dir);
    }
}
