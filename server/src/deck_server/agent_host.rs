//! `deck-server agent`: Claude Code without a terminal, in a deck-server pane.
//!
//! Every deck-server pane runs this program directly, with no shell (the
//! server spawns its own executable as `agent`, see `pane.rs`
//! `set_agent_pane_program`; restore after a restart passes `--resume <id>`).
//! The host starts `claude -p` on the stream-json control protocol with
//! pipes, not the pane's terminal, and relays it to the server
//! (`src/api/agent.rs`): every output line goes up as a numbered event, and
//! what Deck asks for (a message, a permission answer, interrupt, model or
//! mode) comes down and is written to `claude`'s stdin. Nothing of Claude
//! Code's console UI exists here; Deck shows the session as a chat.
//!
//! The host also tells the pane what runs in it: it reports itself as agent
//! `deck-claude` (state idle / working / blocked, read from the stream) with
//! the command that resumes the session, so the tree, the sidebar status
//! and restore after a restart work as for any agent.
//!
//! `claude` gets one descriptive paragraph about Netrunner Deck and
//! `deck-server work` (`deck_agent::meter::runtime_prompt`, ADR 0007) and
//! runs without API-key or provider variables, so it can only use the
//! machine's subscription login. A pane opened by `deck-server work start`
//! carries the starting pane in `DECK_WORK_STARTED_BY`; the host tells the
//! server, so `work list` and Deck can show who started it.
//!
//! If `claude` exits, it is started again on the same session (with a
//! growing pause when it keeps failing). If the server goes away (restart,
//! self-update) the host reconnects and replays the events the server may
//! have missed.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use deck_agent::{proto, Backlog, Op, Status, Tracker};
use serde_json::{json, Value};

use crate::ipc::{connect_local_stream, LocalStream};

/// Set in a pane `deck-server work start` opened: the pane that opened it.
pub(crate) const STARTED_BY_ENV: &str = "DECK_WORK_STARTED_BY";

/// The machine name the runtime paragraph gives.
fn server_name() -> String {
    crate::platform::hostname().unwrap_or_else(|| "this machine".into())
}

const USAGE: &str =
    "usage: deck-server agent [--resume SESSION_ID] [--model MODEL] [--permission-mode MODE]";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Options {
    resume: Option<String>,
    model: Option<String>,
    permission_mode: Option<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--resume" => options.resume = Some(value()?),
            "--model" => options.model = Some(value()?),
            "--permission-mode" => options.permission_mode = Some(value()?),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if let Some(mode) = &options.permission_mode {
        proto::set_permission_mode("check", mode)?;
    }
    Ok(options)
}

fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_default()
}

fn new_session_id() -> String {
    use sha2::{Digest, Sha256};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = Sha256::new();
    hasher.update(now_ns().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hasher.update(format!("{:p}", &hasher).as_bytes());
    let digest = hasher.finalize();
    let mut seed = [0u8; 16];
    seed.copy_from_slice(&digest[..16]);
    deck_agent::uuid_from_seed(seed)
}

/// What the event stream and the pane report have to agree on.
struct Stream {
    seq: u64,
    /// The last event a server was sent, this one or one before.
    sent: u64,
    backlog: Backlog,
    tracker: Tracker,
    /// The server's event connection, when there is one.
    out: Option<LocalStream>,
}

struct Host {
    pane_id: String,
    socket: std::path::PathBuf,
    epoch: String,
    stream: Mutex<Stream>,
    stdin: Mutex<Option<ChildStdin>>,
    ops: AtomicU64,
    /// Set when a turn was ever sent, so the session exists on disk and a
    /// restart must `--resume` it rather than create it again.
    used: AtomicBool,
    session_id: Mutex<String>,
    reports: mpsc::Sender<Status>,
    /// Model / mode changes sent to `claude`, by control request id, with
    /// the note to emit when it confirms them.
    settings: Mutex<HashMap<String, Value>>,
    /// The running `claude`, so a resume or restart can stop it.
    child: Mutex<Option<Child>>,
    /// A restart was asked for while a turn ran: done at the next idle.
    restart_pending: AtomicBool,
    /// The current `claude` was stopped on purpose: start the next at once.
    restarting: AtomicBool,
    /// The server was updated while a turn ran: upgrade at the next idle.
    upgrade_pending: AtomicBool,
    /// What this host was started with (kept across an upgrade).
    options: Options,
    /// An edited message (`Op::Rewind`): the next `claude` opens the
    /// conversation cut back to this message uuid ...
    resume_at: Mutex<Option<String>>,
    /// ... and gets these stdin lines once it has started.
    after_start: Mutex<Vec<String>>,
}

impl Host {
    fn lock(&self) -> std::sync::MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Numbers one event, keeps it for replay and sends it to the server.
    fn emit(&self, msg: Value) {
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        s.backlog.push(seq, &msg);
        let changed = s.tracker.observe(&msg);
        if changed == Some(Status::Working) {
            self.used.store(true, Ordering::Relaxed);
        }
        let line = deck_agent::event_line(seq, &msg);
        if let Some(out) = s.out.as_mut() {
            if write_line(out, &line).is_ok() {
                s.sent = seq;
            } else {
                s.out = None;
            }
        }
        drop(s);
        if let Some(status) = changed {
            let _ = self.reports.send(status);
            if status == Status::Idle && self.upgrade_pending.swap(false, Ordering::Relaxed) {
                self.upgrade();
            }
            if status == Status::Idle && self.restart_pending.swap(false, Ordering::Relaxed) {
                self.stop_claude();
            }
        }
    }

    /// Stops the running `claude`; the main loop starts the next one at once.
    fn stop_claude(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(child) = child.as_mut() {
            self.restarting.store(true, Ordering::Relaxed);
            let _ = child.kill();
        }
    }

    fn idle(&self) -> bool {
        self.lock().tracker.status() == Status::Idle
    }

    /// The model and permission mode the conversation has now (changed in
    /// the chat, or as it started), so a new `claude` keeps them: after a
    /// restart (account switch, resume) or an upgrade.
    fn current_settings(&self) -> (Option<String>, Option<String>) {
        let s = self.lock();
        let model = s
            .tracker
            .model
            .clone()
            .or_else(|| self.options.model.clone());
        let mode = s
            .tracker
            .permission_mode
            .clone()
            .or_else(|| self.options.permission_mode.clone());
        (model, mode)
    }

    /// The arguments after `agent` that continue this host as it is now:
    /// the conversation (once it exists), model and permission mode.
    fn continue_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.used.load(Ordering::Relaxed) {
            let session = self
                .session_id
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            args.extend(["--resume".to_string(), session]);
        }
        let (model, mode) = self.current_settings();
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            args.extend(["--model".to_string(), model]);
        }
        if let Some(mode) = mode.filter(|m| proto::set_permission_mode("check", m).is_ok()) {
            args.extend(["--permission-mode".to_string(), mode]);
        }
        args
    }

    /// Replaces this host with the server's current binary, on the same
    /// conversation: `claude` is stopped, then the process execs the new
    /// `deck-server agent` (same pid, same pane terminal and environment).
    fn upgrade(&self) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // A replaced binary reads as "<path> (deleted)": the new one is at
            // <path>. If this host's binary is still the file on disk there is
            // nothing newer to move to (and no loop of upgrades).
            let exe = match std::env::current_exe() {
                Ok(p) => match p.to_string_lossy().strip_suffix(" (deleted)") {
                    Some(path) => std::path::PathBuf::from(path),
                    None => return,
                },
                Err(_) => return,
            };
            let args = self.continue_args();
            self.restarting.store(true, Ordering::Relaxed);
            if let Some(mut child) = self
                .child
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            let err = std::process::Command::new(&exe)
                .arg("agent")
                .args(&args)
                .exec();
            self.emit(proto::host_state(
                "log",
                Some(&format!("upgrade to {} failed: {err}", exe.display())),
            ));
        }
        #[cfg(not(unix))]
        self.emit(proto::host_state(
            "log",
            Some("this server was updated; reopen the tab to use the new version"),
        ));
    }

    fn write_stdin(&self, lines: &[String]) -> io::Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        let pipe = stdin
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "claude is not running"))?;
        for line in lines {
            pipe.write_all(line.as_bytes())?;
            pipe.write_all(b"\n")?;
        }
        pipe.flush()
    }

    fn apply(&self, op: Op) {
        match &op {
            Op::Resume { session_id } => {
                *self
                    .session_id
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = session_id.clone();
                self.used.store(true, Ordering::Relaxed);
                let _ = self.reports.send(Status::Idle);
                self.emit(proto::host_state(
                    "log",
                    Some(&format!("resuming session {session_id}")),
                ));
                self.stop_claude();
                return;
            }
            Op::Rewind { at, text, images } => {
                if !self.idle() {
                    self.emit(proto::host_state(
                        "log",
                        Some("a message can be edited only while the agent is idle"),
                    ));
                    return;
                }
                let line = match proto::user_message(text, images) {
                    Ok(line) => line,
                    Err(err) => {
                        self.emit(proto::host_state("log", Some(&err)));
                        return;
                    }
                };
                *self
                    .after_start
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = vec![line];
                match at {
                    Some(at) => {
                        *self
                            .resume_at
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = Some(at.clone());
                        self.used.store(true, Ordering::Relaxed);
                    }
                    // The first message was edited: nothing before it to keep.
                    None => {
                        *self
                            .session_id
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = new_session_id();
                        self.used.store(false, Ordering::Relaxed);
                    }
                }
                self.stop_claude();
                return;
            }
            Op::Restart => {
                if self.idle() {
                    self.stop_claude();
                } else {
                    self.restart_pending.store(true, Ordering::Relaxed);
                }
                return;
            }
            Op::Note { text } => {
                self.emit(proto::host_state("log", Some(text)));
                return;
            }
            Op::Upgrade => {
                if self.idle() {
                    self.upgrade();
                } else {
                    self.upgrade_pending.store(true, Ordering::Relaxed);
                }
                return;
            }
            _ => {}
        }
        if let Op::Respond { request_id, .. } = &op {
            // Another client answered first.
            if !self
                .lock()
                .tracker
                .open_requests()
                .iter()
                .any(|r| r == request_id)
            {
                return;
            }
        }
        let n = self.ops.fetch_add(1, Ordering::Relaxed);
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(op.settings_requests(n));
        let result = op
            .stdin_lines(n)
            .and_then(|lines| self.write_stdin(&lines).map_err(|e| e.to_string()));
        match (result, &op) {
            (Ok(()), Op::Respond { request_id, .. }) => self.emit(proto::resolved(request_id)),
            (Ok(()), _) => {}
            (Err(err), _) => self.emit(proto::host_state(
                "log",
                Some(&format!("not delivered: {err}")),
            )),
        }
    }

    /// A newer host runs this pane (the server restarted and started it
    /// again): stop `claude` and end, so one session never runs twice.
    fn retire(&self) -> ! {
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        eprintln!("deck-server agent: a newer host runs this pane; ending");
        std::process::exit(0);
    }

    fn request_line(&self, method: &str) -> String {
        let started_by = std::env::var(STARTED_BY_ENV).ok().filter(|s| !s.is_empty());
        json!({
            "id": format!("deck-agent:{method}"),
            "method": method,
            "params": { "pane_id": self.pane_id, "epoch": self.epoch, "build": deck_agent::build_id(),
                "started_by": started_by, "sent_seq": self.lock().sent },
        })
        .to_string()
    }

    /// Opens a connection, sends `method` and reads its one-line reply
    /// (byte by byte, so nothing after it is taken from the stream).
    fn open(&self, method: &str) -> io::Result<LocalStream> {
        let mut stream = connect_local_stream(&self.socket)?;
        write_line(&mut stream, &self.request_line(method))?;
        let mut reply = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match stream.read(&mut byte)? {
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "server closed",
                    ))
                }
                _ if byte[0] == b'\n' => break,
                _ => reply.push(byte[0]),
            }
            if reply.len() > 64 * 1024 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "reply too long"));
            }
        }
        let reply = String::from_utf8_lossy(&reply);
        if reply.contains(deck_agent::SUPERSEDED) {
            self.retire();
        }
        if !reply.contains("\"result\"") {
            return Err(io::Error::other(format!(
                "{method} refused: {}",
                reply.trim()
            )));
        }
        Ok(stream)
    }
}

fn write_line(stream: &mut LocalStream, line: &str) -> io::Result<()> {
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

/// Keeps the event connection up: (re)connects and replays the buffer, so
/// a server that restarted gets the current turn again.
fn keep_events_linked(host: Arc<Host>) {
    loop {
        if host.lock().out.is_none() {
            match host.open("deck.agent.host") {
                Ok(mut stream) => {
                    let mut s = host.lock();
                    let replay = s.backlog.since(None);
                    let ok = replay.iter().all(|e| {
                        let msg: Value = serde_json::from_str(&e.msg).unwrap_or(Value::Null);
                        write_line(&mut stream, &deck_agent::event_line(e.seq, &msg)).is_ok()
                    });
                    if ok {
                        s.out = Some(stream);
                        s.sent = s.seq;
                    }
                }
                Err(err) => note_link_error(&err),
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Reads operations from the server and applies them, reconnecting when
/// the server goes away (which also drops the event connection, so both
/// come back together).
fn keep_inbox_linked(host: Arc<Host>) {
    loop {
        match host.open("deck.agent.inbox") {
            Ok(stream) => {
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    match Op::from_line(&line) {
                        Ok(op) => host.apply(op),
                        Err(err) => host.emit(proto::host_state(
                            "log",
                            Some(&format!("bad operation: {err}")),
                        )),
                    }
                }
                host.lock().out = None;
            }
            Err(err) => note_link_error(&err),
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn note_link_error(err: &io::Error) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let text = err.to_string();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if last.as_deref() != Some(text.as_str()) {
        eprintln!("deck-server agent: server link: {text} (retrying)");
        *last = Some(text);
    }
}

/// Reports the pane's agent state to the server, the latest one first.
fn report_states(host: Arc<Host>, states: mpsc::Receiver<Status>) {
    while let Ok(mut status) = states.recv() {
        while let Ok(newer) = states.try_recv() {
            status = newer;
        }
        let session = host
            .session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut params = json!({
            "pane_id": host.pane_id,
            "source": deck_agent::SOURCE,
            "agent": deck_agent::AGENT_LABEL,
            "state": status.as_str(),
            "seq": now_ns(),
        });
        // The session exists on disk only after its first turn: before
        // that there is nothing to archive or resume.
        if host.used.load(Ordering::Relaxed) {
            params["agent_session_id"] = json!(session);
            params["resume_argv"] = json!(["deck-server", "agent", "--resume", session]);
        }
        let request = json!({
            "id": format!("deck-agent:report:{}", now_ns()),
            "method": "pane.report_agent",
            "params": params,
        });
        if let Ok(mut stream) = connect_local_stream(&host.socket) {
            if write_line(&mut stream, &request.to_string()).is_ok() {
                let mut reply = String::new();
                let _ = BufReader::new(stream).read_line(&mut reply);
            }
        }
    }
}

/// The settings file that gives `claude` the guard hook (this binary,
/// `guard`), written next to the attachments (a folder only this user
/// reads). A file, not inline JSON: on Windows `claude` may be a `.cmd`,
/// and quotes do not survive its command line. `None` when it cannot be
/// written: the session then runs without ICE, as before.
pub(crate) fn ice_settings_file() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.to_string_lossy();
    // A binary replaced by an update reads "<path> (deleted)": the hook
    // runs the new one at <path>.
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
    let path = deck_agent::attach::ensure_dir()
        .ok()?
        .join(".ice-hook.json");
    let body = deck_agent::guard::hook_settings(exe);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, body).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}

/// Whether this pane's chat is flagged MAIN: read from the server's
/// orchestration journal next to its socket (the server may be away while
/// `claude` is started again).
fn is_main(host: &Host) -> bool {
    std::fs::read_to_string(deck_agent::orchestra::journal_file(&host.socket))
        .map(|text| {
            deck_agent::orchestra::State::from_json(&text)
                .mains
                .contains(&host.pane_id)
        })
        .unwrap_or(false)
}

/// The `claude` program: on Windows an npm install is `claude.cmd`.
fn spawn_claude(host: &Host, session: proto::Session<'_>) -> io::Result<Child> {
    // Not the options it started with: a mode or model changed in the chat
    // stays after a restart (an account switch restarts every agent).
    let (model, mode) = host.current_settings();
    let mode = mode.filter(|m| proto::set_permission_mode("check", m).is_ok());
    let mut args = proto::claude_args(session, model.as_deref(), mode.as_deref());
    // Files attached in the chat are saved there; reading them needs no prompt.
    if let Ok(dir) = deck_agent::attach::ensure_dir() {
        args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]);
    }
    let main = is_main(host);
    let mut prompt = deck_agent::meter::runtime_prompt(&server_name(), main);
    // A chat flagged MAIN (ADR 0011) is told so each time `claude` starts;
    // the server restarts it when the flag changes.
    if main {
        // One line: on Windows `claude` may be a `.cmd`, which cuts an
        // argument at a line break.
        prompt.push(' ');
        prompt.push_str(&deck_agent::orchestra::main_prompt());
    } else if std::env::var_os(STARTED_BY_ENV).is_some_and(|s| !s.is_empty()) {
        prompt.push(' ');
        prompt.push_str(&deck_agent::orchestra::worker_prompt());
    }
    args.extend(["--append-system-prompt".into(), prompt]);
    // ICE: every tool call this `claude` makes is checked by its server
    // first (`deck-server guard`, ADR 0009), in every permission mode.
    if let Some(settings) = ice_settings_file() {
        args.extend(["--settings".into(), settings]);
    }
    let candidates: &[&str] = if cfg!(windows) {
        &["claude", "claude.cmd"]
    } else {
        &["claude"]
    };
    let mut last = None;
    for program in candidates {
        let mut command = crate::noninteractive_process::command(program);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Herdr's own Claude hooks would claim the pane for `herdr:claude`;
            // this host reports the pane itself.
            .env_remove(crate::HERDR_ENV_VAR)
            // No one can answer a git login prompt here: fail instead of waiting.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        // Subscription only: no API key or other provider to fall back to.
        for var in deck_agent::meter::PROVIDER_ENV {
            command.env_remove(var);
        }
        crate::api::ask::with_artifact_tools(&mut command);
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == io::ErrorKind::NotFound => last = Some(err),
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "claude not found")))
}

/// Runs `claude` once, relaying its output until it exits.
fn run_claude(host: &Arc<Host>, session: proto::Session<'_>) -> io::Result<i32> {
    // Read before it starts: a login changed in between makes the server
    // start it again anyway.
    let account = crate::api::accounts::login_email();
    let mut child = spawn_claude(host, session)?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    *host.stdin.lock().unwrap_or_else(PoisonError::into_inner) = child.stdin.take();
    *host.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    let (proto::Session::New(id) | proto::Session::Resume(id) | proto::Session::ResumeAt(id, _)) =
        session;
    host.emit(proto::running(id, account.as_deref()));
    let _ = host.write_stdin(&[proto::initialize()]);
    let pending = std::mem::take(
        &mut *host
            .after_start
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    if !pending.is_empty() {
        let _ = host.write_stdin(&pending);
    }

    let errors = {
        let host = Arc::clone(host);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    host.emit(proto::host_state("log", Some(&line)));
                }
            }
        })
    };
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str::<Value>(&line) {
            Ok(msg) if msg.is_object() => {
                let confirmed = deck_agent::control_success_id(&msg).and_then(|id| {
                    host.settings
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(id)
                });
                let refused = deck_agent::control_error(&msg).and_then(|(id, why)| {
                    host.settings
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(id)
                        .map(|_| format!("Claude did not change it: {why}"))
                });
                host.emit(msg);
                if let Some(note) = confirmed {
                    host.emit(note);
                }
                if let Some(why) = refused {
                    host.emit(proto::host_state("log", Some(&why)));
                }
            }
            _ if line.trim().is_empty() => {}
            _ => host.emit(proto::host_state("log", Some(&line))),
        }
    }
    *host.stdin.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let child = host
        .child
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(mut child) = child else {
        return Ok(-1);
    };
    let status = child.wait()?;
    let _ = errors.join();
    let code = status.code().unwrap_or(-1);
    host.emit(proto::host_state("exited", Some(&format!("code {code}"))));
    Ok(code)
}

/// `deck-server agent ...`; returns the process exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    let options = match parse_options(args) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    let (Ok(pane_id), Ok(socket)) = (
        std::env::var(crate::integration::HERDR_PANE_ID_ENV_VAR),
        std::env::var(crate::api::SOCKET_PATH_ENV_VAR),
    ) else {
        eprintln!("deck-server agent runs inside a deck-server pane (HERDR_PANE_ID and HERDR_SOCKET_PATH are not set)");
        return 2;
    };
    let resumed = options.resume.is_some();
    let session_id = options.resume.clone().unwrap_or_else(new_session_id);
    let (reports, states) = mpsc::channel();
    let host = Arc::new(Host {
        pane_id,
        socket: socket.into(),
        epoch: format!("{}-{}", std::process::id(), now_ns() / 1_000_000),
        stream: Mutex::new(Stream {
            seq: 0,
            sent: 0,
            backlog: Backlog::default(),
            tracker: Tracker::default(),
            out: None,
        }),
        stdin: Mutex::new(None),
        ops: AtomicU64::new(1),
        used: AtomicBool::new(resumed),
        session_id: Mutex::new(session_id.clone()),
        reports,
        settings: Mutex::new(HashMap::new()),
        child: Mutex::new(None),
        restart_pending: AtomicBool::new(false),
        restarting: AtomicBool::new(false),
        upgrade_pending: AtomicBool::new(false),
        options: options.clone(),
        resume_at: Mutex::new(None),
        after_start: Mutex::new(Vec::new()),
    });
    println!("Claude Code runs here without a terminal; Netrunner Deck shows this pane as a chat.");
    println!("session {session_id}");
    for task in [keep_events_linked, keep_inbox_linked] {
        let host = Arc::clone(&host);
        std::thread::spawn(move || task(host));
    }
    {
        let host = Arc::clone(&host);
        std::thread::spawn(move || report_states(host, states));
    }
    // The pane shows as a Claude chat from the start, before the first turn.
    let _ = host.reports.send(Status::Idle);

    let mut pause = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let session_id = host
            .session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let resume_at = host
            .resume_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let session = match &resume_at {
            Some(at) => proto::Session::ResumeAt(&session_id, at),
            None if host.used.load(Ordering::Relaxed) => proto::Session::Resume(&session_id),
            None => proto::Session::New(&session_id),
        };
        if let Err(err) = run_claude(&host, session) {
            host.emit(proto::host_state(
                "exited",
                Some(&format!("could not run claude: {err}")),
            ));
        }
        if host.restarting.swap(false, Ordering::Relaxed) {
            pause = Duration::from_secs(1);
            continue;
        }
        if started.elapsed() > Duration::from_secs(60) {
            pause = Duration::from_secs(1);
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options() {
        assert_eq!(parse_options(&[]).unwrap(), Options::default());
        let o = parse_options(&args(&[
            "--resume",
            "abc",
            "--model",
            "opus",
            "--permission-mode",
            "plan",
        ]))
        .unwrap();
        assert_eq!(o.resume.as_deref(), Some("abc"));
        assert_eq!(o.model.as_deref(), Some("opus"));
        assert!(parse_options(&args(&["--resume"])).is_err());
        assert!(parse_options(&args(&["--permission-mode", "no such"])).is_err());
        assert!(parse_options(&args(&["--nope"])).is_err());
    }

    fn host(options: Options) -> Host {
        Host {
            pane_id: "p".into(),
            socket: "s".into(),
            epoch: "e".into(),
            stream: Mutex::new(Stream {
                seq: 0,
                sent: 0,
                backlog: Backlog::default(),
                tracker: Tracker::default(),
                out: None,
            }),
            stdin: Mutex::new(None),
            ops: AtomicU64::new(1),
            used: AtomicBool::new(false),
            session_id: Mutex::new("sid".into()),
            reports: mpsc::channel().0,
            settings: Mutex::new(HashMap::new()),
            child: Mutex::new(None),
            restart_pending: AtomicBool::new(false),
            restarting: AtomicBool::new(false),
            upgrade_pending: AtomicBool::new(false),
            options,
        }
    }

    #[test]
    fn a_restart_keeps_the_mode_and_model_set_in_the_chat() {
        let h = host(Options {
            permission_mode: Some("default".into()),
            ..Options::default()
        });
        assert_eq!(h.current_settings(), (None, Some("default".into())));
        // Claude started, then the chat switched to BYPASS and another model.
        h.lock().tracker.observe(&serde_json::json!({
            "type": "system", "subtype": "init", "model": "opus", "permissionMode": "default"
        }));
        h.lock().tracker.observe(&serde_json::json!({
            "type": "deck_settings", "model": "sonnet", "permission_mode": "bypassPermissions"
        }));
        assert_eq!(
            h.current_settings(),
            (Some("sonnet".into()), Some("bypassPermissions".into()))
        );
        let args = h.continue_args();
        assert!(args
            .windows(2)
            .any(|w| w == ["--permission-mode", "bypassPermissions"]));
    }
}
