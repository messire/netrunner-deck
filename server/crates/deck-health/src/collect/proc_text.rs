//! The texts of Linux's `/proc`, taken apart. A line that does not look as it
//! should is left out; what cannot be told without it is `Failed`.

use super::{Cpu, Disk, Got, Net, Room};
use crate::wire::Cap;

fn numbers(text: &str) -> impl Iterator<Item = Option<u64>> + '_ {
    text.split_ascii_whitespace().map(|n| n.parse().ok())
}

/// `/proc/stat`. Time stolen by other guests is busy: nobody here had it.
pub(super) fn cpu(text: &str) -> Got<Cpu> {
    let mut cores = 0;
    let mut all = None;
    // (All of `cpu` stands first; long lines of other things follow.)
    for line in text.lines().take_while(|l| l.starts_with("cpu")) {
        match line.strip_prefix("cpu ") {
            None => cores += 1,
            Some(rest) => {
                let n: Option<Vec<u64>> = numbers(rest).take(8).collect();
                all = n.filter(|n| n.len() >= 4);
            }
        }
    }
    // user nice system idle iowait irq softirq steal
    let n = all.ok_or(Cap::Failed)?;
    let total: u64 = n.iter().sum();
    let iowait = n.get(4).copied();
    Ok(Cpu {
        cores,
        busy: total - n[3] - iowait.unwrap_or(0),
        iowait,
        total,
    })
}

/// `/proc/loadavg`: that of the last minute, times 100.
pub(super) fn load_c(text: &str) -> Got<i64> {
    let first = text.split_ascii_whitespace().next();
    let load: Option<f64> = first.and_then(|n| n.parse().ok());
    let load = load.filter(|l| l.is_finite() && *l >= 0.0);
    load.map(|l| (l * 100.0).round() as i64).ok_or(Cap::Failed)
}

/// `/proc/meminfo`: memory and swap.
pub(super) fn memory(text: &str) -> (Got<Room>, Got<Room>) {
    let bytes = |name: &str| {
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'));
        let kib = numbers(line.ok_or(Cap::Unsupported)?).next().flatten();
        kib.map(|n| n.saturating_mul(1024)).ok_or(Cap::Failed)
    };
    let mem = || {
        Ok(Room {
            total: bytes("MemTotal")?,
            part: bytes("MemAvailable")?,
        })
    };
    let swap = || {
        let total = bytes("SwapTotal")?;
        Ok(Room {
            total,
            part: total.saturating_sub(bytes("SwapFree")?),
        })
    };
    (mem(), swap())
}

/// `/proc/vmstat`: pages swapped in and out.
pub(super) fn swapped(text: &str) -> Got<(u64, u64)> {
    let pages = |name: &str| {
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(' '));
        line.ok_or(Cap::Unsupported)?
            .trim()
            .parse()
            .map_err(|_| Cap::Failed)
    };
    Ok((pages("pswpin")?, pages("pswpout")?))
}

/// `/proc/pressure/*`: us in which somebody waited.
pub(super) fn waited(text: &str) -> Got<u64> {
    let some = text.lines().find_map(|l| l.strip_prefix("some "));
    let total = some.and_then(|l| l.split(' ').find_map(|w| w.strip_prefix("total=")));
    total.and_then(|n| n.parse().ok()).ok_or(Cap::Failed)
}

/// Not a disk, or made of others that count too.
const NO_DISKS: &[&str] = &["loop", "ram", "zram", "dm-", "md", "sr", "fd", "bcache"];

/// `disk` and its partition `name`: the kernel puts a `p` between them when
/// the disk's own name ends with a digit.
fn is_part(disk: &str, name: &str) -> bool {
    let Some(rest) = name.strip_prefix(disk) else {
        return false;
    };
    let number = if disk.ends_with(|c: char| c.is_ascii_digit()) {
        rest.strip_prefix('p').unwrap_or("")
    } else {
        rest
    };
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
}

/// `/proc/diskstats`: the whole disks.
pub(super) fn disks(text: &str) -> Vec<Disk> {
    const SECTOR: u64 = 512;
    let mut out: Vec<Disk> = Vec::new();
    let mut last = "";
    for line in text.lines() {
        let mut words = line.split_ascii_whitespace();
        let (Some(major), Some(minor), Some(name)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        // (Partitions stand behind their disk.)
        if NO_DISKS.iter().any(|no| name.starts_with(no)) || is_part(last, name) {
            continue;
        }
        let n: Option<Vec<u64>> = words.take(11).map(|n| n.parse().ok()).collect();
        // reads merged sectors ms | writes merged sectors ms | now, busy ms, waited ms
        let Some(n) = n.filter(|n| n.len() == 11) else {
            continue;
        };
        last = name;
        out.push(Disk {
            id: format!("{major}:{minor} {name}"),
            ops: n[0].saturating_add(n[4]),
            op_us: n[3].saturating_add(n[7]).saturating_mul(1000),
            queue_us: n[10].saturating_mul(1000),
            busy_us: n[9].saturating_mul(1000),
            rd: n[2].saturating_mul(SECTOR),
            wr: n[6].saturating_mul(SECTOR),
        });
    }
    out
}

/// `/proc/net/dev`: all interfaces, loopback too.
pub(super) fn nets(text: &str) -> Vec<Net> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let n: Option<Vec<u64>> = numbers(rest).take(16).collect();
        // bytes packets errs drop … (8 received), the same sent
        let Some(n) = n.filter(|n| n.len() == 16) else {
            continue;
        };
        out.push(Net {
            id: name.trim().to_string(),
            rx: n[0],
            tx: n[8],
            err: n[2].saturating_add(n[10]),
            drop: n[3].saturating_add(n[11]),
        });
    }
    out
}

/// Threads of `/proc/self/stat`. (The program's name may have spaces and
/// brackets in it.)
pub(super) fn threads(text: &str) -> Got<u64> {
    let rest = text.rsplit_once(')').map(|(_, rest)| rest);
    rest.and_then(|r| r.split_ascii_whitespace().nth(17)?.parse().ok())
        .ok_or(Cap::Failed)
}

/// Pages in memory, of `/proc/self/statm`.
pub(super) fn resident(text: &str) -> Got<u64> {
    let pages = text.split_ascii_whitespace().nth(1);
    pages.and_then(|n| n.parse().ok()).ok_or(Cap::Failed)
}

/// Bytes a process had written to disks, of `/proc/<pid>/io`.
pub(super) fn written(text: &str) -> Got<u64> {
    let line = text.lines().find_map(|l| l.strip_prefix("write_bytes:"));
    line.and_then(|n| n.trim().parse().ok()).ok_or(Cap::Failed)
}
