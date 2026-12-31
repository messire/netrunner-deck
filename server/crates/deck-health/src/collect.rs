//! What a machine tells of itself, without a program and without more rights
//! (ADR 0020, "A sample"): `/proc` on Linux, the system's calls on Windows,
//! nothing elsewhere.
//!
//! A [`Collector`] keeps its last look at the counters; a rate is made of two
//! looks at the same counter of the same thing. What is only read here is in
//! `linux.rs` and `windows.rs`; the texts of `/proc` are taken apart in
//! `proc_text.rs`, and what follows from two looks is the same everywhere.
//!
//! One pass blocks on nothing that a dead disk or network could hold, but for
//! the room on the disk: that is asked by [`Space::look`], on another thread.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::wire::{Cap, Caps, Cell, MACHINE, SELF};

#[cfg(any(target_os = "linux", test))]
mod proc_text;

#[cfg(target_os = "linux")]
#[path = "collect/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "collect/windows.rs"]
mod system;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "collect/none.rs"]
mod system;

/// Figures of the disk's room that are older are not told any more: whoever
/// looks at it hangs, or has ended.
const SPACE_OLD: Duration = Duration::from_secs(12 * 60);
/// So long a name may take to be resolved for [`address_towards`].
const RESOLVE: Duration = Duration::from_secs(2);

const COLUMNS: usize = MACHINE.len() + SELF.len();

/// What was read, or why it never will be.
type Got<T> = Result<T, Cap>;

/// Why something could not be read.
fn cap_of(err: &io::Error) -> Cap {
    match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::Unsupported => Cap::Unsupported,
        io::ErrorKind::PermissionDenied => Cap::Denied,
        _ => Cap::Failed,
    }
}

// ---- one look --------------------------------------------------------------------

/// Counters in any unit, as long as it is the same for all of them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cpu {
    cores: u64,
    busy: u64,
    iowait: Option<u64>,
    /// Of all cores together, idle ones too.
    total: u64,
}

/// Bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Room {
    total: u64,
    /// Memory: free without swapping. Swap: in use.
    part: u64,
}

/// Counters of one whole disk. A partition is part of its disk, and a device
/// made of others counts what they count.
#[derive(Debug, Clone, PartialEq)]
struct Disk {
    id: String,
    ops: u64,
    /// Of all operations together.
    op_us: u64,
    /// Waiting and being done, times how long.
    queue_us: u64,
    busy_us: u64,
    rd: u64,
    wr: u64,
}

/// Counters of one interface.
#[derive(Debug, Clone, PartialEq)]
struct Net {
    id: String,
    rx: u64,
    tx: u64,
    err: u64,
    drop: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Nets {
    /// Without loopback, unless the route goes there.
    all: Vec<Net>,
    /// The `id` of the one that has the route's address.
    route: Option<String>,
}

/// All counters as they were at one moment.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    cpu: Got<Cpu>,
    load_c: Got<i64>,
    mem: Got<Room>,
    swap: Got<Room>,
    /// Bytes swapped in and out.
    swapped: Got<(u64, u64)>,
    /// Time somebody waited for memory, disk, CPU: us.
    psi: [Got<u64>; 3],
    disks: Got<Vec<Disk>>,
    nets: Got<Nets>,
    own_cpu_us: Got<u64>,
    own_rss_kib: Got<u64>,
    own_threads: Got<u64>,
    own_wr: Got<u64>,
}

impl Look {
    /// Nothing is known.
    #[cfg(any(test, not(any(target_os = "linux", windows))))]
    fn none(why: Cap) -> Look {
        Look {
            cpu: Err(why),
            load_c: Err(why),
            mem: Err(why),
            swap: Err(why),
            swapped: Err(why),
            psi: [Err(why); 3],
            disks: Err(why),
            nets: Err(why),
            own_cpu_us: Err(why),
            own_rss_kib: Err(why),
            own_threads: Err(why),
            own_wr: Err(why),
        }
    }
}

// ---- what two looks say ----------------------------------------------------------

/// How much a counter grew; `None` when it went back: it began again.
fn grown(before: u64, now: u64) -> Option<u64> {
    now.checked_sub(before)
}

/// `n * times / of`; `None` for nothing to divide by.
fn share(n: u64, times: u64, of: u64) -> Cell {
    let of = u128::from(of);
    let out = (u128::from(n) * u128::from(times)).checked_div(of)?;
    Some(i64::try_from(out).unwrap_or(i64::MAX))
}

fn cell(n: u64) -> Cell {
    Some(i64::try_from(n).unwrap_or(i64::MAX))
}

/// What the busiest disk did meanwhile: latency, queue, busy, read, written.
/// `None` when that is not known of each disk: it might be the busiest.
fn busiest(before: &[Disk], now: &[Disk], span_us: u64) -> Option<[Cell; 5]> {
    let mut most: Option<(u64, u64, [Cell; 5])> = None;
    for disk in now {
        let old = before.iter().find(|d| d.id == disk.id)?;
        let busy = grown(old.busy_us, disk.busy_us)?;
        let (rd, wr) = (grown(old.rd, disk.rd)?, grown(old.wr, disk.wr)?);
        let ops = grown(old.ops, disk.ops)?;
        let op_us = grown(old.op_us, disk.op_us)?;
        let queue = grown(old.queue_us, disk.queue_us)?;
        let rank = (busy, rd.saturating_add(wr));
        if most.as_ref().is_none_or(|(b, n, _)| rank > (*b, *n)) {
            let cells = [
                // (Without an operation there is no time of one.)
                share(op_us, 1, ops),
                share(queue, 100, span_us),
                share(busy, 1000, span_us).map(|pm| pm.min(1000)),
                share(rd, 1_000_000, span_us),
                share(wr, 1_000_000, span_us),
            ];
            most = Some((rank.0, rank.1, cells));
        }
    }
    most.map(|(_, _, cells)| cells)
}

/// Received, sent, errors and losses since `before`: of the route's
/// interface, else of all there were both times.
fn traffic(before: &Nets, now: &Nets) -> Option<[u64; 4]> {
    let counted = now
        .all
        .iter()
        .filter(|n| now.route.as_ref().is_none_or(|route| *route == n.id));
    let mut sum: Option<[u64; 4]> = None;
    for net in counted {
        // (One that came meanwhile has no base; the others have.)
        let Some(old) = before.all.iter().find(|n| n.id == net.id) else {
            continue;
        };
        let more = [
            grown(old.rx, net.rx)?,
            grown(old.tx, net.tx)?,
            grown(old.err, net.err)?,
            grown(old.drop, net.drop)?,
        ];
        let sum = sum.get_or_insert([0; 4]);
        for (sum, more) in sum.iter_mut().zip(more) {
            *sum = sum.saturating_add(more);
        }
    }
    sum
}

/// The cells of a row and why some are empty for good.
#[derive(Debug, Clone, PartialEq)]
struct Filled {
    v: Vec<Cell>,
    caps: Vec<(&'static str, Cap)>,
}

impl Filled {
    fn new() -> Filled {
        Filled {
            v: vec![None; COLUMNS],
            caps: Vec::new(),
        }
    }

    fn put(&mut self, name: &'static str, got: Got<Cell>) {
        let mut names = MACHINE.iter().chain(SELF);
        let at = names.position(|n| *n == name);
        debug_assert!(at.is_some(), "{name} is a column");
        match got {
            Ok(value) => {
                if let Some(place) = at.and_then(|at| self.v.get_mut(at)) {
                    *place = value;
                }
            }
            Err(why) => self.caps.push((name, why)),
        }
    }
}

/// The room on a disk: free, all of it (MiB).
type Free = (i64, i64);

/// `before`: the look before this one, and how long ago that was.
fn fill(before: Option<(&Look, Duration)>, now: &Look, free: Option<Got<Free>>) -> Filled {
    let mut row = Filled::new();
    let span_us = before.map_or(0, |(_, span)| span.as_micros() as u64);
    let old = before.map(|(look, _)| look).filter(|_| span_us > 0);

    // The same counter at both looks; a rate is empty when one is not known.
    fn both<T>(old: Option<&Got<T>>, now: &Got<T>) -> Option<(T, T)>
    where
        T: Copy,
    {
        Some((*old?.as_ref().ok()?, *now.as_ref().ok()?))
    }
    let per_second = |old: Option<&Got<u64>>, now: &Got<u64>| -> Got<Cell> {
        (*now)?;
        Ok(both(old, now)
            .and_then(|(a, b)| grown(a, b))
            .and_then(|n| share(n, 1_000_000, span_us)))
    };
    let of_time = |old: Option<&Got<u64>>, now: &Got<u64>| -> Got<Cell> {
        (*now)?;
        Ok(both(old, now)
            .and_then(|(a, b)| grown(a, b))
            .and_then(|n| share(n, 1000, span_us)))
    };

    let cpu = both(old.map(|o| &o.cpu), &now.cpu);
    let cpu_total = cpu.and_then(|(a, b)| grown(a.total, b.total));
    let of_cpu = |n: Option<u64>| {
        let pm = share(n?, 1000, cpu_total?)?;
        Some(pm.min(1000))
    };
    row.put(
        "cpu_pm",
        now.cpu
            .map(|_| of_cpu(cpu.and_then(|(a, b)| grown(a.busy, b.busy)))),
    );
    row.put(
        "iowait_pm",
        now.cpu.and_then(|c| match c.iowait {
            None => Err(Cap::Unsupported),
            Some(_) => Ok(of_cpu(cpu.and_then(|(a, b)| grown(a.iowait?, b.iowait?)))),
        }),
    );
    row.put("load_c", now.load_c.map(Some));
    row.put("mem_avail_mib", now.mem.map(|m| cell(m.part >> 20)));
    row.put("swap_used_mib", now.swap.map(|s| cell(s.part >> 20)));
    let swapped = |look: &Look, out: bool| look.swapped.map(|(i, o)| if out { o } else { i });
    for (name, out) in [("swap_in_bs", false), ("swap_out_bs", true)] {
        let old = old.map(|o| swapped(o, out));
        row.put(name, per_second(old.as_ref(), &swapped(now, out)));
    }
    for (i, name) in ["psi_mem_pm", "psi_io_pm", "psi_cpu_pm"].iter().enumerate() {
        let pm = of_time(old.map(|o| &o.psi[i]), &now.psi[i]);
        row.put(name, pm.map(|pm| pm.map(|pm| pm.min(1000))));
    }
    match free {
        Some(free) => row.put("disk_free_mib", free.map(|(free, _)| Some(free))),
        None => row.put("disk_free_mib", Ok(None)),
    }
    let disk = [
        "disk_lat_us",
        "disk_queue_c",
        "disk_busy_pm",
        "disk_rd_bs",
        "disk_wr_bs",
    ];
    let done = now.disks.as_ref().map(|disks| {
        let old = old.and_then(|o| o.disks.as_ref().ok())?;
        busiest(old, disks, span_us)
    });
    for (i, name) in disk.into_iter().enumerate() {
        let cell = done.map_err(|why| *why);
        row.put(name, cell.map(|cells| cells.and_then(|c| c[i])));
    }
    let moved = now.nets.as_ref().map(|nets| {
        let old = old.and_then(|o| o.nets.as_ref().ok())?;
        traffic(old, nets)
    });
    for (i, name) in ["net_rx_bs", "net_tx_bs", "net_err", "net_drop"]
        .into_iter()
        .enumerate()
    {
        let sums = moved.map_err(|why| *why);
        row.put(
            name,
            sums.map(|sums| {
                let n = sums?[i];
                if i < 2 {
                    share(n, 1_000_000, span_us)
                } else {
                    cell(n)
                }
            }),
        );
    }
    row.put(
        "own_cpu_pm",
        of_time(old.map(|o| &o.own_cpu_us), &now.own_cpu_us),
    );
    row.put("own_rss_kib", now.own_rss_kib.map(cell));
    row.put("own_threads", now.own_threads.map(cell));
    row.put("own_wr_bs", per_second(old.map(|o| &o.own_wr), &now.own_wr));
    row
}

// ---- the collector ---------------------------------------------------------------

/// The cells of [`MACHINE`] and [`SELF`], in that order.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub v: Vec<Cell>,
    /// Between this look and the one before, by the monotonic clock; 0 for
    /// the first, which has no rates.
    pub span_ms: u64,
}

/// Looks at this machine and at its own process. For one thread.
pub struct Collector {
    space: Space,
    route: Option<IpAddr>,
    told_threads: Option<u32>,
    source: system::Source,
    last: Option<(Instant, Look)>,
    caps: Vec<(&'static str, Cap)>,
}

impl Collector {
    /// `folder`: the one whose disk has the measuring program's own files. It
    /// need not be there yet.
    pub fn new(folder: impl Into<PathBuf>) -> Collector {
        Collector {
            space: Space {
                folder: folder.into(),
                seen: Arc::default(),
            },
            route: None,
            told_threads: None,
            source: system::Source::default(),
            last: None,
            caps: Vec::new(),
        }
    }

    /// Whose address the interface has that the network's figures are to be
    /// of, from the next look on. `None`: not known.
    pub fn route(&mut self, local: Option<IpAddr>) {
        self.route = local.map(|ip| ip.to_canonical());
    }

    /// Whether the last row's network figures are of the route's interface;
    /// else they are of all but loopback, and say nothing about a side.
    pub fn route_known(&self) -> bool {
        let nets = self.last.as_ref().and_then(|(_, l)| l.nets.as_ref().ok());
        nets.is_some_and(|n| n.route.is_some())
    }

    /// For the thread that may wait for a disk: it is to look every few
    /// minutes. Until then, and when it no longer does, `disk_free_mib` and
    /// `disk_total_mib` are unknown.
    pub fn space(&self) -> Space {
        self.space.clone()
    }

    /// Where the system does not cheaply tell how many threads this process has
    /// (Windows), [`crate::procs::Procs::own_threads`] knows it of its last look.
    pub fn threads(&mut self, own: Option<u32>) {
        self.told_threads = own;
    }

    /// One look: all of it takes well under a millisecond on Linux.
    pub fn take(&mut self) -> Taken {
        let at = Instant::now();
        let mut now = self.source.look(self.route);
        if let (Err(_), Some(n)) = (now.own_threads, self.told_threads) {
            now.own_threads = Ok(u64::from(n));
        }
        let before = self.last.as_ref();
        let before = before.map(|(then, look)| (look, at.saturating_duration_since(*then)));
        let span = before.map_or(Duration::ZERO, |(_, span)| span);
        let row = fill(before, &now, self.space.known(at));
        self.caps = row.caps;
        self.last = Some((at, now));
        Taken {
            v: row.v,
            span_ms: span.as_millis() as u64,
        }
    }

    /// Why columns were empty at the last look.
    pub fn caps(&self) -> Caps {
        let caps = self.caps.iter();
        caps.map(|(name, why)| (name.to_string(), *why)).collect()
    }

    /// The figures of [`crate::wire::FIXED`] that are known.
    pub fn fixed(&self) -> BTreeMap<String, i64> {
        let mut out = BTreeMap::new();
        let mut put = |name: &str, value: Cell| {
            if let Some(value) = value {
                out.insert(name.to_string(), value);
            }
        };
        if let Some((_, look)) = &self.last {
            put("cores", look.cpu.ok().and_then(|c| cell(c.cores)));
            put(
                "mem_total_mib",
                look.mem.ok().and_then(|m| cell(m.total >> 20)),
            );
            put(
                "swap_total_mib",
                look.swap.ok().and_then(|s| cell(s.total >> 20)),
            );
        }
        if let Some(Ok((_, total))) = self.space.known(Instant::now()) {
            put("disk_total_mib", Some(total));
        }
        out
    }
}

type SpaceSeen = Option<(Instant, Got<Free>)>;

/// Looks how much room there is on the disk of a folder, for a [`Collector`]
/// that must not wait for that disk.
#[derive(Clone)]
pub struct Space {
    folder: PathBuf,
    seen: Arc<Mutex<SpaceSeen>>,
}

impl Space {
    /// May hang as long as the disk does (a dead network mount): never call it
    /// on the thread that measures.
    pub fn look(&self) {
        // (Its folder may not have been made yet.)
        let there = self.folder.ancestors().find(|f| f.exists());
        let free = system::space(there.unwrap_or(Path::new("/")));
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        *seen = Some((Instant::now(), free));
    }

    fn known(&self, now: Instant) -> Option<Got<Free>> {
        let seen = *self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.map(|(at, free)| {
            if now.saturating_duration_since(at) > SPACE_OLD {
                Err(Cap::Failed)
            } else {
                free
            }
        })
    }
}

/// Errors and losses one interface has counted so far: Deck has several links,
/// and each may leave by another one than the [`Collector`]'s route does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Faults {
    id: String,
    err: u64,
    drop: u64,
}

impl Faults {
    /// Of the interface with this address of this machine. `None`: it is not
    /// known, or a program of this machine is at the other end.
    pub fn of(local: IpAddr) -> Option<Faults> {
        let local = local.to_canonical();
        if local.is_loopback() {
            return None;
        }
        let nets = system::nets(Some(local)).ok()?;
        let route = nets.route?;
        let net = nets.all.into_iter().find(|n| n.id == route)?;
        Some(Faults {
            id: net.id,
            err: net.err,
            drop: net.drop,
        })
    }

    /// Errors and losses since `before`; `None` when that was another interface
    /// or its counters began again.
    pub fn since(&self, before: &Faults) -> Option<(u64, u64)> {
        let same = self.id == before.id;
        let err = grown(before.err, self.err).filter(|_| same)?;
        Some((err, grown(before.drop, self.drop)?))
    }
}

/// The address of this machine that the route to `host` leaves by, for
/// [`Collector::route`]. Sends nothing: a UDP socket is connected, no more.
/// `None`: there is no route, or the name was not resolved.
///
/// An address is answered at once. **A name is looked up** (`host` is what the
/// connection is made to, not an alias of SSH's), and that may ask the network:
/// it is given up after 2 s, and as long as one lookup hangs the next ones
/// are `None`. So call it when a link comes up, not for every row.
pub fn address_towards(host: &str) -> Option<IpAddr> {
    if let Ok(ip) = host.trim_matches(['[', ']']).parse() {
        return leaves_by(ip);
    }
    static LOOKING: AtomicBool = AtomicBool::new(false);
    if host.is_empty() || LOOKING.swap(true, Ordering::AcqRel) {
        return None;
    }
    let (tell, told) = mpsc::channel();
    let name = host.to_string();
    let started = std::thread::Builder::new()
        .name("deck-resolve".into())
        .spawn(move || {
            let found = (name.as_str(), 22).to_socket_addrs();
            let ips: Vec<IpAddr> = found.into_iter().flatten().map(|a| a.ip()).collect();
            LOOKING.store(false, Ordering::Release);
            let _ = tell.send(ips);
        });
    if started.is_err() {
        LOOKING.store(false, Ordering::Release);
        return None;
    }
    let ips = told.recv_timeout(RESOLVE).ok()?;
    ips.into_iter().find_map(leaves_by)
}

fn leaves_by(ip: IpAddr) -> Option<IpAddr> {
    let any: IpAddr = match ip {
        IpAddr::V4(_) => std::net::Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => std::net::Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect((ip, 22)).ok()?;
    let local = socket.local_addr().ok()?.ip();
    (!local.is_unspecified()).then_some(local)
}

#[cfg(test)]
#[path = "collect/tests.rs"]
mod tests;
