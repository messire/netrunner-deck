//! When a learned item may be used: its states and the three cases it is
//! tried on. A script runs only in a sandbox without secrets and network;
//! who has one hands it in ([`Sandbox`]).

use serde::{Deserialize, Serialize};

/// The cases an item is tried on before it is `validated`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    /// Expected: the outcome the ledger has for the task it came from.
    Fits,
    /// One sign taken away, by the server.
    LooksAlike,
    /// A version outside its range, by the server.
    WrongVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    pub case: Case,
    pub ok: bool,
    pub seen: String,
    pub at_ms: u64,
}

/// The last time a version was tried.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tests {
    pub version: u32,
    pub cases: Vec<Tried>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    Ended {
        code: Option<i32>,
        out: String,
    },
    /// This node has none: the item stays a draft.
    NoSandbox {
        why: String,
    },
}

/// The boundary to the node's sandbox.
pub trait Sandbox: Send + Sync {
    /// Runs `script` in an empty folder with `input` in the file `input.json`.
    fn run(&self, script: &str, input: &str, within_ms: u64) -> Ran;
}
