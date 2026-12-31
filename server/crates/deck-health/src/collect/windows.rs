//! Windows: the system's own calls. It tells no load average, no time spent
//! waiting for memory or disk, and pages read from the page file only together
//! with those of any other file: these stay unsupported.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;

use windows_sys::core::{BOOL, PCWSTR};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, FILETIME, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfEntry2, GetIfTable2, GetUnicastIpAddressTable, IF_TYPE_SOFTWARE_LOOPBACK,
    MIB_IF_ROW2, MIB_IF_TABLE2, MIB_UNICASTIPADDRESS_TABLE,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_INET};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
use windows_sys::Win32::System::ProcessStatus::{
    K32EnumPageFilesW, K32GetProcessMemoryInfo, ENUM_PAGE_FILE_INFORMATION, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, GetProcessIoCounters, GetProcessTimes,
    GetSystemTimes, ALL_PROCESSOR_GROUPS, IO_COUNTERS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use super::{cap_of, Cpu, Disk, Free, Got, Look, Net, Nets, Room};
use crate::wire::Cap;

/// Drives are numbered from 0, and a number may be free.
const DRIVES: u32 = 16;

#[derive(Default)]
pub(super) struct Source {}

impl Source {
    pub(super) fn look(&mut self, route: Option<IpAddr>) -> Look {
        let (own_cpu_us, own_rss_kib, own_wr) = own();
        Look {
            cpu: cpu(),
            load_c: Err(Cap::Unsupported),
            mem: memory(),
            swap: page_files(),
            swapped: Err(Cap::Unsupported),
            psi: [Err(Cap::Unsupported); 3],
            disks: disks(),
            nets: nets(route),
            own_cpu_us,
            own_rss_kib,
            // (Whoever looks at the processes knows it.)
            own_threads: Err(Cap::Unsupported),
            own_wr,
        }
    }
}

fn last<T>() -> Got<T> {
    Err(cap_of(&io::Error::last_os_error()))
}

/// 100 ns each.
fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

const NO_TIME: FILETIME = FILETIME {
    dwLowDateTime: 0,
    dwHighDateTime: 0,
};

/// (With more than 64 processors the times are those of this thread's group:
/// the share is of that group.)
fn cpu() -> Got<Cpu> {
    let (mut idle, mut kernel, mut user) = (NO_TIME, NO_TIME, NO_TIME);
    // SAFETY: writes the three times it is given.
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return last();
    }
    // The kernel's time has the idle one in it.
    let total = ticks(kernel).saturating_add(ticks(user));
    // SAFETY: only asks for a number.
    let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    Ok(Cpu {
        cores: u64::from(cores),
        busy: total.saturating_sub(ticks(idle)),
        iowait: None,
        total,
    })
}

fn memory() -> Got<Room> {
    let mut of = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct says how long it is.
    if unsafe { GlobalMemoryStatusEx(&mut of) } == 0 {
        return last();
    }
    Ok(Room {
        total: of.ullTotalPhys,
        part: of.ullAvailPhys,
    })
}

/// Pages of all page files together: all, in use.
unsafe extern "system" fn add_file(
    sum: *mut core::ffi::c_void,
    file: *mut ENUM_PAGE_FILE_INFORMATION,
    _name: PCWSTR,
) -> BOOL {
    // SAFETY: `sum` is the one `page_files` gave, `file` is the system's for
    // the time of this call.
    if let (Some(sum), Some(file)) = unsafe { (sum.cast::<[u64; 2]>().as_mut(), file.as_ref()) } {
        sum[0] = sum[0].saturating_add(file.TotalSize as u64);
        sum[1] = sum[1].saturating_add(file.TotalInUse as u64);
    }
    1
}

fn page_files() -> Got<Room> {
    let mut sum = [0u64; 2];
    // SAFETY: the callback gets `sum`, which outlives the call.
    if unsafe { K32EnumPageFilesW(Some(add_file), (&raw mut sum).cast()) } == 0 {
        return last();
    }
    let mut system = SYSTEM_INFO::default();
    // SAFETY: fills the struct.
    unsafe { GetSystemInfo(&mut system) };
    let page = u64::from(system.dwPageSize);
    Ok(Room {
        total: sum[0].saturating_mul(page),
        part: sum[1].saturating_mul(page),
    })
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Opened without any access: that needs no rights, and is enough to ask.
fn disk(number: u32) -> io::Result<Disk> {
    let path = wide(format!(r"\\.\PhysicalDrive{number}").as_ref());
    // SAFETY: a path that ends with a zero; no security, no template.
    let drive = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if drive == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut did = DISK_PERFORMANCE::default();
    let mut len = 0;
    // SAFETY: `did` is as long as is said; the call is not an overlapped one.
    let ok = unsafe {
        DeviceIoControl(
            drive,
            IOCTL_DISK_PERFORMANCE,
            std::ptr::null(),
            0,
            (&raw mut did).cast(),
            size_of::<DISK_PERFORMANCE>() as u32,
            &mut len,
            std::ptr::null_mut(),
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: ours, closed once.
    unsafe { CloseHandle(drive) };
    if ok == 0 || (len as usize) < size_of::<DISK_PERFORMANCE>() {
        return Err(err);
    }
    let us = |n: i64| u64::try_from(n).unwrap_or(0) / 10;
    let op_us = us(did.ReadTime).saturating_add(us(did.WriteTime));
    Ok(Disk {
        id: number.to_string(),
        ops: u64::from(did.ReadCount) + u64::from(did.WriteCount),
        op_us,
        // (How long each was there, added up, is how many there were at once.)
        queue_us: op_us,
        busy_us: us(did.QueryTime.saturating_sub(did.IdleTime)),
        rd: u64::try_from(did.BytesRead).unwrap_or(0),
        wr: u64::try_from(did.BytesWritten).unwrap_or(0),
    })
}

fn disks() -> Got<Vec<Disk>> {
    let mut all = Vec::new();
    let mut why = Cap::Unsupported;
    for number in 0..DRIVES {
        match disk(number) {
            Ok(disk) => all.push(disk),
            Err(err) => match err.raw_os_error().map(|n| n as u32) {
                // (Its counters are switched off, or it has none.)
                Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED) => {}
                _ if err.kind() == io::ErrorKind::NotFound => {}
                _ => why = cap_of(&err),
            },
        }
    }
    if all.is_empty() {
        Err(why)
    } else {
        Ok(all)
    }
}

fn net(row: &MIB_IF_ROW2) -> Net {
    // SAFETY: both sides of the union are the same 64 bits.
    let luid = unsafe { row.InterfaceLuid.Value };
    Net {
        id: luid.to_string(),
        rx: row.InOctets,
        tx: row.OutOctets,
        err: row.InErrors.saturating_add(row.OutErrors),
        drop: row.InDiscards.saturating_add(row.OutDiscards),
    }
}

pub(super) fn nets(route: Option<IpAddr>) -> Got<Nets> {
    // One interface is asked for alone: the whole table takes long.
    if let Some(luid) = route.and_then(interface_of) {
        let mut row = MIB_IF_ROW2::default();
        row.InterfaceLuid.Value = luid;
        // SAFETY: the row says which interface, the rest is filled.
        if unsafe { GetIfEntry2(&mut row) } == 0 {
            let net = net(&row);
            let route = Some(net.id.clone());
            return Ok(Nets {
                all: vec![net],
                route,
            });
        }
    }
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: on success `table` is ours until it is freed below.
    let err = unsafe { GetIfTable2(&mut table) };
    if err != 0 || table.is_null() {
        return Err(cap_of(&io::Error::from_raw_os_error(err as i32)));
    }
    // SAFETY: the table has as many rows as it says.
    let rows = unsafe {
        let first = (&raw const (*table).Table).cast::<MIB_IF_ROW2>();
        std::slice::from_raw_parts(first, (*table).NumEntries as usize)
    };
    // (The filters in front of an interface count what it counts.)
    const FILTER: u8 = 1 << 1;
    let all = rows
        .iter()
        .filter(|r| r.Type != IF_TYPE_SOFTWARE_LOOPBACK)
        .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & FILTER == 0)
        .map(net)
        .collect();
    // SAFETY: from `GetIfTable2`, freed once; `rows` is not used any more.
    unsafe { FreeMibTable(table.cast()) };
    Ok(Nets { all, route: None })
}

/// The interface that has this address.
fn interface_of(ip: IpAddr) -> Option<u64> {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
    // SAFETY: on success `table` is ours until it is freed below.
    if unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut table) } != 0 || table.is_null() {
        return None;
    }
    // SAFETY: the table has as many rows as it says.
    let rows = unsafe {
        let first = (&raw const (*table).Table).cast();
        std::slice::from_raw_parts::<
            windows_sys::Win32::NetworkManagement::IpHelper::MIB_UNICASTIPADDRESS_ROW,
        >(first, (*table).NumEntries as usize)
    };
    let row = rows.iter().find(|r| address(&r.Address) == Some(ip));
    // SAFETY: both sides of the union are the same 64 bits.
    let luid = row.map(|r| unsafe { r.InterfaceLuid.Value });
    // SAFETY: from the call above, freed once; `rows` is not used any more.
    unsafe { FreeMibTable(table.cast()) };
    luid
}

fn address(of: &SOCKADDR_INET) -> Option<IpAddr> {
    // SAFETY: the family stands first in each side of the union, and says
    // which one it is; the addresses in it are plain bytes.
    unsafe {
        match of.si_family {
            AF_INET => {
                let n = of.Ipv4.sin_addr.S_un.S_addr;
                Some(Ipv4Addr::from(u32::from_be(n)).into())
            }
            AF_INET6 => Some(Ipv6Addr::from(of.Ipv6.sin6_addr.u.Byte).into()),
            _ => None,
        }
    }
}

/// CPU (us), memory (KiB), bytes written of this process. Windows counts what
/// goes into pipes as written, too: it is at most that much on the disk.
fn own() -> (Got<u64>, Got<u64>, Got<u64>) {
    // SAFETY: a pseudo handle, which is not closed.
    let me = unsafe { GetCurrentProcess() };
    let (mut born, mut ended, mut kernel, mut user) = (NO_TIME, NO_TIME, NO_TIME, NO_TIME);
    // SAFETY: writes the four times it is given.
    let ok = unsafe { GetProcessTimes(me, &mut born, &mut ended, &mut kernel, &mut user) };
    let cpu = if ok == 0 {
        last()
    } else {
        Ok(ticks(kernel).saturating_add(ticks(user)) / 10)
    };
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let len = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: the struct is as long as is said.
    let rss = if unsafe { K32GetProcessMemoryInfo(me, &mut memory, len) } == 0 {
        last()
    } else {
        Ok(memory.WorkingSetSize as u64 / 1024)
    };
    let mut io = IO_COUNTERS::default();
    // SAFETY: fills the struct.
    let wr = if unsafe { GetProcessIoCounters(me, &mut io) } == 0 {
        last()
    } else {
        Ok(io.WriteTransferCount)
    };
    (cpu, rss, wr)
}

pub(super) fn space(folder: &Path) -> Got<Free> {
    let folder = wide(folder.as_os_str());
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: a path that ends with a zero, and two numbers to fill.
    let ok = unsafe {
        GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
    };
    if ok == 0 {
        return last();
    }
    let mib = |bytes: u64| i64::try_from(bytes >> 20).unwrap_or(i64::MAX);
    Ok((mib(free), mib(total)))
}
