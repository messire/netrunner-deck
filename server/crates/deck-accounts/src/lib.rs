//! Claude Code accounts of one deck-server machine (`deck.accounts.*`).
//!
//! The same job claude-swap (`cswap`) does on a desktop, done by the server
//! for its own machine, so every machine Deck reaches keeps its own
//! accounts and its headless agents run under that machine's active one:
//!
//! * the store: one slot per account under the server's app dir
//!   (`accounts/accounts.json` and `accounts/slot-N.json` holding the
//!   account's `claudeAiOauth` credentials and its `oauthAccount` identity);
//! * the live login: Claude Code's own `.credentials.json` (in
//!   `CLAUDE_CONFIG_DIR` or `~/.claude`) and the `oauthAccount` in its global
//!   config (`~/.claude.json`). Switching writes the chosen slot there,
//!   after saving the live (possibly refreshed) tokens of the account it
//!   leaves; an account signed in by other means is adopted into the store;
//! * usage: the 5-hour / 7-day / per-model windows from Anthropic's usage
//!   endpoint, in the shape `cswap list --json` prints;
//! * sign-in: Claude Code's OAuth flow with a pasted code (the "manual"
//!   redirect it uses when no browser can call back): [`Accounts::login_start`]
//!   gives the URL to open, [`Accounts::login_finish`] exchanges the code
//!   the page shows and stores the account. Credentials never leave the
//!   machine they were issued for.
//!
//! HTTP goes through [`Http`] ([`Curl`] in the server, a fake in tests).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub mod archive;
pub mod autoswitch;
pub mod clone;
pub mod github;
pub mod harness;
pub mod harness_clients;
pub mod harness_index;
pub mod harness_render;
pub mod harness_sync;
mod http;
pub mod jobs;
pub mod machine;
pub mod pack;
pub mod proc;
pub mod provider_accounts;
mod replace;
pub mod secrets;
pub mod slots;
pub mod transfer;
pub mod update_guard;
pub mod uplink;
pub use http::{Curl, Http, HttpRequest, HttpResponse};
use replace::{replace_file, Access};

// ---- Claude Code's OAuth client (as the installed CLI uses it) ---------------

pub const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const AUTHORIZE_URL: &str = "https://claude.com/cai/oauth/authorize";
pub const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
/// The redirect for a pasted code: the page shows `CODE#STATE`.
pub const MANUAL_REDIRECT_URL: &str = "https://platform.claude.com/oauth/code/callback";
pub const PROFILE_URL: &str = "https://api.anthropic.com/api/oauth/profile";
pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const OAUTH_BETA: &str = "oauth-2025-04-20";
/// What Claude Code asks for when it signs in with a Claude subscription.
pub const SCOPES: &[&str] = &[
    "org:create_api_key",
    "user:profile",
    "user:inference",
    "user:sessions:claude_code",
    "user:mcp_servers",
    "user:file_upload",
    "user:plugins",
];

/// How long usage numbers are reused before the endpoint is asked again
/// (it rate-limits; Deck asks every 15 s).
const USAGE_TTL: Duration = Duration::from_secs(180);
/// The active account's usage is asked for more often: deck-server's
/// AUTO-SWITCH checks it every 30 s and must see the limit within that.
const ACTIVE_USAGE_TTL: Duration = Duration::from_secs(30);

/// The first wait after the usage endpoint says "too many requests" (or
/// fails on its side) with no `Retry-After`; it doubles with each failure
/// in a row, up to [`MAX_BACKOFF`].
const FIRST_BACKOFF: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);

/// The longest `Retry-After` honoured.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(2 * 3600);

/// How long to leave the usage endpoint alone after `fails` refusals in a
/// row: its `Retry-After` when it gave one (up to [`MAX_RETRY_AFTER`]),
/// else [`FIRST_BACKOFF`] doubled per refusal (up to [`MAX_BACKOFF`]);
/// never shorter than the account's own TTL. Meanwhile a session's stream
/// reporting the limit still triggers AUTO-SWITCH at once.
pub fn usage_backoff(fails: u32, retry_after: Option<u64>, is_active: bool) -> Duration {
    let wait = match retry_after {
        Some(secs) => Duration::from_secs(secs).min(MAX_RETRY_AFTER),
        None => FIRST_BACKOFF
            .saturating_mul(1 << fails.saturating_sub(1).min(10))
            .min(MAX_BACKOFF),
    };
    wait.max(usage_ttl(is_active))
}

/// How long cached usage of an account is reused.
pub fn usage_ttl(is_active: bool) -> Duration {
    if is_active {
        ACTIVE_USAGE_TTL
    } else {
        USAGE_TTL
    }
}

/// When usage figures that name a reset are worth asking for again (ms).
/// One second later than said: [`parse_rfc3339`] drops the fraction.
fn reset_due_ms(resets_at: &str) -> Option<u64> {
    u64::try_from(parse_rfc3339(resets_at)?)
        .ok()
        .map(|s| (s + 1) * 1000)
}

/// Every reset the figures name (5 hours, week, one model's), as
/// [`reset_due_ms`].
fn resets(usage: &Value) -> Vec<u64> {
    let windows = ["fiveHour", "sevenDay"].iter().filter_map(|w| usage.get(w));
    let scoped = usage.get("scoped").and_then(Value::as_array);
    windows
        .chain(scoped.into_iter().flatten())
        .filter_map(|w| str_of(w, "resetsAt").and_then(reset_due_ms))
        .collect()
}

/// An account whose reset has come but that shows no room yet is asked about
/// once more after this.
const RESET_RETRY_MS: u64 = 30_000;

/// A token nobody could say the owner of is asked about again after this: the
/// request is made while the accounts are locked.
const OWNER_RETRY_MS: u64 = 60_000;

/// A sign-in that was started but not finished is forgotten after this.
const LOGIN_TTL: Duration = Duration::from_secs(30 * 60);
/// Tokens this close to expiry count as expired.
const EXPIRY_MARGIN_MS: u64 = 5 * 60 * 1000;

pub type Result<T> = std::result::Result<T, String>;

/// Where the store and Claude Code's live login are.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The store (`<server app dir>/accounts`).
    pub store: PathBuf,
    /// Claude Code's config home (`CLAUDE_CONFIG_DIR` or `~/.claude`).
    pub claude_home: PathBuf,
    /// Claude Code's global config (`.claude.json`).
    pub global_config: PathBuf,
}

impl Paths {
    /// Claude Code's own resolution: `CLAUDE_CONFIG_DIR` if set, else
    /// `~/.claude`; the global config is `<home>/.config.json` if that
    /// legacy file exists, else `(CLAUDE_CONFIG_DIR || ~)/.claude.json`.
    pub fn from_env(store: PathBuf) -> Paths {
        let user_home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from);
        let claude_home = config_dir
            .clone()
            .unwrap_or_else(|| user_home.join(".claude"));
        let legacy = claude_home.join(".config.json");
        let global_config = if legacy.is_file() {
            legacy
        } else {
            config_dir.unwrap_or(user_home).join(".claude.json")
        };
        Paths {
            store,
            claude_home,
            global_config,
        }
    }

    pub fn credentials(&self) -> PathBuf {
        self.claude_home.join(".credentials.json")
    }
}

// ---- small helpers -------------------------------------------------------------

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn random_token(len: usize) -> Result<String> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|e| format!("no randomness: {e}"))?;
    Ok(b64url(&bytes))
}

/// A random id for a job or a sign-in in flight.
pub fn random_id() -> Result<String> {
    random_token(12)
}

/// PKCE S256: the challenge for a verifier.
pub fn code_challenge(verifier: &str) -> String {
    b64url(&Sha256::digest(verifier.as_bytes()))
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn read_json(path: &Path) -> Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("{} is not valid JSON: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Writes JSON in place of `path`; `private`: readable by the owner only.
pub(crate) fn write_json(path: &Path, value: &Value, private: bool) -> Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let access = if private { Access::Owner } else { Access::Kept };
    replace_file(path, text.as_bytes(), access)
}

/// Holds `path` locked until dropped, against other threads and against the
/// other servers of this user (`--session`), which share the store.
pub(crate) fn lock_file(path: &Path) -> Result<std::fs::File> {
    let failed = |e: std::io::Error| format!("cannot lock {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).truncate(false).write(true).open(path);
    let file = file.map_err(failed)?;
    loop {
        match file.lock() {
            Ok(()) => return Ok(file),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(failed(e)),
        }
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

// ---- time ------------------------------------------------------------------------

/// Seconds since the epoch of an RFC 3339 time (`2026-12-01T00:59:59.74+00:00`).
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, rest) = s.split_once(['T', ' '])?;
    let mut d = date.split('-');
    let (y, m, day): (i64, i64, i64) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    let (clock, offset) = if let Some(c) = rest.strip_suffix(['Z', 'z']) {
        (c, 0)
    } else {
        let at = rest.rfind(['+', '-'])?;
        let (c, off) = rest.split_at(at);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let mut parts = off[1..].split(':');
        let h: i64 = parts.next()?.parse().ok()?;
        let mi: i64 = parts.next().unwrap_or("0").parse().ok()?;
        (c, sign * (h * 3600 + mi * 60))
    };
    let mut t = clock.split(':');
    let (h, mi): (i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    let sec: f64 = t.next().unwrap_or("0").parse().ok()?;
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + sec as i64 - offset)
}

/// "6d 4h", "12h 26m", "40m": the time left until `resets_at`.
pub fn countdown(resets_at: &str, now_s: i64) -> Option<String> {
    let left = (parse_rfc3339(resets_at)? - now_s).max(0);
    let (d, h, m) = (left / 86400, left % 86400 / 3600, left % 3600 / 60);
    Some(if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    })
}

// ---- usage -----------------------------------------------------------------------

/// The usage endpoint's answer in the shape `cswap list --json` prints
/// (`fiveHour`, `sevenDay`, `scoped`), countdowns computed at `now_s`.
pub fn normalize_usage(data: &Value, now_s: i64) -> Option<Value> {
    let window = |w: &Value| -> Option<Value> {
        let pct = w.get("utilization").and_then(Value::as_f64)?;
        let mut entry = json!({ "pct": pct });
        if let Some(at) = str_of(w, "resets_at") {
            entry["resetsAt"] = json!(at);
            if let Some(c) = countdown(at, now_s) {
                entry["countdown"] = json!(c);
            }
        }
        Some(entry)
    };
    let mut out = Map::new();
    if let Some(w) = data.get("five_hour").and_then(window) {
        out.insert("fiveHour".into(), w);
    }
    if let Some(w) = data.get("seven_day").and_then(window) {
        out.insert("sevenDay".into(), w);
    }
    let scoped: Vec<Value> = data
        .get("limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|lim| {
            let name = lim.pointer("/scope/model/display_name")?.as_str()?;
            let pct = lim.get("percent").and_then(Value::as_f64)?;
            let mut entry = json!({ "name": name, "pct": pct });
            if let Some(at) = str_of(lim, "resets_at") {
                entry["resetsAt"] = json!(at);
                if let Some(c) = countdown(at, now_s) {
                    entry["countdown"] = json!(c);
                }
            }
            Some(entry)
        })
        .collect();
    if !scoped.is_empty() {
        out.insert("scoped".into(), Value::Array(scoped));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// Recomputes the countdowns of stored usage for now.
fn refresh_countdowns(usage: &Value, now_s: i64) -> Value {
    let mut usage = usage.clone();
    let fix = |w: &mut Value| {
        if let Some(c) = w
            .get("resetsAt")
            .and_then(Value::as_str)
            .and_then(|at| countdown(at, now_s))
        {
            w["countdown"] = json!(c);
        }
    };
    for key in ["fiveHour", "sevenDay"] {
        if let Some(w) = usage.get_mut(key) {
            fix(w);
        }
    }
    if let Some(list) = usage.get_mut("scoped").and_then(Value::as_array_mut) {
        list.iter_mut().for_each(fix);
    }
    usage
}

// ---- credentials -------------------------------------------------------------------

/// Claude Code's `claudeAiOauth` from a token endpoint answer.
pub fn oauth_from_token(token: &Value, subscription: Option<&str>, now: u64) -> Result<Value> {
    let access = str_of(token, "access_token").ok_or("the token answer has no access_token")?;
    let expires_in = token
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(3600);
    let scopes: Vec<&str> = str_of(token, "scope")
        .map(|s| s.split_whitespace().collect())
        .unwrap_or_else(|| SCOPES.to_vec());
    let mut oauth = json!({
        "accessToken": access,
        "refreshToken": str_of(token, "refresh_token"),
        "expiresAt": now + expires_in * 1000,
        "scopes": scopes,
        "subscriptionType": subscription,
    });
    if let Some(uuid) = token.pointer("/account/uuid").and_then(Value::as_str) {
        oauth["accountUuid"] = json!(uuid);
    }
    if let Some(uuid) = token.pointer("/organization/uuid").and_then(Value::as_str) {
        oauth["organizationUuid"] = json!(uuid);
    }
    Ok(oauth)
}

/// `claude_max` → `max` (what Claude Code keeps as `subscriptionType`).
pub fn subscription_of(organization_type: Option<&str>) -> Option<String> {
    let t = organization_type?;
    Some(t.strip_prefix("claude_").unwrap_or(t).to_string())
}

/// Claude Code's `oauthAccount` from the profile endpoint's answer.
pub fn account_from_profile(profile: &Value) -> Result<Value> {
    let uuid = profile
        .pointer("/account/uuid")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("the profile has no account id")?;
    let email = profile
        .pointer("/account/email")
        .or_else(|| profile.pointer("/account/email_address"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let org = profile.get("organization").cloned().unwrap_or(Value::Null);
    let display = profile
        .pointer("/account/display_name")
        .and_then(Value::as_str);
    Ok(json!({
        "accountUuid": uuid,
        "emailAddress": email,
        "organizationUuid": str_of(&org, "uuid"),
        "organizationName": str_of(&org, "name"),
        "displayName": display,
    }))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn expired(oauth: &Value, now: u64) -> bool {
    oauth
        .get("expiresAt")
        .and_then(Value::as_u64)
        .is_some_and(|at| now + EXPIRY_MARGIN_MS >= at)
}

/// What a pasted sign-in code is: `CODE#STATE` (the callback page), the
/// callback URL itself, or a bare code.
pub fn parse_pasted_code(input: &str) -> Result<(String, Option<String>)> {
    let input = input.trim();
    if input.is_empty() {
        return Err("paste the code the sign-in page shows".into());
    }
    if let Some((_, query)) = input.split_once('?') {
        let mut code = None;
        let mut state = None;
        for pair in query.split(['&', '#']) {
            match pair.split_once('=') {
                Some(("code", v)) => code = Some(percent_decode(v)),
                Some(("state", v)) => state = Some(percent_decode(v)),
                _ => {}
            }
        }
        if let Some(code) = code.filter(|c| !c.is_empty()) {
            return Ok((code, state));
        }
    }
    match input.split_once('#') {
        Some((code, state)) if !code.is_empty() => Ok((
            code.to_string(),
            Some(state.to_string()).filter(|s| !s.is_empty()),
        )),
        Some(_) => Err("the code is empty".into()),
        None => Ok((input.to_string(), None)),
    }
}

// ---- the store ---------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Slot {
    number: u32,
    /// `{"claudeAiOauth": {..}, "oauthAccount": {..}}`.
    data: Value,
}

impl Slot {
    fn oauth(&self) -> &Value {
        &self.data["claudeAiOauth"]
    }
    fn account(&self) -> &Value {
        &self.data["oauthAccount"]
    }
    fn uuid(&self) -> Option<&str> {
        str_of(self.account(), "accountUuid")
    }
    fn email(&self) -> &str {
        str_of(self.account(), "emailAddress").unwrap_or_default()
    }
}

/// Times here are the wall clock's (ms): a machine that slept must not take
/// figures from before its sleep for new ones, and the monotonic clock may
/// stand still meanwhile.
#[derive(Default)]
struct UsageCache {
    /// When the endpoint was last asked, whatever came of it.
    asked_ms: Option<u64>,
    /// When `usage` was read from the endpoint; `None` for figures of an
    /// earlier run.
    taken_ms: Option<u64>,
    usage: Option<Value>,
    last_good: Option<Value>,
    status: String,
    /// The endpoint refused (429 or its own failure): not asked again
    /// before this.
    retry_ms: Option<u64>,
    /// Refusals in a row.
    fails: u32,
    /// Asked at a reset, the endpoint still showed a full window or failed:
    /// asked once more at this time.
    again_ms: Option<u64>,
}

/// Why no fresh usage came.
enum NoUsage {
    /// Too many requests (429), or the endpoint failed on its side: back off
    /// (`Retry-After` seconds when given) and show the last known figures.
    Busy {
        status: u16,
        retry_after: Option<u64>,
    },
    /// Not asked: the stored token of an inactive account has expired and
    /// could not be refreshed now (no answer, or the account became the
    /// active one meanwhile): the last known figures are shown.
    Stale,
    Failed(String),
}

/// What the profile endpoint said of a token.
#[derive(Clone)]
enum Owner {
    Is(String),
    /// It does not take this token: not asked again.
    Refused,
    /// No answer at this time (ms): asked again after [`OWNER_RETRY_MS`].
    NoAnswer(u64),
}

struct Pending {
    verifier: String,
    state: String,
    started: Instant,
}

/// One machine's accounts.
pub struct Accounts<H: Http> {
    paths: Paths,
    http: H,
    /// The store and the live files are read and written under this lock.
    lock: Mutex<()>,
    usage: Mutex<HashMap<u32, UsageCache>>,
    logins: Mutex<HashMap<String, Pending>>,
    /// Whose login each access token is (by its SHA-256), as the profile
    /// endpoint said.
    owners: Mutex<HashMap<String, Owner>>,
    before: std::sync::OnceLock<Before>,
}

/// Asked with an account's id (`claude:<uuid>`) before the machine's login
/// becomes it.
pub type Before = Box<dyn Fn(&str) -> Result<()> + Send + Sync>;

/// What a call changed: the active login is different now, so running
/// agents should start `claude` again to pick it up.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    pub result: Value,
    pub live_changed: bool,
}

impl<H: Http> Accounts<H> {
    pub fn new(paths: Paths, http: H) -> Self {
        Accounts {
            paths,
            http,
            lock: Mutex::new(()),
            usage: Mutex::new(HashMap::new()),
            owners: Mutex::new(HashMap::new()),
            logins: Mutex::new(HashMap::new()),
            before: std::sync::OnceLock::new(),
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// `f` runs before every change of the login that is made here, while the
    /// credentials are still the old ones: programs that may not work under
    /// the new account end now (ADR 0018). If it fails, the login stays. The
    /// store is locked meanwhile: `f` must not ask it.
    pub fn before_login_changes(&self, f: Before) {
        let _ = self.before.set(f);
    }

    fn leave_for(&self, slot: &Slot) -> Result<()> {
        match (self.before.get(), slot.uuid()) {
            (Some(before), uuid) => before(&format!("claude:{}", uuid.unwrap_or_default())),
            (None, _) => Ok(()),
        }
    }

    /// The id of the stored account with this email; `None` also when two
    /// have it. (Not locked, as [`Accounts::identities`]: a chat's start waits
    /// for it, and the lock may be held over a request.)
    pub fn id_of(&self, email: &str) -> Option<String> {
        let slots = self.load().ok()?.1;
        let mut of = slots
            .iter()
            .filter(|s| !email.is_empty() && s.email().eq_ignore_ascii_case(email));
        let one = of.next().filter(|_| of.next().is_none())?;
        Some(format!("claude:{}", one.uuid()?))
    }

    /// The store and the live files are ours, also against another server of
    /// this user. Where files cannot be locked, only against our own threads.
    fn locked(&self) -> (MutexGuard<'_, ()>, Option<std::fs::File>) {
        let own = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        (own, lock_file(&self.paths.store.join("accounts.lock")).ok())
    }

    /// The email of the account a `claude` that starts now runs on, from the
    /// files alone.
    pub fn login_email(&self) -> Option<String> {
        let (oauth, account) = self.live().ok()?;
        oauth?;
        let email = match &account {
            Some(account) => str_of(account, "emailAddress")?.to_string(),
            // Credentials with no identity: they are the active slot's.
            None => {
                let (active, slots) = self.load().ok()?;
                let slot = slots.iter().find(|s| Some(s.number) == active)?;
                slot.email().to_string()
            }
        };
        Some(email.to_lowercase())
    }

    /// The identity (uuid) and the plan of every stored account, by number.
    pub(crate) fn plans(&self) -> Result<HashMap<u32, (String, Option<String>)>> {
        let _guard = self.locked();
        let slots = self.load()?.1;
        let of = |s: &Slot| {
            let plan = str_of(s.oauth(), "subscriptionType").map(str::to_string);
            Some((s.number, (s.uuid()?.to_string(), plan)))
        };
        Ok(slots.iter().filter_map(of).collect())
    }

    /// The accounts kept here: the id of each and its email.
    pub fn identities(&self) -> Vec<(String, String)> {
        let slots = self.load().map(|(_, slots)| slots).unwrap_or_default();
        slots
            .iter()
            .filter_map(|s| Some((s.uuid()?.to_string(), s.email().to_string())))
            .collect()
    }

    fn index_path(&self) -> PathBuf {
        self.paths.store.join("accounts.json")
    }

    /// The last figures each account (by e-mail) got from the endpoint, so
    /// a restarted server has something to show while the endpoint refuses.
    fn last_usage_path(&self) -> PathBuf {
        self.paths.store.join("last-usage.json")
    }

    fn saved_usage(&self, email: &str) -> Option<Value> {
        let saved = read_json(&self.last_usage_path()).ok()??;
        saved.get(email).filter(|u| u.is_object()).cloned()
    }

    fn save_usage(&self, email: &str, usage: &Value) {
        let path = self.last_usage_path();
        let mut saved = read_json(&path)
            .ok()
            .flatten()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        saved[email] = usage.clone();
        let _ = write_json(&path, &saved, false);
    }

    fn slot_path(&self, number: u32) -> PathBuf {
        self.paths.store.join(format!("slot-{number}.json"))
    }

    fn load(&self) -> Result<(Option<u32>, Vec<Slot>)> {
        let index = read_json(&self.index_path())?.unwrap_or_else(|| json!({}));
        let active = index
            .get("active")
            .and_then(Value::as_u64)
            .map(|n| n as u32);
        let mut slots = Vec::new();
        for n in index
            .get("accounts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
        {
            let number = n as u32;
            if let Some(data) = read_json(&self.slot_path(number))? {
                slots.push(Slot { number, data });
            }
        }
        slots.sort_by_key(|s| s.number);
        let active = active.filter(|a| slots.iter().any(|s| s.number == *a));
        Ok((active, slots))
    }

    fn save_index(&self, active: Option<u32>, slots: &[Slot]) -> Result<()> {
        let numbers: Vec<u32> = slots.iter().map(|s| s.number).collect();
        write_json(
            &self.index_path(),
            &json!({ "schemaVersion": 1, "active": active, "accounts": numbers }),
            false,
        )
    }

    fn save_slot(&self, slot: &Slot) -> Result<()> {
        write_json(&self.slot_path(slot.number), &slot.data, true)
    }

    /// Claude Code's live login: its `claudeAiOauth` and `oauthAccount`.
    fn live(&self) -> Result<(Option<Value>, Option<Value>)> {
        let oauth = read_json(&self.paths.credentials())?
            .and_then(|c| c.get("claudeAiOauth").cloned())
            .filter(|o| str_of(o, "accessToken").is_some());
        let account = read_json(&self.paths.global_config)?
            .and_then(|c| c.get("oauthAccount").cloned())
            .filter(Value::is_object);
        Ok((oauth, account))
    }

    /// Makes Claude Code use `slot`: its credentials into `.credentials.json`
    /// (other keys kept, e.g. MCP tokens) and its identity into the global
    /// config.
    fn write_live(&self, slot: &Slot) -> Result<()> {
        let path = self.paths.credentials();
        let mut creds = read_json(&path)?
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        creds["claudeAiOauth"] = slot.oauth().clone();
        write_json(&path, &creds, true)?;
        let mut config = read_json(&self.paths.global_config)?
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        config["oauthAccount"] = slot.account().clone();
        // The user's MCP servers are in it, with their keys.
        write_json(&self.paths.global_config, &config, true)
    }

    /// The account (uuid) an access token signs in, from the profile
    /// endpoint; `None` when it cannot tell (offline, refused, expired).
    /// A `claude` that still runs under the account the machine switched
    /// away from refreshes that login and writes it into Claude Code's
    /// files: this is how such tokens are told from the active account's.
    fn token_owner(&self, access: &str, now: u64) -> Option<String> {
        let owners = || self.owners.lock().unwrap_or_else(PoisonError::into_inner);
        let key = hex(&Sha256::digest(access.as_bytes()));
        let known = owners().get(&key).cloned();
        let owner = match known {
            // Any distance: the clock may have been set back.
            Some(Owner::NoAnswer(at)) if now.abs_diff(at) >= OWNER_RETRY_MS => None,
            known => known,
        };
        let owner = owner.unwrap_or_else(|| {
            let owner = self.ask_owner(access).unwrap_or(Owner::NoAnswer(now));
            owners().insert(key, owner.clone());
            owner
        });
        match owner {
            Owner::Is(uuid) => Some(uuid),
            Owner::Refused | Owner::NoAnswer(_) => None,
        }
    }

    fn ask_owner(&self, access: &str) -> Option<Owner> {
        let request = HttpRequest::get(PROFILE_URL)
            .bearer(access)
            .header("anthropic-beta", OAUTH_BETA);
        let answer = self.http.request(request).ok()?;
        match answer.status {
            200 => {
                let profile: Value = serde_json::from_str(&answer.body).ok()?;
                let uuid = profile.pointer("/account/uuid").and_then(Value::as_str);
                uuid.filter(|u| !u.is_empty())
                    .map(|u| Owner::Is(u.to_string()))
            }
            429 => None,
            400..=499 => Some(Owner::Refused),
            _ => None,
        }
    }

    /// Brings the store in line with the live login: an account signed in
    /// by other means is adopted, the live (refreshed) tokens of the active
    /// account are kept in its slot, and the active slot is the live one.
    /// Tokens whose owner nobody can tell now stay where they are, in the
    /// file alone. Returns `(active, slots, signed_in)`.
    fn reconcile(&self, now: u64) -> Result<(Option<u32>, Vec<Slot>, bool)> {
        let (mut active, mut slots) = self.load()?;
        let (oauth, account) = self.live()?;
        let Some(oauth) = oauth else {
            return Ok((active, slots, false));
        };
        let uuid = account
            .as_ref()
            .and_then(|a| str_of(a, "accountUuid"))
            .map(str::to_string);
        let live_slot = match &uuid {
            Some(uuid) => slots.iter().position(|s| s.uuid() == Some(uuid.as_str())),
            // Credentials with no identity: they are the active slot's.
            None => active.and_then(|a| slots.iter().position(|s| s.number == a)),
        };
        let index = match live_slot {
            Some(i) => i,
            None if uuid.is_some() => {
                let number = slots.iter().map(|s| s.number).max().unwrap_or(0) + 1;
                slots.push(Slot {
                    number,
                    data: json!({ "claudeAiOauth": oauth, "oauthAccount": account }),
                });
                slots.len() - 1
            }
            None => return Ok((active, slots, true)),
        };
        // New live tokens for a known account: are they really its own?
        // A `claude` still running under another stored account may have
        // refreshed that one and written it here. Those tokens go to their
        // own slot and the active account's login is written back, so one
        // account's tokens never end up in another's slot.
        let mut unknown = false;
        if live_slot.is_some() && slots[index].data["claudeAiOauth"] != oauth {
            let owner = str_of(&oauth, "accessToken").and_then(|t| self.token_owner(t, now));
            unknown = owner.is_none();
            if let Some(owner) = owner.filter(|o| Some(o.as_str()) != slots[index].uuid()) {
                if let Some(real) = slots.iter_mut().find(|s| s.uuid() == Some(owner.as_str())) {
                    real.data["claudeAiOauth"] = oauth;
                    self.save_slot(real)?;
                }
                if let Some(slot) = active.and_then(|a| slots.iter().find(|s| s.number == a)) {
                    self.write_live(slot)?;
                }
                return Ok((active, slots, true));
            }
        }
        let slot = &mut slots[index];
        let mut changed = false;
        if !unknown {
            changed = slot.data["claudeAiOauth"] != oauth;
            slot.data["claudeAiOauth"] = oauth;
            if let Some(account) = account.filter(|a| slot.data["oauthAccount"] != *a) {
                slot.data["oauthAccount"] = account;
                changed = true;
            }
        }
        if changed || live_slot.is_none() {
            self.save_slot(slot)?;
        }
        let number = slot.number;
        if active != Some(number) || live_slot.is_none() {
            active = Some(number);
            self.save_index(active, &slots)?;
        }
        Ok((active, slots, true))
    }

    /// Before another account's login is written over the live one: tokens
    /// [`Self::reconcile`] left alone because nobody could tell their owner
    /// go into the active slot. Most likely they are its own, refreshed, and
    /// this is their only copy; an expired one is never told, so waiting for
    /// an answer could bar every switch.
    fn keep_unknown(&self, active: Option<u32>, slots: &mut [Slot], now: u64) -> Result<()> {
        let (Some(oauth), _) = self.live()? else {
            return Ok(());
        };
        let Some(slot) = slots.iter_mut().find(|s| Some(s.number) == active) else {
            return Ok(());
        };
        let owner = str_of(&oauth, "accessToken").and_then(|t| self.token_owner(t, now));
        if *slot.oauth() == oauth || owner.is_some_and(|o| Some(o.as_str()) != slot.uuid()) {
            return Ok(());
        }
        slot.data["claudeAiOauth"] = oauth;
        self.save_slot(slot)
    }

    /// Every account with its usage, as `cswap list --json` prints it, plus
    /// `managed`, `signedIn` (a live login exists) and each account's
    /// `usageAt` (ms: when its figures were read; null when not known).
    pub fn list(&self) -> Result<Value> {
        self.list_at(now_ms())
    }

    /// [`Self::list`] at a given time.
    pub fn list_at(&self, now: u64) -> Result<Value> {
        let (active, slots, signed_in) = {
            let _guard = self.locked();
            self.reconcile(now)?
        };
        let now_s = (now / 1000) as i64;
        let mut accounts = Vec::new();
        for slot in &slots {
            let is_active = active == Some(slot.number);
            let (usage, last_good, status, taken) = self.usage_of(slot, is_active, now);
            let org = str_of(slot.account(), "organizationName");
            accounts.push(json!({
                "number": slot.number,
                "email": slot.email(),
                "organizationName": org,
                "active": is_active,
                "usageStatus": status,
                "usage": usage.map(|u| refresh_countdowns(&u, now_s)),
                "usageAt": taken,
                "lastGoodUsage": last_good.map(|u| refresh_countdowns(&u, now_s)),
            }));
        }
        Ok(json!({
            "schemaVersion": 1,
            "managed": true,
            "signedIn": signed_in && active.is_some(),
            "activeAccountNumber": active,
            "accounts": accounts,
        }))
    }

    /// Usage of one account, from the cache or the endpoint. While the
    /// endpoint refuses, or the inactive account's token has expired, the
    /// last known figures are served with status `stale`. Figures whose
    /// window was reset since are asked for anew, whatever their age, and
    /// once more [`RESET_RETRY_MS`] later if they show no room yet; not while
    /// the endpoint refuses.
    fn usage_of(
        &self,
        slot: &Slot,
        is_active: bool,
        now: u64,
    ) -> (Option<Value>, Option<Value>, String, Option<u64>) {
        let answer = |c: &UsageCache| {
            let (usage, last_good) = (c.usage.clone(), c.last_good.clone());
            (usage, last_good, c.status.clone(), c.taken_ms)
        };
        let mut at_reset = false;
        {
            let cache = self.usage.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(c) = cache.get(&slot.number) {
                let ttl = usage_ttl(is_active).as_millis() as u64;
                at_reset = c.asked_ms.is_some_and(|at| {
                    let reset = |u| resets(u).iter().any(|r| at < *r && *r <= now);
                    c.last_good.as_ref().is_some_and(reset)
                });
                let again = c.again_ms.is_some_and(|at| at <= now);
                // Another thread's time may be a little ahead of ours.
                let new = c.asked_ms.is_some_and(|at| now.abs_diff(at) < ttl);
                let fresh = new && !at_reset && !again;
                // Longer than any wait there is: the clock was set back.
                let longest = MAX_RETRY_AFTER.as_millis() as u64;
                let waiting = c.retry_ms.is_some_and(|at| now < at && at - now <= longest);
                if fresh || waiting {
                    return answer(c);
                }
            }
        }
        let fetched = self.fetch_usage(slot, is_active, now);
        let email = slot.email();
        let mut cache = self.usage.lock().unwrap_or_else(PoisonError::into_inner);
        let c = cache.entry(slot.number).or_default();
        c.asked_ms = Some(now);
        c.again_ms = at_reset.then_some(now + RESET_RETRY_MS);
        if c.last_good.is_none() {
            c.last_good = self.saved_usage(email);
        }
        match fetched {
            Ok(usage) => {
                c.status = "ok".into();
                c.fails = 0;
                c.retry_ms = None;
                c.taken_ms = Some(now);
                if !usage.as_ref().is_some_and(autoswitch::full) {
                    c.again_ms = None;
                }
                if let Some(u) = &usage {
                    if c.last_good.as_ref() != Some(u) {
                        self.save_usage(email, u);
                    }
                    c.last_good = usage.clone();
                }
                c.usage = usage;
            }
            Err(NoUsage::Busy {
                status,
                retry_after,
            }) => {
                c.fails = c.fails.saturating_add(1);
                let wait = usage_backoff(c.fails, retry_after, is_active);
                // What it says about its own limits goes first.
                let asked_to_wait = status == 429 || retry_after.is_some();
                let again = c.again_ms.filter(|_| !asked_to_wait);
                c.retry_ms = Some(again.unwrap_or(now + wait.as_millis() as u64));
                c.status = "stale".into();
                c.usage = c.last_good.clone();
            }
            Err(NoUsage::Stale) => {
                c.status = "stale".into();
                c.usage = c.last_good.clone();
            }
            Err(NoUsage::Failed(status)) => {
                c.status = status;
                c.usage = None;
            }
        }
        answer(c)
    }

    fn fetch_usage(
        &self,
        slot: &Slot,
        is_active: bool,
        now: u64,
    ) -> std::result::Result<Option<Value>, NoUsage> {
        let mut oauth = slot.oauth().clone();
        if expired(&oauth, now) {
            if is_active {
                return Err(NoUsage::Failed("expired".into()));
            }
            oauth = self.refresh_inactive(slot.number, now)?;
        }
        let token = str_of(&oauth, "accessToken")
            .ok_or_else(|| NoUsage::Failed("relogin".into()))?
            .to_string();
        // A slot holding another account's login would show that account's
        // figures under this name, and a switch to it would sign the
        // machine in as the other one: it needs a new sign-in.
        if self
            .token_owner(&token, now)
            .is_some_and(|owner| Some(owner.as_str()) != slot.uuid())
        {
            return Err(NoUsage::Failed("relogin".into()));
        }
        let answer = self
            .http
            .request(
                HttpRequest::get(USAGE_URL)
                    .bearer(&token)
                    .header("anthropic-beta", OAUTH_BETA),
            )
            .map_err(|_| NoUsage::Failed("error".into()))?;
        match answer.status {
            200 => {
                let data: Value = serde_json::from_str(&answer.body)
                    .map_err(|_| NoUsage::Failed("error".into()))?;
                Ok(normalize_usage(&data, (now / 1000) as i64))
            }
            status @ (429 | 500..=599) => Err(NoUsage::Busy {
                status,
                retry_after: answer.retry_after,
            }),
            // The active login is Claude Code's to refresh; a stored
            // token that is refused before its expiry was revoked.
            401 if is_active => Err(NoUsage::Failed("expired".into())),
            401 => Err(NoUsage::Failed("relogin".into())),
            status => Err(NoUsage::Failed(format!("http-{status}"))),
        }
    }

    /// The stored login of inactive account `number` with fresh tokens.
    /// The active login is Claude Code's to refresh; an inactive one exists
    /// only in this store (a switch replaced Claude Code's copy), so its
    /// refresh token can be rotated here: the slot keeps the new tokens and
    /// a switch back hands them to Claude Code. Without this the usage of
    /// an inactive account froze at its last active figures once its
    /// access token expired (about 8 h after the switch away).
    fn refresh_inactive(&self, number: u32, now: u64) -> std::result::Result<Value, NoUsage> {
        let _guard = self.locked();
        let (active, slots) = self.load().map_err(|_| NoUsage::Stale)?;
        if active == Some(number) {
            return Err(NoUsage::Stale);
        }
        let mut slot = slots
            .into_iter()
            .find(|s| s.number == number)
            .ok_or(NoUsage::Stale)?;
        if !expired(slot.oauth(), now) {
            // Refreshed by another request meanwhile.
            return Ok(slot.oauth().clone());
        }
        let refresh = str_of(slot.oauth(), "refreshToken")
            .ok_or_else(|| NoUsage::Failed("relogin".into()))?
            .to_string();
        let scope = slot
            .oauth()
            .get("scopes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| SCOPES.join(" "));
        let body = json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh,
            "client_id": CLIENT_ID,
            "scope": scope,
        });
        let answer = self
            .http
            .request(HttpRequest::post_json(TOKEN_URL, &body))
            .map_err(|_| NoUsage::Stale)?;
        match answer.status {
            200 => {}
            // The refresh token was revoked or already used: sign in again.
            400 | 401 => return Err(NoUsage::Failed("relogin".into())),
            status @ (429 | 500..=599) => {
                return Err(NoUsage::Busy {
                    status,
                    retry_after: answer.retry_after,
                })
            }
            _ => return Err(NoUsage::Stale),
        }
        let token: Value = serde_json::from_str(&answer.body).map_err(|_| NoUsage::Stale)?;
        let fresh = oauth_from_token(&token, None, now).map_err(|_| NoUsage::Stale)?;
        if str_of(&fresh, "accountUuid").is_some_and(|u| Some(u) != slot.uuid()) {
            return Err(NoUsage::Failed("relogin".into()));
        }
        let mut oauth = slot.oauth().clone();
        for (key, value) in fresh.as_object().into_iter().flatten() {
            if !value.is_null() {
                oauth[key] = value.clone();
            }
        }
        slot.data["claudeAiOauth"] = oauth.clone();
        self.save_slot(&slot).map_err(|_| NoUsage::Stale)?;
        Ok(oauth)
    }

    /// Makes account `number` the machine's login.
    pub fn switch(&self, number: u32) -> Result<Changed> {
        let changed = self.switch_if(number, now_ms(), |_| true)?;
        Ok(changed.expect("no condition"))
    }

    /// [`Self::switch`], if `still` holds for the account that is the login
    /// at that moment: asked under the lock every change of the login takes,
    /// so nothing comes between the question and the switch. `None`: it did
    /// not, nothing was changed.
    pub fn switch_if(
        &self,
        number: u32,
        now: u64,
        still: impl FnOnce(Option<u32>) -> bool,
    ) -> Result<Option<Changed>> {
        let changed = {
            let _guard = self.locked();
            let (active, mut slots, _) = self.reconcile(now)?;
            if !still(active) {
                return Ok(None);
            }
            let target = slots
                .iter()
                .find(|s| s.number == number)
                .cloned()
                .ok_or_else(|| format!("no account {number}"))?;
            if active == Some(number) {
                false
            } else {
                let owner =
                    str_of(target.oauth(), "accessToken").and_then(|t| self.token_owner(t, now));
                if owner.is_some_and(|o| Some(o.as_str()) != target.uuid()) {
                    return Err(format!(
                        "the stored sign-in of {} belongs to another identity: sign in to it again (ADD IDENTITY)",
                        target.email()
                    ));
                }
                self.leave_for(&target)?;
                self.keep_unknown(active, &mut slots, now)?;
                self.write_live(&target)?;
                self.save_index(Some(number), &slots)?;
                true
            }
        };
        self.usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&number);
        Ok(Some(Changed {
            result: self.list_at(now)?,
            live_changed: changed,
        }))
    }

    /// Drops an account from the store (not the active one: switch first).
    pub fn remove(&self, number: u32) -> Result<Value> {
        {
            let _guard = self.locked();
            let (active, mut slots, _) = self.reconcile(now_ms())?;
            if active == Some(number) {
                return Err(
                    "this account is the machine's login now: switch to another one first".into(),
                );
            }
            let before = slots.len();
            slots.retain(|s| s.number != number);
            if slots.len() == before {
                return Err(format!("no account {number}"));
            }
            self.save_index(active, &slots)?;
            let _ = std::fs::remove_file(self.slot_path(number));
        }
        self.usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&number);
        self.list()
    }

    /// Starts a sign-in: `{login_id, url}`. The user opens the URL, signs
    /// in and gets a code to paste into [`Accounts::login_finish`].
    pub fn login_start(&self) -> Result<Value> {
        let verifier = random_token(32)?;
        let state = random_token(32)?;
        let login_id = random_token(12)?;
        let url = authorize_url(&code_challenge(&verifier), &state);
        let mut logins = self.logins.lock().unwrap_or_else(PoisonError::into_inner);
        logins.retain(|_, p| p.started.elapsed() < LOGIN_TTL);
        logins.insert(
            login_id.clone(),
            Pending {
                verifier,
                state,
                started: Instant::now(),
            },
        );
        Ok(json!({ "login_id": login_id, "url": url }))
    }

    /// Finishes a sign-in with the pasted code: exchanges it, stores the
    /// account (a known account gets its new tokens) and, when the machine
    /// has no login yet or `activate` is set, makes it the login.
    pub fn login_finish(&self, login_id: &str, pasted: &str, activate: bool) -> Result<Changed> {
        let (code, pasted_state) = parse_pasted_code(pasted)?;
        let pending = {
            let mut logins = self.logins.lock().unwrap_or_else(PoisonError::into_inner);
            let pending = logins
                .get(login_id)
                .filter(|p| p.started.elapsed() < LOGIN_TTL)
                .ok_or("this sign-in has expired: start it again")?;
            if pasted_state.as_deref().is_some_and(|s| s != pending.state) {
                return Err("this code belongs to another sign-in: use the link shown here".into());
            }
            logins.remove(login_id).expect("checked above")
        };
        let body = json!({
            "grant_type": "authorization_code",
            "code": code,
            "redirect_uri": MANUAL_REDIRECT_URL,
            "client_id": CLIENT_ID,
            "code_verifier": pending.verifier,
            "state": pending.state,
        });
        let answer = self
            .http
            .request(HttpRequest::post_json(TOKEN_URL, &body))?;
        if answer.status != 200 {
            return Err(if answer.status == 401 || answer.status == 400 {
                "the code was not accepted (it is single-use and expires quickly): start the sign-in again".to_string()
            } else {
                format!("sign-in failed: token endpoint answered {}", answer.status)
            });
        }
        let token: Value =
            serde_json::from_str(&answer.body).map_err(|e| format!("sign-in failed: {e}"))?;
        let access = str_of(&token, "access_token").ok_or("sign-in failed: no access token")?;
        let profile = self
            .http
            .request(HttpRequest::get(PROFILE_URL).bearer(access))?;
        if profile.status != 200 {
            return Err(format!(
                "signed in, but the profile could not be read ({})",
                profile.status
            ));
        }
        let profile: Value = serde_json::from_str(&profile.body).map_err(|e| e.to_string())?;
        let account = account_from_profile(&profile)?;
        let subscription = subscription_of(
            profile
                .pointer("/organization/organization_type")
                .and_then(Value::as_str),
        );
        let oauth = oauth_from_token(&token, subscription.as_deref(), now_ms())?;
        self.store_login(oauth, account, activate)
    }

    fn store_login(&self, oauth: Value, account: Value, activate: bool) -> Result<Changed> {
        let number;
        let live_changed;
        {
            let _guard = self.locked();
            let now = now_ms();
            let (active, mut slots, signed_in) = self.reconcile(now)?;
            let uuid = str_of(&account, "accountUuid").map(str::to_string);
            let data = json!({ "claudeAiOauth": oauth, "oauthAccount": account });
            let index = match slots.iter().position(|s| s.uuid() == uuid.as_deref()) {
                Some(i) => {
                    slots[i].data = data;
                    i
                }
                None => {
                    let n = slots.iter().map(|s| s.number).max().unwrap_or(0) + 1;
                    slots.push(Slot { number: n, data });
                    slots.len() - 1
                }
            };
            number = slots[index].number;
            let make_live = activate || !signed_in || active.is_none() || active == Some(number);
            self.save_slot(&slots[index])?;
            if make_live && active != Some(number) {
                // Kept first: these tokens are given once.
                self.save_index(active, &slots)?;
                self.leave_for(&slots[index])?;
                self.keep_unknown(active, &mut slots, now)?;
            }
            if make_live {
                self.write_live(&slots[index])?;
            }
            self.save_index(if make_live { Some(number) } else { active }, &slots)?;
            live_changed = make_live;
        }
        self.usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&number);
        let mut result = self.list()?;
        result["added"] = json!(number);
        Ok(Changed {
            result,
            live_changed,
        })
    }
}

/// Folders Claude Code has worked in on this machine (the `projects` of its
/// global config) that still exist, git repositories marked: what Deck
/// offers when opening a repository on this server. `[{name, root, git}]`,
/// repositories first, then by name.
pub fn known_folders(paths: &Paths) -> Vec<Value> {
    let config = read_json(&paths.global_config).ok().flatten();
    let mut out: Vec<(bool, String, String)> = config
        .as_ref()
        .and_then(|c| c.get("projects"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|projects| projects.keys())
        .filter_map(|root| {
            let dir = Path::new(root);
            if !dir.is_dir() {
                return None;
            }
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.clone());
            Some((dir.join(".git").exists(), name, root.clone()))
        })
        .collect();
    out.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    out.dedup_by(|a, b| a.2 == b.2);
    out.into_iter()
        .map(|(git, name, root)| json!({ "name": name, "root": root, "git": git }))
        .collect()
}

/// `~` and `~/…` against the user's home folder.
pub fn expand_home(path: &str) -> PathBuf {
    let home = || {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
    };
    match path.strip_prefix('~') {
        Some("") => home().unwrap_or_else(|| PathBuf::from(path)),
        Some(rest) if rest.starts_with(['/', '\\']) => home()
            .map(|h| h.join(&rest[1..]))
            .unwrap_or_else(|| PathBuf::from(path)),
        _ => PathBuf::from(path),
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Where a typed folder is, kept inside `home`: `repos`, `/repos` and
/// `~/repos` are all `<home>/repos`; a path that already starts with
/// `home` is taken as it is. `..` that would leave the home is refused,
/// and so is a symlink inside it that points outside.
pub fn resolve_in_home(input: &str, home: &Path) -> Result<PathBuf> {
    use std::path::Component;
    let input = input.trim();
    let raw = Path::new(input.strip_prefix('~').unwrap_or(input));
    let rel = raw.strip_prefix(home).unwrap_or(raw);
    let mut out = home.to_path_buf();
    let mut depth = 0usize;
    for part in rel.components() {
        match part {
            Component::Normal(name) => {
                out.push(name);
                depth += 1;
            }
            Component::ParentDir if depth > 0 => {
                out.pop();
                depth -= 1;
            }
            Component::ParentDir => {
                return Err(format!(
                    "{input} leads outside your home folder {}",
                    home.display()
                ))
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    // A symlink on the way may still point elsewhere: check the nearest
    // existing ancestor's real place.
    if let Ok(real_home) = std::fs::canonicalize(home) {
        let mut probe = out.clone();
        while !probe.exists() && probe.pop() {}
        if let Ok(real) = std::fs::canonicalize(&probe) {
            if !real.starts_with(&real_home) {
                return Err(format!(
                    "{} leads outside your home folder {}",
                    out.display(),
                    home.display()
                ));
            }
        }
    }
    Ok(out)
}

/// Where a typed folder is on this machine. On Unix (deck-server on a
/// server machine) every folder Deck opens or creates is inside the home of
/// the user the server runs as; on Windows (the user's own PC) a path is
/// taken as it is, with `~` expanded.
pub fn place_of(path: &str) -> Result<PathBuf> {
    if path.trim().is_empty() {
        return Err("a path is needed".into());
    }
    if cfg!(unix) {
        let home = home_dir().ok_or("the server has no home folder (HOME is not set)")?;
        return resolve_in_home(path, &home);
    }
    Ok(expand_home(path.trim()))
}

/// What is at `path` on this machine: `{path, exists, dir, home}` (`path`
/// resolved by [`place_of`]), for Deck's OPEN REPOSITORY before it opens or
/// creates a space there.
pub fn folder_state(path: &str) -> Result<Value> {
    let p = place_of(path)?;
    let meta = std::fs::metadata(&p).ok();
    Ok(json!({
        "path": p.to_string_lossy(),
        "exists": meta.is_some(),
        "dir": meta.is_some_and(|m| m.is_dir()),
        "home": home_dir().map(|h| h.to_string_lossy().into_owned()),
    }))
}

/// Creates the folder (and its parents) on this machine; its state after.
pub fn make_folder(path: &str) -> Result<Value> {
    let p = place_of(path)?;
    if !p.is_absolute() {
        return Err(format!("{} is not an absolute path", p.display()));
    }
    std::fs::create_dir_all(&p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    folder_state(&p.to_string_lossy())
}

/// The authorize URL for a pasted-code sign-in with a Claude subscription.
pub fn authorize_url(challenge: &str, state: &str) -> String {
    let params = [
        ("code", "true".to_string()),
        ("client_id", CLIENT_ID.to_string()),
        ("response_type", "code".to_string()),
        ("redirect_uri", MANUAL_REDIRECT_URL.to_string()),
        ("scope", SCOPES.join(" ")),
        ("code_challenge", challenge.to_string()),
        ("code_challenge_method", "S256".to_string()),
        ("state", state.to_string()),
    ];
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", percent_encode(v)))
        .collect();
    format!("{AUTHORIZE_URL}?{}", query.join("&"))
}

#[cfg(test)]
mod tests;
