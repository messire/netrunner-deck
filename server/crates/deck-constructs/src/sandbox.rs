//! The walls round a program of a bot (#70). The kernel holds them, not a
//! promise in the manifest: a node without them starts no such program.
//!
//! Linux 5.13+: Landlock for files: the system's programs and libraries
//! are readable, the package too, the bot's own folder writable, nothing
//! else exists for it: no home, no /proc, no other bot. A seccomp filter
//! takes away what Landlock does not see: Unix sockets (the server's own
//! API, D-Bus, agents), the network unless allowed, io_uring, ptrace, new
//! namespaces. Limits on memory, processes and file size on top. The
//! network is on or off: a list of hosts is not enforced, and not claimed.
//!
//! Windows: an AppContainer and a job object (`sandbox_windows.rs`).
//! macOS has no such wall yet, and `support()` says so.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct Walls {
    pub network: bool,
    pub read: Vec<String>,
    pub processes: u32,
    pub memory_mb: u64,
}

/// What this node can hold a program to; `Err` with the reason when a
/// program of a bot cannot run here.
pub fn support() -> Result<&'static str, String> {
    imp::support()
}

/// The ends of a program's pipes on this side.
pub struct Pipes {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn Read + Send>,
    pub errors: Box<dyn Read + Send>,
}

/// Starts `command` (arguments, folder, environment) as `exe` behind the
/// walls: they stand before its first instruction.
pub fn spawn(
    command: &mut Command,
    walls: &Walls,
    exe: &Path,
    package: &Path,
    data: &Path,
) -> Result<(Tree, Pipes), String> {
    let (child, pipes) = imp::spawn(command, walls, exe, package, data)?;
    Ok((Tree(child), pipes))
}

/// The process tree of one program.
pub struct Tree(imp::Child);

impl Tree {
    /// `Some` once the program ended: its code, or `None` in it when it was killed.
    pub fn try_wait(&mut self) -> std::io::Result<Option<Option<i32>>> {
        self.0.try_wait()
    }
    /// Asks it to end; `false` when this system has no way to.
    pub fn ask(&self) -> bool {
        self.0.ask()
    }
    /// Ends all of it.
    pub fn end(&mut self) {
        self.0.end();
    }
}

/// Kills every process whose mark starts with `mark`: one that left its
/// group, or what an earlier life of this node left behind.
pub fn sweep(mark: &str) {
    imp::sweep(mark);
}

/// When `pid` started, where its mark cannot be looked for: a number alone
/// may be another process's after a while. Linux finds what is left by the
/// mark, and on Windows it ended with the server (its job object).
pub fn born(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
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
        (got == size).then_some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

/// Ends the group that `pid` leads if it is still the one that started then.
pub fn end_left(pid: u32, started: u64) {
    if pid > 1 && born(pid) == Some(started) {
        #[cfg(unix)]
        // SAFETY: the group of a run of this server's own, known by its start.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL)
        };
    }
}

/// What this system keeps about the bot in `dir`, which is about to be deleted.
pub fn forget(dir: &Path) {
    imp::forget(dir);
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    const CREATE_RULESET: libc::c_long = 444;
    const ADD_RULE: libc::c_long = 445;
    const RESTRICT_SELF: libc::c_long = 446;

    const EXECUTE: u64 = 1;
    const WRITE_FILE: u64 = 1 << 1;
    const READ_FILE: u64 = 1 << 2;
    const READ_DIR: u64 = 1 << 3;
    /// Everything of the first version; later rights by version.
    const V1: u64 = (1 << 13) - 1;
    const REFER: u64 = 1 << 13;
    const TRUNCATE: u64 = 1 << 14;
    const IOCTL_DEV: u64 = 1 << 15;
    /// Rights that make sense on a file rather than a folder.
    const ON_FILE: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;

    #[repr(C)]
    struct Ruleset {
        fs: u64,
        net: u64,
        scoped: u64,
    }
    #[repr(C, packed)]
    struct PathRule {
        access: u64,
        fd: i32,
    }

    fn version() -> i64 {
        // SAFETY: the documented version query: no attributes, size 0, flag 1.
        let v = unsafe { libc::syscall(CREATE_RULESET, std::ptr::null::<u8>(), 0usize, 1u32) };
        #[cfg(test)]
        let v = v.min(super::tests::AT_MOST.get());
        v
    }

    fn handled(version: i64) -> u64 {
        let mut all = V1;
        if version >= 2 {
            all |= REFER;
        }
        if version >= 3 {
            all |= TRUNCATE;
        }
        if version >= 5 {
            all |= IOCTL_DEV;
        }
        all
    }

    pub fn support() -> Result<&'static str, String> {
        if AUDIT_ARCH == 0 {
            return Err("programs of bots need an x86-64 or ARM64 Linux".into());
        }
        match version() {
            v if v > 0 => Ok("landlock"),
            _ => Err(
                "the kernel does not isolate programs (Landlock is off or older than Linux 5.13)"
                    .into(),
            ),
        }
    }

    fn allow(ruleset: &OwnedFd, path: &Path, access: u64) -> Result<(), String> {
        use std::os::unix::ffi::OsStrExt;
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return Err(format!("{}: not a path", path.display()));
        };
        // SAFETY: a NUL-terminated path; the descriptor is owned right away.
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!(
                "{}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `fd` was just opened and nobody else has it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let access = if path.is_dir() {
            access
        } else {
            access & ON_FILE
        };
        let rule = PathRule {
            access,
            fd: fd.as_raw_fd(),
        };
        // SAFETY: rule type 1 with its documented struct, which lives through the call.
        let r = unsafe {
            libc::syscall(
                ADD_RULE,
                ruleset.as_raw_fd(),
                1u32,
                &rule as *const PathRule,
                0u32,
            )
        };
        if r != 0 {
            return Err(format!(
                "{}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const AUDIT_ARCH: u32 = 0;

    /// The filter: a forbidden call fails with EPERM, a foreign ABI ends the program.
    fn filter(network: bool, version: i64) -> Vec<libc::sock_filter> {
        const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
        const EQ: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
        const GE: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
        const ANY: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
        const RET: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
        const ALLOW: u32 = 0x7fff_0000;
        const KILL: u32 = 0x8000_0000;
        const DENY: u32 = 0x0005_0000 | libc::EPERM as u32;
        const NOSYS: u32 = 0x0005_0000 | libc::ENOSYS as u32;
        let op = |code, k, jt, jf| libc::sock_filter { code, jt, jf, k };
        let ret = |k| op(RET, k, 0, 0);
        let mut p = vec![
            op(LOAD, 4, 0, 0),
            op(EQ, AUDIT_ARCH, 1, 0),
            ret(KILL),
            op(LOAD, 0, 0, 0),
        ];
        if cfg!(target_arch = "x86_64") {
            // The x32 calls: the same kernel functions under other numbers.
            p.extend([op(GE, 0x4000_0000, 0, 1), ret(KILL)]);
        }
        let mut denied = vec![
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_pidfd_getfd,
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_pivot_root,
            libc::SYS_chroot,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_open_by_handle_at,
            libc::SYS_shmget,
            libc::SYS_shmat,
            libc::SYS_msgget,
        ];
        let signals = version >= 6;
        if !signals {
            // Landlock keeps signals inside the walls from version 6 on. Before that no
            // process may be signalled by number at all; its tree ends with the step.
            denied.extend([
                libc::SYS_kill,
                libc::SYS_tkill,
                libc::SYS_pidfd_send_signal,
                libc::SYS_rt_sigqueueinfo,
                libc::SYS_rt_tgsigqueueinfo,
            ]);
        }
        if network {
            // A server on this machine is not the bot's to be.
            denied.push(libc::SYS_listen);
        }
        for n in denied {
            p.extend([op(EQ, n as u32, 0, 1), ret(DENY)]);
        }
        if !signals {
            // Between its own threads runtimes use these three only (nothing, Go, glibc).
            p.extend([
                op(EQ, libc::SYS_tgkill as u32, 0, 7),
                op(LOAD, 32, 0, 0),
                op(EQ, 0, 4, 0),
                op(EQ, libc::SIGURG as u32, 3, 0),
                op(EQ, 32, 2, 0),
                op(EQ, 33, 1, 0),
                ret(DENY),
                op(LOAD, 0, 0, 0),
            ]);
        }
        // clone3 hides its flags in memory: programs fall back to clone; io_uring goes round
        // this filter: they fall back to ordinary calls.
        for n in [libc::SYS_clone3, libc::SYS_io_uring_setup] {
            p.extend([op(EQ, n as u32, 0, 1), ret(NOSYS)]);
        }
        if version < 3 {
            // Landlock does not see a file emptied yet: opening one for reading with O_TRUNC,
            // or by its name. Every other way needs a file opened for writing.
            const AND: u16 = (libc::BPF_ALU | libc::BPF_AND | libc::BPF_K) as u16;
            let (mode, empties) = (
                (libc::O_ACCMODE | libc::O_TRUNC) as u32,
                libc::O_TRUNC as u32,
            );
            let opens = [
                (libc::SYS_openat, 32),
                #[cfg(target_arch = "x86_64")]
                (libc::SYS_open, 24),
            ];
            for (n, flags) in opens {
                p.extend([
                    op(EQ, n as u32, 0, 5),
                    op(LOAD, flags, 0, 0),
                    op(AND, mode, 0, 0),
                    op(EQ, empties, 0, 1),
                    ret(DENY),
                    op(LOAD, 0, 0, 0),
                ]);
            }
            p.extend([op(EQ, libc::SYS_truncate as u32, 0, 1), ret(DENY)]);
            p.extend([op(EQ, libc::SYS_openat2 as u32, 0, 1), ret(NOSYS)]);
        }
        // clone: no new namespaces.
        p.extend([
            op(EQ, libc::SYS_clone as u32, 0, 4),
            op(LOAD, 16, 0, 0),
            op(ANY, 0x7E02_0000, 0, 1),
            ret(DENY),
            op(LOAD, 0, 0, 0),
        ]);
        // socket: the families it may have.
        let families: &[i32] = if network {
            &[libc::AF_INET, libc::AF_INET6, libc::AF_NETLINK]
        } else {
            &[]
        };
        let n = families.len() as u8;
        p.push(op(EQ, libc::SYS_socket as u32, 0, n + 2));
        p.push(op(LOAD, 16, 0, 0));
        for (i, f) in families.iter().enumerate() {
            p.push(op(EQ, *f as u32, n - i as u8, 0));
        }
        p.push(ret(DENY));
        p.push(ret(ALLOW));
        p
    }

    fn raise(
        command: &mut Command,
        walls: &Walls,
        exe: &Path,
        package: &Path,
        data: &Path,
    ) -> Result<(), String> {
        support()?;
        let version = version();
        let all = handled(version);
        let attr = Ruleset {
            fs: all,
            net: 0,
            scoped: if version >= 6 { 3 } else { 0 },
        };
        let size = if version >= 6 {
            24usize
        } else if version >= 4 {
            16
        } else {
            8
        };
        // SAFETY: the documented struct, cut to the size this version knows.
        let fd = unsafe { libc::syscall(CREATE_RULESET, &attr as *const Ruleset, size, 0u32) };
        if fd < 0 {
            return Err(format!("isolation: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: a fresh descriptor.
        let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        let read = READ_FILE | READ_DIR;
        for dir in [
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/opt",
            "/nix/store",
            "/snap",
        ] {
            let p = Path::new(dir);
            if p.exists() {
                allow(&ruleset, p, read | EXECUTE)?;
            }
        }
        // Names, certificates, the loader's cache: the public part of /etc.
        for file in [
            "/etc/ld.so.cache",
            "/etc/ld.so.conf",
            "/etc/ld.so.conf.d",
            "/etc/resolv.conf",
            "/run/systemd/resolve",
            "/etc/hosts",
            "/etc/nsswitch.conf",
            "/etc/host.conf",
            "/etc/gai.conf",
            "/etc/services",
            "/etc/protocols",
            "/etc/localtime",
            "/etc/timezone",
            "/etc/ssl/certs",
            "/etc/ssl/openssl.cnf",
            "/etc/pki/tls/certs",
            "/etc/pki/ca-trust/extracted",
            "/etc/ca-certificates",
            "/etc/alternatives",
            "/etc/python3",
            "/etc/mime.types",
            "/etc/passwd",
            "/etc/group",
            "/dev/urandom",
            "/dev/random",
            "/dev/zero",
        ] {
            let p = Path::new(file);
            if p.exists() {
                allow(&ruleset, p, read)?;
            }
        }
        allow(&ruleset, Path::new("/dev/null"), READ_FILE | WRITE_FILE)?;
        // An interpreter outside the system folders (a version manager in the home):
        // that program's own installation, not the folder it is in.
        let real = exe
            .canonicalize()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        if !["/usr", "/bin", "/lib", "/opt", "/nix", "/snap"]
            .iter()
            .any(|d| real.starts_with(d))
            && !real.starts_with(package)
        {
            let named = walls.read.iter().any(|p| real.starts_with(p));
            if !named {
                crate::run::on_path(exe)?;
            }
            // `~/.local` holds much more than programs.
            let bin = real
                .parent()
                .filter(|p| !named && p.ends_with("bin") && !p.ends_with(".local/bin"))
                .and_then(Path::parent);
            match bin {
                Some(root) if root.components().count() > 3 => {
                    allow(&ruleset, root, read | EXECUTE)?
                }
                _ => allow(&ruleset, &real, READ_FILE | EXECUTE)?,
            }
        }
        allow(&ruleset, package, read | EXECUTE)?;
        allow(&ruleset, data, all & !(1 << 6) & !(1 << 11) & !IOCTL_DEV)?;
        for p in &walls.read {
            allow(&ruleset, Path::new(p), read)?;
        }
        let program = filter(walls.network, version);
        let (processes, memory) = (u64::from(walls.processes), walls.memory_mb * 1024 * 1024);
        let threads = user_tasks() + processes;
        // SAFETY: only async-signal-safe calls on values made before the fork.
        unsafe {
            command.pre_exec(move || {
                let fail = || Err(std::io::Error::last_os_error());
                if libc::setsid() < 0 {
                    return fail();
                }
                // The node dies, the bot dies.
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                for (what, value) in [
                    (libc::RLIMIT_DATA, memory),
                    (libc::RLIMIT_NPROC, threads),
                    (libc::RLIMIT_CORE, 0),
                    (libc::RLIMIT_FSIZE, 512 * 1024 * 1024),
                    (libc::RLIMIT_NOFILE, 512),
                ] {
                    let limit = libc::rlimit {
                        rlim_cur: value,
                        rlim_max: value,
                    };
                    if libc::setrlimit(what, &limit) != 0 {
                        return fail();
                    }
                }
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                    return fail();
                }
                if libc::syscall(RESTRICT_SELF, ruleset.as_raw_fd(), 0u32) != 0 {
                    return fail();
                }
                let f = libc::sock_fprog {
                    len: program.len() as u16,
                    filter: program.as_ptr().cast_mut(),
                };
                if libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &f as *const libc::sock_fprog,
                ) != 0
                {
                    return fail();
                }
                Ok(())
            });
        }
        Ok(())
    }

    pub fn spawn(
        command: &mut Command,
        walls: &Walls,
        exe: &Path,
        package: &Path,
        data: &Path,
    ) -> Result<(Child, Pipes), String> {
        use std::process::Stdio;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        raise(command, walls, exe, package, data)?;
        let mut child = command
            .spawn()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        let none = "no pipe to the program";
        let pipes = Pipes {
            input: Box::new(child.stdin.take().ok_or(none)?),
            output: Box::new(child.stdout.take().ok_or(none)?),
            errors: Box::new(child.stderr.take().ok_or(none)?),
        };
        Ok((Child(child), pipes))
    }

    pub struct Child(std::process::Child);

    impl Child {
        fn signal(&self, signal: i32) {
            // SAFETY: a signal to the group this child leads.
            unsafe { libc::kill(-(self.0.id() as i32), signal) };
        }
        pub fn try_wait(&mut self) -> std::io::Result<Option<Option<i32>>> {
            Ok(self.0.try_wait()?.map(|s| s.code()))
        }
        pub fn ask(&self) -> bool {
            self.signal(libc::SIGTERM);
            true
        }
        pub fn end(&mut self) {
            self.signal(libc::SIGKILL);
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn pids() -> impl Iterator<Item = i32> {
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
    }

    /// Tasks of this user now: the process limit counts them all.
    fn user_tasks() -> u64 {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: no arguments, no failure.
        let me = unsafe { libc::getuid() };
        pids()
            .filter(|p| std::fs::metadata(format!("/proc/{p}")).is_ok_and(|m| m.uid() == me))
            .map(|p| std::fs::read_dir(format!("/proc/{p}/task")).map_or(1, |d| d.count() as u64))
            .sum()
    }

    pub fn forget(_: &Path) {}

    pub fn sweep(mark: &str) {
        let wanted = format!("{}={mark}", crate::run::MARK_ENV);
        let is = |pid: i32| {
            std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| {
                env.split(|b| *b == 0)
                    .any(|v| v.starts_with(wanted.as_bytes()))
            })
        };
        // At least twice: one may start another meanwhile. Then until they are
        // gone: a killed process lives on until it gets its turn to die.
        let until = Instant::now() + Duration::from_secs(2);
        for look in 1.. {
            let mut left = false;
            for pid in pids().filter(|p| *p != std::process::id() as i32 && is(*p)) {
                left = true;
                // SAFETY: a process that carries the bot's own mark.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            if look > 1 && (!left || Instant::now() >= until) {
                break;
            }
            if left {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

#[cfg(windows)]
#[path = "sandbox_windows.rs"]
mod imp;

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;

    pub enum Child {}

    pub fn support() -> Result<&'static str, String> {
        Err(
            "this system does not isolate a bot's programs yet: Linux and Windows nodes run them"
                .into(),
        )
    }
    pub fn spawn(
        _: &mut Command,
        _: &Walls,
        _: &Path,
        _: &Path,
        _: &Path,
    ) -> Result<(Child, Pipes), String> {
        Err(support().unwrap_err())
    }
    impl Child {
        pub fn try_wait(&mut self) -> std::io::Result<Option<Option<i32>>> {
            match *self {}
        }
        pub fn ask(&self) -> bool {
            match *self {}
        }
        pub fn end(&mut self) {
            match *self {}
        }
    }
    pub fn sweep(_: &str) {}
    pub fn forget(_: &Path) {}
}

#[cfg(all(test, target_os = "linux"))]
#[path = "sandbox_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "sandbox_windows_tests.rs"]
mod tests;
