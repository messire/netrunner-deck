//! Work Deck asks this machine to do on its own disk (clone, GitHub sign-in,
//! COPY TO / MOVE TO): `deck_accounts::machine`, the same code Deck's bridge
//! answers on its `deck:machine` channel. deck-server answers it on its API
//! too, for a Deck that asks the server directly, plus `deck.server.info`.
//!
//! Answered on the API thread before the typed request is parsed, like
//! `deck.accounts.*`; everything long runs as a job on its own thread.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

/// How this server restarts itself: the same step a self-update ends with.
type Restart = fn(&Path) -> Result<(), String>;

struct Running {
    exe: PathBuf,
    restart: Restart,
    started_ms: u64,
}

static RUNNING: OnceLock<Running> = OnceLock::new();
static RESTART: Mutex<RestartState> = Mutex::new(RestartState {
    going: false,
    error: None,
});

struct RestartState {
    going: bool,
    error: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Called once when deck-server starts: what `deck.server.restart` runs.
pub(crate) fn set_running(exe: PathBuf, restart: Restart) {
    let _ = RUNNING.set(Running {
        exe,
        restart,
        started_ms: now_ms(),
    });
}

/// The harness changed after the server started: its sessions still run the old one.
fn pending(changed_ms: u64, started_ms: u64) -> bool {
    changed_ms > started_ms
}

/// `deck.server.restart`: the reply goes out first, then every agent is asked
/// to start `claude` again on its conversation (a busy one once its turn is
/// over) and the server restarts the way it does after a self-update.
fn restart() -> Result<Value, String> {
    let run = RUNNING.get().ok_or("this server cannot restart itself")?;
    {
        let mut state = RESTART.lock().unwrap_or_else(PoisonError::into_inner);
        if state.going {
            return Ok(json!({ "started_ms": run.started_ms }));
        }
        *state = RestartState {
            going: true,
            error: None,
        };
    }
    let done = |result: Result<(), String>| {
        let mut state = RESTART.lock().unwrap_or_else(PoisonError::into_inner);
        state.going = false;
        if let Err(err) = result {
            tracing::warn!(%err, "deck-server restart failed");
            state.error = Some(err);
        }
    };
    let spawned = std::thread::Builder::new()
        .name("deck-server-restart".into())
        .spawn(move || {
            crate::api::agent::restart_all();
            // The reply and the agents' lines are on their way.
            std::thread::sleep(Duration::from_millis(700));
            done((run.restart)(&run.exe));
        });
    if let Err(err) = spawned {
        let err = format!("cannot start the restart: {err}");
        done(Err(err.clone()));
        return Err(err);
    }
    Ok(json!({ "started_ms": run.started_ms }))
}

/// `deck.server.info` → `{version, commit, updates, os, started_ms,
/// can_restart, restart_pending, restart_error}`: this build, whether it
/// keeps itself up to date (a local build without a commit does not), and
/// whether its sessions wait for a restart to see a synced harness.
fn server_info() -> Value {
    let run = RUNNING.get();
    let changed = deck_accounts::harness_sync::changed_here_ms();
    let error = RESTART
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .error
        .clone();
    let commit = option_env!("HERDR_BUILD_COMMIT")
        .map(str::trim)
        .filter(|c| !c.is_empty());
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "commit": commit,
        "updates": commit.is_some(),
        "os": std::env::consts::OS,
        "started_ms": run.map(|r| r.started_ms),
        "can_restart": run.is_some(),
        "restart_pending": run.is_some_and(|r| pending(changed, r.started_ms)),
        "restart_error": error,
    })
}

/// The reply line for a `deck.git.*`, `deck.github.*`, `deck.transfer.*`,
/// `deck.secrets.*`, `deck.harness.*`, `deck.uplink.*`, `deck.archive.*`,
/// `deck.server.info` or `deck.server.restart` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if line.contains("deck.server.") {
        let request: Value = serde_json::from_str(line).ok()?;
        let result = match request.get("method")?.as_str()? {
            "deck.server.info" => Some(Ok(server_info())),
            "deck.server.restart" => Some(restart()),
            _ => None,
        };
        if let Some(result) = result {
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            return Some(
                match result {
                    Ok(r) => json!({ "id": id, "result": r }),
                    Err(e) => {
                        json!({ "id": id, "error": { "code": "restart_failed", "message": e } })
                    }
                }
                .to_string(),
            );
        }
    }
    if !(line.contains("deck.git.")
        || line.contains("deck.github.")
        || line.contains("deck.transfer.")
        || line.contains("deck.secrets.")
        || line.contains("deck.harness.")
        || line.contains("deck.uplink.")
        || line.contains("deck.archive."))
    {
        return None;
    }
    deck_accounts::machine::handle(line)
}
