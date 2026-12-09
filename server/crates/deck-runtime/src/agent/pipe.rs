//! A [`Transport`] that runs the agent program itself on pipes and numbers
//! its output the way the pane host does (`deck_agent::event_line`
//! semantics, `deck_host` notes). It exists for deterministic tests with a
//! fake agent process and for tools; in deck-server the orchestrator goes
//! through the pane's host instead, so there is never a second agent
//! process for one session.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use deck_agent::{proto, Op};
use serde_json::Value;

use super::{Recv, Transport};

static EPOCHS: AtomicU64 = AtomicU64::new(1);

/// How to start the agent program.
#[derive(Debug, Clone)]
pub struct PipeConfig {
    pub program: PathBuf,
    pub cwd: PathBuf,
    /// Extra environment for the program (on top of this process's).
    pub env: Vec<(String, String)>,
    /// Variables removed from the program's environment.
    pub env_remove: Vec<String>,
}

struct Shared {
    seq: u64,
    epoch: String,
}

pub struct PipeTransport {
    config: PipeConfig,
    session_id: String,
    resume: bool,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// Reads the current process's stdout; joined on stop so its
    /// `exited` note comes before the next process's `running`.
    reader: Option<std::thread::JoinHandle<()>>,
    shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<(String, u64, Value)>,
    rx: mpsc::Receiver<(String, u64, Value)>,
    ops: u64,
}

impl PipeTransport {
    /// Starts the program on a new conversation `session_id`
    /// (`resume: false`) or an existing one.
    pub fn start(config: PipeConfig, session_id: &str, resume: bool) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let mut t = Self {
            config,
            session_id: session_id.to_string(),
            resume,
            child: None,
            stdin: None,
            reader: None,
            shared: Arc::new(Mutex::new(Shared {
                seq: 0,
                epoch: format!(
                    "pipe-{}-{}",
                    std::process::id(),
                    EPOCHS.fetch_add(1, Ordering::Relaxed)
                ),
            })),
            tx,
            rx,
            ops: 1,
        };
        t.spawn()?;
        Ok(t)
    }

    fn emit(shared: &Arc<Mutex<Shared>>, tx: &mpsc::Sender<(String, u64, Value)>, msg: Value) {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.seq += 1;
        let _ = tx.send((s.epoch.clone(), s.seq, msg));
    }

    fn spawn(&mut self) -> Result<(), String> {
        let session = if self.resume {
            proto::Session::Resume(&self.session_id)
        } else {
            proto::Session::New(&self.session_id)
        };
        let mut cmd = Command::new(&self.config.program);
        cmd.args(proto::claude_args(session, None, None))
            .current_dir(&self.config.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in &self.config.env_remove {
            cmd.env_remove(name);
        }
        for (k, v) in &self.config.env {
            cmd.env(k, v);
        }
        // Piped, never shown: no console window of its own on Windows.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not start the agent: {e}"))?;
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let mut stdin = child.stdin.take().expect("piped");
        Self::emit(
            &self.shared,
            &self.tx,
            proto::running(&self.session_id, self.config.cwd.to_str()),
        );
        stdin
            .write_all(format!("{}\n", proto::initialize()).as_bytes())
            .map_err(|e| e.to_string())?;
        let _ = stdin.flush();
        self.stdin = Some(stdin);
        // The next start continues this conversation.
        self.resume = true;
        {
            let (shared, tx) = (Arc::clone(&self.shared), self.tx.clone());
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        Self::emit(&shared, &tx, proto::host_state("log", Some(&line)));
                    }
                }
            });
        }
        {
            let (shared, tx) = (Arc::clone(&self.shared), self.tx.clone());
            self.reader = Some(std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    match serde_json::from_str::<Value>(&line) {
                        Ok(v) if v.is_object() => Self::emit(&shared, &tx, v),
                        _ if line.trim().is_empty() => {}
                        _ => Self::emit(&shared, &tx, proto::host_state("log", Some(&line))),
                    }
                }
                Self::emit(
                    &shared,
                    &tx,
                    proto::host_state("exited", Some("stream ended")),
                );
            }));
        }
        self.child = Some(child);
        Ok(())
    }

    fn stop(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    /// Kills the agent process as a crash would (tests).
    pub fn kill(&mut self) {
        self.stop();
    }

    /// Starts the agent program again on the same conversation.
    pub fn restart(&mut self) -> Result<(), String> {
        self.stop();
        self.spawn()
    }
}

impl Drop for PipeTransport {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Transport for PipeTransport {
    fn send(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::Resume { session_id } => {
                self.session_id = session_id.clone();
                self.resume = true;
                return self.restart();
            }
            Op::Restart | Op::Upgrade => return self.restart(),
            _ => {}
        }
        let n = self.ops;
        self.ops += 1;
        let lines = op.stdin_lines(n)?;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "the agent is not running".to_string())?;
        for line in &lines {
            stdin
                .write_all(format!("{line}\n").as_bytes())
                .map_err(|e| e.to_string())?;
        }
        stdin.flush().map_err(|e| e.to_string())?;
        if let Op::Respond { request_id, .. } = op {
            Self::emit(&self.shared, &self.tx, proto::resolved(request_id));
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Recv {
        match self.rx.recv_timeout(timeout) {
            Ok((epoch, seq, msg)) => Recv::Event { epoch, seq, msg },
            Err(mpsc::RecvTimeoutError::Timeout) => Recv::Timeout,
            Err(mpsc::RecvTimeoutError::Disconnected) => Recv::Closed,
        }
    }
}
