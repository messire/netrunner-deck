//! When a learned item fits a task, and when it is taken back. No full match:
//! named as similar, its script is not run.

use serde::{Deserialize, Serialize};

/// Two failures among the last uses bring back the last good version.
pub const FAILURES: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fit", rename_all = "snake_case")]
pub enum Fit {
    Whole,
    /// These signs or versions are missing.
    Similar {
        missing: Vec<String>,
    },
    None,
}
