//! The processes of a machine, summed up by whose they are (ADR 0020,
//! "Processes").
//!
//! [`Procs::look`] goes through all processes once: each is in the tree of the
//! nearest root above it (an agent's host, or the measuring process itself), or
//! in `other`, there by the file name of its program. Arguments, paths and
//! users are never read.
//!
//! What a sum is worth: a process that ended since the last look is no longer
//! asked, so the CPU and the I/O of a tree are at least what is told. One that
//! may not be asked for its I/O (another user's) is not in that sum; a sum
//! nobody could be asked for is `None`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::wire::{Cell, Proc, ProcKind, Top};

#[cfg(target_os = "linux")]
#[path = "procs/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "procs/windows.rs"]
mod system;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "procs/none.rs"]
mod system;

#[cfg(any(windows, test))]
mod nt_buffer;
#[cfg(any(target_os = "linux", test))]
mod pid_text;

/// So many lead by each resource.
const LEADERS: usize = 10;
/// A host makes its epoch right after it began. Its beginning is reckoned with
/// the clock of now, which may have been set since: so much is forgiven.
const EPOCH_SLACK_MS: u64 = 2000;
/// Beginnings are told in units of 100 ns.
const PER_MS: u64 = 10_000;
/// Names are kept until there are so many; then those in use.
const NAMES: usize = 1024;

/// The host of an agent, as the server knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub pid: u32,
    /// When it made its epoch (unix ms): the process with this pid is the host
    /// only when it began before.
    pub epoch_ms: u64,
    pub pane: String,
    pub session: Option<String>,
}

/// One process. It is the same one as long as `pid` and `start` are.
#[derive(Debug, Clone)]
struct Seen {
    pid: u32,
    parent: u32,
    /// 100 ns since the system's zero (the boot, or 1601).
    start: u64,
    cpu_us: u64,
    rss_kib: u64,
    threads: u32,
    /// Bytes read and written; `None`: may not be known.
    io: Option<(u64, u64)>,
    /// The kernel's own word for it; the file's name is looked up again when it
    /// changes, for then another program runs in the process.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    tag: [u8; 16],
    /// Of the program's file.
    name: Arc<str>,
}

/// All processes at one moment.
struct Look {
    /// By pid.
    list: Vec<Seen>,
    /// There, and not to be looked at.
    hidden: u32,
    /// The moment, 100 ns since the system's zero.
    now: u64,
    /// The system's zero in unix ms, by the clock of now.
    zero_ms: i64,
}

fn find(list: &[Seen], pid: u32) -> Option<usize> {
    list.binary_search_by_key(&pid, |p| p.pid).ok()
}

/// One text for each name.
#[derive(Default)]
struct Names(HashSet<Arc<str>>);

impl Names {
    fn get(&mut self, name: &str) -> Arc<str> {
        if let Some(known) = self.0.get(name) {
            return Arc::clone(known);
        }
        if self.0.len() >= NAMES {
            self.0.retain(|n| Arc::strong_count(n) > 1);
        }
        let new: Arc<str> = name.into();
        self.0.insert(Arc::clone(&new));
        new
    }
}

/// What a process calls itself, where its file's name is not told. That may
/// have more in it than a name (`tmux: server`, a title), so it ends at the
/// first character that is not usual in one.
#[cfg(any(target_os = "linux", test))]
fn plain(word: &str) -> &str {
    let usual = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '@');
    let word = word.trim_start_matches(|c| !usual(c));
    let end = word.find(|c| !usual(c)).unwrap_or(word.len());
    match &word[..end] {
        "" => "?",
        word => word,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    procs: u32,
    cpu_us: Option<u64>,
    rss_kib: u64,
    io: Option<(u64, u64)>,
}

impl Sum {
    fn add(&mut self, now: &Seen, before: Option<&Seen>, new: bool) {
        self.procs += 1;
        self.rss_kib = self.rss_kib.saturating_add(now.rss_kib);
        // One that began since the last look counted from nothing; one that is
        // only seen for the first time has no base.
        let cpu = match before {
            Some(old) => now.cpu_us.checked_sub(old.cpu_us),
            None => new.then_some(now.cpu_us),
        };
        if let Some(cpu) = cpu {
            *self.cpu_us.get_or_insert(0) += cpu;
        }
        let io = now.io.and_then(|(rd, wr)| match before {
            Some(old) => {
                let (old_rd, old_wr) = old.io?;
                Some((rd.checked_sub(old_rd)?, wr.checked_sub(old_wr)?))
            }
            None => new.then_some((rd, wr)),
        });
        if let Some((rd, wr)) = io {
            let sum = self.io.get_or_insert((0, 0));
            sum.0 = sum.0.saturating_add(rd);
            sum.1 = sum.1.saturating_add(wr);
        }
    }
}

const OWN: u32 = 0;
const OTHER: u32 = u32::MAX;
const UNKNOWN: u32 = u32::MAX - 1;

/// Whose each process is: [`OWN`], `1 + i` for the root `i`, or [`OTHER`].
/// `owner` has the roots' own marks already.
fn owners(list: &[Seen], owner: &mut [u32], path: &mut Vec<usize>) {
    for first in 0..list.len() {
        let mut at = first;
        path.clear();
        let whose = loop {
            if owner[at] != UNKNOWN {
                break owner[at];
            }
            // (Until the way is known: a circle ends here, too.)
            owner[at] = OTHER;
            path.push(at);
            let child = &list[at];
            // A parent that began later is another process with its pid.
            let parent = find(list, child.parent)
                .filter(|p| child.parent != child.pid && list[*p].start <= child.start);
            match parent {
                Some(parent) => at = parent,
                None => break OTHER,
            }
        };
        for at in path.iter() {
            owner[*at] = whose;
        }
    }
}

/// The processes of this machine. For one thread; costs some 10 us for each
/// process on Linux.
#[derive(Default)]
pub struct Procs {
    source: system::Source,
    names: Names,
    last: Option<(Instant, Look)>,
    /// Hosts that were found, with their beginning: after that the clock
    /// may be set as it likes.
    hosts: HashMap<(u32, u64), u64>,
    own_threads: Option<u32>,
}

impl Procs {
    pub fn new() -> Procs {
        Procs::default()
    }

    /// Goes through all processes. `own`: the measuring process. A root whose
    /// process is not there any more has no row. `None`: this system does not
    /// tell, or not now; the next look then has the longer span.
    ///
    /// The first look has no CPU and no I/O. `list` has the leaders, at most
    /// ten by each resource and none that used nothing, and always the
    /// measuring process' own tree, wherever it stands.
    pub fn look(&mut self, roots: &[Root], own: u32) -> Option<Top> {
        let at = Instant::now();
        let before = self.last.as_ref().map(|(_, l)| l.list.as_slice());
        let now = self.source.look(before.unwrap_or(&[]), &mut self.names)?;
        let utc = SystemTime::now().duration_since(UNIX_EPOCH);
        let utc = utc.map_or(0, |t| t.as_millis() as u64);
        let last = self.last.as_ref();
        let last =
            last.map(|(then, l)| (l, at.saturating_duration_since(*then).as_micros() as u64));
        let mut top = sum(last, &now, roots, own, &mut self.hosts);
        top.at = utc;
        self.own_threads = find(&now.list, own).map(|i| now.list[i].threads);
        self.last = Some((at, now));
        Some(top)
    }

    /// How many threads the measuring process had at the last look.
    pub fn own_threads(&self) -> Option<u32> {
        self.own_threads
    }
}

/// Where each root's process is in the list, if that is still its host.
fn hosts_of(
    now: &Look,
    roots: &[Root],
    hosts: &mut HashMap<(u32, u64), u64>,
) -> Vec<Option<usize>> {
    let key = |root: &Root| (root.pid, root.epoch_ms);
    let found = roots
        .iter()
        .map(|root| {
            let at = find(&now.list, root.pid)?;
            let start = now.list[at].start;
            let known = hosts.get(&key(root)).copied().unwrap_or_else(|| {
                let began = now.zero_ms.saturating_add((start / PER_MS) as i64);
                let limit = root.epoch_ms.saturating_add(EPOCH_SLACK_MS);
                if i64::try_from(limit).is_ok_and(|limit| began > limit) {
                    return u64::MAX;
                }
                hosts.insert(key(root), start);
                start
            });
            (known == start).then_some(at)
        })
        .collect();
    if hosts.len() > roots.len() {
        let there: HashSet<(u32, u64)> = roots.iter().map(key).collect();
        hosts.retain(|host, _| there.contains(host));
    }
    found
}

/// `last`: the look before, and how many us ago that was.
fn sum(
    last: Option<(&Look, u64)>,
    now: &Look,
    roots: &[Root],
    own: u32,
    hosts: &mut HashMap<(u32, u64), u64>,
) -> Top {
    let list = &now.list;
    let mut owner = vec![UNKNOWN; list.len()];
    for (i, at) in hosts_of(now, roots, hosts).into_iter().enumerate() {
        if let Some(at) = at.filter(|at| owner[*at] == UNKNOWN) {
            owner[at] = 1 + i as u32;
        }
    }
    if let Some(at) = find(list, own) {
        owner[at] = OWN;
    }
    owners(list, &mut owner, &mut Vec::new());

    let mut trees = vec![Sum::default(); 1 + roots.len()];
    let mut others: HashMap<&str, Sum> = HashMap::new();
    let old = last.map_or(&[][..], |(l, _)| l.list.as_slice());
    let mut next = 0;
    for (p, owner) in list.iter().zip(&owner) {
        // (Both lists are by pid.)
        while old.get(next).is_some_and(|o| o.pid < p.pid) {
            next += 1;
        }
        let before = old
            .get(next)
            .filter(|o| (o.pid, o.start) == (p.pid, p.start));
        let new = last.is_some_and(|(l, _)| p.start > l.now);
        let sum = match trees.get_mut(*owner as usize) {
            Some(tree) => tree,
            None => others.entry(&p.name).or_default(),
        };
        sum.add(p, before, new);
    }

    let span_us = last.map_or(0, |(_, span)| span);
    let per_second = |n: u64, times: u64| -> Cell {
        let out = (u128::from(n) * u128::from(times)).checked_div(u128::from(span_us))?;
        i64::try_from(out).ok()
    };
    let row = |kind, name: &str, root: Option<&Root>, sum: &Sum| Proc {
        kind,
        name: name.to_string(),
        pane: root.map(|r| r.pane.clone()),
        session: root.and_then(|r| r.session.clone()),
        procs: sum.procs,
        cpu_pm: sum.cpu_us.and_then(|us| per_second(us, 1000)),
        rss_kib: i64::try_from(sum.rss_kib).ok(),
        rd_bs: sum.io.and_then(|(rd, _)| per_second(rd, 1_000_000)),
        wr_bs: sum.io.and_then(|(_, wr)| per_second(wr, 1_000_000)),
    };
    let mut others: Vec<(&str, Sum)> = others.into_iter().collect();
    others.sort_unstable_by_key(|(name, _)| *name);
    let trees = trees.iter().enumerate().filter(|(_, sum)| sum.procs > 0);
    let all: Vec<(Option<usize>, &str, Sum)> = trees
        .map(|(i, sum)| (Some(i), "", *sum))
        .chain(others.into_iter().map(|(name, sum)| (None, name, sum)))
        .collect();

    let mut top = Top {
        span: span_us / 1000,
        seen: (list.len() as u32).saturating_add(now.hidden),
        hidden: now.hidden,
        ..Top::default()
    };
    let mut place: Vec<Option<u8>> = vec![None; all.len()];
    let mut put = |i: usize| {
        *place[i].get_or_insert_with(|| {
            let (tree, name, sum) = &all[i];
            top.list.push(match tree {
                Some(0) => row(ProcKind::Own, "", None, sum),
                Some(n) => row(ProcKind::Agent, "", roots.get(n - 1), sum),
                None => row(ProcKind::Other, name, None, sum),
            });
            // (At most 1 + 3 * LEADERS.)
            (top.list.len() - 1) as u8
        })
    };
    if all.first().is_some_and(|(tree, ..)| *tree == Some(0)) {
        put(0);
    }
    let mut leaders = |of: &dyn Fn(&Sum) -> u64| -> Vec<u8> {
        let used = all.iter().enumerate().map(|(i, (_, _, sum))| (of(sum), i));
        let mut used: Vec<(u64, usize)> = used.filter(|(n, _)| *n > 0).collect();
        // (Equal ones in the order they stand in.)
        used.sort_unstable_by_key(|(n, i)| (std::cmp::Reverse(*n), *i));
        used.truncate(LEADERS);
        used.into_iter().map(|(_, i)| put(i)).collect()
    };
    let cpu = leaders(&|s| s.cpu_us.unwrap_or(0));
    let rss = leaders(&|s| s.rss_kib);
    let io = leaders(&|s| s.io.map_or(0, |(rd, wr)| rd.saturating_add(wr)));
    (top.cpu, top.rss, top.io) = (cpu, rss, io);
    top
}

#[cfg(test)]
#[path = "procs/tests.rs"]
mod tests;
