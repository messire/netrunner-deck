//! The roles every build brings along; a new build adds a version, a user's
//! edit stays active.

use crate::item::Role;

/// Their ids; the texts are not written yet.
pub const IDS: [&str; 8] = [
    "orchestrator",
    "analyst",
    "architect",
    "executor",
    "critic",
    "reviewer",
    "tester",
    "reporter",
];

/// `(id, title, role)` of this build.
pub fn roles() -> Vec<(&'static str, &'static str, Role)> {
    Vec::new()
}
