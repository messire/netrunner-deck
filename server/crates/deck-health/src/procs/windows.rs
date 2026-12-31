//! Windows: one call tells of all processes. Its I/O counts all that a process
//! read and wrote, pipes too, not only what went to a disk.

use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;

use super::{find, nt_buffer, Look, Names, Seen, PER_MS};

/// Of 1601 until 1970.
const UNIX_ZERO_MS: i64 = 11_644_473_600_000;
/// More than this is no list of processes any more.
const LONGEST: usize = 64 << 20;

#[derive(Default)]
pub(super) struct Source {
    /// Kept for the next look. (Numbers of 8 bytes, as the records want it.)
    buf: Vec<u64>,
    name: String,
}

impl Source {
    /// How many bytes of the buffer were filled.
    fn ask(&mut self) -> Option<usize> {
        if cfg!(not(target_pointer_width = "64")) {
            return None;
        }
        if self.buf.is_empty() {
            self.buf.resize((512 << 10) / 8, 0);
        }
        loop {
            let len = self.buf.len() * 8;
            let mut needs = 0;
            // SAFETY: the buffer is as long as is said.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buf.as_mut_ptr().cast(),
                    len as u32,
                    &mut needs,
                )
            };
            if status >= 0 {
                return Some((needs as usize).min(len));
            }
            // (There may be more of them by the next try.)
            let more = (needs as usize).max(len) + (128 << 10);
            if status != STATUS_INFO_LENGTH_MISMATCH || more > LONGEST {
                return None;
            }
            self.buf.clear();
            self.buf.resize(more.div_ceil(8), 0);
        }
    }

    pub(super) fn look(&mut self, before: &[Seen], names: &mut Names) -> Option<Look> {
        let len = self.ask()?;
        let utc = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let base = self.buf.as_ptr();
        // SAFETY: the same memory as bytes, `len` is within it, and nothing
        // changes it while `bytes` is there.
        let bytes = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), len) };
        let records = nt_buffer::records(bytes, base as u64);
        if records.is_empty() {
            return None;
        }
        let mut list: Vec<Seen> = Vec::with_capacity(records.len());
        for r in records {
            let old = find(before, r.pid).map(|i| &before[i]);
            let name = match old.filter(|o| o.start == r.start) {
                Some(old) => old.name.clone(),
                None => {
                    nt_buffer::name(bytes, r.name, &mut self.name);
                    names.get(&self.name)
                }
            };
            list.push(Seen {
                pid: r.pid,
                parent: r.parent,
                start: r.start,
                cpu_us: r.cpu / 10,
                rss_kib: r.rss / 1024,
                threads: r.threads,
                io: Some((r.rd, r.wr)),
                tag: [0; 16],
                name,
            });
        }
        list.sort_unstable_by_key(|p| p.pid);
        let now = (utc.as_millis() as i64 + UNIX_ZERO_MS) as u64 * PER_MS;
        Some(Look {
            list,
            hidden: 0,
            now,
            zero_ms: -UNIX_ZERO_MS,
        })
    }
}
