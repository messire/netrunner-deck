//! What the model calls of this node cost (ADR 0018): read from Claude
//! Code's transcripts and from the streams of the runs that have none, given
//! to a task, a consumer and a stage by what the server itself did, and
//! summed up for Deck. No text of a conversation is ever kept.

pub mod wire;
