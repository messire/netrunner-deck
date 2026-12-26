//! deck-server keeps an eye on its own updates and installs them when asked,
//! on Linux/macOS nodes and on Windows.
//!
//! A background thread of the running server reads the manifest of its release
//! channel every few minutes. Nothing installs by itself: what it found is
//! part of `deck.server.info`, so every linked Deck can offer it, and
//! `deck.server.update.install` (or `deck-server update`) applies it.
//!
//! A channel is a `deck-server.json` (the commit the binaries were built from,
//! the release it belongs to, and a URL and SHA-256 per CPU architecture) that
//! release.yml attaches to GitHub releases: Stable is the latest release,
//! Preview the newest one, pre-releases included (the rolling `preview`
//! release points at it). Stable offers whatever the latest release is, also
//! when it is older than this build: that is the way back from Preview.
//!
//! To install, the new binary is downloaded, checked, put in place of the running
//! one and the server live-hands its panes over to it (`server.live_handoff`):
//! agents keep running, clients reconnect. On Windows, where a running
//! program cannot be replaced and there is no live handoff, the running
//! binary is moved aside (`deck-server.old.exe`), the new one put in its
//! place, and the server restarts on it without a window; its panes come
//! back from the session snapshot and resume their conversations.
//!
//! `update.json` in the app config dir (`~/.config/deck-server`) holds the
//! channel and the release this build came with; optional by hand:
//! `{"enabled": true, "source": "https://… or /local/dir", "interval_minutes": 5}`
//! (`source` replaces the channels).
//! Builds without `HERDR_BUILD_COMMIT` (local `cargo build`) never update.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use deck_constructs::release::{self, is_older, Ready, Target};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

const STABLE: &str = "https://github.com/messire/netrunner-deck/releases/latest/download";
const PREVIEW: &str = "https://github.com/messire/netrunner-deck/releases/download/preview";
const MANIFEST: &str = "deck-server.json";
const SETTINGS: &str = "update.json";
/// Not a failure: what `status` says when there was nothing to install.
const UP_TO_DATE: &str = "already on the channel's release";
const FIRST_CHECK: Duration = Duration::from_secs(60);
const DEFAULT_INTERVAL_MINUTES: u64 = 5;
/// Seconds for a manifest: a check reads up to two and must answer within Deck's 15 s.
const MANIFEST_SECS: u32 = 6;
const BINARY_SECS: u32 = 300;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Preview,
}

/// The release a build belongs to; the binary itself only knows its commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Release {
    commit: String,
    version: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interval_minutes: Option<u64>,
    channel: Channel,
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<Release>,
}

impl Settings {
    fn path() -> PathBuf {
        crate::config::config_dir().join(SETTINGS)
    }

    fn load() -> Self {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                warn!(path = %path.display(), %err, "ignoring unreadable update settings");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path();
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let staged = path.with_extension("json.new");
        std::fs::create_dir_all(crate::config::config_dir())
            .and_then(|()| std::fs::write(&staged, text))
            .and_then(|()| std::fs::rename(&staged, &path))
            .map_err(|e| format!("write {}: {e}", path.display()))
    }

    /// Where the channel's manifest is, best first. Before the first
    /// pre-release there is no `preview`, and Preview is what Stable is.
    fn sources(&self) -> Vec<&str> {
        match (&self.source, self.channel) {
            (Some(own), _) => vec![own],
            (None, Channel::Stable) => vec![STABLE],
            (None, Channel::Preview) => vec![PREVIEW, STABLE],
        }
    }

    fn interval(&self) -> Duration {
        let minutes = self
            .interval_minutes
            .unwrap_or(DEFAULT_INTERVAL_MINUTES)
            .max(1);
        Duration::from_secs(minutes * 60)
    }

    /// Why this server never updates, if it does not.
    fn off(&self) -> Option<&'static str> {
        if self.enabled == Some(false) {
            Some("disabled in update.json")
        } else if current_commit().is_none() {
            Some("local build (no HERDR_BUILD_COMMIT)")
        } else {
            None
        }
    }

    /// The release version of the build with `commit`, when known.
    fn version_of(&self, commit: &str) -> Option<&str> {
        self.release
            .as_ref()
            .filter(|r| r.commit == commit)
            .map(|r| r.version.as_str())
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    commit: String,
    /// Its version, and what it reads of the bots.
    #[serde(flatten)]
    build: Target,
    assets: HashMap<String, Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    sha256: String,
    /// Where the binary is; without it, next to the manifest.
    url: Option<String>,
}

/// A build of the channel this server could install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Offer {
    version: String,
    commit: String,
    /// Installing it goes back to an older release.
    older: bool,
    #[serde(skip)]
    build: Target,
}

#[derive(Debug, Default)]
struct State {
    checked_ms: Option<u64>,
    available: Option<Offer>,
    error: Option<String>,
    installing: bool,
    /// What became of the bots for the build that is being installed (`release::ready`).
    bots: Value,
}

static STATE: Mutex<State> = Mutex::new(State {
    checked_ms: None,
    available: None,
    error: None,
    installing: false,
    bots: Value::Null,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The commit this binary was built from (set by CI), if any.
pub fn current_commit() -> Option<&'static str> {
    option_env!("HERDR_BUILD_COMMIT")
        .map(str::trim)
        .filter(|c| !c.is_empty())
}

/// What the channel's `manifest` means for a build of `commit` (release
/// `version`, when known). Only Stable goes back to an older release.
fn offer(
    manifest: &Manifest,
    commit: &str,
    version: Option<&str>,
    channel: Channel,
) -> Option<Offer> {
    if manifest.commit == commit {
        return None;
    }
    let older = version.is_some_and(|v| is_older(&manifest.build.version, v));
    if older && channel == Channel::Preview {
        return None;
    }
    Some(Offer {
        version: manifest.build.version.clone(),
        commit: manifest.commit.clone(),
        older,
        build: manifest.build.clone(),
    })
}

/// The channel's manifest and where it was found.
fn read_manifest(settings: &Settings) -> Result<(Manifest, String), String> {
    let mut error = String::new();
    for source in settings.sources() {
        match read_source(&join(source, MANIFEST), MANIFEST_SECS).and_then(|bytes| {
            serde_json::from_slice(&bytes).map_err(|e| format!("bad {MANIFEST} at {source}: {e}"))
        }) {
            Ok(manifest) => return Ok((manifest, source.to_string())),
            Err(err) => error = err,
        }
    }
    Err(error)
}

/// Read the channel now and remember what it offers.
fn look() -> Result<(), String> {
    let mut settings = Settings::load();
    let Some(commit) = current_commit().filter(|_| settings.off().is_none()) else {
        return Ok(());
    };
    let found = read_manifest(&settings).map(|(manifest, _)| {
        if manifest.commit == commit
            && !manifest.build.version.is_empty()
            && settings.version_of(commit) != Some(&manifest.build.version)
        {
            settings.release = Some(Release {
                commit: commit.to_string(),
                version: manifest.build.version.clone(),
            });
            if let Err(err) = settings.save() {
                warn!(%err, "could not remember the release of this build");
            }
        }
        offer(
            &manifest,
            commit,
            settings.version_of(commit),
            settings.channel,
        )
    });
    let mut state = state();
    state.checked_ms = Some(crate::api::machine::now_ms());
    match found {
        Ok(available) => {
            state.available = available;
            state.error = None;
            Ok(())
        }
        Err(err) => {
            state.error = Some(err.clone());
            Err(err)
        }
    }
}

/// `deck.server.update.check`: move to `channel` if one is given, then look.
pub fn check(channel: Option<Channel>) -> Result<(), String> {
    if state().installing {
        return Ok(());
    }
    let mut settings = Settings::load();
    if let Some(channel) = channel.filter(|c| *c != settings.channel) {
        settings.channel = channel;
        settings.save()?;
        // What the other channel offered does not count any more.
        state().available = None;
    }
    // A failed look is part of the status, not a failed request.
    let _ = look();
    Ok(())
}

/// The `update` part of `deck.server.info`.
pub fn status() -> Value {
    let settings = Settings::load();
    let offered = state().available.clone();
    // Not under the lock of the state: this one asks the bots.
    let available = offered.map(|o| {
        let mut v = json!(o);
        v["stopped"] = json!(crate::api::construct::stand_still(&o.build));
        v
    });
    let state = state();
    json!({
        "channel": settings.channel,
        "off": settings.off(),
        "release": current_commit().and_then(|c| settings.version_of(c)),
        "available": available,
        "bots": state.bots,
        "checked_ms": state.checked_ms,
        "installing": state.installing,
        "error": state.error,
    })
}

/// `deck.server.update.install`: start installing what the channel offers on
/// its own thread. The server that answers next is the new build; a failure
/// is the `error` of [`status`].
pub fn start_install(exe: PathBuf, handoff: fn(&Path) -> Result<(), String>) -> Result<(), String> {
    if let Some(why) = Settings::load().off() {
        return Err(format!("self-update off: {why}"));
    }
    {
        let mut state = state();
        if state.installing {
            return Ok(());
        }
        state.installing = true;
        state.error = None;
        state.bots = Value::Null;
    }
    let done = |result: Result<Outcome, String>| {
        let mut state = state();
        state.installing = false;
        match result {
            Ok(Outcome::Updated { .. }) => {}
            Ok(Outcome::UpToDate(_)) => {
                state.available = None;
                state.error = Some(UP_TO_DATE.into());
            }
            Err(err) => {
                warn!(%err, "deck-server update failed");
                state.error = Some(err);
                state.bots = Value::Null;
            }
        }
    };
    std::thread::Builder::new()
        .name("deck-server-install".into())
        .spawn(move || done(install(&exe, &handoff)))
        .map(|_| ())
        .map_err(|e| {
            let err = format!("cannot start the update: {e}");
            done(Err(err.clone()));
            err
        })
}

/// What became of an update the server does itself, from its
/// `deck.server.info` before and now. `None`: it goes on.
pub fn watched(was: &Value, now: &Value) -> Option<Result<String, String>> {
    let commit = |v: &Value| -> String { short(v["commit"].as_str().unwrap_or("local")) };
    if now["started_ms"] != was["started_ms"] {
        let (from, to) = (commit(was), commit(now));
        return Some(Ok(format!("deck-server updated {from} -> {to}")));
    }
    if now["update"]["installing"] == true {
        return None;
    }
    match now["update"]["error"].as_str()? {
        UP_TO_DATE => Some(Ok(format!("deck-server is up to date ({})", commit(was)))),
        err => Some(Err(err.to_string())),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate(String),
    Updated { from: String, to: String },
}

/// `staged` takes the place of the binary that runs.
fn replace(exe: &Path, staged: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        // A running program cannot be overwritten, but it can be renamed.
        let old = exe.with_file_name("deck-server.old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).map_err(|e| format!("move {} aside: {e}", exe.display()))?;
        if let Err(e) = std::fs::rename(staged, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(format!("replace {}: {e}", exe.display()));
        }
    }
    #[cfg(not(windows))]
    std::fs::rename(staged, exe).map_err(|e| format!("replace {}: {e}", exe.display()))?;
    Ok(())
}

/// The bots of the server that runs; `None`: none runs.
fn ask_bots(method: &str, params: Value) -> Option<Value> {
    let method = format!("deck.construct.{method}");
    let line = json!({ "id": "update", "method": method, "params": params }).to_string();
    serde_json::from_str(&crate::send_line(&line)?).ok()
}

/// A build that reads less of the bots comes: each goes back to its last
/// version of that kind, with the state it has now, or stands still until a
/// newer build is here again (`deck_constructs::migrate`). What is to be told
/// of it stands in [`status`] from here on: the build that comes cannot.
fn bots_go_back(to: &Target) -> Result<(), String> {
    let mut tries = 0;
    let bots = loop {
        let params = json!({ "version": to.version, "bot_contract": to.contract });
        match release::ready(ask_bots("update.back", params).as_ref()) {
            Ready::Yes(bots) => break bots,
            // The server tries to open them every two seconds.
            Ready::Closed(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_secs(2));
            }
            Ready::Closed(why) => break release::not_opened(&why),
            Ready::No(why) => {
                let _ = ask_bots("update.cancel", json!({}));
                return Err(format!(
                    "the bots could not be made ready for an older build: {why}"
                ));
            }
        }
    };
    let Some(words) = release::words(&bots) else {
        return Ok(());
    };
    warn!("{words}");
    state().bots = bots;
    // Whoever waits for the update looks every second and a half.
    std::thread::sleep(Duration::from_secs(3));
    Ok(())
}

/// What was told of the bots, in words (`status` of the server that went).
pub fn bots_said(update: &Value) -> Option<String> {
    release::words(&update["bots"])
}

/// Install the channel's build at `exe`, if it is another one, and call `handoff(exe)`.
pub fn install(
    exe: &Path,
    handoff: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<Outcome, String> {
    let mut settings = Settings::load();
    let current = current_commit()
        .filter(|_| settings.off().is_none())
        .ok_or_else(|| format!("self-update off: {}", settings.off().unwrap_or_default()))?;
    let (manifest, source) = read_manifest(&settings)?;
    let Some(offered) = offer(
        &manifest,
        current,
        settings.version_of(current),
        settings.channel,
    ) else {
        return Ok(Outcome::UpToDate(short(current)));
    };
    let key = asset_key(std::env::consts::OS, std::env::consts::ARCH);
    let asset = manifest
        .assets
        .get(&key)
        .ok_or_else(|| format!("{source} has no deck-server for {key}"))?;
    let from = asset
        .url
        .clone()
        .unwrap_or_else(|| join(&source, &asset.name));
    let bytes = read_source(&from, BINARY_SECS)?;
    let sum = hex(&Sha256::digest(&bytes));
    if !sum.eq_ignore_ascii_case(asset.sha256.trim()) {
        return Err(format!("{} checksum mismatch ({sum})", asset.name));
    }

    let staged = exe.with_file_name(if cfg!(windows) {
        ".deck-server.update.exe"
    } else {
        ".deck-server.update"
    });
    std::fs::write(&staged, &bytes).map_err(|e| format!("write {}: {e}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod {}: {e}", staged.display()))?;
    }
    let probe = crate::noninteractive_process::command(&staged)
        .arg("--version")
        .output()
        .map_err(|e| format!("new binary does not run: {e}"))?;
    if !probe.status.success() || !String::from_utf8_lossy(&probe.stdout).contains("deck-server") {
        let _ = std::fs::remove_file(&staged);
        return Err("new binary failed its --version check".into());
    }
    let less = offered.build.reads_less();
    if less {
        bots_go_back(&offered.build)?;
    }
    if let Err(e) = replace(exe, &staged) {
        if less {
            let _ = ask_bots("update.cancel", json!({}));
        }
        return Err(e);
    }
    info!(
        from = current,
        to = %manifest.commit,
        version = %manifest.build.version,
        "deck-server binary updated, handing off"
    );
    // The new build cannot tell its release by itself.
    settings.release = (!manifest.build.version.is_empty()).then(|| Release {
        commit: manifest.commit.clone(),
        version: manifest.build.version.clone(),
    });
    if let Err(err) = settings.save() {
        warn!(%err, "could not remember the release of the new build");
    }
    handoff(exe)?;
    Ok(Outcome::Updated {
        from: short(current),
        to: short(&manifest.commit),
    })
}

/// Look for updates in the background of a running server.
pub fn spawn_background() {
    if let Some(why) = Settings::load().off() {
        info!(why, "deck-server self-update off");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("deck-server-update".into())
        .spawn(|| {
            std::thread::sleep(FIRST_CHECK);
            loop {
                let installing = state().installing;
                if !installing {
                    if let Err(err) = look() {
                        warn!(%err, "deck-server update check failed");
                    }
                }
                std::thread::sleep(Settings::load().interval());
            }
        });
    if let Err(err) = spawned {
        warn!(%err, "could not start the deck-server update thread");
    }
}

fn join(source: &str, name: &str) -> String {
    format!("{}/{name}", source.trim_end_matches('/'))
}

/// A file by URL or local path.
fn read_source(from: &str, max_secs: u32) -> Result<Vec<u8>, String> {
    if from.starts_with("https://") || from.starts_with("http://") {
        let out = crate::noninteractive_process::curl_command()
            .args(["-fsSL", "--max-time", &max_secs.to_string(), from])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "GET {from}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(out.stdout)
    } else {
        let path = from.strip_prefix("file://").unwrap_or(from);
        std::fs::read(path).map_err(|e| format!("read {path}: {e}"))
    }
}

/// The manifest key of this machine's build: the CPU architecture on Linux
/// (`x86_64`, `aarch64`), `windows-<arch>` on Windows.
pub fn asset_key(os: &str, arch: &str) -> String {
    if os == "windows" {
        format!("windows-{arch}")
    } else {
        arch.to_string()
    }
}

fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_parses() {
        let m: Manifest = serde_json::from_str(
            r#"{"commit":"abc","version":"0.9.5","assets":{"x86_64":{"name":"deck-server-linux-x86_64","sha256":"00"}}}"#,
        )
        .unwrap();
        assert_eq!(m.assets["x86_64"].name, "deck-server-linux-x86_64");
        assert_eq!(asset_key("linux", "x86_64"), "x86_64");
        assert_eq!(asset_key("windows", "x86_64"), "windows-x86_64");
    }

    #[test]
    fn local_dir_source_reads_files() {
        let dir = std::env::temp_dir().join(format!("deck-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x"), b"hi").unwrap();
        let file = join(dir.to_str().unwrap(), "x");
        assert_eq!(read_source(&file, 1).unwrap(), b"hi");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn manifest(version: &str, commit: &str) -> Manifest {
        Manifest {
            commit: commit.into(),
            build: Target {
                version: version.into(),
                contract: 1,
            },
            assets: HashMap::new(),
        }
    }

    #[test]
    fn who_only_watches_hears_how_it_ended() {
        let info = |started: u64, commit: &str, installing: bool, error: Value| {
            json!({ "started_ms": started, "commit": commit,
                "update": { "installing": installing, "error": error } })
        };
        let was = info(1, "aaa", false, json!("an old one"));
        assert_eq!(watched(&was, &info(1, "aaa", true, Value::Null)), None);
        // Handed over, and the old one still answers.
        assert_eq!(watched(&was, &info(1, "aaa", false, Value::Null)), None);
        let new = watched(&was, &info(2, "bbb", false, Value::Null));
        assert_eq!(new, Some(Ok("deck-server updated aaa -> bbb".into())));
        let same = watched(&was, &info(1, "aaa", false, json!(UP_TO_DATE)));
        assert_eq!(same, Some(Ok("deck-server is up to date (aaa)".into())));
        let failed = watched(&was, &info(1, "aaa", false, json!("no space")));
        assert_eq!(failed, Some(Err("no space".into())));
    }

    #[test]
    fn stable_goes_back_and_preview_only_forward() {
        let stable = manifest("0.20.0", "aaa");
        let on_preview = Some("0.21.0-preview.1");
        let back = offer(&stable, "bbb", on_preview, Channel::Stable).unwrap();
        assert!(back.older);
        assert_eq!(offer(&stable, "bbb", on_preview, Channel::Preview), None);
        assert_eq!(offer(&stable, "aaa", None, Channel::Stable), None);
        let next = offer(&stable, "bbb", Some("0.19.0"), Channel::Stable).unwrap();
        assert!(!next.older);
        // A build of no known release is offered the channel's one.
        assert!(offer(&stable, "bbb", None, Channel::Preview).is_some());
    }

    #[test]
    fn settings_keep_what_was_set_by_hand() {
        let mut s: Settings = serde_json::from_str(r#"{"interval_minutes":7}"#).unwrap();
        assert_eq!(s.sources(), [STABLE]);
        s.channel = Channel::Preview;
        assert_eq!(s.sources(), [PREVIEW, STABLE]);
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(text, r#"{"interval_minutes":7,"channel":"preview"}"#);
        s.source = Some("/builds".into());
        assert_eq!(s.sources(), ["/builds"]);
    }
}
