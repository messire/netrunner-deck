//! `deck.providers.*`: the providers of this machine, their accounts and sign-in (ADR 0018).
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.
//!
//! * `list` looks at the programs beside the answer: one that was not looked
//!   at yet has no `at_ms`. That starts the program, but never a turn. One
//!   that is switched off is not started.
//! * `set` is the user's own (`peer`): `<config>/providers.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use deck_agent::provider::catalog::{self, File, List, Set, Shown};
use deck_agent::provider::{Able, Ask, Billing, Probe, ProbeEnv, Ran, CLAUDE, CODEX, GEMINI};
use serde_json::Value;

use super::opt_in::{unknown, Refused};

/// So long what a look found is good for.
const FRESH_MS: u64 = 10 * 60 * 1000;

struct Looked {
    probes: BTreeMap<String, Probe>,
    /// Being looked at now.
    at_it: BTreeSet<String>,
}

fn looked() -> MutexGuard<'static, Looked> {
    static LOOKED: Mutex<Looked> = Mutex::new(Looked {
        probes: BTreeMap::new(),
        at_it: BTreeSet::new(),
    });
    LOOKED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    let config = crate::config::config_dir();
    let file = match method {
        "list" => File::load(&config),
        "set" => {
            let wrong = |e: String| ("invalid_params", e);
            let set: Set =
                serde_json::from_value(params.clone()).map_err(|e| wrong(e.to_string()))?;
            let file = File::set(&config, &set).map_err(wrong)?;
            // Another program may answer now.
            looked().probes.remove(&set.provider);
            file
        }
        "accounts" | "signin.start" | "signin.status" | "signin.cancel" | "signout" => {
            return super::accounts::provider_method(method, params);
        }
        _ => return Err(unknown("deck.providers.", method)),
    };
    let providers = file.known().into_iter().map(|id| shown(&file, id));
    let list = List {
        providers: providers.collect(),
    };
    serde_json::to_value(list).map_err(|e| ("failed", e.to_string()))
}

fn shown(file: &File, id: &str) -> Shown {
    let mut all = looked();
    let known = all.probes.get(id).cloned();
    let now = deck_accounts::now_ms();
    let fresh = known.as_ref().is_some_and(|p| now < p.at_ms + FRESH_MS);
    if file.enabled(id) && !fresh && catalog::adapter(id).is_some() && all.at_it.insert(id.into()) {
        let program = file.providers.get(id).and_then(|e| e.program.clone());
        let name = id.to_string();
        let looks = crate::thread_spawn::spawn_named("deck-provider-look", move || {
            let probe = look(&name, program);
            let mut all = looked();
            all.at_it.remove(&name);
            if let Some(probe) = probe {
                let what = |p: &Probe| Probe {
                    at_ms: 0,
                    ..p.clone()
                };
                let now = what(&probe);
                // A task that found no provider meanwhile waits for one.
                if all.probes.insert(name, probe).as_ref().map(what) != Some(now) {
                    super::task::NEWS.store(true, Ordering::Relaxed);
                }
            }
        });
        if looks.is_err() {
            all.at_it.remove(id);
        }
    }
    drop(all);
    let mut shown = file.shown(id, known.as_ref());
    // Who is signed in and who pays is the accounts' to say; the login the
    // program named itself may be one of before.
    if id == CLAUDE && known.is_some() && super::accounts::login_email().is_some() {
        shown.signed_in = Able::Yes;
        shown.billing = Billing::Confirmed;
        shown.billing_why = Some("extra usage: not known".into());
    }
    shown
}

fn look(id: &str, program: Option<PathBuf>) -> Option<Probe> {
    // Those whose accounts are kept here: a look at each of them.
    if let Some(name) = [(CODEX, "codex"), (GEMINI, "agy")]
        .iter()
        .find_map(|(p, name)| (*p == id).then_some(name))
    {
        let program = program.unwrap_or_else(|| super::accounts::program(id, name));
        let run = |ask: &Ask, home: Option<&std::path::Path>| ran(&program, ask, home);
        return super::accounts::look(id, &program, &run);
    }
    let program = program.unwrap_or_else(|| match id {
        CLAUDE => super::ask::claude().unwrap_or(CLAUDE).into(),
        other => other.into(),
    });
    let run = |ask: &Ask| ran(&program, ask, None);
    Some(catalog::adapter(id)?.probe(&ProbeEnv {
        program: program.clone(),
        home: None,
        now_ms: deck_accounts::now_ms(),
        run: &run,
    }))
}

/// Runs the program for one look, and ends it with all it started. `home`: the
/// folder with the login it is to use.
fn ran(
    program: &std::path::Path,
    ask: &Ask,
    home: Option<&std::path::Path>,
) -> Result<Ran, String> {
    let until = Instant::now() + Duration::from_millis(ask.within_ms);
    let mut command = crate::noninteractive_process::command(program);
    command
        .args(&ask.args)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove(crate::HERDR_ENV_VAR)
        .env_remove(crate::integration::HERDR_PANE_ID_ENV_VAR);
    for var in deck_agent::meter::PROVIDER_ENV {
        command.env_remove(var);
    }
    if let Some(home) = home {
        command.env("CODEX_HOME", home);
    }
    crate::platform::configure_status_command(&mut command);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let mut tree = crate::platform::StatusCommandGuard::for_child(&child).map_err(|e| {
        let _ = child.kill();
        let _ = child.wait();
        e.to_string()
    })?;
    let (mut stdin, stdout, mut stderr) = (
        child.stdin.take().expect("piped"),
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let (said, errors) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        let _ = said.send(text);
    });
    // (A few short lines: they fit the pipe.)
    for line in &ask.lines {
        let _ = writeln!(stdin, "{line}");
    }
    let _ = stdin.flush();
    let mut stdin = Some(stdin);
    if ask.lines.is_empty() {
        stdin = None;
    }
    let (mut out, mut lines, mut late) = (String::new(), 0, false);
    loop {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                out.push_str(&line);
                out.push('\n');
                lines += usize::from(line.starts_with('{'));
                if ask.until > 0 && lines >= ask.until {
                    stdin = None;
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                late = true;
                break;
            }
        }
    }
    drop(stdin);
    let ends = Instant::now() + Duration::from_secs(1);
    let mut code = None;
    while !late && code.is_none() && Instant::now() < ends {
        code = child.try_wait().ok().flatten().and_then(|s| s.code());
        std::thread::sleep(Duration::from_millis(20));
    }
    tree.terminate();
    let _ = child.kill();
    let _ = child.wait();
    if late {
        return Err("no answer in time".into());
    }
    Ok(Ran {
        code,
        out,
        err: errors
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_default(),
    })
}
