//! What went to the clients of the server's streams, and what did not (ADR 0020,
//! "Queues"): counted since the start, by event and client. There is no
//! second queue for it; each stream counts what it did anyway.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    /// Events a client was to be told of.
    pub came: u64,
    /// Those written to it. (A snapshot has more in it than ever came.)
    pub went: u64,
    /// Those a newer state took the place of before they went.
    pub merged: u64,
    /// Those thrown away since the client was too far behind.
    pub lost: u64,
}

static ALL: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Adds what one stream counted.
pub fn note(some: Tally) {
    let some = [some.came, some.went, some.merged, some.lost];
    for (all, some) in ALL.iter().zip(some) {
        if some > 0 {
            all.fetch_add(some, Relaxed);
        }
    }
}

/// Since the program began.
pub fn all() -> Tally {
    let [came, went, merged, lost] = [0, 1, 2, 3].map(|i: usize| ALL[i].load(Relaxed));
    Tally {
        came,
        went,
        merged,
        lost,
    }
}
