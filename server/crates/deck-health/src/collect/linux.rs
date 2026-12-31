//! Linux: `/proc`, and three calls for what stands in no file.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use super::{cap_of, proc_text, Free, Got, Look, Nets};
use crate::wire::Cap;

const LOOPBACK: &str = "lo";

pub(super) struct Source {
    proc: PathBuf,
    /// Kept for the next text.
    buf: Vec<u8>,
    page: u64,
}

impl Default for Source {
    fn default() -> Source {
        Source::at("/proc")
    }
}

impl Source {
    pub(super) fn at(proc: impl Into<PathBuf>) -> Source {
        Source {
            proc: proc.into(),
            buf: Vec::new(),
            page: page(),
        }
    }

    /// What `parse` makes of a file.
    fn of<T>(&mut self, name: &str, parse: impl FnOnce(&str) -> T) -> Got<T> {
        self.buf.clear();
        let mut file = File::open(self.proc.join(name)).map_err(|err| why(&err))?;
        file.read_to_end(&mut self.buf).map_err(|err| why(&err))?;
        Ok(parse(&String::from_utf8_lossy(&self.buf)))
    }

    fn nets(&mut self, route: Option<IpAddr>) -> Got<Nets> {
        self.of("net/dev", proc_text::nets).map(|mut all| {
            let route = route
                .and_then(interface_of)
                .filter(|name| all.iter().any(|n| n.id == *name));
            all.retain(|n| n.id != LOOPBACK || route.as_deref() == Some(LOOPBACK));
            Nets { all, route }
        })
    }

    pub(super) fn look(&mut self, route: Option<IpAddr>) -> Look {
        let page = self.page;
        let memory = self.of("meminfo", proc_text::memory);
        let swapped = self.of("vmstat", proc_text::swapped).and_then(|got| got);
        let mut psi = |name| self.of(name, proc_text::waited).and_then(|got| got);
        let psi = [
            psi("pressure/memory"),
            psi("pressure/io"),
            psi("pressure/cpu"),
        ];
        let nets = self.nets(route);
        Look {
            cpu: self.of("stat", proc_text::cpu).and_then(|got| got),
            load_c: self.of("loadavg", proc_text::load_c).and_then(|got| got),
            mem: memory.and_then(|(mem, _)| mem),
            swap: memory.and_then(|(_, swap)| swap),
            swapped: swapped.map(|(i, o)| (i.saturating_mul(page), o.saturating_mul(page))),
            psi,
            disks: self.of("diskstats", proc_text::disks),
            nets,
            own_cpu_us: clock_us(libc::CLOCK_PROCESS_CPUTIME_ID),
            own_rss_kib: self
                .of("self/statm", proc_text::resident)
                .and_then(|pages| Ok(pages?.saturating_mul(page) / 1024)),
            own_threads: self.of("self/stat", proc_text::threads).and_then(|got| got),
            own_wr: self.of("self/io", proc_text::written).and_then(|got| got),
        }
    }
}

pub(super) fn nets(route: Option<IpAddr>) -> Got<Nets> {
    Source::default().nets(route)
}

/// (Pressure that is switched off is there and says so when it is read.)
fn why(err: &io::Error) -> Cap {
    match err.raw_os_error() {
        Some(libc::EOPNOTSUPP) => Cap::Unsupported,
        _ => cap_of(err),
    }
}

pub(crate) fn page() -> u64 {
    // SAFETY: only asks for a number.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u64::try_from(page).unwrap_or(4096).max(1)
}

pub(crate) fn clock_us(clock: libc::clockid_t) -> Got<u64> {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes the one `timespec` it is given.
    if unsafe { libc::clock_gettime(clock, &mut at) } != 0 {
        return Err(why(&io::Error::last_os_error()));
    }
    Ok(at.tv_sec as u64 * 1_000_000 + at.tv_nsec as u64 / 1000)
}

/// The name of the interface that has this address.
fn interface_of(ip: IpAddr) -> Option<String> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: on success `first` is a list that is ours until it is freed below.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return None;
    }
    let mut found = None;
    let mut next = first;
    while !next.is_null() {
        // SAFETY: an entry of the list, which is not freed yet.
        let entry = unsafe { &*next };
        // SAFETY: `ifa_addr` is null or an address of the family it names.
        if unsafe { address(entry.ifa_addr) } == Some(ip) && !entry.ifa_name.is_null() {
            // SAFETY: names in the list end with a zero.
            let name = unsafe { CStr::from_ptr(entry.ifa_name) };
            // (An alias counts as its interface.)
            let name = name.to_string_lossy();
            found = name.split(':').next().map(str::to_string);
            break;
        }
        next = entry.ifa_next;
    }
    // SAFETY: from `getifaddrs`, freed once.
    unsafe { libc::freeifaddrs(first) };
    found
}

/// # Safety
/// `addr` is null or points to an address as long as its family's is.
unsafe fn address(addr: *const libc::sockaddr) -> Option<IpAddr> {
    if addr.is_null() {
        return None;
    }
    match i32::from((*addr).sa_family) {
        libc::AF_INET => {
            let v4 = std::ptr::read_unaligned(addr.cast::<libc::sockaddr_in>());
            let ip = Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr));
            Some(ip.into())
        }
        libc::AF_INET6 => {
            let v6 = std::ptr::read_unaligned(addr.cast::<libc::sockaddr_in6>());
            Some(Ipv6Addr::from(v6.sin6_addr.s6_addr).into())
        }
        _ => None,
    }
}

pub(super) fn space(folder: &Path) -> Got<Free> {
    let folder = CString::new(folder.as_os_str().as_bytes()).map_err(|_| Cap::Failed)?;
    // SAFETY: zeros are a valid `statvfs`; the call fills it.
    let mut of: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a text that ends with a zero, and the struct above.
    if unsafe { libc::statvfs(folder.as_ptr(), &mut of) } != 0 {
        return Err(why(&io::Error::last_os_error()));
    }
    let mib = |blocks: u64| {
        let bytes = u128::from(blocks) * u128::from(of.f_frsize);
        i64::try_from(bytes >> 20).unwrap_or(i64::MAX)
    };
    // (`bavail`: what is kept for root is not free for us.)
    Ok((mib(of.f_bavail), mib(of.f_blocks)))
}
