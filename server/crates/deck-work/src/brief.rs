//! What the next attempt is told: goal, limits, decisions, facts, failed
//! tries, open findings, effects, `next`, paths; never the transcript.

use serde::{Deserialize, Serialize};

/// The whole of it, as the bots' (`deck_constructs::ledger`).
pub const MAX: usize = 12 * 1024;

/// The state of the worktree when the last attempt ended, so that the next
/// one sees a difference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worktree {
    pub path: String,
    pub head: Option<String>,
    /// `git status --porcelain`, cut.
    pub status: String,
    pub files: Vec<Artifact>,
}

/// A file inside the workspace, never outside it, also not by a link.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    /// Relative, with `/`.
    pub path: String,
    pub sha256: String,
}
