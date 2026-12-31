//! Constructs (bots) of one node (ADR 0013, docs/constructs.md): programs and
//! Claude calls that run on a schedule, all the time or on an event, without
//! any chat or Deck being open. Their life beyond a run is ADR 0016: each of
//! its parts is a module with a file of its own in the bot's folder and its
//! own share of the methods (`life`, `hold`, `queue`, `postmortem`,
//! `migrate`), and one ledger for all of them.

pub mod advise;
pub mod backup;
pub mod book;
pub mod compare;
pub mod confirm;
pub mod diff;
pub mod engine;
pub mod first;
pub mod heavy;
pub mod hold;
pub mod ledger;
pub mod life;
pub mod load;
pub mod migrate;
pub mod mode;
pub mod move_to;
pub mod place;
pub mod postmortem;
pub mod profile;
pub mod queue;
pub mod ran;
pub mod relay;
pub mod release;
mod room;
mod rules;
pub mod run;
pub mod runs;
pub mod said;
pub mod sandbox;
pub mod schedule;
pub mod secrets;
pub mod settings;
pub mod spec;
pub mod stand_in;
pub mod store;
pub mod turn;
pub mod used;
pub mod wakes;

pub use confirm::Proof;
pub use engine::{AskError, Asker, Child, Engine, Host, Refusal, Whole};
pub use hold::Ice;
pub use life::Session;
pub use queue::WorkerEnd;
pub use ran::{Goes, Ran};
pub use relay::Relay;
pub use runs::{RunRef, Sign};
pub use spec::{CONTRACT, FEATURES, NEWEST};

/// SHA-256 in hex.
pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
