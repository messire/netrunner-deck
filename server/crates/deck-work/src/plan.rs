//! A plan as data from MAIN: checked, and what is ready is started. It is
//! never written, extended or reordered here, and a failed step is told, not
//! mended.

use serde::{Deserialize, Serialize};

pub use deck_catalog::Limits;

/// What `task plan FILE` reads and `deck.task.plan` takes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Within those of the task it belongs to.
    pub limits: Limits,
}

/// Each becomes the task `<task>/<id>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    /// [`crate::task::is_step`]
    pub id: String,
    pub title: String,
    /// What its worker is told to do.
    pub task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub after: Vec<String>,
    /// It changes files; without it a step only reads.
    pub writes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewOf>,
}

/// This step reviews another one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewOf {
    pub of: String,
    /// Without a valid verdict that step is not done.
    pub required: bool,
}

/// Why a plan is not taken; all of it at once, and nothing of it is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub step: Option<String>,
    pub why: String,
}
