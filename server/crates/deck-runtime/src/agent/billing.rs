//! Is this agent session billed only against the user's subscription?
//!
//! The answer is built from facts, each from a documented source of the
//! stock agent (Claude Code, docs read 2026-12-08, see ADR 0007):
//!
//! - the launch environment and the settings files: a credential source
//!   that outranks the subscription login (`ANTHROPIC_API_KEY`,
//!   `ANTHROPIC_AUTH_TOKEN`, `apiKeyHelper`, a cloud provider, a gateway
//!   URL, a profile) or an API key saved by `/login`;
//! - `claude auth status` (JSON): `authMethod` must be `claude.ai`;
//! - the session itself: the `initialize` response's `account`
//!   (`subscriptionType`, `apiProvider`), `system/init`'s `apiKeySource`,
//!   `rate_limit_event`s (limit reached, usage credits on), errors;
//! - the user's confirmation that usage credits (paid usage past the plan's
//!   limits) are off for this account: the agent offers no way to forbid
//!   them, the account setting is the only control, and the session reports
//!   `overageEnabled` only near a limit.
//!
//! Nothing here ever holds a secret: facts carry variable *names*, a hashed
//! identity and the plan's name, never a key, token or e-mail address.
//! Anything that cannot be confirmed is [`BillingMode::Unknown`], which
//! blocks automation like a refusal does.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Oldest agent version whose billing signals this check relies on
/// (`rate_limit_event.overageEnabled` appeared in 2.1.295).
pub const MIN_AGENT_VERSION: (u32, u32, u32) = (2, 1, 295);

/// Environment variables that make the agent use a source other than the
/// subscription login, or send requests elsewhere.
pub const CONFLICTING_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
];

/// Whether paid usage past the plan's limits may happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtraUsage {
    /// The user confirmed usage credits are off for this account, and the
    /// session never said otherwise.
    Off,
    /// The session reported usage credits on.
    On,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingMode {
    /// Confirmed: subscription login, no other credential, usage credits
    /// off. The only mode that allows automation.
    Subscription,
    /// The plan's limit is reached; nothing is sent until it resets and the
    /// state is checked again.
    LimitReached,
    /// Some fact could not be confirmed.
    Unknown,
    /// A paid or conflicting source is configured or was seen.
    Refused,
}

/// The verdict, safe to show and to journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BillingState {
    pub mode: BillingMode,
    /// Why the mode is not `subscription`, one line each, no secrets.
    pub reasons: Vec<String>,
    /// The plan's name as the agent reports it.
    pub plan: Option<String>,
    /// Hash of the signed-in account (see [`identity_of`]).
    pub identity: Option<String>,
    pub extra_usage: ExtraUsage,
    /// When the reached limit resets, if the service said so.
    pub resets_at_ms: Option<u64>,
    pub agent_version: Option<String>,
}

impl BillingState {
    pub fn allows_automation(&self) -> bool {
        self.mode == BillingMode::Subscription
    }
}

/// What `claude auth status` printed, reduced to what the check needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub api_provider: Option<String>,
    pub subscription_type: Option<String>,
    pub login_expires_at_ms: Option<u64>,
    pub identity: Option<String>,
}

impl AuthStatus {
    /// From the command's JSON output. The e-mail address and organization
    /// id only feed the identity hash; they are not kept.
    pub fn parse(json: &Value) -> AuthStatus {
        let text = |k: &str| json.get(k).and_then(Value::as_str).map(str::to_string);
        AuthStatus {
            logged_in: json.get("loggedIn").and_then(Value::as_bool) == Some(true),
            auth_method: text("authMethod"),
            api_provider: text("apiProvider"),
            subscription_type: text("subscriptionType"),
            login_expires_at_ms: json
                .get("loginExpiresAt")
                .and_then(Value::as_str)
                .and_then(parse_iso_ms),
            identity: json
                .get("email")
                .and_then(Value::as_str)
                .map(|email| identity_of(email, json.get("orgId").and_then(Value::as_str))),
        }
    }
}

/// What the session's own stream said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFacts {
    pub agent_version: Option<String>,
    /// `system/init`'s `apiKeySource`.
    pub init_api_key_source: Option<String>,
    /// The `initialize` response's `account`.
    pub account_seen: bool,
    pub account_subscription_type: Option<String>,
    pub account_api_provider: Option<String>,
    pub account_api_key_source: Option<String>,
    pub account_identity: Option<String>,
    /// Last `overageEnabled` the session reported.
    pub overage_enabled: Option<bool>,
    /// The limit is reached (and when it resets, if said).
    pub limit_reached: bool,
    pub resets_at_ms: Option<u64>,
    /// The session asked for a purchase or reported paid usage.
    pub paid_signal: Option<String>,
}

impl SessionFacts {
    /// Folds one stream event in.
    pub fn observe(&mut self, msg: &Value) {
        let kind = msg.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = msg.get("subtype").and_then(Value::as_str).unwrap_or("");
        match (kind, subtype) {
            ("system", "init") => {
                if let Some(v) = msg.get("claude_code_version").and_then(Value::as_str) {
                    self.agent_version = Some(v.to_string());
                }
                self.init_api_key_source = msg
                    .get("apiKeySource")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            ("control_response", _) => {
                let Some(r) = msg.pointer("/response/response") else {
                    return;
                };
                if msg.pointer("/response/request_id").and_then(Value::as_str)
                    != Some(deck_agent::INIT_REQUEST_ID)
                {
                    return;
                }
                if let Some(v) = r.get("claude_code_version").and_then(Value::as_str) {
                    self.agent_version = Some(v.to_string());
                }
                if let Some(account) = r.get("account") {
                    let text = |k: &str| account.get(k).and_then(Value::as_str).map(str::to_string);
                    self.account_seen = true;
                    self.account_subscription_type = text("subscriptionType");
                    self.account_api_provider = text("apiProvider");
                    self.account_api_key_source = text("apiKeySource");
                    self.account_identity = account
                        .get("email")
                        .and_then(Value::as_str)
                        .map(|e| identity_of(e, None));
                }
            }
            ("rate_limit_event", _) => {
                let Some(info) = msg.get("rate_limit_info") else {
                    return;
                };
                if let Some(on) = info.get("overageEnabled").and_then(Value::as_bool) {
                    self.overage_enabled = Some(on);
                }
                let resets = info
                    .get("resetsAt")
                    .and_then(Value::as_u64)
                    .map(|s| s.saturating_mul(1000));
                match info.get("status").and_then(Value::as_str) {
                    Some("rejected") => {
                        self.limit_reached = true;
                        self.resets_at_ms = resets;
                    }
                    Some("allowed") | Some("allowed_warning") => {
                        self.limit_reached = false;
                        self.resets_at_ms = None;
                    }
                    _ => {}
                }
                if info.get("errorCode").and_then(Value::as_str) == Some("credits_required") {
                    self.limit_reached = true;
                    self.resets_at_ms = resets;
                }
            }
            ("assistant", _) => {
                if msg.get("error").and_then(Value::as_str) == Some("rate_limit") {
                    self.limit_reached = true;
                }
            }
            ("result", _) => {
                if msg.get("api_error_status").and_then(Value::as_u64) == Some(429) {
                    self.limit_reached = true;
                }
                if let Some(credit) = msg.pointer("/usage/fallback_credit") {
                    if !credit.is_null() {
                        self.paid_signal =
                            Some("the agent reported a paid fallback for this turn".into());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Everything the verdict is built from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BillingFacts {
    /// Names of conflicting variables set in the agent's environment.
    pub env_conflicts: Vec<String>,
    /// Conflicting entries in settings files ("user settings: apiKeyHelper").
    pub settings_conflicts: Vec<String>,
    pub auth: Option<AuthStatus>,
    /// Why `auth status` gave nothing.
    pub auth_error: Option<String>,
    pub session: SessionFacts,
    /// The user confirmed usage credits are off for this identity.
    pub extra_usage_confirmed_for: Option<String>,
    /// The identity a task is bound to: another one is an account change.
    pub expected_identity: Option<String>,
    /// The account's durable standing (deck-server's ledger), for the
    /// identity the verdict names. When set it replaces the stream's own
    /// credits, paid and limit facts, which a trimmed buffer may have lost,
    /// and `extra_usage_confirmed_for`.
    pub standing: Option<super::ledger::Standing>,
    /// Why the session's project settings could not be read (its working
    /// folder is not known).
    pub project_unknown: Option<String>,
    pub now_ms: u64,
}

/// The verdict. Refusals outrank a reached limit, which outranks unknowns.
pub fn classify(facts: &BillingFacts) -> BillingState {
    let mut refused: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let s = &facts.session;

    if let Some(why) = &facts.project_unknown {
        unknown.push(why.clone());
    }
    for name in &facts.env_conflicts {
        refused.push(format!("{name} is set in the agent's environment"));
    }
    refused.extend(facts.settings_conflicts.iter().cloned());

    let identity = facts
        .auth
        .as_ref()
        .and_then(|a| a.identity.clone())
        .or_else(|| s.account_identity.clone());
    let plan = s.account_subscription_type.clone().or_else(|| {
        facts
            .auth
            .as_ref()
            .and_then(|a| a.subscription_type.clone())
    });

    match &facts.auth {
        None => unknown.push(format!(
            "sign-in state unknown: {}",
            facts
                .auth_error
                .as_deref()
                .unwrap_or("auth status not checked")
        )),
        Some(a) if !a.logged_in => refused.push("the agent is not signed in".into()),
        Some(a) => {
            match a.auth_method.as_deref() {
                Some("claude.ai") => {}
                Some("oauth_token") => {
                    if s.account_subscription_type.is_none() {
                        unknown.push(
                            "signed in with a long-lived token whose plan is not reported".into(),
                        )
                    }
                }
                Some(other) => {
                    refused.push(format!("sign-in method is {other}, not the subscription"))
                }
                None => unknown.push("sign-in method not reported".into()),
            }
            if let Some(p) = a.api_provider.as_deref().filter(|p| *p != "firstParty") {
                refused.push(format!("requests go to provider {p}"));
            }
            if a.login_expires_at_ms.is_some_and(|t| t <= facts.now_ms) {
                refused.push("the subscription login has expired: sign in again".into());
            }
        }
    }

    if let Some(src) = s.init_api_key_source.as_deref().filter(|v| *v != "none") {
        refused.push(format!("the session uses an API key ({src})"));
    }
    if let Some(src) = s.account_api_key_source.as_deref().filter(|v| *v != "none") {
        refused.push(format!("the account uses an API key ({src})"));
    }
    if let Some(p) = s
        .account_api_provider
        .as_deref()
        .filter(|p| *p != "firstParty")
    {
        refused.push(format!("the session sends requests to provider {p}"));
    }
    if !s.account_seen {
        unknown.push("the session has not reported its account yet".into());
    } else if s.account_subscription_type.is_none() {
        unknown.push("the session reports no subscription plan".into());
    }

    match s.agent_version.as_deref() {
        None => unknown.push("agent version not reported".into()),
        Some(v) => match parse_version(v) {
            Some(parsed) if parsed >= MIN_AGENT_VERSION => {}
            Some(_) => refused.push(format!(
                "agent version {v} is older than the supported {}.{}.{}",
                MIN_AGENT_VERSION.0, MIN_AGENT_VERSION.1, MIN_AGENT_VERSION.2
            )),
            None => unknown.push(format!("agent version {v:?} is not understood")),
        },
    }

    let login = facts.auth.as_ref().and_then(|a| a.identity.as_ref());
    if let (Some(login), Some(session)) = (login, s.account_identity.as_ref()) {
        if login != session {
            refused
                .push("the session runs another account than the current login: restart it".into());
        }
    }
    if let (Some(expected), Some(now)) = (&facts.expected_identity, &identity) {
        if expected != now {
            refused.push("the signed-in account changed since the task started".into());
        }
    }
    if facts.expected_identity.is_some() && identity.is_none() {
        unknown.push("the signed-in account cannot be confirmed".into());
    }

    let (overage, confirmed_off, paid, limit) = match &facts.standing {
        Some(st) => {
            refused.extend(st.refused.iter().cloned());
            (
                st.credits_on,
                identity.is_some() && st.credits_confirmed_off,
                None,
                st.limit,
            )
        }
        None => (
            s.overage_enabled == Some(true),
            identity.is_some() && facts.extra_usage_confirmed_for == identity,
            s.paid_signal.clone(),
            s.limit_reached.then_some(s.resets_at_ms),
        ),
    };
    let extra_usage = if overage {
        if facts.standing.is_none() {
            refused.push("usage credits are on for this account: work could go on at extra charge; turn them off in the account's usage settings".into());
        }
        ExtraUsage::On
    } else if confirmed_off {
        ExtraUsage::Off
    } else {
        unknown.push(
            "usage credits are not confirmed off for this account (only the account's usage settings control them)".into(),
        );
        ExtraUsage::Unknown
    };
    if let Some(paid) = paid {
        refused.push(paid);
    }

    let (mode, reasons) = if !refused.is_empty() {
        (BillingMode::Refused, refused)
    } else if let Some(resets_at_ms) = limit {
        let when = resets_at_ms
            .map(|t| format!("resets at {}", format_iso(t)))
            .unwrap_or_else(|| "reset time unknown".into());
        (
            BillingMode::LimitReached,
            vec![format!(
                "the subscription's usage limit is reached ({when})"
            )],
        )
    } else if !unknown.is_empty() {
        (BillingMode::Unknown, unknown)
    } else {
        (BillingMode::Subscription, Vec::new())
    };
    BillingState {
        mode,
        reasons,
        plan,
        identity,
        extra_usage,
        resets_at_ms: limit.flatten(),
        agent_version: s.agent_version.clone(),
    }
}

/// A stable, non-reversible name for a signed-in account.
pub fn identity_of(email: &str, org: Option<&str>) -> String {
    let mut h = Sha256::new();
    h.update(email.trim().to_lowercase().as_bytes());
    let _ = org; // the session reports no org id: the e-mail alone names the account
    let digest = h.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("acct-{hex}")
}

/// Conflicting variables set (non-empty, and not "0"/"false" for flags).
pub fn env_conflicts<I, K, V>(vars: I) -> Vec<String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut out: Vec<String> = vars
        .into_iter()
        .filter(|(k, v)| {
            let (k, v) = (k.as_ref(), v.as_ref().trim());
            CONFLICTING_ENV.iter().any(|c| c.eq_ignore_ascii_case(k))
                && !v.is_empty()
                && !(k.starts_with("CLAUDE_CODE_USE_")
                    && (v == "0" || v.eq_ignore_ascii_case("false")))
        })
        .map(|(k, _)| k.as_ref().to_uppercase())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Conflicting entries of one settings file's JSON: an `env` block naming a
/// conflicting variable, or `apiKeyHelper`.
pub fn settings_conflicts(label: &str, json: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if json.get("apiKeyHelper").is_some_and(|v| !v.is_null()) {
        out.push(format!("{label}: apiKeyHelper is configured"));
    }
    if let Some(env) = json.get("env").and_then(Value::as_object) {
        let vars = env.iter().map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string()),
            )
        });
        for name in env_conflicts(vars) {
            out.push(format!("{label}: env sets {name}"));
        }
    }
    out
}

/// The agent's global config (`.claude.json`): an API key saved by `/login`
/// outranks the subscription.
pub fn global_config_conflicts(json: &Value) -> Vec<String> {
    if json
        .get("primaryApiKey")
        .is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()))
    {
        vec!["the agent's config holds an API key saved by /login".into()]
    } else {
        Vec::new()
    }
}

/// "2.1.336" (anything after the third number is ignored).
pub fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v
        .trim()
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty());
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

/// `2026-12-22T04:30:01.113Z` → ms since the epoch (UTC only).
pub fn parse_iso_ms(s: &str) -> Option<u64> {
    let s = s.trim().strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let ms: i64 = format!("{:0<3}", &frac[..frac.len().min(3)]).parse().ok()?;
    let days = days_from_civil(y, m, day);
    let total = ((days * 24 + hh) * 60 + mm) * 60 + ss;
    u64::try_from(total * 1000 + ms).ok()
}

/// ms since the epoch → `2026-12-22T04:30:01Z`.
pub fn format_iso(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A billing fact one stream event states, for the [`super::ledger`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "signal", rename_all = "snake_case")]
pub enum Signal {
    /// The session reported usage credits on.
    CreditsOn,
    /// The session reported usage credits off.
    CreditsOff,
    /// A paid fallback or a purchase request.
    Paid { detail: String },
    /// The plan's limit is reached.
    Limit { resets_at_ms: Option<u64> },
    /// Requests are allowed again (a `rate_limit_event` said so).
    Allowed,
}

/// The billing signals in one stream event.
pub fn signals_of(msg: &Value) -> Vec<Signal> {
    let mut f = SessionFacts::default();
    f.observe(msg);
    let mut out = Vec::new();
    match f.overage_enabled {
        Some(true) => out.push(Signal::CreditsOn),
        Some(false) => out.push(Signal::CreditsOff),
        None => {}
    }
    if let Some(detail) = f.paid_signal {
        out.push(Signal::Paid { detail });
    }
    if f.limit_reached {
        out.push(Signal::Limit {
            resets_at_ms: f.resets_at_ms,
        });
    } else if msg.get("type").and_then(Value::as_str) == Some("rate_limit_event")
        && matches!(
            msg.pointer("/rate_limit_info/status")
                .and_then(Value::as_str),
            Some("allowed" | "allowed_warning")
        )
    {
        out.push(Signal::Allowed);
    }
    out
}

/// The account (hash) an `initialize` answer names.
pub fn account_of(msg: &Value) -> Option<String> {
    let mut f = SessionFacts::default();
    f.observe(msg);
    f.account_identity
}
