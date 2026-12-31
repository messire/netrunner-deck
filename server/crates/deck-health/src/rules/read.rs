//! One row against the limits: what is over, what is not, what is not known.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};

use super::limits::{High, Limits, Low};
use crate::hist::Hist;
use crate::wire::{Calls, Fact, Group, Kind, Part, Row};

/// Errors are counted over this time, whatever a row covers.
const NET_WINDOW_MS: u64 = 30_000;
/// The quiet round trip is the best of so many minutes.
const QUIET_MINUTES: usize = 30;
/// Percentiles are of this time and the one before it.
const CALLS_WINDOW_MS: u64 = 30_000;
/// Facts of one event.
const FACTS: usize = 6;

/// `Fact::col` of the mean way of a call, which is no column.
pub const WAY: &str = "calls_way_us";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Under,
    /// Between the two limits: neither begins nor ends anything.
    Between,
    Over,
    /// So bad that it need not last.
    Hard,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    pub col: Cow<'static, str>,
    pub value: i64,
    pub limit: i64,
    pub level: Level,
    /// The value in per mille of the limit (of a low one: the other way round).
    pub ratio: i64,
}

fn over(col: impl Into<Cow<'static, str>>, value: Option<i64>, limit: High) -> Option<Reading> {
    let value = value?;
    Some(Reading {
        col: col.into(),
        value,
        limit: limit.over,
        level: match value {
            v if v >= limit.over => Level::Over,
            v if v < limit.back => Level::Under,
            _ => Level::Between,
        },
        ratio: value.saturating_mul(1000) / limit.over.max(1),
    })
}

fn under(col: &'static str, value: Option<i64>, limit: Low) -> Option<Reading> {
    let value = value?;
    Some(Reading {
        col: col.into(),
        value,
        limit: limit.under,
        level: match value {
            v if v <= limit.under => Level::Over,
            v if v > limit.back => Level::Under,
            _ => Level::Between,
        },
        ratio: limit.under.saturating_mul(1000) / value.max(1),
    })
}

/// What a rule makes of a row.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Judged {
    /// `None`: not known, and that proves nothing.
    pub level: Option<Level>,
    /// Those that are known, most telling first.
    pub readings: Vec<Reading>,
    /// Little memory with nothing that could confirm it: a guess.
    pub alone: bool,
}

impl Judged {
    /// How far over the limit the worst one is.
    pub fn score(&self) -> i64 {
        let bad = self.readings.iter().filter(|r| r.level >= Level::Over);
        bad.map(|r| r.ratio).max().unwrap_or(0)
    }

    pub fn knows(&self, col: &str) -> bool {
        self.readings.iter().any(|r| r.col == col)
    }

    /// The limit is told only of a figure that has passed it.
    pub fn facts(&self) -> Vec<Fact> {
        let told = self.readings.iter().take(FACTS);
        told.map(|r| Fact {
            col: r.col.to_string(),
            value: r.value,
            limit: (r.level >= Level::Over).then_some(r.limit),
        })
        .collect()
    }

    fn of(level: Option<Level>, mut readings: Vec<Reading>) -> Self {
        readings.sort_by_key(|r| std::cmp::Reverse((r.level, r.ratio)));
        Self {
            level,
            readings,
            alone: false,
        }
    }
}

type Parts = Vec<Option<Reading>>;

/// Any of them is enough to begin. To end, those that showed it (`by`) have
/// to be known again.
fn any(by: &[String], parts: &Parts) -> Option<Level> {
    let worst = parts.iter().flatten().map(|r| r.level).max()?;
    let blind = by
        .iter()
        .any(|col| !parts.iter().flatten().any(|r| r.col == *col));
    (worst >= Level::Over || !blind).then_some(worst)
}

/// All of them are needed: one that is fine is enough to say no.
fn all(levels: &[Option<Level>]) -> Option<Level> {
    if levels.contains(&Some(Level::Under)) {
        return Some(Level::Under);
    }
    levels
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min()
}

fn level(reading: &Option<Reading>) -> Option<Level> {
    reading.as_ref().map(|r| r.level)
}

/// Whose rows they are, seen by their columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Series {
    Node,
    Desk,
    Link,
}

pub(crate) fn series<S: AsRef<str>>(header: &[S]) -> Series {
    let has = |col: &str| header.iter().any(|name| name.as_ref() == col);
    match () {
        _ if has("rtt_us") || has("talk_up") => Series::Link,
        _ if has("ui_lag_ms") => Series::Desk,
        _ => Series::Node,
    }
}

impl Series {
    pub fn kinds(self) -> &'static [Kind] {
        use Kind::*;
        match self {
            Self::Node => &[Cpu, Memory, DiskSlow, DiskFull, Queue, Handler, Net],
            Self::Desk => &[Cpu, Memory, DiskSlow, DiskFull, Ui, Net],
            Self::Link => &[LinkLost, Transport, Net, Queue],
        }
    }
}

pub(crate) fn cell<S: AsRef<str>>(header: &[S], row: &Row, col: &str) -> Option<i64> {
    let at = header.iter().position(|name| name.as_ref() == col)?;
    *row.v.get(at)?
}

/// The durations of one part of one group in the last 30 to 60 s, from counts
/// that grow for a minute and then begin anew.
#[derive(Debug, Clone, Default)]
struct Roll {
    seen: Hist,
    now: Hist,
    before: Hist,
}

/// What came to `was` until it became `is`; `None` when it is not the same count.
fn since(is: &Hist, was: &Hist) -> Option<Hist> {
    let mut new = Hist {
        n: is.n.checked_sub(was.n)?,
        sum_us: is.sum_us.checked_sub(was.sum_us)?,
        max_us: is.max_us,
        b: Vec::new(),
    };
    let mut left = was.b.iter().peekable();
    for (bucket, n) in &is.b {
        let had = left.next_if(|(b, _)| b == bucket).map_or(0, |(_, n)| *n);
        match n.checked_sub(had)? {
            0 => {}
            more => new.b.push((*bucket, more)),
        }
    }
    left.next().is_none().then_some(new)
}

impl Roll {
    fn add(&mut self, is: &Hist) {
        let new = since(is, &self.seen).unwrap_or_else(|| is.clone());
        if new.n > 0 {
            self.now.merge(&new);
        }
        self.seen = is.clone();
    }

    fn turn(&mut self) {
        self.before = std::mem::take(&mut self.now);
    }

    fn whole(&self) -> Hist {
        let mut whole = self.before.clone();
        whole.merge(&self.now);
        whole
    }
}

#[derive(Debug, Clone, Copy)]
struct NetSpan {
    up: u64,
    span: u64,
    err: Option<i64>,
    drop: Option<i64>,
}

/// What a rule needs of the rows before. Its size does not grow with time.
#[derive(Debug, Clone, Default)]
pub(crate) struct Past {
    /// Of all memory, when known.
    mem_total_mib: Option<i64>,
    swap_total_mib: Option<i64>,
    /// These were known once: that one is missing now is no lack of it.
    has_psi: bool,
    has_swap: bool,
    /// The best round trip of each minute.
    quiet: VecDeque<(u64, i64)>,
    net: VecDeque<NetSpan>,
    calls: BTreeMap<(Group, Part), Roll>,
    turned: u64,
}

/// Its calls take long by nature, and have a limit of their own.
pub(crate) fn long(group: Group) -> bool {
    use Group::*;
    matches!(group, Files | Archive | Git | Usage | Accounts)
}

fn name<T: serde::Serialize>(of: T) -> String {
    match serde_json::to_value(of) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

impl Past {
    /// After a gap: errors and durations from before it say nothing any more.
    pub fn forget(&mut self) {
        self.net.clear();
        self.calls.clear();
    }

    /// The figures that hardly change.
    pub fn fixed(&mut self, fixed: &BTreeMap<String, i64>) {
        self.mem_total_mib = fixed.get("mem_total_mib").copied();
        self.swap_total_mib = fixed.get("swap_total_mib").copied();
    }

    /// Whether a lack of memory would show in anything but how much is left.
    /// Not on Windows, nor on a Linux without swap and without PSI.
    fn shows_lack<S: AsRef<str>>(&self, header: &[S]) -> bool {
        // (A brief has no column for it, and says nothing about it.)
        let told = header.iter().any(|name| name.as_ref() == "swap_in_bs");
        self.has_psi || (self.swap_total_mib != Some(0) && (self.has_swap || !told))
    }

    pub fn add<S: AsRef<str>>(&mut self, header: &[S], row: &Row, calls: &[Calls]) {
        self.has_psi |= cell(header, row, "psi_mem_pm").is_some();
        self.has_swap |= cell(header, row, "swap_in_bs").is_some();
        if let Some(rtt) = cell(header, row, "rtt_us") {
            let minute = row.up / 60_000;
            match self.quiet.back_mut() {
                Some((at, best)) if *at == minute => *best = rtt.min(*best),
                _ => self.quiet.push_back((minute, rtt)),
            }
            if self.quiet.len() > QUIET_MINUTES {
                self.quiet.pop_front();
            }
        }
        self.net.push_back(NetSpan {
            up: row.up,
            span: row.span,
            err: cell(header, row, "net_err"),
            drop: cell(header, row, "net_drop"),
        });
        self.net.retain(|n| n.up + NET_WINDOW_MS > row.up);

        if row.up.saturating_sub(self.turned) >= CALLS_WINDOW_MS {
            self.turned = row.up;
            self.calls.values_mut().for_each(Roll::turn);
            self.calls
                .retain(|_, r| r.now.n + r.before.n + r.seen.n > 0);
        }
        // Not among them: a new minute has begun without it.
        for (key, roll) in &mut self.calls {
            if !calls.iter().any(|c| (c.group, c.part) == *key) {
                roll.seen = Hist::default();
            }
        }
        for c in calls {
            if matches!(c.part, Part::Run | Part::Wait | Part::Credit | Part::Rest) {
                self.calls
                    .entry((c.group, c.part))
                    .or_default()
                    .add(&c.hist);
            }
        }
    }

    /// Errors or drops of the window. The limits are for all of it; for less
    /// (a brief, a new run) they are less, but never under a half.
    fn net_of(&self, col: &'static str, limit: High) -> Option<Reading> {
        let of = |n: &NetSpan| if col == "net_err" { n.err } else { n.drop };
        of(self.net.back()?)?;
        let known = || self.net.iter().filter(|n| of(n).is_some());
        let covered: u64 = known().map(|n| n.span).sum();
        let covered = covered.clamp(NET_WINDOW_MS / 2, NET_WINDOW_MS) as i64;
        let part = |v: i64| (v * covered / NET_WINDOW_MS as i64).max(1);
        let limit = High {
            over: part(limit.over),
            back: part(limit.back),
        };
        over(col, Some(known().filter_map(of).sum()), limit)
    }

    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.quiet.len() + self.net.len() + self.calls.len()
    }

    fn quiet_us(&self) -> Option<i64> {
        self.quiet.iter().map(|(_, best)| *best).min()
    }

    fn handler(&self, limits: &Limits) -> Parts {
        let rolls = self.calls.iter();
        rolls
            .filter_map(|((group, part), roll)| {
                let limit = match part {
                    Part::Wait => limits.wait_us,
                    Part::Run if long(*group) => limits.run_long_us,
                    Part::Run => limits.run_us,
                    _ => return None,
                };
                let hist = roll.whole();
                let p95 = (hist.n >= limits.calls_enough).then(|| hist.at_pm(950));
                let col = format!("{}_us.{}", name(part), name(group));
                Some(over(col, p95.flatten().map(|us| us as i64), limit))
            })
            .collect()
    }

    /// Means add up where percentiles do not.
    fn way_us(&self, limits: &Limits) -> Option<i64> {
        let (mut n, mut sum) = (0, 0);
        for ((group, part), roll) in &self.calls {
            if long(*group) || !matches!(part, Part::Credit | Part::Rest) {
                continue;
            }
            let hist = roll.whole();
            sum += hist.sum_us;
            // Every call that was taken apart has a rest.
            n += if *part == Part::Rest { hist.n } else { 0 };
        }
        (n >= limits.calls_enough).then(|| (sum / n) as i64)
    }

    /// `row` has to be the one that was added last. `by`: the columns that
    /// have shown the event that is open.
    pub fn judge<S: AsRef<str>>(
        &self,
        kind: Kind,
        header: &[S],
        row: &Row,
        limits: &Limits,
        by: &[String],
    ) -> Judged {
        let get = |col: &str| cell(header, row, col);
        let high = |col: &'static str, limit: High| over(col, get(col), limit);
        let share = |limit: High| {
            let of = |pm: i64| (pm * row.span as i64 / 1000).max(1);
            High {
                over: of(limit.over),
                back: of(limit.back),
            }
        };
        let either = |parts: Parts| {
            let level = any(by, &parts);
            Judged::of(level, parts.into_iter().flatten().collect())
        };
        match kind {
            Kind::Cpu => {
                let cpu = high("cpu_pm", limits.cpu_pm);
                let psi = high("psi_cpu_pm", limits.psi_cpu_pm);
                let whole = match level(&psi) {
                    None => level(&cpu),
                    known => all(&[level(&cpu), known]),
                };
                Judged::of(whole, [cpu, psi].into_iter().flatten().collect())
            }
            Kind::Memory => {
                let swap = [
                    high("swap_in_bs", limits.swap_bs),
                    high("swap_out_bs", limits.swap_bs),
                ];
                let psi = high("psi_mem_pm", limits.psi_mem_pm);
                let swapping = all(&[level(&swap[0]), level(&swap[1])]);
                // Either shows it. Quiet swap alone does not say that nobody waits.
                let want = match level(&psi) {
                    None => swapping.filter(|level| *level > Level::Under),
                    psi => swapping.max(psi),
                };
                let alone = want.is_none() && !self.shows_lack(header);
                let avail = self.avail(&get, limits, alone);
                let whole = match alone {
                    true => level(&avail),
                    false => all(&[want, level(&avail)]),
                };
                let [a, b] = swap;
                let known = [a, b, psi, avail].into_iter().flatten().collect();
                Judged {
                    alone,
                    ..Judged::of(whole, known)
                }
            }
            Kind::DiskSlow => {
                let lat = high("disk_lat_us", limits.disk_lat_us);
                let queue = high("disk_queue_c", limits.disk_queue_c);
                let psi = high("psi_io_pm", limits.psi_io_pm);
                let slow = all(&[level(&lat), level(&queue)]);
                let whole = slow.max(level(&psi));
                Judged::of(whole, [lat, queue, psi].into_iter().flatten().collect())
            }
            Kind::DiskFull => either(vec![under(
                "disk_free_mib",
                get("disk_free_mib"),
                limits.disk_free_mib,
            )]),
            Kind::Queue => either(vec![
                high("q_oldest_ms", limits.queue_oldest_ms),
                high("q_bytes", limits.queue_bytes),
                high("write_blocked_ms", share(limits.write_blocked_pm)),
                high("out_oldest_ms", limits.queue_oldest_ms),
                high("out_bytes", limits.queue_bytes),
            ]),
            Kind::Handler => {
                let mut parts = self.handler(limits);
                parts.push(high("calls_oldest_ms", limits.calls_oldest_ms));
                either(parts)
            }
            Kind::Net => either(vec![
                self.net_of("net_err", limits.net_err),
                self.net_of("net_drop", limits.net_drop),
            ]),
            Kind::Ui => {
                let mut parts = vec![
                    high("ui_lag_ms", limits.ui_lag_ms),
                    high("ui_paint_ms", limits.ui_paint_ms),
                ];
                for part in parts.iter_mut().flatten() {
                    if part.value >= limits.ui_hang_ms as i64 {
                        part.level = Level::Hard;
                    }
                }
                either(parts)
            }
            Kind::Transport => either(self.transport(&get, share(limits.out_blocked_pm), limits)),
            Kind::LinkLost => {
                let mut up = under("talk_up", get("talk_up"), Low { under: 0, back: 0 });
                if let Some(up) = up.as_mut().filter(|up| up.level >= Level::Over) {
                    // No figure is worse than no answer.
                    up.ratio = i64::MAX;
                }
                either(vec![up, high("beats_missed", limits.beats_missed)])
            }
            Kind::Started | Kind::Agents | Kind::Reconnected => Judged::default(),
        }
    }

    /// `alone`: nothing else can show it, so it has to be less.
    fn avail(
        &self,
        get: &impl Fn(&str) -> Option<i64>,
        limits: &Limits,
        alone: bool,
    ) -> Option<Reading> {
        let (share, mib) = match alone {
            true => (limits.mem_alone_pm, limits.mem_alone_mib),
            false => (limits.mem_avail_pm, limits.mem_avail_mib),
        };
        let pm = under("mem_avail_pm", get("mem_avail_pm"), share);
        let limit = match self.mem_total_mib {
            Some(total) if total > 0 => Low {
                under: total * share.under / 1000,
                back: total * share.back / 1000,
            },
            _ => mib,
        };
        pm.or_else(|| under("mem_avail_mib", get("mem_avail_mib"), limit))
    }

    fn transport(
        &self,
        get: &impl Fn(&str) -> Option<i64>,
        blocked: High,
        limits: &Limits,
    ) -> Parts {
        let quiet = self.quiet_us().unwrap_or(0);
        let times = |c: i64| quiet.saturating_mul(c) / 100;
        let own = High {
            over: limits.rtt_us.over.max(times(limits.rtt_times_c.over)),
            back: limits.rtt_us.back.max(times(limits.rtt_times_c.back)),
        };
        let rtt = High {
            over: own.over.min(limits.rtt_worst_us.over),
            back: own.back.min(limits.rtt_worst_us.back),
        };
        let beside_quiet = |limit: High| High {
            over: limit.over.max(quiet),
            back: limit.back.max(quiet / 2),
        };
        vec![
            over("rtt_us", get("rtt_us"), rtt),
            over(
                "jitter_us",
                get("jitter_us"),
                beside_quiet(limits.jitter_us),
            ),
            over("out_blocked_ms", get("out_blocked_ms"), blocked),
            // A few round trips are the way of any call.
            over(
                WAY,
                self.way_us(limits),
                High {
                    over: limits.way_us.over.max(times(400)),
                    back: limits.way_us.back.max(times(300)),
                },
            ),
        ]
    }
}
