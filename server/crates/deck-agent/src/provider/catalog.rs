//! The providers this server knows and `<config>/providers.json`.
//!
//! A new model needs no build: it comes from the program, or from that file.
//! `program` in it is set only by the user's own method (`deck.providers.set`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Abilities, Able, Billing, Model, CLAUDE, CODEX, GEMINI};

/// `providers.json`. Absent: Claude alone, as ever.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    pub v: u32,
    pub providers: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<PathBuf>,
    /// Beside those the program names itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Model>,
    /// From one account of this provider to another without being asked.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_switch: bool,
}

impl File {
    /// Claude cannot be switched off here; every other is off until it is on.
    pub fn enabled(&self, provider: &str) -> bool {
        provider == CLAUDE || self.providers.get(provider).is_some_and(|e| e.enabled)
    }
}

/// One provider of `deck.providers.list`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub min_version: Option<String>,
    pub support: Able,
    pub signed_in: Able,
    pub billing: Billing,
    pub billing_why: Option<String>,
    pub models: Vec<Model>,
    pub can: Abilities,
    /// When it was looked at; `None`: not yet.
    pub at_ms: Option<u64>,
}

/// The reply of `deck.providers.list` and `.set`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub providers: Vec<Shown>,
}

/// The parameters of `deck.providers.set`: what is not named stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Set {
    pub provider: String,
    pub enabled: Option<bool>,
    /// Empty: none of the user's any more.
    pub program: Option<String>,
    pub auto_switch: Option<bool>,
}

/// The name a person knows it by.
pub fn title(provider: &str) -> &str {
    match provider {
        CLAUDE => "Claude Code",
        CODEX => "Codex",
        GEMINI => "Gemini",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_file_there_is_claude_alone() {
        let none = File::default();
        assert!(none.enabled(CLAUDE) && !none.enabled(CODEX) && !none.enabled(GEMINI));
        let off = r#"{"v":1,"providers":{"claude":{"enabled":false},"codex":{"enabled":true}}}"#;
        let file: File = serde_json::from_str(off).unwrap();
        assert!(file.enabled(CLAUDE) && file.enabled(CODEX));
    }

    #[test]
    fn the_sample_is_what_the_types_say() {
        let text = include_str!("../../../../fixtures/orch/deck.providers.list.json");
        let sample: serde_json::Value = serde_json::from_str(text).unwrap();
        let read: List = serde_json::from_value(sample["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), sample["result"]);
    }
}
