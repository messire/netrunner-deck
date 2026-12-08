//! A streaming HTTP request through the system's `curl`.
//!
//! deck-server has no TLS stack of its own and already reaches HTTPS through
//! `curl` (deck-accounts, self-update); the runtime does the same instead of
//! adding an HTTP/TLS dependency. Nothing secret goes on the command line or
//! into the environment: URL, headers and body are written to curl's stdin
//! as its config (`-K -`). `-q` keeps the user's `.curlrc` out.
//!
//! curl's output (response head, then body) is read on a thread and handed
//! over chunk by chunk, so the caller sees data as it arrives and can give
//! up at any moment: on cancel or timeout curl is killed, which closes the
//! connection.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::CancelToken;

/// How often a waiting read looks at the cancel token.
const POLL: Duration = Duration::from_millis(20);
/// The most of curl's stderr kept for an error message.
const STDERR_CAP: usize = 4096;
/// Environment variables passed on to curl: system paths, proxies, CA
/// bundles.
const CURL_ENV: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "WINDIR",
    "TEMP",
    "TMP",
    "HOME",
    "USERPROFILE",
    "LANG",
    "LC_ALL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CURL_CA_BUNDLE",
];

/// The `curl` of the system: `System32\curl.exe` on Windows (there since
/// Windows 10 1803), `/usr/bin/curl` and the like elsewhere.
pub fn find_curl() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let p = PathBuf::from(root).join("System32").join("curl.exe");
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from("curl.exe")
    }
    #[cfg(not(windows))]
    {
        for p in ["/usr/bin/curl", "/bin/curl", "/usr/local/bin/curl"] {
            if Path::new(p).is_file() {
                return PathBuf::from(p);
            }
        }
        PathBuf::from("curl")
    }
}

/// A string in curl's config syntax (double quotes, backslash escapes).
pub(crate) fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What one wait for data gave.
pub(crate) enum Read {
    Data(Vec<u8>),
    /// curl closed its output: the transfer is over.
    End,
    Cancelled,
    /// No data for the idle timeout.
    Idle,
    /// The whole request took too long.
    Deadline,
}

/// A running curl.
pub(crate) struct Transfer {
    child: Option<Child>,
    rx: Receiver<Vec<u8>>,
    stdout: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    errors: Arc<Mutex<Vec<u8>>>,
}

impl Transfer {
    /// Starts curl with `config` on its stdin.
    pub(crate) fn start(program: &Path, config: &str) -> std::io::Result<Self> {
        let mut command = Command::new(program);
        // curl gets only what it needs from the environment: no API key or
        // other secret the parent may hold in a variable.
        command.env_clear();
        for (name, value) in std::env::vars_os() {
            let upper = name.to_string_lossy().to_ascii_uppercase();
            if CURL_ENV.contains(&upper.as_str()) {
                command.env(name, value);
            }
        }
        command
            .args(["-q", "-K", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let (tx, rx) = mpsc::channel();
        let mut out = child.stdout.take().expect("piped stdout");
        let stdout = std::thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let errors = Arc::new(Mutex::new(Vec::new()));
        let mut err = child.stderr.take().expect("piped stderr");
        let sink = errors.clone();
        let stderr = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut kept = sink.lock().unwrap();
                let room = STDERR_CAP.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        });
        let mut transfer = Transfer {
            child: Some(child),
            rx,
            stdout: Some(stdout),
            stderr: Some(stderr),
            errors,
        };
        // curl reads its whole config before it connects; if it dies first,
        // the write fails and its exit code says why.
        let stdin = transfer.child.as_mut().and_then(|c| c.stdin.take());
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(config.as_bytes());
        }
        Ok(transfer)
    }

    /// Waits for the next chunk, at most until `idle` passes without data
    /// or `deadline` is reached, watching `cancel`.
    pub(crate) fn read(&self, cancel: &CancelToken, idle: Duration, deadline: Instant) -> Read {
        let idle_until = Instant::now() + idle;
        loop {
            if cancel.is_cancelled() {
                return Read::Cancelled;
            }
            let now = Instant::now();
            if now >= deadline {
                return Read::Deadline;
            }
            if now >= idle_until {
                return Read::Idle;
            }
            let wait = POLL.min(deadline - now).min(idle_until - now);
            match self.rx.recv_timeout(wait) {
                Ok(data) => return Read::Data(data),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Read::End,
            }
        }
    }

    /// Waits for curl to exit after its output ended: its exit code (`None`
    /// if it was killed) and what it wrote to stderr.
    pub(crate) fn finish(mut self) -> (Option<i32>, String) {
        let code = self
            .child
            .take()
            .and_then(|mut c| c.wait().ok())
            .and_then(|s| s.code());
        self.join();
        let errors = String::from_utf8_lossy(&self.errors.lock().unwrap()).into_owned();
        (code, errors.trim().to_string())
    }

    /// Kills curl, closing the connection, and waits for it.
    pub(crate) fn abort(mut self) {
        self.kill();
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.join();
    }

    fn join(&mut self) {
        // Unblock the reader if it is waiting to hand over a chunk.
        while self.rx.try_recv().is_ok() {}
        for handle in [self.stdout.take(), self.stderr.take()]
            .into_iter()
            .flatten()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.kill();
    }
}
