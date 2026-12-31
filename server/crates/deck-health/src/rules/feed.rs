//! Made-up rows for the tests: what a series said, second after second.

use std::collections::BTreeMap;

use super::{Limits, Watch};
use crate::wire::*;

/// 2026-01-01, as the clock of Deck in the tests.
pub(crate) const T0: u64 = 1_767_225_600_000;

pub(crate) struct Feed {
    pub watch: Watch,
    pub header: Vec<String>,
    pub base: BTreeMap<&'static str, i64>,
    pub rows: Vec<Row>,
    pub events: Vec<Event>,
    pub fixed: BTreeMap<String, i64>,
    pub top: Option<Top>,
    pub calls: Vec<Calls>,
    pub every: u64,
    pub at: u64,
    pub up: u64,
    /// How often `step` had something to tell.
    pub told: usize,
}

impl Feed {
    pub fn new(header: Vec<&'static str>, quiet: &[(&'static str, i64)]) -> Self {
        let fixed = [
            ("cores".to_string(), 8),
            ("mem_total_mib".to_string(), 16_000),
        ];
        let fixed = BTreeMap::from(fixed);
        let mut watch = Watch::new("r1", Limits::default());
        watch.fixed(&fixed);
        Self {
            watch,
            header: header.into_iter().map(String::from).collect(),
            base: quiet.iter().copied().collect(),
            rows: Vec::new(),
            events: Vec::new(),
            fixed,
            top: None,
            calls: Vec::new(),
            every: 5_000,
            at: T0,
            up: 0,
            told: 0,
        }
    }

    pub fn node() -> Self {
        let machine = MACHINE_QUIET;
        let own = [("q_oldest_ms", 0), ("q_bytes", 0), ("write_blocked_ms", 0)];
        let calls = [
            ("calls_open", 0),
            ("calls_oldest_ms", 0),
            ("agents_active", 2),
        ];
        Self::new(node_header(), &[&machine[..], &own, &calls].concat())
    }

    pub fn desk() -> Self {
        let own = [("ui_lag_ms", 10), ("ui_paint_ms", 20)];
        Self::new(desk_header(), &[&MACHINE_QUIET[..], &own].concat())
    }

    pub fn link() -> Self {
        Self::new(
            LINK.to_vec(),
            &[
                ("talk_up", 1),
                ("feed_up", 1),
                ("connects", 1),
                ("rtt_us", 40_000),
                ("jitter_us", 2_000),
                ("beats_missed", 0),
                ("out_bytes", 0),
                ("out_oldest_ms", 0),
                ("out_blocked_ms", 0),
                ("net_err", 0),
                ("net_drop", 0),
            ],
        )
    }

    /// `secs` of rows: the quiet figures with these in their place, `None`
    /// for one that is not known.
    pub fn go(&mut self, secs: u64, with: &[(&'static str, impl Into<Option<i64>> + Copy)]) {
        for _ in 0..secs * 1000 / self.every {
            self.at += self.every;
            self.up += self.every;
            let v = self
                .header
                .iter()
                .map(|col| match with.iter().find(|(name, _)| name == col) {
                    Some((_, value)) => (*value).into(),
                    None => self.base.get(col.as_str()).copied(),
                });
            let row = Row {
                seq: self.rows.len() as u64 + 1,
                at: self.at,
                up: self.up,
                span: self.every,
                v: v.collect(),
            };
            let told = self
                .watch
                .step(&self.header, &row, &self.calls, self.top.as_ref());
            self.told += told.len();
            for event in told {
                match self.events.iter_mut().find(|e| e.id == event.id) {
                    Some(old) => *old = event,
                    None => self.events.push(event),
                }
            }
            self.rows.push(row);
        }
    }

    pub fn quiet(&mut self, secs: u64) {
        self.go(secs, NOTHING);
    }

    /// Time without rows.
    pub fn gap(&mut self, secs: u64) {
        self.at += secs * 1000;
        self.up += secs * 1000;
    }

    pub fn of(&self, kind: Kind) -> Vec<&Event> {
        self.events.iter().filter(|e| e.kind == kind).collect()
    }

    pub fn degraded(&self) -> Vec<Kind> {
        let point = [Kind::Started, Kind::Agents, Kind::Reconnected];
        let kinds = self.events.iter().map(|e| e.kind);
        kinds.filter(|k| !point.contains(k)).collect()
    }
}

pub(crate) const NOTHING: &[(&str, i64)] = &[];

const MACHINE_QUIET: [(&str, i64); 13] = [
    ("cpu_pm", 150),
    ("mem_avail_mib", 9_000),
    ("swap_used_mib", 0),
    ("swap_in_bs", 0),
    ("swap_out_bs", 0),
    ("psi_mem_pm", 0),
    ("psi_io_pm", 5),
    ("psi_cpu_pm", 10),
    ("disk_free_mib", 80_000),
    ("disk_lat_us", 800),
    ("disk_queue_c", 5),
    ("net_err", 0),
    ("net_drop", 0),
];

pub(crate) fn agent(pane: &str, cpu_pm: i64) -> Proc {
    Proc {
        kind: ProcKind::Agent,
        name: String::new(),
        pane: Some(pane.into()),
        session: None,
        procs: 3,
        cpu_pm: Some(cpu_pm),
        rss_kib: Some(400_000),
        rd_bs: None,
        wr_bs: None,
    }
}

pub(crate) fn top(at: u64, list: Vec<Proc>) -> Top {
    Top {
        at,
        span: 15_000,
        cpu: (0..list.len() as u8).collect(),
        seen: list.len() as u32,
        list,
        ..Top::default()
    }
}

/// `n` calls of `ms`, all of one part and group.
pub(crate) fn calls(group: Group, part: Part, n: u32, ms: u64) -> Calls {
    let mut hist = crate::hist::Hist::default();
    (0..n).for_each(|_| hist.add(ms * 1000));
    Calls {
        group,
        part,
        hist,
        timeouts: 0,
        cancelled: 0,
        errors: 0,
        unsplit: 0,
    }
}
