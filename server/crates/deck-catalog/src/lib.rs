//! Roles and learned items of one machine (ADR 0018), shared by the servers of
//! one user: versions, origin, the way back. It knows none of Deck's other
//! crates; whoever runs a check hands it in ([`check`]).

pub mod builtin;
pub mod check;
pub mod fake;
pub mod item;
pub mod store;
