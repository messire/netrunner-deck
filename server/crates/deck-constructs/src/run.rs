//! One program of a bot, from start to end: clean environment, isolation
//! (`sandbox`), time and output limits, the whole process tree gone
//! afterwards, secrets out of everything that is kept.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use crate::sandbox::{self, Walls};

/// Marks every process of a bot, so one that slipped away is found.
pub const MARK_ENV: &str = "DECK_CONSTRUCT_RUN";
/// Variables the node sets itself: a bot cannot name a secret like them.
pub const RESERVED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "SYSTEMROOT",
    "COMSPEC",
    "PATHEXT",
    "NODE_OPTIONS",
    "LOCALAPPDATA",
    "BOT_DATA",
    "BOT_STEP",
    "BOT_TRIAL",
    MARK_ENV,
];
/// How much of what a program said is kept with its run.
pub const LOG_KEPT: usize = 4000;
const LINE_MAX: usize = 256 * 1024;
/// So long what an ended program has said is waited for, when the node is busy.
const LAST_WORDS: Duration = Duration::from_secs(10);

pub struct Job<'a> {
    pub argv: &'a [String],
    /// The package, read-only to it, and its working folder.
    pub package: &'a Path,
    /// The one folder it may write.
    pub data: &'a Path,
    pub step: &'static str,
    pub trial: bool,
    pub input: String,
    pub secrets: &'a [(String, String)],
    pub walls: Walls,
    pub timeout: Option<Duration>,
    pub output_max: u64,
    pub mark: &'a str,
    pub stop: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    /// Killed by a signal, or without a code.
    Killed,
    Timeout,
    TooMuchOutput,
    /// Paused, stopped or the node goes down.
    Stopped,
}

#[derive(Debug)]
pub struct Outcome {
    pub end: End,
    /// The end of its error output, without secrets.
    pub log: String,
}

/// `text` without the values of `secrets`.
pub fn redact(text: &str, secrets: &[(String, String)]) -> String {
    let mut out = text.to_string();
    let mut values: Vec<&(String, String)> = secrets.iter().filter(|(_, v)| v.len() >= 4).collect();
    // The longest first: one may be a part of another.
    values.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    for (name, value) in values {
        out = out.replace(value.as_str(), &format!("[{name}]"));
    }
    out
}

fn tail(text: &str, max: usize) -> String {
    let t = text.trim();
    let mut start = t.len().saturating_sub(max);
    while !t.is_char_boundary(start) {
        start += 1;
    }
    if start > 0 {
        format!("…{}", &t[start..])
    } else {
        t.to_string()
    }
}

fn environment(command: &mut Command, job: &Job) {
    command.env_clear();
    for name in ["PATH", "LANG", "SYSTEMROOT", "COMSPEC", "PATHEXT"] {
        if let Some(v) = std::env::var_os(name) {
            command.env(name, v);
        }
    }
    // Its home is its own folder: no profile, no sign-in of the user.
    for name in ["HOME", "USERPROFILE", "TMPDIR", "TEMP", "TMP", "BOT_DATA"] {
        command.env(name, job.data);
    }
    command.env("BOT_STEP", job.step);
    if job.trial {
        command.env("BOT_TRIAL", "1");
    }
    command
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONUNBUFFERED", "1");
    if cfg!(windows) {
        // Node looks at every folder above a script, and those are closed to it.
        command.env(
            "NODE_OPTIONS",
            "--preserve-symlinks --preserve-symlinks-main",
        );
        // A container does not start without it; Windows puts its own folder there.
        command.env("LOCALAPPDATA", job.data);
    }
    for (name, value) in job.secrets {
        command.env(name, value);
    }
    command.env(MARK_ENV, job.mark);
}

/// The real path. Windows' long form of it (`\\?\`) goes: as a working folder
/// it confuses programs, and it never compares equal to the usual one.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let real = path.canonicalize()?;
    let short = real.to_str().and_then(|s| s.strip_prefix(r"\\?\"));
    Ok(
        match short.filter(|s| cfg!(windows) && !s.starts_with("UNC")) {
            Some(s) => PathBuf::from(s),
            None => real,
        },
    )
}

/// The program as a path: one of the package, else from the node's `PATH`.
fn program(name: &str, package: &Path) -> Result<PathBuf, String> {
    let own = package.join(name);
    if (name.contains('/') || name.contains('\\')) && own.is_file() {
        return Ok(own);
    }
    if Path::new(name).is_absolute() {
        return Ok(PathBuf::from(name));
    }
    let names = if !cfg!(windows) {
        vec![name.to_string()]
    } else if name == "python3" {
        // Python's own installer for Windows calls it python.exe.
        vec!["python3.exe".into(), "python.exe".into()]
    } else {
        vec![format!("{}.exe", name.trim_end_matches(".exe"))]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path)
        // What lies there are doors to the Store, not programs.
        .filter(|d| !(cfg!(windows) && d.ends_with(r"Microsoft\WindowsApps")))
        .collect();
    names
        .iter()
        .flat_map(|n| dirs.iter().map(move |d| d.join(n)))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{name} is not on this node"))
}

/// Is `exe` one of the programs the user can call by name? Only such a one
/// brings its own installation with it: a bot must not get to read a folder
/// by naming a program in it.
pub fn on_path(exe: &Path) -> Result<(), String> {
    let all = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&all).any(|d| exe.parent() == Some(d.as_path())) {
        return Ok(());
    }
    Err(format!(
        "{} is neither on this node's PATH nor in permissions.read",
        exe.display()
    ))
}

/// Can `name` be started here?
pub fn has_program(name: &str, package: &Path) -> bool {
    program(name, package).is_ok_and(|p| p.is_file())
}

/// Runs `job`; every line of its output goes to `on_line` as it comes,
/// without secrets. An error: it could not be started at all.
pub fn run(job: &Job, mut on_line: impl FnMut(&str)) -> Result<Outcome, String> {
    let exe = program(&job.argv[0], job.package)?;
    let mut command = Command::new(&exe);
    command.args(&job.argv[1..]).current_dir(job.package);
    environment(&mut command, job);
    let (mut tree, pipes) = sandbox::spawn(&mut command, &job.walls, &exe, job.package, job.data)?;
    // A few lines at most: a program that prints faster than they are worked
    // through waits at its pipe, and does not fill this node's memory.
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(16);
    let mut stdin = pipes.input;
    let input = job.input.clone();
    // Its own thread: a program that never reads must not hold the node.
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let out = pipes.output;
    std::thread::spawn(move || {
        let mut reader = BufReader::new(out);
        loop {
            let mut line = Vec::new();
            match reader
                .by_ref()
                .take(LINE_MAX as u64)
                .read_until(b'\n', &mut line)
            {
                Ok(n) if n > 0 && tx.send(line).is_ok() => {}
                _ => break,
            }
        }
    });
    let mut err = pipes.errors;
    let (etx, erx) = mpsc::channel();
    std::thread::spawn(move || {
        // Only the end is kept, but all of it is read: a full pipe would stop the program.
        let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
        while let Ok(n) = err.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > LOG_KEPT * 8 {
                kept.drain(..kept.len() - LOG_KEPT * 4);
            }
        }
        let _ = etx.send(kept);
    });

    let started = Instant::now();
    let mut read = 0u64;
    let mut drained = started;
    let end = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                read += line.len() as u64;
                if read > job.output_max && job.timeout.is_some() {
                    break End::TooMuchOutput;
                }
                let text = String::from_utf8_lossy(&line);
                on_line(redact(text.trim_end(), job.secrets).as_str());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if job.stop.load(Ordering::Relaxed) {
            break End::Stopped;
        }
        if job.timeout.is_some_and(|t| started.elapsed() >= t) {
            break End::Timeout;
        }
        if let Some(code) = tree.try_wait().map_err(|e| e.to_string())? {
            drained = Instant::now();
            // What it said last is still in the pipe. A pause is not the end of
            // it: on a busy node the reader may not have had its turn yet. It is
            // when nobody is left who could write, so the rest of the tree goes.
            // One that got away and goes on writing gets no more than `LAST_WORDS`.
            let mut until: Option<Instant> = None;
            let ended = Instant::now();
            loop {
                let wait = match until {
                    Some(t) => t.saturating_duration_since(Instant::now()),
                    None => Duration::from_millis(200),
                };
                let line = match rx.recv_timeout(wait) {
                    Ok(line) => Some(line),
                    Err(mpsc::RecvTimeoutError::Timeout) if until.is_none() => None,
                    Err(_) => break,
                };
                if until.is_none() && (line.is_none() || ended.elapsed() >= LAST_WORDS) {
                    tree.end();
                    sandbox::sweep(job.mark);
                    until = Some(Instant::now() + LAST_WORDS);
                }
                let late = until.is_some_and(|t| Instant::now() >= t);
                if late || job.stop.load(Ordering::Relaxed) {
                    break;
                }
                let Some(line) = line else { continue };
                read += line.len() as u64;
                if read > job.output_max && job.timeout.is_some() {
                    break;
                }
                on_line(redact(String::from_utf8_lossy(&line).trim_end(), job.secrets).as_str());
            }
            if read > job.output_max && job.timeout.is_some() {
                break End::TooMuchOutput;
            }
            break code.map_or(End::Killed, End::Exit);
        }
    };
    finish(tree, job.mark, matches!(end, End::Stopped));
    let left = LAST_WORDS
        .saturating_sub(drained.elapsed())
        .max(Duration::from_secs(1));
    let log = erx.recv_timeout(left).unwrap_or_default();
    let log = tail(
        &redact(&String::from_utf8_lossy(&log), job.secrets),
        LOG_KEPT,
    );
    Ok(Outcome { end, log })
}

/// Ends what is left of the tree. `gently`: it may finish first (2 s).
fn finish(mut tree: sandbox::Tree, mark: &str, gently: bool) {
    if gently && matches!(tree.try_wait(), Ok(None)) && tree.ask() {
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until && matches!(tree.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    tree.end();
    sandbox::sweep(mark);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_stays_in_a_text() {
        let s = vec![
            ("GH".to_string(), "tok-12345".to_string()),
            ("LONG".to_string(), "tok-12345-and-more".to_string()),
        ];
        assert_eq!(
            redact("a tok-12345-and-more b tok-12345", &s),
            "a [LONG] b [GH]"
        );
        // Too short to be told from ordinary text.
        assert_eq!(redact("abc", &[("X".into(), "abc".into())]), "abc");
    }

    #[test]
    fn a_real_path_is_one_a_program_can_work_in() {
        let dir = canonical(&std::env::temp_dir()).unwrap();
        assert!(dir.is_absolute() && !dir.starts_with(r"\\?\"), "{dir:?}");
        assert!(!dir.display().to_string().contains('?'), "{dir:?}");
    }

    #[test]
    fn the_end_of_a_log_on_a_character() {
        assert_eq!(tail("привет", 4), "…ет");
        assert_eq!(tail(" ok ", 9), "ok");
    }
}
