//! `<config>/constructs.json`: what the user set for all bots of this node.
//! A field somebody else reads or an older build does not know is left alone;
//! nothing here writes the file.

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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ledger_mb: 256,
            backup_dir: None,
            postmortem_every_days: None,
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
        assert!(read(r#"{"ledger_mb": "#).is_err());
        assert!(read(r#"{"backup_dir": "copies"}"#)
            .unwrap_err()
            .contains("backup_dir"));
        let _ = std::fs::remove_file(&path);
    }
}
