//! The shapes both ends share: `deck.health.*` (ADR 0020). A figure that is
//! not known is `null`, never 0.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::hist::Hist;

/// One figure of a row; its place is that of its name in the header.
pub type Cell = Option<i64>;

/// The machine and its server: what a server's collector fills. Deck's `desk`
/// has the machine's part ([`MACHINE`]) and [`DESK_OWN`].
pub const MACHINE: &[&str] = &[
    // Of all cores.
    "cpu_pm",
    "iowait_pm",
    "load_c",
    "mem_avail_mib",
    "swap_used_mib",
    "swap_in_bs",
    "swap_out_bs",
    // The share of the time somebody waited for memory, disk, CPU (Linux: PSI).
    "psi_mem_pm",
    "psi_io_pm",
    "psi_cpu_pm",
    // Of the disk with the server's (Deck's) own files.
    "disk_free_mib",
    // Of the busiest disk: mean time of an operation, those waiting.
    "disk_lat_us",
    "disk_queue_c",
    "disk_busy_pm",
    "disk_rd_bs",
    "disk_wr_bs",
    // Of the route's interface; without a known one, of all but loopback.
    "net_rx_bs",
    "net_tx_bs",
    // Since the last row.
    "net_err",
    "net_drop",
];

/// Figures that hardly change; told beside the rows ([`About::fixed`]).
pub const FIXED: &[&str] = &["cores", "mem_total_mib", "swap_total_mib", "disk_total_mib"];

/// Of the measuring process itself, on both ends. CPU of one core.
pub const SELF: &[&str] = &["own_cpu_pm", "own_rss_kib", "own_threads", "own_wr_bs"];

/// What only a server has.
pub const SERVER_OWN: &[&str] = &[
    // Events that wait for slow clients, all of them together.
    "q_events",
    "q_bytes",
    "q_oldest_ms",
    // Since the last row: events in, out, replaced by newer ones, dropped.
    "q_in",
    "q_out",
    "q_merged",
    "q_lost",
    // Time writes to clients were stuck.
    "write_blocked_ms",
    // Requests that are being answered, without streams.
    "calls_open",
    "calls_oldest_ms",
    "streams",
    "conns",
    "agents_active",
    "agents_waiting",
    // Working, and nothing came for long. One in HOLD is waiting, not stalled.
    "agents_stalled",
];

/// What only Deck's own computer has.
pub const DESK_OWN: &[&str] = &[
    // How late the window's timer was, at worst, and its frames' worst.
    // `null` while the window is hidden: its timers are slowed down then.
    "ui_lag_ms",
    "ui_paint_ms",
];

/// Deck's side of one server. All bridges of the machine are counted.
pub const LINK: &[&str] = &[
    // 1 up, 0 down.
    "talk_up",
    "feed_up",
    "connects",
    // The pulse: its last round trip, how much that differs from the one
    // before, and those without an answer, one after the other until now (no
    // lost packets: beats).
    "rtt_us",
    "jitter_us",
    "beats_missed",
    // Deck's outboxes: not sent, sent without credit, age of the oldest.
    "out_bytes",
    "out_flying",
    "out_oldest_ms",
    "out_blocked_ms",
    // The bridge's outbox there, as its last closing frame told it.
    "there_bytes",
    "there_oldest_ms",
    "rx_bs",
    "tx_bs",
    "calls_open",
    "calls_oldest_ms",
    // Of the interface here the route to that server leaves by, since the
    // last row; `null` when it is not known.
    "net_err",
    "net_drop",
    // What the last brief said ([`Brief`]).
    "b_age_ms",
    "b_cpu_pm",
    "b_mem_avail_pm",
    "b_psi_mem_pm",
    "b_q_bytes",
    "b_q_oldest_ms",
    "b_net_err",
    "b_net_drop",
];

/// The header of the series `node`.
pub fn node_header() -> Vec<&'static str> {
    [MACHINE, SELF, SERVER_OWN].concat()
}

/// The header of the series `desk`.
pub fn desk_header() -> Vec<&'static str> {
    [MACHINE, SELF, DESK_OWN].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cap {
    /// This system does not have it.
    Unsupported,
    /// It is there and may not be read.
    Denied,
    /// Reading it went wrong.
    Failed,
}

/// Why a column is `null` for good. One that is `null` without being here had
/// no base for a rate yet.
pub type Caps = BTreeMap<String, Cap>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// From 1 in each run, without gaps.
    pub seq: u64,
    /// UTC, ms.
    pub at: u64,
    /// Monotonic ms since the run began.
    pub up: u64,
    /// What the row covers, monotonic ms.
    pub span: u64,
    pub v: Vec<Cell>,
}

/// Several rows in one: for each column `[min, max, mean, n]`, `null` when
/// none of them knew it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Agg {
    /// Where the step begins.
    pub at: u64,
    /// What its rows cover together.
    pub span: u64,
    /// Rows in it; fewer than the time would hold: a gap.
    pub rows: u32,
    pub v: Vec<Option<[i64; 4]>>,
    /// Durations of that time.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known"
    )]
    pub calls: Vec<Calls>,
}

// ---- processes -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcKind {
    /// The measuring process with what it started and is no agent.
    Own,
    /// The tree of an agent's host.
    Agent,
    /// Neither.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proc {
    pub kind: ProcKind,
    /// `Other`: the file name of the program. Else empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `Agent`: its pane and session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub procs: u32,
    /// Per mille of one core.
    pub cpu_pm: Cell,
    /// Shared pages count in every process that has them.
    pub rss_kib: Cell,
    pub rd_bs: Cell,
    pub wr_bs: Cell,
}

/// Which rows of `list` lead, by each resource; a row stands in `list` once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Top {
    pub at: u64,
    pub span: u64,
    pub list: Vec<Proc>,
    pub cpu: Vec<u8>,
    pub rss: Vec<u8>,
    pub io: Vec<u8>,
    /// All processes there were, and those that could not be looked at.
    pub seen: u32,
    pub hidden: u32,
}

// ---- calls -----------------------------------------------------------------------

/// The part of a call a duration is of (ADR 0020, "A call taken apart").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    // Deck's.
    Slot,
    Dial,
    Send,
    Serve,
    Out,
    /// Both ends' waiting for the other to confirm: transport, like `Rest`.
    Credit,
    Rest,
    Parse,
    /// From the start until the reply was read.
    Whole,
    // The server's.
    Wait,
    Run,
    Write,
}

/// Groups of methods; nothing finer is ever told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Pulse,
    /// Sending, interrupting, answering.
    Act,
    /// The first page of a chat and what it needs.
    Open,
    /// Older pages, parts, replies.
    History,
    /// Trees, lists, states.
    State,
    /// Attachments and transfers.
    Files,
    Bots,
    Tasks,
    Accounts,
    /// Archives.
    Archive,
    Git,
    /// `deck.usage.*`.
    Usage,
    /// `deck.health.*` but the pulse.
    Health,
    Other,
}

/// What waits in one outbox of a bridge, of one priority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    pub prio: u8,
    /// Channels with something to send, and their bytes.
    pub n: u32,
    pub bytes: u64,
    pub oldest_ms: u64,
    pub in_bs: Cell,
    pub out_bs: Cell,
}

/// One part of the calls of one group in some time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calls {
    pub group: Group,
    pub part: Part,
    #[serde(flatten)]
    pub hist: Hist,
    /// `Whole` only: ended without an answer, given up, refused by the other
    /// side, and answered but without parts (an older bridge).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub timeouts: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cancelled: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub errors: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unsplit: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The group a method belongs to.
pub fn group_of(method: &str) -> Group {
    let deck = method.strip_prefix("deck.");
    match (method, deck) {
        ("ping", _) | (_, Some("health.pulse")) => Group::Pulse,
        (_, Some(m)) => match m {
            "agent.send" | "agent.respond" | "agent.interrupt" | "agent.rewind" | "agent.set"
            | "agent.resume" | "agent.restart" | "agent.op" => Group::Act,
            "transcript.page" | "transcript.read" | "agent.ask" | "agent.dir" => Group::Open,
            "transcript.part" | "agent.replies" => Group::History,
            "transcript.stat" | "server.info" => Group::State,
            "agent.attach" => Group::Files,
            _ if m.starts_with("agent.") => Group::State,
            _ if m.starts_with("transfer.") => Group::Files,
            _ if m.starts_with("construct.") || m.starts_with("persona.") => Group::Bots,
            _ if m.starts_with("task.") => Group::Tasks,
            _ if m.starts_with("accounts.") => Group::Accounts,
            _ if m.starts_with("archive.") => Group::Archive,
            _ if m.starts_with("uplink.") => Group::Git,
            _ if m.starts_with("usage.") => Group::Usage,
            _ if m.starts_with("health.") => Group::Health,
            _ => Group::Other,
        },
        _ if method.ends_with(".list") => Group::State,
        _ => Group::Other,
    }
}

// ---- events ----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Cpu,
    /// Too little memory, shown by swapping or waiting for it; never by RSS.
    Memory,
    DiskSlow,
    DiskFull,
    /// Events wait for a client.
    Queue,
    /// A handler of the server is slow.
    Handler,
    /// Errors or losses on this side's interface.
    Net,
    /// Deck's window.
    Ui,
    /// Slow way or a full SSH connection; the side is not known by it.
    Transport,
    /// No answer at all.
    LinkLost,
    /// Not a degradation: a run began, agents were started, a link came back.
    Started,
    Agents,
    Reconnected,
}

/// One figure that shows it: column, what it was, and the limit it passed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub col: String,
    pub value: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Stays while the event changes; `<run>/<n>`.
    pub id: String,
    pub kind: Kind,
    pub began: u64,
    pub peak: u64,
    /// `None`: it goes on, or the run ended first.
    pub ended: Option<u64>,
    /// Beginnings joined into this one.
    #[serde(default)]
    pub again: u32,
    /// At the peak.
    pub facts: Vec<Fact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Top>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_peak: Option<Top>,
}

// ---- the calls -------------------------------------------------------------------

/// `deck.health.pulse` → `{"b": […]}`: the last finished sample, at most
/// [`BRIEF_MAX`] bytes as it stands in the reply. The order is the wire.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Brief {
    /// How old the sample is.
    pub age_ms: Cell,
    pub q_oldest_ms: Cell,
    pub q_bytes: Cell,
    pub cpu_pm: Cell,
    pub mem_avail_pm: Cell,
    pub psi_mem_pm: Cell,
    /// Of the route's interface, in the last `span_ms` (the time of the last
    /// rows, 15 s of them, not of one).
    pub net_err: Cell,
    pub net_drop: Cell,
    pub span_ms: Cell,
}

pub const BRIEF_MAX: usize = 96;

/// `deck.health.read`. With `run` and `after`: rows after that one, oldest
/// first. Else those between `from` and `to`, the newest page first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u64>,
    /// ms; 0: rows as measured. Else [`Agg`]s of a multiple of a minute.
    #[serde(default)]
    pub step: u64,
    /// The columns wanted; empty: all. The rows then have these, in this order.
    /// `calls` among them is no column: the [`Agg`]s then have their durations
    /// (as they do without `cols`); alone it leaves out the events, too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cols: Vec<String>,
    /// [`About::hash`] and [`Top::at`] the asker has already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub have: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_at: Option<u64>,
    /// Bytes of the reply, at most [`PAGE_MAX`].
    #[serde(default)]
    pub max: usize,
}

pub const PAGE_MAX: usize = 16 * 1024;

/// What seldom changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub hash: String,
    /// All columns the server has.
    pub header: Vec<String>,
    pub caps: Caps,
    /// [`FIXED`]; one that is not known is left out.
    pub fixed: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub v: u32,
    /// The run now, and its newest row.
    pub run: String,
    pub seq: u64,
    /// The server's clock.
    pub now: u64,
    /// How often it measures now, and until when in detail.
    pub every_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_until: Option<u64>,
    /// When the asker does not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    /// Which run the rows are of, when `step` is 0: a page has one run only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aggs: Vec<Agg>,
    /// Those that touch the time asked for, or changed since `after`; without
    /// their processes when `step` is not 0.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known"
    )]
    pub events: Vec<Event>,
    /// The newest, with the newest page only and when it is newer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Top>,
    /// Server's durations of the last minute, with the newest page only.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known"
    )]
    pub calls: Vec<Calls>,
    /// There is more before this (with `from`) or after it (with `after`):
    /// the `to`, or the `after`, to go on with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
    /// Nothing is kept from before this.
    pub kept_from: Option<u64>,
}

/// The entries this version can read: a newer server may have more kinds of
/// events, groups and parts, and the rest of its page still counts.
fn known<'de, D: Deserializer<'de>, T: DeserializeOwned>(from: D) -> Result<Vec<T>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    let read = all.into_iter().map(serde_json::from_value);
    Ok(read.filter_map(Result::ok).collect())
}

/// In place of a page: too much was asked for; not before so long.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    pub wait_ms: u64,
}

/// `deck.health.detail {on}` → `{until}`; the longest lease.
pub const DETAIL_MS: u64 = 5 * 60 * 1000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_newer_server_adds_does_not_spoil_its_page() {
        let hist = serde_json::to_value(Hist::default()).unwrap();
        let calls = |group: &str| {
            let mut of = hist.clone();
            of["group"] = group.into();
            of["part"] = "whole".into();
            of
        };
        let page = serde_json::json!({"v": 1, "run": "r", "seq": 3, "now": 9, "every_ms": 5000,
            "calls": [calls("teleport"), calls("act")],
            "events": [{"kind": "gravity"}], "kept_from": null, "more": 1});
        let page: Page = serde_json::from_value(page).unwrap();
        assert_eq!((page.calls.len(), page.events.len()), (1, 0));
        assert_eq!(page.calls[0].group, Group::Act);
    }

    #[test]
    fn no_name_stands_twice_in_a_header() {
        for header in [node_header(), desk_header(), LINK.to_vec(), FIXED.to_vec()] {
            let mut names = header.clone();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), header.len());
        }
    }

    #[test]
    fn methods_have_a_group() {
        for (method, group) in [
            ("ping", Group::Pulse),
            ("deck.agent.send", Group::Act),
            ("deck.agent.list", Group::State),
            ("deck.transcript.page", Group::Open),
            ("deck.uplink.pull", Group::Git),
            ("deck.health.read", Group::Health),
            ("workspace.list", Group::State),
            ("pane.read", Group::Other),
        ] {
            assert_eq!(group_of(method), group, "{method}");
        }
    }
}
