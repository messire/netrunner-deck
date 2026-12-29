//! Tasks that outlive a session, on any provider (ADR 0018). The model decides,
//! this keeps, checks and carries out. Everything here is off until the user
//! switches it on; no other crate knows of this one, `server/src/api` is the glue.

pub mod api;
pub mod apply;
pub mod brief;
pub mod curate;
pub mod effects;
pub mod fake;
pub mod kit;
pub mod learn;
pub mod plan;
pub mod policy;
pub mod review;
pub mod route;
pub mod task;
