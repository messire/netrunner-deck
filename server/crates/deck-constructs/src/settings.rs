//! `<config>/constructs.json`: what the user set for all bots of this node.
//! A field somebody else reads or an older build does not know is left alone;
//! only `prefer` is ever written here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Above so many MB the ledger is written shorter.
    pub ledger_mb: u64,
    /// Where the daily copies go; `None`: beside the bots, on the same disk.
    pub backup_dir: Option<PathBuf>,
    /// Look back on every bot after so many days; `None`: only when something went wrong.
    pub postmortem_every_days: Option<u64>,
    /// So many heavy operations (`work heavy`) at a time; `None`: by the machine.
    pub heavy: Option<u32>,
    /// The nodes the user wants bots on, the first the most (`construct nodes`).
    pub prefer: Vec<String>,
    /// What data bots may work with on this node, in the user's words;
    /// `None`: the user set no bounds.
    pub data: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ledger_mb: 256,
            backup_dir: None,
            postmortem_every_days: None,
            heavy: None,
            prefer: Vec::new(),
            data: None,
        }
    }
}

impl Settings {
    /// No file: the defaults. One that cannot be read is an error: with the
    /// defaults the copies would go to another place than the user said.
    pub fn load(path: Option<&Path>) -> Result<Settings, String> {
        let Some(path) = path.filter(|p| p.exists()) else {
            return Ok(Settings::default());
        };
        let err = |e: String| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| err(e.to_string()))?;
        let mut s: Settings = serde_json::from_str(&text).map_err(|e| err(e.to_string()))?;
        if let Some(dir) = s.backup_dir.as_ref().filter(|d| !d.is_absolute()) {
            return Err(err(format!(
                "backup_dir must be a whole path, not {}",
                dir.display()
            )));
        }
        // Less than a few segments cannot be kept to.
        s.ledger_mb = s.ledger_mb.max(16);
        s.postmortem_every_days = s.postmortem_every_days.filter(|d| *d > 0);
        Ok(s)
    }

    /// Writes the order of nodes the user named; the rest of the file stays.
    pub fn prefer(path: &Path, nodes: &[String]) -> Result<(), String> {
        // Not over a file that cannot be read.
        Settings::load(Some(path))?;
        let err = |e: String| format!("{}: {e}", path.display());
        let mut all: serde_json::Value = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        all["prefer"] = serde_json::json!(nodes);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| err(e.to_string()))?;
        }
        let new = path.with_extension("json.new");
        std::fs::write(&new, format!("{all:#}\n")).map_err(|e| err(e.to_string()))?;
        std::fs::rename(&new, path).map_err(|e| err(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_is_no_default_and_foreign_fields_do_no_harm() {
        let path = std::env::temp_dir().join(format!("deck-set-{}.json", crate::runs::random()));
        assert_eq!(Settings::load(Some(&path)), Ok(Settings::default()));
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            Settings::load(Some(&path))
        };
        let s =
            read(r#"{"prefer": ["Atlas"], "ledger_mb": 1, "postmortem_every_days": 0}"#).unwrap();
        assert_eq!((s.ledger_mb, s.postmortem_every_days), (16, None));
        Settings::prefer(&path, &["Borea".into(), "Atlas".into()]).unwrap();
        let s = Settings::load(Some(&path)).unwrap();
        assert_eq!(s.prefer, ["Borea", "Atlas"]);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("postmortem_every_days"));
        assert!(read(r#"{"ledger_mb": "#).is_err());
        assert!(
            Settings::prefer(&path, &[]).is_err(),
            "a broken file is not written over"
        );
        assert!(read(r#"{"backup_dir": "copies"}"#)
            .unwrap_err()
            .contains("backup_dir"));
        let _ = std::fs::remove_file(&path);
    }
}
