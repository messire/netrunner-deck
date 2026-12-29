//! Roles and learned items of one machine (ADR 0018), shared by the servers of
//! one user: versions, origin, the way back. It knows none of Deck's other
//! crates; whoever runs a check hands it in ([`check`]).

pub mod builtin;
pub mod check;
pub mod disk;
pub mod fake;
pub mod item;
pub mod ops;
pub mod resolve;
pub mod store;
#[cfg(test)]
mod tests;
pub mod words;

pub use disk::Disk;
pub use item::{Body, Item, Kind, Learned, Limits, Origin, Resolved, Role, State, Version};
pub use store::{Catalogue, Error};

/// SHA-256 in hex over the JSON of `of`: the same content, the same hash.
pub fn hash(of: &impl serde::Serialize) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(serde_json::to_vec(of).unwrap_or_default())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
