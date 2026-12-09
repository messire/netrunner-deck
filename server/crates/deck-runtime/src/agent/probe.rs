//! Collecting the billing facts that are not in the session's stream: the
//! agent's environment, its settings files and `claude auth status`.
//! Only names and flags leave this module, never values.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::billing::{self, AuthStatus, BillingFacts, SessionFacts};

/// A settings file the agent may read, with how to name it in a reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFile {
    pub label: String,
    pub path: PathBuf,
    /// The global config (`.claude.json`), not a settings file.
    pub global: bool,
}

/// The files the agent reads for a session in `project`: user settings and
/// global config (in `CLAUDE_CONFIG_DIR` when set, else `~/.claude` and
/// `~/.claude.json`), project and local settings from `project` up to its
/// repository root, and the machine's managed settings.
pub fn config_files(home: &Path, config_dir: Option<&Path>, project: &Path) -> Vec<ConfigFile> {
    let mut out = Vec::new();
    let file = |label: &str, path: PathBuf, global: bool| ConfigFile {
        label: label.to_string(),
        path,
        global,
    };
    match config_dir {
        Some(dir) => {
            out.push(file("user settings", dir.join("settings.json"), false));
            out.push(file("agent config", dir.join(".claude.json"), true));
        }
        None => {
            out.push(file(
                "user settings",
                home.join(".claude").join("settings.json"),
                false,
            ));
            out.push(file("agent config", home.join(".claude.json"), true));
        }
    }
    let mut dir = Some(project);
    while let Some(d) = dir {
        out.push(file(
            "project settings",
            d.join(".claude").join("settings.json"),
            false,
        ));
        out.push(file(
            "local project settings",
            d.join(".claude").join("settings.local.json"),
            false,
        ));
        if d.join(".git").exists() || d == home {
            break;
        }
        dir = d.parent();
    }
    let managed: &[&str] = if cfg!(windows) {
        &[r"C:\Program Files\ClaudeCode\managed-settings.json"]
    } else if cfg!(target_os = "macos") {
        &["/Library/Application Support/ClaudeCode/managed-settings.json"]
    } else {
        &["/etc/claude-code/managed-settings.json"]
    };
    for path in managed {
        out.push(file("managed settings", PathBuf::from(path), false));
    }
    out
}

/// Conflicts found in these files. A file that exists but cannot be read
/// or parsed is itself a reason: its content is unknown.
pub fn config_conflicts(files: &[ConfigFile]) -> (Vec<String>, Vec<String>) {
    let mut conflicts = Vec::new();
    let mut unreadable = Vec::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f.path) else {
            if f.path.exists() {
                unreadable.push(format!("{} cannot be read", f.label));
            }
            continue;
        };
        let json: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                unreadable.push(format!("{} is not valid JSON", f.label));
                continue;
            }
        };
        if f.global {
            conflicts.extend(billing::global_config_conflicts(&json));
        } else {
            conflicts.extend(billing::settings_conflicts(&f.label, &json));
        }
    }
    (conflicts, unreadable)
}

/// Runs `<program> auth status` (JSON by default) with this environment;
/// it reads the local login only and makes no model request.
pub fn auth_status(
    program: &Path,
    env: &[(String, String)],
    env_remove: &[String],
    timeout: Duration,
) -> Result<AuthStatus, String> {
    let mut cmd = Command::new(program);
    cmd.args(["auth", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for name in env_remove {
        cmd.env_remove(name);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    // deck-server has no console: without this every probe would open a
    // console window of its own.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not run auth status: {e}"))?;
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("auth status did not answer in time".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let out = reader.join().unwrap_or_default();
    let text = String::from_utf8_lossy(&out);
    let json: Value = serde_json::from_str(text.trim())
        .map_err(|_| "auth status did not print JSON (agent too old?)".to_string())?;
    Ok(AuthStatus::parse(&json))
}

/// Where to look and with which environment, for [`gather`].
#[derive(Debug, Clone)]
pub struct ProbeInput {
    pub program: PathBuf,
    /// The environment the agent process gets.
    pub env: Vec<(String, String)>,
    pub home: PathBuf,
    pub project: PathBuf,
    pub timeout: Duration,
}

/// Every fact outside the stream, plus the stream's own.
pub fn gather(input: &ProbeInput, session: &SessionFacts) -> BillingFacts {
    let env_conflicts = billing::env_conflicts(input.env.iter().map(|(k, v)| (k, v)));
    let config_dir = input
        .env
        .iter()
        .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
        .map(|(_, v)| PathBuf::from(v));
    let files = config_files(&input.home, config_dir.as_deref(), &input.project);
    let (mut settings_conflicts, unreadable) = config_conflicts(&files);
    settings_conflicts.extend(unreadable);
    let (auth, auth_error) = match auth_status(&input.program, &input.env, &[], input.timeout) {
        Ok(a) => (Some(a), None),
        Err(e) => (None, Some(e)),
    };
    BillingFacts {
        env_conflicts,
        settings_conflicts,
        auth,
        auth_error,
        session: session.clone(),
        extra_usage_confirmed_for: None,
        expected_identity: None,
        standing: None,
        project_unknown: None,
        now_ms: crate::store::now_ms(),
    }
}

/// The agent program on `path` (a `PATH`-style list): `claude`, or on
/// Windows `claude.exe` / `claude.cmd` (an npm install).
pub fn find_program(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd", "claude"]
    } else {
        &["claude"]
    };
    std::env::split_paths(path)
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
}
