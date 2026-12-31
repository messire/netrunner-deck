//! `deck-server`: the headless Herdr server alone, for Netrunner Deck.
//!
//! Derived from Herdr (Apache-2.0, see LICENSE and NOTICE). It is the same
//! server and JSON API as `herdr server` (same PROTOCOL_VERSION), built
//! without the TUI client, the CLI and the self-updater, and it keeps its own
//! config/state/session/socket directories (`deck-server`, `deck-server-dev`
//! for debug builds) so it can run next to a Herdr install.
//!
//! Usage (like Herdr, the server runs in the background with no window):
//!
//! * `deck-server [--session NAME]` starts the server detached if it is not
//!   running and returns once its API answers;
//! * `deck-server stop [--session NAME]` stops it (`server.stop`);
//! * `deck-server status [--session NAME]` says whether it runs;
//! * `deck-server update [--check]` installs what the channel offers, unless the
//!   server that runs would lose something by it (`--check`: only says so);
//! * `deck-server --foreground [--session NAME]` runs it in this console
//!   (debugging; this is also what the detached process runs);
//! * `deck-server agent [--resume ID]` runs Claude Code headless in a pane
//!   (every pane of the server runs it instead of a shell; Deck shows it as a
//!   chat, see `deck_server/agent_host.rs`);
//! * `deck-server work ...` (in an agent's shell) opens other sessions on
//!   the pane's own server and works with them (`deck_server/work.rs`);
//! * `deck-server task|role|harness ...` (in an agent's shell): tasks that
//!   outlive a session, roles, the harness index (ADR 0018), off by default;
//! * `deck-server usage [--days N] [--by WHAT] [--json]` says what Claude
//!   spent on this node (`deck_server/usage.rs`);
//! * `deck-server bridge` carries Deck's API connections over stdin/stdout
//!   (Deck runs it through `ssh` to reach a server on this machine).

// Modules shared with `herdr` carry code (and re-exports) only its TUI/CLI uses.
#![allow(dead_code, unused_imports)]
// No console window on Windows: started at sign-in or by the installer it
// must not flash one. Typed in a terminal it attaches to that terminal.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io;

pub(crate) const HERDR_ENV_VAR: &str = "HERDR_ENV";
pub(crate) const HERDR_ENV_VALUE: &str = "1";

#[path = "deck_server/agent_host.rs"]
mod agent_host;
pub(crate) use agent_host::{ice_settings_file, new_session_id};
mod agent_resume;
mod agent_view_eval;
mod api;
mod app;
#[path = "deck_server/bridge.rs"]
mod bridge;
mod build_info;
#[path = "deck_server/cli.rs"]
mod cli;
#[path = "deck_server/client.rs"]
mod client;
mod config;
#[path = "deck_server/construct.rs"]
mod construct;
mod copy_mode;
mod detect;
mod events;
#[path = "deck_server/guard_hook.rs"]
mod guard_hook;
use ghostty_vt as ghostty;
mod handoff_runtime;
#[path = "deck_server/harness.rs"]
mod harness;
mod input;
mod integration;
mod ipc;
mod kitty_graphics;
mod layout;
mod logging;
mod metadata_tokens;
mod noninteractive_process;
mod pane;
use ghostty_vt::pane_graphics_files;
mod persist;
mod platform;
mod plugin_command;
mod plugin_installations;
mod plugin_paths;
mod popup_size;
mod product_announcements;
mod protocol;
mod pty;
mod raw_input;
mod release_notes;
mod render_prof;
mod render_signal;
#[path = "deck_server/role.rs"]
mod role;
mod selection;
#[path = "deck_server/self_update.rs"]
mod self_update;
mod server;
mod session;
mod sound;
#[path = "deck_server/task.rs"]
mod task;
mod terminal;
mod terminal_notify;
mod terminal_theme;
mod thread_spawn;
mod ui;
#[path = "deck_server/update.rs"]
mod update;
#[path = "deck_server/usage.rs"]
mod usage;
#[path = "deck_server/work.rs"]
mod work;
mod workspace;
mod worktree;

/// Config, state, sessions and the API/client sockets live under this name.
const APP_DIR_NAME: &str = if cfg!(debug_assertions) {
    "deck-server-dev"
} else {
    "deck-server"
};

/// Herdr variables a parent Herdr pane exports. Inherited, they would point
/// this server at Herdr's own sockets, config or session.
const INHERITED_HERDR_VARS: &[&str] = &[
    api::SOCKET_PATH_ENV_VAR,
    server::socket_paths::CLIENT_SOCKET_PATH_ENV_VAR,
    config::CONFIG_PATH_ENV_VAR,
    session::SESSION_ENV_VAR,
    HERDR_ENV_VAR,
];

const USAGE: &str =
    "usage: deck-server [start|stop|status|update|bridge|agent|work|construct|task|role|harness|usage] [--session NAME] [--foreground]";

/// What the command line asks for, after `--session` was taken out.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    /// Internal (Windows self-update): wait for the old server to stop, then
    /// start this binary in its place.
    Respawn,
    Start,
    Foreground,
    Stop,
    Status,
    Update,
    /// Only look whether an update would lose something: exit 0, or 3 with the reasons.
    /// The Windows installer asks this before it stops an older server.
    UpdateCheck,
}

fn action_of(rest: &[String]) -> Result<Action, String> {
    let foreground = rest.iter().any(|a| a == "--foreground");
    let words: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--foreground")
        .collect();
    match (words.as_slice(), foreground) {
        ([] | ["start"], false) => Ok(Action::Start),
        ([] | ["start"], true) => Ok(Action::Foreground),
        (["stop"], false) => Ok(Action::Stop),
        (["status"], false) => Ok(Action::Status),
        (["update"], false) => Ok(Action::Update),
        (["update", "--check"], false) => Ok(Action::UpdateCheck),
        (["__respawn"], false) => Ok(Action::Respawn),
        _ => Err(USAGE.to_string()),
    }
}

/// One JSON request to the running server's API; `None` when nothing answers.
fn request(method: &str) -> Option<String> {
    send_line(&format!(
        r#"{{"id":"deck-server","method":"{method}","params":{{}}}}"#
    ))
}

#[cfg(windows)]
fn connect() -> io::Result<std::fs::File> {
    bridge::open_pipe(&api::socket_path().display().to_string())
}

#[cfg(not(windows))]
fn connect() -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(api::socket_path())
}

/// One request line to the API socket; the reply line, or `None`.
fn send_line(line: &str) -> Option<String> {
    use std::io::{BufRead, BufReader, Write};
    let stream = connect().ok()?;
    let mut writer = stream.try_clone().ok()?;
    writeln!(writer, "{line}").ok()?;
    writer.flush().ok()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    Some(line)
}

/// It took the line, or may have, and said nothing in time.
struct Silent;

/// [`send_line`] for one that cannot wait. `Ok(None)`: there is no server.
fn send_line_within(line: &str, within: std::time::Duration) -> Result<Option<String>, Silent> {
    let (tell, told) = std::sync::mpsc::channel();
    let line = line.to_string();
    std::thread::spawn(move || tell.send(send_line(&line)));
    told.recv_timeout(within).map_err(|_| Silent)
}

fn running() -> bool {
    request("ping").is_some_and(|reply| reply.contains("\"result\""))
}

/// Start `deck-server --foreground` detached (no console, outlives this
/// process), the way `herdr` starts its server, and wait until it answers.
fn start_detached(session: Option<&str>) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let mut command = std::process::Command::new(exe);
    command
        .arg("--foreground")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(name) = session {
        command.args(["--session", name]);
    }
    platform::detach_server_daemon_command(&mut command);
    let pid = platform::launch_server_daemon_command(&mut command)?;
    for _ in 0..100 {
        if running() {
            println!(
                "deck-server started (pid {pid}) at {}",
                api::socket_path().display()
            );
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(io::Error::other(format!(
        "deck-server (pid {pid}) did not answer at {} within 10 s",
        api::socket_path().display()
    )))
}

/// Every pane of this server runs `<this executable> agent` (Claude Code
/// headless, shown by Deck as a chat), never a shell.
fn panes_run_agents() {
    match std::env::current_exe() {
        Ok(exe) => pane::set_agent_pane_program(exe),
        Err(err) => tracing::warn!(%err, "no executable path: panes fall back to a shell"),
    }
}

/// Background update check of a running server, and what Deck may ask of it:
/// a restart (`deck.server.restart`: the same handoff, to the same binary)
/// and the update (`deck.server.update.install`).
fn start_self_update() {
    match std::env::current_exe() {
        Ok(exe) => {
            IS_SERVER.store(true, std::sync::atomic::Ordering::Relaxed);
            api::machine::set_running(exe, handoff);
            self_update::spawn_background()
        }
        Err(err) => tracing::warn!(%err, "self-update off: no executable path"),
    }
}

/// After the binary was replaced: hand over live (Unix) or restart on it
/// (Windows).
fn handoff(exe: &std::path::Path) -> Result<(), String> {
    rest_bots();
    let done = if cfg!(windows) {
        restart_on(exe)
    } else {
        live_handoff(exe)
    };
    if done.is_err() {
        // This server stays.
        let _ = request("deck.construct.update.cancel");
    }
    done
}

/// The bots start nothing new, and what runs has a minute to come to its end:
/// a write that is cut would have to be looked up afterwards. By the socket,
/// because `deck-server update` may do it for a server that cannot itself.
fn rest_bots() {
    let line = r#"{"id":"deck-server:update","method":"deck.construct.update.drain","params":{"wait_s":60}}"#;
    let left = send_line(line).and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok());
    let left = left.and_then(|r| r.pointer("/result/running")?.as_array().cloned());
    if let Some(left) = left.filter(|l| !l.is_empty()) {
        tracing::info!(?left, "bots that are cut by the update");
    }
}

/// This process is the server, not a command beside it.
static IS_SERVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The process `__respawn` waits for, if the old server started it itself.
/// (Not an argument: a build that does not know it would refuse to start.)
const RESPAWN_AFTER: &str = "DECK_RESPAWN_AFTER";
/// So long a server may take to stop: its agents leave what they have first
/// (`api::agent::leave`), and then its panes end.
const STOP_WITHIN: std::time::Duration = std::time::Duration::from_secs(85);
/// After that `__respawn` no longer waits for a server that does not answer.
const RESPAWN_WITHIN: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Windows: a detached `<exe> __respawn` waits until this server is gone and
/// starts the new binary windowless; this server then stops (its panes come
/// back from the session snapshot).
fn restart_on(exe: &std::path::Path) -> Result<(), String> {
    if !running() {
        return Ok(());
    }
    let mut command = std::process::Command::new(exe);
    command
        .arg("__respawn")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(name) = session::active_name() {
        command.args(["--session", &name]);
    }
    if IS_SERVER.load(std::sync::atomic::Ordering::Relaxed) {
        command.env(RESPAWN_AFTER, std::process::id().to_string());
    }
    platform::detach_server_daemon_command(&mut command);
    platform::launch_server_daemon_command(&mut command)
        .map_err(|e| format!("cannot start the new deck-server: {e}"))?;
    let _ = request("server.stop");
    Ok(())
}

/// `__respawn`: wait for the old server to stop, then start this binary
/// detached in its place.
fn respawn(session: Option<&str>) -> io::Result<()> {
    let old = std::env::var(RESPAWN_AFTER)
        .ok()
        .and_then(|p| p.parse().ok());
    // The server started now is none the next one waits for.
    std::env::remove_var(RESPAWN_AFTER);
    // Of two processes with one pid the server is the one from before this.
    let own = platform::process_start_token(std::process::id());
    let old = old.and_then(|pid: u32| {
        let started = platform::process_start_token(pid)?;
        (Some(started) < own).then_some((pid, started))
    });
    let runs = || {
        old.is_some_and(|(pid, started)| {
            platform::process_start_token(pid) == Some(started) && platform::process_exists(pid)
        })
    };
    let begun = std::time::Instant::now();
    loop {
        let answers = running();
        let late = begun.elapsed() >= RESPAWN_WITHIN;
        if !answers && (late || !runs()) {
            return start_detached(session);
        }
        if late {
            return Err(io::Error::other("the old deck-server did not stop"));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Ask the running server to hand its panes over to the binary at `exe`.
fn live_handoff(exe: &std::path::Path) -> Result<(), String> {
    let line = serde_json::json!({
        "id": "deck-server:update",
        "method": "server.live_handoff",
        "params": { "import_exe": exe },
    })
    .to_string();
    match send_line(&line) {
        Some(reply) if reply.contains("\"result\"") => Ok(()),
        Some(reply) => Err(format!("live handoff refused: {}", reply.trim())),
        // Nothing running: the new binary is simply used on the next start.
        None => Ok(()),
    }
}

/// The running server updates itself, and this process only watches: the
/// session that asked may be gone long before the bots have come to rest.
/// `None`: no server runs, or none that can.
fn update_by_server() -> Option<Result<String, String>> {
    let ask = |method: &str| -> Option<serde_json::Value> {
        serde_json::from_str(&request(method)?).ok()
    };
    let was = ask("deck.server.info")?["result"].take();
    if was["updates"] != true || !was["started_ms"].is_u64() {
        return None;
    }
    let reply = ask("deck.server.update.install")?;
    if let Some(why) = reply["error"]["message"].as_str() {
        return Some(Err(why.to_string()));
    }
    let (mut silent, mut bots) = (0, None);
    // Neither at work nor through for so long: nobody comes any more.
    while silent < 240 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let now = ask("deck.server.info").map(|mut r| r["result"].take());
        let Some(now) = now.filter(|n| n["started_ms"].is_u64()) else {
            silent += 1;
            continue;
        };
        bots = self_update::bots_said(&now["update"]).or(bots);
        if let Some(done) = self_update::watched(&was, &now) {
            let more = bots.map(|b| format!("\n{b}")).unwrap_or_default();
            return Some(done.map(|said| said + &more));
        }
        silent = if now["update"]["installing"] == true {
            0
        } else {
            silent + 1
        };
    }
    Some(Err(
        "the new deck-server did not answer within 2 minutes".into()
    ))
}

/// Whether the server that runs loses nothing by an update; it may be an older
/// build than this one (`deck_accounts::update_guard`). Fine when none runs.
fn look_before_update() -> Result<(), deck_accounts::update_guard::Postponed> {
    let ask = |method: &str, params: serde_json::Value| -> Result<Option<_>, String> {
        let line =
            serde_json::json!({ "id": "deck-server:update", "method": method, "params": params });
        let within = std::time::Duration::from_secs(15);
        let reply = send_line_within(&line.to_string(), within)
            .map_err(|Silent| format!("{method}: no answer within {} s", within.as_secs()))?;
        let Some(reply) = reply else {
            return Ok(None);
        };
        let mut reply: serde_json::Value =
            serde_json::from_str(&reply).map_err(|e| format!("{method}: {e}"))?;
        match reply["error"]["message"].as_str() {
            Some(why) => Err(why.to_string()),
            None => Ok(Some(reply["result"].take())),
        }
    };
    if matches!(ask("ping", serde_json::json!({})), Ok(None)) {
        use io::ErrorKind::{ConnectionRefused, NotFound};
        // Nobody listens. (One that is busy, not ours to open or hangs up still runs.)
        if connect().is_err_and(|e| matches!(e.kind(), NotFound | ConnectionRefused)) {
            return Ok(());
        }
    }
    deck_accounts::update_guard::look(|method, params| {
        ask(method, params)?.ok_or_else(|| format!("{method}: the server hung up"))
    })
}

/// `deck-server update`: install what the channel offers and hand off.
fn update_now() -> io::Result<()> {
    look_before_update().map_err(|no| io::Error::other(no.words()))?;
    if let Some(done) = update_by_server() {
        println!("{}", done.map_err(io::Error::other)?);
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    match self_update::install(&exe, &handoff) {
        Ok(self_update::Outcome::UpToDate(c)) => println!("deck-server is up to date ({c})"),
        Ok(self_update::Outcome::Updated { from, to }) => {
            println!("deck-server updated {from} -> {to}");
            if let Some(bots) = self_update::bots_said(&self_update::status()) {
                println!("{bots}");
            }
        }
        Err(err) => return Err(io::Error::other(err)),
    }
    Ok(())
}

/// The `--session` value, if given (for passing it on to the detached server).
fn session_arg(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--session")
        .map(|w| w[1].as_str())
}

/// Agent hooks in deck-server panes run `$HERDR_BIN_PATH pane report-agent-session ...`
/// (and the other report leaves), with `HERDR_SOCKET_PATH` set to this server.
/// Forward those to the API like `herdr` does; `None` = not a hook call.
fn hook_call(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some("pane") {
        return None;
    }
    let leaf = args.get(2)?;
    let request = match cli::pane::hook_request(leaf, args.get(3..).unwrap_or_default())? {
        Ok(request) => request,
        Err(err) => {
            eprintln!("deck-server pane {leaf}: {err}");
            return Some(2);
        }
    };
    let Ok(line) = serde_json::to_string(&request) else {
        return Some(1);
    };
    match send_line(&line) {
        Some(reply) if reply.contains("\"result\"") => Some(0),
        Some(reply) => {
            eprintln!("deck-server pane {leaf}: {}", reply.trim());
            Some(1)
        }
        None => {
            eprintln!(
                "deck-server pane {leaf}: server not reachable at {}",
                api::socket_path().display()
            );
            Some(1)
        }
    }
}

/// Raise the open-files limit to the hard limit (often 1024 soft): a
/// bridge or server with many channels and agents must not run out.
fn raise_open_files_limit() {
    #[cfg(unix)]
    // SAFETY: plain getrlimit/setrlimit on a local struct.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 && limit.rlim_cur < limit.rlim_max
        {
            limit.rlim_cur = limit.rlim_max;
            let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

/// Windows: a GUI-subsystem program has no console; typed in a terminal (no
/// standard handles given) it writes to that terminal's.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    // SAFETY: plain Win32 calls; both fail harmlessly.
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() -> io::Result<()> {
    #[cfg(windows)]
    attach_parent_console();
    raise_open_files_limit();
    // Before the env is cleaned: a hook call targets the server in HERDR_SOCKET_PATH.
    let raw: Vec<String> = std::env::args().collect();
    deck_accounts::machine::ask_first(api::policy::may_leave);
    if let Some(code) = hook_call(&raw) {
        std::process::exit(code);
    }
    // `deck-server agent` in a pane: Claude Code without a terminal. Before
    // the env is cleaned, it talks to the server in HERDR_SOCKET_PATH.
    if raw.get(1).map(String::as_str) == Some("agent") {
        // (The policy, the providers and the accounts are read there.)
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(agent_host::run(&raw[2..]));
    }
    // `deck-server guard`: the PreToolUse hook of a headless `claude` (ICE).
    if raw.get(1).map(String::as_str) == Some("guard") && raw.len() == 2 {
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(guard_hook::run());
    }
    // `deck-server work ...` in an agent's shell: its own pane's server.
    if raw.get(1).map(String::as_str) == Some("work") {
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(work::run(&raw[2..]));
    }
    // `deck-server construct ...`: the same, for this node's bots (ADR 0013).
    if raw.get(1).map(String::as_str) == Some("construct") {
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(construct::run(&raw[2..]));
    }
    // The stand-in for a server in a comparison of a bot (#229), started by Claude Code.
    if raw.get(1).map(String::as_str) == Some(api::compare::STAND_IN) {
        std::process::exit(api::compare::stands_in(&raw[2..]));
    }
    // `deck-server usage ...`: what Claude spent on this node (ADR 0019).
    if raw.get(1).map(String::as_str) == Some("usage") {
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(usage::run(&raw[2..]));
    }
    // Tasks, roles and the harness index (ADR 0018), in an agent's shell.
    let asked = match raw.get(1).map(String::as_str) {
        Some("task") => Some(task::run as fn(&[String]) -> i32),
        Some("role") => Some(role::run as fn(&[String]) -> i32),
        Some("harness") => Some(harness::run as fn(&[String]) -> i32),
        _ => None,
    };
    if let Some(run) = asked {
        config::set_app_dir_name(APP_DIR_NAME);
        std::process::exit(run(&raw[2..]));
    }
    // `ssh host deck-server bridge` (Deck): no server state, only sockets.
    if raw.get(1).map(String::as_str) == Some("bridge") && raw.len() == 2 {
        return bridge::run();
    }
    // A live handoff (self-update) starts the new binary as
    // `deck-server server --handoff-import SOCKET TOKEN`, with the session in its env.
    if raw.get(1).map(String::as_str) == Some("server")
        && raw.get(2).map(String::as_str) == Some("--handoff-import")
    {
        config::set_app_dir_name(APP_DIR_NAME);
        panes_run_agents();
        start_self_update();
        api::accounts::start_auto_switch();
        // (First: the bots tell it what an earlier life left.)
        api::usage::start();
        api::construct::start();
        let result = server::headless::run_server();
        api::construct::stop();
        api::usage::stop();
        return result;
    }
    for var in INHERITED_HERDR_VARS {
        std::env::remove_var(var);
    }
    config::set_app_dir_name(APP_DIR_NAME);
    let args: Vec<String> = std::env::args().collect();
    if args
        .iter()
        .skip(1)
        .any(|a| a == "--help" || a == "-h" || a == "--version" || a == "-V")
    {
        println!(
            "deck-server {} {} (herdr protocol {})\n{USAGE}\napi socket: {}",
            env!("CARGO_PKG_VERSION"),
            option_env!("HERDR_BUILD_COMMIT").unwrap_or("local"),
            protocol::PROTOCOL_VERSION,
            api::socket_path().display()
        );
        return Ok(());
    }
    // `--session NAME` selects `sessions/NAME` under the app dir, as in Herdr.
    let rest = match session::configure_from_args(&args) {
        Ok(cleaned) => cleaned,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(2);
        }
    };
    let action = match action_of(rest.get(1..).unwrap_or_default()) {
        Ok(action) => action,
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    };
    let socket = api::socket_path();
    match action {
        Action::Foreground => {
            panes_run_agents();
            start_self_update();
            api::accounts::start_auto_switch();
            // (First: the bots tell it what an earlier life left.)
            api::usage::start();
            api::construct::start();
            let result = server::headless::run_server();
            api::construct::stop();
            api::usage::stop();
            result
        }
        Action::Update => update_now(),
        Action::UpdateCheck => {
            if let Err(no) = look_before_update() {
                println!("{}", no.words());
                std::process::exit(3);
            }
            println!("an update loses nothing here");
            Ok(())
        }
        Action::Respawn => respawn(session_arg(&args)),
        Action::Start if running() => {
            println!("deck-server is already running at {}", socket.display());
            Ok(())
        }
        Action::Start => start_detached(session_arg(&args)),
        Action::Status => {
            if running() {
                println!("running at {}", socket.display());
            } else {
                println!("not running ({})", socket.display());
                std::process::exit(1);
            }
            Ok(())
        }
        Action::Stop => {
            if !running() {
                println!("deck-server is not running ({})", socket.display());
                return Ok(());
            }
            let _ = request("server.stop");
            let begun = std::time::Instant::now();
            while begun.elapsed() < STOP_WITHIN {
                if !running() {
                    println!("deck-server stopped");
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(io::Error::other(format!(
                "deck-server did not stop within {} s",
                STOP_WITHIN.as_secs()
            )))
        }
    }
}
