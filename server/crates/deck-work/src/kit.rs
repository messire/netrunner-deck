//! What an attempt gets of the harness, in `<data>/kits/<attempt>/`. The
//! user's files and the environment of others are not touched.

use serde::{Deserialize, Serialize};

/// Kept with the attempt; its files are those of `deck_agent::provider::KitFiles`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kit {
    /// `<task>/a<n>`
    pub attempt: String,
    /// Worked out for these: another model gets another kit.
    pub provider: String,
    pub model: Option<String>,
    pub items: Vec<Item>,
    /// What the role needs and is not to be had: named, never left out in silence.
    pub missing: Vec<Missing>,
    /// Of the items and their hashes.
    pub hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// The index's id.
    pub id: String,
    pub kind: String,
    pub hash: String,
    /// It stands in for this one.
    pub instead_of: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Missing {
    pub id: String,
    pub why: String,
}

/// The reply of `deck.task.kit`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub kit: Option<Kit>,
}
