//! A verdict of another session than the author's, for one state of the tree.
//! The reviewer is neither above nor below the author; MAIN that wrote the
//! change itself may not review it. It gets goal, acceptance, diff and
//! artefacts, not the author's dialogue.

use serde::{Deserialize, Serialize};

use crate::brief::Artifact;

/// The same error or findings so often: held, with the reason.
pub const ROUNDS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    /// `R<n>` in the task that is reviewed.
    pub id: String,
    /// `<task>/a<n>` of the reviewer, and its session.
    pub by: String,
    pub session: String,
    pub at_ms: u64,
    pub verdict: Verdict,
    /// Of the whole worktree, uncommitted files included. Made with an index
    /// and an object folder of its own: nothing untracked gets into the repository.
    pub tree: String,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    /// The findings go back to the author.
    Changes,
    /// The reviewer could not judge it.
    Unable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub text: String,
    /// Must be mended before the step is done.
    pub blocks: bool,
    /// Without one it is refused.
    pub proof: Proof,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Proof {
    Place { file: String, line: u32 },
    Command { command: String, output: String },
    Artifact(Artifact),
}

/// What a review is worth now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Worth {
    Valid,
    /// The tree is another one by now.
    Stale,
}

impl Review {
    pub fn worth(&self, tree: &str) -> Worth {
        if self.tree == tree {
            Worth::Valid
        } else {
            Worth::Stale
        }
    }
    /// Is it the yes a required review asks for?
    pub fn passes(&self, tree: &str) -> bool {
        let blocks = self.findings.iter().any(|f| f.blocks);
        self.verdict == Verdict::Passed && !blocks && self.worth(tree) == Worth::Valid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_is_for_one_tree() {
        let r = Review {
            id: "R1".into(),
            by: "t/review/a1".into(),
            session: "s".into(),
            at_ms: 1,
            verdict: Verdict::Passed,
            tree: "abc".into(),
            findings: vec![],
        };
        assert!(r.passes("abc") && !r.passes("abd"));
        assert_eq!(r.worth("abd"), Worth::Stale);
    }
}
