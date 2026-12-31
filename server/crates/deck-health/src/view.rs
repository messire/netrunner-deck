//! What Deck's window gets (`health_view`): both sides laid beside each other
//! by Deck's Rust side. `src/health-rpc.ts` is the same in TypeScript,
//! `src/fixtures/health-view.json` a sample.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::wire::{Caps, Event, Group, Kind, Part, Queue, Top};

/// Where on the way a call loses time, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Desk,
    Transport,
    Queues,
    Server,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ok,
    Slow,
    Bad,
    /// No data, or only old ones. Never shown as `Ok`.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub place: Place,
    pub state: State,
    /// The figures it goes by, most telling first: `(series, column, value)`.
    pub facts: Vec<Shown>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Node,
    Desk,
    Link,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub side: Side,
    pub col: String,
    pub value: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sure {
    /// Its own figures show it, on fresh and whole data.
    Likely,
    /// Fits, and so do the alternatives.
    Possible,
    /// Only from the brief: the rest has not come.
    Early,
}

/// What the network's side is known to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetSide {
    Here,
    There,
    Both,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: Kind,
    pub place: Place,
    pub side: Side,
    pub sure: Sure,
    /// `Transport` and `Net` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<NetSide>,
    pub began: u64,
    /// `None`: now.
    pub ended: Option<u64>,
    pub facts: Vec<Shown>,
    /// What would look the same.
    pub or: Vec<Kind>,
    /// The process or agent that leads in it, if one clearly does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<crate::wire::Proc>,
}

/// One line of a chart. Points are even: `from + i * step`; `null` is a gap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub side: Side,
    pub col: String,
    /// The mean of each step, and its highest.
    pub mean: Vec<Option<i64>>,
    pub max: Vec<Option<i64>>,
}

/// A part of the calls of a group in the whole period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallsShown {
    pub side: Side,
    pub group: Group,
    pub part: Part,
    pub n: u64,
    pub mean_us: Option<u64>,
    /// `null` for too few.
    pub p95_us: Option<u64>,
    pub p99_us: Option<u64>,
    pub max_us: u64,
    pub timeouts: u32,
    pub cancelled: u32,
    pub errors: u32,
    pub unsplit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventShown {
    pub side: Side,
    #[serde(flatten)]
    pub event: Event,
}

/// How whole one side's data are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cover {
    pub side: Side,
    /// The newest figure's age; `null`: there is none.
    pub age_ms: Option<u64>,
    /// Older than it should be.
    pub stale: bool,
    pub every_ms: Option<u64>,
    /// Times without data in the period, `[from, to]`.
    pub gaps: Vec<[u64; 2]>,
    /// Data of the period are still on their way.
    pub loading: bool,
    pub caps: Caps,
    /// `cores`, `mem_total_mib`, …
    pub fixed: BTreeMap<String, i64>,
}

/// What the node can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Yes,
    /// Its server does not know `deck.health.*`.
    Old,
    /// Not reached, and nothing kept of it.
    Away,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub v: u32,
    /// Deck's clock. The node's times are already put on it.
    pub now: u64,
    pub from: u64,
    pub to: u64,
    pub step: u64,
    pub support: Support,
    /// The link is up now.
    pub connected: bool,
    /// Of the brief only: P4 has not come.
    pub early: bool,
    pub detail_until: Option<u64>,
    pub cover: Vec<Cover>,
    /// Always the five places in their order.
    pub chain: Vec<Station>,
    pub findings: Vec<Finding>,
    pub lines: Vec<Line>,
    pub calls: Vec<CallsShown>,
    /// Deck's outboxes to that machine now, by priority.
    pub queues: Vec<Queue>,
    pub events: Vec<EventShown>,
    /// The newest of each side.
    pub top_node: Option<Top>,
    pub top_desk: Option<Top>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../../src/fixtures/health-view.json");

    #[test]
    fn the_windows_sample_is_the_contract() {
        let sample: serde_json::Value = serde_json::from_str(SAMPLE).unwrap();
        let view: View = serde_json::from_value(sample.clone()).unwrap();
        assert_eq!(serde_json::to_value(&view).unwrap(), sample);
        let places: Vec<Place> = view.chain.iter().map(|s| s.place).collect();
        use Place::*;
        assert_eq!(places, [Desk, Transport, Queues, Server, Window]);
        let points = ((view.to - view.from) / view.step) as usize;
        for line in &view.lines {
            assert_eq!(
                [line.mean.len(), line.max.len()],
                [points; 2],
                "{}",
                line.col
            );
        }
    }
}
