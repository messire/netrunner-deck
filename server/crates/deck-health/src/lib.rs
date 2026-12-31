//! Where Deck is slow (ADR 0020): measured on both ends, kept, and explained
//! without a model. `deck-server` uses it for its node, Deck for its own
//! computer, its window and its links.
//!
//! * [`wire`]: rows, processes, calls, events and the replies of
//!   `deck.health.*`; [`view`]: what Deck's window gets;
//! * [`hist`]: durations that add up; [`engine`]: what measures with all this.
//!
//! No arguments of programs, no paths, no texts are ever read or kept here.

pub mod brief;
pub mod collect;
pub mod diagnose;
pub mod engine;
pub mod hist;
pub mod history;
pub mod meter;
pub mod procs;
pub mod rules;
pub mod view;
pub mod wire;

/// Goes up only when a name changes its meaning.
pub const HEALTH_V: u32 = 1;
