//! What the model calls of this node cost (ADR 0019): read from Claude
//! Code's transcripts and from the streams of the runs that have none, given
//! to a task, a consumer and a stage by what the server itself did, and
//! summed up for Deck. No text of a conversation is ever kept.
//!
//! * [`reader`], [`scan`]: the transcripts, step by step;
//! * [`recorder`]: the stream of a run without a transcript;
//! * [`facts`]: what the server knows (who sent what, which process ran on
//!   which account, what it said it spent), one file per server;
//! * [`bots`]: what their engine says of the bots' runs;
//! * [`store`]: the files; [`report`]: the sums, and [`rest`] what no call
//!   accounts for, [`whose`] how much is known to be somebody's;
//!   [`wire`]: what Deck gets.

pub mod base;
pub mod bots;
pub mod facts;
pub mod figures;
pub mod price;
pub mod reader;
pub mod record;
pub mod recorder;
pub mod report;
pub mod rest;
pub mod scan;
pub mod stage;
pub mod store;
pub mod whose;
pub mod wire;

#[cfg(test)]
mod tests;

/// Quarters are what sums are kept by: every zone's midnight is on one.
pub const QUARTER_MS: u64 = 15 * 60 * 1000;
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The UTC day of `ms` as `YYYY-MM-DD`.
pub fn day_of(ms: u64) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}",
        at.year(),
        u8::from(at.month()),
        at.day()
    )
}

/// Unix ms of `2026-12-29T10:27:50.840Z`.
pub fn ms_of(text: &str) -> Option<u64> {
    let format = &time::format_description::well_known::Rfc3339;
    let at = time::OffsetDateTime::parse(text, format).ok()?;
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

/// The first `n` bytes of the hash of `bytes`, as hex.
pub fn hash(bytes: &[u8], n: usize) -> String {
    use sha2::{Digest as _, Sha256};
    let hash = Sha256::digest(bytes);
    hash[..n].iter().map(|b| format!("{b:02x}")).collect()
}
