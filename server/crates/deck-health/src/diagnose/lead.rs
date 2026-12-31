//! Who leads in a resource, when somebody clearly does: at least half of all
//! that was used, and twice as much as the next one.

use super::*;
use crate::wire::Proc;

fn clear(top: &Top, of: impl Fn(&Proc) -> Option<i64>, busy: Option<i64>) -> Option<&Proc> {
    let mut by: Vec<_> = top.list.iter().filter_map(|p| Some((of(p)?, p))).collect();
    by.sort_by_key(|(value, _)| std::cmp::Reverse(*value));
    let (most, who) = *by.first()?;
    let next = by.get(1).map_or(0, |(value, _)| *value);
    let listed: i64 = by.iter().map(|(value, _)| *value).sum();
    let busy = busy.unwrap_or(0).max(listed);
    (most > 0 && most * 2 >= busy && most >= next * 2).then_some(who)
}

/// `event` with its facts; `top` when it has none of its peak.
pub(super) fn lead(
    event: &Event,
    top: Option<&Top>,
    fixed: &BTreeMap<String, i64>,
) -> Option<Proc> {
    let top = event.at_peak.as_ref().or(top)?;
    let fact = |col: &str| event.facts.iter().find(|f| f.col == col).map(|f| f.value);
    match event.kind {
        Kind::Cpu => {
            // The machine's is of all cores, a process's of one.
            let cores = fixed.get("cores");
            let busy = fact("cpu_pm").zip(cores).map(|(pm, cores)| pm * cores);
            clear(top, |p| p.cpu_pm, busy)
        }
        Kind::Memory => {
            let total = fixed.get("mem_total_mib");
            let used = total.zip(fact("mem_avail_mib"));
            let used = used.map(|(total, avail)| (total - avail) * 1024);
            clear(top, |p| p.rss_kib, used)
        }
        Kind::DiskSlow => {
            let io = |p: &Proc| match (p.rd_bs, p.wr_bs) {
                (None, None) => None,
                (rd, wr) => Some(rd.unwrap_or(0) + wr.unwrap_or(0)),
            };
            clear(top, io, None)
        }
        _ => None,
    }
    .cloned()
}
