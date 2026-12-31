//! Linux: `/proc/<pid>/stat` of each process, `io` where it may be read, and
//! the link to its program's file once.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read as _};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{find, pid_text, plain, Look, Names, Seen, PER_MS};

/// (Both files are shorter by far.)
const LONGEST: usize = 2048;

pub(super) struct Source {
    path: String,
    buf: [u8; LONGEST],
    page_kib: u64,
    /// Ticks of `/proc` in a second.
    ticks: u64,
}

impl Default for Source {
    fn default() -> Source {
        // SAFETY: only asks for numbers.
        let ask = |what| u64::try_from(unsafe { libc::sysconf(what) }).unwrap_or(0);
        Source {
            path: String::new(),
            buf: [0; LONGEST],
            page_kib: (ask(libc::_SC_PAGESIZE) / 1024).max(1),
            ticks: ask(libc::_SC_CLK_TCK).max(1),
        }
    }
}

/// 100 ns since the boot.
fn since_boot() -> Option<u64> {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes the one `timespec` it is given.
    let ok = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut at) } == 0;
    ok.then(|| at.tv_sec as u64 * 1000 * PER_MS + at.tv_nsec as u64 / 100)
}

impl Source {
    fn read(&mut self, pid: u32, file: &str) -> io::Result<&[u8]> {
        self.path.clear();
        let _ = write!(self.path, "/proc/{pid}/{file}");
        let n = File::open(&self.path)?.read(&mut self.buf)?;
        Ok(&self.buf[..n])
    }

    /// The name of the program's file; of one that may not be asked (another
    /// user's, the kernel's own) the kernel's word for it.
    fn name(&mut self, pid: u32, tag: &[u8; 16], names: &mut Names) -> std::sync::Arc<str> {
        self.path.clear();
        let _ = write!(self.path, "/proc/{pid}/exe");
        let file = std::fs::read_link(&self.path).ok();
        let file = file.as_ref().and_then(|f| f.file_name()?.to_str());
        // (Said of a program that was replaced while it runs.)
        let file = file.map(|f| f.strip_suffix(" (deleted)").unwrap_or(f));
        names.get(file.unwrap_or_else(|| plain(pid_text::word(tag))))
    }

    pub(super) fn look(&mut self, before: &[Seen], names: &mut Names) -> Option<Look> {
        let now = since_boot()?;
        let utc = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let mut list: Vec<Seen> = Vec::with_capacity(before.len() + 16);
        let mut hidden = 0;
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let stat = match self.read(pid, "stat") {
                Ok(text) => pid_text::stat(text),
                // (It ended meanwhile.)
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) if err.raw_os_error() == Some(libc::ESRCH) => continue,
                Err(_) => None,
            };
            let Some(stat) = stat else {
                hidden += 1;
                continue;
            };
            let per_tick = 1000 * PER_MS / self.ticks;
            let start = stat.start.saturating_mul(per_tick);
            let old = find(before, pid).map(|i| &before[i]);
            let old = old.filter(|o| o.start == start);
            // What was refused once is not asked for each time.
            let io = match old {
                Some(Seen { io: None, .. }) => None,
                _ => self.read(pid, "io").ok().and_then(pid_text::io),
            };
            let name = match old {
                Some(old) if old.tag == stat.tag => old.name.clone(),
                _ => self.name(pid, &stat.tag, names),
            };
            list.push(Seen {
                pid,
                parent: stat.parent,
                start,
                cpu_us: stat.cpu.saturating_mul(1_000_000 / self.ticks),
                rss_kib: stat.pages.saturating_mul(self.page_kib),
                threads: stat.threads,
                io,
                tag: stat.tag,
                name,
            });
        }
        list.sort_unstable_by_key(|p| p.pid);
        Some(Look {
            list,
            hidden,
            now,
            zero_ms: utc.as_millis() as i64 - (now / PER_MS) as i64,
        })
    }
}
