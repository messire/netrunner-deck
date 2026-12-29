//! The processes of an attempt: its program and all that it started, also what
//! goes on in the background. The next attempt starts only when they are gone,
//! and "cannot tell" is not gone.
//!
//! * Linux: by the attempt's mark in their environment ([`crate::task::mark`]),
//!   and by the process group;
//! * Windows: a job object of the attempt's own, held by whoever started the
//!   program: it ends with that process, and others ask it by its name;
//! * macOS: the process group. What leaves it is not seen.
//!
//! A program that was not started by [`Tree::spawn`] (a chat that became an
//! attempt while it ran) has no such sign: of it nothing can be told.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::task::{self, Attempt, Fence};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// Nothing of it runs any more.
    Gone,
    /// So many of its processes do.
    Runs(u32),
    /// The task is held until somebody has looked.
    CannotTell(String),
}

/// What is kept of the programs of an attempt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The start of the machine they ran in: in another one no number means a thing.
    boot: Option<String>,
    /// One is being started, and is not among them yet.
    starting: bool,
    programs: Vec<Program>,
    /// There is no record.
    #[serde(skip)]
    never: bool,
}

/// A program is started anew within its attempt, and what the one before left
/// in the background may still be there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Program {
    pid: u32,
    /// A number alone may be another process's after a while.
    born: Option<u64>,
}

pub struct Tree {
    /// The attempt's mark up to its token.
    mark: String,
    kept: PathBuf,
    /// `Attempt::unmarked`: it runs without a sign until it is started here.
    unmarked: bool,
    #[cfg(windows)]
    job: std::sync::Mutex<Option<imp::Job>>,
}

impl Tree {
    /// `data`: the server's data folder, as for [`task::mark`].
    pub fn of(data: &Path, task: &str, attempt: &Attempt) -> Tree {
        let mark = task::mark(data, task, attempt.n, &Fence::default());
        let mark = mark.strip_suffix(';').unwrap_or(&mark).to_string();
        let name = deck_constructs::digest(mark.as_bytes());
        Tree {
            kept: data.join(task::MARKS).join(format!("{}.json", &name[..32])),
            mark,
            unmarked: attempt.unmarked,
            #[cfg(windows)]
            job: std::sync::Mutex::default(),
        }
    }

    /// Starts the attempt's program under its mark; a restart of it within the
    /// attempt, too. On Windows the program lives as long as this `Tree`, and
    /// has no window.
    pub fn spawn(&self, command: &mut Command, token: &Fence) -> io::Result<Child> {
        let had = self.read().unwrap_or_default();
        let mut kept = Kept {
            boot: imp::boot(),
            starting: true,
            programs: Vec::new(),
            never: false,
        };
        if had.boot == kept.boot {
            let there = |p: &Program| imp::there(p);
            kept.programs = had.programs.iter().filter(|p| there(p)).cloned().collect();
        }
        // Before it runs: a crash in between must not look like "gone".
        self.keep(&kept)?;
        command.env(
            deck_constructs::run::MARK_ENV,
            format!("{}{};", self.mark, token.0),
        );
        let mut child = match self.start(command) {
            Ok(child) => child,
            Err(e) => {
                // Nothing began: it is as it was.
                if had.never || had == Kept::default() {
                    self.forget();
                } else {
                    self.keep(&had)?;
                }
                return Err(e);
            }
        };
        kept.starting = false;
        kept.programs.push(Program {
            pid: child.id(),
            born: imp::born(child.id()),
        });
        if let Err(e) = self.keep(&kept) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }

    /// What runs of it now. The caller has waited for its own child: one that
    /// ended and was not waited for may still count.
    pub fn look(&self) -> Left {
        match self.read() {
            Ok(kept) => self.see(&kept),
            Err(why) => Left::CannotTell(why),
        }
    }

    /// The time its processes computed so far. `None`: not known here.
    pub fn busy_ms(&self) -> Option<u64> {
        self.busy(&self.read().ok()?)
    }

    /// Ends all of it, and says what is left after at most `within`.
    pub fn end(&self, within: Duration) -> Left {
        let kept = match self.read() {
            Ok(kept) => kept,
            Err(why) => return Left::CannotTell(why),
        };
        let until = Instant::now() + within;
        loop {
            // Again each time: one may have started another meanwhile.
            self.kill(&kept);
            let left = self.see(&kept);
            if !matches!(left, Left::Runs(_)) || Instant::now() >= until {
                return left;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The attempt is over and gone: nothing is kept of it any more.
    pub fn forget(&self) {
        let _ = std::fs::remove_file(&self.kept);
    }

    fn keep(&self, kept: &Kept) -> io::Result<()> {
        if let Some(dir) = self.kept.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = self.kept.with_extension("new");
        std::fs::write(&new, serde_json::to_vec(kept)?)?;
        std::fs::rename(&new, &self.kept)
    }

    fn read(&self) -> Result<Kept, String> {
        let text = match std::fs::read(&self.kept) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.unmarked => {
                return Err("its program ran before the task began, and has no mark".into());
            }
            // It never started; its sign is looked for all the same.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Kept {
                    never: true,
                    ..Default::default()
                });
            }
            text => text.map_err(|e| format!("{}: {e}", self.kept.display()))?,
        };
        serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", self.kept.display()))
    }
}

#[cfg(unix)]
impl Tree {
    fn start(&self, command: &mut Command) -> io::Result<Child> {
        std::os::unix::process::CommandExt::process_group(command, 0);
        command.spawn()
    }
    fn see(&self, kept: &Kept) -> Left {
        imp::see(&self.mark, kept)
    }
    fn busy(&self, kept: &Kept) -> Option<u64> {
        imp::busy_ms(&self.mark, kept)
    }
    fn kill(&self, kept: &Kept) {
        imp::kill(&self.mark, kept);
    }
}

/// The groups the programs led, as far as the numbers are still theirs. A
/// number is not given anew while a group has it: without a leader the group is
/// the old one, in the same run of the machine.
#[cfg(unix)]
fn groups(kept: &Kept) -> Vec<i32> {
    if kept.boot.is_none() || kept.boot != imp::boot() {
        return Vec::new();
    }
    let own = |p: &&Program| p.pid > 1 && imp::born(p.pid).is_none_or(|b| Some(b) == p.born);
    let own = kept.programs.iter().filter(own);
    own.map(|p| p.pid as i32).collect()
}

/// Does anything run in the group this program led?
#[cfg(unix)]
fn there(p: &Program) -> bool {
    // SAFETY: signal 0 only asks.
    let there = unsafe { libc::kill(-(p.pid as i32), 0) } == 0;
    there || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(target_os = "linux")]
mod imp {
    pub(super) use super::there;
    use super::{groups, Kept, Left};

    pub fn boot() -> Option<String> {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(id.trim().into())
    }

    /// The state, the group and the start of a process.
    fn stat(pid: u32) -> Option<(char, i32, u64)> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name before it may hold anything, also brackets.
        let rest: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
        let state = rest.first()?.chars().next()?;
        Some((
            state,
            rest.get(2)?.parse().ok()?,
            rest.get(19)?.parse().ok()?,
        ))
    }

    pub fn born(pid: u32) -> Option<u64> {
        stat(pid).map(|(_, _, born)| born)
    }

    fn all(mark: &str, kept: &Kept) -> Option<Vec<i32>> {
        let wanted = format!("{}={mark}", deck_constructs::run::MARK_ENV);
        let groups = groups(kept);
        let me = std::process::id();
        let of = |pid: &u32| {
            // One that ended and waits for its parent does nothing any more.
            let Some((_, pgrp, _)) = stat(*pid).filter(|(s, ..)| !matches!(s, 'Z' | 'X')) else {
                return false;
            };
            groups.contains(&pgrp)
                || std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| {
                    env.split(|b| *b == 0)
                        .any(|v| v.starts_with(wanted.as_bytes()))
                })
        };
        let pids = std::fs::read_dir("/proc").ok()?.flatten();
        let pids = pids.filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
        Some(
            pids.filter(|p| *p != me)
                .filter(of)
                .map(|p| p as i32)
                .collect(),
        )
    }

    pub fn busy_ms(mark: &str, kept: &Kept) -> Option<u64> {
        let of = |pid: i32| -> Option<u64> {
            let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let rest = text.rsplit_once(')')?.1.split_whitespace();
            // Its own time and that of its children that ended.
            Some(
                rest.skip(11)
                    .take(4)
                    .filter_map(|t| t.parse::<u64>().ok())
                    .sum(),
            )
        };
        // SAFETY: it only asks.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        let ticks: u64 = all(mark, kept)?.into_iter().filter_map(of).sum();
        Some(ticks * 1000 / hz)
    }

    pub fn see(mark: &str, kept: &Kept) -> Left {
        match all(mark, kept) {
            None => Left::CannotTell("/proc cannot be read".into()),
            Some(all) if all.is_empty() => Left::Gone,
            Some(all) => Left::Runs(all.len() as u32),
        }
    }

    pub fn kill(mark: &str, kept: &Kept) {
        for pid in all(mark, kept).unwrap_or_default() {
            // SAFETY: a process that carries the attempt's mark, or of its group.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod imp {
    pub(super) use super::there;
    use super::{groups, Kept, Left};

    pub fn boot() -> Option<String> {
        let mut out = [0u8; 64];
        let mut len = out.len();
        // SAFETY: a name that ends with 0, and a buffer with its size.
        let done = unsafe {
            libc::sysctlbyname(
                c"kern.bootsessionuuid".as_ptr(),
                out.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        let text = std::str::from_utf8(out.get(..len)?).ok()?;
        (done == 0).then(|| text.trim_end_matches('\0').to_string())
    }

    pub fn born(pid: u32) -> Option<u64> {
        deck_constructs::sandbox::born(pid)
    }

    /// (A process of a shell in the background may be in another group.)
    pub fn busy_ms(_: &str, _: &Kept) -> Option<u64> {
        None
    }

    pub fn see(_: &str, kept: &Kept) -> Left {
        if kept.never {
            return Left::Gone;
        }
        let Some(now) = boot() else {
            return Left::CannotTell("this run of the machine has no name".into());
        };
        if kept.boot.as_ref().is_some_and(|b| *b != now) {
            return Left::Gone;
        }
        if kept.starting || kept.programs.iter().any(|p| p.born.is_none()) {
            return Left::CannotTell("its program was cut off while it started".into());
        }
        let mut runs = 0;
        for group in groups(kept) {
            // SAFETY: signal 0 only asks.
            if unsafe { libc::kill(-group, 0) } == 0 {
                runs += 1;
                continue;
            }
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ESRCH) => {}
                e => {
                    let why = format!("its process group does not answer ({e:?})");
                    return Left::CannotTell(why);
                }
            }
        }
        if runs == 0 {
            Left::Gone
        } else {
            Left::Runs(runs)
        }
    }

    pub fn kill(_: &str, kept: &Kept) {
        for group in groups(kept) {
            // SAFETY: the group of the attempt's own program, known by its start.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
    }
}

#[cfg(windows)]
impl Tree {
    fn name(&self) -> String {
        // Of the whole machine: the server and the host may be in other sessions.
        let id = self.kept.file_stem().unwrap_or_default().to_string_lossy();
        format!("Global\\deck-attempt-{id}")
    }
    fn start(&self, command: &mut Command) -> io::Result<Child> {
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        if job.is_none() {
            *job = Some(imp::Job::make(&self.name())?);
        }
        let job = job.as_ref().expect("just made");
        imp::spawn(command, job)
    }
    /// The job, if anybody still has it. Nobody: it ended all it held.
    fn job<T>(&self, f: impl FnOnce(&imp::Job) -> io::Result<T>) -> io::Result<Option<T>> {
        if let Some(job) = &*self.job.lock().unwrap_or_else(|e| e.into_inner()) {
            return f(job).map(Some);
        }
        imp::Job::open(&self.name())?.map(|job| f(&job)).transpose()
    }
    fn see(&self, _: &Kept) -> Left {
        match self.job(imp::Job::count) {
            Ok(None | Some(0)) => Left::Gone,
            Ok(Some(n)) => Left::Runs(n),
            Err(e) => Left::CannotTell(format!("its job object does not answer: {e}")),
        }
    }
    fn busy(&self, _: &Kept) -> Option<u64> {
        self.job(imp::Job::busy_ms).ok().flatten()
    }
    fn kill(&self, _: &Kept) {
        let _ = self.job(imp::Job::end);
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::*;

    /// The job tells what runs: no number has to be known again.
    pub fn born(_: u32) -> Option<u64> {
        None
    }
    pub fn boot() -> Option<String> {
        None
    }
    pub fn there(_: &super::Program) -> bool {
        false
    }

    pub struct Job(OwnedHandle);

    fn own(h: HANDLE) -> io::Result<OwnedHandle> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh handle nobody else owns.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
    fn ok(done: i32) -> io::Result<()> {
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    impl Job {
        /// Not inherited: the program must not hold its own job open.
        pub fn make(name: &str) -> io::Result<Job> {
            let name = wide(name);
            // SAFETY: a name that ends with 0; no attributes.
            let job = Job(own(unsafe { CreateJobObjectW(null(), name.as_ptr()) })?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the struct this class takes, with its size.
            ok(unsafe {
                SetInformationJobObject(
                    job.0.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            })?;
            Ok(job)
        }
        pub fn open(name: &str) -> io::Result<Option<Job>> {
            let name = wide(name);
            // JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE
            const ASK_AND_END: u32 = 0x0004 | 0x0008;
            // SAFETY: a name that ends with 0.
            match own(unsafe { OpenJobObjectW(ASK_AND_END, 0, name.as_ptr()) }) {
                Ok(h) => Ok(Some(Job(h))),
                Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => Ok(None),
                Err(e) => Err(e),
            }
        }
        pub fn count(&self) -> io::Result<u32> {
            self.info().map(|i| i.ActiveProcesses)
        }
        pub fn busy_ms(&self) -> io::Result<u64> {
            // In units of 100 ns; those that ended are in it.
            let all =
                |i: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION| i.TotalUserTime + i.TotalKernelTime;
            self.info().map(|i| all(i).max(0) as u64 / 10_000)
        }
        fn info(&self) -> io::Result<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION> {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: the struct this class fills, with its size.
            ok(unsafe {
                QueryInformationJobObject(
                    self.0.as_raw_handle(),
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    size_of_val(&info) as u32,
                    null_mut(),
                )
            })?;
            Ok(info)
        }
        pub fn end(&self) -> io::Result<()> {
            // SAFETY: an open handle.
            ok(unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) })
        }
    }

    /// In the job before its first instruction, or a child of it could be out of it.
    pub fn spawn(command: &mut Command, job: &Job) -> io::Result<Child> {
        command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        // SAFETY: both handles are open.
        let done =
            ok(unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) })
                .and_then(|()| wake(child.id()));
        if let Err(e) = done {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }

    /// Lets the only thread of a suspended process go.
    fn wake(pid: u32) -> io::Result<()> {
        // SAFETY: a snapshot that is closed with its owner.
        let snap = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut t = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        // SAFETY: the snapshot is open and `t` names its size.
        let mut more = unsafe { Thread32First(snap.as_raw_handle(), &mut t) } != 0;
        while more {
            if t.th32OwnerProcessID == pid {
                // SAFETY: an id of the snapshot; the handle is owned at once.
                let thread = own(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, t.th32ThreadID) })?;
                // SAFETY: an open handle with the right to do so.
                if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            // SAFETY: as above.
            more = unsafe { Thread32Next(snap.as_raw_handle(), &mut t) } != 0;
        }
        Err(io::Error::other("the program has no thread"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn data() -> Dir {
        Dir(std::env::temp_dir().join(format!("deck-tree-{}", deck_constructs::runs::random())))
    }

    fn a(n: u32) -> Attempt {
        Attempt {
            n,
            ..Default::default()
        }
    }

    /// A program that starts another one, which goes on without it. Both tell
    /// that they are up by a file.
    fn leaves_one(dir: &Path) -> Command {
        std::fs::create_dir_all(dir).unwrap();
        let up = dir.join("up");
        if cfg!(windows) {
            let mut c = Command::new("powershell");
            let script = format!(
                "Start-Process -WindowStyle Hidden powershell -ArgumentList '-NoProfile','-Command','Set-Content ''{}'' 1; Start-Sleep 60'",
                up.display()
            );
            c.args(["-NoProfile", "-Command", &script]);
            c
        } else {
            let mut c = Command::new("sh");
            // A session of its own: no longer in the group.
            let away = if cfg!(target_os = "linux") {
                "setsid "
            } else {
                ""
            };
            c.args([
                "-c",
                &format!(
                    "{away}sh -c 'touch {}; exec sleep 60' >/dev/null 2>&1 &",
                    up.display()
                ),
            ]);
            c
        }
    }
    fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..3000 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never: {what}");
    }

    #[test]
    fn a_background_shell_outlives_its_program_and_not_the_attempt() {
        let d = data();
        let (one, other) = (
            Tree::of(&d.0, "t/api", &a(1)),
            Tree::of(&d.0, "t/api", &a(2)),
        );
        let mut child = one.spawn(&mut leaves_one(&d.0), &Fence::new()).unwrap();
        let mut next = other
            .spawn(&mut leaves_one(&d.0.join("2")), &Fence::new())
            .unwrap();
        until("both are up", || {
            d.0.join("up").exists() && d.0.join("2/up").exists()
        });
        child.wait().unwrap();
        next.wait().unwrap();
        #[cfg(any(windows, target_os = "linux"))]
        assert!(one.busy_ms().is_some_and(|ms| ms < 60_000));
        // Another process asks, by the name alone.
        assert!(matches!(
            Tree::of(&d.0, "t/api", &a(1)).look(),
            Left::Runs(_)
        ));
        assert_eq!(
            Tree::of(&d.0, "t/api", &a(1)).end(Duration::from_secs(10)),
            Left::Gone
        );
        assert_eq!(one.look(), Left::Gone);
        // Only its own.
        assert!(matches!(other.look(), Left::Runs(_)));
        assert_eq!(other.end(Duration::from_secs(10)), Left::Gone);
    }

    #[test]
    fn what_was_not_started_as_an_attempt_s_cannot_be_told() {
        let d = data();
        assert_eq!(
            Tree::of(&d.0, "t", &a(1)).look(),
            Left::Gone,
            "it never ran"
        );
        let here = Attempt {
            unmarked: true,
            ..a(1)
        };
        let t = Tree::of(&d.0, "t", &here);
        assert!(matches!(t.look(), Left::CannotTell(_)));
        assert!(matches!(t.end(Duration::ZERO), Left::CannotTell(_)));
        // No record, no program.
        std::fs::create_dir_all(&d.0).unwrap();
        std::fs::write(d.0.join(task::MARKS), "a file in its place").unwrap();
        assert!(t.spawn(&mut leaves_one(&d.0), &Fence::new()).is_err());
        assert!(!d.0.join("up").exists());
    }

    #[test]
    fn a_second_program_does_not_hide_the_first_and_one_that_never_began_changes_nothing() {
        let d = data();
        let t = Tree::of(&d.0, "t", &a(1));
        let mut none = Command::new(d.0.join("no such program"));
        assert!(t.spawn(&mut none, &Fence::new()).is_err());
        assert_eq!(t.look(), Left::Gone);
        let mut one = t.spawn(&mut leaves_one(&d.0), &Fence::new()).unwrap();
        until("it is up", || d.0.join("up").exists());
        one.wait().unwrap();
        let kept = std::fs::read(&t.kept).unwrap();
        assert!(t.spawn(&mut none, &Fence::new()).is_err());
        assert_eq!(std::fs::read(&t.kept).unwrap(), kept);
        // Started anew, and that one ends at once.
        let mut two = t.spawn(&mut quick(), &Fence::new()).unwrap();
        two.wait().unwrap();
        assert!(matches!(t.look(), Left::Runs(_)));
        #[cfg(target_os = "macos")]
        assert_eq!(t.read().unwrap().programs.len(), 2);
        assert_eq!(t.end(Duration::from_secs(10)), Left::Gone);
    }

    fn quick() -> Command {
        let (program, end) = if cfg!(windows) {
            ("cmd", "/c")
        } else {
            ("sh", "-c")
        };
        let mut c = Command::new(program);
        c.args([end, "exit 0"]);
        c
    }

    #[cfg(windows)]
    #[test]
    fn with_whoever_held_the_job_all_of_it_ends() {
        let d = data();
        let t = Tree::of(&d.0, "t", &a(1));
        let mut child = t.spawn(&mut leaves_one(&d.0), &Fence::new()).unwrap();
        until("it is up", || d.0.join("up").exists());
        child.wait().unwrap();
        drop(t);
        assert_eq!(Tree::of(&d.0, "t", &a(1)).look(), Left::Gone);
    }

    /// What `Engine::open` does first: it ends whatever bears the mark of its
    /// own folder, as an earlier life of the server left it.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_attempt_lives_on_while_the_server_starts_again() {
        let d = data();
        let bots = d.0.join("constructs");
        let of_a_bot = deck_constructs::runs::mark(&bots, "bot-1", "1", "x");
        let mut bot = Command::new("sleep")
            .arg("60")
            .env(deck_constructs::run::MARK_ENV, of_a_bot)
            .spawn()
            .unwrap();
        let t = Tree::of(&d.0, "t", &a(1));
        let mut child = t
            .spawn(Command::new("sleep").arg("60"), &Fence::new())
            .unwrap();
        deck_constructs::sandbox::sweep(&format!("{}:", bots.display()));
        assert!(!bot.wait().unwrap().success(), "a bot's ends");
        // Nobody holds the old `Tree` any more, only the file.
        drop(t);
        let t = Tree::of(&d.0, "t", &a(1));
        assert!(matches!(t.look(), Left::Runs(_)));
        assert!(child.try_wait().unwrap().is_none());
        t.end(Duration::ZERO);
        child.wait().unwrap();
        assert_eq!(t.look(), Left::Gone);
    }

    #[cfg(unix)]
    #[test]
    fn a_number_that_is_another_s_by_now_is_left_alone() {
        let d = data();
        let mut other = Command::new("sleep").arg("60").spawn().unwrap();
        let t = Tree::of(&d.0, "t", &a(1));
        // Another start; or no leader any more, but another run of the machine.
        let foreign = other.id();
        for (boot, pid, born) in [
            (imp::boot(), foreign, Some(1)),
            (Some("before".into()), foreign, imp::born(foreign)),
        ] {
            t.keep(&Kept {
                boot,
                programs: vec![Program { pid, born }],
                ..Default::default()
            })
            .unwrap();
            assert_eq!(t.end(Duration::ZERO), Left::Gone);
            assert!(other.try_wait().unwrap().is_none());
        }
        other.kill().unwrap();
        other.wait().unwrap();
    }
}
