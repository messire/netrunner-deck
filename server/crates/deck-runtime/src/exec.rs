//! Our own process executor: one command in a working directory, with a
//! timeout, cancellation, capped output and an explicit environment. The
//! orchestrator uses it for local deterministic checks (OR-04); the agent
//! runs its own tools itself.
//!
//! [`ProcessExecutor`] runs the command in the machine's shell (`cmd.exe` on
//! Windows, `/bin/sh` elsewhere) inside a process tree it can kill as a
//! whole: a Job Object on Windows, a process group on Unix. Timeout and
//! cancel kill the tree; so does the end of the command, so nothing it left
//! in the background outlives it. The working directory is not a sandbox.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::CancelToken;

/// A command to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRequest {
    pub command: String,
    pub timeout: Duration,
}

/// How the command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShellStatus {
    /// It ended by itself; `code` is `None` when a signal ended it.
    Exited { code: Option<i32> },
    /// The timeout ran out and the process tree was killed.
    TimedOut,
    /// The work was cancelled and the process tree was killed.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellOutput {
    pub status: ShellStatus,
    /// Captured output, lossy UTF-8; past the cap only the beginning and the
    /// end are kept.
    pub stdout: String,
    pub stderr: String,
    /// Bytes dropped from the middle of each stream.
    pub stdout_omitted: u64,
    pub stderr_omitted: u64,
    pub duration: Duration,
}

/// The command could not be run, or its end could not be observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    /// Nothing ran.
    Spawn(String),
    /// It started, but waiting on it failed: its effect is unknown.
    Wait(String),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::Spawn(e) => write!(f, "could not start the command: {e}"),
            ExecError::Wait(e) => write!(f, "lost track of the command, outcome unknown: {e}"),
        }
    }
}

/// Runs commands. Tests can stand in their own.
pub trait Executor: Send + Sync {
    fn run(&self, request: &ShellRequest, cancel: &CancelToken) -> Result<ShellOutput, ExecError>;
}

/// Runs commands as real processes.
pub struct ProcessExecutor {
    workdir: PathBuf,
    env: Vec<(OsString, OsString)>,
    max_output_bytes: usize,
}

impl ProcessExecutor {
    /// Runs in `workdir` with [`minimal_env`] and 64 KiB of output per stream.
    pub fn new(workdir: impl Into<PathBuf>) -> Self {
        Self {
            workdir: workdir.into(),
            env: minimal_env(),
            max_output_bytes: 64 * 1024,
        }
    }

    /// Replaces the whole environment the command gets.
    pub fn with_env(mut self, env: Vec<(OsString, OsString)>) -> Self {
        self.env = env;
        self
    }

    /// Output kept per stream; at least 2 bytes.
    pub fn with_max_output_bytes(mut self, bytes: usize) -> Self {
        self.max_output_bytes = bytes.max(2);
        self
    }
}

/// The variables a shell needs to find programs, copied from this process;
/// nothing else of its environment (tokens, keys) is passed on.
pub fn minimal_env() -> Vec<(OsString, OsString)> {
    #[cfg(windows)]
    const NAMES: &[&str] = &[
        "PATH",
        "PATHEXT",
        "SystemRoot",
        "SystemDrive",
        "windir",
        "ComSpec",
        "TEMP",
        "TMP",
    ];
    #[cfg(not(windows))]
    const NAMES: &[&str] = &["PATH", "LANG", "TMPDIR"];
    NAMES
        .iter()
        .filter_map(|name| std::env::var_os(name).map(|v| (OsString::from(name), v)))
        .collect()
}

const POLL: Duration = Duration::from_millis(10);
/// How long to wait for the output pipes after the tree is gone.
const DRAIN: Duration = Duration::from_secs(2);

impl ProcessExecutor {
    /// Runs `program` with `args` as given, without a shell (no quoting,
    /// globbing or chaining), in the executor's folder and environment.
    pub fn run_program(
        &self,
        program: &str,
        args: &[String],
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<ShellOutput, ExecError> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        self.run_command(cmd, timeout, cancel)
    }

    fn run_command(
        &self,
        mut cmd: Command,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<ShellOutput, ExecError> {
        cmd.current_dir(&self.workdir)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let started = Instant::now();
        let mut tree = tree::Tree::spawn(cmd).map_err(|e| ExecError::Spawn(e.to_string()))?;
        let (done_tx, done_rx) = mpsc::channel();
        let half = self.max_output_bytes / 2;
        let stdout = read_into(tree.child.stdout.take(), half, done_tx.clone());
        let stderr = read_into(tree.child.stderr.take(), half, done_tx);

        let deadline = started + timeout;
        let status = loop {
            match tree.child.try_wait() {
                Ok(Some(status)) => {
                    break ShellStatus::Exited {
                        code: status.code(),
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    tree.kill();
                    let _ = tree.child.wait();
                    return Err(ExecError::Wait(e.to_string()));
                }
            }
            let ended = if cancel.is_cancelled() {
                Some(ShellStatus::Cancelled)
            } else if Instant::now() >= deadline {
                Some(ShellStatus::TimedOut)
            } else {
                None
            };
            if let Some(ended) = ended {
                tree.kill();
                let _ = tree.child.wait();
                break ended;
            }
            std::thread::sleep(POLL);
        };
        // Whatever the command left running goes with it.
        tree.kill();
        let drain_until = Instant::now() + DRAIN;
        for _ in 0..2 {
            let left = drain_until.saturating_duration_since(Instant::now());
            if done_rx.recv_timeout(left).is_err() {
                break;
            }
        }
        let (stdout, stdout_omitted) = stdout.lock().unwrap().render();
        let (stderr, stderr_omitted) = stderr.lock().unwrap().render();
        Ok(ShellOutput {
            status,
            stdout,
            stderr,
            stdout_omitted,
            stderr_omitted,
            duration: started.elapsed(),
        })
    }
}

impl Executor for ProcessExecutor {
    fn run(&self, request: &ShellRequest, cancel: &CancelToken) -> Result<ShellOutput, ExecError> {
        self.run_command(shell_command(&request.command), request.timeout, cancel)
    }
}

#[cfg(windows)]
fn shell_command(command: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let shell =
        std::env::var_os("ComSpec").unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".into());
    let mut cmd = Command::new(shell);
    // /S: strip the outer quotes and keep the rest as written.
    cmd.raw_arg(format!("/D /S /C \"{command}\""));
    cmd
}

#[cfg(not(windows))]
fn shell_command(command: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(command);
    cmd
}

/// Keeps the first and the last `half` bytes of a stream.
struct Capture {
    half: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    omitted: u64,
}

impl Capture {
    fn push(&mut self, data: &[u8]) {
        for &b in data {
            if self.head.len() < self.half {
                self.head.push(b);
            } else {
                self.tail.push_back(b);
                if self.tail.len() > self.half {
                    self.tail.pop_front();
                    self.omitted += 1;
                }
            }
        }
    }

    fn render(&self) -> (String, u64) {
        let mut text = String::from_utf8_lossy(&self.head).into_owned();
        if self.omitted > 0 {
            text.push_str(&format!("\n[... {} bytes omitted ...]\n", self.omitted));
        }
        let tail: Vec<u8> = self.tail.iter().copied().collect();
        text.push_str(&String::from_utf8_lossy(&tail));
        (text, self.omitted)
    }
}

fn read_into<R: Read + Send + 'static>(
    pipe: Option<R>,
    half: usize,
    done: mpsc::Sender<()>,
) -> Arc<Mutex<Capture>> {
    let capture = Arc::new(Mutex::new(Capture {
        half,
        head: Vec::new(),
        tail: VecDeque::new(),
        omitted: 0,
    }));
    let sink = capture.clone();
    std::thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut buf = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().push(&buf[..n]);
            }
        }
        let _ = done.send(());
    });
    capture
}

#[cfg(unix)]
mod tree {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    /// The command leads its own process group; killing the group kills
    /// everything it started that did not leave the group.
    pub struct Tree {
        pub child: Child,
    }

    impl Tree {
        pub fn spawn(mut cmd: Command) -> std::io::Result<Self> {
            cmd.process_group(0);
            // Linux: the command dies with the thread that started it, so a
            // check does not outlive deck-server (its own children may; the
            // group is killed only by `kill`).
            #[cfg(target_os = "linux")]
            // SAFETY: prctl is async-signal-safe; nothing else runs here.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            Ok(Self {
                child: cmd.spawn()?,
            })
        }

        pub fn kill(&mut self) {
            // SAFETY: plain syscall on the group this tree created.
            unsafe {
                libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
            }
        }
    }
}

#[cfg(windows)]
mod tree {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
    };

    /// The command runs in a Job Object it cannot leave; terminating or
    /// closing the job kills every process in it. The process starts
    /// suspended and resumes only once it is in the job, so nothing it
    /// starts escapes.
    pub struct Tree {
        pub child: Child,
        job: HANDLE,
    }

    // SAFETY: a job handle can be used from any thread.
    unsafe impl Send for Tree {}

    impl Tree {
        pub fn spawn(mut cmd: Command) -> std::io::Result<Self> {
            cmd.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
            let mut child = cmd.spawn()?;
            match unsafe { contain(&child) } {
                Ok(job) => Ok(Self { child, job }),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(e)
                }
            }
        }

        pub fn kill(&mut self) {
            // SAFETY: the job handle is open until drop.
            unsafe {
                TerminateJobObject(self.job, 1);
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            // SAFETY: closing the job we created; KILL_ON_JOB_CLOSE ends
            // anything still in it.
            unsafe {
                CloseHandle(self.job);
            }
        }
    }

    unsafe fn contain(child: &Child) -> std::io::Result<HANDLE> {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) != 0
            && AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) != 0
            && resume(child.id());
        if !ok {
            let e = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(e);
        }
        Ok(job)
    }

    /// Resumes the threads of a process started suspended.
    unsafe fn resume(pid: u32) -> bool {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut resumed = false;
        if Thread32First(snap, &mut entry) != 0 {
            loop {
                if entry.th32OwnerProcessID == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        resumed |= ResumeThread(thread) != u32::MAX;
                        CloseHandle(thread);
                    }
                }
                if Thread32Next(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        resumed
    }
}
