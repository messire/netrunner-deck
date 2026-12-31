//! `deck.usage.*`, the contract with Deck. `src/fixtures/usage-rpc.json` is a
//! sample of each reply and `src/usage-rpc.ts` has the same types; a test on
//! each side holds them together.
//!
//! * `deck.usage.report {edges}` → [`Report`]
//! * `deck.usage.detail {from, to, where?, by, sort?, cursor?, limit?}` → [`Detail`]
//! * `deck.usage.calls {from, to, where?, cursor?, limit?}` → [`Calls`]
//! * `deck.usage.bot {from, to, bot}` → [`Bot`]
//! * `deck.usage.bots {from, to}` → [`Bots`]
//!
//! Times are unix ms of the node's clock; those of a request are full quarters
//! of an hour (every zone's midnight is). Money is in millionths of a USD.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::bots::{Out, Why};

pub const VERSION: u32 = 1;
/// The most columns a report has (Deck's days or weeks).
pub const MAX_BUCKETS: usize = 93;
/// The groups named in one slice; the rest of them is `other`.
pub const MAX_GROUPS: usize = 30;
pub const DETAIL_MOST: usize = 50;
pub const CALLS_MOST: usize = 100;
/// A group whose value is not known. It is never put into `other`.
pub const UNKNOWN: &str = "unknown";

/// What stands where in a [`Cell`].
///
/// `in` to `paid` are sums of what is known, the `rest` included; `null`:
/// there is something, and none of it is known. `no_*` count the calls that
/// lack it, `no_ms` and `no_est` the rests too. `more`: rests with tokens and
/// runs with calls nobody listed, so `calls` is "at least".
/// `rest*`: the part of tokens, ms and est that no call accounts for.
pub const HEADER: [&str; 19] = [
    "in", "out", "cr", "cw", "calls", "ms", "est", "paid", "no_in", "no_out", "no_cr", "no_cw",
    "no_ms", "no_est", "no_paid", "more", "rest", "rest_ms", "rest_est",
];

pub type Cell = [Option<u64>; HEADER.len()];

#[derive(Debug, Clone, Deserialize)]
pub struct ReportAsk {
    /// n + 1 rising times for n columns; Deck makes them, so days are its own.
    pub edges: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub v: u32,
    /// Two servers of one user answer from the same store: count it once.
    pub store_id: String,
    pub now: u64,
    pub header: Vec<String>,
    pub coverage: Coverage,
    pub total: Cell,
    pub overhead: Overhead,
    /// One for each two neighbouring edges.
    pub buckets: Vec<Cell>,
    pub groups: Groups,
}

/// All that is not `execution`; how much of the spend has no stage goes with
/// it, always.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overhead {
    pub known: Cell,
    pub unknown: Cell,
}

/// Each slice adds up to `total`, but for `marks`: a call may bear none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groups {
    /// One, by `store_id`: Deck names and joins the nodes.
    pub nodes: Slice,
    /// By the account's uuid.
    pub identities: Slice,
    pub providers: Slice,
    pub models: Slice,
    /// `main`, `worker`, `session`, `construct/<id>`, `component/<name>`.
    pub consumers: Slice,
    /// `desktop`, `slack`, `api`, `schedule`, `internal`.
    pub sources: Slice,
    /// `execution`, `coordination`, `review`, `recheck`, `monitoring`,
    /// `messages`, `styling`, `service`.
    pub stages: Slice,
    /// `retry`, `resume`, `compact`, `switch`.
    pub marks: Slice,
}

/// The largest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub rows: Vec<Group>,
    pub other: Option<Other>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub key: String,
    /// What the node calls it, where the key says nothing (an account, a
    /// bot).
    pub name: Option<String>,
    pub cell: Cell,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Other {
    pub groups: u64,
    pub cell: Cell,
}

/// What is not in the figures, or not for sure. Of the period asked for,
/// but for `from`, `importing`, `behind` and `undecided`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    /// The oldest there is; `null`: nothing yet.
    pub from: Option<u64>,
    /// The first reading of the old conversations is under way.
    pub importing: bool,
    /// Files with something not read yet.
    pub behind: u64,
    /// Calls that came with a moved conversation: spent on another node.
    pub foreign: u64,
    pub unlisted: Unlisted,
    /// The part of the total that no call accounts for; `null`: none.
    pub rest: Option<Cell>,
    /// Beside the total: what old conversations say they spent and do not list.
    pub history_gap: Option<Cell>,
    /// Beside the total: such a part of processes whose start is not proven.
    pub unsettled: Option<Cell>,
    /// Processes without a usable total: they may have spent more.
    pub no_total: u64,
    /// Conversations nobody can tell to be Deck's: not counted.
    pub undecided: u64,
    /// Calls that lack something.
    pub incomplete: u64,
    pub bad_lines: u64,
    /// `None`: a server from before this was told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<Attribution>,
}

/// A part of the total. (The rest has tokens and no calls.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    pub calls: u64,
    pub tokens: u64,
}

/// How much of the total has a consumer, a task and a stage, each by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribution {
    pub consumer: Share,
    pub task: Share,
    pub stage: Share,
    /// What lacks one of them at least.
    pub unknown: Unknown,
}

/// Why it does: the first link that is missing, so that each call is counted
/// once and nothing is in two of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unknown {
    /// From before Deck took notes on this node.
    pub before: Share,
    /// Later, but no server noted a process or a message: most likely the
    /// conversation went on outside Deck.
    pub unseen: Share,
    /// Its process is known, but no message it was given before.
    pub message: Share,
    /// The message is known, but not what its sender worked on.
    pub chain: Share,
    /// A subagent whose kind does not say what it does: only the stage.
    pub agent: Share,
    /// The server's own questions, which are nobody's task: only the task.
    pub service: Share,
    /// What a chat's process says beyond its calls.
    pub rest: Share,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unlisted {
    /// Compactions; what they cost is in no call.
    pub compact: u64,
    /// Requests without an answer.
    pub requests: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    Task,
    Session,
    Agent,
    Stage,
    Mark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Tokens,
    Est,
    Calls,
    Ms,
}

/// Which records: all that is named has to fit. The names are those of
/// `where`, the values the keys of the groups, [`UNKNOWN`] among them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Where {
    pub identity: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub consumer: Option<String>,
    pub source: Option<String>,
    pub stage: Option<String>,
    pub mark: Option<String>,
    pub task: Option<String>,
    pub session: Option<String>,
    /// `main`: the conversation itself.
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DetailAsk {
    pub from: u64,
    pub to: u64,
    #[serde(default, rename = "where")]
    pub only: Where,
    pub by: By,
    #[serde(default)]
    pub sort: Sort,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
    pub v: u32,
    pub store_id: String,
    pub now: u64,
    pub header: Vec<String>,
    pub by: By,
    pub sort: Sort,
    /// By `sort`, the largest first; equal ones by key.
    pub rows: Vec<Row>,
    /// For the next page; `null`: this was the last one.
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub key: String,
    /// Looked up when asked, never stored; `null`: not known any more.
    pub title: Option<String>,
    /// The name of a session's folder.
    pub project: Option<String>,
    /// The first and the last call in the period.
    pub first: u64,
    pub last: u64,
    pub cell: Cell,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CallsAsk {
    pub from: u64,
    pub to: u64,
    #[serde(default, rename = "where")]
    pub only: Where,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calls {
    pub v: u32,
    pub store_id: String,
    pub now: u64,
    /// The newest first.
    pub rows: Vec<Call>,
    pub next: Option<String>,
}

/// One call, or the rest of a process (`rest`: no call of its own).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub id: String,
    pub rest: bool,
    pub at: u64,
    pub provider: String,
    pub model: String,
    /// `subscription`, `api`; `null`: not known.
    pub plan: Option<String>,
    pub identity: Option<String>,
    pub session: Option<String>,
    /// The type of the subagent; `null`: the conversation itself.
    pub agent: Option<String>,
    pub task: Option<String>,
    pub consumer: Option<String>,
    pub source: Option<String>,
    pub stage: Option<String>,
    pub mark: Option<String>,
    #[serde(rename = "in")]
    pub input: Option<u64>,
    pub out: Option<u64>,
    pub cr: Option<u64>,
    pub cw: Option<u64>,
    pub ms: Option<u64>,
    pub est: Option<u64>,
    pub paid: Option<u64>,
    /// What is missing or guessed, by the names above.
    pub inc: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BotAsk {
    pub from: u64,
    pub to: u64,
    pub bot: String,
}

/// What a bot's spend was for. Money and tokens stand at the time of each
/// call, a run where it began, a result where its run ended: a run over the
/// border of the period may have cost here and be counted there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bot {
    pub v: u32,
    pub store_id: String,
    pub now: u64,
    pub header: Vec<String>,
    pub bot: String,
    pub name: Option<String>,
    /// The cell of `construct/<bot>` in the report. `rows` and `untied` add
    /// up to it in every column.
    pub total: Cell,
    /// Calls that name no run of this bot.
    pub untied: Cell,
    /// The largest first.
    pub rows: Vec<BotRow>,
    /// Checks that found nothing and asked no model; in no row.
    pub looks: u64,
    /// Since when this node notes how runs end; `null`: it never did.
    pub since: Option<u64>,
    /// Confirmed ones, each once however often it was tried.
    pub results: u64,
    /// Beside `results`: those a session spoke of and the bot's program looks
    /// for, by what was found: `there` (confirmed, later than its run),
    /// `waiting`, `missing`, `foreign`, `timeout`, `denied`, `source`,
    /// `unclear`. `none`: runs that said so and nobody looks after. Absent:
    /// nothing is looked for, or a server from before this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proofs: Option<BTreeMap<String, u64>>,
}

/// The runs with the same reason and end, and all that they and what they
/// opened spent in the period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRow {
    /// `null`: not known.
    pub why: Option<Why>,
    /// It repeats work that had failed or was cut.
    pub again: bool,
    pub out: Out,
    pub runs: u64,
    /// Those of them that asked the model.
    pub asked: u64,
    pub cell: Cell,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BotsAsk {
    pub from: u64,
    pub to: u64,
}

/// What the spend of each bot was for that ran, looked or cost anything in
/// the period (#225).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bots {
    pub v: u32,
    pub store_id: String,
    pub now: u64,
    pub header: Vec<String>,
    /// [`Bot::since`].
    pub since: Option<u64>,
    /// The largest first.
    pub bots: Vec<BotPart>,
    /// So many that spent less did not fit into the reply.
    pub more: u64,
}

/// One of them: every field that [`Bot`] has too is the same there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotPart {
    pub bot: String,
    pub name: Option<String>,
    pub total: Cell,
    pub untied: Cell,
    pub rows: Vec<BotRow>,
    pub looks: u64,
    pub results: u64,
    /// Its first and its last run or look that this node knows of, whenever
    /// that was; `null`: of none.
    pub first: Option<u64>,
    pub last: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proofs: Option<BTreeMap<String, u64>>,
}

/// The samples as a map of method to reply.
pub type Samples = BTreeMap<String, serde_json::Value>;

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: &str = include_str!("../../../../src/fixtures/usage-rpc.json");

    fn same<T: Serialize + for<'a> Deserialize<'a>>(name: &str) -> T {
        let samples: Samples = serde_json::from_str(SAMPLES).unwrap();
        let reply: T = serde_json::from_value(samples[name].clone()).unwrap();
        assert_eq!(serde_json::to_value(&reply).unwrap(), samples[name]);
        reply
    }

    fn sum(cells: impl Iterator<Item = Cell>) -> Cell {
        cells.fold([Some(0); HEADER.len()], |mut all, cell| {
            for (a, c) in all.iter_mut().zip(cell) {
                *a = Some(a.unwrap_or(0) + c.unwrap_or(0));
            }
            all
        })
    }

    #[test]
    fn the_samples_are_the_contract() {
        let r: Report = same("deck.usage.report");
        assert_eq!(r.header, HEADER);
        let total = sum([r.total].into_iter());
        assert_eq!(sum(r.buckets.iter().copied()), total);
        let g = &r.groups;
        for slice in [
            &g.nodes,
            &g.identities,
            &g.providers,
            &g.models,
            &g.consumers,
            &g.sources,
            &g.stages,
        ] {
            let other = slice.other.iter().map(|o| o.cell);
            assert_eq!(sum(slice.rows.iter().map(|r| r.cell).chain(other)), total);
        }
        let _: Detail = same("deck.usage.detail");
        let _: Calls = same("deck.usage.calls");
        let b: Bot = same("deck.usage.bot");
        let rows = b.rows.iter().map(|r| r.cell);
        assert_eq!(b.header, HEADER);
        assert_eq!(sum(rows.chain([b.untied])), sum([b.total].into_iter()));
        assert_eq!(b.proofs, None);
        let b: Bot = same("deck.usage.bot, looked after");
        assert_eq!(b.proofs.unwrap()["there"], 3);
        let all: Bots = same("deck.usage.bots");
        assert_eq!(all.header, HEADER);
        for b in &all.bots {
            let rows = b.rows.iter().map(|r| r.cell);
            assert_eq!(sum(rows.chain([b.untied])), sum([b.total].into_iter()));
        }
    }
}
