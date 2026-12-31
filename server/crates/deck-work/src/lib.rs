//! Tasks that outlive a session, on any provider (ADR 0018). The model decides,
//! this keeps, checks and carries out. Everything here is off until the user
//! switches it on; no other crate knows of this one, `server/src/api` is the glue.

pub mod api;
pub mod apply;
pub mod brief;
pub mod curate;
pub mod desk;
pub mod effects;
pub mod fake;
pub mod files;
pub mod gate;
pub mod kit;
pub mod learn;
pub mod limited;
pub mod plan;
pub mod policy;
pub mod review;
pub mod route;
pub mod steps;
pub mod task;
pub mod tree;
pub mod wait;

/// Are tasks switched on? `text`: that of `<config>/orchestra.json`. Only
/// `"tasks": true` is a yes.
pub fn tasks_on(text: Option<&str>) -> bool {
    text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|v| v["tasks"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_off_until_somebody_says_so() {
        for off in [None, Some(""), Some("{}"), Some(r#"{"tasks":"yes"}"#)] {
            assert!(!tasks_on(off));
        }
        assert!(tasks_on(Some(r#"{"cycles":10,"tasks":true}"#)));
    }
}
