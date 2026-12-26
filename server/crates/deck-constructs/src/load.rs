//! How busy this node is, and whether a session still works (ADR 0016, "The
//! queue"). What a system does not say blocks nothing, and `node` names it.
//!
//! * Linux: `/proc/loadavg`, `/proc/meminfo`, `/proc/pressure/*`; the
//!   processes of a run by its mark, with their time and what they wrote;
//! * macOS: `getloadavg`, `vm_stat`; the processes below that of the run;
//! * Windows: `GetSystemTimes`, `GlobalMemoryStatusEx`; the same.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Load {
    /// The load average a core; on Windows the share of time it is busy.
    pub cpu: Option<f64>,
    /// The share of the memory that is still to be had.
    pub memory: Option<f64>,
    /// The share of time in which everything waited for the disk or for memory.
    pub io: Option<f64>,
}

/// From where on nothing new starts, and where it may again: apart, so that
/// a node at the edge does not start and stop by turns.
pub(crate) const CPU: (f64, f64) = if cfg!(windows) {
    (0.95, 0.8)
} else {
    (1.5, 1.0)
};
const MEMORY: (f64, f64) = (0.08, 0.15);
const IO: (f64, f64) = (0.4, 0.2);
/// A look is good for so long.
const FRESH_MS: u64 = 5_000;

#[derive(Default)]
struct Seen {
    at_ms: Option<u64>,
    load: Load,
    /// Processor, memory, disk: over since a look before this one.
    over: [bool; 3],
    why: Option<String>,
}

impl Seen {
    fn take(&mut self, load: Load) {
        let over = |had: bool, (stop, go): (f64, f64)| if had { go } else { stop };
        self.over = [
            load.cpu.is_some_and(|v| v > over(self.over[0], CPU)),
            load.memory.is_some_and(|v| v < over(self.over[1], MEMORY)),
            load.io.is_some_and(|v| v > over(self.over[2], IO)),
        ];
        let percent = |v: Option<f64>| (v.unwrap_or(0.0) * 100.0).round();
        let words = [
            format!("its processors are at {} %", percent(load.cpu)),
            format!("{} % of its memory is free", percent(load.memory)),
            format!(
                "{} % of the time goes into waiting for the disk",
                percent(load.io)
            ),
        ];
        let named: Vec<String> = words
            .into_iter()
            .zip(self.over)
            .filter_map(|(w, over)| over.then_some(w))
            .collect();
        self.why = (!named.is_empty()).then(|| {
            format!(
                "the node is overloaded: {}; nothing new starts until it is not",
                named.join(", ")
            )
        });
        self.load = load;
    }
}

/// The last look at the node. A lock of its own; nothing is taken under it.
#[derive(Default)]
pub(crate) struct Gate {
    seen: Mutex<Seen>,
    /// When the queue last looked at its sessions.
    pub ticked: AtomicU64,
}

impl Gate {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Looks again when it is time. Not under the engine's lock: on macOS it
    /// starts a program.
    pub fn look(&self, now: u64, read: impl FnOnce() -> Load) {
        let fresh = |s: &Seen| s.at_ms.is_some_and(|at| now.abs_diff(at) < FRESH_MS);
        if !fresh(&self.seen()) {
            let load = read();
            let mut seen = self.seen();
            seen.take(load);
            seen.at_ms = Some(now);
        }
    }
    /// Why nothing new may start.
    pub fn over(&self) -> Option<String> {
        self.seen().why.clone()
    }
    pub fn json(&self) -> Value {
        let s = self.seen();
        let l = s.load;
        let unread: Vec<&str> = [("cpu", l.cpu), ("memory", l.memory), ("io", l.io)]
            .into_iter()
            .filter_map(|(name, v)| v.is_none().then_some(name))
            .collect();
        json!({ "cpu": l.cpu, "memory": l.memory, "io": l.io, "over": s.why, "unread": unread })
    }
}

pub fn read() -> Load {
    // For the end-to-end tests: a node cannot be loaded on demand.
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("DECK_LOAD") {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        return serde_json::from_str(&text).unwrap_or_default();
    }
    imp::read()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub command: String,
    /// The system's word for what it does just now; empty: it says none.
    pub state: String,
    pub cpu_ms: u64,
    /// Bytes it wrote, wherever.
    pub wrote: u64,
}

/// The processes of a run. Claude Code itself counts only by what its
/// children used: it is never quite still, and what it does it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree(pub Vec<Process>);

impl Tree {
    /// Did it do something in the `ms` since `before`? One percent of a
    /// processor, or some words a minute: what only waits uses less.
    pub fn worked(&self, before: &Tree, ms: u64) -> bool {
        let had: HashMap<u32, &Process> = before.0.iter().map(|p| (p.pid, p)).collect();
        let (mut cpu, mut wrote) = (0, 0);
        for p in &self.0 {
            let (c, w) = had.get(&p.pid).map_or((0, 0), |b| (b.cpu_ms, b.wrote));
            cpu += p.cpu_ms.saturating_sub(c);
            wrote += p.wrote.saturating_sub(w);
        }
        cpu * 100 >= ms.max(1) || wrote * 60_000 >= 100 * ms.max(1)
    }

    /// What it is at: the youngest process that waits for no other.
    pub fn at(&self, root: Option<u32>) -> Option<&Process> {
        let parents: HashSet<u32> = self.0.iter().map(|p| p.parent).collect();
        self.0
            .iter()
            .filter(|p| Some(p.pid) != root && !parents.contains(&p.pid))
            .max_by_key(|p| p.pid)
    }
}

/// The trees of these runs (the first process and the mark of each), in that
/// order. `None`: none was found, or this system does not say.
pub fn trees(runs: &[(Option<u32>, String)]) -> Vec<Option<Tree>> {
    imp::trees(runs)
        .into_iter()
        .map(|all| (!all.is_empty()).then_some(Tree(all)))
        .collect()
}

/// `roots` with everything below them.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn below(root: u32, parents: &BTreeMap<u32, u32>) -> Vec<u32> {
    let mut found = vec![root];
    let mut at = 0;
    while at < found.len() {
        let up = found[at];
        let more: Vec<u32> = parents
            .iter()
            .filter(|(pid, parent)| **parent == up && !found.contains(pid))
            .map(|(pid, _)| *pid)
            .collect();
        found.extend(more);
        at += 1;
    }
    found
}

#[cfg(unix)]
fn cores() -> f64 {
    std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    pub fn load_average(text: &str) -> Option<f64> {
        text.split_whitespace().next()?.parse().ok()
    }
    pub fn memory(text: &str) -> Option<f64> {
        let of = |name: &str| -> Option<f64> {
            let line = text.lines().find_map(|l| l.strip_prefix(name))?;
            line.trim_start_matches(':')
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        };
        let all = of("MemTotal")?;
        (all > 0.0).then_some(of("MemAvailable")? / all)
    }
    /// `full avg10=1.50 ...`: in the last ten seconds.
    pub fn pressure(text: &str) -> Option<f64> {
        let full = text.lines().find_map(|l| l.strip_prefix("full avg10="))?;
        let percent: f64 = full.split_whitespace().next()?.parse().ok()?;
        Some(percent / 100.0)
    }

    pub fn read() -> Load {
        let text = |path: &str| std::fs::read_to_string(path).ok();
        let waits = ["io", "memory"]
            .iter()
            .filter_map(|w| pressure(&text(&format!("/proc/pressure/{w}"))?))
            .reduce(f64::max);
        Load {
            cpu: text("/proc/loadavg")
                .and_then(|t| load_average(&t))
                .map(|l| l / cores()),
            memory: text("/proc/meminfo").and_then(|t| memory(&t)),
            io: waits,
        }
    }

    /// State, parent, own time and that of the children it waited for, in ticks.
    pub fn stat(text: &str) -> Option<(char, u32, u64, u64)> {
        // The name before it may hold anything, also `)`.
        let f: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
        let n = |i: usize| f.get(i)?.parse::<u64>().ok();
        Some((
            f.first()?.chars().next()?,
            n(1)? as u32,
            n(11)? + n(12)?,
            n(13)? + n(14)?,
        ))
    }

    fn process(pid: u32, root: Option<u32>) -> Option<Process> {
        let text = |what: &str| {
            std::fs::read(format!("/proc/{pid}/{what}"))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .ok()
        };
        let (state, parent, own, waited) = stat(&text("stat")?)?;
        // SAFETY: no arguments that could be wrong.
        let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
            .unwrap_or(100)
            .max(1);
        let is_root = root == Some(pid);
        let wrote = text("io").and_then(|t| {
            let line = t.lines().find_map(|l| l.strip_prefix("wchar: "))?;
            line.trim().parse().ok()
        });
        Some(Process {
            pid,
            parent,
            command: text("cmdline")?.replace('\0', " ").trim().to_string(),
            state: match state {
                'R' => "running",
                'S' => "sleeping",
                'D' => "waiting for the disk",
                'T' | 't' => "stopped",
                'Z' => "ended, but not waited for",
                _ => "",
            }
            .into(),
            cpu_ms: (if is_root { waited } else { own + waited }) * 1000 / hz,
            wrote: if is_root { 0 } else { wrote.unwrap_or(0) },
        })
    }

    pub fn trees(runs: &[(Option<u32>, String)]) -> Vec<Vec<Process>> {
        let mut out = vec![Vec::new(); runs.len()];
        let name = format!("{}=", crate::run::MARK_ENV);
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else {
                continue;
            };
            let mark = env
                .split(|b| *b == 0)
                .find_map(|v| v.strip_prefix(name.as_bytes()));
            let Some(n) = mark.and_then(|m| runs.iter().position(|(_, r)| r.as_bytes() == m))
            else {
                continue;
            };
            out[n].extend(process(pid, runs[n].0));
        }
        out
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    fn bytes() -> Option<f64> {
        let (mut all, mut size) = (0u64, std::mem::size_of::<u64>());
        // SAFETY: a NUL-terminated name and a number of the size given.
        let r = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                std::ptr::from_mut(&mut all).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0 && all > 0).then_some(all as f64)
    }

    fn memory() -> Option<f64> {
        let out = std::process::Command::new("/usr/bin/vm_stat")
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        Some(super::vm_stat(&String::from_utf8_lossy(&out.stdout))? / bytes()?)
    }

    pub fn read() -> Load {
        let mut average = [0f64; 1];
        // SAFETY: room for the one number asked for.
        let got = unsafe { libc::getloadavg(average.as_mut_ptr(), 1) };
        Load {
            cpu: (got == 1).then(|| average[0] / cores()),
            memory: memory(),
            io: None,
        }
    }

    fn parent(pid: u32) -> Option<u32> {
        // SAFETY: a plain struct of numbers, filled up to the size given.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: as above; `size` is that of `info`.
        let got = unsafe {
            libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTBSDINFO,
                0,
                std::ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        (got == size).then_some(info.pbi_ppid)
    }

    /// Its time comes in the ticks of the machine's own clock.
    #[allow(deprecated)]
    fn to_ms(ticks: u64) -> u64 {
        let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: fills the struct it is given.
        unsafe { libc::mach_timebase_info(&mut base) };
        let (n, d) = (u128::from(base.numer.max(1)), u128::from(base.denom.max(1)));
        (u128::from(ticks) * n / d / 1_000_000) as u64
    }

    fn process(pid: u32, parent: u32, root: u32) -> Option<Process> {
        // SAFETY: a plain struct of numbers, of the version asked for.
        let mut used: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let r = unsafe {
            libc::proc_pid_rusage(
                pid as i32,
                libc::RUSAGE_INFO_V2,
                std::ptr::from_mut(&mut used).cast(),
            )
        };
        if r != 0 {
            return None;
        }
        let mut name = [0u8; 256];
        // SAFETY: a buffer and its size.
        let n = unsafe { libc::proc_name(pid as i32, name.as_mut_ptr().cast(), name.len() as u32) };
        let waited = used.ri_child_user_time + used.ri_child_system_time;
        let own = used.ri_user_time + used.ri_system_time;
        let is_root = pid == root;
        Some(Process {
            pid,
            parent,
            command: String::from_utf8_lossy(&name[..n.max(0) as usize]).into_owned(),
            state: String::new(),
            cpu_ms: to_ms(if is_root { waited } else { own + waited }),
            wrote: if is_root {
                0
            } else {
                used.ri_diskio_byteswritten
            },
        })
    }

    pub fn trees(runs: &[(Option<u32>, String)]) -> Vec<Vec<Process>> {
        let mut pids = vec![0i32; 16384];
        let size = std::mem::size_of_val(&pids[..]) as i32;
        // SAFETY: a buffer and its size in bytes.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        pids.truncate(n.max(0) as usize);
        let parents: BTreeMap<u32, u32> = pids
            .iter()
            .filter_map(|p| Some((*p as u32, parent(*p as u32)?)))
            .collect();
        super::by_root(runs, &parents, process)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetProcessIoCounters, GetProcessTimes, GetSystemTimes, OpenProcess, IO_COUNTERS,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const ZERO: FILETIME = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    fn number(t: FILETIME) -> u64 {
        u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)
    }

    /// The share since the look before; the first one has none to compare with.
    fn busy() -> Option<f64> {
        static LAST: Mutex<Option<(u64, u64)>> = Mutex::new(None);
        let (mut idle, mut kernel, mut user) = (ZERO, ZERO, ZERO);
        // SAFETY: three structs to fill.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // The kernel's time holds the idle one.
        let now = (number(idle), number(kernel) + number(user));
        let last = LAST
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(now)?;
        let all = now.1.saturating_sub(last.1);
        (all > 0).then(|| 1.0 - now.0.saturating_sub(last.0) as f64 / all as f64)
    }

    fn memory() -> Option<f64> {
        // SAFETY: a plain struct of numbers that names its own size.
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: as above.
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.ullTotalPhys > 0;
        ok.then(|| m.ullAvailPhys as f64 / m.ullTotalPhys as f64)
    }

    pub fn read() -> Load {
        Load {
            cpu: busy(),
            memory: memory(),
            io: None,
        }
    }

    fn all() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        // SAFETY: a snapshot of all processes, closed below.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        // SAFETY: a plain struct that names its own size.
        let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: the snapshot is open and `e` is as it has to be.
        let mut more = unsafe { Process32FirstW(snap, &mut e) } != 0;
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            out.push((e.th32ProcessID, e.th32ParentProcessID, name));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snap, &mut e) } != 0;
        }
        // SAFETY: opened here.
        unsafe { CloseHandle(snap) };
        out
    }

    fn used(pid: u32) -> Option<(u64, u64)> {
        // SAFETY: a handle that is closed below.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return None;
        }
        let (mut made, mut ended, mut kernel, mut user) = (ZERO, ZERO, ZERO, ZERO);
        // SAFETY: a plain struct of numbers.
        let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
        // SAFETY: an open handle and structs to fill.
        let ok = unsafe {
            GetProcessTimes(h, &mut made, &mut ended, &mut kernel, &mut user) != 0
                && GetProcessIoCounters(h, &mut io) != 0
        };
        // SAFETY: opened here.
        unsafe { CloseHandle(h) };
        ok.then(|| {
            (
                (number(kernel) + number(user)) / 10_000,
                io.WriteTransferCount,
            )
        })
    }

    pub fn trees(runs: &[(Option<u32>, String)]) -> Vec<Vec<Process>> {
        let all = all();
        let parents = all.iter().map(|(pid, up, _)| (*pid, *up)).collect();
        let names: HashMap<u32, &String> = all.iter().map(|(pid, _, n)| (*pid, n)).collect();
        super::by_root(runs, &parents, |pid, parent, root| {
            let (cpu_ms, wrote) = if pid == root { (0, 0) } else { used(pid)? };
            Some(Process {
                pid,
                parent,
                command: names.get(&pid).map(|n| n.to_string()).unwrap_or_default(),
                state: String::new(),
                cpu_ms,
                wrote,
            })
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use super::*;
    pub fn read() -> Load {
        Load::default()
    }
    pub fn trees(runs: &[(Option<u32>, String)]) -> Vec<Vec<Process>> {
        vec![Vec::new(); runs.len()]
    }
}

/// Where no mark can be read: what stands below the first process of a run.
#[cfg(any(target_os = "macos", windows))]
fn by_root(
    runs: &[(Option<u32>, String)],
    parents: &BTreeMap<u32, u32>,
    process: impl Fn(u32, u32, u32) -> Option<Process>,
) -> Vec<Vec<Process>> {
    runs.iter()
        .map(|(root, _)| {
            let Some(root) = root.filter(|r| parents.contains_key(r)) else {
                return Vec::new();
            };
            below(root, parents)
                .into_iter()
                .filter_map(|pid| process(pid, parents[&pid], root))
                .collect()
        })
        .collect()
}

/// The bytes that are free or can be made so, out of what `vm_stat` prints.
#[cfg(any(target_os = "macos", test))]
fn vm_stat(text: &str) -> Option<f64> {
    let page: f64 = text
        .split_once("page size of ")?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| -> Option<f64> {
        let line = text.lines().find_map(|l| l.strip_prefix(name))?;
        line.trim_start_matches(':')
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    };
    let free = pages("Pages free")?;
    let more = ["Pages inactive", "Pages speculative", "Pages purgeable"];
    Some((free + more.iter().filter_map(|n| pages(n)).sum::<f64>()) * page)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(cpu: f64, memory: f64, io: f64) -> Load {
        Load {
            cpu: Some(cpu),
            memory: Some(memory),
            io: Some(io),
        }
    }

    #[test]
    fn an_overloaded_node_says_why_and_starts_again_only_well_below() {
        let gate = Gate::default();
        let mut now = 0;
        let mut look = |l: Load| {
            now += FRESH_MS;
            gate.look(now, || l);
            gate.over()
        };
        // The limits are those of the system this runs on.
        let (stop, go) = CPU;
        let edge = (stop + go) / 2.0;
        let percent = if cfg!(windows) { "99 %" } else { "154 %" };
        assert_eq!(look(load(edge, 0.5, 0.0)), None);
        assert!(look(load(stop + 0.04, 0.5, 0.0)).unwrap().contains(percent));
        // Back at the edge is not enough.
        assert!(look(load(edge, 0.5, 0.0)).is_some());
        assert_eq!(look(load(go - 0.1, 0.5, 0.0)), None);
        assert!(look(load(0.1, 0.05, 0.0)).unwrap().contains("memory"));
        assert!(look(load(0.1, 0.12, 0.0)).is_some());
        assert!(look(load(0.1, 0.5, 0.7)).unwrap().contains("disk"));
        // What cannot be read blocks nothing, and is named.
        assert_eq!(look(Load::default()), None);
        assert_eq!(gate.json()["unread"], json!(["cpu", "memory", "io"]));
        // Within the time a look is good for there is no second one.
        gate.look(now + 1, || panic!("looked again"));
    }

    fn process(pid: u32, cpu_ms: u64, wrote: u64) -> Process {
        Process {
            pid,
            parent: pid - 1,
            cpu_ms,
            wrote,
            ..Default::default()
        }
    }

    #[test]
    fn what_only_waits_does_not_work() {
        let tree = |cpu, wrote| Tree(vec![process(7, 0, 0), process(8, cpu, wrote)]);
        let before = tree(500, 4000);
        assert!(!tree(500, 4000).worked(&before, 30_000));
        // A server that sits there and looks at its clock.
        assert!(!tree(600, 4010).worked(&before, 30_000));
        assert!(tree(900, 4000).worked(&before, 30_000));
        assert!(tree(500, 4060).worked(&before, 30_000));
        assert_eq!(before.at(Some(7)).unwrap().pid, 8);
        assert_eq!(Tree(vec![process(7, 0, 0)]).at(Some(7)), None);
        assert_eq!(
            below(7, &BTreeMap::from([(7, 1), (8, 7), (9, 8), (10, 1)])),
            [7, 8, 9]
        );
    }

    #[test]
    fn macos_counts_what_can_be_made_free() {
        let text = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free:                               10.\nPages active:                            500.\n\
Pages inactive:                           20.\nPages speculative:                         5.\n\
Pages purgeable:                           1.\n";
        assert_eq!(vm_stat(text), Some(36.0 * 16384.0));
        assert_eq!(vm_stat("?"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_says_it_in_its_own_files() {
        assert_eq!(imp::load_average("3.50 2.00 1.00 2/300 1234"), Some(3.5));
        let m = "MemTotal:       1000 kB\nMemFree:  10 kB\nMemAvailable:    250 kB\n";
        assert_eq!(imp::memory(m), Some(0.25));
        let p = "some avg10=50.00 avg60=1.00 avg300=0.00 total=1\nfull avg10=12.50 avg60=0.00 avg300=0.00 total=1\n";
        assert_eq!(imp::pressure(p), Some(0.125));
        let s = "42 (a) b (c) S 41 42 42 0 -1 4194304 100 0 0 0 7 3 20 10 20 0 1 0 99";
        assert_eq!(imp::stat(s), Some(('S', 41, 10, 30)));
        let l = imp::read();
        assert!(
            l.cpu.is_some() && l.memory.is_some_and(|m| m <= 1.0),
            "{l:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_run_s_processes_are_found_by_its_mark_and_seen_at_work() {
        use std::process::{Command, Stdio};
        let mark = format!("/t:bot-1:r:{};", crate::runs::random());
        let start = |line: &str| {
            Command::new("sh")
                .args(["-c", line])
                .env(crate::run::MARK_ENV, &mark)
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        };
        let look = || trees(&[(None, mark.clone())]).remove(0);
        assert_eq!(look(), None);
        let mut idle = start("exec sleep 30");
        std::thread::sleep(std::time::Duration::from_millis(200));
        let before = look().unwrap();
        assert_eq!(before.0[0].command, "sleep 30");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!look().unwrap().worked(&before, 300));
        let mut busy = start("while :; do :; done");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(look().unwrap().worked(&before, 500));
        for p in [&mut idle, &mut busy] {
            p.kill().unwrap();
            p.wait().unwrap();
        }
    }
}
